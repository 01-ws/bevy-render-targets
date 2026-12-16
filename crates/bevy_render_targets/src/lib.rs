//! Optional renderer integrations for [`bevy_cortao`].
//!
//! This crate provides:
//! - a selectable AO technique (CORTAO, Bevy VBAO, CACAO, HBAO, or off),
//! - an ambient-only bridge that feeds the occlusion of CORTAO, CACAO or
//!   HBAO into Bevy's PBR ambient path through the built-in SSAO texture slot,
//! - optional temporal upscaling through `bevy_upscalers` (FSR 3.1 + DLSS),
//! - optional raytraced lighting through Bevy's Solari (`solari` feature).
//!
//! The default build has no vendor SDK dependency. Enable the `upscaling` or
//! `dlss` features to opt in.

mod ao;
mod cacao;
mod denoiser;
#[cfg(feature = "packs")]
pub mod dress;
mod effects;
pub mod gpu_memory;
mod hbao;
#[cfg(feature = "packs")]
pub mod landscape;
mod policy;
pub mod readiness;
#[cfg(feature = "solari")]
mod solari;
#[cfg(all(feature = "solari", feature = "upscaling"))]
mod solari_denoise;
#[cfg(feature = "solari")]
mod solari_svgf;
#[cfg(feature = "upscaling")]
mod upscaling;
pub mod weld;
#[cfg(feature = "upscaling")]
use upscaling::sync_upscaler;

use bevy::asset::embedded_asset;
use bevy::pbr::{
    ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionPlugin,
    ScreenSpaceAmbientOcclusionQualityLevel,
};
use bevy::prelude::*;
use bevy::render::{GpuResourceAppExt, RenderApp};
use bevy_cortao::{Cortao, CortaoPlugin};

pub use ao::*;
/// The texture crate: a scene texture's roles and largest size (`bevy_textures::loading`).
#[cfg(feature = "packs")]
pub use bevy_textures;
/// The upscaler crate, for apps that want its components directly.
#[cfg(feature = "upscaling")]
pub use bevy_upscalers;
pub use cacao::{Cacao, CacaoQuality};
pub use denoiser::{active_solari_denoiser, SolariDenoiser, SolariDenoiserReasons};
pub use effects::{Air, CameraEffects, Focus, Grade, Haze, HazeElsewhere, HazeFog, HazeLight, Shutter};
pub use gpu_memory::{
    gate::PriceRefusal, held_memory, texture_limit_for, GpuLocalMemory, GpuMemoryBudget,
    GpuMemoryGate, GpuMemoryGateSettings, GpuMemoryUse,
    Refusal as GpuMemoryRefusal,
};
pub use hbao::{Hbao, HbaoQuality};
use policy::{DeviceSupport, EnvironmentPolicy};
pub use policy::{RenderTarget, RenderTargetPolicy};
pub use readiness::{
    PipelineCounts, ReadinessCondition, ReadinessOutcome, ReadinessSystems, RenderReadiness,
    RenderReadinessAppExt, RenderReadinessPlugin, RenderSide,
};
#[cfg(feature = "solari")]
pub use solari::{
    make_ready as make_mesh_raytraceable, material_blocks_rays, material_emits,
    material_joins as material_joins_raytracing, solari_wanted, NoRaytracing, NoSolariStandIn,
    SolariCamera, SolariLightStandIn, SolariLightingOff, SolariMesh, SolariSceneProgress,
    SolariSceneRules,
};

/// What lights a camera's picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum LightingTechnique {
    /// Bevy's rasterised lighting: shadow maps, clustered lights, light probes.
    #[default]
    Raster,
    /// Solari, Bevy's raytraced direct and indirect lighting (`bevy_solari`).
    /// Needs ray queries; see [`LightingReasons`].
    Solari,
}

impl LightingTechnique {
    pub const ALL: [Self; 2] = [Self::Raster, Self::Solari];

    pub fn label(self) -> &'static str {
        match self {
            Self::Raster => "Raster",
            Self::Solari => "Solari",
        }
    }
}

/// Why a lighting technique cannot run here, for settings menus. `None` means
/// it can. An unavailable technique is never replaced silently: the selection
/// stays, the camera renders with [`LightingTechnique::Raster`], and this says
/// why.
#[derive(Resource, Clone, Debug, PartialEq, Eq)]
pub struct LightingReasons {
    pub solari: Option<String>,
}

impl Default for LightingReasons {
    fn default() -> Self {
        Self {
            solari: Some(
                if cfg!(feature = "solari") {
                    "the renderer is still starting"
                } else {
                    "built without the `solari` feature"
                }
                .to_string(),
            ),
        }
    }
}

impl LightingReasons {
    /// Why `technique` cannot run; `None` when it can.
    pub fn reason(&self, technique: LightingTechnique) -> Option<&str> {
        match technique {
            LightingTechnique::Raster => None,
            LightingTechnique::Solari => self.solari.as_deref(),
        }
    }
}

/// Which AO technique a camera should use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum AoTechnique {
    /// CORTAO, applied to Bevy's PBR ambient path through the AO bridge.
    #[default]
    Cortao,
    /// Bevy's built-in visibility-bitmask ambient occlusion (VBAO).
    BevyVbao,
    /// FidelityFX CACAO-style adaptive horizon AO, ported to WGSL here.
    Cacao,
    /// Horizon-based ambient occlusion (Bavoil, Sainz, Dimitrov 2008),
    /// implemented in WGSL here.
    Hbao,
    /// No ambient occlusion.
    Off,
}

impl AoTechnique {
    pub const ALL: [Self; 5] = [
        Self::Cortao,
        Self::BevyVbao,
        Self::Cacao,
        Self::Hbao,
        Self::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cortao => "CORTAO",
            Self::BevyVbao => "Bevy VBAO",
            Self::Cacao => "CACAO",
            Self::Hbao => "HBAO",
            Self::Off => "Off",
        }
    }
}

/// Which temporal upscaler a camera should use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum UpscalerTechnique {
    /// No upscaler.
    #[default]
    Off,
    /// AMD FSR 3.1.
    Fsr31,
    /// AMD FSR Upscaling 4.x.
    Fsr4,
    /// NVIDIA DLSS.
    Dlss,
    /// Intel XeSS.
    Xess,
    /// AMD FSR 1: spatial, the cheapest; runs everywhere.
    Fsr1,
    /// Apple MetalFX temporal upscaling, on Metal.
    MetalFx,
}

impl UpscalerTechnique {
    pub const ALL: [Self; 7] = [
        Self::Off,
        Self::Fsr1,
        Self::Fsr31,
        Self::Fsr4,
        Self::Dlss,
        Self::Xess,
        Self::MetalFx,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fsr31 => "FSR 3.1",
            Self::Fsr4 => "FSR 4",
            Self::Dlss => "DLSS",
            Self::Xess => "XeSS",
            Self::Fsr1 => "FSR 1",
            Self::MetalFx => "MetalFX",
        }
    }
}

/// Quality preset passed to the upscaler.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum UpscalerQuality {
    /// Native resolution anti-aliasing only (DLAA / FSR Native AA).
    NativeAa,
    /// 1 / 1.5 render scale.
    #[default]
    Quality,
    /// 1 / 1.7 render scale.
    Balanced,
    /// 1 / 2 render scale.
    Performance,
    /// 1 / 3 render scale.
    UltraPerformance,
}

