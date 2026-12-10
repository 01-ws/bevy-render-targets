//! Applying heavy settings together, and keeping a display change only once
//! it is confirmed.
//!
//! A change that rebuilds GPU resources (an upscaler and its SDK context,
//! the render size, Solari and its denoiser, frame generation, an AO
//! technique or its resolution, the street cubemap's size, the window and
//! the swapchain) is not made when its row or key is pressed: it is staged.
//! The menu shows the staged value next to the running one, and a panel at
//! the bottom of the screen lists what is staged, with **Apply** and
//! **Revert**. The GPU memory gate prices the whole staged set at once
//! (`GpuMemoryGate::price`); where it does not fit, Apply says why and stays
//! off. Apply makes every staged change in one frame, what switches
//! something off or makes it smaller first ([`apply_order`]).
//!
//! Browsing the menu, or pressing `U` five times, then costs one rebuild
//! instead of one per press. One such session (an upscaler, its quality,
//! Solari, its denoiser and frame generation flipped quickly, each
//! rebuilding at once) hung the GPU (a driver TDR) and took the desktop
//! with it.
//!
//! A display change (window mode, vsync) is kept only once confirmed:
//! after Apply, "Keep these display settings? Reverting in 15 s" with Keep
//! and Revert; no answer puts the display back as it was.
//!
//! Capture plans and benchmarks set what they need directly on the camera
//! and the resources (`capture.rs`, `bench.rs`): none of this is in their
//! way. `BISTRO_MENU_FUZZ=...,immediate` applies each change at once, as
//! before staging, to stress the renderer ([`ApplyMode`]).

use bevy::{
    ecs::system::SystemParam,
    picking::{Pickable, hover::Hovered},
    prelude::*,
    ui::Pressed,
    ui_widgets::{Activate, Button as UiButton},
    window::{Monitor, PrimaryMonitor, PrimaryWindow},
};
use bevy_cortao::Cortao;
use bevy_render_targets::{
    AoTechnique, GpuMemoryGate, LightingTechnique, RenderFeatures, SolariDenoiser, UpscalerQuality,
    UpscalerTechnique, gpu_memory::costs::ratio,
};

use crate::{
    DisplayState, MainView,
    display::Presentation,
    is_fullscreen, set_fullscreen,
    settings::{
        HINT_COLOR, LABEL_COLOR, OK_COLOR, PANEL_BG, PANEL_BORDER, PASS_BORDER, PASS_IDLE,
        VALUE_COLOR, WARN_COLOR, style_button,
    },
    street_probe::ReflectionResolution,
};

/// How long a display change waits to be confirmed before it is reverted.
pub(crate) const CONFIRM_SECONDS: f64 = 15.0;

/// A heavy setting: changing it rebuilds GPU resources, so it is staged and
/// applied with the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Field {
    /// The upscaler (and its SDK context: DLSS, XeSS, FSR).
    Upscaler,
    /// The render size, and every target at it.
    UpscalerQuality,
    FrameGeneration,
    /// The AO technique: its targets and pipelines.
    Ao,
    /// Half or full resolution: the AO targets' size.
    CacaoResolution,
    HbaoResolution,
    CortaoResolution,
    /// Solari: its scene and working set (about 1 to 2 GB).
    Lighting,
    Denoiser,
    /// ReSTIR's reservoirs.
    Restir,
    /// The street cubemap's size (up to 200 MB with its filtered copy).
    ReflectionResolution,
    /// The window's mode: the output size, and the swapchain.
    Fullscreen,
    /// The present mode: the swapchain is made again.
    Vsync,
}

impl Field {
    pub(crate) const ALL: [Self; 13] = [
        Self::Upscaler,
        Self::UpscalerQuality,
        Self::FrameGeneration,
        Self::Ao,
        Self::CacaoResolution,
        Self::HbaoResolution,
        Self::CortaoResolution,
        Self::Lighting,
        Self::Denoiser,
        Self::Restir,
        Self::ReflectionResolution,
        Self::Fullscreen,
        Self::Vsync,
    ];

    /// The menu's name for it.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Upscaler => "Anti-aliasing",
            Self::UpscalerQuality => "Upscaler quality",
            Self::FrameGeneration => "Frame generation",
            Self::Ao => "Ambient occlusion",
            Self::CacaoResolution => "CACAO resolution",
            Self::HbaoResolution => "HBAO resolution",
            Self::CortaoResolution => "CORTAO resolution",
            Self::Lighting => "Lighting",
            Self::Denoiser => "Denoiser",
            Self::Restir => "ReSTIR",
            Self::ReflectionResolution => "Reflection resolution",
            Self::Fullscreen => "Window",
            Self::Vsync => "VSync",
        }
    }

    /// A display change: kept only once confirmed.
    pub(crate) fn display(self) -> bool {
        matches!(self, Self::Fullscreen | Self::Vsync)
    }
}

/// The heavy settings' values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Heavy {
    pub upscaler: UpscalerTechnique,
    pub upscaler_quality: UpscalerQuality,
    pub frame_generation: bool,
    pub ao: AoTechnique,
    pub cacao_half: bool,
    pub hbao_half: bool,
    pub cortao_half: bool,
    pub lighting: LightingTechnique,
    pub denoiser: SolariDenoiser,
    pub restir: bool,
    pub reflection_percent: f32,
    pub fullscreen: bool,
    pub vsync: bool,
}

