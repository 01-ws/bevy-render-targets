//! Denoisers for Solari's raytraced lighting.
//!
//! Solari (as of Bevy 0.20) traces a handful of rays per pixel and has no
//! denoiser of its own: its picture is noise until something averages it.
//! [`RenderFeatures::solari_denoiser`] selects what does, per camera:
//!
//! - [`SolariDenoiser::None`]: nothing. A temporal upscaler or TAA averages
//!   some of the noise away, ReSTIR ([`RenderFeatures::solari_restir`]) makes
//!   less of it in the first place.
//! - [`SolariDenoiser::DlssRayReconstruction`]: NVIDIA DLSS Ray
//!   Reconstruction, on an RTX GPU with the `dlss` feature built in. It is an
//!   upscaler as well, and takes the place of [`RenderFeatures::upscaler`]
//!   while it runs: [`RenderFeatures::upscaler_quality`] is its quality, and
//!   an upscaler of [`UpscalerTechnique::Off`] means full resolution.
//! - [`SolariDenoiser::MetalFxDenoiser`]: Apple's MetalFX denoised scaler,
//!   on Apple silicon with macOS 26. Like Ray Reconstruction it upscales as
//!   well and takes the upscaler's place.
//! - [`SolariDenoiser::Svgf`]: this crate's own filter in WGSL, on any GPU
//!   that runs Solari. The upscaler or TAA follows it as usual.
//!
//! A denoiser that cannot run is never replaced by another one: the selection
//! is kept, the camera renders as with [`SolariDenoiser::None`], and
//! [`SolariDenoiserReasons`] says why.

use bevy::prelude::*;

use crate::{
    LightingReasons, LightingTechnique, RenderFeatures, RendererCapabilities, UpscalerReasons,
    UpscalerTechnique,
};

/// What takes the noise out of Solari's lighting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect)]
pub enum SolariDenoiser {
    /// Nothing: the picture is as noisy as the rays are few.
    #[default]
    None,
    /// NVIDIA DLSS Ray Reconstruction. Denoises and upscales in one step, in
    /// place of the upscaler. See [`SolariDenoiserReasons`].
    DlssRayReconstruction,
    /// Apple's MetalFX temporal denoised scaler. Denoises and upscales in one
    /// step, in place of the upscaler, like Ray Reconstruction.
    MetalFxDenoiser,
    /// This crate's spatiotemporal variance-guided filter: no vendor SDK, any
    /// GPU that runs Solari. Blurrier than Ray Reconstruction, above all in
    /// reflections.
    Svgf,
}

impl SolariDenoiser {
    pub const ALL: [Self; 4] = [
        Self::None,
        Self::DlssRayReconstruction,
        Self::MetalFxDenoiser,
        Self::Svgf,
    ];

    /// The technique's plain name, for a settings menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::DlssRayReconstruction => "DLSS RR",
            Self::MetalFxDenoiser => "MetalFX Denoiser",
            Self::Svgf => "SVGF",
        }
    }

    /// The name used in text: command lines and the environment.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::DlssRayReconstruction => "dlss-rr",
            Self::MetalFxDenoiser => "metalfx-denoiser",
            Self::Svgf => "svgf",
        }
    }

    /// The denoiser `name` stands for (see [`Self::name`]; `off`, `dlssrr`,
    /// `rr`, `dlssd` and `metalfx` are understood as well).
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "0" => Some(Self::None),
            "dlss-rr" | "dlss_rr" | "dlssrr" | "rr" | "dlssd" | "ray-reconstruction" => {
                Some(Self::DlssRayReconstruction)
            }
            "metalfx-denoiser" | "metalfx_denoiser" | "metalfx" | "mfx" | "metalfx-rr" => {
                Some(Self::MetalFxDenoiser)
            }
            "svgf" | "atrous" | "a-trous" | "wgsl" => Some(Self::Svgf),
            _ => None,
        }
    }

    /// Whether this denoiser upscales as well, and takes the place of
    /// [`RenderFeatures::upscaler`] while it runs.
    pub fn upscales(self) -> bool {
        matches!(self, Self::DlssRayReconstruction | Self::MetalFxDenoiser)
    }

    /// Whether ReSTIR ([`RenderFeatures::solari_restir`]) is worth its frame
    /// time with this denoiser, on the hardware this was measured on (see
    /// `docs/solari-denoising.md`). A settings menu sets it when the denoiser
    /// changes; the player can still switch it.
    pub fn default_restir(self) -> bool {
        match self {
            // Without a denoiser ReSTIR is what makes the picture readable.
            Self::None => true,
            // Ray Reconstruction is trained on noisy input and copes without.
            Self::DlssRayReconstruction => false,
            // The same kind of denoiser; on the A18 Pro ReSTIR is too dear anyway.
            Self::MetalFxDenoiser => false,
            // Stills are as clean without, and on the RX 6850M XT ReSTIR
            // takes the frame rate from 21 to 9.
            Self::Svgf => false,
        }
    }
}