impl UpscalerQuality {
    pub const ALL: [Self; 5] = [
        Self::NativeAa,
        Self::Quality,
        Self::Balanced,
        Self::Performance,
        Self::UltraPerformance,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NativeAa => "Native AA",
            Self::Quality => "Quality",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
            Self::UltraPerformance => "Ultra Performance",
        }
    }
}

/// Per-camera renderer feature selection.
#[derive(Component, Clone, Debug, PartialEq, Reflect)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct RenderFeatures {
    /// Active AO technique.
    pub ao: AoTechnique,
    /// Bevy VBAO quality preset (used when `ao == BevyVbao`).
    pub gtao_quality: ScreenSpaceAmbientOcclusionQualityLevel,
    /// Bevy VBAO radius (used when `ao == BevyVbao`).
    pub gtao_radius: f32,
    /// Bevy VBAO assumed object thickness (used when `ao == BevyVbao`).
    pub gtao_thickness: f32,
    /// CACAO world-space sampling radius (used when `ao == Cacao`).
    pub cacao_radius: f32,
    /// CACAO occlusion strength (used when `ao == Cacao`).
    pub cacao_strength: f32,
    /// CACAO quality preset (used when `ao == Cacao`).
    pub cacao_quality: CacaoQuality,
    /// Run CACAO at half resolution and upsample (used when `ao == Cacao`).
    pub cacao_half_resolution: bool,
    /// HBAO world-space radius (used when `ao == Hbao`).
    pub hbao_radius: f32,
    /// HBAO intensity, the exponent on its visibility: `1.0` is the
    /// occlusion as computed (used when `ao == Hbao`).
    pub hbao_intensity: f32,
    /// HBAO quality preset (used when `ao == Hbao`).
    pub hbao_quality: HbaoQuality,
    /// Run HBAO at half resolution and upsample (used when `ao == Hbao`).
    pub hbao_half_resolution: bool,
    /// Active temporal upscaler.
    pub upscaler: UpscalerTechnique,
    /// Upscaler quality preset.
    pub upscaler_quality: UpscalerQuality,
    /// Enable frame generation if the selected upscaler supports it.
    pub frame_generation: bool,
    /// What lights the picture.
    pub lighting: LightingTechnique,
    /// Solari: reuse light samples between pixels and frames (ReSTIR). Less
    /// noise, for a good part of the frame time. Worth it without a denoiser.
    pub solari_restir: bool,
    /// Solari: what takes the noise out of its lighting. A denoiser that
    /// upscales runs in place of `upscaler`; see [`SolariDenoiser`].
    pub solari_denoiser: SolariDenoiser,
}

impl Default for RenderFeatures {
    fn default() -> Self {
        Self {
            ao: AoTechnique::Cortao,
            gtao_quality: ScreenSpaceAmbientOcclusionQualityLevel::High,
            gtao_radius: 0.7285,
            gtao_thickness: 0.25,
            cacao_radius: 0.75,
            cacao_strength: 1.0,
            cacao_quality: CacaoQuality::High,
            cacao_half_resolution: true,
            hbao_radius: 0.75,
            hbao_intensity: 1.5,
            hbao_quality: HbaoQuality::High,
            hbao_half_resolution: true,
            upscaler: UpscalerTechnique::Off,
            upscaler_quality: UpscalerQuality::Quality,
            frame_generation: false,
            lighting: LightingTechnique::Raster,
            solari_restir: true,
            solari_denoiser: SolariDenoiser::None,
        }
    }
}

/// Runtime capabilities of the current adapter.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererCapabilities {
    pub ao_cortao: bool,
    pub ao_bevy_vbao: bool,
    pub ao_cacao: bool,
    pub ao_hbao: bool,
    pub upscaler_fsr31: bool,
    pub upscaler_fsr4: bool,
    pub upscaler_dlss: bool,
    pub upscaler_xess: bool,
    pub upscaler_fsr1: bool,
    pub upscaler_metalfx: bool,
    pub frame_generation_fsr: bool,
    pub frame_generation_dlss: bool,
    /// Solari can run: the `solari` feature is built in and the device has
    /// ray queries. Decided once the renderer is up.
    pub lighting_solari: bool,
}

impl Default for RendererCapabilities {
    fn default() -> Self {
        Self {
            ao_cortao: true,
            ao_bevy_vbao: cfg!(not(target_arch = "wasm32")),
            ao_cacao: cfg!(not(target_arch = "wasm32")),
            ao_hbao: cfg!(not(target_arch = "wasm32")),
            upscaler_fsr31: cfg!(feature = "upscaling"),
            upscaler_fsr4: cfg!(feature = "fsr4"),
            upscaler_dlss: cfg!(feature = "dlss"),
            upscaler_xess: cfg!(feature = "xess"),
            upscaler_fsr1: cfg!(feature = "upscaling"),
            upscaler_metalfx: cfg!(all(feature = "upscaling", target_vendor = "apple")),
            frame_generation_fsr: cfg!(feature = "upscaling"),
            frame_generation_dlss: cfg!(feature = "dlss"),
            lighting_solari: false,
        }
    }
}

/// Why each upscaler option cannot run here, for settings menus.
///
/// `None` means the option is available. Unavailable options are never replaced
/// by another upscaler; the camera renders natively and this explains why.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct UpscalerReasons {
    pub fsr31: Option<String>,
    pub fsr4: Option<String>,
    pub dlss: Option<String>,
    pub xess: Option<String>,
    pub fsr1: Option<String>,
    pub metalfx: Option<String>,
    /// The FSR provider AMD's runtime selected (also when it is not FSR 4).
    pub fsr4_provider: Option<String>,
    /// The XeSS runtime version, when it loaded.
    pub xess_version: Option<String>,
    /// The last upscaler that failed to build or run, and the error.
    pub failure: Option<(UpscalerTechnique, String)>,
    /// FSR 4's reason is that its runtime DLL is not deployed on this machine.
    pub fsr4_runtime_missing: bool,
    /// XeSS's reason is that its runtime DLL is not deployed on this machine.
    pub xess_runtime_missing: bool,
}

impl UpscalerReasons {
    /// Whether `technique` cannot run because its runtime is not deployed on
    /// this machine: an installation error, which a test harness should count
    /// as a failure, unlike a GPU or platform that cannot run it.
    pub fn runtime_missing(&self, technique: UpscalerTechnique) -> bool {
        let missing = match technique {
            UpscalerTechnique::Fsr4 => self.fsr4_runtime_missing,
            UpscalerTechnique::Xess => self.xess_runtime_missing,
            _ => false,
        };
        missing && self.reason(technique).is_some()
    }

    /// Why `technique` cannot run; `None` when it can.
    pub fn reason(&self, technique: UpscalerTechnique) -> Option<&str> {
        match technique {
            UpscalerTechnique::Off => None,
            UpscalerTechnique::Fsr31 => self.fsr31.as_deref(),
            UpscalerTechnique::Fsr4 => self.fsr4.as_deref(),
            UpscalerTechnique::Dlss => self.dlss.as_deref(),
            UpscalerTechnique::Xess => self.xess.as_deref(),
            UpscalerTechnique::Fsr1 => self.fsr1.as_deref(),
            UpscalerTechnique::MetalFx => self.metalfx.as_deref(),
        }
    }

