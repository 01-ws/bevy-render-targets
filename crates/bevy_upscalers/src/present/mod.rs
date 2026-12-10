//! Presentation: more frames than Bevy renders.
//!
//! Bevy presents what it rendered, once. To put frames in between, the window's surface is taken
//! over for as long as a camera generates frames for it: Bevy renders into a texture instead, and a
//! thread ([`thread`]) presents that and what was generated from it, at the right times.
//!
//! Bevy creates a surface for every window that has a `RawHandleWrapper` in the render world, and
//! renders to whatever texture view an `ExtractedWindow` names. Both are public, which is all this
//! needs: take the handle away, name another view.

pub(crate) mod pacing;
pub(crate) mod thread;

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::camera::NormalizedRenderTarget;
use bevy::ecs::entity::EntityHashSet;
use bevy::log::{debug, error, info, warn};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::renderer::{RenderAdapter, RenderDevice, RenderInstance, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::{ExtractedWindow, SurfaceData, ViewTarget, ViewTargetAttachments};
use bevy::window::{CompositeAlphaMode, PresentMode, RawHandleWrapper};
use wgpu::TextureFormat::{Rgba8Unorm, Rgba8UnormSrgb};

use crate::FrameGenError;
use crate::frame_generation::{ExtractedFrameGeneration, WindowGenerator};
use thread::{Counters, Message, PresentThread};

/// Frames of a window in flight: one on its way to the screen, one being rendered. With several
/// generated ones the first is on its way for most of a frame, and the renderer would wait for it.
fn slots(generated: usize) -> usize {
    if generated > 1 { 3 } else { 2 }
}

/// What cameras that generate frames draw their windows as.
pub(crate) const FRAME_VIEW_FORMAT: wgpu::TextureFormat = Rgba8UnormSrgb;

/// Presented and generated frames, shared with the main world.
#[derive(Resource, Clone, Default)]
pub(crate) struct SharedCounters(pub Arc<Counters>);

/// A window is closed in the next frame.
#[derive(Resource, Default)]
pub(crate) struct WindowCloses(pub bool);

/// A texture of display-encoded colours, also seen as sRGB.
#[derive(Clone)]
pub(crate) struct Frame {
    pub texture: wgpu::Texture,
    /// As linear colours, to render into and to sample.
    pub srgb: wgpu::TextureView,
}

impl Frame {
    pub fn new(device: &wgpu::Device, label: &str, size: UVec2) -> Self {
        use wgpu::TextureUsages as U;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Rgba8Unorm,
            usage: U::RENDER_ATTACHMENT
                | U::TEXTURE_BINDING
                | U::STORAGE_BINDING
                | U::COPY_SRC
                | U::COPY_DST,
            view_formats: &[FRAME_VIEW_FORMAT],
        });
        let srgb = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(FRAME_VIEW_FORMAT),
            // sRGB formats have no storage, the view must not claim to.
            usage: Some(U::RENDER_ATTACHMENT | U::TEXTURE_BINDING),
            ..default()
        });
        Self { texture, srgb }
    }
}

/// What a frame is rendered into and generated from.
struct Slot {
    rendered: Frame,
    generated: Vec<Frame>,
}

/// A slot handed to the presenting thread, which hands it back once its frames are on their way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SlotId {
    /// Which set of slots it is of: they are made anew for another size or count, and a slot of an
    /// old set coming back says nothing about the slot of the same number now.
    set: u64,
    index: usize,
}

/// Where every slot is: free, rendered into, or with the presenting thread.
///
/// Each is in exactly one place. What the thread hands back is only taken if it has that slot: a
/// slot of an older set, or one handed back twice, is ignored, so no slot is ever rendered into
/// while it is presented.
#[derive(Debug, Default)]
struct SlotBook {
    set: u64,
    /// By slot: whether the thread has it.
    presented: Vec<bool>,
    free: Vec<usize>,
    /// The slot this frame is rendered into.
    current: Option<usize>,
}

impl SlotBook {
    /// A new set of `count` slots, all free. Whatever comes back of the old set is ignored.
    fn reset(&mut self, count: usize) {
        self.set += 1;
        self.presented = vec![false; count];
        self.free = (0..count).collect();
        self.current = None;
    }