impl Heavy {
    /// What runs: read from the camera, the cubemap's setting, the
    /// presentation and the window.
    pub(crate) fn of(
        features: &RenderFeatures,
        cortao: &Cortao,
        reflection_percent: f32,
        fullscreen: bool,
        vsync: bool,
    ) -> Self {
        Self {
            upscaler: features.upscaler,
            upscaler_quality: features.upscaler_quality,
            frame_generation: features.frame_generation,
            ao: features.ao,
            cacao_half: features.cacao_half_resolution,
            hbao_half: features.hbao_half_resolution,
            cortao_half: cortao.half_resolution,
            lighting: features.lighting,
            denoiser: features.solari_denoiser,
            restir: features.solari_restir,
            reflection_percent,
            fullscreen,
            vsync,
        }
    }

    pub(crate) fn differs(&self, other: &Self, field: Field) -> bool {
        match field {
            Field::Upscaler => self.upscaler != other.upscaler,
            Field::UpscalerQuality => self.upscaler_quality != other.upscaler_quality,
            Field::FrameGeneration => self.frame_generation != other.frame_generation,
            Field::Ao => self.ao != other.ao,
            Field::CacaoResolution => self.cacao_half != other.cacao_half,
            Field::HbaoResolution => self.hbao_half != other.hbao_half,
            Field::CortaoResolution => self.cortao_half != other.cortao_half,
            Field::Lighting => self.lighting != other.lighting,
            Field::Denoiser => self.denoiser != other.denoiser,
            Field::Restir => self.restir != other.restir,
            Field::ReflectionResolution => {
                (self.reflection_percent - other.reflection_percent).abs() > 0.01
            }
            Field::Fullscreen => self.fullscreen != other.fullscreen,
            Field::Vsync => self.vsync != other.vsync,
        }
    }

    /// Takes `field` from `from`.
    pub(crate) fn copy(&mut self, from: &Self, field: Field) {
        match field {
            Field::Upscaler => self.upscaler = from.upscaler,
            Field::UpscalerQuality => self.upscaler_quality = from.upscaler_quality,
            Field::FrameGeneration => self.frame_generation = from.frame_generation,
            Field::Ao => self.ao = from.ao,
            Field::CacaoResolution => self.cacao_half = from.cacao_half,
            Field::HbaoResolution => self.hbao_half = from.hbao_half,
            Field::CortaoResolution => self.cortao_half = from.cortao_half,
            Field::Lighting => self.lighting = from.lighting,
            Field::Denoiser => self.denoiser = from.denoiser,
            Field::Restir => self.restir = from.restir,
            Field::ReflectionResolution => self.reflection_percent = from.reflection_percent,
            Field::Fullscreen => self.fullscreen = from.fullscreen,
            Field::Vsync => self.vsync = from.vsync,
        }
    }

    /// `field`'s value as the menu names it.
    pub(crate) fn text(&self, field: Field) -> String {
        let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();
        let half = |half: bool| if half { "Half" } else { "Full" }.to_string();
        match field {
            Field::Upscaler => match self.upscaler {
                UpscalerTechnique::Off => "TAA".into(),
                technique => technique.label().into(),
            },
            Field::UpscalerQuality => self.upscaler_quality.label().into(),
            Field::FrameGeneration => on_off(self.frame_generation),
            Field::Ao => match self.ao {
                AoTechnique::BevyVbao => "VBAO".into(),
                technique => technique.label().into(),
            },
            Field::CacaoResolution => half(self.cacao_half),
            Field::HbaoResolution => half(self.hbao_half),
            Field::CortaoResolution => half(self.cortao_half),
            Field::Lighting => self.lighting.label().into(),
            Field::Denoiser => self.denoiser.label().into(),
            Field::Restir => on_off(self.restir),
            Field::ReflectionResolution => format!("{:.0}%", self.reflection_percent),
            Field::Fullscreen => if self.fullscreen {
                "Fullscreen"
            } else {
                "Windowed"
            }
            .into(),
            Field::Vsync => on_off(self.vsync),
        }
    }

    /// Whether going from `from` to `self` in `field` switches something off
    /// or makes it smaller: those go first.
    fn releases(&self, from: &Self, field: Field) -> bool {
        match field {
            Field::FrameGeneration => !self.frame_generation,
            Field::Denoiser => self.denoiser == SolariDenoiser::None,
            Field::Restir => !self.restir,
            Field::Lighting => self.lighting == LightingTechnique::Raster,
            Field::Upscaler => self.upscaler == UpscalerTechnique::Off,
            // A larger ratio renders fewer pixels.
            Field::UpscalerQuality => ratio(self.upscaler_quality) > ratio(from.upscaler_quality),
            Field::Ao => self.ao == AoTechnique::Off,
            Field::CacaoResolution => self.cacao_half,
            Field::HbaoResolution => self.hbao_half,
            Field::CortaoResolution => self.cortao_half,
            Field::ReflectionResolution => self.reflection_percent < from.reflection_percent,
            // A window is smaller than the screen.
            Field::Fullscreen => !self.fullscreen,
            Field::Vsync => false,
        }
    }

    /// The camera's features with these values (the rest as `features` has
    /// them): what the gate prices.
    pub(crate) fn features(&self, features: &RenderFeatures) -> RenderFeatures {
        RenderFeatures {
            upscaler: self.upscaler,
            upscaler_quality: self.upscaler_quality,
            frame_generation: self.frame_generation,
            ao: self.ao,
            cacao_half_resolution: self.cacao_half,
            hbao_half_resolution: self.hbao_half,
            lighting: self.lighting,
            solari_denoiser: self.denoiser,
            solari_restir: self.restir,
            ..features.clone()
        }
    }
}