    /// The runtime error of `technique`, if it failed after being selected.
    pub fn failure(&self, technique: UpscalerTechnique) -> Option<&str> {
        self.failure
            .as_ref()
            .filter(|(failed, _)| *failed == technique)
            .map(|(_, error)| error.as_str())
    }
}

/// What the detected adapter and driver cannot run safely, regardless of what
/// the compiled-in features can do.
///
/// Set once the renderer is up, from the real adapter and backend. Settings
/// menus can read it next to [`RendererCapabilities`] to explain a fallback.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RendererCompatibility {
    /// Intel adapter on DirectX 12.
    ///
    /// Intel driver `32.0.101.7095` (and the surrounding DX12 driver branch)
    /// TDRs in the `sp-fidelity` FSR 3.1 WGSL compute path on Iris Xe. The
    /// native FSR 3.1.6 and Vulkan paths are unaffected, but this integration
    /// gates all FSR/DLSS on Intel DX12 until the driver is fixed.
    pub intel_dx12: bool,
}

impl RendererCompatibility {
    /// Why FSR/DLSS are unavailable here, if they are.
    pub fn upscaler_blocked_reason(self) -> Option<&'static str> {
        self.intel_dx12
            .then_some("disabled on Intel DX12 by BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS")
    }
}

/// Whether the installed Intel DX12 driver is in the TDR-affected branch.
///
/// `32.x` is the 2026 branch that hung (TDR) in the WGSL FSR compute path while
/// heavy frames took 200+ ms; `31.x` is the 2022 branch. The gate only applies
/// when `BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS` is set (see
/// [`RenderExtrasPlugin`]). Anything unrecognised blocks.
#[cfg(feature = "upscaling")]
fn intel_dx12_driver_blocked(driver: &str) -> bool {
    let major = driver
        .trim()
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok());
    !matches!(major, Some(major) if major < 32)
}

impl RendererCapabilities {
    pub fn supports_ao(self, technique: AoTechnique) -> bool {
        match technique {
            AoTechnique::Cortao => self.ao_cortao,
            AoTechnique::BevyVbao => self.ao_bevy_vbao,
            AoTechnique::Cacao => self.ao_cacao,
            AoTechnique::Hbao => self.ao_hbao,
            AoTechnique::Off => true,
        }
    }

    pub fn supports_lighting(self, technique: LightingTechnique) -> bool {
        match technique {
            LightingTechnique::Raster => true,
            LightingTechnique::Solari => self.lighting_solari,
        }
    }

    pub fn supports_upscaler(self, technique: UpscalerTechnique) -> bool {
        match technique {
            UpscalerTechnique::Off => true,
            UpscalerTechnique::Fsr31 => self.upscaler_fsr31,
            UpscalerTechnique::Fsr4 => self.upscaler_fsr4,
            UpscalerTechnique::Dlss => self.upscaler_dlss,
            UpscalerTechnique::Xess => self.upscaler_xess,
            UpscalerTechnique::Fsr1 => self.upscaler_fsr1,
            UpscalerTechnique::MetalFx => self.upscaler_metalfx,
        }
    }
}

/// Marks a camera that jumped this frame: a cut to another shot, a teleport, a
/// respawn. Whatever temporal technique runs on it (the upscaler, frame
/// generation or Bevy's TAA) forgets the frames before, instead of smearing
/// them into the new view. Insert it on the camera; it removes itself.
///
/// ```ignore
/// commands.entity(camera).insert(CameraCut);
/// ```
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct CameraCut;

/// [`CameraCut`] without the upscaling feature: only TAA has a history.
#[cfg(not(feature = "upscaling"))]
fn apply_taa_cuts(
    mut commands: Commands,
    mut cameras: Query<
        (
            Entity,
            Option<&mut bevy::anti_alias::taa::TemporalAntiAliasing>,
        ),
        With<CameraCut>,
    >,
) {
    for (entity, taa) in &mut cameras {
        if let Some(mut taa) = taa {
            taa.reset = true;
        }
        commands.entity(entity).remove::<CameraCut>();
    }
}

/// Project id used by DLSS. NVIDIA keys driver settings and updates by this
/// value, so applications should replace it with their own stable UUID.
pub const DLSS_PROJECT_ID: &str = "6f0f7e1a-4c2d-4a9e-9b7c-2f6a1d8e3c51";

/// The `RenderCreation` a build with DLSS or XeSS needs.
///
/// Both take part in Vulkan device creation, which makes Bevy pick Vulkan
/// wherever it can; this honours `WGPU_BACKEND=dx12` again. Install it on
/// `RenderPlugin` before `DefaultPlugins`.
#[cfg(any(feature = "dlss", feature = "xess"))]
pub fn render_creation() -> bevy::render::settings::RenderCreation {
    bevy_upscalers::render_creation(wgpu_settings())
}

/// Bevy's `WgpuSettings` with this crate's [`memory_hints`], and the limits of a
/// smaller device where `BEVY_RENDER_TARGETS_MAX_SAMPLERS` asks for them.
pub fn wgpu_settings() -> bevy::render::settings::WgpuSettings {
    bevy::render::settings::WgpuSettings {
        memory_hints: memory_hints(),
        constrained_limits: constrained_limits(),
        ..default()
    }
}

/// `BEVY_RENDER_TARGETS_MAX_SAMPLERS=16`: the device is held to that many
/// samplers in a shader stage, as Apple's Metal GPUs are, whatever this GPU
/// allows. Every other limit is the GPU's own. For reproducing, on any machine,
/// a pipeline that asks for more samplers than such a device has.
fn constrained_limits() -> Option<bevy::render::settings::WgpuLimits> {
    let samplers: u32 = std::env::var("BEVY_RENDER_TARGETS_MAX_SAMPLERS")
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(bevy::render::settings::WgpuLimits {
        max_samplers_per_shader_stage: samplers,
        ..bevy::render::settings::WgpuLimits::unlimited()
    })
}

/// How wgpu sizes the device memory blocks it sub-allocates from.
///
/// wgpu's default (`Performance`) reserves blocks of 128 then 256 MiB on
/// Vulkan, and a block once reserved stays: switching an upscaler on in a
/// running app reserved one more 256 MiB block on a 4 GB GPU, kept for the
/// rest of the session (measured: one +256 MiB step, then flat over 30
/// switches). `MemoryUsage` (8 to 64 MiB blocks) keeps that high-water mark
/// low; it is the default here. `BEVY_RENDER_TARGETS_MEMORY_HINTS` picks
/// another: `performance`, `memory`, or a block size in MiB (`manual:32`).
pub fn memory_hints() -> bevy::render::settings::MemoryHints {
    parse_memory_hints(
        std::env::var("BEVY_RENDER_TARGETS_MEMORY_HINTS")
            .ok()
            .as_deref(),
    )
}

