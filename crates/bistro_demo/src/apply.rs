//! Making heavy settings together, without being asked.
//!
//! A change that rebuilds GPU resources (an upscaler and its SDK context,
//! the render size, Solari and its denoiser, frame generation, an AO
//! technique or its resolution, the street cubemap's size, the window and
//! the swapchain) is gathered for a moment before it is made: each press
//! of its row or key starts the wait again, and once the presses stop for
//! [`SETTLE_SECONDS`] every gathered change is made in one frame, what
//! switches something off or makes it smaller first ([`apply_order`]).
//! Nothing asks to be applied and nothing asks to be kept.
//!
//! Browsing the menu, or pressing `U` five times, then costs one rebuild
//! instead of one per press. One such session (an upscaler, its quality,
//! Solari, its denoiser and frame generation flipped quickly, each
//! rebuilding at once) hung the GPU (a driver TDR) and took the desktop
//! with it.
//!
//! The GPU memory gate prices the whole gathered set at once
//! (`GpuMemoryGate::price`). Where it does not fit, nothing of it is made,
//! the menu goes back to what runs, and a line at the foot of the screen
//! says why for a few seconds.
//!
//! Capture plans and benchmarks set what they need directly on the camera
//! and the resources (`capture.rs`, `bench.rs`): none of this is in their
//! way. `BISTRO_MENU_FUZZ=...,immediate` makes each change at once, without
//! the wait, to stress the renderer ([`ApplyMode`]).

use bevy::{
    ecs::system::SystemParam,
    picking::Pickable,
    prelude::*,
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
    settings::{PANEL_BG, PANEL_BORDER, WARN_COLOR},
    street_probe::ReflectionResolution,
};

/// How long after the last press the gathered changes are made.
pub(crate) const SETTLE_SECONDS: f64 = 0.4;

/// How long the line that says why a change was not made stays up.
const NOTICE_SECONDS: f64 = 6.0;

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
    /// A press since the wait last started: it starts again.
    pressed: bool,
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
        self.pressed = true;
    }

    /// Nothing staged.
    pub(crate) fn clear(&mut self) {
        self.fields.clear();
        self.target = None;
        self.pressed = false;
    }

    /// `field` is no longer staged: it was set another way.
    pub(crate) fn unstage(&mut self, field: Field) {
        self.fields.retain(|staged| *staged != field);
        if self.fields.is_empty() {
            self.target = None;
        }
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

/// When the staged set is made: [`SETTLE_SECONDS`] after the last press.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub(crate) struct SettleClock {
    /// The last press (real time, seconds).
    last_press: f64,
}

/// Why the last set was not made, and until when that is shown.
#[derive(Resource, Clone, Debug, Default)]
pub(crate) struct ApplyNotice {
    pub text: String,
    pub until: f64,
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

/// An Apply happened.
#[derive(Message, Clone, Copy, Debug)]
pub(crate) struct Applied;

pub(crate) struct ApplyPlugin;

impl Plugin for ApplyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Staged>()
            .init_resource::<ApplyMode>()
            .init_resource::<ApplyCheck>()
            .init_resource::<SettleClock>()
            .init_resource::<ApplyNotice>()
            .add_message::<Applied>()
            .add_systems(Startup, spawn_notice)
            .add_systems(Update, (check_staged, apply_staged, update_notice).chain());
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

/// Makes the staged set once the presses have stopped for
/// [`SETTLE_SECONDS`] (at once in [`ApplyMode::immediate`]), in
/// [`apply_order`]. A set that does not fit in GPU memory is dropped, and
/// [`ApplyNotice`] says why.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_staged(
    mut staged: ResMut<Staged>,
    mode: Res<ApplyMode>,
    check: Res<ApplyCheck>,
    mut world: HeavyWorld,
    mut clock: ResMut<SettleClock>,
    mut notice: ResMut<ApplyNotice>,
    time: Res<Time<Real>>,
    mut applied: MessageWriter<Applied>,
) {
    let now = time.elapsed_secs_f64();
    if staged.pressed {
        staged.pressed = false;
        clock.last_press = now;
    }
    if staged.is_empty() {
        return;
    }
    if !mode.immediate {
        if now - clock.last_press < SETTLE_SECONDS {
            return;
        }
        if let Some(refusal) = &check.refusal {
            warn!("settings: not made, {refusal}");
            *notice = ApplyNotice {
                text: format!("Not changed: it does not fit in GPU memory. {refusal}"),
                until: now + NOTICE_SECONDS,
            };
            staged.clear();
            return;
        }
    }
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
    staged.clear();
    applied.write(Applied);
}