/// Why each Solari denoiser cannot run here, for settings menus. `None` means
/// it can. Updated every frame, like [`UpscalerReasons`].
#[derive(Resource, Clone, Debug, PartialEq, Eq)]
pub struct SolariDenoiserReasons {
    pub dlss_ray_reconstruction: Option<String>,
    pub metalfx_denoiser: Option<String>,
    pub svgf: Option<String>,
}

impl Default for SolariDenoiserReasons {
    fn default() -> Self {
        Self {
            dlss_ray_reconstruction: Some(
                built_without()
                    .unwrap_or("the renderer is still starting")
                    .to_string(),
            ),
            metalfx_denoiser: Some(
                cfg!(not(feature = "solari"))
                    .then_some("built without the `solari` feature")
                    .unwrap_or("the renderer is still starting")
                    .to_string(),
            ),
            svgf: Some(
                cfg!(not(feature = "solari"))
                    .then_some("built without the `solari` feature")
                    .unwrap_or("the renderer is still starting")
                    .to_string(),
            ),
        }
    }
}

impl SolariDenoiserReasons {
    /// Why `denoiser` cannot run; `None` when it can.
    pub fn reason(&self, denoiser: SolariDenoiser) -> Option<&str> {
        match denoiser {
            SolariDenoiser::None => None,
            SolariDenoiser::DlssRayReconstruction => self.dlss_ray_reconstruction.as_deref(),
            SolariDenoiser::MetalFxDenoiser => self.metalfx_denoiser.as_deref(),
            SolariDenoiser::Svgf => self.svgf.as_deref(),
        }
    }

    /// Whether `denoiser` can run here.
    pub fn supports(&self, denoiser: SolariDenoiser) -> bool {
        self.reason(denoiser).is_none()
    }
}

/// What DLSS Ray Reconstruction on Solari was built without, if anything.
fn built_without() -> Option<&'static str> {
    if cfg!(not(feature = "solari")) {
        Some("built without the `solari` feature")
    } else if cfg!(not(feature = "dlss")) {
        Some("built without the `dlss` feature")
    } else {
        None
    }
}

/// Why DLSS Ray Reconstruction cannot denoise Solari here. `ray_reconstruction`
/// is what the upscaler crate found out about the feature itself.
fn ray_reconstruction_reason(
    capabilities: &RendererCapabilities,
    upscalers: &UpscalerReasons,
    lighting: &LightingReasons,
    ray_reconstruction: Option<&str>,
) -> Option<String> {
    if let Some(reason) = built_without() {
        return Some(reason.to_string());
    }
    if !capabilities.lighting_solari {
        let why = lighting.solari.as_deref().unwrap_or("unavailable");
        return Some(format!("Solari does not run here: {why}"));
    }
    // An application that locks DLSS, or a GPU without it, has none of it.
    if !capabilities.upscaler_dlss {
        let why = upscalers.dlss.as_deref().unwrap_or("unavailable");
        return Some(format!("DLSS does not run here: {why}"));
    }
    ray_reconstruction.map(str::to_string)
}