fn parse_memory_hints(value: Option<&str>) -> bevy::render::settings::MemoryHints {
    use bevy::render::settings::MemoryHints as Hints;
    let value = value.map(str::trim).unwrap_or("");
    match value.to_ascii_lowercase().as_str() {
        "performance" => Hints::Performance,
        "" | "memory" | "memory_usage" | "memoryusage" => Hints::MemoryUsage,
        other => match other
            .strip_prefix("manual:")
            .and_then(|mib| mib.trim().parse::<u64>().ok())
            .filter(|mib| *mib > 0)
        {
            Some(mib) => Hints::Manual {
                suballocated_device_memory_block_size: (mib << 20)..(mib << 20),
            },
            None => {
                bevy::log::warn!(
                    "BEVY_RENDER_TARGETS_MEMORY_HINTS={value:?} is not performance, memory or                      manual:<MiB>; using memory"
                );
                Hints::MemoryUsage
            }
        },
    }
}

#[cfg(test)]
mod memory_hint_tests {
    use super::parse_memory_hints;
    use bevy::render::settings::MemoryHints;

    #[test]
    fn memory_usage_is_the_default_and_the_others_are_named() {
        assert!(matches!(parse_memory_hints(None), MemoryHints::MemoryUsage));
        assert!(matches!(
            parse_memory_hints(Some("memory")),
            MemoryHints::MemoryUsage
        ));
        assert!(matches!(
            parse_memory_hints(Some(" Performance ")),
            MemoryHints::Performance
        ));
        match parse_memory_hints(Some("manual:32")) {
            MemoryHints::Manual {
                suballocated_device_memory_block_size: range,
            } => assert_eq!(range, (32 << 20)..(32 << 20)),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parse_memory_hints(Some("manual:0")),
            MemoryHints::MemoryUsage
        ));
        assert!(matches!(
            parse_memory_hints(Some("lots")),
            MemoryHints::MemoryUsage
        ));
    }
}

/// Add this plugin **before** `DefaultPlugins` when the `upscaling` feature is
/// enabled. It is a no-op otherwise.
///
/// With the `dlss` feature this enables DLSS on the `bevy_upscalers` plugin. On
/// DX12 the app must additionally set `RenderPlugin::render_creation` to
/// [`bevy_upscalers::render_creation`], because DLSS participates in device
/// creation there.
#[derive(Default)]
pub struct RenderExtrasPrePlugin;

impl Plugin for RenderExtrasPrePlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "upscaling")]
        {
            if !app.is_plugin_added::<bevy_upscalers::FrameGenPlugin>() {
                #[cfg(feature = "dlss")]
                let frame_gen = bevy_upscalers::FrameGenPlugin::new(
                    bevy_upscalers::FrameGenSettings::with_dlss(DLSS_PROJECT_ID),
                );
                #[cfg(not(feature = "dlss"))]
                let frame_gen = bevy_upscalers::FrameGenPlugin::default();

                app.add_plugins(frame_gen);
            }
        }

        #[cfg(not(feature = "upscaling"))]
        let _ = app;
    }
}

/// Add this plugin **after** `DefaultPlugins`.
#[derive(Default)]
pub struct RenderExtrasPlugin;

impl Plugin for RenderExtrasPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<CortaoPlugin>() {
            app.add_plugins(CortaoPlugin);
        }
        if !app.is_plugin_added::<ScreenSpaceAmbientOcclusionPlugin>() {
            app.add_plugins(ScreenSpaceAmbientOcclusionPlugin);
        }
        app.add_plugins(effects::CameraEffectsPlugin);
        // A scene file's meshes, each vertex once (weld.rs).
        if !app.is_plugin_added::<weld::MeshWeldPlugin>() {
            app.add_plugins(weld::MeshWeldPlugin);
        }
        #[cfg(feature = "packs")]
        app.add_plugins((dress::DressPlugin, landscape::LandscapePlugin));

        embedded_asset!(app, "shaders/ao_unpack_r16.wgsl");
        embedded_asset!(app, "shaders/ao_unpack_r32.wgsl");

        app.register_type::<RenderFeatures>()
            .register_type::<AoTechnique>()
            .register_type::<Cacao>()
            .register_type::<CacaoQuality>()
            .register_type::<Hbao>()
            .register_type::<HbaoQuality>()
            .register_type::<UpscalerTechnique>()
            .register_type::<UpscalerQuality>()
            .register_type::<LightingTechnique>()
            .register_type::<RenderTarget>()
            .init_resource::<RendererCapabilities>()
            .init_resource::<UpscalerReasons>()
            .init_resource::<LightingReasons>()
            .init_resource::<RenderTargetPolicy>()
            .add_systems(Update, sync_ao_technique);

        // Locks from the environment come on top of the application's.
        let environment = RenderTargetPolicy::from_env().unwrap_or_else(|error| {
            warn!("{error}; nothing is locked from the environment");
            default()
        });
        if !environment.locked().is_empty() {
            info!(
                "Render targets locked by {}: {environment}",
                RenderTargetPolicy::ENV
            );
        }
        app.insert_resource(EnvironmentPolicy(environment));

        #[cfg(feature = "upscaling")]
        app.add_systems(
            Update,
            (
                sync_capabilities,
                sync_upscaler,
                upscaling::apply_camera_cuts,
            )
                .chain(),
        );

        #[cfg(not(feature = "upscaling"))]
        app.add_systems(Update, (sync_capabilities, apply_taa_cuts).chain());

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.init_gpu_resource::<AmbientBridgePipelines>();
        }

        ao::register(app);
        cacao::register(app);
        hbao::register(app);
        #[cfg(feature = "solari")]
        solari::build(app);
        denoiser::build(app);
        gpu_memory::build(app);
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app(RenderApp) else {
            return;
        };

        let adapter_info = render_app
            .world()
            .get_resource::<bevy::render::renderer::RenderAdapterInfo>();
        let adapter = render_app
            .world()
            .get_resource::<bevy::render::renderer::RenderAdapter>();

        #[cfg_attr(not(feature = "upscaling"), allow(unused_mut))]
        let mut compatibility = RendererCompatibility::default();
        if let Some(info) = adapter_info {
            info!(
                "Renderer adapter: {} ({:?}), driver: {}",
                info.name, info.backend, info.driver
            );
            #[cfg(feature = "upscaling")]
            {
                // Opt-in since 2026-12-05: the 32.x TDR no longer reproduces
                // once frames are short (texture mips + DX12 bindless).
                let block =
                    std::env::var_os("BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS").is_some();
                compatibility.intel_dx12 = block
                    && info.name.to_ascii_lowercase().contains("intel")
                    && info.backend == bevy_upscalers::wgpu::Backend::Dx12
                    && intel_dx12_driver_blocked(&info.driver);
                if compatibility.intel_dx12 {
                    warn!(
                        "Intel DX12 (driver {}): FSR 3.1 / FSR 4 / DLSS are disabled by \
                         BEVY_RENDER_TARGETS_BLOCK_INTEL_DX12_UPSCALERS.",
                        info.driver
                    );
                }
            }
        }

        if let Some(adapter) = adapter {
            let storage_ok = adapter
                .get_texture_format_features(bevy::render::render_resource::TextureFormat::R16Float)
                .allowed_usages
                .contains(bevy::render::render_resource::TextureUsages::STORAGE_BINDING);
            // CACAO and HBAO write their occlusion to `R16Float` storage
            // textures, which a device may not offer.
            if !storage_ok {
                let mut capabilities = *app.world().resource::<RendererCapabilities>();
                capabilities.ao_cacao = false;
                capabilities.ao_hbao = false;
                app.insert_resource(capabilities);
            }
        }

        app.insert_resource(compatibility);
        #[cfg(feature = "solari")]
        solari::finish(app);
        // A discrete GPU too small for Solari is one that cannot run it.
        gpu_memory::finish(app);

        // What the device can do is decided here, once; `sync_capabilities`
        // starts from it every frame and takes the locked targets out.
        let device = DeviceSupport {
            capabilities: *app.world().resource::<RendererCapabilities>(),
            solari: app.world().resource::<LightingReasons>().solari.clone(),
        };
        app.insert_resource(device);
    }
}