/// The order Apply makes the changes in: first what switches something off
/// or makes it smaller (frame generation before the upscaler it runs on, the
/// denoiser before Solari), then what switches on (Solari before its
/// denoiser, the upscaler before its quality and frame generation), then a
/// window that grows, then vsync. Everything lands in the same frame; the
/// order keeps every step in between one that could run.
pub(crate) fn apply_order(fields: &[Field], from: &Heavy, to: &Heavy) -> Vec<Field> {
    const OFF: [Field; 12] = [
        Field::FrameGeneration,
        Field::Denoiser,
        Field::Restir,
        Field::Lighting,
        Field::Upscaler,
        Field::UpscalerQuality,
        Field::Ao,
        Field::CacaoResolution,
        Field::HbaoResolution,
        Field::CortaoResolution,
        Field::ReflectionResolution,
        Field::Fullscreen,
    ];
    const ON: [Field; 13] = [
        Field::Lighting,
        Field::Restir,
        Field::Denoiser,
        Field::Upscaler,
        Field::UpscalerQuality,
        Field::FrameGeneration,
        Field::Ao,
        Field::CacaoResolution,
        Field::HbaoResolution,
        Field::CortaoResolution,
        Field::ReflectionResolution,
        Field::Fullscreen,
        Field::Vsync,
    ];
    let staged = |field: &Field| fields.contains(field);
    let off = OFF
        .into_iter()
        .filter(|field| staged(field) && to.releases(from, *field));
    let on = ON
        .into_iter()
        .filter(|field| staged(field) && !to.releases(from, *field));
    off.chain(on).collect()
}

/// What is staged: the heavy settings that differ from what runs, and the
/// values they are to take.
#[derive(Resource, Clone, Debug, Default)]
pub(crate) struct Staged {
    target: Option<Heavy>,
    fields: Vec<Field>,
    /// Apply was pressed (or `Enter`, Restore, the menu fuzz).
    apply_requested: bool,
}

impl Staged {
    pub(crate) fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub(crate) fn fields(&self) -> &[Field] {
        &self.fields
    }

    pub(crate) fn contains(&self, field: Field) -> bool {
        self.fields.contains(&field)
    }

    /// What runs with the staged values in place: what the menu shows, and
    /// where the arrows and keys step on from.
    pub(crate) fn overlay(&self, running: &Heavy) -> Heavy {
        let mut overlay = *running;
        if let Some(target) = &self.target {
            for field in &self.fields {
                overlay.copy(target, *field);
            }
        }
        overlay
    }

    /// Stages `target`: every field that differs from what runs. A field
    /// stepped back to what runs is no longer staged.
    pub(crate) fn stage(&mut self, target: Heavy, running: &Heavy) {
        self.fields = Field::ALL
            .into_iter()
            .filter(|field| target.differs(running, *field))
            .collect();
        self.target = (!self.fields.is_empty()).then_some(target);
    }

    /// Revert: nothing staged.
    pub(crate) fn clear(&mut self) {
        self.fields.clear();
        self.target = None;
        self.apply_requested = false;
    }

    pub(crate) fn request_apply(&mut self) {
        self.apply_requested = true;
    }
}

/// Whether heavy changes wait for Apply (the default) or are made at once
/// (`BISTRO_MENU_FUZZ=...,immediate`, to stress the renderer as before
/// staging).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ApplyMode {
    pub immediate: bool,
}

/// The GPU memory gate's price of the whole staged set: why it does not
/// fit, if it does not.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ApplyCheck {
    pub refusal: Option<String>,
}

/// Prices the staged set, every field at once, with `price` (the gate's
/// [`GpuMemoryGate::price`] for the camera): `None` when it fits.
/// `output_pixels` is the output size the set will run at, where the window
/// changes.
pub(crate) fn price_staged(
    staged: &Staged,
    running_features: &RenderFeatures,
    running: &Heavy,
    output_pixels: Option<u64>,
    price: impl FnOnce(&RenderFeatures, Option<u64>) -> Result<u64, String>,
) -> Option<String> {
    if staged.is_empty() {
        return None;
    }
    let target = staged.overlay(running).features(running_features);
    price(&target, output_pixels).err()
}

/// A display change waiting to be kept, and what to put back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Confirming {
    /// The display as it was before Apply.
    pub previous: Heavy,
    /// The display fields Apply changed.
    pub fullscreen: bool,
    pub vsync: bool,
    /// When it is reverted (real time, seconds).
    pub deadline: f64,
}

/// The display confirmation, while it is open.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub(crate) struct DisplayConfirm(pub Option<Confirming>);

impl DisplayConfirm {
    /// What the display is to be saved as: what was confirmed, not what is
    /// on trial.
    pub(crate) fn confirmed(&self, mut running: Heavy) -> Heavy {
        if let Some(confirming) = &self.0 {
            if confirming.fullscreen {
                running.fullscreen = confirming.previous.fullscreen;
            }
            if confirming.vsync {
                running.vsync = confirming.previous.vsync;
            }
        }
        running
    }
}

/// What a press of Keep or Revert, or the timer, asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmAnswer {
    Keep,
    Revert,
}

/// The confirmation's decision at `now`: the answer given, or Revert once
/// the deadline has passed.
pub(crate) fn confirm_outcome(
    confirming: &Confirming,
    answer: Option<ConfirmAnswer>,
    now: f64,
) -> Option<ConfirmAnswer> {
    answer.or((now >= confirming.deadline).then_some(ConfirmAnswer::Revert))
}