// --- The notice -----------------------------------------------------------

/// The line at the foot of the screen that says why a change was not made.
#[derive(Component)]
struct NoticePanel;

#[derive(Component)]
struct NoticeText;

fn spawn_notice(mut commands: Commands) {
    // Bottom centre, over the scene and the menus. Nothing in it is a button.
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
                NoticePanel,
                Node {
                    padding: UiRect::all(px(10.0)),
                    border: UiRect::all(px(1.0)),
                    border_radius: BorderRadius::all(px(8.0)),
                    max_width: px(480.0),
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor::all(PANEL_BORDER),
                Pickable::IGNORE,
            ))
            .with_children(|panel| {
                panel.spawn((
                    NoticeText,
                    Text::new(""),
                    TextFont::from_font_size(9.5),
                    TextColor(WARN_COLOR),
                    Pickable::IGNORE,
                ));
            });
        });
}

fn update_notice(
    notice: Res<ApplyNotice>,
    time: Res<Time<Real>>,
    mut panels: Query<&mut Node, With<NoticePanel>>,
    mut texts: Query<&mut Text, With<NoticeText>>,
) {
    let shown = time.elapsed_secs_f64() < notice.until;
    let wanted = if shown { Display::Flex } else { Display::None };
    for mut node in &mut panels {
        if node.display != wanted {
            node.display = wanted;
        }
    }
    if shown {
        for mut text in &mut texts {
            if text.0 != notice.text {
                text.0 = notice.text.clone();
            }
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

    /// The headless world the apply systems run in: a camera, a window, the
    /// resources.
    pub(crate) fn apply_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Staged>()
            .init_resource::<ApplyMode>()
            .init_resource::<ApplyCheck>()
            .init_resource::<SettleClock>()
            .init_resource::<ApplyNotice>()
            .init_resource::<Presentation>()
            .init_resource::<DisplayState>()
            .init_resource::<ReflectionResolution>()
            .add_message::<Applied>()
            .add_systems(Update, apply_staged);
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

    /// Updates until `seconds` of real time have passed.
    fn update_for(app: &mut App, seconds: f64) {
        let started = std::time::Instant::now();
        while started.elapsed().as_secs_f64() < seconds {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn changes_are_made_together_once_the_presses_stop_without_asking() {
        let mut app = apply_app();
        let running = running_in(&mut app);
        let mut target = running;
        target.upscaler = UpscalerTechnique::Fsr31;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        app.update();
        // A second press inside the wait: it starts again, and nothing is
        // made in between.
        target.lighting = LightingTechnique::Solari;
        target.vsync = false;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        app.update();
        assert_eq!(features_in(&mut app).upscaler, UpscalerTechnique::Off);
        update_for(&mut app, SETTLE_SECONDS + 0.2);
        let features = features_in(&mut app);
        assert_eq!(features.upscaler, UpscalerTechnique::Fsr31);
        assert_eq!(features.lighting, LightingTechnique::Solari);
        // A display change is made like any other, and stays.
        assert!(!app.world().resource::<Presentation>().vsync);
        assert!(app.world().resource::<Staged>().is_empty());
        update_for(&mut app, 0.2);
        assert!(!app.world().resource::<Presentation>().vsync);
    }

    #[test]
    fn a_set_that_does_not_fit_is_dropped_and_says_why() {
        let mut app = apply_app();
        let running = running_in(&mut app);
        let mut target = running;
        target.lighting = LightingTechnique::Solari;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);
        app.world_mut().resource_mut::<ApplyCheck>().refusal =
            Some("Solari: needs about 1.6 GB of GPU memory; 0.4 GB free".into());
        update_for(&mut app, SETTLE_SECONDS + 0.2);
        assert_eq!(features_in(&mut app).lighting, LightingTechnique::Raster);
        // The menu goes back to what runs, and the line says why.
        assert!(app.world().resource::<Staged>().is_empty());
        assert!(
            app.world()
                .resource::<ApplyNotice>()
                .text
                .contains("1.6 GB")
        );
    }

    #[test]
    fn immediate_mode_makes_each_change_at_once() {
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
    }
}