/// The application's policy with the environment's locks added.
fn effective_policy(
    policy: Option<&RenderTargetPolicy>,
    environment: Option<&EnvironmentPolicy>,
) -> RenderTargetPolicy {
    let policy = policy.cloned().unwrap_or_default();
    match environment {
        Some(environment) => policy.merged(&environment.0),
        None => policy,
    }
}

#[cfg(feature = "upscaling")]
#[allow(clippy::too_many_arguments)]
fn sync_capabilities(
    mut capabilities: ResMut<RendererCapabilities>,
    mut reasons: ResMut<UpscalerReasons>,
    compatibility: Option<Res<RendererCompatibility>>,
    frame_gen_support: Option<Res<bevy_upscalers::FrameGenSupport>>,
    status: Option<Res<bevy_upscalers::UpscalerStatus>>,
    policy: Option<Res<RenderTargetPolicy>>,
    environment: Option<Res<EnvironmentPolicy>>,
    device: Option<Res<DeviceSupport>>,
    lighting_reasons: Option<ResMut<LightingReasons>>,
    memory: Option<Res<GpuMemoryGate>>,
    before_gate: Option<ResMut<gpu_memory::BeforeGate>>,
) {
    // AO and Solari support are decided once, from the adapter's storage
    // formats and the device's features, not from the upscaler features this
    // system owns. Without a renderer there is nothing but what is there.
    let decided = device
        .as_ref()
        .map_or(*capabilities, |device| device.capabilities);
    let mut next = RendererCapabilities {
        ao_cortao: decided.ao_cortao,
        ao_bevy_vbao: decided.ao_bevy_vbao,
        ao_cacao: decided.ao_cacao,
        ao_hbao: decided.ao_hbao,
        lighting_solari: decided.lighting_solari,
        ..RendererCapabilities::default()
    };
    let pending = || Some("the renderer is still starting".to_string());
    let mut next_reasons = UpscalerReasons {
        fsr31: pending(),
        fsr4: pending(),
        dlss: pending(),
        xess: pending(),
        fsr1: pending(),
        metalfx: pending(),
        ..default()
    };

    if let Some(support) = frame_gen_support {
        next.upscaler_fsr31 = support.fsr;
        next.upscaler_fsr4 = support.fsr4;
        next.upscaler_dlss = support.dlss;
        next.upscaler_xess = support.xess;
        next.upscaler_fsr1 = support.fsr1;
        next.upscaler_metalfx = support.metalfx;
        next.frame_generation_fsr = support.fsr;
        next.frame_generation_dlss = support.dlss_generated_frames > 0;
    }
    if let Some(status) = status {
        next_reasons.fsr31 = status.fsr.clone();
        next_reasons.fsr4 = status.fsr4.clone();
        next_reasons.dlss = status.dlss.clone();
        next_reasons.xess = status.xess.clone();
        next_reasons.fsr1 = status.fsr1.clone();
        next_reasons.metalfx = status.metalfx.clone();
        next_reasons.fsr4_provider = status.fsr4_provider.clone();
        next_reasons.xess_version = status.xess_version.clone();
        next_reasons.fsr4_runtime_missing = status.fsr4_runtime_missing;
        next_reasons.xess_runtime_missing = status.xess_runtime_missing;
    }
    // What runs needs no reason, whatever else was reported.
    for (available, slot) in [
        (next.upscaler_fsr31, &mut next_reasons.fsr31),
        (next.upscaler_fsr4, &mut next_reasons.fsr4),
        (next.upscaler_dlss, &mut next_reasons.dlss),
        (next.upscaler_xess, &mut next_reasons.xess),
        (next.upscaler_fsr1, &mut next_reasons.fsr1),
        (next.upscaler_metalfx, &mut next_reasons.metalfx),
    ] {
        if available {
            *slot = None;
        }
    }

    if let Some(reason) =
        compatibility.and_then(|compatibility| compatibility.upscaler_blocked_reason())
    {
        next.upscaler_fsr31 = false;
        next.upscaler_fsr4 = false;
        next.upscaler_dlss = false;
        next.frame_generation_fsr = false;
        next.frame_generation_dlss = false;
        for slot in [
            &mut next_reasons.fsr31,
            &mut next_reasons.fsr4,
            &mut next_reasons.dlss,
        ] {
            if slot.is_none() {
                *slot = Some(reason.to_string());
            }
        }
    }

    next_reasons.failure = bevy_upscalers::last_upscaler_error().map(|(technique, error)| {
        let technique = match technique {
            bevy_upscalers::ActiveTechnique::Fsr => UpscalerTechnique::Fsr31,
            bevy_upscalers::ActiveTechnique::Fsr4 => UpscalerTechnique::Fsr4,
            bevy_upscalers::ActiveTechnique::Dlss => UpscalerTechnique::Dlss,
            bevy_upscalers::ActiveTechnique::Xess => UpscalerTechnique::Xess,
            bevy_upscalers::ActiveTechnique::Fsr1 => UpscalerTechnique::Fsr1,
            bevy_upscalers::ActiveTechnique::MetalFx => UpscalerTechnique::MetalFx,
            _ => UpscalerTechnique::Off,
        };
        (technique, error)
    });

    // What the application locks is unavailable, whatever could run.
    let policy = effective_policy(policy.as_deref(), environment.as_deref());
    policy.apply(&mut next, &mut next_reasons);
    let mut solari = if policy.is_locked(LightingTechnique::Solari) {
        Some(policy.reason(LightingTechnique::Solari))
    } else if let Some(device) = &device {
        device.solari.clone()
    } else {
        lighting_reasons
            .as_ref()
            .and_then(|reasons| reasons.solari.clone())
    };
    // What does not fit in the GPU's memory is unavailable as well, with
    // its reason; what could run without that is kept for the gate.
    if let Some(mut before) = before_gate {
        if before.capabilities != Some(next) {
            before.capabilities = Some(next);
        }
    }
    if let Some(memory) = memory {
        memory.apply(&mut next, &mut next_reasons, &mut solari);
    }
    if let Some(mut lighting_reasons) = lighting_reasons {
        if lighting_reasons.solari != solari {
            lighting_reasons.solari = solari;
        }
    }

    if *capabilities != next {
        *capabilities = next;
    }
    if *reasons != next_reasons {
        *reasons = next_reasons;
    }
}

