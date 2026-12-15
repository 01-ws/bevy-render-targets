//! The demo's menu bar: General, Scene, Graphics, Display and Debug,
//! each a dropdown of settings. A heading opens its menu and closes the one
//! that was open; `H` hides the bar.
//!
//! The menus are built from Bevy's own UI widgets (no egui) so they ship with
//! the same dependency set as the rest of the demo.

use bevy::{
    camera::Exposure,
    camera_controller::free_camera::FreeCameraState,
    ecs::{relationship::RelatedSpawnerCommands, system::SystemParam},
    pbr::ScreenSpaceAmbientOcclusionQualityLevel,
    picking::{Pickable, hover::Hovered},
    post_process::bloom::Bloom,
    prelude::*,
    ui::{Overflow, Pressed},
    ui_widgets::{
        Activate, Button as UiButton, ScrollArea, Slider, SliderPrecision, SliderRange, SliderStep,
        SliderThumb, SliderValue, TrackClick, ValueChange, observe, slider_self_update,
    },
    window::PrimaryWindow,
};
use bevy_cortao::{Cortao, CortaoDisplay};
use bevy_render_targets::{
    AoTechnique, CacaoQuality, GpuMemoryBudget, GpuMemoryGate, HbaoQuality, LightingReasons,
    LightingTechnique, RenderFeatures, RendererCapabilities, SolariDenoiser, SolariDenoiserReasons,
    UpscalerQuality, UpscalerReasons, UpscalerTechnique, active_solari_denoiser,
};

use bevy_render_scatter::{DetailPreset, ScatterDetail};
use bevy_render_weather::{Weather, WeatherKind};
use bevy_water2::{Fills, Water};

use crate::{
    CameraMode, ContactShadowLights, DayNight, PerfKnobs, SceneDetail, SkyRequest, SunLight,
    apply::{ApplyMode, Field, Heavy, HeavyRead, Staged},
    camera_presets,
    clouds::Clouds,
    display::{DebugView, FPS_LIMITS, Presentation},
    is_fullscreen,
    street_probe::ReflectionResolution,
};

pub(crate) const PANEL_BG: Color = Color::srgba(0.025, 0.035, 0.055, 0.94);
pub(crate) const PANEL_BORDER: Color = Color::srgba(0.28, 0.34, 0.44, 0.7);
pub(crate) const LABEL_COLOR: Color = Color::srgb(0.72, 0.78, 0.9);
pub(crate) const VALUE_COLOR: Color = Color::srgb(0.95, 0.82, 0.4);
pub(crate) const HINT_COLOR: Color = Color::srgb(0.52, 0.58, 0.7);
const SLIDER_TRACK: Color = Color::srgb(0.22, 0.25, 0.31);
const SLIDER_THUMB: Color = Color::srgb(0.35, 0.85, 0.95);
pub(crate) const PASS_IDLE: Color = Color::srgb(0.1, 0.12, 0.16);
const PASS_HOVER: Color = Color::srgb(0.2, 0.24, 0.31);
const PASS_SELECTED: Color = Color::srgb(0.12, 0.4, 0.5);
pub(crate) const PASS_BORDER: Color = Color::srgb(0.28, 0.33, 0.4);
const PASS_SELECTED_BORDER: Color = Color::srgb(0.35, 0.85, 1.0);
pub(crate) const WARN_COLOR: Color = Color::srgb(0.95, 0.55, 0.35);
pub(crate) const OK_COLOR: Color = Color::srgb(0.45, 0.9, 0.55);
/// A staged value, waiting for Apply.
pub(crate) const PENDING_COLOR: Color = Color::srgb(1.0, 0.62, 0.15);
const THUMB_SIZE: f32 = 10.0;

/// The sun's placement before a scene puts its own.
pub const DEFAULT_SUN_AZIMUTH: f32 = -43.6;
pub const DEFAULT_SUN_ELEVATION: f32 = 55.0;

/// Sun placement set in the Scene menu. The direction is rebuilt from these
/// two values whenever either slider changes.
#[derive(Resource, Clone, Copy)]
pub struct LightingState {
    pub azimuth_deg: f32,
    pub elevation_deg: f32,
}

impl Default for LightingState {
    fn default() -> Self {
        Self {
            azimuth_deg: DEFAULT_SUN_AZIMUTH,
            elevation_deg: DEFAULT_SUN_ELEVATION,
        }
    }
}

/// Build a transform whose `-Z` points from the sun toward the scene.
pub fn sun_transform(azimuth_deg: f32, elevation_deg: f32) -> Transform {
    let azimuth = azimuth_deg.to_radians();
    let elevation = elevation_deg.to_radians();
    let direction = Vec3::new(
        elevation.cos() * azimuth.sin(),
        elevation.sin(),
        elevation.cos() * azimuth.cos(),
    );
    Transform::from_translation(direction * 50.0).looking_at(Vec3::ZERO, Vec3::Y)
}

/// The menu bar; `H` hides it.
#[derive(Component)]
pub struct SettingsRoot;

/// The menus of the bar, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    /// The camera, and the keys.
    General,
    /// The scene's day, sky, lamps and clouds.
    Scene,
    /// How the picture is made: anti-aliasing, ambient occlusion, lighting,
    /// shadows and detail.
    Graphics,
    /// The window, vsync and the FPS limit.
    Display,
    /// Overlays and passes switched off to see what they add.
    Debug,
}

impl Menu {
    const ALL: [Self; 5] = [
        Self::General,
        Self::Scene,
        Self::Graphics,
        Self::Display,
        Self::Debug,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::General => "GENERAL",
            Self::Scene => "SCENE",
            Self::Graphics => "GRAPHICS",
            Self::Display => "DISPLAY",
            Self::Debug => "DEBUG",
        }
    }
}

/// A menu's heading in the bar: a press opens or closes its dropdown.
#[derive(Component, Clone, Copy)]
struct MenuHeader(Menu);

/// A menu's dropdown, under its heading.
#[derive(Component, Clone, Copy)]
struct MenuDropdown(Menu);

/// The menu that is open, if any. All are closed at the start, unless
/// `BRT_MENU=general|scene|graphics|display|debug` opens one (for
/// screenshots).
#[derive(Resource)]
struct OpenMenu(Option<Menu>);

impl Default for OpenMenu {
    fn default() -> Self {
        let wanted = std::env::var("BRT_MENU").unwrap_or_default();
        Self(
            Menu::ALL
                .into_iter()
                .find(|menu| menu.title().eq_ignore_ascii_case(&wanted)),
        )
    }
}

#[derive(Component, Clone, Copy)]
struct WidgetButton(ButtonKind);

/// What is left as a plain button: things that happen, not settings.
#[derive(Clone, Copy, PartialEq)]
enum ButtonKind {
    SwapDayNight,
    /// A layer of the shown scene, by its place in the scene's list: a
    /// button for each place, shown while the scene has a layer there.
    ToggleLayer(usize),
}

/// The most layers of a scene the Scene menu has buttons for.
const LAYER_BUTTONS: usize = 8;

/// A setting with a few named values. It is one row of a menu: its name,
/// and the current value between two arrows that step through the values.
/// Only what this GPU, driver and graphics API can run (and the application
/// has not locked) is stepped through, as in any game's settings; a row with
/// nothing to choose is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectorKind {
    Upscaler,
    UpscalerQuality,
    FrameGen,
    Ao,
    VbaoQuality,
    CacaoQuality,
    CacaoResolution,
    HbaoQuality,
    HbaoResolution,
    CortaoResolution,
    Lighting,
    Denoiser,
    Restir,
    SunShadows,
    /// High or Low ([`SceneDetail::shadows_high`]).
    ShadowQuality,
    ContactShadows,
    /// Full or Half ([`SceneDetail::lamp_range_full`]).
    LampRange,
    /// On or Off ([`SceneDetail::lamp_shadows`]).
    LampShadows,
    /// High or Low ([`SceneDetail::clouds_high`]).
    CloudQuality,
    Lamps,
    Translucency,
    Clouds,
    CloudShade,
    /// The scene's camera effects (`bevy_render_targets::CameraEffects`), each
    /// on or off: what is out of focus, what moved in the frame, haze round
    /// the view, dark corners, a warmer picture.
    DepthOfField,
    MotionBlur,
    Haze,
    Vignette,
    WarmGrade,
    /// The weather ([`bevy_render_weather::Weather`]).
    Weather,
    /// How much of a scene's scatter is drawn
    /// ([`bevy_render_scatter::ScatterDetail`]).
    ScatterDetail,
    DayCycle,
    AutoExposure,
    Mode,
    StaticCamera,
    /// Fullscreen or windowed.
    WindowMode,
    Vsync,
    FpsLimit,
    /// The Debug menu's rows ([`DebugView`]).
    Stats,
    PlaceReadout,
    BloomPass,
    TransmissionPass,
    StreetReflections,
    /// What CORTAO shows: the picture, or its occlusion or bent normals.
    AoView,
    /// The shown scene's water: its mirror ([`Water::reflect`]) and its
    /// shore ([`Water::shore`]), on or off.
    WaterReflect,
    WaterShore,
}

/// One value of a [`SelectorKind`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
    Upscaler(UpscalerTechnique),
    UpscalerQuality(UpscalerQuality),
    Ao(AoTechnique),
    VbaoQuality(ScreenSpaceAmbientOcclusionQualityLevel),
    CacaoQuality(CacaoQuality),
    HbaoQuality(HbaoQuality),
    Lighting(LightingTechnique),
    Denoiser(SolariDenoiser),
    Contact(ContactShadowLights),
    FpsLimit(Option<u32>),
    AoView(CortaoDisplay),
    Mode(CameraMode),
    Camera(usize),
    Weather(WeatherKind),
    Scatter(DetailPreset),
    /// On or off; for an AO resolution, half or full; for a quality, high
    /// or low.
    Flag(bool),
}

/// Which of the scene's camera effects are on, as the rows show them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct EffectRows {
    depth_of_field: bool,
    motion_blur: bool,
    haze: bool,
    vignette: bool,
    warm: bool,
}

impl EffectRows {
    fn of(effects: &bevy_render_targets::CameraEffects) -> Self {
        Self {
            depth_of_field: effects.depth_of_field.is_some(),
            motion_blur: effects.motion_blur.is_some(),
            haze: effects.air.is_some_and(|air| air.density > 0.0),
            vignette: effects.vignette > 0.0,
            warm: effects.grade.temperature > 0.0,
        }
    }
}

/// What the selectors read: the settings as they are, and what can run.
#[derive(Clone)]
struct PanelState {
    features: RenderFeatures,
    capabilities: RendererCapabilities,
    denoisers: SolariDenoiserReasons,
    /// CORTAO traces one pixel in four.
    cortao_half: bool,
    mode: CameraMode,
    day_cycle: bool,
    /// The scene's quality settings; not there before the scene is set up.
    detail: Option<SceneDetail>,
    knobs: PerfKnobs,
    clouds: bool,
    /// The clouds dim the sun (`Clouds::shade`).
    cloud_shade: bool,
    /// The scene's camera effects that are on.
    effects: EffectRows,
    /// The weather asked for.
    weather: WeatherKind,
    /// The scatter's detail; a detail that is none of the four reads as
    /// the nearest below it.
    scatter: DetailPreset,
    camera: usize,
    presentation: Presentation,
    fullscreen: bool,
    debug: DebugView,
    ao_view: CortaoDisplay,
    /// A pack's probe can have its cubemap (`street_probe::enabled`).
    street_probe: bool,
    /// Upscaler qualities that render more pixels than fit in the GPU's
    /// memory (`GpuMemoryGate`): not offered.
    quality_refused: Vec<UpscalerQuality>,
    /// The quality the camera runs at when the one it asks for did not fit.
    quality_held: Option<UpscalerQuality>,
    /// The probe cubemap's size, in percent of the view's height.
    reflection_percent: f32,
    /// The shown scene's water (a sheet that does not fill); `None`
    /// without any.
    water: Option<WaterRows>,
}

/// The water's switches, as the Water rows show them (the first sheet's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WaterRows {
    reflect: bool,
    shore: bool,
}

impl WaterRows {
    fn of<'a>(mut waters: impl Iterator<Item = &'a Water>) -> Option<Self> {
        waters.next().map(|water| Self {
            reflect: water.reflect,
            shore: water.shore,
        })
    }
}

impl PanelState {
    /// The heavy settings in this state.
    fn heavy(&self) -> Heavy {
        Heavy {
            upscaler: self.features.upscaler,
            upscaler_quality: self.features.upscaler_quality,
            frame_generation: self.features.frame_generation,
            ao: self.features.ao,
            cacao_half: self.features.cacao_half_resolution,
            hbao_half: self.features.hbao_half_resolution,
            cortao_half: self.cortao_half,
            lighting: self.features.lighting,
            denoiser: self.features.solari_denoiser,
            restir: self.features.solari_restir,
            reflection_percent: self.reflection_percent,
            fullscreen: self.fullscreen,
            vsync: self.presentation.vsync,
        }
    }

    /// This state with `heavy`'s values: what runs once the staged set is
    /// applied. The menu shows it, and the arrows step on from it.
    fn with_heavy(&self, heavy: &Heavy) -> Self {
        let mut state = self.clone();
        // A quality staged is shown, not the one the gate holds the camera at.
        if heavy.upscaler_quality != self.features.upscaler_quality {
            state.quality_held = None;
        }
        state.features = heavy.features(&self.features);
        state.cortao_half = heavy.cortao_half;
        state.reflection_percent = heavy.reflection_percent;
        state.fullscreen = heavy.fullscreen;
        state.presentation.vsync = heavy.vsync;
        state
    }

    /// Solari lights the camera.
    fn solari(&self) -> bool {
        self.features.lighting == LightingTechnique::Solari
            && self
                .capabilities
                .supports_lighting(LightingTechnique::Solari)
    }

    /// DLSS Ray Reconstruction or the MetalFX denoiser runs: it denoises,
    /// anti-aliases and upscales.
    fn ray_reconstruction(&self) -> bool {
        active_solari_denoiser(&self.features, &self.capabilities, &self.denoisers).upscales()
    }
}

/// The scene's switches as the demo starts without `BRT_*` overrides.
const KNOBS_DEFAULT: PerfKnobs = PerfKnobs {
    sun_shadows: true,
    practical_lights: true,
    // Off: see `stage_translucency`.
    translucency: false,
    auto_exposure: true,
};