/// Why the MetalFX denoised scaler cannot denoise Solari here. `denoiser` is
/// what the upscaler crate found out about the scaler itself.
fn metalfx_denoiser_reason(
    capabilities: &RendererCapabilities,
    upscalers: &UpscalerReasons,
    lighting: &LightingReasons,
    denoiser: Option<&str>,
) -> Option<String> {
    if cfg!(not(feature = "solari")) {
        return Some("built without the `solari` feature".to_string());
    }
    if !capabilities.lighting_solari {
        let why = lighting.solari.as_deref().unwrap_or("unavailable");
        return Some(format!("Solari does not run here: {why}"));
    }
    // An application that locks MetalFX, or a GPU without it, has none of it.
    if !capabilities.upscaler_metalfx {
        let why = upscalers.metalfx.as_deref().unwrap_or("unavailable");
        return Some(format!("MetalFX does not run here: {why}"));
    }
    denoiser.map(str::to_string)
}

/// Why this crate's own filter cannot denoise Solari here: only where Solari
/// itself cannot run.
fn svgf_reason(capabilities: &RendererCapabilities, lighting: &LightingReasons) -> Option<String> {
    if cfg!(not(feature = "solari")) {
        return Some("built without the `solari` feature".to_string());
    }
    if !capabilities.lighting_solari {
        let why = lighting.solari.as_deref().unwrap_or("unavailable");
        return Some(format!("Solari does not run here: {why}"));
    }
    None
}

/// The denoiser that runs on a camera with these features: the selected one
/// where Solari lights the camera and the denoiser can run, otherwise none.
pub fn active_solari_denoiser(
    features: &RenderFeatures,
    capabilities: &RendererCapabilities,
    reasons: &SolariDenoiserReasons,
) -> SolariDenoiser {
    let solari = features.lighting == LightingTechnique::Solari && capabilities.lighting_solari;
    if solari && reasons.supports(features.solari_denoiser) {
        features.solari_denoiser
    } else {
        SolariDenoiser::None
    }
}