#[cfg(not(feature = "upscaling"))]
#[allow(clippy::too_many_arguments)]
fn sync_capabilities(
    mut capabilities: ResMut<RendererCapabilities>,
    mut reasons: ResMut<UpscalerReasons>,
    policy: Option<Res<RenderTargetPolicy>>,
    environment: Option<Res<EnvironmentPolicy>>,
    device: Option<Res<DeviceSupport>>,
    lighting_reasons: Option<ResMut<LightingReasons>>,
    memory: Option<Res<GpuMemoryGate>>,
    before_gate: Option<ResMut<gpu_memory::BeforeGate>>,
) {
    let decided = device
        .as_ref()
        .map_or(*capabilities, |device| device.capabilities);
    let mut next = RendererCapabilities {
        ao_cortao: decided.ao_cortao,
        ao_bevy_vbao: decided.ao_bevy_vbao,
        ao_cacao: decided.ao_cacao,
        ao_hbao: decided.ao_hbao,
        lighting_solari: decided.lighting_solari,
        ..RendererCapabilities::default()
    };
    let off = || Some("built without the `upscaling` feature".to_string());
    let mut next_reasons = UpscalerReasons {
        fsr31: off(),
        fsr4: off(),
        dlss: off(),
        xess: off(),
        fsr1: off(),
        metalfx: off(),
        ..default()
    };

    // What the application locks is unavailable, whatever could run.
    let policy = effective_policy(policy.as_deref(), environment.as_deref());
    policy.apply(&mut next, &mut next_reasons);
    let mut solari = if policy.is_locked(LightingTechnique::Solari) {
        Some(policy.reason(LightingTechnique::Solari))
    } else if let Some(device) = &device {
        device.solari.clone()
    } else {
        lighting_reasons
            .as_ref()
            .and_then(|reasons| reasons.solari.clone())
    };
    // What does not fit in the GPU's memory is unavailable as well, with
    // its reason; what could run without that is kept for the gate.
    if let Some(mut before) = before_gate {
        if before.capabilities != Some(next) {
            before.capabilities = Some(next);
        }
    }
    if let Some(memory) = memory {
        memory.apply(&mut next, &mut next_reasons, &mut solari);
    }
    if let Some(mut lighting_reasons) = lighting_reasons {
        if lighting_reasons.solari != solari {
            lighting_reasons.solari = solari;
        }
    }

    if *capabilities != next {
        *capabilities = next;
    }
    if *reasons != next_reasons {
        *reasons = next_reasons;
    }
}

/// The AO technique that runs on a camera with `ao` selected (one the
/// renderer supports): none while Solari lights it. Solari traces its
/// occlusion and never reads a screen-space AO texture, so the selection is
/// kept and the pass is not run.
pub(crate) fn running_ao(
    ao: AoTechnique,
    lighting: LightingTechnique,
    capabilities: &RendererCapabilities,
) -> AoTechnique {
    if lighting == LightingTechnique::Solari && capabilities.lighting_solari {
        AoTechnique::Off
    } else {
        ao
    }
}

