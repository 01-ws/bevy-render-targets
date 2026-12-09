//! Which technique does the work, and what this machine can run.

use bevy::prelude::*;

/// The technique a camera asks for.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Technique {
    /// DLSS where it runs, otherwise FSR.
    #[default]
    Auto,
    /// NVIDIA DLSS. Nothing where it does not run.
    Dlss,
    /// AMD FSR 3.1. Nothing where it does not run.
    Fsr,
    /// AMD FSR Upscaling 4.x. Nothing where it does not run.
    Fsr4,
    /// Intel XeSS. Nothing where it does not run.
    Xess,
    /// AMD FSR 1: spatial, after anti-aliasing at the render resolution. Runs everywhere; the
    /// cheapest, for GPUs where the temporal techniques cost more than they save.
    Fsr1,
    /// Apple MetalFX temporal upscaling, on Metal. Nothing where it does not run.
    MetalFx,
}

/// The technique that does the work.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ActiveTechnique {
    /// NVIDIA DLSS.
    Dlss,
    /// AMD FSR 3.1.
    Fsr,
    /// AMD FSR Upscaling 4.x.
    Fsr4,
    /// Intel XeSS.
    Xess,
    /// AMD FSR 1.
    Fsr1,
    /// Apple MetalFX.
    MetalFx,
}

/// What this machine, its driver and the chosen graphics API can run.
///
/// A resource of the main world (and the render world) from the moment the renderer is up: after
/// [`Plugin::finish`], so in every schedule. Settings menus read it to offer what there is.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameGenSupport {
    /// FSR, upscaling and frame generation.
    pub fsr: bool,
    /// DLSS Super Resolution, upscaling.
    pub dlss: bool,
    /// DLSS Ray Reconstruction: denoises raytraced lighting, and upscales on the way.
    pub dlss_ray_reconstruction: bool,
    /// How many frames DLSS Frame Generation can put between two rendered ones: 0 where it does
    /// not run, 1 for ×2, 3 for ×4.
    pub dlss_generated_frames: u32,
    /// AMD FSR Upscaling 4.x.
    pub fsr4: bool,
    /// Intel XeSS super resolution.
    pub xess: bool,
    /// AMD FSR 1.
    pub fsr1: bool,
    /// Apple MetalFX temporal upscaling.
    pub metalfx: bool,
    /// The MetalFX denoised scaler: denoises raytraced lighting, and upscales on the way.
    pub metalfx_denoiser: bool,
}

/// Why each technique does not run here, and which native runtime version does.
///
/// Inserted next to [`FrameGenSupport`]. A `None` reason means the technique is
/// available. Nothing ever stands in for an unavailable technique: settings menus
/// show the reason instead.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct UpscalerStatus {
    /// Why FSR 3.1 is unavailable.
    pub fsr: Option<String>,
    /// Why DLSS Super Resolution is unavailable.
    pub dlss: Option<String>,
    /// Why DLSS Ray Reconstruction is unavailable.
    pub dlss_ray_reconstruction: Option<String>,
    /// Why FSR 4 is unavailable.
    pub fsr4: Option<String>,
    /// Why XeSS is unavailable.
    pub xess: Option<String>,
    /// Why FSR 1 is unavailable.
    pub fsr1: Option<String>,
    /// Why MetalFX is unavailable.
    pub metalfx: Option<String>,
    /// Why the MetalFX denoised scaler is unavailable.
    pub metalfx_denoiser: Option<String>,
    /// The FSR provider the AMD runtime selected, e.g. `4.1.2`.
    pub fsr4_provider: Option<String>,
    /// The XeSS runtime version, e.g. `3.0.2`.
    pub xess_version: Option<String>,
    /// FSR 4 is unavailable because its runtime DLL is not deployed on this machine (the reason
    /// is in [`fsr4`](Self::fsr4)): an installation error, not something this GPU cannot do.
    pub fsr4_runtime_missing: bool,
    /// XeSS is unavailable because its runtime DLL is not deployed on this machine (the reason
    /// is in [`xess`](Self::xess)): an installation error, not something this GPU cannot do.
    pub xess_runtime_missing: bool,
}

impl UpscalerStatus {
    /// Why `technique` does not run here; `None` when it does.
    pub fn reason(&self, technique: ActiveTechnique) -> Option<&str> {
        match technique {
            ActiveTechnique::Fsr => self.fsr.as_deref(),
            ActiveTechnique::Dlss => self.dlss.as_deref(),
            ActiveTechnique::Fsr4 => self.fsr4.as_deref(),
            ActiveTechnique::Xess => self.xess.as_deref(),
            ActiveTechnique::Fsr1 => self.fsr1.as_deref(),
            ActiveTechnique::MetalFx => self.metalfx.as_deref(),
        }
    }

    /// Whether `technique` does not run because its runtime is missing from this machine, which a
    /// test harness should count as a failure rather than as an unsupported configuration.
    pub fn runtime_missing(&self, technique: ActiveTechnique) -> bool {
        match technique {
            ActiveTechnique::Fsr4 => self.fsr4_runtime_missing,
            ActiveTechnique::Xess => self.xess_runtime_missing,
            _ => false,
        }
    }
}

impl FrameGenSupport {
    /// What upscales a camera asking for `technique`.
    pub fn upscaling(&self, technique: Technique) -> Option<ActiveTechnique> {
        choose(technique, *self)
    }