/// The heavy settings' homes in the world, to read what runs and to write.
#[derive(SystemParam)]
pub(crate) struct HeavyWorld<'w, 's> {
    cameras: Query<'w, 's, (Entity, &'static mut RenderFeatures, &'static mut Cortao), MainView>,
    reflection: Option<ResMut<'w, ReflectionResolution>>,
    presentation: ResMut<'w, Presentation>,
    windows: Query<'w, 's, &'static mut Window, With<PrimaryWindow>>,
    display: ResMut<'w, DisplayState>,
}

impl HeavyWorld<'_, '_> {
    /// What runs; `None` before the camera is there.
    pub(crate) fn running(&self) -> Option<Heavy> {
        let (_, features, cortao) = self.cameras.single().ok()?;
        Some(Heavy::of(
            features,
            cortao,
            self.reflection
                .as_deref()
                .map_or(100.0, |reflection| reflection.percent),
            self.windows.single().is_ok_and(is_fullscreen),
            self.presentation.vsync,
        ))
    }

    /// Makes `fields` take their values from `to`, in that order.
    pub(crate) fn write(&mut self, fields: &[Field], to: &Heavy) {
        for field in fields {
            match field {
                Field::ReflectionResolution => {
                    if let Some(reflection) = self.reflection.as_mut() {
                        reflection.percent = to.reflection_percent;
                    }
                }
                Field::Fullscreen => {
                    if let Ok(mut window) = self.windows.single_mut() {
                        set_fullscreen(&mut window, &mut self.display, to.fullscreen);
                    }
                }
                Field::Vsync => self.presentation.vsync = to.vsync,
                Field::CortaoResolution => {
                    if let Ok((_, _, mut cortao)) = self.cameras.single_mut() {
                        cortao.half_resolution = to.cortao_half;
                    }
                }
                field => {
                    if let Ok((_, mut features, _)) = self.cameras.single_mut() {
                        write_feature(&mut features, *field, to);
                    }
                }
            }
        }
    }
}

/// Writes one of the camera's [`RenderFeatures`] fields.
fn write_feature(features: &mut RenderFeatures, field: Field, to: &Heavy) {
    match field {
        Field::Upscaler => features.upscaler = to.upscaler,
        Field::UpscalerQuality => features.upscaler_quality = to.upscaler_quality,
        Field::FrameGeneration => features.frame_generation = to.frame_generation,
        Field::Ao => features.ao = to.ao,
        Field::CacaoResolution => features.cacao_half_resolution = to.cacao_half,
        Field::HbaoResolution => features.hbao_half_resolution = to.hbao_half,
        Field::Lighting => features.lighting = to.lighting,
        Field::Denoiser => features.solari_denoiser = to.denoiser,
        Field::Restir => features.solari_restir = to.restir,
        Field::CortaoResolution
        | Field::ReflectionResolution
        | Field::Fullscreen
        | Field::Vsync => {}
    }
}

/// The same, to read.
#[derive(SystemParam)]
pub(crate) struct HeavyRead<'w, 's> {
    cameras: Query<'w, 's, (&'static RenderFeatures, &'static Cortao), MainView>,
    reflection: Option<Res<'w, ReflectionResolution>>,
    presentation: Res<'w, Presentation>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

impl HeavyRead<'_, '_> {
    pub(crate) fn running(&self) -> Option<Heavy> {
        let (features, cortao) = self.cameras.single().ok()?;
        Some(Heavy::of(
            features,
            cortao,
            self.reflection
                .as_deref()
                .map_or(100.0, |reflection| reflection.percent),
            self.windows.single().is_ok_and(is_fullscreen),
            self.presentation.vsync,
        ))
    }
}

/// An Apply happened: the safe-mode notice goes and saving resumes
/// (`persist.rs`).
#[derive(Message, Clone, Copy, Debug)]
pub(crate) struct Applied;

pub(crate) struct ApplyPlugin;

impl Plugin for ApplyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Staged>()
            .init_resource::<ApplyMode>()
            .init_resource::<ApplyCheck>()
            .init_resource::<DisplayConfirm>()
            .add_message::<Applied>()
            .add_message::<ConfirmMessage>()
            .add_systems(Startup, spawn_panels)
            .add_systems(
                Update,
                (check_staged, apply_staged, run_confirm, update_panels).chain(),
            )
            .add_observer(on_panel_button);
    }
}

/// Prices the staged set every frame: what is free changes.
fn check_staged(
    staged: Res<Staged>,
    heavy: HeavyRead,
    cameras: Query<(Entity, &RenderFeatures), MainView>,
    memory: Option<Res<GpuMemoryGate>>,
    display: Res<DisplayState>,
    monitors: Query<&Monitor, With<PrimaryMonitor>>,
    mut check: ResMut<ApplyCheck>,
) {
    let refusal = (|| {
        let running = heavy.running()?;
        let (camera, features) = cameras.single().ok()?;
        let memory = memory.as_deref()?;
        // The output the set runs at, where the window changes.
        let output = staged.contains(Field::Fullscreen).then(|| {
            output_pixels(
                staged.overlay(&running).fullscreen,
                monitors.single().ok(),
                &display,
            )
        });
        price_staged(
            &staged,
            features,
            &running,
            output.flatten(),
            |to, output| {
                memory
                    .price(camera, to, output)
                    .map_err(|refusal| refusal.to_string())
            },
        )
    })();
    if check.refusal != refusal {
        check.refusal = refusal;
    }
}