impl SelectorKind {
    /// The heavy settings the row changes: a heavy row's change is staged
    /// and applied with the others (`apply.rs`); a light row's is made at
    /// once. Heavy is what rebuilds large GPU resources:
    ///
    /// - Anti-aliasing: the upscaler, and its SDK context (DLSS, XeSS, FSR:
    ///   hundreds of MB at 4K).
    /// - Upscaler quality: the render size, and every target at it.
    /// - Frame generation: optical flow and the presenter's frames.
    /// - Ambient occlusion: the technique's targets and pipelines; the AO
    ///   resolution rows the size of those targets.
    /// - Lighting (Solari's scene and working set, 1 to 2 GB), its Denoiser
    ///   and ReSTIR (reservoirs).
    /// - Window: the output size and the swapchain. VSync: the swapchain is
    ///   made again with the new present mode.
    ///
    /// Light, made at once: the AO quality rows (sample counts in a uniform:
    /// nothing is reallocated), shadows (Bevy resizes a shadow map of at
    /// most 48 MB in place, and switches the sun's and contact shadows with
    /// a flag), lamp range and cloud quality (uniforms), lamps, translucency,
    /// clouds, cloud shade, day cycle, auto exposure, the camera, the FPS
    /// limit (the CPU waits), and the Debug rows: the overlays; bloom and
    /// glass transmission, whose targets are small and at the render size;
    /// street reflections (the cubemap is kept, only the view stops reading
    /// it); the CORTAO buffer view. The sliders are light too, except
    /// reflection resolution, which reallocates the probe cubemap (up to
    /// 200 MB) and is staged.
    fn fields(self) -> &'static [Field] {
        match self {
            Self::Upscaler => &[Field::Upscaler],
            Self::UpscalerQuality => &[Field::UpscalerQuality],
            Self::FrameGen => &[Field::FrameGeneration],
            Self::Ao => &[Field::Ao],
            Self::CacaoResolution => &[Field::CacaoResolution],
            Self::HbaoResolution => &[Field::HbaoResolution],
            Self::CortaoResolution => &[Field::CortaoResolution],
            Self::Lighting => &[Field::Lighting],
            Self::Denoiser => &[Field::Denoiser],
            Self::Restir => &[Field::Restir],
            Self::WindowMode => &[Field::Fullscreen],
            Self::Vsync => &[Field::Vsync],
            Self::VbaoQuality
            | Self::CacaoQuality
            | Self::HbaoQuality
            | Self::SunShadows
            | Self::ShadowQuality
            | Self::ContactShadows
            | Self::LampRange
            | Self::LampShadows
            | Self::CloudQuality
            | Self::Lamps
            | Self::Translucency
            | Self::Clouds
            | Self::CloudShade
            | Self::DepthOfField
            | Self::MotionBlur
            | Self::Haze
            | Self::Vignette
            | Self::WarmGrade
            | Self::Weather
            | Self::ScatterDetail
            | Self::DayCycle
            | Self::AutoExposure
            | Self::Mode
            | Self::StaticCamera
            | Self::FpsLimit
            | Self::Stats
            | Self::PlaceReadout
            | Self::BloomPass
            | Self::TransmissionPass
            | Self::StreetReflections
            | Self::AoView
            | Self::WaterReflect
            | Self::WaterShore => &[],
        }
    }

    /// The row's change is staged (see [`Self::fields`]).
    fn heavy(self) -> bool {
        !self.fields().is_empty()
    }

    /// Takes `choice` into `heavy`, as the row would make it: the
    /// denoiser brings the ReSTIR setting it was measured best with, and
    /// under Ray Reconstruction the quality row selects the upscaler.
    fn stage(self, choice: Choice, heavy: &mut Heavy, state: &PanelState) {
        match (self, choice) {
            (Self::Upscaler, Choice::Upscaler(value)) => heavy.upscaler = value,
            (Self::UpscalerQuality, Choice::UpscalerQuality(value)) => {
                heavy.upscaler_quality = value;
                // Under Ray Reconstruction the quality counts only with an
                // upscaler selected (none means full resolution).
                if state.ray_reconstruction() {
                    heavy.upscaler = if value == UpscalerQuality::NativeAa {
                        UpscalerTechnique::Off
                    } else {
                        UpscalerTechnique::Dlss
                    };
                }
            }
            (Self::FrameGen, Choice::Flag(value)) => heavy.frame_generation = value,
            (Self::Ao, Choice::Ao(value)) => heavy.ao = value,
            (Self::CacaoResolution, Choice::Flag(value)) => heavy.cacao_half = value,
            (Self::HbaoResolution, Choice::Flag(value)) => heavy.hbao_half = value,
            (Self::CortaoResolution, Choice::Flag(value)) => heavy.cortao_half = value,
            (Self::Lighting, Choice::Lighting(value)) => heavy.lighting = value,
            (Self::Denoiser, Choice::Denoiser(value)) => {
                heavy.denoiser = value;
                heavy.restir = value.default_restir();
            }
            (Self::Restir, Choice::Flag(value)) => heavy.restir = value,
            (Self::WindowMode, Choice::Flag(value)) => heavy.fullscreen = value,
            (Self::Vsync, Choice::Flag(value)) => heavy.vsync = value,
            _ => {}
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Upscaler => "Anti-aliasing (U)",
            Self::UpscalerQuality => "Upscaler quality (Y)",
            Self::FrameGen => "Frame generation (F)",
            Self::Ao => "Ambient occlusion (O)",
            Self::VbaoQuality | Self::CacaoQuality | Self::HbaoQuality => "AO quality",
            Self::CacaoResolution | Self::HbaoResolution | Self::CortaoResolution => {
                "AO resolution"
            }
            Self::Lighting => "Lighting (L)",
            Self::Denoiser => "Denoiser",
            Self::Restir => "ReSTIR",
            Self::SunShadows => "Sun shadows",
            Self::ShadowQuality => "Shadow quality",
            Self::ContactShadows => "Contact shadows",
            Self::LampRange => "Lamp light range",
            Self::LampShadows => "Lamp shadows",
            Self::CloudQuality => "Cloud quality",
            Self::Lamps => "Lamps",
            Self::Translucency => "Translucency",
            Self::Clouds => "Clouds",
            Self::CloudShade => "Cloud shade",
            Self::DepthOfField => "Depth of field",
            Self::MotionBlur => "Motion blur",
            Self::Haze => "Haze",
            Self::Vignette => "Vignette",
            Self::WarmGrade => "Warm grade",
            Self::Weather => "Weather",
            Self::ScatterDetail => "Scatter detail",
            Self::DayCycle => "Day cycle",
            Self::AutoExposure => "Auto exposure",
            Self::Mode => "Camera mode (Alt+F)",
            Self::StaticCamera => "Static camera",
            Self::WindowMode => "Window (Alt+Enter)",
            Self::Vsync => "VSync",
            Self::FpsLimit => "FPS limit",
            Self::Stats => "Performance overlay (F1)",
            Self::PlaceReadout => "Position readout",
            Self::BloomPass => "Bloom",
            Self::TransmissionPass => "Glass transmission",
            Self::StreetReflections => "Street reflections",
            Self::AoView => "CORTAO buffer",
            Self::WaterReflect => "Reflections",
            Self::WaterShore => "Shore",
        }
    }

    /// Every value, in the order the arrows step through them.
    fn choices(self) -> Vec<Choice> {
        let flags = || vec![Choice::Flag(false), Choice::Flag(true)];
        match self {
            // The usual anti-aliasing first, then from the cheapest upscaler up.
            Self::Upscaler => [
                UpscalerTechnique::Off,
                UpscalerTechnique::Fsr1,
                UpscalerTechnique::Fsr31,
                UpscalerTechnique::Fsr4,
                UpscalerTechnique::Xess,
                UpscalerTechnique::Dlss,
                UpscalerTechnique::MetalFx,
            ]
            .map(Choice::Upscaler)
            .to_vec(),
            Self::UpscalerQuality => UpscalerQuality::ALL.map(Choice::UpscalerQuality).to_vec(),
            Self::Ao => [
                AoTechnique::Off,
                AoTechnique::BevyVbao,
                AoTechnique::Cacao,
                AoTechnique::Hbao,
                AoTechnique::Cortao,
            ]
            .map(Choice::Ao)
            .to_vec(),
            Self::VbaoQuality => [
                ScreenSpaceAmbientOcclusionQualityLevel::Low,
                ScreenSpaceAmbientOcclusionQualityLevel::Medium,
                ScreenSpaceAmbientOcclusionQualityLevel::High,
                ScreenSpaceAmbientOcclusionQualityLevel::Ultra,
            ]
            .map(Choice::VbaoQuality)
            .to_vec(),
            Self::CacaoQuality => CacaoQuality::ALL.map(Choice::CacaoQuality).to_vec(),
            Self::HbaoQuality => HbaoQuality::ALL.map(Choice::HbaoQuality).to_vec(),
            Self::Lighting => LightingTechnique::ALL.map(Choice::Lighting).to_vec(),
            Self::Denoiser => [
                SolariDenoiser::None,
                SolariDenoiser::Svgf,
                SolariDenoiser::DlssRayReconstruction,
                SolariDenoiser::MetalFxDenoiser,
            ]
            .map(Choice::Denoiser)
            .to_vec(),
            Self::ContactShadows => [
                ContactShadowLights::Off,
                ContactShadowLights::Sun,
                ContactShadowLights::SunAndLamps,
            ]
            .map(Choice::Contact)
            .to_vec(),
            Self::FpsLimit => FPS_LIMITS.map(Choice::FpsLimit).to_vec(),
            Self::AoView => [
                CortaoDisplay::SceneOnly,
                CortaoDisplay::VisualizeOcclusion,
                CortaoDisplay::VisualizeBentNormal,
            ]
            .map(Choice::AoView)
            .to_vec(),
            Self::Weather => WeatherKind::ALL.map(Choice::Weather).to_vec(),
            Self::ScatterDetail => DetailPreset::ALL.map(Choice::Scatter).to_vec(),
            Self::Mode => vec![
                Choice::Mode(CameraMode::Static),
                Choice::Mode(CameraMode::Walk),
                Choice::Mode(CameraMode::Fly),
            ],
            Self::StaticCamera => (0..camera_presets().len()).map(Choice::Camera).collect(),
            Self::FrameGen
            | Self::Restir
            | Self::CacaoResolution
            | Self::HbaoResolution
            | Self::CortaoResolution
            | Self::SunShadows
            | Self::ShadowQuality
            | Self::LampRange
            | Self::LampShadows
            | Self::CloudQuality
            | Self::Lamps
            | Self::Translucency
            | Self::Clouds
            | Self::CloudShade
            | Self::DepthOfField
            | Self::MotionBlur
            | Self::Haze
            | Self::Vignette
            | Self::WarmGrade
            | Self::DayCycle
            | Self::AutoExposure
            | Self::WindowMode
            | Self::Vsync
            | Self::Stats
            | Self::PlaceReadout
            | Self::BloomPass
            | Self::TransmissionPass
            | Self::StreetReflections
            | Self::WaterReflect
            | Self::WaterShore => flags(),
        }
    }

    fn current(self, state: &PanelState) -> Choice {
        let features = &state.features;
        match self {
            Self::Upscaler => Choice::Upscaler(features.upscaler),
            // Ray Reconstruction upscales in the upscaler's place: its quality
            // is the upscaler's, and with no upscaler it runs at full resolution.
            // Held where the quality asked for does not fit in GPU memory:
            // the row shows the one that runs.
            Self::UpscalerQuality if state.quality_held.is_some() => {
                Choice::UpscalerQuality(state.quality_held.unwrap_or_default())
            }
            Self::UpscalerQuality
                if state.ray_reconstruction() && features.upscaler == UpscalerTechnique::Off =>
            {
                Choice::UpscalerQuality(UpscalerQuality::NativeAa)
            }
            Self::UpscalerQuality => Choice::UpscalerQuality(features.upscaler_quality),
            Self::FrameGen => Choice::Flag(features.frame_generation),
            Self::Ao => Choice::Ao(features.ao),
            Self::VbaoQuality => Choice::VbaoQuality(features.gtao_quality),
            Self::CacaoQuality => Choice::CacaoQuality(features.cacao_quality),
            Self::CacaoResolution => Choice::Flag(features.cacao_half_resolution),
            Self::HbaoQuality => Choice::HbaoQuality(features.hbao_quality),
            Self::HbaoResolution => Choice::Flag(features.hbao_half_resolution),
            Self::CortaoResolution => Choice::Flag(state.cortao_half),
            Self::Lighting => Choice::Lighting(features.lighting),
            Self::Denoiser => Choice::Denoiser(features.solari_denoiser),
            Self::Restir => Choice::Flag(features.solari_restir),
            Self::SunShadows => Choice::Flag(state.knobs.sun_shadows),
            Self::ShadowQuality => {
                Choice::Flag(state.detail.is_none_or(|detail| detail.shadows_high))
            }
            Self::ContactShadows => Choice::Contact(
                state
                    .detail
                    .map_or(ContactShadowLights::Off, |detail| detail.contact_shadows),
            ),
            Self::LampRange => {
                Choice::Flag(state.detail.is_none_or(|detail| detail.lamp_range_full))
            }
            Self::LampShadows => {
                Choice::Flag(state.detail.is_some_and(|detail| detail.lamp_shadows))
            }
            Self::CloudQuality => {
                Choice::Flag(state.detail.is_none_or(|detail| detail.clouds_high))
            }
            Self::Lamps => Choice::Flag(state.knobs.practical_lights),
            Self::Translucency => Choice::Flag(state.knobs.translucency),
            Self::Clouds => Choice::Flag(state.clouds),
            Self::CloudShade => Choice::Flag(state.cloud_shade),
            Self::DepthOfField => Choice::Flag(state.effects.depth_of_field),
            Self::MotionBlur => Choice::Flag(state.effects.motion_blur),
            Self::Haze => Choice::Flag(state.effects.haze),
            Self::Vignette => Choice::Flag(state.effects.vignette),
            Self::WarmGrade => Choice::Flag(state.effects.warm),
            Self::Weather => Choice::Weather(state.weather),
            Self::ScatterDetail => Choice::Scatter(state.scatter),
            Self::DayCycle => Choice::Flag(state.day_cycle),
            Self::AutoExposure => Choice::Flag(state.knobs.auto_exposure),
            Self::Mode => Choice::Mode(state.mode),
            Self::StaticCamera => Choice::Camera(state.camera),
            Self::WindowMode => Choice::Flag(state.fullscreen),
            Self::Vsync => Choice::Flag(state.presentation.vsync),
            Self::FpsLimit => Choice::FpsLimit(state.presentation.fps_limit),
            Self::Stats => Choice::Flag(state.debug.stats),
            Self::PlaceReadout => Choice::Flag(state.debug.place),
            Self::BloomPass => Choice::Flag(state.debug.bloom),
            Self::TransmissionPass => Choice::Flag(state.debug.transmission),
            Self::StreetReflections => Choice::Flag(state.debug.street_reflections),
            Self::AoView => Choice::AoView(state.ao_view),
            Self::WaterReflect => Choice::Flag(state.water.is_some_and(|water| water.reflect)),
            Self::WaterShore => Choice::Flag(state.water.is_some_and(|water| water.shore)),
        }
    }

    /// Whether `choice` can run here: the GPU, the driver and the graphics
    /// API have it, and the application has not locked it.
    fn offered(self, choice: Choice, state: &PanelState) -> bool {
        let capabilities = state.capabilities;
        match (self, choice) {
            // Ray Reconstruction does the anti-aliasing and the upscaling
            // itself; there is no upscaler to choose while it runs.
            (_, Choice::Upscaler(_)) if state.ray_reconstruction() => false,
            // Solari traces the occlusion itself: no screen-space AO runs.
            (
                Self::Ao
                | Self::VbaoQuality
                | Self::CacaoQuality
                | Self::CacaoResolution
                | Self::HbaoQuality
                | Self::HbaoResolution
                | Self::CortaoResolution,
                _,
            ) if state.solari() => false,
            // Without clouds there is nothing to shade the scene, and no
            // steps to take through them.
            (Self::CloudShade | Self::CloudQuality, _) if !state.clouds => false,
            // The scene's quality settings come with the scene.
            (
                Self::ShadowQuality
                | Self::ContactShadows
                | Self::LampRange
                | Self::LampShadows
                | Self::CloudQuality,
                _,
            ) if state.detail.is_none() => false,
            // Solari traces the sun's shadows: no shadow maps, no contact
            // shadows.
            (Self::ShadowQuality | Self::ContactShadows, _) if state.solari() => false,
            // CORTAO's buffers, while CORTAO runs.
            (Self::AoView, _) => {
                !state.solari()
                    && state.features.ao == AoTechnique::Cortao
                    && capabilities.supports_ao(AoTechnique::Cortao)
            }
            (Self::StreetReflections, _) => state.street_probe,
            // The water's rows, while the scene has water.
            (Self::WaterReflect | Self::WaterShore, _) => state.water.is_some(),
            // The denoiser and ReSTIR belong to Solari.
            (Self::Denoiser, _) | (Self::Restir, _) if !state.solari() => false,
            (_, Choice::Denoiser(denoiser)) => state.denoisers.supports(denoiser),
            (_, Choice::Upscaler(technique)) => capabilities.supports_upscaler(technique),
            (_, Choice::Ao(technique)) => capabilities.supports_ao(technique),
            (_, Choice::Lighting(technique)) => capabilities.supports_lighting(technique),
            // A quality that renders more pixels than fit in GPU memory.
            (_, Choice::UpscalerQuality(quality)) => !state.quality_refused.contains(&quality),
            // Frame generation comes with the upscaler that has it.
            (Self::FrameGen, Choice::Flag(true)) => match state.features.upscaler {
                UpscalerTechnique::Fsr31 => capabilities.frame_generation_fsr,
                UpscalerTechnique::Dlss => capabilities.frame_generation_dlss,
                _ => false,
            },
            _ => true,
        }
    }

    /// What the row lists: what can run here, and nothing else.
    fn options(self, state: &PanelState) -> Vec<Choice> {
        self.choices()
            .into_iter()
            .filter(|choice| self.offered(*choice, state))
            .collect()
    }

    /// What the row shows. It is the setting, unless the setting cannot run
    /// here (asked for at start-up, or locked since): then it is what runs
    /// in its place, and the line under the row says what was asked for and
    /// why it is not running. The camera keeps what was asked for until an
    /// arrow is pressed.
    fn shown(self, state: &PanelState) -> Choice {
        let current = self.current(state);
        if self.offered(current, state) {
            return current;
        }
        match current {
            Choice::Upscaler(_) => Choice::Upscaler(UpscalerTechnique::Off),
            Choice::Ao(_) => Choice::Ao(AoTechnique::Off),
            Choice::Lighting(_) => Choice::Lighting(LightingTechnique::Raster),
            Choice::Denoiser(_) => Choice::Denoiser(SolariDenoiser::None),
            Choice::Flag(_) if self == Self::FrameGen => Choice::Flag(false),
            other => other,
        }
    }

    /// The value `delta` steps on from the one shown, around the ends;
    /// `None` when there is nothing to choose.
    fn stepped(self, state: &PanelState, delta: i32) -> Option<Choice> {
        let options = self.options(state);
        if options.len() < 2 {
            return None;
        }
        let shown = self.shown(state);
        let index = options
            .iter()
            .position(|option| *option == shown)
            .unwrap_or(0) as i32;
        Some(options[(index + delta).rem_euclid(options.len() as i32) as usize])
    }

    fn text(self, choice: Choice) -> String {
        let on_off = |on: bool| if on { "On" } else { "Off" };
        match (self, choice) {
            (_, Choice::Upscaler(UpscalerTechnique::Off)) => "TAA".into(),
            (_, Choice::Upscaler(technique)) => upscaler_name(technique).into(),
            (_, Choice::UpscalerQuality(quality)) => quality.label().into(),
            (_, Choice::Ao(AoTechnique::BevyVbao)) => "VBAO".into(),
            (_, Choice::Ao(technique)) => technique.label().into(),
            (_, Choice::VbaoQuality(quality)) => match quality {
                ScreenSpaceAmbientOcclusionQualityLevel::Low => "Low",
                ScreenSpaceAmbientOcclusionQualityLevel::Medium => "Medium",
                ScreenSpaceAmbientOcclusionQualityLevel::High => "High",
                ScreenSpaceAmbientOcclusionQualityLevel::Ultra => "Ultra",
                _ => "Custom",
            }
            .into(),
            (_, Choice::CacaoQuality(quality)) => match quality {
                CacaoQuality::Low => "Low",
                CacaoQuality::Medium => "Medium",
                CacaoQuality::High => "High",
                CacaoQuality::Ultra => "Ultra",
            }
            .into(),
            (_, Choice::HbaoQuality(quality)) => quality.label().into(),
            (_, Choice::Lighting(LightingTechnique::Raster)) => "Raster".into(),
            (_, Choice::Lighting(LightingTechnique::Solari)) => "Solari".into(),
            (_, Choice::Denoiser(denoiser)) => denoiser.label().into(),
            (_, Choice::Contact(ContactShadowLights::Off)) => "Off".into(),
            (_, Choice::Contact(ContactShadowLights::Sun)) => "Sun".into(),
            (_, Choice::Contact(ContactShadowLights::SunAndLamps)) => "Sun and lamps".into(),
            (_, Choice::FpsLimit(None)) => "Off".into(),
            (_, Choice::FpsLimit(Some(fps))) => format!("{fps}"),
            (_, Choice::AoView(view)) => match view {
                CortaoDisplay::SceneOnly => "Picture",
                CortaoDisplay::Composite => "Composite",
                CortaoDisplay::VisualizeOcclusion => "Occlusion",
                CortaoDisplay::VisualizeBentNormal => "Bent normals",
            }
            .into(),
            (Self::ShadowQuality | Self::CloudQuality, Choice::Flag(high)) => {
                if high { "High" } else { "Low" }.into()
            }
            (Self::LampRange, Choice::Flag(full)) => if full { "Full" } else { "Half" }.into(),
            (Self::WindowMode, Choice::Flag(fullscreen)) => {
                if fullscreen { "Fullscreen" } else { "Windowed" }.into()
            }
            (_, Choice::Weather(kind)) => kind.label().into(),
            (_, Choice::Scatter(preset)) => preset.label().into(),
            (_, Choice::Mode(CameraMode::Static)) => "Static".into(),
            (_, Choice::Mode(CameraMode::Walk)) => "Walk".into(),
            (_, Choice::Mode(CameraMode::Fly)) => "Fly".into(),
            (_, Choice::Camera(index)) => crate::scenes::camera_name(index).into(),
            (
                Self::CacaoResolution | Self::HbaoResolution | Self::CortaoResolution,
                Choice::Flag(half),
            ) => if half { "Half" } else { "Full" }.into(),
            (_, Choice::Flag(on)) => on_off(on).into(),
        }
    }
}