    /// What generates frames for a camera asking for `technique`.
    pub fn frame_generation(&self, technique: Technique) -> Option<ActiveTechnique> {
        // FSR 4, XeSS and MetalFX frame generation are not wired into this integration yet.
        choose(
            technique,
            FrameGenSupport {
                dlss: self.dlss_generated_frames > 0,
                fsr: self.fsr,
                ..default()
            },
        )
    }

    /// The highest [`FrameGeneration::multiplier`](crate::FrameGeneration::multiplier) `technique`
    /// reaches; 1 if it generates nothing.
    pub fn max_multiplier(&self, technique: Technique) -> u32 {
        match self.frame_generation(technique) {
            None => 1,
            Some(ActiveTechnique::Fsr) => 2,
            Some(ActiveTechnique::Dlss) => self.dlss_generated_frames + 1,
            Some(
                ActiveTechnique::Fsr4
                | ActiveTechnique::Xess
                | ActiveTechnique::Fsr1
                | ActiveTechnique::MetalFx,
            ) => 1,
        }
    }
}

fn choose(technique: Technique, support: FrameGenSupport) -> Option<ActiveTechnique> {
    let dlss = support.dlss.then_some(ActiveTechnique::Dlss);
    let fsr = support.fsr.then_some(ActiveTechnique::Fsr);
    let fsr4 = support.fsr4.then_some(ActiveTechnique::Fsr4);
    let xess = support.xess.then_some(ActiveTechnique::Xess);
    let fsr1 = support.fsr1.then_some(ActiveTechnique::Fsr1);
    let metalfx = support.metalfx.then_some(ActiveTechnique::MetalFx);
    match technique {
        // The vendor's own first; FSR 3.1 costs more than it saves on base Apple GPUs.
        Technique::Auto => dlss.or(fsr4).or(xess).or(metalfx).or(fsr).or(fsr1),
        Technique::Dlss => dlss,
        Technique::Fsr => fsr,
        Technique::Fsr4 => fsr4,
        Technique::Xess => xess,
        Technique::Fsr1 => fsr1,
        Technique::MetalFx => metalfx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: FrameGenSupport = FrameGenSupport {
        fsr: true,
        dlss: true,
        dlss_ray_reconstruction: true,
        dlss_generated_frames: 3,
        fsr4: true,
        xess: true,
        fsr1: true,
        metalfx: false,
        metalfx_denoiser: false,
    };

    #[test]
    fn auto_prefers_dlss_and_falls_back_to_fsr() {
        assert_eq!(ALL.upscaling(Technique::Auto), Some(ActiveTechnique::Dlss));
        let amd = FrameGenSupport {
            dlss: false,
            dlss_generated_frames: 0,
            fsr4: false,
            xess: false,
            ..ALL
        };
        assert_eq!(amd.upscaling(Technique::Auto), Some(ActiveTechnique::Fsr));
        // FSR 1 last: it is spatial.
        let fsr1_only = FrameGenSupport {
            fsr1: true,
            ..default()
        };
        assert_eq!(
            fsr1_only.upscaling(Technique::Auto),
            Some(ActiveTechnique::Fsr1)
        );
        assert_eq!(fsr1_only.frame_generation(Technique::Fsr1), None);
        assert_eq!(
            amd.frame_generation(Technique::Auto),
            Some(ActiveTechnique::Fsr)
        );
    }

    #[test]
    fn an_explicit_technique_has_no_stand_in() {
        let amd = FrameGenSupport {
            fsr: true,
            ..default()
        };
        assert_eq!(amd.upscaling(Technique::Dlss), None);
        assert_eq!(FrameGenSupport::default().upscaling(Technique::Fsr), None);
    }

    #[test]
    fn dlss_upscaling_does_not_imply_frame_generation() {
        let rtx_20 = FrameGenSupport {
            dlss_generated_frames: 0,
            ..ALL
        };
        assert_eq!(
            rtx_20.frame_generation(Technique::Auto),
            Some(ActiveTechnique::Fsr)
        );
    }

    #[test]
    fn native_vendor_techniques_are_selectable() {
        let amd = FrameGenSupport {
            dlss: false,
            fsr4: true,
            xess: false,
            ..ALL
        };
        assert_eq!(amd.upscaling(Technique::Auto), Some(ActiveTechnique::Fsr4));
        assert_eq!(amd.upscaling(Technique::Xess), None);

        let intel = FrameGenSupport {
            dlss: false,
            fsr4: false,
            xess: true,
            ..ALL
        };
        assert_eq!(
            intel.upscaling(Technique::Auto),
            Some(ActiveTechnique::Xess)
        );
        assert_eq!(intel.upscaling(Technique::Fsr), Some(ActiveTechnique::Fsr));
    }

    #[test]
    fn auto_prefers_metalfx_on_apple() {
        let apple = FrameGenSupport {
            fsr: true,
            fsr1: true,
            metalfx: true,
            ..default()
        };
        assert_eq!(
            apple.upscaling(Technique::Auto),
            Some(ActiveTechnique::MetalFx)
        );
        assert_eq!(apple.upscaling(Technique::Fsr), Some(ActiveTechnique::Fsr));
        assert_eq!(apple.max_multiplier(Technique::MetalFx), 1);
        assert_eq!(ALL.upscaling(Technique::MetalFx), None);
    }

    #[test]
    fn multipliers() {
        assert_eq!(ALL.max_multiplier(Technique::Dlss), 4);
        assert_eq!(ALL.max_multiplier(Technique::Fsr), 2);
        assert_eq!(
            FrameGenSupport::default().max_multiplier(Technique::Auto),
            1
        );
    }
}