/// The output's pixels once the window is `fullscreen` (the primary
/// monitor's size) or windowed (its size before it went fullscreen): what
/// the gate prices a window change at.
pub(crate) fn output_pixels(
    fullscreen: bool,
    monitor: Option<&Monitor>,
    display: &DisplayState,
) -> Option<u64> {
    if fullscreen {
        monitor
            .map(|monitor| u64::from(monitor.physical_width) * u64::from(monitor.physical_height))
    } else {
        display
            .windowed_size()
            .map(|size| size.x as u64 * size.y as u64)
    }
}

/// Applies the staged set when asked (at once in [`ApplyMode::immediate`]),
/// in [`apply_order`], and opens the display confirmation for a display
/// change.
pub(crate) fn apply_staged(
    mut staged: ResMut<Staged>,
    mode: Res<ApplyMode>,
    check: Res<ApplyCheck>,
    mut world: HeavyWorld,
    mut confirm: ResMut<DisplayConfirm>,
    time: Res<Time<Real>>,
    mut applied: MessageWriter<Applied>,
) {
    if staged.is_empty() {
        staged.apply_requested = false;
        return;
    }
    if !(mode.immediate || staged.apply_requested) {
        return;
    }
    if !mode.immediate {
        // One display change on trial at a time. A request made while the
        // confirmation is open waits for it: the press (or a safe-mode
        // Restore) is not lost.
        if confirm.0.is_some() {
            return;
        }
        if let Some(refusal) = &check.refusal {
            warn!("settings: not applied, {refusal}");
            // The set cannot run while it is refused: drop the request so
            // the warning is not repeated every frame.
            staged.apply_requested = false;
            return;
        }
    }
    staged.apply_requested = false;
    let Some(running) = world.running() else {
        return;
    };
    let target = staged.overlay(&running);
    let order = apply_order(staged.fields(), &running, &target);
    world.write(&order, &target);
    info!(
        "settings: applied {}",
        order
            .iter()
            .map(|field| format!(
                "{} {} -> {}",
                field.label(),
                running.text(*field),
                target.text(*field)
            ))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let fullscreen = order.contains(&Field::Fullscreen);
    let vsync = order.contains(&Field::Vsync);
    if !mode.immediate && order.iter().any(|field| field.display()) {
        confirm.0 = Some(Confirming {
            previous: running,
            fullscreen,
            vsync,
            deadline: time.elapsed_secs_f64() + CONFIRM_SECONDS,
        });
    }
    staged.clear();
    applied.write(Applied);
}

fn run_confirm(
    mut confirm: ResMut<DisplayConfirm>,
    mut pressed: Local<Option<ConfirmAnswer>>,
    mut answers: MessageReader<ConfirmMessage>,
    mut world: HeavyWorld,
    time: Res<Time<Real>>,
) {
    for answer in answers.read() {
        *pressed = Some(answer.0);
    }
    let Some(confirming) = confirm.0 else {
        *pressed = None;
        return;
    };
    match confirm_outcome(&confirming, pressed.take(), time.elapsed_secs_f64()) {
        None => {}
        Some(ConfirmAnswer::Keep) => {
            info!("settings: display settings kept");
            confirm.0 = None;
        }
        Some(ConfirmAnswer::Revert) => {
            let fields: Vec<Field> = [
                (confirming.fullscreen, Field::Fullscreen),
                (confirming.vsync, Field::Vsync),
            ]
            .into_iter()
            .filter_map(|(changed, field)| changed.then_some(field))
            .collect();
            world.write(&fields, &confirming.previous);
            info!("settings: display settings reverted");
            confirm.0 = None;
        }
    }
}

/// A press of Keep or Revert.
#[derive(Message, Clone, Copy, Debug)]
pub(crate) struct ConfirmMessage(pub ConfirmAnswer);

// --- The panels ---------------------------------------------------------

/// The bottom panel: what is staged, why it does not fit, Apply and Revert.
#[derive(Component)]
struct ApplyPanel;

#[derive(Component)]
struct StagedList;

#[derive(Component)]
struct StagedReason;

/// The display confirmation, in the middle of the screen.
#[derive(Component)]
struct ConfirmPanel;

#[derive(Component)]
struct ConfirmText;

/// The panels' buttons.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelButton {
    Apply,
    Revert,
    Keep,
    RevertDisplay,
}