/// A selector's row; hidden while there is nothing to choose.
#[derive(Component, Clone, Copy)]
struct SelectorRow(SelectorKind);

/// An arrow of a selector (the value between them steps forward as well).
#[derive(Component, Clone, Copy)]
struct SelectorArrow {
    kind: SelectorKind,
    delta: i32,
}

/// The text that shows a selector's current value.
#[derive(Component, Clone, Copy)]
struct SelectorValue(SelectorKind);

/// Selects Solari's denoiser, as the menu's Denoiser row does: each
/// denoiser comes with the ReSTIR setting it was measured best with, and the
/// ReSTIR row changes it from there.
pub(crate) fn select_denoiser(features: &mut RenderFeatures, denoiser: SolariDenoiser) {
    features.solari_denoiser = denoiser;
    features.solari_restir = denoiser.default_restir();
}

/// The static camera the menu shows: the last one the view was put on.
#[derive(Resource, Clone, Copy)]
pub(crate) struct ShownCamera(pub(crate) usize);

/// Puts the view on static camera `index`, as the menu's Static camera row
/// does (a capture plan's `camera` too): the camera jumps there, temporal
/// history is cut, and free movement stops. `false` when the scene has no
/// such camera.
pub(crate) fn go_to_camera(
    index: usize,
    camera: Entity,
    transform: &mut Transform,
    free_camera: &mut FreeCameraState,
    mode: &mut CameraMode,
    shown_camera: &mut ShownCamera,
    commands: &mut Commands,
) -> bool {
    let presets = camera_presets();
    if index >= presets.len() {
        return false;
    }
    *transform = presets[index];
    shown_camera.0 = index;
    // A jump: the upscaler or TAA must not blend the old view in.
    commands
        .entity(camera)
        .insert(bevy_render_targets::CameraCut);
    *mode = CameraMode::Static;
    free_camera.enabled = false;
    free_camera.velocity = Vec3::ZERO;
    true
}

impl Default for ShownCamera {
    fn default() -> Self {
        Self(1)
    }
}

/// Parameters that belong to one AO technique; shown only while it is selected.
#[derive(Component, Clone, Copy)]
struct AoGroup(AoTechnique);

/// Upscaler options that only matter while an upscaler is selected.
#[derive(Component)]
struct UpscalerOptions;

/// One line saying what the selected upscaler is doing, or why it is not.
#[derive(Component)]
struct UpscalerStatusText;

/// One line saying what the selected lighting is doing, or why it is not.
#[derive(Component)]
struct LightingStatusText;

/// The GPU's memory, and what is not offered because it does not fit.
#[derive(Component)]
struct MemoryStatusText;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum ParamKind {
    CortaoRadius,
    CortaoStrength,
    CortaoScreenRatio,
    CortaoSlope,
    CacaoRadius,
    CacaoStrength,
    HbaoRadius,
    HbaoIntensity,
    GtaoRadius,
    GtaoThickness,
    SunIntensity,
    SunAzimuth,
    SunElevation,
    /// The hour on the scene's arc ([`DayNight::time_hours`]): the clock
    /// held there.
    TimeOfDay,
    /// The sun swung round the scene at its hour ([`DayNight::orbit_deg`]).
    SunOrbit,
    /// The arc's height at noon ([`DayNight::peak_elevation`]).
    NoonElevation,
    Ambient,
    IblIntensity,
    Exposure,
    Bloom,
    CloudCover,
    ReflectionResolution,
    /// The shown scene's water ([`Water`]), every sheet that does not fill.
    WaterReflection,
    WaterFoam,
    WaterEdgeFoam,
    WaterEdgeFoamDepth,
    WaterShoreFoam,
    WaterWaves,
    WaterWaveLength,
    WaterSwell,
    WaterSwellLength,
    WaterChop,
    WaterClarity,
}

impl ParamKind {
    /// What the slider shows of `water`.
    fn of_water(self, water: &Water) -> Option<f32> {
        Some(match self {
            Self::WaterReflection => water.reflection,
            Self::WaterFoam => water.foam,
            Self::WaterEdgeFoam => water.edge_foam,
            Self::WaterEdgeFoamDepth => water.edge_foam_depth,
            Self::WaterShoreFoam => water.shore_foam,
            Self::WaterWaves => water.waves,
            Self::WaterWaveLength => water.wave_length,
            Self::WaterSwell => water.swell,
            Self::WaterSwellLength => water.swell_length,
            Self::WaterChop => water.chop,
            Self::WaterClarity => water.clarity,
            _ => return None,
        })
    }

    /// Sets what the slider sets of `water`. The swell and its length
    /// remake the sheet's mesh (and read its shore again): those wait for
    /// the slider to stop ([`WaterPending`]).
    fn set_water(self, water: &mut Water, value: f32) {
        match self {
            Self::WaterReflection => water.reflection = value,
            Self::WaterFoam => water.foam = value,
            Self::WaterEdgeFoam => water.edge_foam = value,
            Self::WaterEdgeFoamDepth => water.edge_foam_depth = value,
            Self::WaterShoreFoam => water.shore_foam = value,
            Self::WaterWaves => water.waves = value,
            Self::WaterWaveLength => water.wave_length = value,
            Self::WaterSwell => water.swell = value,
            Self::WaterSwellLength => water.swell_length = value,
            Self::WaterChop => water.chop = value,
            Self::WaterClarity => water.clarity = value,
            _ => {}
        }
    }

    /// A slider whose change remakes the water's mesh.
    fn remakes_water(self) -> bool {
        matches!(self, Self::WaterSwell | Self::WaterSwellLength)
    }

    /// The values go round: the end of the slider is its start.
    fn period(self) -> Option<f32> {
        match self {
            Self::TimeOfDay => Some(24.0),
            Self::SunAzimuth | Self::SunOrbit => Some(360.0),
            _ => None,
        }
    }
}

/// Water sliders that remake the sheet's mesh, waiting for the slider to
/// stop: what they were set to, and when.
#[derive(Resource, Default)]
struct WaterPending {
    values: Vec<(ParamKind, f32)>,
    at: f32,
}

/// How long a slider that remakes the water has to stay still, in seconds.
const WATER_QUIET: f32 = 0.35;

/// Which sliders and rows belong to the water: shown while there is some.
#[derive(Component)]
struct WaterSection;

#[derive(Clone, Copy)]
struct ParamSpec {
    kind: ParamKind,
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    precision: i32,
}

#[derive(Component)]
struct ParamSlider(ParamKind);

#[derive(Component)]
struct ParamThumb;

#[derive(Component)]
struct ParamValueText;

pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LightingState>()
            .init_resource::<WaterPending>()
            .init_resource::<ShownCamera>()
            .init_resource::<OpenMenu>()
            .add_systems(PostStartup, spawn_settings)
            .add_systems(
                Update,
                (
                    update_slider_visuals,
                    update_button_visuals,
                    update_menus,
                    update_selectors,
                    (sync_sun_sliders, sync_water_sliders, apply_water_pending)
                        .after(update_slider_visuals)
                        .after(crate::day_night_cycle),
                    update_groups,
                    update_status_text,
                    update_lighting_status,
                    update_memory_status,
                    sync_reflection_slider,
                ),
            )
            .add_observer(on_menu_header)
            .add_observer(on_widget_button)
            .add_observer(on_selector_arrow)
            .add_observer(on_param_change);
        if let Some(fuzz) = MenuFuzz::from_env() {
            if fuzz.immediate {
                app.insert_resource(ApplyMode { immediate: true });
            }
            app.insert_resource(fuzz).add_systems(Update, menu_fuzz);
        }
    }
}

/// Development aid: `BRT_MENU_FUZZ=<frames>[,<seed>][,<Row>|<Row>...][,immediate]`
/// presses a random arrow of the settings menu every `<frames>` frames once
/// the scene is ready to render, through the same `Activate` event a click
/// sends, and logs each press. It is how a player browsing the settings is
/// reproduced: every row the menu has, in any order, as fast as wanted. Rows
/// named (as logged, e.g. `ShadowQuality|WindowMode`) limit it to those rows.
///
/// By default it uses the menu as a player does: a heavy row's press is
/// gathered with the presses that follow it and made once they stop.
/// `immediate` makes every change at once, to stress the renderer with one
/// rebuild per press.
#[derive(Resource, Debug, PartialEq)]
struct MenuFuzz {
    every: u32,
    frame: u32,
    rng: u64,
    presses: u64,
    rows: Vec<String>,
    /// Each change is made at once ([`ApplyMode::immediate`]).
    immediate: bool,
}

impl MenuFuzz {
    fn from_env() -> Option<Self> {
        let fuzz = Self::parse(&std::env::var("BRT_MENU_FUZZ").ok()?)?;
        info!(
            "menu fuzz: a random settings arrow every {} frames, seed {}, rows {:?}, {}",
            fuzz.every,
            fuzz.rng,
            fuzz.rows,
            if fuzz.immediate {
                "each change at once"
            } else {
                "heavy changes gathered and made together"
            }
        );
        Some(fuzz)
    }

    fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split(',').map(str::trim);
        let every = parts.next()?.parse::<u32>().ok()?.max(1);
        let mut seed = 1;
        let mut rows = Vec::new();
        let mut immediate = false;
        for (index, part) in parts.enumerate() {
            match part {
                "" => {}
                "immediate" => immediate = true,
                "staged" | "apply" => immediate = false,
                _ if index == 0 && part.parse::<u64>().is_ok() => {
                    seed = part.parse().unwrap_or(1);
                }
                rows_named => {
                    rows = rows_named
                        .split('|')
                        .map(|row| row.trim().to_string())
                        .collect();
                }
            }
        }
        Some(Self {
            every,
            frame: 0,
            rng: seed.max(1),
            presses: 0,
            rows,
            immediate,
        })
    }

    /// xorshift64: enough to pick arrows, and the same sequence for a seed.
    fn next(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }
}

fn menu_fuzz(
    mut fuzz: ResMut<MenuFuzz>,
    readiness: Option<Res<bevy_render_targets::RenderReadiness>>,
    arrows: Query<(Entity, &SelectorArrow)>,
    mut commands: Commands,
) {
    if readiness.is_some_and(|readiness| !readiness.ready()) {
        return;
    }
    fuzz.frame += 1;
    if !fuzz.frame.is_multiple_of(fuzz.every) {
        return;
    }
    let mut all: Vec<(Entity, SelectorArrow)> = arrows
        .iter()
        .filter(|(_, arrow)| {
            fuzz.rows.is_empty()
                || fuzz
                    .rows
                    .iter()
                    .any(|row| *row == format!("{:?}", arrow.kind))
        })
        .map(|(entity, arrow)| (entity, *arrow))
        .collect();
    if all.is_empty() {
        return;
    }
    // Query order is not stable across runs: sort so a seed repeats.
    all.sort_by_key(|(entity, _)| entity.to_bits());
    let (entity, arrow) = all[(fuzz.next() % all.len() as u64) as usize];
    fuzz.presses += 1;
    info!(
        "menu fuzz {}: {:?} {:+}{}",
        fuzz.presses,
        arrow.kind,
        arrow.delta,
        if arrow.kind.heavy() && !fuzz.immediate {
            " (gathered)"
        } else {
            ""
        }
    );
    commands.trigger(Activate { entity });
}

/// What the menus change besides the camera and the scene's knobs.
#[derive(SystemParam)]
struct MenuSettings<'w, 's> {
    detail: Option<ResMut<'w, SceneDetail>>,
    presentation: ResMut<'w, Presentation>,
    debug: ResMut<'w, DebugView>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    reflection: Option<Res<'w, ReflectionResolution>>,
    /// Where a heavy row's change goes.
    staged: ResMut<'w, Staged>,
    weather: ResMut<'w, Weather>,
    scatter: ResMut<'w, ScatterDetail>,
    waters: Query<'w, 's, &'static mut Water, Without<Fills>>,
}

/// The same, to read.
#[derive(SystemParam)]
struct MenuSettingsRead<'w, 's> {
    detail: Option<Res<'w, SceneDetail>>,
    presentation: Res<'w, Presentation>,
    debug: Res<'w, DebugView>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    reflection: Option<Res<'w, ReflectionResolution>>,
    staged: Res<'w, Staged>,
    weather: Res<'w, Weather>,
    scatter: Res<'w, ScatterDetail>,
    waters: Query<'w, 's, &'static Water, Without<Fills>>,
}

/// A heading was pressed: open its menu, or close it if it is open.
fn on_menu_header(activate: On<Activate>, headers: Query<&MenuHeader>, mut open: ResMut<OpenMenu>) {
    let Ok(header) = headers.get(activate.entity) else {
        return;
    };
    open.0 = if open.0 == Some(header.0) {
        None
    } else {
        Some(header.0)
    };
}