    /// Slots with the thread.
    fn presented(&self) -> usize {
        self.presented
            .iter()
            .filter(|presented| **presented)
            .count()
    }

    /// A slot the thread is done with. `false` if it was not the thread's.
    fn returned(&mut self, slot: SlotId) -> bool {
        if slot.set != self.set {
            return false;
        }
        match self.presented.get_mut(slot.index) {
            Some(presented) if *presented => {
                *presented = false;
                self.free.push(slot.index);
                true
            }
            _ => false,
        }
    }

    /// Renders into a free slot, unless one is rendered into already. `false` if there is none.
    fn start(&mut self) -> bool {
        if self.current.is_none() {
            self.current = self.free.pop();
        }
        self.current.is_some()
    }

    /// Hands the slot rendered into to the thread.
    fn hand_over(&mut self) -> Option<SlotId> {
        let index = self.current.take()?;
        self.presented[index] = true;
        Some(SlotId {
            set: self.set,
            index,
        })
    }
}

/// A window whose surface was taken over. On its render world entity.
#[derive(Component)]
pub(crate) struct WindowPresenter {
    // Dropped before the handle, except on Apple platforms (see `drop`): the surface must not
    // outlive the window.
    thread: Mutex<PresentThread>,
    configuration: wgpu::SurfaceConfiguration,
    present_modes: Vec<wgpu::PresentMode>,
    slots: Vec<Slot>,
    book: SlotBook,
    /// The thread died, no slot comes back any more.
    gone: bool,
    size: UVec2,
    /// Since when it has its surface.
    since: Instant,
    /// Always there until dropped.
    handle: Option<RawHandleWrapper>,
}

impl Drop for WindowPresenter {
    fn drop(&mut self) {
        // Dropping the last handle of a window drops the window. On Apple platforms that waits for
        // the main thread, which waits for this one when the app exits: let go now, as Bevy does
        // with its own, not after the thread is joined, by when the main world may have let go of
        // its own. The surface keeps its layer, not the window.
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        drop(self.handle.take());
    }
}

/// A window being taken over, between Bevy's surface going and the presenter coming. Only there
/// while [`take_over_windows`], [`make_surfaces`] and [`finish_takeovers`] run.
#[derive(Component)]
pub(crate) struct NewSurface {
    handle: RawHandleWrapper,
    surface: Option<Result<wgpu::Surface<'static>, String>>,
}

/// The window's surface could not be taken over; not tried again.
#[derive(Component)]
pub(crate) struct TakeoverFailed;

impl WindowPresenter {
    fn new(
        world: &World,
        window: &ExtractedWindow,
        surface: wgpu::Surface<'static>,
        handle: RawHandleWrapper,
    ) -> Result<Self, FrameGenError> {
        let device = world.resource::<RenderDevice>().wgpu_device().clone();
        let queue: wgpu::Queue = (**world.resource::<RenderQueue>()).clone();
        let adapter = world.resource::<RenderAdapter>();
        let capabilities = surface.get_capabilities(adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .or(capabilities.formats.first().copied())
            .ok_or_else(|| FrameGenError::Surface("no formats".into()))?;
        let configuration = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: window.physical_width,
            height: window.physical_height,
            present_mode: present_mode(window.present_mode, &capabilities.present_modes),
            // One more than without generated frames: there are more frames.
            desired_maximum_frame_latency: window
                .desired_maximum_frame_latency
                .map_or(2, std::num::NonZero::get)
                + 1,
            alpha_mode: alpha_mode(window.alpha_mode),
            view_formats: if format.is_srgb() {
                vec![]
            } else {
                vec![format.add_srgb_suffix()]
            },
        };
        // Caught: nobody else would survive it, while Bevy may still be able to present.
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(&device, &configuration);
        if let Some(error) = bevy::tasks::block_on(scope.pop()) {
            return Err(FrameGenError::Surface(error.to_string()));
        }
        let counters = world.resource::<SharedCounters>().0.clone();
        let thread = PresentThread::spawn(device, queue, surface, configuration.clone(), counters)
            .map_err(|error| FrameGenError::Surface(error.to_string()))?;
        Ok(Self {
            thread: Mutex::new(thread),
            configuration,
            present_modes: capabilities.present_modes,
            slots: Vec::new(),
            book: SlotBook::default(),
            gone: false,
            size: UVec2::ZERO,
            since: Instant::now(),
            handle: Some(handle),
        })
    }