fn panel_button(kind: PanelButton, label: &'static str) -> impl Bundle {
    (
        UiButton,
        Hovered::default(),
        kind,
        Node {
            width: px(96.0),
            height: px(24.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border: UiRect::all(px(1.0)),
            border_radius: BorderRadius::all(px(4.0)),
            ..default()
        },
        BackgroundColor(PASS_IDLE),
        BorderColor::all(PASS_BORDER),
        children![(
            Text::new(label),
            TextFont::from_font_size(10.0),
            TextColor(Color::WHITE),
        )],
    )
}

fn spawn_panels(mut commands: Commands) {
    let text = |size: f32, color: Color| (TextFont::from_font_size(size), TextColor(color));
    // Bottom centre, over the scene and the menus.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: px(16.0),
                left: px(0.0),
                right: px(0.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
            GlobalZIndex(20),
        ))
        .with_children(|root| {
            root.spawn((
                ApplyPanel,
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(4.0),
                    padding: UiRect::all(px(10.0)),
                    border: UiRect::all(px(1.0)),
                    border_radius: BorderRadius::all(px(8.0)),
                    max_width: px(420.0),
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor::all(PANEL_BORDER),
            ))
            .with_children(|panel| {
                panel.spawn((Text::new("PENDING CHANGES"), text(9.0, LABEL_COLOR)));
                panel.spawn((StagedList, Text::new(""), text(9.5, VALUE_COLOR)));
                panel.spawn((
                    StagedReason,
                    Text::new(""),
                    text(8.5, WARN_COLOR),
                    Node {
                        display: Display::None,
                        ..default()
                    },
                ));
                panel
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: px(6.0),
                        ..default()
                    })
                    .with_children(|row| {
                        row.spawn(panel_button(PanelButton::Apply, "Apply (Enter)"));
                        row.spawn(panel_button(PanelButton::Revert, "Revert"));
                    });
            });
        });
    // The display confirmation, in the middle.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: px(0.0),
                bottom: px(0.0),
                left: px(0.0),
                right: px(0.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
            GlobalZIndex(30),
        ))
        .with_children(|root| {
            root.spawn((
                ConfirmPanel,
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(10.0),
                    padding: UiRect::all(px(16.0)),
                    border: UiRect::all(px(1.0)),
                    border_radius: BorderRadius::all(px(8.0)),
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor::all(PANEL_BORDER),
            ))
            .with_children(|panel| {
                panel.spawn((ConfirmText, Text::new(""), text(12.0, Color::WHITE)));
                panel
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: px(8.0),
                        ..default()
                    })
                    .with_children(|row| {
                        row.spawn(panel_button(PanelButton::Keep, "Keep"));
                        row.spawn(panel_button(PanelButton::RevertDisplay, "Revert"));
                    });
            });
        });
}

fn on_panel_button(
    activate: On<Activate>,
    buttons: Query<&PanelButton>,
    mut staged: ResMut<Staged>,
    check: Res<ApplyCheck>,
    confirm: Res<DisplayConfirm>,
    mut answers: MessageWriter<ConfirmMessage>,
) {
    let Ok(button) = buttons.get(activate.entity) else {
        return;
    };
    match button {
        // Off while the set does not fit, or a display change is on trial.
        PanelButton::Apply if check.refusal.is_none() && confirm.0.is_none() => {
            staged.request_apply();
        }
        PanelButton::Apply => {}
        PanelButton::Revert => staged.clear(),
        PanelButton::Keep => {
            answers.write(ConfirmMessage(ConfirmAnswer::Keep));
        }
        PanelButton::RevertDisplay => {
            answers.write(ConfirmMessage(ConfirmAnswer::Revert));
        }
    }
}