/// Shows the open menu's dropdown and marks its heading.
fn update_menus(
    open: Res<OpenMenu>,
    mut dropdowns: Query<(&MenuDropdown, &mut Node)>,
    mut headers: Query<(
        &MenuHeader,
        &Hovered,
        Has<Pressed>,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
) {
    for (dropdown, mut node) in &mut dropdowns {
        let wanted = if open.0 == Some(dropdown.0) {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != wanted {
            node.display = wanted;
        }
    }
    for (header, hovered, pressed, mut background, mut border) in &mut headers {
        style_button(
            &mut background,
            &mut border,
            open.0 == Some(header.0),
            hovered.get(),
            pressed,
        );
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn spawn_settings(
    mut commands: Commands,
    camera: Query<
        (
            &Cortao,
            &RenderFeatures,
            Option<&Exposure>,
            Option<&Bloom>,
            Option<&EnvironmentMapLight>,
        ),
        crate::MainView,
    >,
    sun: Query<&DirectionalLight, With<SunLight>>,
    ambient: Res<GlobalAmbientLight>,
    lighting: Res<LightingState>,
    day_night: Res<DayNight>,
    clouds: Res<Clouds>,
    reflection: Option<Res<ReflectionResolution>>,
) {
    let Ok((cortao, features, exposure, bloom, environment)) = camera.single() else {
        return;
    };
    let reflection = reflection.as_deref();

    let sun_lux = sun
        .single()
        .map(|light| light.illuminance)
        .unwrap_or(100_000.0);
    let ambient_brightness = ambient.brightness;
    let ibl_intensity = environment.map(|env| env.intensity).unwrap_or(600.0);
    let exposure_ev = exposure.map(|exposure| exposure.ev100).unwrap_or(13.5);
    let bloom_intensity = bloom.map(|bloom| bloom.intensity).unwrap_or(0.04);

    let specs = [
        ParamSpec {
            kind: ParamKind::CortaoRadius,
            label: "CORTAO radius",
            value: cortao.max_radius,
            min: 0.2,
            max: 3.0,
            step: 0.05,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::CortaoStrength,
            label: "CORTAO strength",
            value: cortao.strength,
            min: 0.0,
            max: 1.0,
            step: 0.01,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::CortaoScreenRatio,
            label: "CORTAO max screen radius",
            value: cortao.max_screenspace_radius_height_ratio,
            min: 0.05,
            max: 0.5,
            step: 0.01,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::CortaoSlope,
            label: "CORTAO slope compensation",
            value: cortao.max_slope_compensation,
            min: 1.0,
            max: 8.0,
            step: 0.1,
            precision: 1,
        },
        ParamSpec {
            kind: ParamKind::CacaoRadius,
            label: "CACAO radius",
            value: features.cacao_radius,
            min: 0.1,
            max: 3.0,
            step: 0.05,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::CacaoStrength,
            label: "CACAO strength",
            value: features.cacao_strength,
            min: 0.0,
            max: 1.0,
            step: 0.01,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::HbaoRadius,
            label: "HBAO radius",
            value: features.hbao_radius,
            min: 0.1,
            max: 3.0,
            step: 0.05,
            precision: 2,
        },
        // The exponent on the visibility: 1 is the occlusion as computed.
        ParamSpec {
            kind: ParamKind::HbaoIntensity,
            label: "HBAO intensity",
            value: features.hbao_intensity,
            min: 0.0,
            max: 4.0,
            step: 0.05,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::GtaoRadius,
            label: "VBAO radius",
            value: features.gtao_radius,
            min: 0.1,
            max: 2.0,
            step: 0.05,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::GtaoThickness,
            label: "VBAO thickness",
            value: features.gtao_thickness,
            min: 0.01,
            max: 1.0,
            step: 0.01,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::SunIntensity,
            label: "Sun intensity (lux)",
            value: sun_lux,
            min: 0.0,
            max: 100_000.0,
            step: 500.0,
            precision: 0,
        },
        ParamSpec {
            kind: ParamKind::SunAzimuth,
            label: "Sun azimuth (deg)",
            value: lighting.azimuth_deg,
            min: -180.0,
            max: 180.0,
            step: 1.0,
            precision: 0,
        },
        ParamSpec {
            kind: ParamKind::SunElevation,
            label: "Sun elevation (deg)",
            value: lighting.elevation_deg,
            min: -90.0,
            max: 89.0,
            step: 1.0,
            precision: 0,
        },
        // The scene's arc ([`DayNight`]): it passes through the sun the
        // scene was made with.
        ParamSpec {
            kind: ParamKind::TimeOfDay,
            label: "Time of day (h)",
            value: day_night.time_hours,
            min: 0.0,
            max: 24.0,
            step: 0.1,
            precision: 1,
        },
        ParamSpec {
            kind: ParamKind::SunOrbit,
            label: "Sun orbit (deg)",
            value: day_night.orbit_deg,
            min: -180.0,
            max: 180.0,
            step: 1.0,
            precision: 0,
        },
        ParamSpec {
            kind: ParamKind::NoonElevation,
            label: "Noon elevation (deg)",
            value: day_night.peak_elevation,
            min: 5.0,
            max: 90.0,
            step: 1.0,
            precision: 0,
        },
        ParamSpec {
            kind: ParamKind::Ambient,
            label: "Ambient brightness",
            value: ambient_brightness,
            min: 0.0,
            max: 500.0,
            step: 1.0,
            precision: 0,
        },
        ParamSpec {
            kind: ParamKind::IblIntensity,
            label: "IBL intensity",
            value: ibl_intensity,
            min: 0.0,
            max: 2000.0,
            step: 10.0,
            precision: 0,
        },
        ParamSpec {
            kind: ParamKind::Exposure,
            label: "Exposure (EV100)",
            value: exposure_ev,
            min: 5.0,
            max: 16.0,
            step: 0.1,
            precision: 1,
        },
        ParamSpec {
            kind: ParamKind::Bloom,
            label: "Bloom intensity",
            value: bloom_intensity,
            min: 0.0,
            max: 0.3,
            step: 0.005,
            precision: 3,
        },
        ParamSpec {
            kind: ParamKind::CloudCover,
            label: "Cloud cover",
            value: clouds.cover,
            min: 0.0,
            max: 1.0,
            step: 0.01,
            precision: 2,
        },
        ParamSpec {
            kind: ParamKind::ReflectionResolution,
            label: "Reflection resolution (%)",
            value: reflection.map_or(100.0, |reflection| reflection.percent),
            min: 25.0,
            max: 100.0,
            step: 5.0,
            precision: 0,
        },
    ];
    // The water's: the scene's sheets are not there yet, and the sliders
    // take their values when they come (`sync_water_sliders`).
    let water = Water::default();
    let water_spec = |kind: ParamKind, label, min, max, step, precision| ParamSpec {
        kind,
        label,
        value: kind.of_water(&water).unwrap_or(min),
        min,
        max,
        step,
        precision,
    };
    let water_specs = [
        water_spec(ParamKind::WaterReflection, "Reflection", 0.0, 1.0, 0.05, 2),
        water_spec(ParamKind::WaterFoam, "Foam (0.5 is all)", 0.0, 1.0, 0.05, 2),
        water_spec(ParamKind::WaterEdgeFoam, "Edge foam", 0.0, 2.0, 0.05, 2),
        water_spec(
            ParamKind::WaterEdgeFoamDepth,
            "Edge foam depth (m)",
            0.0,
            0.5,
            0.01,
            2,
        ),
        water_spec(ParamKind::WaterShoreFoam, "Shore foam", 0.0, 2.0, 0.05, 2),
        water_spec(ParamKind::WaterWaves, "Ripples", 0.0, 1.0, 0.05, 2),
        water_spec(
            ParamKind::WaterWaveLength,
            "Ripple length (m)",
            0.2,
            10.0,
            0.1,
            1,
        ),
        water_spec(ParamKind::WaterSwell, "Swell (m)", 0.0, 3.0, 0.05, 2),
        water_spec(
            ParamKind::WaterSwellLength,
            "Swell length (m)",
            2.0,
            60.0,
            1.0,
            0,
        ),
        water_spec(ParamKind::WaterChop, "Chop", 0.0, 1.0, 0.05, 2),
        water_spec(ParamKind::WaterClarity, "Clarity (m)", 0.1, 20.0, 0.1, 1),
    ];

    let spec = |kind: ParamKind| {
        *specs
            .iter()
            .find(|spec| spec.kind == kind)
            .expect("every slider has a spec")
    };

    // The bar, centred at the top. The full-width row under it lets clicks
    // through to the scene.
    let root = commands
        .spawn((
            SettingsRoot,
            Node {
                position_type: PositionType::Absolute,
                top: px(8.0),
                left: px(0.0),
                right: px(0.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .id();
    let bar = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                column_gap: px(3.0),
                padding: UiRect::all(px(3.0)),
                border: UiRect::all(px(1.0)),
                border_radius: BorderRadius::all(px(6.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor::all(PANEL_BORDER),
            ChildOf(root),
        ))
        .id();

    let mut dropdowns = Vec::new();
    for menu in Menu::ALL {
        let slot = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                ChildOf(bar),
            ))
            .id();
        commands.spawn((
            UiButton,
            Hovered::default(),
            MenuHeader(menu),
            Node {
                height: px(26.0),
                padding: UiRect::horizontal(px(14.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(px(1.0)),
                border_radius: BorderRadius::all(px(4.0)),
                ..default()
            },
            BackgroundColor(PASS_IDLE),
            BorderColor::all(PASS_BORDER),
            children![(
                Text::new(menu.title()),
                TextFont::from_font_size(11.0),
                TextColor(Color::WHITE),
            )],
            ChildOf(slot),
        ));
        // The two menus on the right open toward the left, to stay on screen.
        let right_side = matches!(menu, Menu::Display | Menu::Debug);
        let dropdown = commands
            .spawn((
                MenuDropdown(menu),
                Node {
                    position_type: PositionType::Absolute,
                    top: px(32.0),
                    left: if right_side { auto() } else { px(0.0) },
                    right: if right_side { px(0.0) } else { auto() },
                    width: px(DROPDOWN_WIDTH),
                    max_height: vh(85.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(px(10.0)),
                    row_gap: px(4.0),
                    border: UiRect::all(px(1.0)),
                    border_radius: BorderRadius::all(px(8.0)),
                    overflow: Overflow::scroll_y(),
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor::all(PANEL_BORDER),
                GlobalZIndex(10),
                ScrollArea,
                ChildOf(slot),
            ))
            .id();
        dropdowns.push((menu, dropdown));
    }
    let dropdown = |menu: Menu| {
        dropdowns
            .iter()
            .find(|(of, _)| *of == menu)
            .map(|(_, entity)| *entity)
            .expect("every menu has a dropdown")
    };

    commands
        .entity(dropdown(Menu::General))
        .with_children(|panel| {
            section_label(panel, "CAMERA");
            panel.spawn(selector_row(SelectorKind::Mode));
            panel.spawn(selector_row(SelectorKind::StaticCamera));
            section_label(panel, "KEYS");
            hint(
                panel,
                "H hides this bar. F1 shows or hides the performance overlay. \
                 Alt+F cycles the camera mode; 1, 2 and 3 jump to a static camera. \
                 U anti-aliasing, Y upscaler quality, F frame generation, \
                 O ambient occlusion, L lighting. N goes to night or day. \
                 Alt+Enter fullscreen. F12 saves a screenshot. Esc pauses.",
            );
        });

    commands
        .entity(dropdown(Menu::Scene))
        .with_children(|panel| {
            section_label(panel, "SKY");
            panel.spawn(selector_row(SelectorKind::DayCycle));
            panel.spawn(button_row()).with_children(|row| {
                row.spawn(widget_button(
                    ButtonKind::SwapDayNight,
                    150.0,
                    "Go to night (N)",
                ));
            });
            // The shown scene's layers: each loaded with the scene, and
            // switched in and out here.
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: px(4.0),
                    column_gap: px(4.0),
                    ..default()
                })
                .with_children(|row| {
                    for index in 0..LAYER_BUTTONS {
                        row.spawn(widget_button(ButtonKind::ToggleLayer(index), 120.0, ""));
                    }
                });
            panel.spawn(selector_row(SelectorKind::AutoExposure));
            for kind in [
                ParamKind::SunIntensity,
                ParamKind::SunAzimuth,
                ParamKind::SunElevation,
                ParamKind::TimeOfDay,
                ParamKind::SunOrbit,
                ParamKind::NoonElevation,
                ParamKind::Ambient,
                ParamKind::IblIntensity,
                ParamKind::Exposure,
            ] {
                panel.spawn(param_slider_bundle(spec(kind)));
            }
            section_label(panel, "SCENE");
            panel.spawn(selector_row(SelectorKind::Lamps));
            panel.spawn(selector_row(SelectorKind::Weather));
            panel.spawn(selector_row(SelectorKind::ScatterDetail));
            panel.spawn(selector_row(SelectorKind::Clouds));
            panel.spawn(selector_row(SelectorKind::CloudShade));
            panel.spawn(param_slider_bundle(spec(ParamKind::CloudCover)));
            // The scene's water, while it has some.
            panel
                .spawn((
                    WaterSection,
                    Node {
                        flex_shrink: 0.0,
                        flex_direction: FlexDirection::Column,
                        row_gap: px(4.0),
                        display: Display::None,
                        ..default()
                    },
                ))
                .with_children(|group| {
                    section_label(group, "WATER");
                    group.spawn(selector_row(SelectorKind::WaterReflect));
                    group.spawn(selector_row(SelectorKind::WaterShore));
                    for water_spec in water_specs {
                        group.spawn(param_slider_bundle(water_spec));
                    }
                });
        });

    commands
        .entity(dropdown(Menu::Graphics))
        .with_children(|panel| {
            // What the GPU has free, and what does not fit in it.
            panel.spawn((
                MemoryStatusText,
                Text::new(""),
                TextFont::from_font_size(8.5),
                TextColor(HINT_COLOR),
                Node {
                    max_width: px(HINT_WIDTH),
                    display: Display::None,
                    ..default()
                },
            ));
            section_label(panel, "LENS");
            panel.spawn(selector_row(SelectorKind::DepthOfField));
            panel.spawn(selector_row(SelectorKind::MotionBlur));
            panel.spawn(selector_row(SelectorKind::Haze));
            panel.spawn(selector_row(SelectorKind::Vignette));
            panel.spawn(selector_row(SelectorKind::WarmGrade));
            section_label(panel, "ANTI-ALIASING");
            panel.spawn(selector_row(SelectorKind::Upscaler));
            panel.spawn((
                UpscalerStatusText,
                Text::new(""),
                TextFont::from_font_size(8.5),
                TextColor(HINT_COLOR),
                Node {
                    max_width: px(HINT_WIDTH),
                    ..default()
                },
            ));
            panel
                .spawn((
                    UpscalerOptions,
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: px(4.0),
                        ..default()
                    },
                ))
                .with_children(|group| {
                    group.spawn(selector_row(SelectorKind::UpscalerQuality));
                    group.spawn(selector_row(SelectorKind::FrameGen));
                });

            section_label(panel, "AMBIENT OCCLUSION");
            panel.spawn(selector_row(SelectorKind::Ao));
            // Only the selected technique's settings are shown.
            panel
                .spawn(group_node(AoGroup(AoTechnique::Cortao)))
                .with_children(|group| {
                    group.spawn(selector_row(SelectorKind::CortaoResolution));
                    for kind in [
                        ParamKind::CortaoRadius,
                        ParamKind::CortaoStrength,
                        ParamKind::CortaoScreenRatio,
                        ParamKind::CortaoSlope,
                    ] {
                        group.spawn(param_slider_bundle(spec(kind)));
                    }
                });
            panel
                .spawn(group_node(AoGroup(AoTechnique::Cacao)))
                .with_children(|group| {
                    group.spawn(selector_row(SelectorKind::CacaoQuality));
                    group.spawn(selector_row(SelectorKind::CacaoResolution));
                    for kind in [ParamKind::CacaoRadius, ParamKind::CacaoStrength] {
                        group.spawn(param_slider_bundle(spec(kind)));
                    }
                });
            panel
                .spawn(group_node(AoGroup(AoTechnique::Hbao)))
                .with_children(|group| {
                    group.spawn(selector_row(SelectorKind::HbaoQuality));
                    group.spawn(selector_row(SelectorKind::HbaoResolution));
                    for kind in [ParamKind::HbaoRadius, ParamKind::HbaoIntensity] {
                        group.spawn(param_slider_bundle(spec(kind)));
                    }
                });
            panel
                .spawn(group_node(AoGroup(AoTechnique::BevyVbao)))
                .with_children(|group| {
                    group.spawn(selector_row(SelectorKind::VbaoQuality));
                    for kind in [ParamKind::GtaoRadius, ParamKind::GtaoThickness] {
                        group.spawn(param_slider_bundle(spec(kind)));
                    }
                });

            section_label(panel, "LIGHTING");
            panel.spawn(selector_row(SelectorKind::Lighting));
            panel.spawn(selector_row(SelectorKind::Denoiser));
            panel.spawn(selector_row(SelectorKind::Restir));
            panel.spawn((
                LightingStatusText,
                Text::new(""),
                TextFont::from_font_size(8.5),
                TextColor(HINT_COLOR),
                Node {
                    max_width: px(HINT_WIDTH),
                    ..default()
                },
            ));

            section_label(panel, "SHADOWS");
            panel.spawn(selector_row(SelectorKind::SunShadows));
            panel.spawn(selector_row(SelectorKind::ShadowQuality));
            hint(
                panel,
                "High: a 2048 shadow map in 3 cascades to 100 m. \
                 Low: 1024 in 2 cascades to 60 m.",
            );
            panel.spawn(selector_row(SelectorKind::ContactShadows));
            hint(
                panel,
                "Screen-space shadows for small gaps. They darken the same \
                 places as ambient occlusion, so with both on those places \
                 are darkened twice. Off by default.",
            );

            section_label(panel, "DETAIL");
            panel.spawn(selector_row(SelectorKind::LampRange));
            panel.spawn(selector_row(SelectorKind::LampShadows));
            hint(
                panel,
                "Half: each lamp lights half as far, which saves frame time \
                 on integrated GPUs.",
            );
            panel.spawn(selector_row(SelectorKind::CloudQuality));
            hint(
                panel,
                "Ray steps through the clouds: 28 at High, 16 at Low.",
            );
            panel.spawn(selector_row(SelectorKind::Translucency));
            panel.spawn(param_slider_bundle(spec(ParamKind::ReflectionResolution)));
            panel.spawn(param_slider_bundle(spec(ParamKind::Bloom)));
        });

    commands
        .entity(dropdown(Menu::Display))
        .with_children(|panel| {
            panel.spawn(selector_row(SelectorKind::WindowMode));
            panel.spawn(selector_row(SelectorKind::Vsync));
            panel.spawn(selector_row(SelectorKind::FpsLimit));
            hint(
                panel,
                "VSync waits for the display's refresh, so a frame never \
                 tears. The FPS limit holds the frame rate at or under the \
                 number. A benchmark runs without either.",
            );
        });

    commands
        .entity(dropdown(Menu::Debug))
        .with_children(|panel| {
            section_label(panel, "OVERLAY");
            panel.spawn(selector_row(SelectorKind::Stats));
            panel.spawn(selector_row(SelectorKind::PlaceReadout));
            section_label(panel, "PASSES");
            hint(
                panel,
                "Switch a pass off to see what it adds. These are not \
                 settings: the scene is meant to be seen with all of them on.",
            );
            panel.spawn(selector_row(SelectorKind::BloomPass));
            panel.spawn(selector_row(SelectorKind::TransmissionPass));
            panel.spawn(selector_row(SelectorKind::StreetReflections));
            panel.spawn(selector_row(SelectorKind::AoView));
        });
}

/// The width of a dropdown, and of the text lines in it.
const DROPDOWN_WIDTH: f32 = 380.0;
const HINT_WIDTH: f32 = DROPDOWN_WIDTH - 22.0;

/// A line or two that says what the rows above it do.
fn hint(panel: &mut RelatedSpawnerCommands<ChildOf>, text: &'static str) {
    panel.spawn((
        Text::new(text),
        TextFont::from_font_size(8.5),
        TextColor(HINT_COLOR),
        Node {
            max_width: px(HINT_WIDTH),
            ..default()
        },
    ));
}

/// One selector: its name on the left; on the right the value between two
/// arrows. The value itself steps forward when clicked.
fn selector_row(kind: SelectorKind) -> impl Bundle {
    let arrow = |delta: i32, glyph: &'static str| {
        (
            UiButton,
            Hovered::default(),
            SelectorArrow { kind, delta },
            Node {
                width: px(22.0),
                height: px(20.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(px(1.0)),
                border_radius: BorderRadius::all(px(4.0)),
                ..default()
            },
            BackgroundColor(PASS_IDLE),
            BorderColor::all(PASS_BORDER),
            children![(
                Text::new(glyph),
                TextFont::from_font_size(10.0),
                TextColor(SLIDER_THUMB),
            )],
        )
    };
    (
        SelectorRow(kind),
        Node {
            width: percent(100.0),
            height: px(20.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        },
        children![
            (
                Text::new(kind.label()),
                TextFont::from_font_size(9.5),
                TextColor(LABEL_COLOR),
            ),
            (
                Node {
                    width: px(196.0),
                    height: px(20.0),
                    flex_direction: FlexDirection::Row,
                    column_gap: px(2.0),
                    ..default()
                },
                children![
                    arrow(-1, "<"),
                    (
                        UiButton,
                        Hovered::default(),
                        SelectorArrow { kind, delta: 1 },
                        Node {
                            flex_grow: 1.0,
                            height: px(20.0),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            border: UiRect::all(px(1.0)),
                            border_radius: BorderRadius::all(px(4.0)),
                            ..default()
                        },
                        BackgroundColor(PASS_IDLE),
                        BorderColor::all(PASS_BORDER),
                        children![(
                            SelectorValue(kind),
                            Text::new(""),
                            TextFont::from_font_size(9.5),
                            TextColor(Color::WHITE),
                        )],
                    ),
                    arrow(1, ">"),
                ],
            ),
        ],
    )
}

fn group_node(group: AoGroup) -> impl Bundle {
    (
        group,
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(4.0),
            display: Display::None,
            ..default()
        },
    )
}

fn section_label(panel: &mut RelatedSpawnerCommands<ChildOf>, text: &'static str) {
    panel.spawn((
        Text::new(text),
        TextFont::from_font_size(9.0),
        TextColor(LABEL_COLOR),
    ));
}

fn button_row() -> impl Bundle {
    Node {
        flex_direction: FlexDirection::Row,
        column_gap: px(4.0),
        ..default()
    }
}

fn base_button(width: f32, label: &'static str) -> impl Bundle {
    (
        UiButton,
        Hovered::default(),
        Node {
            width: px(width),
            height: px(22.0),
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
            TextFont::from_font_size(9.5),
            TextColor(Color::WHITE),
        )],
    )
}

fn widget_button(kind: ButtonKind, width: f32, label: &'static str) -> impl Bundle {
    (base_button(width, label), WidgetButton(kind))
}

fn param_slider_bundle(spec: ParamSpec) -> impl Bundle {
    let initial_thumb = ((spec.value - spec.min) / (spec.max - spec.min)).clamp(0.0, 1.0);

    (
        Slider {
            track_click: TrackClick::Snap,
            ..default()
        },
        SliderValue(spec.value),
        SliderRange::new(spec.min, spec.max),
        SliderStep(spec.step),
        SliderPrecision(spec.precision),
        ParamSlider(spec.kind),
        observe(slider_self_update),
        Node {
            width: percent(100.0),
            height: px(28.0),
            // A long menu scrolls; its sliders keep their height (their
            // parts are placed absolutely, so nothing else would).
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            ..default()
        },
        children![
            (
                Text::new(spec.label),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    top: px(0.0),
                    ..default()
                },
                TextFont::from_font_size(9.0),
                TextColor(LABEL_COLOR),
            ),
            (
                ParamValueText,
                ParamSlider(spec.kind),
                Text::new(format_value(spec.kind, spec.value)),
                Node {
                    position_type: PositionType::Absolute,
                    right: px(0.0),
                    top: px(0.0),
                    ..default()
                },
                TextFont::from_font_size(9.0),
                TextColor(VALUE_COLOR),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    right: px(0.0),
                    top: px(20.0),
                    height: px(5.0),
                    border_radius: BorderRadius::all(px(2.5)),
                    ..default()
                },
                BackgroundColor(SLIDER_TRACK),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    right: px(THUMB_SIZE),
                    top: px(18.0),
                    height: px(THUMB_SIZE),
                    ..default()
                },
                children![(
                    ParamThumb,
                    ParamSlider(spec.kind),
                    SliderRange::new(spec.min, spec.max),
                    SliderThumb,
                    Node {
                        position_type: PositionType::Absolute,
                        left: percent(initial_thumb * 100.0),
                        width: px(THUMB_SIZE),
                        height: px(THUMB_SIZE),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(SLIDER_THUMB),
                )],
            ),
        ],
    )
}

fn format_value(kind: ParamKind, value: f32) -> String {
    match kind {
        ParamKind::SunIntensity | ParamKind::Ambient | ParamKind::IblIntensity => {
            format!("{value:.0}")
        }
        ParamKind::Exposure => format!("{value:.1}"),
        ParamKind::Bloom => format!("{value:.3}"),
        ParamKind::SunAzimuth
        | ParamKind::SunElevation
        | ParamKind::SunOrbit
        | ParamKind::NoonElevation => format!("{value:.0} deg"),
        ParamKind::TimeOfDay => {
            // As a clock shows it.
            let minutes = (value.rem_euclid(24.0) * 60.0).round() as u32 % (24 * 60);
            format!("{:02}:{:02}", minutes / 60, minutes % 60)
        }
        ParamKind::WaterWaveLength | ParamKind::WaterClarity => format!("{value:.1}"),
        ParamKind::WaterSwellLength => format!("{value:.0}"),
        _ => format!("{value:.2}"),
    }
}

fn on_widget_button(
    activate: On<Activate>,
    buttons: Query<&WidgetButton>,
    mut day_night: ResMut<DayNight>,
) {
    let Ok(button) = buttons.get(activate.entity) else {
        return;
    };
    match button.0 {
        ButtonKind::SwapDayNight => day_night.request = Some(SkyRequest::Swap),
        ButtonKind::ToggleLayer(index) => {
            // A layer this GPU is not offered can be switched off, not on.
            let layers = crate::scenes::layers();
            if layers
                .get(index)
                .is_some_and(|layer| layer.on || layer.offered())
            {
                crate::scenes::set_layer(index, None);
            }
        }
    }
}

/// What the selector rows read and write: the arrows (`on_selector_arrow`)
/// and the dev API's `demo.set` (`dev_api.rs`) change settings through it.
#[derive(SystemParam)]
#[allow(clippy::type_complexity)]
pub(crate) struct MenuRows<'w, 's> {
    cameras: Query<
        'w,
        's,
        (
            Entity,
            &'static mut RenderFeatures,
            &'static mut Cortao,
            &'static mut Transform,
            &'static mut FreeCameraState,
        ),
        crate::MainView,
    >,
    capabilities: Res<'w, RendererCapabilities>,
    denoisers: Res<'w, SolariDenoiserReasons>,
    memory: Option<Res<'w, GpuMemoryGate>>,
    mode: ResMut<'w, CameraMode>,
    day_night: ResMut<'w, DayNight>,
    menu: MenuSettings<'w, 's>,
    knobs: Option<ResMut<'w, PerfKnobs>>,
    clouds: ResMut<'w, Clouds>,
    effects: ResMut<'w, crate::scenes::SceneEffects>,
    authored: Res<'w, crate::scenes::SceneEffectsAuthored>,
    shown_camera: ResMut<'w, ShownCamera>,
    commands: Commands<'w, 's>,
}

impl MenuRows<'_, '_> {
    /// The settings as they run, as the rows read them; `None` before the
    /// camera is there.
    fn running(&self) -> Option<PanelState> {
        let (camera, features, cortao, ..) = self.cameras.single().ok()?;
        let memory = self.memory.as_deref();
        Some(PanelState {
            features: features.clone(),
            capabilities: *self.capabilities,
            denoisers: self.denoisers.clone(),
            cortao_half: cortao.half_resolution,
            mode: *self.mode,
            day_cycle: self.day_night.enabled && self.day_night.running,
            detail: self.menu.detail.as_deref().copied(),
            knobs: self.knobs.as_deref().copied().unwrap_or(KNOBS_DEFAULT),
            clouds: self.clouds.enabled,
            cloud_shade: self.clouds.shade,
            effects: EffectRows::of(&self.effects.0),
            weather: self.menu.weather.kind().unwrap_or_default(),
            scatter: scatter_preset(&self.menu.scatter),
            camera: self.shown_camera.0,
            presentation: *self.menu.presentation,
            fullscreen: self.menu.windows.single().is_ok_and(is_fullscreen),
            debug: *self.menu.debug,
            ao_view: cortao.display,
            street_probe: crate::street_probe::enabled(),
            quality_refused: refused_qualities(memory),
            quality_held: memory.and_then(|memory| memory.held_quality(camera)),
            reflection_percent: self
                .menu
                .reflection
                .as_deref()
                .map_or(100.0, |reflection| reflection.percent),
            water: WaterRows::of(self.menu.waters.iter()),
        })
    }

    /// Makes a light row's `choice` at once, as its arrows do.
    fn set_light(&mut self, kind: SelectorKind, choice: Choice) {
        let Ok((camera, mut features, mut cortao, mut transform, mut free_camera)) =
            self.cameras.single_mut()
        else {
            return;
        };
        let menu = &mut self.menu;
        let knobs = &mut self.knobs;
        match (kind, choice) {
            (SelectorKind::VbaoQuality, Choice::VbaoQuality(value)) => {
                features.gtao_quality = value;
            }
            (SelectorKind::CacaoQuality, Choice::CacaoQuality(value)) => {
                features.cacao_quality = value;
            }
            (SelectorKind::HbaoQuality, Choice::HbaoQuality(value)) => {
                features.hbao_quality = value;
            }
            (SelectorKind::ShadowQuality, Choice::Flag(value)) => {
                if let Some(detail) = menu.detail.as_mut() {
                    detail.shadows_high = value;
                }
            }
            (SelectorKind::ContactShadows, Choice::Contact(value)) => {
                if let Some(detail) = menu.detail.as_mut() {
                    detail.contact_shadows = value;
                }
            }
            (SelectorKind::LampRange, Choice::Flag(value)) => {
                if let Some(detail) = menu.detail.as_mut() {
                    detail.lamp_range_full = value;
                }
            }
            (SelectorKind::LampShadows, Choice::Flag(value)) => {
                if let Some(detail) = menu.detail.as_mut() {
                    detail.lamp_shadows = value;
                }
            }
            (SelectorKind::CloudQuality, Choice::Flag(value)) => {
                if let Some(detail) = menu.detail.as_mut() {
                    detail.clouds_high = value;
                }
            }
            (SelectorKind::FpsLimit, Choice::FpsLimit(value)) => {
                menu.presentation.fps_limit = value;
            }
            (SelectorKind::Stats, Choice::Flag(value)) => menu.debug.stats = value,
            (SelectorKind::PlaceReadout, Choice::Flag(value)) => menu.debug.place = value,
            (SelectorKind::BloomPass, Choice::Flag(value)) => menu.debug.bloom = value,
            (SelectorKind::TransmissionPass, Choice::Flag(value)) => {
                menu.debug.transmission = value;
            }
            (SelectorKind::StreetReflections, Choice::Flag(value)) => {
                menu.debug.street_reflections = value;
            }
            (SelectorKind::AoView, Choice::AoView(value)) => cortao.display = value,
            (SelectorKind::WaterReflect, Choice::Flag(value)) => {
                for mut water in &mut menu.waters {
                    water.reflect = value;
                }
            }
            (SelectorKind::WaterShore, Choice::Flag(value)) => {
                for mut water in &mut menu.waters {
                    water.shore = value;
                }
            }
            (SelectorKind::SunShadows, Choice::Flag(value)) => {
                if let Some(knobs) = knobs.as_mut() {
                    knobs.sun_shadows = value;
                }
            }
            (SelectorKind::Lamps, Choice::Flag(value)) => {
                if let Some(knobs) = knobs.as_mut() {
                    knobs.practical_lights = value;
                }
            }
            (SelectorKind::Translucency, Choice::Flag(value)) => {
                if let Some(knobs) = knobs.as_mut() {
                    knobs.translucency = value;
                }
            }
            (SelectorKind::Clouds, Choice::Flag(value)) => self.clouds.enabled = value,
            (SelectorKind::CloudShade, Choice::Flag(value)) => self.clouds.shade = value,
            // The scene's camera effects. On is what the scene's manifest
            // says of it, or a setting that shows at a few metres.
            (SelectorKind::DepthOfField, Choice::Flag(value)) => {
                let authored = self.authored.0.depth_of_field;
                self.effects.0.depth_of_field =
                    value.then(|| authored.unwrap_or(bevy_render_targets::Focus::at(4.0)));
            }
            (SelectorKind::MotionBlur, Choice::Flag(value)) => {
                let authored = self.authored.0.motion_blur;
                self.effects.0.motion_blur = value.then(|| authored.unwrap_or_default());
            }
            (SelectorKind::Haze, Choice::Flag(value)) => {
                let authored = self.authored.0.air.filter(|air| air.density > 0.0);
                // Off keeps the air a scene's own fog volumes are seen through.
                self.effects.0.air = if value {
                    Some(authored.unwrap_or_default())
                } else {
                    self.authored.0.air.map(|air| bevy_render_targets::Air {
                        density: 0.0,
                        ..air
                    })
                };
            }
            (SelectorKind::Vignette, Choice::Flag(value)) => {
                let authored = self.authored.0.vignette;
                self.effects.0.vignette = if value {
                    if authored > 0.0 { authored } else { 0.4 }
                } else {
                    0.0
                };
            }
            (SelectorKind::WarmGrade, Choice::Flag(value)) => {
                self.effects.0.grade = if value {
                    bevy_render_targets::Grade {
                        temperature: 0.02,
                        saturation: 1.05,
                        ..default()
                    }
                } else {
                    self.authored.0.grade
                };
            }
            (SelectorKind::Weather, Choice::Weather(kind)) => {
                self.menu.weather.set(kind, WEATHER_CHANGE);
            }
            (SelectorKind::ScatterDetail, Choice::Scatter(preset)) => {
                *self.menu.scatter = preset.detail();
            }
            (SelectorKind::DayCycle, Choice::Flag(_)) => {
                self.day_night.request = Some(SkyRequest::ToggleCycle);
            }
            (SelectorKind::AutoExposure, Choice::Flag(value)) => {
                if let Some(knobs) = knobs.as_mut() {
                    knobs.auto_exposure = value;
                }
            }
            (SelectorKind::Mode, Choice::Mode(value)) => {
                *self.mode = value;
                free_camera.enabled = value != CameraMode::Static;
                free_camera.velocity = Vec3::ZERO;
            }
            (SelectorKind::StaticCamera, Choice::Camera(index)) => {
                go_to_camera(
                    index,
                    camera,
                    &mut transform,
                    &mut free_camera,
                    &mut self.mode,
                    &mut self.shown_camera,
                    &mut self.commands,
                );
            }
            _ => {}
        }
    }
}

/// An arrow of a selector was pressed: step to the next value that can run.
/// A heavy row's value is staged, to be applied with the others
/// (`apply.rs`); a light row's is made at once.
fn on_selector_arrow(activate: On<Activate>, arrows: Query<&SelectorArrow>, mut rows: MenuRows) {
    let Ok(arrow) = arrows.get(activate.entity) else {
        return;
    };
    let Some(running) = rows.running() else {
        return;
    };
    // The arrows step on from what is staged.
    let running_heavy = running.heavy();
    let staged_heavy = rows.menu.staged.overlay(&running_heavy);
    let state = running.with_heavy(&staged_heavy);
    let Some(choice) = arrow.kind.stepped(&state, arrow.delta) else {
        return;
    };
    if arrow.kind.heavy() {
        let mut target = staged_heavy;
        arrow.kind.stage(choice, &mut target, &state);
        rows.menu.staged.stage(target, &running_heavy);
        return;
    }
    rows.set_light(arrow.kind, choice);
}

/// The preset a scatter detail is; one set by hand reads as the nearest
/// preset that asks for no more.
fn scatter_preset(detail: &ScatterDetail) -> DetailPreset {
    DetailPreset::of(detail).unwrap_or_else(|| {
        DetailPreset::ALL
            .into_iter()
            .rev()
            .find(|preset| preset.detail().triangles_per_pixel <= detail.triangles_per_pixel)
            .unwrap_or(DetailPreset::Low)
    })
}

/// How long the weather takes to turn when a person asks for another, in
/// seconds: long enough to see the sky close, short enough to wait for.
const WEATHER_CHANGE: f32 = 8.0;

/// The menu rows the dev API's `demo.set` takes that a capture plan's
/// `set` does not, by key (`docs/dev-api.md`).
const ROW_KEYS: [(&str, SelectorKind); 34] = [
    ("frame_generation", SelectorKind::FrameGen),
    ("vbao_quality", SelectorKind::VbaoQuality),
    ("cacao_quality", SelectorKind::CacaoQuality),
    ("cacao_resolution", SelectorKind::CacaoResolution),
    ("hbao_quality", SelectorKind::HbaoQuality),
    ("hbao_resolution", SelectorKind::HbaoResolution),
    ("cortao_resolution", SelectorKind::CortaoResolution),
    ("sun_shadows", SelectorKind::SunShadows),
    ("shadow_quality", SelectorKind::ShadowQuality),
    ("contact_shadows", SelectorKind::ContactShadows),
    ("lamps", SelectorKind::Lamps),
    ("lamp_range", SelectorKind::LampRange),
    ("lamp_shadows", SelectorKind::LampShadows),
    ("clouds", SelectorKind::Clouds),
    ("cloud_quality", SelectorKind::CloudQuality),
    ("cloud_shade", SelectorKind::CloudShade),
    ("depth_of_field", SelectorKind::DepthOfField),
    ("motion_blur", SelectorKind::MotionBlur),
    ("haze", SelectorKind::Haze),
    ("vignette", SelectorKind::Vignette),
    ("warm_grade", SelectorKind::WarmGrade),
    ("weather", SelectorKind::Weather),
    ("scatter", SelectorKind::ScatterDetail),
    ("translucency", SelectorKind::Translucency),
    ("street_reflections", SelectorKind::StreetReflections),
    ("window", SelectorKind::WindowMode),
    ("fps_limit", SelectorKind::FpsLimit),
    ("performance_overlay", SelectorKind::Stats),
    ("position_readout", SelectorKind::PlaceReadout),
    ("bloom", SelectorKind::BloomPass),
    ("transmission", SelectorKind::TransmissionPass),
    ("cortao_buffer", SelectorKind::AoView),
    ("water_reflections", SelectorKind::WaterReflect),
    ("water_shore", SelectorKind::WaterShore),
];

/// The keys of [`ROW_KEYS`].
pub(crate) fn row_keys() -> impl Iterator<Item = &'static str> {
    ROW_KEYS.iter().map(|(key, _)| *key)
}

/// A value of a menu row, as the dev API names it: the row's text in lower
/// case with `_` for spaces ("sun_and_lamps", "bent_normals", "60").
fn row_value_name(kind: SelectorKind, choice: Choice) -> String {
    kind.text(choice)
        .to_ascii_lowercase()
        .replace([' ', '-'], "_")
}

/// One menu row and the value the dev API sets it to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RowChoice {
    kind: SelectorKind,
    choice: Choice,
}

impl RowChoice {
    /// The row's change is staged in the menu (it rebuilds GPU resources):
    /// the dev API prices it with the GPU memory gate before making it.
    #[cfg(test)]
    pub(crate) fn heavy(&self) -> bool {
        self.kind.heavy()
    }
}

/// Reads `key = value` as a menu row's value; `Ok(None)` when `key` is not
/// one of [`ROW_KEYS`]. A value is one of the row's own (see
/// [`row_value_name`]); an on/off row also takes `true` and `false`.
pub(crate) fn parse_row(key: &str, value: &str) -> Result<Option<RowChoice>, String> {
    let Some(&(_, kind)) = ROW_KEYS.iter().find(|(name, _)| *name == key) else {
        return Ok(None);
    };
    let wanted = value.to_ascii_lowercase().replace([' ', '-'], "_");
    let wanted = match wanted.as_str() {
        "true" | "yes" | "1" => "on".to_string(),
        "false" | "no" | "0" => "off".to_string(),
        _ => wanted,
    };
    let choices = kind.choices();
    choices
        .iter()
        .find(|choice| row_value_name(kind, **choice) == wanted)
        .map(|choice| {
            Some(RowChoice {
                kind,
                choice: *choice,
            })
        })
        .ok_or_else(|| {
            let known: Vec<String> = choices
                .iter()
                .map(|choice| row_value_name(kind, *choice))
                .collect();
            format!("unknown {key} `{value}` (known: {})", known.join(", "))
        })
}

impl MenuRows<'_, '_> {
    /// The heavy settings as they run; `None` before the camera is there.
    pub(crate) fn running_heavy(&self) -> Option<Heavy> {
        self.running().map(|state| state.heavy())
    }

    /// Takes the heavy rows of `rows` into `target`, as the rows stage them
    /// (a denoiser brings its ReSTIR setting), and says which the menu would
    /// not offer here now, and so may not run.
    pub(crate) fn stage_rows(&self, rows: &[RowChoice], target: &mut Heavy) -> Vec<String> {
        let Some(running) = self.running() else {
            return Vec::new();
        };
        let mut not_offered = Vec::new();
        for row in rows {
            let state = running.with_heavy(target);
            if !row.kind.offered(row.choice, &state) {
                not_offered.push(format!(
                    "{}: the menu does not offer {} here now",
                    row.kind.label(),
                    row.kind.text(row.choice)
                ));
            }
            if row.kind.heavy() {
                row.kind.stage(row.choice, target, &state);
            }
        }
        not_offered
    }

    /// Makes the light rows of `rows` at once, as their arrows do.
    pub(crate) fn set_light_rows(&mut self, rows: &[RowChoice]) {
        for row in rows.iter().filter(|row| !row.kind.heavy()) {
            // A script that asks for rain wants to look at rain, not wait
            // for the sky to close and the street to get wet.
            if let Choice::Weather(kind) = row.choice {
                self.menu.weather.set(kind, 0.0);
                continue;
            }
            self.set_light(row.kind, row.choice);
        }
    }

    /// Puts the view on static camera `index`, as the Static camera row does;
    /// `false` when there is no such camera.
    pub(crate) fn go_to_camera(&mut self, index: usize) -> bool {
        let Ok((camera, _, _, mut transform, mut free_camera)) = self.cameras.single_mut() else {
            return false;
        };
        go_to_camera(
            index,
            camera,
            &mut transform,
            &mut free_camera,
            &mut self.mode,
            &mut self.shown_camera,
            &mut self.commands,
        )
    }

    /// Presents as `BRT_PRESENT=name` would (a plan's `present`).
    pub(crate) fn set_present(&mut self, name: &str) -> bool {
        self.menu.presentation.set_present(name)
    }

    /// The Auto exposure row; `false` before the scene's switches are there.
    pub(crate) fn set_auto_exposure(&mut self, on: bool) -> bool {
        let Some(knobs) = self.knobs.as_mut() else {
            return false;
        };
        knobs.auto_exposure = on;
        true
    }

    /// Holds the sky at `hours`, the day clock stopped (a plan's `time_hours`).
    pub(crate) fn hold_time(&mut self, hours: f32) {
        self.day_night.hold_at(hours);
    }

    /// What the rows of [`ROW_KEYS`] are set to, by key, as `parse_row`
    /// reads them.
    pub(crate) fn row_values(&self) -> Vec<(&'static str, String)> {
        let Some(state) = self.running() else {
            return Vec::new();
        };
        ROW_KEYS
            .iter()
            .map(|(key, kind)| (*key, row_value_name(*kind, kind.current(&state))))
            .collect()
    }
}

/// Keeps every selector showing what runs, and no row at all where there is
/// nothing to choose. A heavy row with a staged value shows both, in amber:
/// `TAA -> FSR 3.1`; the rows show what runs once the staged set is applied
/// (the Frame generation row, say, follows a staged upscaler).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_selectors(
    cameras: Query<(Entity, &RenderFeatures, &Cortao, &Transform), crate::MainView>,
    capabilities: Res<RendererCapabilities>,
    denoisers: Res<SolariDenoiserReasons>,
    memory: Option<Res<GpuMemoryGate>>,
    mode: Res<CameraMode>,
    day_night: Res<DayNight>,
    menu: MenuSettingsRead,
    knobs: Option<Res<PerfKnobs>>,
    clouds: Res<Clouds>,
    effects: Res<crate::scenes::SceneEffects>,
    mut shown_camera: ResMut<ShownCamera>,
    mut street_probe: Local<Option<bool>>,
    mut rows: Query<(&SelectorRow, &mut Node)>,
    mut values: Query<(&SelectorValue, &mut Text, &mut TextColor, &mut TextFont)>,
    mut arrows: Query<
        (&Hovered, Has<Pressed>, &mut BackgroundColor),
        (With<SelectorArrow>, Without<WidgetButton>),
    >,
) {
    let Ok((camera, features, cortao, transform)) = cameras.single() else {
        return;
    };
    // The 1/2/3 keys put the view on a static camera too.
    if let Some(index) = camera_presets()
        .iter()
        .position(|preset| preset.translation.distance(transform.translation) < 1e-3)
        && shown_camera.0 != index
    {
        shown_camera.0 = index;
    }
    let state = PanelState {
        features: features.clone(),
        capabilities: *capabilities,
        denoisers: denoisers.clone(),
        cortao_half: cortao.half_resolution,
        mode: *mode,
        day_cycle: day_night.enabled && day_night.running,
        detail: menu.detail.as_deref().copied(),
        knobs: knobs.as_deref().copied().unwrap_or(KNOBS_DEFAULT),
        clouds: clouds.enabled,
        cloud_shade: clouds.shade,
        effects: EffectRows::of(&effects.0),
        weather: menu.weather.kind().unwrap_or_default(),
        scatter: scatter_preset(&menu.scatter),
        camera: shown_camera.0,
        presentation: *menu.presentation,
        fullscreen: menu.windows.single().is_ok_and(is_fullscreen),
        debug: *menu.debug,
        ao_view: cortao.display,
        street_probe: *street_probe.get_or_insert_with(crate::street_probe::enabled),
        quality_refused: refused_qualities(memory.as_deref()),
        quality_held: memory
            .as_deref()
            .and_then(|memory| memory.held_quality(camera)),
        reflection_percent: menu
            .reflection
            .as_deref()
            .map_or(100.0, |reflection| reflection.percent),
        water: WaterRows::of(menu.waters.iter()),
    };
    let running = state;
    let state = running.with_heavy(&menu.staged.overlay(&running.heavy()));

    for (row, mut node) in &mut rows {
        let wanted = if row.0.options(&state).len() > 1 {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != wanted {
            node.display = wanted;
        }
    }
    for (value, mut text, mut color, mut font) in &mut values {
        let kind = value.0;
        let staged = kind
            .fields()
            .iter()
            .any(|field| menu.staged.contains(*field));
        let label = if staged {
            format!(
                "{} -> {}",
                kind.text(kind.shown(&running)),
                kind.text(kind.shown(&state))
            )
        } else {
            kind.text(kind.shown(&state))
        };
        // The weather takes its seconds to turn: without a word a person
        // sees nothing happen and presses again.
        let label = if kind == SelectorKind::Weather && !menu.weather.settled() {
            format!("{label} (changing)")
        } else {
            label
        };
        if text.0 != label {
            text.0 = label;
        }
        let wanted = if staged { PENDING_COLOR } else { Color::WHITE };
        if color.0 != wanted {
            color.0 = wanted;
        }
        // Two values in the box: smaller, to stay on one line.
        let size = if staged { 8.0 } else { 9.5 };
        if !matches!(font.font_size, bevy::text::FontSize::Px(px) if px == size) {
            font.font_size = bevy::text::FontSize::Px(size);
        }
    }
    for (hovered, pressed, mut background) in &mut arrows {
        let wanted = if pressed || hovered.get() {
            PASS_HOVER
        } else {
            PASS_IDLE
        };
        if background.0 != wanted {
            background.0 = wanted;
        }
    }
}

/// Shows the selected AO technique's settings, and the upscaler options while
/// an upscaler is selected: what is staged, as the rows show it.
#[allow(clippy::type_complexity)]
fn update_groups(
    heavy: HeavyRead,
    staged: Res<Staged>,
    cameras: Query<&RenderFeatures, crate::MainView>,
    capabilities: Res<RendererCapabilities>,
    denoisers: Res<SolariDenoiserReasons>,
    mut ao_groups: Query<(&AoGroup, &mut Node), Without<UpscalerOptions>>,
    mut upscaler_options: Query<&mut Node, (With<UpscalerOptions>, Without<AoGroup>)>,
) {
    let (Ok(features), Some(running)) = (cameras.single(), heavy.running()) else {
        return;
    };
    let features = &staged.overlay(&running).features(features);
    let display = |shown: bool| if shown { Display::Flex } else { Display::None };
    for (group, mut node) in &mut ao_groups {
        // The settings of what runs: nothing for a technique that cannot.
        let solari = features.lighting == LightingTechnique::Solari
            && capabilities.supports_lighting(LightingTechnique::Solari);
        let wanted =
            display(!solari && group.0 == features.ao && capabilities.supports_ao(features.ao));
        if node.display != wanted {
            node.display = wanted;
        }
    }
    for mut node in &mut upscaler_options {
        // Ray Reconstruction has the upscaler's quality as its own.
        let ray_reconstruction =
            active_solari_denoiser(features, &capabilities, &denoisers).upscales();
        let wanted = display(
            ray_reconstruction
                || (features.upscaler != UpscalerTechnique::Off
                    && capabilities.supports_upscaler(features.upscaler)),
        );
        if node.display != wanted {
            node.display = wanted;
        }
    }
}

/// A line under the lighting rows, only when there is something to report:
/// why the lighting or the denoiser that was asked for is not running.
fn update_lighting_status(
    cameras: Query<&RenderFeatures, crate::MainView>,
    reasons: Res<LightingReasons>,
    denoisers: Res<SolariDenoiserReasons>,
    mut status: Query<(&mut Text, &mut TextColor, &mut Node), With<LightingStatusText>>,
) {
    let Ok(features) = cameras.single() else {
        return;
    };
    let line = match (features.lighting, reasons.reason(features.lighting)) {
        (LightingTechnique::Solari, Some(reason)) => {
            Some(format!("Solari: not available. {reason}"))
        }
        (LightingTechnique::Solari, None) => {
            denoisers.reason(features.solari_denoiser).map(|reason| {
                format!(
                    "{}: not available. {reason}",
                    features.solari_denoiser.label()
                )
            })
        }
        _ => None,
    };
    let display = if line.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    let line = line.unwrap_or_default();
    for (mut text, mut text_color, mut node) in &mut status {
        if text.0 != line {
            text.0 = line.clone();
        }
        if text_color.0 != WARN_COLOR {
            text_color.0 = WARN_COLOR;
        }
        if node.display != display {
            node.display = display;
        }
    }
}

/// The upscaler qualities the GPU memory gate does not offer.
fn refused_qualities(memory: Option<&GpuMemoryGate>) -> Vec<UpscalerQuality> {
    UpscalerQuality::ALL
        .into_iter()
        .filter(|quality| memory.is_some_and(|memory| memory.quality_reason(*quality).is_some()))
        .collect()
}

/// The lines at the top of the Graphics menu: how much GPU memory is used,
/// and what is refused or not offered because it does not fit, with why.
/// Only where the graphics API reports a budget.
fn memory_status_text(budget: &GpuMemoryBudget, memory: Option<&GpuMemoryGate>) -> String {
    let gb = |bytes: u64| format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    let mut text = format!(
        "GPU memory: {} of {} GB used",
        gb(budget.used),
        gb(budget.budget)
    );
    for refusal in memory.map(GpuMemoryGate::refusals).unwrap_or_default() {
        let verb = if refusal.requested {
            "refused"
        } else {
            "not offered"
        };
        text.push_str(&format!(
            "\n{} {verb}: {}",
            refusal.change.label(),
            refusal.reason
        ));
    }
    text
}

fn update_memory_status(
    budget: Option<Res<GpuMemoryBudget>>,
    memory: Option<Res<GpuMemoryGate>>,
    mut status: Query<(&mut Text, &mut TextColor, &mut Node), With<MemoryStatusText>>,
) {
    let line = budget.map(|budget| memory_status_text(&budget, memory.as_deref()));
    let refused = memory.is_some_and(|memory| !memory.refusals().is_empty());
    let display = if line.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    let color = if refused { WARN_COLOR } else { HINT_COLOR };
    let line = line.unwrap_or_default();
    for (mut text, mut text_color, mut node) in &mut status {
        if text.0 != line {
            text.0 = line.clone();
        }
        if text_color.0 != color {
            text_color.0 = color;
        }
        if node.display != display {
            node.display = display;
        }
    }
}

fn upscaler_name(technique: UpscalerTechnique) -> &'static str {
    match technique {
        UpscalerTechnique::Off => "Off",
        UpscalerTechnique::Fsr31 => "FSR 3.1",
        UpscalerTechnique::Fsr4 => "FSR 4",
        UpscalerTechnique::Dlss => "DLSS",
        UpscalerTechnique::Xess => "XeSS",
        UpscalerTechnique::Fsr1 => "FSR 1",
        UpscalerTechnique::MetalFx => "MetalFX",
    }
}

/// A line under the Anti-aliasing row, only when there is something to
/// report: the vendor runtime's version, or why the upscaler that was asked
/// for is not running.
fn update_status_text(
    cameras: Query<&RenderFeatures, crate::MainView>,
    reasons: Res<UpscalerReasons>,
    mut status: Query<(&mut Text, &mut TextColor, &mut Node), With<UpscalerStatusText>>,
) {
    let Ok(features) = cameras.single() else {
        return;
    };

    let selected = features.upscaler;
    let name = upscaler_name(selected);
    let report = if selected == UpscalerTechnique::Off {
        None
    } else if let Some(reason) = reasons.reason(selected) {
        Some((format!("{name}: not available. {reason}"), WARN_COLOR))
    } else if let Some(error) = reasons.failure(selected) {
        Some((format!("{name}: failed. {error}"), WARN_COLOR))
    } else {
        match selected {
            UpscalerTechnique::Xess => reasons.xess_version.clone(),
            UpscalerTechnique::Fsr4 => reasons.fsr4_provider.clone(),
            _ => None,
        }
        .map(|version| (format!("{name} version {version}"), OK_COLOR))
    };
    let display = if report.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    let (line, color) = report.unwrap_or((String::new(), OK_COLOR));
    for (mut text, mut text_color, mut node) in &mut status {
        if text.0 != line {
            text.0 = line.clone();
        }
        if text_color.0 != color {
            text_color.0 = color;
        }
        if node.display != display {
            node.display = display;
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn on_param_change(
    change: On<ValueChange<f32>>,
    sliders: Query<&ParamSlider>,
    mut cameras: Query<
        (
            &mut Cortao,
            &mut RenderFeatures,
            Option<&mut Exposure>,
            Option<&mut Bloom>,
            Option<&mut EnvironmentMapLight>,
        ),
        crate::MainView,
    >,
    mut sun: Query<(&mut DirectionalLight, &mut Transform), (With<SunLight>, Without<Camera3d>)>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut lighting: ResMut<LightingState>,
    mut day_night: ResMut<DayNight>,
    mut clouds: ResMut<Clouds>,
    reflection: Option<Res<ReflectionResolution>>,
    presentation: Res<Presentation>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut staged: ResMut<Staged>,
    time: Res<Time>,
    mut waters: Query<&mut Water, Without<Fills>>,
    mut water_pending: ResMut<WaterPending>,
) {
    let Ok(slider) = sliders.get(change.source) else {
        return;
    };
    let value = change.value;

    // The water's, on every sheet that does not fill. What remakes the
    // sheet's mesh waits for the slider to stop.
    if slider.0.of_water(&Water::default()).is_some() {
        if slider.0.remakes_water() {
            water_pending.values.retain(|(kind, _)| *kind != slider.0);
            water_pending.values.push((slider.0, value));
            water_pending.at = time.elapsed_secs();
        } else {
            for mut water in &mut waters {
                if slider.0.of_water(&water) != Some(value) {
                    slider.0.set_water(&mut water, value);
                }
            }
        }
        return;
    }

    let Ok((mut cortao, mut features, exposure, bloom, environment)) = cameras.single_mut() else {
        return;
    };

    match slider.0 {
        ParamKind::CortaoRadius => cortao.max_radius = value,
        ParamKind::CortaoStrength => cortao.strength = value,
        ParamKind::CortaoScreenRatio => {
            cortao.max_screenspace_radius_height_ratio = value;
        }
        ParamKind::CortaoSlope => cortao.max_slope_compensation = value,
        ParamKind::CacaoRadius => features.cacao_radius = value,
        ParamKind::CacaoStrength => features.cacao_strength = value,
        ParamKind::HbaoRadius => features.hbao_radius = value,
        ParamKind::HbaoIntensity => features.hbao_intensity = value,
        ParamKind::GtaoRadius => features.gtao_radius = value,
        ParamKind::GtaoThickness => features.gtao_thickness = value,
        ParamKind::SunIntensity => {
            day_night.enabled = false;
            if let Ok((mut light, _)) = sun.single_mut() {
                light.illuminance = value;
            }
        }
        // A sun placed by hand: the clock stops, and its arc is put
        // through the new sun, so that Time of day and Sun orbit show
        // where it is and go on from it.
        ParamKind::SunAzimuth => {
            day_night.enabled = false;
            lighting.azimuth_deg = value;
            day_night.adopt(lighting.azimuth_deg, lighting.elevation_deg);
            apply_sun_transform(&lighting, &mut sun);
        }
        ParamKind::SunElevation => {
            day_night.enabled = false;
            lighting.elevation_deg = value;
            day_night.adopt(lighting.azimuth_deg, lighting.elevation_deg);
            apply_sun_transform(&lighting, &mut sun);
        }
        // The clock held at that hour on the arc: the sun, its strength,
        // the exposure and the lamps follow, as at that hour of the day
        // cycle (`day_night_cycle`).
        ParamKind::TimeOfDay => {
            if !day_night.enabled
                && lighting.elevation_deg > 15.0
                && let Some(exposure) = exposure.as_ref()
            {
                day_night.day_ev = exposure.ev100;
            }
            day_night.enabled = true;
            day_night.running = false;
            day_night.swap = None;
            day_night.time_hours = value.rem_euclid(24.0);
        }
        // The sun swings round the scene at the hour and height it has, or
        // the arc rises; the clock is left as it is, running, held or off.
        // With it off the sun moves here.
        ParamKind::SunOrbit | ParamKind::NoonElevation => {
            if slider.0 == ParamKind::SunOrbit {
                day_night.set_orbit(value);
            } else {
                day_night.peak_elevation = value.max(1.0);
            }
            if !day_night.enabled {
                let (azimuth, elevation) = day_night.sun_at(day_night.time_hours);
                lighting.azimuth_deg = azimuth;
                lighting.elevation_deg = elevation;
                apply_sun_transform(&lighting, &mut sun);
            }
        }
        ParamKind::Ambient => ambient.brightness = value,
        ParamKind::IblIntensity => {
            if let Some(mut environment) = environment {
                environment.intensity = value;
            }
        }
        ParamKind::Exposure => {
            day_night.enabled = false;
            if let Some(mut exposure) = exposure {
                exposure.ev100 = value;
            }
        }
        ParamKind::Bloom => {
            if let Some(mut bloom) = bloom {
                bloom.intensity = value;
            }
        }
        ParamKind::CloudCover => clouds.cover = value,
        // It reallocates the probe cubemap: staged, as a heavy row is.
        ParamKind::ReflectionResolution => {
            let running = Heavy::of(
                &features,
                &cortao,
                reflection.map_or(100.0, |reflection| reflection.percent),
                windows.single().is_ok_and(is_fullscreen),
                presentation.vsync,
            );
            let mut target = staged.overlay(&running);
            target.reflection_percent = value;
            staged.stage(target, &running);
        }
        // Taken above.
        ParamKind::WaterReflection
        | ParamKind::WaterFoam
        | ParamKind::WaterEdgeFoam
        | ParamKind::WaterEdgeFoamDepth
        | ParamKind::WaterShoreFoam
        | ParamKind::WaterWaves
        | ParamKind::WaterWaveLength
        | ParamKind::WaterSwell
        | ParamKind::WaterSwellLength
        | ParamKind::WaterChop
        | ParamKind::WaterClarity => {}
    }
}

/// The reflection resolution slider shows what is staged (in orange), and
/// goes back to what runs on Revert.
fn sync_reflection_slider(
    heavy: HeavyRead,
    staged: Res<Staged>,
    mut commands: Commands,
    sliders: Query<(Entity, &ParamSlider, &SliderValue)>,
    mut texts: Query<(&ParamSlider, &mut TextColor), With<ParamValueText>>,
) {
    let Some(running) = heavy.running() else {
        return;
    };
    let wanted = staged.overlay(&running).reflection_percent;
    for (entity, kind, value) in &sliders {
        if kind.0 == ParamKind::ReflectionResolution && (value.0 - wanted).abs() > 0.01 {
            commands.entity(entity).insert(SliderValue(wanted));
        }
    }
    let color = if staged.contains(Field::ReflectionResolution) {
        PENDING_COLOR
    } else {
        VALUE_COLOR
    };
    for (kind, mut text_color) in &mut texts {
        if kind.0 == ParamKind::ReflectionResolution && text_color.0 != color {
            text_color.0 = color;
        }
    }
}

#[allow(clippy::type_complexity)]
fn apply_sun_transform(
    lighting: &LightingState,
    sun: &mut Query<(&mut DirectionalLight, &mut Transform), (With<SunLight>, Without<Camera3d>)>,
) {
    if let Ok((_light, mut transform)) = sun.single_mut() {
        *transform = sun_transform(lighting.azimuth_deg, lighting.elevation_deg);
    }
}

/// The sliders' entities, their thumbs and their numbers, for the systems
/// that keep them showing what runs.
#[derive(SystemParam)]
#[allow(clippy::type_complexity)]
struct LiveSliders<'w, 's> {
    commands: Commands<'w, 's>,
    sliders: Query<
        'w,
        's,
        (
            Entity,
            &'static ParamSlider,
            &'static SliderRange,
            &'static SliderValue,
        ),
    >,
    thumbs: Query<
        'w,
        's,
        (
            &'static ParamSlider,
            &'static SliderRange,
            &'static mut Node,
        ),
        (With<ParamThumb>, Without<WaterSection>),
    >,
    texts: Query<'w, 's, (&'static ParamSlider, &'static mut Text), With<ParamValueText>>,
}

impl LiveSliders<'_, '_> {
    /// Puts every slider `live` has a value for at that value: its thumb
    /// (within its range) and its number (as it is). A value that goes
    /// round (an hour, a heading) is left where the slider has it when it
    /// is the same.
    fn show(&mut self, live: impl Fn(ParamKind) -> Option<f32>) {
        let mut shown: Vec<(ParamKind, f32, f32)> = Vec::new();
        for (entity, kind, range, value) in &self.sliders {
            let Some(wanted) = live(kind.0) else {
                continue;
            };
            let same = match kind.0.period() {
                Some(period) => {
                    let apart = (value.0 - wanted).rem_euclid(period);
                    apart.min(period - apart) < 1e-3
                }
                None => (value.0 - wanted).abs() <= 1e-5 * wanted.abs().max(1.0),
            };
            let (at, number) = if same {
                (
                    value.0,
                    if kind.0.period().is_some() {
                        value.0
                    } else {
                        wanted
                    },
                )
            } else {
                let at = range.clamp(wanted);
                self.commands.entity(entity).insert(SliderValue(at));
                (at, wanted)
            };
            shown.push((kind.0, at, number));
        }
        let find = |kind: ParamKind| shown.iter().find(|(of, ..)| *of == kind);
        for (kind, range, mut node) in &mut self.thumbs {
            if let Some((_, at, _)) = find(kind.0) {
                let left = percent(range.thumb_position(*at) * 100.0);
                if node.left != left {
                    node.left = left;
                }
            }
        }
        for (kind, mut text) in &mut self.texts {
            if let Some((_, _, number)) = find(kind.0) {
                let label = format_value(kind.0, *number);
                if text.0 != label {
                    text.0 = label;
                }
            }
        }
    }
}

/// The sun's sliders and the exposure's show what runs, whoever set it:
/// the clock, a scene change (the scene's own sun and exposure), the dev
/// API, a capture plan or the sliders themselves.
fn sync_sun_sliders(
    day_night: Res<DayNight>,
    lighting: Res<LightingState>,
    sun: Query<&DirectionalLight, With<SunLight>>,
    cameras: Query<&Exposure, crate::MainView>,
    mut sliders: LiveSliders,
) {
    let sun_lux = sun.single().map(|light| light.illuminance).ok();
    let ev = cameras.single().map(|exposure| exposure.ev100).ok();
    sliders.show(|kind| match kind {
        ParamKind::SunIntensity => sun_lux,
        ParamKind::SunAzimuth => Some(crate::wrap_degrees(lighting.azimuth_deg)),
        ParamKind::SunElevation => Some(lighting.elevation_deg),
        ParamKind::TimeOfDay => Some(day_night.time_hours),
        ParamKind::SunOrbit => Some(day_night.orbit_deg),
        ParamKind::NoonElevation => Some(day_night.peak_elevation),
        ParamKind::Exposure => ev,
        _ => None,
    });
}

/// The Water section is there while the scene has water, and its sliders
/// show the first sheet's settings: those a pack gave it, the dev API's,
/// or what a slider waits to make.
fn sync_water_sliders(
    waters: Query<&Water, Without<Fills>>,
    changed: Query<(), (Changed<Water>, Without<Fills>)>,
    pending: Res<WaterPending>,
    mut sections: Query<&mut Node, With<WaterSection>>,
    mut sliders: LiveSliders,
) {
    let first = waters.iter().next();
    let display = if first.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut sections {
        if node.display != display {
            node.display = display;
        }
    }
    let Some(water) = first else {
        return;
    };
    if changed.is_empty() && !pending.is_changed() {
        return;
    }
    sliders.show(|kind| {
        pending
            .values
            .iter()
            .find(|(of, _)| *of == kind)
            .map(|(_, value)| *value)
            .or_else(|| kind.of_water(water))
    });
}

/// Makes what the water's sliders waited to make, once they have been
/// still for [`WATER_QUIET`].
fn apply_water_pending(
    time: Res<Time>,
    mut pending: ResMut<WaterPending>,
    mut waters: Query<&mut Water, Without<Fills>>,
) {
    if pending.values.is_empty() || time.elapsed_secs() - pending.at < WATER_QUIET {
        return;
    }
    for (kind, value) in std::mem::take(&mut pending.values) {
        for mut water in &mut waters {
            if kind.of_water(&water) != Some(value) {
                kind.set_water(&mut water, value);
            }
        }
    }
}

#[allow(clippy::type_complexity)]
fn update_slider_visuals(
    sliders: Query<
        (Entity, &SliderValue, &SliderRange, &ParamSlider),
        (Changed<SliderValue>, With<ParamSlider>),
    >,
    children: Query<&Children>,
    mut thumbs: Query<&mut Node, With<ParamThumb>>,
    mut texts: Query<&mut Text, With<ParamValueText>>,
) {
    for (entity, value, range, param) in &sliders {
        for child in children.iter_descendants(entity) {
            if let Ok(mut thumb) = thumbs.get_mut(child) {
                thumb.left = percent(range.thumb_position(value.0) * 100.0);
            }
            if let Ok(mut text) = texts.get_mut(child) {
                let formatted = format_value(param.0, value.0);
                if text.0 != formatted {
                    text.0 = formatted;
                }
            }
        }
    }
}

#[allow(clippy::type_complexity)]
fn update_button_visuals(
    day_night: Res<DayNight>,
    lighting: Res<LightingState>,
    mut buttons: Query<(
        &WidgetButton,
        &Hovered,
        Has<Pressed>,
        &mut BackgroundColor,
        &mut BorderColor,
        &Children,
        &mut Node,
    )>,
    mut text_query: Query<&mut Text>,
) {
    let layers = crate::scenes::layers();
    for (button, hovered, pressed, mut background, mut border, children, mut node) in &mut buttons {
        // A layer's button is there while the scene has that layer.
        if let ButtonKind::ToggleLayer(index) = button.0 {
            let display = if index < layers.len() {
                Display::Flex
            } else {
                Display::None
            };
            if node.display != display {
                node.display = display;
            }
        }
        let selected = match button.0 {
            ButtonKind::SwapDayNight => day_night.swap.is_some(),
            ButtonKind::ToggleLayer(index) => layers.get(index).is_some_and(|layer| layer.on),
        };
        style_button(
            &mut background,
            &mut border,
            selected,
            hovered.get(),
            pressed,
        );

        let label = match button.0 {
            // Names where a press goes: the sun's other half of the day.
            ButtonKind::SwapDayNight => if lighting.elevation_deg > 0.0 {
                "Go to night (N)"
            } else {
                "Go to day (N)"
            }
            .to_string(),
            ButtonKind::ToggleLayer(index) => layers.get(index).map_or(String::new(), |layer| {
                if layer.on && crate::scenes::layer_loading(index) {
                    // A big layer takes seconds to come in the first time.
                    format!("{} (loading)", layer.name)
                } else if layer.on || layer.offered() {
                    layer.name.to_string()
                } else if layer.missing {
                    format!("{} (not installed)", layer.name)
                } else {
                    format!("{} (not on this GPU)", layer.name)
                }
            }),
        };
        if let Some(&child) = children.first()
            && let Ok(mut text) = text_query.get_mut(child)
            && text.0 != label
        {
            text.0 = label;
        }
    }
}

pub(crate) fn style_button(
    background: &mut BackgroundColor,
    border: &mut BorderColor,
    selected: bool,
    hovered: bool,
    pressed: bool,
) {
    let color = if selected {
        PASS_SELECTED
    } else if pressed || hovered {
        PASS_HOVER
    } else {
        PASS_IDLE
    };
    *background = BackgroundColor(color);
    border.set_all(if selected {
        PASS_SELECTED_BORDER
    } else {
        PASS_BORDER
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A discrete AMD GPU on Vulkan: no DLSS, no FSR 4 (DX12 only), no MetalFX.
    fn amd_on_vulkan() -> PanelState {
        PanelState {
            features: RenderFeatures::default(),
            capabilities: RendererCapabilities {
                ao_cortao: true,
                ao_bevy_vbao: true,
                ao_cacao: true,
                ao_hbao: true,
                upscaler_fsr1: true,
                upscaler_fsr31: true,
                upscaler_fsr4: false,
                upscaler_dlss: false,
                upscaler_xess: true,
                upscaler_metalfx: false,
                frame_generation_fsr: true,
                frame_generation_dlss: false,
                lighting_solari: true,
            },
            denoisers: SolariDenoiserReasons {
                dlss_ray_reconstruction: Some("not an NVIDIA GPU".into()),
                metalfx_denoiser: Some("Apple only".into()),
                svgf: None,
            },
            cortao_half: true,
            mode: CameraMode::Fly,
            day_cycle: false,
            detail: Some(SceneDetail {
                shadows_high: true,
                contact_shadows: ContactShadowLights::Off,
                lamp_range_full: true,
                lamp_shadows: true,
                clouds_high: true,
            }),
            knobs: KNOBS_DEFAULT,
            clouds: true,
            cloud_shade: false,
            effects: EffectRows::default(),
            weather: WeatherKind::Clear,
            scatter: DetailPreset::Medium,
            camera: 1,
            presentation: Presentation::from_env(),
            fullscreen: false,
            debug: DebugView::default(),
            ao_view: CortaoDisplay::SceneOnly,
            street_probe: true,
            quality_refused: Vec::new(),
            quality_held: None,
            reflection_percent: 100.0,
            water: None,
        }
    }

    #[test]
    fn only_what_can_run_is_listed() {
        let state = amd_on_vulkan();
        let listed: Vec<String> = SelectorKind::Upscaler
            .options(&state)
            .into_iter()
            .map(|choice| SelectorKind::Upscaler.text(choice))
            .collect();
        assert_eq!(listed, ["TAA", "FSR 1", "FSR 3.1", "XeSS"]);
    }

    #[test]
    fn the_arrows_go_round_what_is_listed() {
        let mut state = amd_on_vulkan();
        let mut seen = Vec::new();
        for _ in 0..4 {
            let Some(Choice::Upscaler(next)) = SelectorKind::Upscaler.stepped(&state, 1) else {
                panic!("an upscaler was expected");
            };
            state.features.upscaler = next;
            seen.push(next);
        }
        assert_eq!(
            seen,
            [
                UpscalerTechnique::Fsr1,
                UpscalerTechnique::Fsr31,
                UpscalerTechnique::Xess,
                UpscalerTechnique::Off,
            ]
        );
        assert_eq!(
            SelectorKind::Upscaler.stepped(&state, -1),
            Some(Choice::Upscaler(UpscalerTechnique::Xess))
        );
    }

    #[test]
    fn a_selection_that_cannot_run_is_not_shown() {
        // DLSS asked for at start-up on an AMD GPU, Solari where it is locked.
        let mut state = amd_on_vulkan();
        state.features.upscaler = UpscalerTechnique::Dlss;
        state.features.frame_generation = true;
        state.features.lighting = LightingTechnique::Solari;
        state.capabilities.lighting_solari = false;

        let dlss = Choice::Upscaler(UpscalerTechnique::Dlss);
        assert!(!SelectorKind::Upscaler.options(&state).contains(&dlss));
        // The row shows what runs in its place.
        assert_eq!(
            SelectorKind::Upscaler.shown(&state),
            Choice::Upscaler(UpscalerTechnique::Off)
        );
        assert_eq!(SelectorKind::FrameGen.shown(&state), Choice::Flag(false));
        assert_eq!(
            SelectorKind::Lighting.shown(&state),
            Choice::Lighting(LightingTechnique::Raster)
        );
        assert_eq!(SelectorKind::Lighting.stepped(&state, 1), None);
        // The arrows go on from what is shown.
        assert_eq!(
            SelectorKind::Upscaler.stepped(&state, 1),
            Some(Choice::Upscaler(UpscalerTechnique::Fsr1))
        );
        assert_eq!(
            SelectorKind::Upscaler.stepped(&state, -1),
            Some(Choice::Upscaler(UpscalerTechnique::Xess))
        );
    }

    #[test]
    fn a_row_with_nothing_to_choose_has_no_step() {
        let mut state = amd_on_vulkan();
        state.capabilities.lighting_solari = false;
        assert_eq!(SelectorKind::Lighting.options(&state).len(), 1);
        assert_eq!(SelectorKind::Lighting.stepped(&state, 1), None);
        // Before the scene is set up there are no scene settings to pick.
        state.detail = None;
        assert_eq!(SelectorKind::ShadowQuality.stepped(&state, 1), None);
        assert_eq!(SelectorKind::ContactShadows.stepped(&state, 1), None);
    }

    #[test]
    fn contact_shadows_are_their_own_row_and_start_off() {
        let mut state = amd_on_vulkan();
        assert_eq!(
            SelectorKind::ContactShadows.shown(&state),
            Choice::Contact(ContactShadowLights::Off)
        );
        let listed: Vec<String> = SelectorKind::ContactShadows
            .options(&state)
            .into_iter()
            .map(|choice| SelectorKind::ContactShadows.text(choice))
            .collect();
        assert_eq!(listed, ["Off", "Sun", "Sun and lamps"]);
        // Solari traces the shadows: no shadow map rows.
        state.features.lighting = LightingTechnique::Solari;
        assert!(SelectorKind::ContactShadows.options(&state).is_empty());
        assert!(SelectorKind::ShadowQuality.options(&state).is_empty());
    }

    #[test]
    fn the_display_rows_name_their_values() {
        let state = amd_on_vulkan();
        let limits: Vec<String> = SelectorKind::FpsLimit
            .options(&state)
            .into_iter()
            .map(|choice| SelectorKind::FpsLimit.text(choice))
            .collect();
        assert_eq!(
            limits,
            ["Off", "30", "60", "90", "120", "144", "165", "240"]
        );
        assert_eq!(
            SelectorKind::WindowMode.text(Choice::Flag(true)),
            "Fullscreen"
        );
        assert_eq!(SelectorKind::ShadowQuality.text(Choice::Flag(false)), "Low");
        assert_eq!(SelectorKind::LampRange.text(Choice::Flag(false)), "Half");
    }

    #[test]
    fn the_cortao_buffer_row_comes_with_cortao() {
        let mut state = amd_on_vulkan();
        state.features.ao = AoTechnique::Cortao;
        assert_eq!(SelectorKind::AoView.options(&state).len(), 3);
        state.features.ao = AoTechnique::Cacao;
        assert!(SelectorKind::AoView.options(&state).is_empty());
        // Without the probe's cubemap there is nothing to switch off.
        state.street_probe = false;
        assert!(SelectorKind::StreetReflections.options(&state).is_empty());
    }

    #[test]
    fn frame_generation_comes_with_the_upscalers_that_have_it() {
        let mut state = amd_on_vulkan();
        assert_eq!(SelectorKind::FrameGen.stepped(&state, 1), None);
        state.features.upscaler = UpscalerTechnique::Fsr31;
        assert_eq!(
            SelectorKind::FrameGen.stepped(&state, 1),
            Some(Choice::Flag(true))
        );
        state.features.upscaler = UpscalerTechnique::Xess;
        assert_eq!(SelectorKind::FrameGen.stepped(&state, 1), None);
    }

    #[test]
    fn the_denoiser_rows_come_with_solari() {
        let mut state = amd_on_vulkan();
        // Raster: nothing to denoise.
        assert!(SelectorKind::Denoiser.options(&state).is_empty());
        assert!(SelectorKind::Restir.options(&state).is_empty());

        state.features.lighting = LightingTechnique::Solari;
        let listed: Vec<String> = SelectorKind::Denoiser
            .options(&state)
            .into_iter()
            .map(|choice| SelectorKind::Denoiser.text(choice))
            .collect();
        // No DLSS RR on an AMD GPU.
        assert_eq!(listed, ["Off", "SVGF"]);
        assert_eq!(SelectorKind::Restir.options(&state).len(), 2);

        // Asked for at start-up where it cannot run: the row shows what runs.
        state.features.solari_denoiser = SolariDenoiser::DlssRayReconstruction;
        assert_eq!(
            SelectorKind::Denoiser.shown(&state),
            Choice::Denoiser(SolariDenoiser::None)
        );
    }

    #[test]
    fn ray_reconstruction_takes_the_anti_aliasing_row() {
        let mut state = amd_on_vulkan();
        state.capabilities.upscaler_dlss = true;
        state.denoisers.dlss_ray_reconstruction = None;
        state.features.lighting = LightingTechnique::Solari;
        state.features.solari_denoiser = SolariDenoiser::DlssRayReconstruction;

        // Solari traces occlusion: no ambient occlusion row.
        assert!(SelectorKind::Ao.options(&state).is_empty());
        // It anti-aliases and upscales itself: no upscaler to choose.
        assert!(SelectorKind::Upscaler.options(&state).is_empty());
        // With no upscaler selected it runs at full resolution.
        assert_eq!(
            SelectorKind::UpscalerQuality.current(&state),
            Choice::UpscalerQuality(UpscalerQuality::NativeAa)
        );
        assert_eq!(SelectorKind::UpscalerQuality.options(&state).len(), 5);

        // With SVGF the camera's own upscaler follows the filter.
        state.features.solari_denoiser = SolariDenoiser::Svgf;
        assert!(SelectorKind::Upscaler.options(&state).len() > 1);
    }

    #[test]
    fn a_quality_that_does_not_fit_in_gpu_memory_is_not_offered() {
        let mut state = amd_on_vulkan();
        state.features.upscaler = UpscalerTechnique::Xess;
        state.features.upscaler_quality = UpscalerQuality::Performance;
        state.quality_refused = vec![UpscalerQuality::NativeAa, UpscalerQuality::Quality];
        let listed = SelectorKind::UpscalerQuality.options(&state);
        assert_eq!(listed.len(), 3);
        assert!(!listed.contains(&Choice::UpscalerQuality(UpscalerQuality::NativeAa)));
        // Stepping up from Performance skips what does not fit, around the end.
        assert_eq!(
            SelectorKind::UpscalerQuality.stepped(&state, -1),
            Some(Choice::UpscalerQuality(UpscalerQuality::Balanced))
        );
        assert_eq!(
            SelectorKind::UpscalerQuality.stepped(&state, -2),
            Some(Choice::UpscalerQuality(UpscalerQuality::UltraPerformance))
        );
        // A camera held at the quality it runs at shows that one.
        state.features.upscaler_quality = UpscalerQuality::NativeAa;
        state.quality_held = Some(UpscalerQuality::Performance);
        assert_eq!(
            SelectorKind::UpscalerQuality.shown(&state),
            Choice::UpscalerQuality(UpscalerQuality::Performance)
        );
    }

    #[test]
    fn the_memory_line_names_what_does_not_fit() {
        let budget = GpuMemoryBudget {
            used: 3 << 30,
            budget: (37 << 30) / 10,
            available: (7 << 30) / 10,
            source: "VK_EXT_memory_budget",
        };
        let text = memory_status_text(&budget, None);
        assert_eq!(text, "GPU memory: 3.0 of 3.7 GB used");
    }

    #[test]
    fn the_ambient_occlusion_row_lists_every_technique_that_can_run() {
        let mut state = amd_on_vulkan();
        let listed = |state: &PanelState| -> Vec<String> {
            SelectorKind::Ao
                .options(state)
                .into_iter()
                .map(|choice| SelectorKind::Ao.text(choice))
                .collect()
        };
        assert_eq!(listed(&state), ["Off", "VBAO", "CACAO", "HBAO", "CORTAO"]);

        // The arrows reach HBAO, and its rows read its settings.
        state.features.ao = AoTechnique::Cacao;
        assert_eq!(
            SelectorKind::Ao.stepped(&state, 1),
            Some(Choice::Ao(AoTechnique::Hbao))
        );
        assert_eq!(
            SelectorKind::HbaoQuality.current(&state),
            Choice::HbaoQuality(HbaoQuality::High)
        );
        assert_eq!(
            SelectorKind::HbaoResolution.text(SelectorKind::HbaoResolution.current(&state)),
            "Half"
        );

        // Locked or not runnable, it is not listed.
        state.capabilities.ao_hbao = false;
        assert_eq!(listed(&state), ["Off", "VBAO", "CACAO", "CORTAO"]);
    }

    #[test]
    fn heavy_rows_are_staged_and_light_rows_are_not() {
        let heavy: Vec<SelectorKind> = ALL_ROWS.into_iter().filter(|kind| kind.heavy()).collect();
        assert_eq!(
            heavy,
            [
                SelectorKind::Upscaler,
                SelectorKind::UpscalerQuality,
                SelectorKind::FrameGen,
                SelectorKind::Ao,
                SelectorKind::CacaoResolution,
                SelectorKind::HbaoResolution,
                SelectorKind::CortaoResolution,
                SelectorKind::Lighting,
                SelectorKind::Denoiser,
                SelectorKind::Restir,
                SelectorKind::WindowMode,
                SelectorKind::Vsync,
            ]
        );
    }

    #[test]
    fn the_arrows_step_on_from_what_is_staged() {
        let running = amd_on_vulkan();
        let mut staged = Staged::default();
        // Two presses of the Anti-aliasing arrow: TAA -> FSR 1 -> FSR 3.1,
        // and nothing runs yet.
        for _ in 0..2 {
            let state = running.with_heavy(&staged.overlay(&running.heavy()));
            let choice = SelectorKind::Upscaler
                .stepped(&state, 1)
                .expect("an upscaler");
            let mut target = staged.overlay(&running.heavy());
            SelectorKind::Upscaler.stage(choice, &mut target, &state);
            staged.stage(target, &running.heavy());
        }
        assert_eq!(staged.fields(), [Field::Upscaler]);
        let state = running.with_heavy(&staged.overlay(&running.heavy()));
        assert_eq!(
            SelectorKind::Upscaler.shown(&state),
            Choice::Upscaler(UpscalerTechnique::Fsr31)
        );
        assert_eq!(running.features.upscaler, UpscalerTechnique::Off);
        // The staged upscaler has frame generation: its row is offered.
        assert_eq!(
            SelectorKind::FrameGen.stepped(&state, 1),
            Some(Choice::Flag(true))
        );
        // A staged denoiser brings its ReSTIR setting, as the row did.
        let mut target = staged.overlay(&running.heavy());
        target.lighting = LightingTechnique::Solari;
        let solari = running.with_heavy(&target);
        SelectorKind::Denoiser.stage(Choice::Denoiser(SolariDenoiser::Svgf), &mut target, &solari);
        assert_eq!(target.restir, SolariDenoiser::Svgf.default_restir());
    }

    #[test]
    fn a_staged_quality_is_shown_over_the_one_the_gate_holds() {
        let mut running = amd_on_vulkan();
        running.features.upscaler = UpscalerTechnique::Xess;
        running.features.upscaler_quality = UpscalerQuality::NativeAa;
        running.quality_held = Some(UpscalerQuality::Quality);
        let mut target = running.heavy();
        target.upscaler_quality = UpscalerQuality::Performance;
        assert_eq!(
            SelectorKind::UpscalerQuality.shown(&running.with_heavy(&target)),
            Choice::UpscalerQuality(UpscalerQuality::Performance)
        );
        // Nothing staged: the held quality is what runs and what is shown.
        assert_eq!(
            SelectorKind::UpscalerQuality.shown(&running.with_heavy(&running.heavy())),
            Choice::UpscalerQuality(UpscalerQuality::Quality)
        );
    }

    #[test]
    fn the_menu_fuzz_gathers_by_default_and_can_make_each_change_at_once() {
        let fuzz = MenuFuzz::parse("30").expect("parsed");
        assert_eq!((fuzz.every, fuzz.immediate), (30, false));
        assert!(fuzz.rows.is_empty());
        let fuzz = MenuFuzz::parse("30,7,Upscaler|Lighting").expect("parsed");
        assert_eq!(fuzz.rows, ["Upscaler", "Lighting"]);
        assert!(!fuzz.immediate);
        let fuzz = MenuFuzz::parse("30,7,Upscaler|Lighting,immediate").expect("parsed");
        assert_eq!(fuzz.rows, ["Upscaler", "Lighting"]);
        assert!(fuzz.immediate);
        // Rows may be left out.
        let fuzz = MenuFuzz::parse("10,3,,immediate").expect("parsed");
        assert!(fuzz.rows.is_empty() && fuzz.immediate);
        assert!(MenuFuzz::parse("x").is_none());
        // The same seed gives the same presses.
        assert_eq!(
            MenuFuzz::parse("30,7").map(|mut fuzz| fuzz.next()),
            MenuFuzz::parse("30,7").map(|mut fuzz| fuzz.next())
        );
    }

    /// Every row of the menus.
    const ALL_ROWS: [SelectorKind; 45] = [
        SelectorKind::Upscaler,
        SelectorKind::UpscalerQuality,
        SelectorKind::FrameGen,
        SelectorKind::Ao,
        SelectorKind::VbaoQuality,
        SelectorKind::CacaoQuality,
        SelectorKind::CacaoResolution,
        SelectorKind::HbaoQuality,
        SelectorKind::HbaoResolution,
        SelectorKind::CortaoResolution,
        SelectorKind::Lighting,
        SelectorKind::Denoiser,
        SelectorKind::Restir,
        SelectorKind::SunShadows,
        SelectorKind::ShadowQuality,
        SelectorKind::ContactShadows,
        SelectorKind::LampRange,
        SelectorKind::LampShadows,
        SelectorKind::CloudQuality,
        SelectorKind::Lamps,
        SelectorKind::Translucency,
        SelectorKind::Clouds,
        SelectorKind::CloudShade,
        SelectorKind::DepthOfField,
        SelectorKind::MotionBlur,
        SelectorKind::Haze,
        SelectorKind::Vignette,
        SelectorKind::WarmGrade,
        SelectorKind::Weather,
        SelectorKind::ScatterDetail,
        SelectorKind::DayCycle,
        SelectorKind::AutoExposure,
        SelectorKind::Mode,
        SelectorKind::StaticCamera,
        SelectorKind::WindowMode,
        SelectorKind::Vsync,
        SelectorKind::FpsLimit,
        SelectorKind::Stats,
        SelectorKind::PlaceReadout,
        SelectorKind::BloomPass,
        SelectorKind::TransmissionPass,
        SelectorKind::StreetReflections,
        SelectorKind::AoView,
        SelectorKind::WaterReflect,
        SelectorKind::WaterShore,
    ];

    #[test]
    fn every_selector_names_its_values() {
        let state = amd_on_vulkan();
        for kind in ALL_ROWS {
            assert!(!kind.label().is_empty());
            let choices = kind.choices();
            assert!(choices.contains(&kind.current(&state)), "{kind:?}");
            for choice in choices {
                assert!(!kind.text(choice).is_empty(), "{kind:?} {choice:?}");
            }
        }
    }
}