    /// Waits until nothing is presented any more.
    pub fn sync(&mut self) {
        self.thread().sync();
    }

    /// Whether the surface has to be configured for `window`.
    fn has_to_configure(&mut self, window: &ExtractedWindow) -> bool {
        !minimised(window)
            && !self.thread().lost()
            && (window.size_changed || window.present_mode_changed || self.thread().outdated())
    }

    fn thread(&mut self) -> &mut PresentThread {
        self.thread.get_mut().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes back every slot the thread is done with; waits for one if there is none.
    fn collect_slots(&mut self) {
        let thread = self.thread.get_mut().unwrap_or_else(|e| e.into_inner());
        self.gone |= !collect(&thread.free, &mut self.book);
    }

    /// Makes slots for frames of `size` with `generated` frames before each.
    fn ensure_slots(&mut self, device: &wgpu::Device, size: UVec2, generated: usize) {
        let slots = slots(generated);
        if self.size != size || self.slots.len() != slots {
            // The thread may still hold views of the old ones, which keep them alive until it is
            // done with them; what it hands back for them is ignored (`SlotBook`).
            self.size = size;
            self.slots = (0..slots)
                .map(|_| Slot {
                    rendered: Frame::new(device, "framegen_rendered", size),
                    generated: Vec::new(),
                })
                .collect();
            self.book.reset(slots);
        }
        for slot in &mut self.slots {
            // Frames generated before are not kept for when there are more again: at the output's
            // size they are tens of megabytes each.
            slot.generated.truncate(generated);
            while slot.generated.len() < generated {
                slot.generated
                    .push(Frame::new(device, "framegen_generated", size));
            }
        }
    }

    /// Waits until the thread has copied every set it was given to the surface, or gave up on it.
    /// The GPU does what it gets in order: a copy that comes after the next frame's work waits for
    /// all of it, and is shown a frame late.
    fn wait_for_copies(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            if self.book.presented() == 0 || self.gone {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.thread().free.recv_timeout(left) {
                Ok(slot) => {
                    self.book.returned(slot);
                }
                Err(RecvTimeoutError::Timeout) => return debug!("frames not copied in time"),
                Err(RecvTimeoutError::Disconnected) => return self.gone = true,
            }
        }
    }

    /// The frame being rendered, and the frames there is room to generate before it.
    pub fn current(&self) -> Option<(&Frame, &[Frame])> {
        let slot = &self.slots[self.book.current?];
        Some((&slot.rendered, &slot.generated))
    }

    /// Hands the current frame and the first `generated` generated ones to the thread. `false` if
    /// the thread is gone.
    pub fn present(&mut self, generated: usize) -> bool {
        let Some(id) = self.book.hand_over() else {
            return !self.gone;
        };
        let slot = &self.slots[id.index];
        let message = Message::Present {
            slot: id,
            generated: slot.generated[..generated]
                .iter()
                .map(|frame| frame.srgb.clone())
                .collect(),
            rendered: slot.rendered.srgb.clone(),
        };
        self.thread().send(message)
    }
}

/// Takes back what comes back; waits for a free slot if that leaves none. `false` if nothing ever
/// comes back again.
fn collect(returned: &Receiver<SlotId>, book: &mut SlotBook) -> bool {
    for slot in returned.try_iter() {
        book.returned(slot);
    }
    // This is what keeps the renderer from running ahead of the screen. Longer than a present takes,
    // even in a window nobody looks at, and the frame is dropped.
    let deadline = Instant::now() + Duration::from_secs(1);
    while book.free.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        match returned.recv_timeout(left) {
            Ok(slot) => {
                book.returned(slot);
            }
            Err(RecvTimeoutError::Timeout) => {
                debug!("no free frame");
                break;
            }
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
    true
}

/// Takes over the windows frames are generated for, and gives back the others.
///
/// Before Bevy creates surfaces, so that it never has one for a window that is taken.
pub(crate) fn take_over_windows(
    world: &mut World,
    cameras: &mut QueryState<&ExtractedFrameGeneration>,
    windows: &mut QueryState<(
        Entity,
        &MainEntity,
        Option<&ExtractedWindow>,
        Option<&mut WindowPresenter>,
        Has<TakeoverFailed>,
    )>,
) {
    // Whether the camera renders does not matter: it does not while its window is minimised, which
    // is no reason to start over afterwards.
    let wanted: EntityHashSet = cameras
        .iter(world)
        .filter_map(|generation| generation.window)
        .collect();
    let (mut take, mut give_back, mut close) = (Vec::new(), Vec::new(), Vec::new());
    let (mut lost, mut forgive) = (Vec::new(), Vec::new());
    for (entity, main, window, presenter, failed) in windows.iter_mut(world) {
        let wanted = wanted.contains(&main.id());
        match (window, presenter) {
            (Some(window), None) if wanted && !failed && !minimised(window) => take.push(entity),
            (Some(_), Some(_)) if !wanted => give_back.push(entity),
            (Some(window), Some(mut presenter)) => {
                if presenter.thread().lost() && !minimised(window) {
                    lost.push(entity);
                }
            }
            (None, Some(_)) => close.push(entity),
            _ => {}
        }
        if failed && (!wanted || window.is_none()) {
            forgive.push(entity);
        }
    }
    for entity in forgive {
        world.entity_mut(entity).remove::<TakeoverFailed>();
    }
    let mut taken = world.query::<(&ExtractedWindow, &mut WindowPresenter)>();
    let reconfigure = taken
        .iter_mut(world)
        .any(|(window, mut presenter)| presenter.has_to_configure(window));
    // Surfaces are configured below or by Bevy right after this system, which fails while a
    // presenting thread submits work.
    let mut bevys =
        world.query_filtered::<(&ExtractedWindow, Has<SurfaceData>), Without<WindowPresenter>>();
    let bevy_configures = bevys.iter(world).any(|(window, has_surface)| {
        !has_surface || window.size_changed || window.present_mode_changed
    });
    if reconfigure
        || bevy_configures
        || [&take, &give_back, &close, &lost]
            .iter()
            .any(|windows| !windows.is_empty())
    {
        let mut presenters = world.query::<&mut WindowPresenter>();
        for mut presenter in presenters.iter_mut(world) {
            presenter.sync();
        }
    }
    for entity in close {
        world
            .entity_mut(entity)
            .remove::<(WindowPresenter, WindowGenerator)>();
    }
    for entity in lost {
        replace_surface(world, entity);
    }
    for entity in give_back {
        release(world, entity);
        info!("frame generation is off, Bevy presents again");
    }
    for entity in take {
        take_over(world, entity);
    }
    if !reconfigure {
        return;
    }
    for (window, mut presenter) in taken.iter_mut(world) {
        if !presenter.has_to_configure(window) {
            continue;
        }
        presenter.configuration.width = window.physical_width;
        presenter.configuration.height = window.physical_height;
        presenter.configuration.present_mode =
            present_mode(window.present_mode, &presenter.present_modes);
        let configuration = presenter.configuration.clone();
        presenter.thread().configure(configuration);
    }
}

/// Whether nothing of a window is to be seen: winit gives it no size then, which Bevy makes one
/// pixel. There are no surfaces of that size everywhere.
fn minimised(window: &ExtractedWindow) -> bool {
    window.physical_width <= 1 && window.physical_height <= 1
}

/// Gives a window whose surface was lost another one, and gives up if that does not last.
fn replace_surface(world: &mut World, entity: Entity) {
    let Some(presenter) = world.entity(entity).get::<WindowPresenter>() else {
        return;
    };
    if presenter.since.elapsed() < Duration::from_secs(2) {
        abandon(world, entity);
        return;
    }
    let Some(handle) = presenter.handle.clone() else {
        return;
    };
    // Ends the thread and the surface, before there is a new one.
    world
        .entity_mut(entity)
        .remove::<WindowPresenter>()
        .insert(handle);
    take_over(world, entity);
}

/// Takes Bevy's surface away. The new one is made by [`make_surfaces`], the presenter by
/// [`finish_takeovers`].
fn take_over(world: &mut World, entity: Entity) {
    let mut entity_mut = world.entity_mut(entity);
    let Some(handle) = entity_mut.take::<RawHandleWrapper>() else {
        return;
    };
    let Some(mut window) = entity_mut.take::<ExtractedWindow>() else {
        return;
    };
    let surface = entity_mut.take::<SurfaceData>();
    // Two swapchains cannot share a window: Bevy's has to go first. DirectX 12 keeps it, and refuses
    // another, as long as anything sees one of its textures, be it what the last frame drew to or
    // work the GPU has not done yet.
    window.swap_chain_texture_view = None;
    window.swap_chain_texture = None;
    drop_window_views(world);
    let device = world.resource::<RenderDevice>().wgpu_device();
    if !crate::gpu_wait::wait_for_gpu(device, "taking the window's surface over") {
        // Bevy's swapchain stays where the GPU may still use it, and Bevy goes on presenting.
        error!("frame generation is off: the GPU did not let go of the window");
        let mut entity_mut = world.entity_mut(entity);
        entity_mut.insert((handle, window, TakeoverFailed));
        if let Some(surface) = surface {
            entity_mut.insert(surface);
        }
        return;
    }
    drop(surface);
    world.entity_mut(entity).insert((
        window,
        NewSurface {
            handle,
            surface: None,
        },
    ));
}

/// Makes the surfaces of windows being taken over. On the main thread where windows can only be
/// touched there (Apple's), as Bevy does with its own.
pub(crate) fn make_surfaces(
    instance: Res<RenderInstance>,
    mut windows: Query<&mut NewSurface>,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    _main_thread: bevy::ecs::system::NonSendMarker,
) {
    for mut new in &mut windows {
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(new.handle.get_display_handle()),
            raw_window_handle: new.handle.get_window_handle(),
        };
        // SAFETY: the wrapper keeps the window alive, and is dropped after the surface.
        let surface = unsafe { instance.create_surface_unsafe(target) };
        new.surface = Some(surface.map_err(|error| error.to_string()));
    }
}

/// Starts presenting to the windows [`make_surfaces`] made surfaces for, or gives them back.
pub(crate) fn finish_takeovers(
    world: &mut World,
    windows: &mut QueryState<Entity, With<NewSurface>>,
) {
    let entities: Vec<Entity> = windows.iter(world).collect();
    for entity in entities {
        let Some(NewSurface { handle, surface }) = world.entity_mut(entity).take::<NewSurface>()
        else {
            continue;
        };
        let presenter = match (surface, world.get::<ExtractedWindow>(entity)) {
            (Some(Ok(surface)), Some(window)) => {
                WindowPresenter::new(world, window, surface, handle.clone())
            }
            (Some(Err(error)), _) => Err(FrameGenError::Surface(error)),
            (None, _) => Err(FrameGenError::Surface("no surface was made".into())),
            (_, None) => Err(FrameGenError::Surface("the window is gone".into())),
        };
        let mut entity_mut = world.entity_mut(entity);
        match presenter {
            Ok(presenter) => {
                info!(
                    "frame generation presents to a {}x{} window, {:?}",
                    presenter.configuration.width,
                    presenter.configuration.height,
                    presenter.configuration.present_mode
                );
                entity_mut
                    .insert(presenter)
                    .insert_if_new(WindowGenerator::default());
            }
            Err(error) => {
                error!("frame generation is off: {error}");
                entity_mut
                    .remove::<WindowGenerator>()
                    .insert((handle, TakeoverFailed));
            }
        }
    }
}

/// Drops what Bevy still has of the last frame's window textures. It is all made anew every frame.
pub(crate) fn drop_window_views(world: &mut World) {
    if let Some(mut attachments) = world.get_resource_mut::<ViewTargetAttachments>() {
        attachments.clear();
    }
    let mut targets = world.query_filtered::<(Entity, &ExtractedCamera), With<ViewTarget>>();
    let targets: Vec<Entity> = targets
        .iter(world)
        .filter(|(_, camera)| matches!(camera.target, Some(NormalizedRenderTarget::Window(_))))
        .map(|(entity, _)| entity)
        .collect();
    for entity in targets {
        world.entity_mut(entity).remove::<ViewTarget>();
    }
}

/// Stops presenting and lets Bevy have the window again.
pub(crate) fn release(world: &mut World, entity: Entity) {
    let mut entity_mut = world.entity_mut(entity);
    if let Some(mut window) = entity_mut.get_mut::<ExtractedWindow>() {
        window.swap_chain_texture_view = None;
        window.swap_chain_texture_format = None;
        window.swap_chain_texture_view_format = None;
    }
    entity_mut.remove::<WindowGenerator>();
    if let Some(presenter) = entity_mut.take::<WindowPresenter>() {
        let handle = presenter.handle.clone();
        // Ends the thread and the surface, before there is a new one.
        drop(presenter);
        if let Some(handle) = handle {
            entity_mut.insert(handle);
        }
    }
}

/// Gives every taken window something to render into.
pub(crate) fn acquire_frames(
    device: Res<RenderDevice>,
    cameras: Query<(&ExtractedFrameGeneration, &ExtractedCamera)>,
    mut windows: Query<(&MainEntity, &mut ExtractedWindow, &mut WindowPresenter)>,
) {
    for (main, mut window, mut presenter) in &mut windows {
        if minimised(&window) {
            continue;
        }
        let generated = cameras
            .iter()
            .filter(|(_, camera)| is_window(camera, main))
            .map(|(generation, _)| generation.generated_frames())
            .max()
            .unwrap_or(0);
        let size = UVec2::new(window.physical_width, window.physical_height);
        presenter.ensure_slots(device.wgpu_device(), size, generated);
        if presenter.book.current.is_none() {
            presenter.collect_slots();
            presenter.book.start();
        }
        let view = presenter.current().map(|(frame, _)| frame.srgb.clone());
        window.swap_chain_texture_view = view.map(Into::into);
        window.swap_chain_texture_format = Some(Rgba8Unorm);
        window.swap_chain_texture_view_format = Some(FRAME_VIEW_FORMAT);
    }
}

/// Holds the next frame's work back until what was presented before is copied to the screen.
pub(crate) fn wait_for_copies(mut windows: Query<&mut WindowPresenter>) {
    for mut presenter in &mut windows {
        presenter.wait_for_copies();
    }
}

pub(crate) fn is_window(camera: &ExtractedCamera, window: &MainEntity) -> bool {
    matches!(
        &camera.target,
        Some(NormalizedRenderTarget::Window(target)) if target.entity() == window.id()
    )
}

/// Drops everything that presents to a window, Bevy's surfaces too, which are all of another device.
/// Bevy makes new ones.
pub(crate) fn forget_surfaces(world: &mut World) {
    let mut presented =
        world.query_filtered::<Entity, Or<(With<ExtractedWindow>, With<WindowPresenter>)>>();
    let presented: Vec<Entity> = presented.iter(world).collect();
    for entity in presented {
        release(world, entity);
        let mut entity = world.entity_mut(entity);
        if let Some(mut window) = entity.get_mut::<ExtractedWindow>() {
            window.swap_chain_texture = None;
        }
        entity.remove::<(SurfaceData, TakeoverFailed)>();
    }
    drop_window_views(world);
}

/// Gives up on windows whose thread died, so that Bevy presents again.
pub(crate) fn abandon(world: &mut World, entity: Entity) {
    warn!("the window can no longer be presented, frame generation is off");
    release(world, entity);
    world.entity_mut(entity).insert(TakeoverFailed);
}

/// The mode itself where the surface has it, otherwise the closest that always works.
fn present_mode(wanted: PresentMode, available: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    let (exact, fallback) = match wanted {
        PresentMode::Fifo => (wgpu::PresentMode::Fifo, wgpu::PresentMode::Fifo),
        PresentMode::FifoRelaxed => (wgpu::PresentMode::FifoRelaxed, wgpu::PresentMode::Fifo),
        PresentMode::Mailbox => (wgpu::PresentMode::Mailbox, wgpu::PresentMode::AutoNoVsync),
        PresentMode::Immediate => (wgpu::PresentMode::Immediate, wgpu::PresentMode::AutoNoVsync),
        PresentMode::AutoVsync => return wgpu::PresentMode::AutoVsync,
        PresentMode::AutoNoVsync => return wgpu::PresentMode::AutoNoVsync,
    };
    if available.contains(&exact) {
        exact
    } else {
        fallback
    }
}

fn alpha_mode(mode: CompositeAlphaMode) -> wgpu::CompositeAlphaMode {
    match mode {
        CompositeAlphaMode::Auto => wgpu::CompositeAlphaMode::Auto,
        CompositeAlphaMode::Opaque => wgpu::CompositeAlphaMode::Opaque,
        CompositeAlphaMode::PreMultiplied => wgpu::CompositeAlphaMode::PreMultiplied,
        CompositeAlphaMode::PostMultiplied => wgpu::CompositeAlphaMode::PostMultiplied,
        CompositeAlphaMode::Inherit => wgpu::CompositeAlphaMode::Inherit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dead_thread_is_noticed() {
        let (release, returned) = std::sync::mpsc::channel();
        let mut book = SlotBook::default();
        book.reset(2);
        // Both rendered and handed over.
        let mut given = Vec::new();
        while book.start() {
            given.push(book.hand_over().unwrap());
        }
        assert_eq!(given.len(), 2);
        release.send(given[1]).unwrap();
        assert!(collect(&returned, &mut book));
        assert_eq!(book.free, [given[1].index]);
        // Slow is not dead.
        assert!(book.start());
        book.hand_over();
        assert!(collect(&returned, &mut book));
        assert!(book.free.is_empty());
        // What it was done with before it died is as good as ever.
        release.send(given[0]).unwrap();
        drop(release);
        assert!(collect(&returned, &mut book));
        assert_eq!(book.free, [given[0].index]);
        assert!(book.start());
        assert!(!collect(&returned, &mut book));
    }

    /// The thread may hand back slots of a set that was replaced after a wait for them gave up,
    /// or one twice: none of it may make a slot free that is rendered into or presented.
    #[test]
    fn late_slots_are_not_free_twice() {
        let mut book = SlotBook::default();
        book.reset(2);
        assert!(book.start());
        let old_a = book.hand_over().unwrap();
        assert!(book.start());
        let old_b = book.hand_over().unwrap();
        assert_eq!(book.presented(), 2);
        // A new size: a new set, while the thread still has both old slots.
        book.reset(2);
        assert_eq!(book.presented(), 0);
        assert!(book.start());
        let new = book.hand_over().unwrap();
        assert_eq!(new.index, old_a.index);
        // The old slots come back late: they are no slots of this set.
        assert!(!book.returned(old_a));
        assert!(!book.returned(old_b));
        assert_eq!(book.free.len(), 1);
        assert_eq!(book.presented(), 1);
        // Rendering goes on into the free slots only, never into the one being presented.
        assert!(book.start());
        assert_ne!(book.current, Some(new.index));
        // Back once, and only once.
        assert!(book.returned(new));
        assert!(!book.returned(new));
        assert_eq!(book.free.len() + usize::from(book.current.is_some()), 2);
        assert_eq!(book.presented(), 0);
        // Nothing ever counts more slots than there are.
        let mut book = SlotBook::default();
        book.reset(2);
        for _ in 0..10 {
            assert!(!book.returned(SlotId { set: 1, index: 0 }));
            assert!(!book.returned(SlotId { set: 0, index: 1 }));
            assert!(!book.returned(SlotId { set: 1, index: 7 }));
        }
        assert_eq!(book.free.len(), 2);
    }

    #[test]
    fn a_missing_present_mode_is_replaced() {
        let fifo_only = [wgpu::PresentMode::Fifo];
        assert_eq!(
            present_mode(PresentMode::Mailbox, &fifo_only),
            wgpu::PresentMode::AutoNoVsync
        );
        assert_eq!(
            present_mode(PresentMode::FifoRelaxed, &fifo_only),
            wgpu::PresentMode::Fifo
        );
        assert_eq!(
            present_mode(
                PresentMode::Mailbox,
                &[wgpu::PresentMode::Fifo, wgpu::PresentMode::Mailbox]
            ),
            wgpu::PresentMode::Mailbox
        );
    }
}