/// The lines of the staged list: `Anti-aliasing: TAA -> FSR 3.1`.
pub(crate) fn staged_lines(staged: &Staged, running: &Heavy) -> String {
    let target = staged.overlay(running);
    staged
        .fields()
        .iter()
        .map(|field| {
            format!(
                "{}: {} -> {}",
                field.label(),
                running.text(*field),
                target.text(*field)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn update_panels(
    staged: Res<Staged>,
    mode: Res<ApplyMode>,
    check: Res<ApplyCheck>,
    confirm: Res<DisplayConfirm>,
    heavy: HeavyRead,
    time: Res<Time<Real>>,
    mut nodes: Query<
        (&mut Node, Has<ApplyPanel>, Has<StagedReason>),
        Or<(With<ApplyPanel>, With<ConfirmPanel>, With<StagedReason>)>,
    >,
    mut texts: Query<
        (&mut Text, Has<StagedList>, Has<StagedReason>),
        Or<(With<StagedList>, With<StagedReason>, With<ConfirmText>)>,
    >,
    mut buttons: Query<(
        &PanelButton,
        &Hovered,
        Has<Pressed>,
        &mut BackgroundColor,
        &mut BorderColor,
        &Children,
    )>,
    mut labels: Query<&mut TextColor>,
) {
    let running = heavy.running();
    let show_staged = !mode.immediate && !staged.is_empty() && running.is_some();
    let list = running.map_or(String::new(), |running| staged_lines(&staged, &running));
    let reason = check
        .refusal
        .as_ref()
        .map(|refusal| format!("Does not fit in GPU memory: {refusal}"));
    let confirm_line = confirm.0.map(|confirming| {
        let left = (confirming.deadline - time.elapsed_secs_f64())
            .max(0.0)
            .ceil();
        format!("Keep these display settings? Reverting in {left:.0} s")
    });
    let shown = |on: bool| if on { Display::Flex } else { Display::None };
    for (mut node, apply_panel, reason_line) in &mut nodes {
        let wanted = if apply_panel {
            shown(show_staged)
        } else if reason_line {
            shown(reason.is_some())
        } else {
            shown(confirm_line.is_some())
        };
        if node.display != wanted {
            node.display = wanted;
        }
    }
    for (mut text, list_line, reason_line) in &mut texts {
        let wanted = if list_line {
            list.clone()
        } else if reason_line {
            reason.clone().unwrap_or_default()
        } else {
            confirm_line.clone().unwrap_or_default()
        };
        if text.0 != wanted {
            text.0 = wanted;
        }
    }
    let apply_enabled = check.refusal.is_none() && confirm.0.is_none();
    for (button, hovered, pressed, mut background, mut border, children) in &mut buttons {
        let enabled = *button != PanelButton::Apply || apply_enabled;
        style_button(
            &mut background,
            &mut border,
            false,
            enabled && hovered.get(),
            enabled && pressed,
        );
        let color = if enabled { Color::WHITE } else { HINT_COLOR };
        let color = if *button == PanelButton::Apply && enabled {
            OK_COLOR
        } else {
            color
        };
        if let Some(&child) = children.first()
            && let Ok(mut text_color) = labels.get_mut(child)
            && text_color.0 != color
        {
            text_color.0 = color;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Heavy {
        Heavy::of(
            &RenderFeatures::default(),
            &Cortao {
                half_resolution: false,
                ..default()
            },
            100.0,
            false,
            true,
        )
    }

    #[test]
    fn staging_keeps_only_what_differs_from_what_runs() {
        let running = running();
        let mut staged = Staged::default();
        assert!(staged.is_empty());
        let mut target = running;
        target.upscaler = UpscalerTechnique::Fsr31;
        target.frame_generation = true;
        staged.stage(target, &running);
        assert_eq!(staged.fields(), [Field::Upscaler, Field::FrameGeneration]);
        assert_eq!(staged.overlay(&running), target);
        // Stepped back to what runs: no longer staged.
        let mut back = staged.overlay(&running);
        back.frame_generation = false;
        staged.stage(back, &running);
        assert_eq!(staged.fields(), [Field::Upscaler]);
        back.upscaler = running.upscaler;
        staged.stage(back, &running);
        assert!(staged.is_empty());
        assert_eq!(staged.overlay(&running), running);
    }

    #[test]
    fn the_overlay_follows_what_runs_for_what_is_not_staged() {
        let mut running = running();
        let mut staged = Staged::default();
        let mut target = running;
        target.lighting = LightingTechnique::Solari;
        staged.stage(target, &running);
        // A plan (or anything else) changes the AO meanwhile: the overlay
        // shows it; only the staged lighting is taken from the target.
        running.ao = AoTechnique::Hbao;
        let overlay = staged.overlay(&running);
        assert_eq!(overlay.ao, AoTechnique::Hbao);
        assert_eq!(overlay.lighting, LightingTechnique::Solari);
    }

    #[test]
    fn apply_switches_off_before_it_switches_on_and_the_display_goes_last() {
        let mut from = running();
        from.lighting = LightingTechnique::Solari;
        from.denoiser = SolariDenoiser::Svgf;
        from.upscaler = UpscalerTechnique::Fsr31;
        from.frame_generation = true;
        from.upscaler_quality = UpscalerQuality::NativeAa;
        let mut to = from;
        // Off: frame generation, the denoiser, Solari. On: DLSS at
        // Performance (renders fewer pixels: that counts as smaller), a
        // window that goes fullscreen, vsync off.
        to.frame_generation = false;
        to.denoiser = SolariDenoiser::None;
        to.lighting = LightingTechnique::Raster;
        to.upscaler = UpscalerTechnique::Dlss;
        to.upscaler_quality = UpscalerQuality::Performance;
        to.fullscreen = true;
        to.vsync = false;
        to.cortao_half = true;
        let fields: Vec<Field> = Field::ALL
            .into_iter()
            .filter(|field| to.differs(&from, *field))
            .collect();
        assert_eq!(
            apply_order(&fields, &from, &to),
            [
                Field::FrameGeneration,
                Field::Denoiser,
                Field::Lighting,
                Field::UpscalerQuality,
                Field::CortaoResolution,
                Field::Upscaler,
                Field::Fullscreen,
                Field::Vsync,
            ]
        );
        // The other way round: Solari before its denoiser, the upscaler
        // before frame generation, a window that shrinks first.
        let back: Vec<Field> = apply_order(&fields, &to, &from);
        assert_eq!(
            back,
            [
                Field::Fullscreen,
                Field::Lighting,
                Field::Denoiser,
                Field::Upscaler,
                Field::UpscalerQuality,
                Field::FrameGeneration,
                Field::CortaoResolution,
                Field::Vsync,
            ]
        );
        // Every staged field is applied, once.
        assert_eq!(back.len(), fields.len());
    }

    #[test]
    fn the_whole_staged_set_is_priced_in_one_call() {
        let running = running();
        let features = RenderFeatures::default();
        let mut staged = Staged::default();
        // Nothing staged: nothing to price.
        let mut calls = 0;
        assert_eq!(
            price_staged(&staged, &features, &running, None, |_, _| {
                calls += 1;
                Ok(0)
            }),
            None
        );
        assert_eq!(calls, 0);

        let mut target = running;
        target.lighting = LightingTechnique::Solari;
        target.denoiser = SolariDenoiser::Svgf;
        target.upscaler = UpscalerTechnique::Fsr31;
        target.frame_generation = true;
        staged.stage(target, &running);
        let mut priced = Vec::new();
        let refusal = price_staged(
            &staged,
            &features,
            &running,
            Some(3840 * 2160),
            |to, output| {
                priced.push((to.clone(), output));
                Err("Solari: needs about 1.6 GB of GPU memory; 0.4 GB free".into())
            },
        );
        // One call, with every staged change in it, at the new output size.
        assert_eq!(priced.len(), 1);
        let (to, output) = &priced[0];
        assert_eq!(to.lighting, LightingTechnique::Solari);
        assert_eq!(to.solari_denoiser, SolariDenoiser::Svgf);
        assert_eq!(to.upscaler, UpscalerTechnique::Fsr31);
        assert!(to.frame_generation);
        assert_eq!(*output, Some(3840 * 2160));
        assert_eq!(
            refusal.as_deref(),
            Some("Solari: needs about 1.6 GB of GPU memory; 0.4 GB free")
        );
    }

    #[test]
    fn a_display_change_is_reverted_unless_kept_in_time() {
        let confirming = Confirming {
            previous: running(),
            fullscreen: true,
            vsync: false,
            deadline: 15.0,
        };
        assert_eq!(confirm_outcome(&confirming, None, 14.9), None);
        assert_eq!(
            confirm_outcome(&confirming, None, 15.0),
            Some(ConfirmAnswer::Revert)
        );
        assert_eq!(
            confirm_outcome(&confirming, Some(ConfirmAnswer::Keep), 3.0),
            Some(ConfirmAnswer::Keep)
        );
        // What is saved meanwhile is the display as it was.
        let mut trial = running();
        trial.fullscreen = true;
        let confirm = DisplayConfirm(Some(confirming));
        assert!(!confirm.confirmed(trial).fullscreen);
        assert!(DisplayConfirm(None).confirmed(trial).fullscreen);
    }

    #[test]
    fn the_staged_list_names_both_values() {
        let running = running();
        let mut target = running;
        target.upscaler = UpscalerTechnique::Fsr31;
        target.fullscreen = true;
        let mut staged = Staged::default();
        staged.stage(target, &running);
        assert_eq!(
            staged_lines(&staged, &running),
            "Anti-aliasing: TAA -> FSR 3.1\nWindow: Windowed -> Fullscreen"
        );
    }

    /// The headless world the apply systems run in: a camera, a window, the
    /// resources.
    pub(crate) fn apply_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Staged>()
            .init_resource::<ApplyMode>()
            .init_resource::<ApplyCheck>()
            .init_resource::<DisplayConfirm>()
            .init_resource::<Presentation>()
            .init_resource::<DisplayState>()
            .init_resource::<ReflectionResolution>()
            .add_message::<Applied>()
            .add_message::<ConfirmMessage>()
            .add_systems(Update, (apply_staged, run_confirm).chain());
        app.world_mut().spawn((
            Camera3d::default(),
            RenderFeatures::default(),
            Cortao::default(),
        ));
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.update();
        app
    }

    fn running_in(app: &mut App) -> Heavy {
        let mut state: bevy::ecs::system::SystemState<HeavyRead> =
            bevy::ecs::system::SystemState::new(app.world_mut());
        state
            .get(app.world())
            .expect("the parameters")
            .running()
            .expect("a camera")
    }

    fn features_in(app: &mut App) -> RenderFeatures {
        app.world_mut()
            .query::<&RenderFeatures>()
            .single(app.world())
            .expect("a camera")
            .clone()
    }

    #[test]
    fn staged_changes_wait_for_apply_and_land_together() {
        let mut app = apply_app();
        let running = running_in(&mut app);
        let mut target = running;
        target.upscaler = UpscalerTechnique::Fsr31;
        target.lighting = LightingTechnique::Solari;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        for _ in 0..3 {
            app.update();
        }
        // Nothing until Apply.
        assert_eq!(features_in(&mut app).upscaler, UpscalerTechnique::Off);
        app.world_mut().resource_mut::<Staged>().request_apply();
        app.update();
        let features = features_in(&mut app);
        assert_eq!(features.upscaler, UpscalerTechnique::Fsr31);
        assert_eq!(features.lighting, LightingTechnique::Solari);
        assert!(app.world().resource::<Staged>().is_empty());
        // Not a display change: nothing to confirm.
        assert!(app.world().resource::<DisplayConfirm>().0.is_none());
    }

    #[test]
    fn apply_stays_off_while_the_set_does_not_fit() {
        let mut app = apply_app();
        let running = running_in(&mut app);
        let mut target = running;
        target.lighting = LightingTechnique::Solari;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        app.world_mut().resource_mut::<ApplyCheck>().refusal =
            Some("Solari: needs about 1.6 GB of GPU memory; 0.4 GB free".into());
        app.world_mut().resource_mut::<Staged>().request_apply();
        app.update();
        assert_eq!(features_in(&mut app).lighting, LightingTechnique::Raster);
        // Still staged, to apply once it fits.
        assert_eq!(app.world().resource::<Staged>().fields(), [Field::Lighting]);
    }

    #[test]
    fn immediate_mode_applies_without_apply_or_confirmation() {
        let mut app = apply_app();
        app.world_mut().resource_mut::<ApplyMode>().immediate = true;
        let running = running_in(&mut app);
        let mut target = running;
        target.ao = AoTechnique::Hbao;
        target.vsync = false;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        app.update();
        assert_eq!(features_in(&mut app).ao, AoTechnique::Hbao);
        assert!(!app.world().resource::<Presentation>().vsync);
        assert!(app.world().resource::<DisplayConfirm>().0.is_none());
    }

    #[test]
    fn a_display_change_opens_the_confirmation_and_revert_puts_it_back() {
        let mut app = apply_app();
        let running = running_in(&mut app);
        assert!(running.vsync);
        let mut target = running;
        target.vsync = false;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        app.world_mut().resource_mut::<Staged>().request_apply();
        app.update();
        assert!(!app.world().resource::<Presentation>().vsync);
        let confirming = app
            .world()
            .resource::<DisplayConfirm>()
            .0
            .expect("a confirmation");
        assert!(confirming.vsync && !confirming.fullscreen);
        app.world_mut()
            .write_message(ConfirmMessage(ConfirmAnswer::Revert));
        app.update();
        assert!(app.world().resource::<Presentation>().vsync);
        assert!(app.world().resource::<DisplayConfirm>().0.is_none());

        // Kept: it stays.
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        app.world_mut().resource_mut::<Staged>().request_apply();
        app.update();
        app.world_mut()
            .write_message(ConfirmMessage(ConfirmAnswer::Keep));
        app.update();
        assert!(!app.world().resource::<Presentation>().vsync);
        assert!(app.world().resource::<DisplayConfirm>().0.is_none());
    }
}