/// The upscaler and quality a camera runs with: its own, unless a denoiser
/// that upscales takes their place. The flag says the upscaler runs as its
/// vendor's ray reconstruction.
#[cfg_attr(not(feature = "upscaling"), allow(dead_code))]
pub(crate) fn effective_upscaler(
    features: &RenderFeatures,
    capabilities: &RendererCapabilities,
    reasons: Option<&SolariDenoiserReasons>,
) -> (UpscalerTechnique, crate::UpscalerQuality, bool) {
    let denoiser = reasons.map_or(SolariDenoiser::None, |reasons| {
        active_solari_denoiser(features, capabilities, reasons)
    });
    match denoiser {
        SolariDenoiser::DlssRayReconstruction | SolariDenoiser::MetalFxDenoiser => {
            let quality = if features.upscaler == UpscalerTechnique::Off {
                crate::UpscalerQuality::NativeAa
            } else {
                features.upscaler_quality
            };
            let technique = if denoiser == SolariDenoiser::MetalFxDenoiser {
                UpscalerTechnique::MetalFx
            } else {
                UpscalerTechnique::Dlss
            };
            (technique, quality, true)
        }
        SolariDenoiser::None | SolariDenoiser::Svgf => {
            // No stand-ins: an unsupported request runs no upscaler at all.
            let upscaler = if capabilities.supports_upscaler(features.upscaler) {
                features.upscaler
            } else {
                UpscalerTechnique::Off
            };
            (upscaler, features.upscaler_quality, false)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_denoiser_reasons(
    capabilities: Res<RendererCapabilities>,
    upscalers: Res<UpscalerReasons>,
    lighting: Res<LightingReasons>,
    #[cfg(feature = "upscaling")] status: Option<Res<bevy_upscalers::UpscalerStatus>>,
    policy: Option<Res<crate::RenderTargetPolicy>>,
    environment: Option<Res<crate::policy::EnvironmentPolicy>>,
    memory: Option<Res<crate::GpuMemoryGate>>,
    before_gate: Option<ResMut<crate::gpu_memory::BeforeGate>>,
    mut reasons: ResMut<SolariDenoiserReasons>,
) {
    #[cfg(feature = "upscaling")]
    let (ray_reconstruction, metalfx_denoiser) = match &status {
        Some(status) => (
            status.dlss_ray_reconstruction.as_deref(),
            status.metalfx_denoiser.as_deref(),
        ),
        None => (
            Some("the renderer is still starting"),
            Some("the renderer is still starting"),
        ),
    };
    #[cfg(not(feature = "upscaling"))]
    let (ray_reconstruction, metalfx_denoiser) =
        (None, Some("built without the `upscaling` feature"));
    let policy = crate::effective_policy(policy.as_deref(), environment.as_deref());
    let reasons_with = |capabilities: &RendererCapabilities| {
        let mut next = SolariDenoiserReasons {
            dlss_ray_reconstruction: ray_reconstruction_reason(
                capabilities,
                &upscalers,
                &lighting,
                ray_reconstruction,
            ),
            metalfx_denoiser: metalfx_denoiser_reason(
                capabilities,
                &upscalers,
                &lighting,
                metalfx_denoiser,
            ),
            svgf: svgf_reason(capabilities, &lighting),
        };
        // What the application locks is unavailable, whatever could run.
        let locked = |denoiser: SolariDenoiser| Some(policy.reason(denoiser));
        if policy.is_locked(SolariDenoiser::DlssRayReconstruction) {
            next.dlss_ray_reconstruction = locked(SolariDenoiser::DlssRayReconstruction);
        }
        if policy.is_locked(SolariDenoiser::MetalFxDenoiser) {
            next.metalfx_denoiser = locked(SolariDenoiser::MetalFxDenoiser);
        }
        if policy.is_locked(SolariDenoiser::Svgf) {
            next.svgf = locked(SolariDenoiser::Svgf);
        }
        next
    };
    let mut next = reasons_with(&capabilities);
    // The GPU memory gate: what it refuses is unavailable, with its reason;
    // what could run without it is kept for its next decision.
    if let Some(mut before) = before_gate {
        let without_gate = before
            .capabilities
            .map_or_else(|| next.clone(), |capabilities| reasons_with(&capabilities));
        before.set_denoisers(&without_gate);
    }
    if let Some(memory) = memory {
        memory.apply_denoisers(&mut next);
    }
    if *reasons != next {
        *reasons = next;
    }
}

pub(crate) fn build(app: &mut App) {
    app.register_type::<SolariDenoiser>()
        .init_resource::<SolariDenoiserReasons>();
    let sync = sync_denoiser_reasons.after(crate::sync_capabilities);
    #[cfg(feature = "upscaling")]
    let sync = sync.before(crate::upscaling::sync_upscaler);
    app.add_systems(Update, sync);
    #[cfg(all(feature = "solari", feature = "upscaling"))]
    crate::solari_denoise::build(app);
    #[cfg(feature = "solari")]
    crate::solari_svgf::build(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solari(denoiser: SolariDenoiser) -> RenderFeatures {
        RenderFeatures {
            lighting: LightingTechnique::Solari,
            solari_denoiser: denoiser,
            ..default()
        }
    }

    fn rtx() -> RendererCapabilities {
        RendererCapabilities {
            lighting_solari: true,
            upscaler_dlss: true,
            ..default()
        }
    }

    const AVAILABLE: SolariDenoiserReasons = SolariDenoiserReasons {
        dlss_ray_reconstruction: None,
        metalfx_denoiser: None,
        svgf: None,
    };

    #[test]
    fn names_round_trip() {
        for denoiser in SolariDenoiser::ALL {
            assert_eq!(SolariDenoiser::from_name(denoiser.name()), Some(denoiser));
        }
        assert_eq!(
            SolariDenoiser::from_name(" RR "),
            Some(SolariDenoiser::DlssRayReconstruction)
        );
        assert_eq!(SolariDenoiser::from_name("nrd"), None);
    }

    #[test]
    fn the_reason_names_what_is_in_the_way() {
        let (upscalers, lighting) = (UpscalerReasons::default(), LightingReasons { solari: None });
        let reason = |capabilities: &RendererCapabilities, upscalers: &UpscalerReasons| {
            ray_reconstruction_reason(capabilities, upscalers, &lighting, None)
        };
        if let Some(missing) = built_without() {
            // Whatever the machine has, this build has none of it.
            assert_eq!(reason(&rtx(), &upscalers).as_deref(), Some(missing));
            return;
        }
        assert_eq!(reason(&rtx(), &upscalers), None);

        // An AMD GPU: DLSS's own reason is passed on.
        let amd = RendererCapabilities {
            upscaler_dlss: false,
            ..rtx()
        };
        let upscalers = UpscalerReasons {
            dlss: Some("Radeon is not an NVIDIA GPU".into()),
            ..default()
        };
        assert_eq!(
            reason(&amd, &upscalers).as_deref(),
            Some("DLSS does not run here: Radeon is not an NVIDIA GPU")
        );

        // No ray queries: Solari's reason comes first.
        let lighting = LightingReasons {
            solari: Some("this GPU or graphics API lacks ray queries".into()),
        };
        let no_rays = RendererCapabilities {
            lighting_solari: false,
            ..rtx()
        };
        assert_eq!(
            ray_reconstruction_reason(&no_rays, &upscalers, &lighting, None).as_deref(),
            Some("Solari does not run here: this GPU or graphics API lacks ray queries")
        );

        // The crate's own filter only needs Solari.
        assert_eq!(svgf_reason(&amd, &LightingReasons { solari: None }), None);
        assert_eq!(
            svgf_reason(&no_rays, &lighting).as_deref(),
            Some("Solari does not run here: this GPU or graphics API lacks ray queries")
        );

        // The feature's own reason, e.g. a missing nvngx_dlssd.dll.
        assert_eq!(
            ray_reconstruction_reason(
                &rtx(),
                &UpscalerReasons::default(),
                &LightingReasons { solari: None },
                Some("its library is probably missing"),
            )
            .as_deref(),
            Some("its library is probably missing")
        );
    }

    #[test]
    fn a_denoiser_only_runs_with_solari_and_where_it_can() {
        let wanted = solari(SolariDenoiser::DlssRayReconstruction);
        assert_eq!(
            active_solari_denoiser(&wanted, &rtx(), &AVAILABLE),
            SolariDenoiser::DlssRayReconstruction
        );
        // Rasterised lighting has no noise to take out.
        let raster = RenderFeatures {
            lighting: LightingTechnique::Raster,
            ..wanted.clone()
        };
        assert_eq!(
            active_solari_denoiser(&raster, &rtx(), &AVAILABLE),
            SolariDenoiser::None
        );
        // Unavailable: nothing stands in, the selection stays.
        let unavailable = SolariDenoiserReasons {
            dlss_ray_reconstruction: Some("not here".into()),
            metalfx_denoiser: None,
            svgf: None,
        };
        assert_eq!(
            active_solari_denoiser(&wanted, &rtx(), &unavailable),
            SolariDenoiser::None
        );
        assert_eq!(
            wanted.solari_denoiser,
            SolariDenoiser::DlssRayReconstruction
        );
    }

    #[test]
    fn ray_reconstruction_takes_the_place_of_the_upscaler() {
        use crate::UpscalerQuality;

        // No upscaler selected: full resolution.
        let features = solari(SolariDenoiser::DlssRayReconstruction);
        assert_eq!(
            effective_upscaler(&features, &rtx(), Some(&AVAILABLE)),
            (UpscalerTechnique::Dlss, UpscalerQuality::NativeAa, true)
        );
        // Any upscaler selected: its quality, but DLSS does the work.
        let features = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr31,
            upscaler_quality: UpscalerQuality::Performance,
            ..features
        };
        assert_eq!(
            effective_upscaler(&features, &rtx(), Some(&AVAILABLE)),
            (UpscalerTechnique::Dlss, UpscalerQuality::Performance, true)
        );
        // The MetalFX denoiser does the same with MetalFX.
        let apple = RenderFeatures {
            solari_denoiser: SolariDenoiser::MetalFxDenoiser,
            ..features.clone()
        };
        assert!(SolariDenoiser::MetalFxDenoiser.upscales());
        assert!(!SolariDenoiser::Svgf.upscales());
        assert_eq!(
            effective_upscaler(&apple, &rtx(), Some(&AVAILABLE)),
            (
                UpscalerTechnique::MetalFx,
                UpscalerQuality::Performance,
                true
            )
        );
        // Without the denoiser the camera's own upscaler is back.
        let features = RenderFeatures {
            solari_denoiser: SolariDenoiser::None,
            ..features
        };
        let capabilities = RendererCapabilities {
            upscaler_fsr31: true,
            ..rtx()
        };
        assert_eq!(
            effective_upscaler(&features, &capabilities, Some(&AVAILABLE)),
            (
                UpscalerTechnique::Fsr31,
                UpscalerQuality::Performance,
                false
            )
        );
        // The crate's own filter leaves the upscaler alone.
        let filtered = RenderFeatures {
            solari_denoiser: SolariDenoiser::Svgf,
            ..features.clone()
        };
        assert_eq!(
            active_solari_denoiser(&filtered, &capabilities, &AVAILABLE),
            SolariDenoiser::Svgf
        );
        assert_eq!(
            effective_upscaler(&filtered, &capabilities, Some(&AVAILABLE)),
            (
                UpscalerTechnique::Fsr31,
                UpscalerQuality::Performance,
                false
            )
        );
        // Whatever the camera upscales with: the filter runs before it at
        // render resolution, and the selection is the camera's own.
        let every_upscaler = RendererCapabilities {
            upscaler_fsr1: true,
            upscaler_fsr31: true,
            upscaler_fsr4: true,
            upscaler_dlss: true,
            upscaler_xess: true,
            upscaler_metalfx: true,
            ..rtx()
        };
        for upscaler in [
            UpscalerTechnique::Off,
            UpscalerTechnique::Fsr1,
            UpscalerTechnique::Fsr31,
            UpscalerTechnique::Fsr4,
            UpscalerTechnique::Dlss,
            UpscalerTechnique::Xess,
            UpscalerTechnique::MetalFx,
        ] {
            let features = RenderFeatures {
                upscaler,
                ..filtered.clone()
            };
            assert_eq!(
                active_solari_denoiser(&features, &every_upscaler, &AVAILABLE),
                SolariDenoiser::Svgf
            );
            assert_eq!(
                effective_upscaler(&features, &every_upscaler, Some(&AVAILABLE)),
                (upscaler, UpscalerQuality::Performance, false),
                "{upscaler:?} keeps its place behind SVGF"
            );
        }
        // And an upscaler that cannot run is not replaced.
        let capabilities = RendererCapabilities {
            upscaler_fsr31: false,
            ..rtx()
        };
        assert_eq!(
            effective_upscaler(&features, &capabilities, None).0,
            UpscalerTechnique::Off
        );
    }
}