#[allow(clippy::type_complexity)]
fn sync_ao_technique(
    mut commands: Commands,
    capabilities: Res<RendererCapabilities>,
    mut cameras: Query<(
        Entity,
        &mut RenderFeatures,
        Option<&mut Cortao>,
        Option<&mut Cacao>,
        Option<&mut Hbao>,
        Option<&mut ScreenSpaceAmbientOcclusion>,
    )>,
) {
    for (entity, mut features, cortao, cacao, hbao, ssao) in &mut cameras {
        let effective = if capabilities.supports_ao(features.ao) {
            features.ao
        } else if capabilities.ao_bevy_vbao {
            AoTechnique::BevyVbao
        } else {
            AoTechnique::Off
        };
        if features.ao != effective {
            features.ao = effective;
        }
        let effective = running_ao(effective, features.lighting, &capabilities);

        match effective {
            AoTechnique::Cortao => {
                if let Some(mut cortao) = cortao {
                    if !cortao.enabled {
                        cortao.enabled = true;
                    }
                    // The occlusion goes into the ambient light, so the
                    // full-screen multiply is off. The two views that show
                    // CORTAO's own buffers are left as they were asked for.
                    if cortao.display == bevy_cortao::CortaoDisplay::Composite {
                        cortao.display = bevy_cortao::CortaoDisplay::SceneOnly;
                    }
                } else {
                    commands.entity(entity).insert(Cortao {
                        enabled: true,
                        display: bevy_cortao::CortaoDisplay::SceneOnly,
                        ..default()
                    });
                }

                if let Some(mut cacao) = cacao {
                    cacao.enabled = false;
                }
                if let Some(mut hbao) = hbao {
                    if hbao.enabled {
                        hbao.enabled = false;
                    }
                }

                if let Some(mut ssao) = ssao {
                    // Keep the component present for the PBR binding. The
                    // render-world bridge skips Bevy's SSAO dispatch, so the
                    // quality preset only affects preparation work.
                    if ssao.quality_level != ScreenSpaceAmbientOcclusionQualityLevel::Low {
                        ssao.quality_level = ScreenSpaceAmbientOcclusionQualityLevel::Low;
                    }
                    if ssao.radius != features.gtao_radius {
                        ssao.radius = features.gtao_radius;
                    }
                    if ssao.constant_object_thickness != features.gtao_thickness {
                        ssao.constant_object_thickness = features.gtao_thickness;
                    }
                } else {
                    commands.entity(entity).insert(ScreenSpaceAmbientOcclusion {
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Low,
                        radius: features.gtao_radius,
                        constant_object_thickness: features.gtao_thickness,
                    });
                }
            }
            AoTechnique::BevyVbao => {
                if let Some(mut cortao) = cortao {
                    if cortao.enabled {
                        cortao.enabled = false;
                    }
                }

                if let Some(mut cacao) = cacao {
                    cacao.enabled = false;
                }
                if let Some(mut hbao) = hbao {
                    if hbao.enabled {
                        hbao.enabled = false;
                    }
                }

                if let Some(mut ssao) = ssao {
                    if ssao.quality_level != features.gtao_quality {
                        ssao.quality_level = features.gtao_quality;
                    }
                    if ssao.radius != features.gtao_radius {
                        ssao.radius = features.gtao_radius;
                    }
                    if ssao.constant_object_thickness != features.gtao_thickness {
                        ssao.constant_object_thickness = features.gtao_thickness;
                    }
                } else {
                    commands.entity(entity).insert(ScreenSpaceAmbientOcclusion {
                        quality_level: features.gtao_quality,
                        radius: features.gtao_radius,
                        constant_object_thickness: features.gtao_thickness,
                    });
                }
            }
            AoTechnique::Cacao => {
                if let Some(mut cortao) = cortao {
                    if cortao.enabled {
                        cortao.enabled = false;
                    }
                }
                if let Some(mut hbao) = hbao {
                    if hbao.enabled {
                        hbao.enabled = false;
                    }
                }

                if let Some(mut cacao) = cacao {
                    if !cacao.enabled {
                        cacao.enabled = true;
                    }
                    if cacao.radius != features.cacao_radius {
                        cacao.radius = features.cacao_radius;
                    }
                    if cacao.strength != features.cacao_strength {
                        cacao.strength = features.cacao_strength;
                    }
                    if cacao.quality != features.cacao_quality {
                        cacao.quality = features.cacao_quality;
                    }
                    if cacao.half_resolution != features.cacao_half_resolution {
                        cacao.half_resolution = features.cacao_half_resolution;
                    }
                } else {
                    commands.entity(entity).insert(Cacao {
                        radius: features.cacao_radius,
                        strength: features.cacao_strength,
                        quality: features.cacao_quality,
                        half_resolution: features.cacao_half_resolution,
                        enabled: true,
                    });
                }

                // CACAO uses the same PBR AO slot as CORTAO. Keep the component
                // for its binding, but skip Bevy's VBAO dispatch in the bridge.
                if let Some(mut ssao) = ssao {
                    if ssao.quality_level != ScreenSpaceAmbientOcclusionQualityLevel::Low {
                        ssao.quality_level = ScreenSpaceAmbientOcclusionQualityLevel::Low;
                    }
                } else {
                    commands.entity(entity).insert(ScreenSpaceAmbientOcclusion {
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Low,
                        radius: features.gtao_radius,
                        constant_object_thickness: features.gtao_thickness,
                    });
                }
            }
            AoTechnique::Hbao => {
                if let Some(mut cortao) = cortao {
                    if cortao.enabled {
                        cortao.enabled = false;
                    }
                }
                if let Some(mut cacao) = cacao {
                    if cacao.enabled {
                        cacao.enabled = false;
                    }
                }

                if let Some(mut hbao) = hbao {
                    if !hbao.enabled {
                        hbao.enabled = true;
                    }
                    if hbao.radius != features.hbao_radius {
                        hbao.radius = features.hbao_radius;
                    }
                    if hbao.intensity != features.hbao_intensity {
                        hbao.intensity = features.hbao_intensity;
                    }
                    if hbao.quality != features.hbao_quality {
                        hbao.quality = features.hbao_quality;
                    }
                    if hbao.half_resolution != features.hbao_half_resolution {
                        hbao.half_resolution = features.hbao_half_resolution;
                    }
                } else {
                    commands.entity(entity).insert(Hbao {
                        radius: features.hbao_radius,
                        intensity: features.hbao_intensity,
                        quality: features.hbao_quality,
                        half_resolution: features.hbao_half_resolution,
                        ..default()
                    });
                }

                // HBAO uses the same PBR AO slot as CORTAO and CACAO. Keep the
                // component for its binding; the bridge skips Bevy's VBAO
                // dispatch.
                if let Some(mut ssao) = ssao {
                    if ssao.quality_level != ScreenSpaceAmbientOcclusionQualityLevel::Low {
                        ssao.quality_level = ScreenSpaceAmbientOcclusionQualityLevel::Low;
                    }
                } else {
                    commands.entity(entity).insert(ScreenSpaceAmbientOcclusion {
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Low,
                        radius: features.gtao_radius,
                        constant_object_thickness: features.gtao_thickness,
                    });
                }
            }
            AoTechnique::Off => {
                if let Some(mut cortao) = cortao {
                    if cortao.enabled {
                        cortao.enabled = false;
                    }
                }
                if let Some(mut cacao) = cacao {
                    cacao.enabled = false;
                }
                if let Some(mut hbao) = hbao {
                    if hbao.enabled {
                        hbao.enabled = false;
                    }
                }
                commands
                    .entity(entity)
                    .remove::<ScreenSpaceAmbientOcclusion>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_ao_with(
        features: RenderFeatures,
        ssao: Option<ScreenSpaceAmbientOcclusion>,
        capabilities: RendererCapabilities,
    ) -> (RenderFeatures, bool, Option<ScreenSpaceAmbientOcclusion>) {
        let mut app = App::new();
        app.insert_resource(capabilities)
            .add_systems(Update, sync_ao_technique);

        let mut entity = app.world_mut().spawn((features, Cortao::default()));
        if let Some(ssao) = ssao {
            entity.insert(ssao);
        }
        let entity = entity.id();
        app.update();

        let entity = app.world().entity(entity);
        let features = entity.get::<RenderFeatures>().unwrap().clone();
        let cortao_enabled = entity.get::<Cortao>().unwrap().enabled;
        let ssao = entity.get::<ScreenSpaceAmbientOcclusion>().cloned();
        (features, cortao_enabled, ssao)
    }

    fn run_ao(
        features: RenderFeatures,
        ssao: Option<ScreenSpaceAmbientOcclusion>,
    ) -> (bool, Option<ScreenSpaceAmbientOcclusion>) {
        let (_, cortao_enabled, ssao) =
            run_ao_with(features, ssao, RendererCapabilities::default());
        (cortao_enabled, ssao)
    }

    #[test]
    fn no_screen_space_ao_runs_under_solari() {
        let solari = RendererCapabilities {
            lighting_solari: true,
            ..default()
        };
        let lit = LightingTechnique::Solari;
        assert_eq!(
            running_ao(AoTechnique::Cortao, lit, &solari),
            AoTechnique::Off
        );
        // Selected but unable to run: the rasterised lighting needs its AO.
        let raster = RendererCapabilities::default();
        assert_eq!(
            running_ao(AoTechnique::Cortao, lit, &raster),
            AoTechnique::Cortao
        );
        assert_eq!(
            running_ao(AoTechnique::Hbao, LightingTechnique::default(), &solari),
            AoTechnique::Hbao
        );
    }

    #[cfg(feature = "upscaling")]
    #[test]
    fn intel_dx12_driver_branch_is_recognised() {
        assert!(intel_dx12_driver_blocked("32.0.101.7095"));
        assert!(intel_dx12_driver_blocked("33.0.0.1"));
        assert!(intel_dx12_driver_blocked("Intel Corporation"));
        assert!(!intel_dx12_driver_blocked("31.0.101.3962"));
        assert!(!intel_dx12_driver_blocked("30.0.101.1340"));
    }

    #[cfg(feature = "upscaling")]
    #[test]
    fn intel_dx12_blocks_fsr_and_dlss_but_keeps_xess() {
        let mut app = App::new();
        app.insert_resource(RendererCapabilities::default())
            .init_resource::<UpscalerReasons>()
            .insert_resource(RendererCompatibility { intel_dx12: true });

        let mut support = bevy_upscalers::FrameGenSupport::default();
        support.fsr = true;
        support.fsr4 = true;
        support.dlss = true;
        support.xess = true;
        support.dlss_generated_frames = 1;
        app.insert_resource(support)
            .add_systems(Update, sync_capabilities);
        app.update();

        let capabilities = *app.world().resource::<RendererCapabilities>();
        assert!(!capabilities.upscaler_fsr31);
        assert!(!capabilities.upscaler_fsr4);
        assert!(!capabilities.upscaler_dlss);
        assert!(capabilities.upscaler_xess);
        assert!(!capabilities.frame_generation_fsr);
        assert!(!capabilities.frame_generation_dlss);

        // The gate is the reason the menu shows, not a silent switch.
        let reasons = app.world().resource::<UpscalerReasons>();
        assert!(reasons.reason(UpscalerTechnique::Fsr31).is_some());
        assert!(reasons.reason(UpscalerTechnique::Dlss).is_some());
        assert!(reasons.reason(UpscalerTechnique::Xess).is_none());
    }

    #[test]
    fn a_locked_target_leaves_the_capabilities_and_comes_back() {
        let mut app = App::new();
        let device = RendererCapabilities {
            lighting_solari: true,
            ..default()
        };
        app.insert_resource(device)
            .init_resource::<UpscalerReasons>()
            .insert_resource(LightingReasons { solari: None })
            .insert_resource(DeviceSupport {
                capabilities: device,
                solari: None,
            })
            .insert_resource(
                RenderTargetPolicy::default()
                    .lock(LightingTechnique::Solari)
                    .lock(AoTechnique::Cacao),
            )
            .insert_resource(EnvironmentPolicy(
                RenderTargetPolicy::default().lock(AoTechnique::Cortao),
            ))
            .add_systems(Update, sync_capabilities);
        app.update();

        let capabilities = *app.world().resource::<RendererCapabilities>();
        assert!(!capabilities.supports_lighting(LightingTechnique::Solari));
        assert!(!capabilities.supports_ao(AoTechnique::Cacao));
        // The environment's lock counts as well.
        assert!(!capabilities.supports_ao(AoTechnique::Cortao));
        assert!(capabilities.supports_ao(AoTechnique::BevyVbao));
        assert_eq!(
            app.world().resource::<LightingReasons>().solari.as_deref(),
            Some(RenderTargetPolicy::REASON)
        );

        // Unlocked again, what the device can do is back.
        app.insert_resource(RenderTargetPolicy::default());
        app.update();
        let capabilities = *app.world().resource::<RendererCapabilities>();
        assert!(capabilities.supports_lighting(LightingTechnique::Solari));
        assert!(capabilities.supports_ao(AoTechnique::Cacao));
        assert!(!capabilities.supports_ao(AoTechnique::Cortao));
        assert_eq!(app.world().resource::<LightingReasons>().solari, None);
    }

    #[test]
    fn cortao_selection_enables_bridge_slot() {
        let (cortao_enabled, ssao) = run_ao(RenderFeatures::default(), None);
        assert!(cortao_enabled);
        let ssao = ssao.expect("CORTAO keeps the SSAO component as the PBR bridge");
        assert_eq!(
            ssao.quality_level,
            ScreenSpaceAmbientOcclusionQualityLevel::Low
        );
    }

    #[test]
    fn gtao_selection_uses_gtao_quality() {
        let features = RenderFeatures {
            ao: AoTechnique::BevyVbao,
            ..default()
        };
        let (cortao_enabled, ssao) = run_ao(features, None);
        assert!(!cortao_enabled);
        assert_eq!(
            ssao.expect("GTAO needs the SSAO component").quality_level,
            ScreenSpaceAmbientOcclusionQualityLevel::High
        );
    }

    #[test]
    fn cacao_selection_keeps_bridge_slot_and_disables_cortao() {
        let features = RenderFeatures {
            ao: AoTechnique::Cacao,
            ..default()
        };
        let (cortao_enabled, ssao) = run_ao(features, None);
        assert!(!cortao_enabled);
        let ssao = ssao.expect("CACAO needs the SSAO component as the ambient bridge");
        assert_eq!(
            ssao.quality_level,
            ScreenSpaceAmbientOcclusionQualityLevel::Low
        );
    }

    #[test]
    fn cacao_is_a_supported_ao_technique() {
        assert!(RendererCapabilities::default().supports_ao(AoTechnique::Cacao));
    }

    #[test]
    fn unsupported_cacao_falls_back_to_vbao() {
        let features = RenderFeatures {
            ao: AoTechnique::Cacao,
            ..default()
        };
        let capabilities = RendererCapabilities {
            ao_cacao: false,
            ..default()
        };
        let (features, cortao_enabled, ssao) = run_ao_with(features, None, capabilities);
        assert_eq!(features.ao, AoTechnique::BevyVbao);
        assert!(!cortao_enabled);
        assert!(ssao.is_some());
    }

    #[test]
    fn hbao_selection_keeps_bridge_slot_and_disables_cortao() {
        let features = RenderFeatures {
            ao: AoTechnique::Hbao,
            ..default()
        };
        let (cortao_enabled, ssao) = run_ao(features, None);
        assert!(!cortao_enabled);
        let ssao = ssao.expect("HBAO needs the SSAO component as the ambient bridge");
        assert_eq!(
            ssao.quality_level,
            ScreenSpaceAmbientOcclusionQualityLevel::Low
        );
    }

    #[test]
    fn hbao_selection_inserts_the_component_from_the_features() {
        let mut app = App::new();
        app.insert_resource(RendererCapabilities::default())
            .add_systems(Update, sync_ao_technique);
        let entity = app
            .world_mut()
            .spawn(RenderFeatures {
                ao: AoTechnique::Hbao,
                hbao_radius: 1.25,
                hbao_intensity: 2.0,
                hbao_quality: HbaoQuality::Low,
                hbao_half_resolution: false,
                ..default()
            })
            .id();
        app.update();

        let hbao = app.world().entity(entity).get::<Hbao>().unwrap().clone();
        assert!(hbao.enabled);
        assert_eq!(hbao.radius, 1.25);
        assert_eq!(hbao.intensity, 2.0);
        assert_eq!(hbao.quality, HbaoQuality::Low);
        assert!(!hbao.half_resolution);

        // Another technique leaves the component and turns it off.
        app.world_mut()
            .entity_mut(entity)
            .get_mut::<RenderFeatures>()
            .unwrap()
            .ao = AoTechnique::Cacao;
        app.update();
        assert!(!app.world().entity(entity).get::<Hbao>().unwrap().enabled);
    }

    #[test]
    fn hbao_is_a_supported_ao_technique() {
        assert!(RendererCapabilities::default().supports_ao(AoTechnique::Hbao));
    }

    #[test]
    fn unsupported_hbao_falls_back_to_vbao() {
        let features = RenderFeatures {
            ao: AoTechnique::Hbao,
            ..default()
        };
        let capabilities = RendererCapabilities {
            ao_hbao: false,
            ..default()
        };
        let (features, cortao_enabled, ssao) = run_ao_with(features, None, capabilities);
        assert_eq!(features.ao, AoTechnique::BevyVbao);
        assert!(!cortao_enabled);
        assert!(ssao.is_some());
    }

    #[test]
    fn the_techniques_are_listed_in_order_with_their_labels() {
        assert_eq!(
            AoTechnique::ALL,
            [
                AoTechnique::Cortao,
                AoTechnique::BevyVbao,
                AoTechnique::Cacao,
                AoTechnique::Hbao,
                AoTechnique::Off,
            ]
        );
        let labels = AoTechnique::ALL.map(AoTechnique::label);
        assert_eq!(labels, ["CORTAO", "Bevy VBAO", "CACAO", "HBAO", "Off"]);
    }

    #[test]
    fn off_removes_ssao_and_disables_cortao() {
        let features = RenderFeatures {
            ao: AoTechnique::Off,
            ..default()
        };
        let (cortao_enabled, ssao) = run_ao(features, Some(ScreenSpaceAmbientOcclusion::default()));
        assert!(!cortao_enabled);
        assert!(ssao.is_none());
    }
}
