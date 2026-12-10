//! Which render targets an application offers its players.
//!
//! Three things decide whether a target can be used:
//!
//! 1. what is compiled in: the crate's Cargo features (`upscaling`, `fsr4`,
//!    `xess`, `dlss`, `solari`, ...);
//! 2. what the player's GPU, driver and graphics API can run, found out once
//!    the renderer is up;
//! 3. what the application allows: [`RenderTargetPolicy`], this module.
//!
//! All three end up in [`RendererCapabilities`], so a settings menu asks one
//! question (`supports_upscaler`, `supports_ao`, `supports_lighting`) and
//! lists what it gets. A locked target reports [`RenderTargetPolicy::REASON`]
//! where the others report the vendor's reason.
//!
//! ```ignore
//! // In code: this game never offers DLSS or Solari.
//! app.insert_resource(
//!     RenderTargetPolicy::default()
//!         .lock(UpscalerTechnique::Dlss)
//!         .lock(LightingTechnique::Solari),
//! );
//!
//! // From a command line, a settings file or a manifest:
//! app.insert_resource(RenderTargetPolicy::from_names("dlss, solari, framegen")?);
//! ```
//!
//! The environment variable [`RenderTargetPolicy::ENV`] adds locks on top of
//! the resource, without code: `BEVY_RENDER_TARGETS_LOCK=dlss,solari`. It can
//! only lock, never unlock what the application locked.

use std::{fmt, str::FromStr};

use bevy::prelude::*;

use crate::{
    AoTechnique, LightingTechnique, RendererCapabilities, SolariDenoiser, UpscalerReasons,
    UpscalerTechnique,
};

/// One thing a camera can be told to use, and an application can lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum RenderTarget {
    Ao(AoTechnique),
    Upscaler(UpscalerTechnique),
    Lighting(LightingTechnique),
    /// A denoiser of Solari's lighting.
    Denoiser(SolariDenoiser),
    /// Frame generation, with whichever upscaler.
    FrameGeneration,
}

impl From<AoTechnique> for RenderTarget {
    fn from(technique: AoTechnique) -> Self {
        Self::Ao(technique)
    }
}

impl From<UpscalerTechnique> for RenderTarget {
    fn from(technique: UpscalerTechnique) -> Self {
        Self::Upscaler(technique)
    }
}

impl From<LightingTechnique> for RenderTarget {
    fn from(technique: LightingTechnique) -> Self {
        Self::Lighting(technique)
    }
}

impl From<SolariDenoiser> for RenderTarget {
    fn from(denoiser: SolariDenoiser) -> Self {
        Self::Denoiser(denoiser)
    }
}

impl RenderTarget {
    /// Everything that can be locked. "No AO", "no upscaler" and the
    /// rasterised lighting are what is left when the rest is locked, so they
    /// are not in the list.
    pub const LOCKABLE: [Self; 15] = [
        Self::Ao(AoTechnique::Cortao),
        Self::Ao(AoTechnique::BevyVbao),
        Self::Ao(AoTechnique::Cacao),
        Self::Ao(AoTechnique::Hbao),
        Self::Upscaler(UpscalerTechnique::Fsr1),
        Self::Upscaler(UpscalerTechnique::Fsr31),
        Self::Upscaler(UpscalerTechnique::Fsr4),
        Self::Upscaler(UpscalerTechnique::Dlss),
        Self::Upscaler(UpscalerTechnique::Xess),
        Self::Upscaler(UpscalerTechnique::MetalFx),
        Self::Lighting(LightingTechnique::Solari),
        Self::Denoiser(SolariDenoiser::DlssRayReconstruction),
        Self::Denoiser(SolariDenoiser::MetalFxDenoiser),
        Self::Denoiser(SolariDenoiser::Svgf),
        Self::FrameGeneration,
    ];

    /// Whether this can be locked at all (see [`RenderTarget::LOCKABLE`]).
    pub fn is_lockable(self) -> bool {
        Self::LOCKABLE.contains(&self)
    }

    /// The name used in text: command lines, manifests, the environment.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ao(AoTechnique::Cortao) => "cortao",
            Self::Ao(AoTechnique::BevyVbao) => "vbao",
            Self::Ao(AoTechnique::Cacao) => "cacao",
            Self::Ao(AoTechnique::Hbao) => "hbao",
            Self::Ao(AoTechnique::Off) => "ao-off",
            Self::Upscaler(UpscalerTechnique::Off) => "upscaler-off",
            Self::Upscaler(UpscalerTechnique::Fsr1) => "fsr1",
            Self::Upscaler(UpscalerTechnique::Fsr31) => "fsr3",
            Self::Upscaler(UpscalerTechnique::Fsr4) => "fsr4",
            Self::Upscaler(UpscalerTechnique::Dlss) => "dlss",
            Self::Upscaler(UpscalerTechnique::Xess) => "xess",
            Self::Upscaler(UpscalerTechnique::MetalFx) => "metalfx",
            Self::Lighting(LightingTechnique::Raster) => "raster",
            Self::Lighting(LightingTechnique::Solari) => "solari",
            Self::Denoiser(SolariDenoiser::None) => "denoiser-off",
            Self::Denoiser(SolariDenoiser::DlssRayReconstruction) => "dlss-rr",
            Self::Denoiser(SolariDenoiser::MetalFxDenoiser) => "metalfx-denoiser",
            Self::Denoiser(SolariDenoiser::Svgf) => "svgf",
            Self::FrameGeneration => "framegen",
        }
    }
}

impl fmt::Display for RenderTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

impl FromStr for RenderTarget {
    type Err = String;

    /// A lockable target by [`RenderTarget::name`], ignoring case, with the
    /// spellings people use (`fsr3.1`, `frame-generation`).
    fn from_str(name: &str) -> Result<Self, String> {
        let wanted = name.trim().to_ascii_lowercase();
        let alias = match wanted.as_str() {
            "fsr" | "fsr31" | "fsr3.1" => "fsr3",
            "fsr1.0" => "fsr1",
            "fsr4.1" => "fsr4",
            "gtao" | "ssao" => "vbao",
            "fg" | "frame-generation" | "frame_generation" | "framegeneration" => "framegen",
            "mfx" => "metalfx",
            "dlssrr" | "dlss_rr" | "ray-reconstruction" => "dlss-rr",
            "metalfx_denoiser" | "metalfx-rr" | "mfx-denoiser" => "metalfx-denoiser",
            other => other,
        };
        Self::LOCKABLE
            .into_iter()
            .find(|target| target.name() == alias)
            .ok_or_else(|| {
                let known: Vec<&str> = Self::LOCKABLE.iter().map(|target| target.name()).collect();
                format!(
                    "unknown render target `{}` (known: {})",
                    name.trim(),
                    known.join(", ")
                )
            })
    }
}

/// What an application does not offer, whatever the build and the machine
/// could run. The default locks nothing.
///
/// Insert it as a resource, before or after the plugin; it can be changed
/// while the app runs. A locked target is unavailable in
/// [`RendererCapabilities`] like one the GPU cannot run: an upscaler or Solari
/// that a camera has selected stops running and the camera renders natively
/// or rasterised, with [`RenderTargetPolicy::REASON`] as the reason; a locked
/// AO technique is replaced as an unsupported one is.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct RenderTargetPolicy {
    locked: Vec<RenderTarget>,
    /// Reasons given with [`RenderTargetPolicy::lock_because`], reported in
    /// place of [`RenderTargetPolicy::REASON`].
    reasons: Vec<(RenderTarget, String)>,
}

impl RenderTargetPolicy {
    /// Read by the plugin on top of the resource: a list of names to lock,
    /// as [`RenderTargetPolicy::from_names`] takes it.
    pub const ENV: &'static str = "BEVY_RENDER_TARGETS_LOCK";

    /// Why a locked target cannot run, as the reasons resources report it.
    pub const REASON: &'static str = "disabled by the application";

    /// Locks a target. Locking what cannot be locked (`Off`, `Raster`) does
    /// nothing.
    pub fn lock(mut self, target: impl Into<RenderTarget>) -> Self {
        self.set_locked(target, true);
        self
    }

    /// Locks a target, and says why: the reasons resources (and so a settings
    /// menu) report `reason` for it instead of [`RenderTargetPolicy::REASON`].
    /// For a decision the player should understand, e.g. a technique that runs
    /// on a platform but too slowly to offer there.
    pub fn lock_because(
        mut self,
        target: impl Into<RenderTarget>,
        reason: impl Into<String>,
    ) -> Self {
        let target = target.into();
        self.set_locked(target, true);
        if target.is_lockable() {
            self.reasons.retain(|(other, _)| *other != target);
            self.reasons.push((target, reason.into()));
        }
        self
    }

    /// Why `target` is locked: the reason it was locked with, or
    /// [`RenderTargetPolicy::REASON`].
    pub fn reason(&self, target: impl Into<RenderTarget>) -> String {
        let target = target.into();
        self.reasons
            .iter()
            .find(|(other, _)| *other == target)
            .map(|(_, reason)| reason.clone())
            .unwrap_or_else(|| Self::REASON.to_string())
    }

    /// Unlocks a target.
    pub fn unlock(mut self, target: impl Into<RenderTarget>) -> Self {
        self.set_locked(target, false);
        self
    }

    /// Locks or unlocks a target in place.
    pub fn set_locked(&mut self, target: impl Into<RenderTarget>, locked: bool) {
        let target = target.into();
        self.locked.retain(|other| *other != target);
        if locked && target.is_lockable() {
            self.locked.push(target);
        } else {
            self.reasons.retain(|(other, _)| *other != target);
        }
    }

    /// Locks every upscaler that is not in `allowed`.
    pub fn only_upscalers(mut self, allowed: &[UpscalerTechnique]) -> Self {
        for technique in UpscalerTechnique::ALL {
            self.set_locked(technique, !allowed.contains(&technique));
        }
        self
    }

    /// Locks every AO technique that is not in `allowed`.
    pub fn only_ao(mut self, allowed: &[AoTechnique]) -> Self {
        for technique in AoTechnique::ALL {
            self.set_locked(technique, !allowed.contains(&technique));
        }
        self
    }

    /// Locks every lighting technique that is not in `allowed`.
    pub fn only_lighting(mut self, allowed: &[LightingTechnique]) -> Self {
        for technique in LightingTechnique::ALL {
            self.set_locked(technique, !allowed.contains(&technique));
        }
        self
    }

    pub fn is_locked(&self, target: impl Into<RenderTarget>) -> bool {
        self.locked.contains(&target.into())
    }

    /// What is locked, in the order it was locked.
    pub fn locked(&self) -> &[RenderTarget] {
        &self.locked
    }

    /// A policy from a list of names separated by commas, semicolons or
    /// spaces: `"dlss, solari, framegen"`. An empty list locks nothing; an
    /// unknown name is an error that lists the known ones.
    pub fn from_names(names: &str) -> Result<Self, String> {
        let mut policy = Self::default();
        for name in names
            .split(|character: char| {
                character == ',' || character == ';' || character.is_whitespace()
            })
            .filter(|name| !name.is_empty())
        {
            policy.set_locked(name.parse::<RenderTarget>()?, true);
        }
        Ok(policy)
    }

    /// The policy in [`RenderTargetPolicy::ENV`]; nothing locked when the
    /// variable is not set.
    pub fn from_env() -> Result<Self, String> {
        match std::env::var(Self::ENV) {
            Ok(names) => {
                Self::from_names(&names).map_err(|error| format!("{}: {error}", Self::ENV))
            }
            Err(_) => Ok(Self::default()),
        }
    }

    /// This policy with everything `other` locks as well.
    pub fn merged(&self, other: &Self) -> Self {
        let mut merged = self.clone();
        for target in &other.locked {
            merged.set_locked(*target, true);
        }
        for (target, reason) in &other.reasons {
            merged.reasons.retain(|(mine, _)| mine != target);
            merged.reasons.push((*target, reason.clone()));
        }
        merged
    }

    /// Takes what is locked out of `capabilities`, and gives the upscalers
    /// among it their reason.
    pub(crate) fn apply(
        &self,
        capabilities: &mut RendererCapabilities,
        reasons: &mut UpscalerReasons,
    ) {
        for target in &self.locked {
            let reason = || Some(self.reason(*target));
            match target {
                RenderTarget::Ao(AoTechnique::Cortao) => capabilities.ao_cortao = false,
                RenderTarget::Ao(AoTechnique::BevyVbao) => capabilities.ao_bevy_vbao = false,
                RenderTarget::Ao(AoTechnique::Cacao) => capabilities.ao_cacao = false,
                RenderTarget::Ao(AoTechnique::Hbao) => capabilities.ao_hbao = false,
                RenderTarget::Ao(AoTechnique::Off) => {}
                RenderTarget::Upscaler(UpscalerTechnique::Off) => {}
                RenderTarget::Upscaler(UpscalerTechnique::Fsr1) => {
                    capabilities.upscaler_fsr1 = false;
                    reasons.fsr1 = reason();
                }
                RenderTarget::Upscaler(UpscalerTechnique::Fsr31) => {
                    capabilities.upscaler_fsr31 = false;
                    capabilities.frame_generation_fsr = false;
                    reasons.fsr31 = reason();
                }
                RenderTarget::Upscaler(UpscalerTechnique::Fsr4) => {
                    capabilities.upscaler_fsr4 = false;
                    reasons.fsr4 = reason();
                    // Locked: whether its runtime is there does not matter.
                    reasons.fsr4_runtime_missing = false;
                }
                RenderTarget::Upscaler(UpscalerTechnique::Dlss) => {
                    capabilities.upscaler_dlss = false;
                    capabilities.frame_generation_dlss = false;
                    reasons.dlss = reason();
                }
                RenderTarget::Upscaler(UpscalerTechnique::Xess) => {
                    capabilities.upscaler_xess = false;
                    reasons.xess = reason();
                    reasons.xess_runtime_missing = false;
                }
                RenderTarget::Upscaler(UpscalerTechnique::MetalFx) => {
                    capabilities.upscaler_metalfx = false;
                    reasons.metalfx = reason();
                }
                RenderTarget::Lighting(LightingTechnique::Raster) => {}
                RenderTarget::Lighting(LightingTechnique::Solari) => {
                    capabilities.lighting_solari = false;
                }
                // Denoisers are not in the capabilities; `SolariDenoiserReasons`
                // asks `is_locked` itself (denoiser.rs).
                RenderTarget::Denoiser(_) => {}
                RenderTarget::FrameGeneration => {
                    capabilities.frame_generation_fsr = false;
                    capabilities.frame_generation_dlss = false;
                }
            }
        }
    }
}

impl FromStr for RenderTargetPolicy {
    type Err = String;

    fn from_str(names: &str) -> Result<Self, String> {
        Self::from_names(names)
    }
}

impl fmt::Display for RenderTargetPolicy {
    /// The locked names, as [`RenderTargetPolicy::from_names`] reads them.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.locked.iter().map(|target| target.name()).collect();
        formatter.write_str(&names.join(","))
    }
}

/// The locks of [`RenderTargetPolicy::ENV`], read once when the plugin is
/// built.
#[derive(Resource, Clone, Debug, Default)]
pub(crate) struct EnvironmentPolicy(pub RenderTargetPolicy);

/// What the device itself can do, as found when the renderer came up: the
/// part of [`RendererCapabilities`] that is decided once, kept apart so that
/// a policy can lock a target and unlock it again.
#[derive(Resource, Clone, Debug)]
pub(crate) struct DeviceSupport {
    pub capabilities: RendererCapabilities,
    /// Why Solari cannot run on this device; `None` when it can.
    pub solari: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_can_say_why() {
        let policy = RenderTargetPolicy::default()
            .lock(UpscalerTechnique::Dlss)
            .lock_because(LightingTechnique::Solari, "too slow on this platform");
        assert_eq!(
            policy.reason(LightingTechnique::Solari),
            "too slow on this platform"
        );
        assert_eq!(
            policy.reason(UpscalerTechnique::Dlss),
            RenderTargetPolicy::REASON
        );
        // a merge keeps the reasons of both sides
        let merged = RenderTargetPolicy::default()
            .lock(UpscalerTechnique::Xess)
            .merged(&policy);
        assert!(merged.is_locked(LightingTechnique::Solari));
        assert_eq!(
            merged.reason(LightingTechnique::Solari),
            "too slow on this platform"
        );
        // unlocking forgets the reason; locking again without one is generic
        let again = merged
            .unlock(LightingTechnique::Solari)
            .lock(LightingTechnique::Solari);
        assert_eq!(
            again.reason(LightingTechnique::Solari),
            RenderTargetPolicy::REASON
        );
    }

    #[test]
    fn nothing_is_locked_by_default() {
        let policy = RenderTargetPolicy::default();
        for target in RenderTarget::LOCKABLE {
            assert!(!policy.is_locked(target));
        }
        let mut capabilities = RendererCapabilities {
            lighting_solari: true,
            ..default()
        };
        let before = capabilities;
        let mut reasons = UpscalerReasons::default();
        policy.apply(&mut capabilities, &mut reasons);
        assert_eq!(capabilities, before);
        assert_eq!(reasons, UpscalerReasons::default());
    }

    #[test]
    fn a_locked_target_is_unavailable_and_says_why() {
        let policy = RenderTargetPolicy::default()
            .lock(UpscalerTechnique::Dlss)
            .lock(LightingTechnique::Solari)
            .lock(AoTechnique::Cacao);
        let mut capabilities = RendererCapabilities {
            ao_cacao: true,
            upscaler_dlss: true,
            upscaler_fsr31: true,
            frame_generation_dlss: true,
            frame_generation_fsr: true,
            lighting_solari: true,
            ..default()
        };
        let mut reasons = UpscalerReasons::default();
        policy.apply(&mut capabilities, &mut reasons);
        assert!(!capabilities.supports_upscaler(UpscalerTechnique::Dlss));
        assert!(!capabilities.frame_generation_dlss);
        assert!(!capabilities.supports_lighting(LightingTechnique::Solari));
        assert!(!capabilities.supports_ao(AoTechnique::Cacao));
        assert_eq!(reasons.dlss.as_deref(), Some(RenderTargetPolicy::REASON));
        // What is not locked is left alone.
        assert!(capabilities.supports_upscaler(UpscalerTechnique::Fsr31));
        assert!(capabilities.frame_generation_fsr);
        assert_eq!(reasons.fsr31, None);
    }

    #[test]
    fn a_missing_runtime_is_told_apart_until_the_target_is_locked() {
        let missing = || UpscalerReasons {
            xess: Some("XeSS runtime not found: deploy libxess.dll ...".into()),
            xess_runtime_missing: true,
            fsr4: Some("AMD's runtime only offers FSR 3.1.6 on this GPU".into()),
            ..default()
        };
        let reasons = missing();
        assert!(reasons.runtime_missing(UpscalerTechnique::Xess));
        // A GPU that cannot run it is not a missing runtime.
        assert!(!reasons.runtime_missing(UpscalerTechnique::Fsr4));

        let mut reasons = missing();
        RenderTargetPolicy::default()
            .lock(UpscalerTechnique::Xess)
            .apply(&mut RendererCapabilities::default(), &mut reasons);
        assert_eq!(reasons.xess.as_deref(), Some(RenderTargetPolicy::REASON));
        assert!(!reasons.runtime_missing(UpscalerTechnique::Xess));
    }

    #[test]
    fn frame_generation_is_locked_apart_from_the_upscalers() {
        let policy = RenderTargetPolicy::default().lock(RenderTarget::FrameGeneration);
        let mut capabilities = RendererCapabilities {
            upscaler_fsr31: true,
            frame_generation_fsr: true,
            frame_generation_dlss: true,
            ..default()
        };
        policy.apply(&mut capabilities, &mut UpscalerReasons::default());
        assert!(capabilities.upscaler_fsr31);
        assert!(!capabilities.frame_generation_fsr);
        assert!(!capabilities.frame_generation_dlss);
    }

    #[test]
    fn off_and_raster_cannot_be_locked() {
        let policy = RenderTargetPolicy::default()
            .lock(UpscalerTechnique::Off)
            .lock(AoTechnique::Off)
            .lock(LightingTechnique::Raster);
        assert!(policy.locked().is_empty());
        let only = RenderTargetPolicy::default().only_upscalers(&[UpscalerTechnique::Fsr31]);
        assert!(!only.is_locked(UpscalerTechnique::Off));
        assert!(!only.is_locked(UpscalerTechnique::Fsr31));
        assert!(only.is_locked(UpscalerTechnique::Dlss));
        assert!(only.is_locked(UpscalerTechnique::Fsr1));
    }

    #[test]
    fn hbao_is_locked_by_name_and_with_the_other_ao_techniques() {
        let policy = RenderTargetPolicy::from_names("hbao").unwrap();
        assert!(policy.is_locked(AoTechnique::Hbao));
        let mut capabilities = RendererCapabilities::default();
        policy.apply(&mut capabilities, &mut UpscalerReasons::default());
        assert!(!capabilities.supports_ao(AoTechnique::Hbao));
        assert!(capabilities.supports_ao(AoTechnique::Cacao));

        let only = RenderTargetPolicy::default().only_ao(&[AoTechnique::Cortao]);
        assert!(only.is_locked(AoTechnique::Hbao));
        assert!(only.is_locked(AoTechnique::Cacao));
        assert!(!only.is_locked(AoTechnique::Cortao));
        assert!(!only.is_locked(AoTechnique::Off));
    }

    #[test]
    fn names_are_read_and_written() {
        let policy =
            RenderTargetPolicy::from_names("DLSS, fsr3.1;solari  frame-generation").unwrap();
        assert!(policy.is_locked(UpscalerTechnique::Dlss));
        assert!(policy.is_locked(UpscalerTechnique::Fsr31));
        assert!(policy.is_locked(LightingTechnique::Solari));
        assert!(policy.is_locked(RenderTarget::FrameGeneration));
        assert_eq!(policy.to_string(), "dlss,fsr3,solari,framegen");
        assert_eq!(policy.to_string().parse::<RenderTargetPolicy>(), Ok(policy));
        assert_eq!(RenderTargetPolicy::from_names(""), Ok(default()));
        for target in RenderTarget::LOCKABLE {
            assert_eq!(target.name().parse::<RenderTarget>(), Ok(target));
        }
        let denoisers = RenderTargetPolicy::from_names("dlss-rr svgf").unwrap();
        assert!(denoisers.is_locked(SolariDenoiser::DlssRayReconstruction));
        assert!(denoisers.is_locked(SolariDenoiser::Svgf));
        assert!(!denoisers.is_locked(SolariDenoiser::None));
    }

    #[test]
    fn an_unknown_name_is_an_error_that_lists_the_known_ones() {
        let error = RenderTargetPolicy::from_names("dlss, dlss5").unwrap_err();
        assert!(error.contains("`dlss5`"), "{error}");
        assert!(error.contains("xess"), "{error}");
        // What can never be locked is not a name either.
        assert!(RenderTargetPolicy::from_names("raster").is_err());
    }

    #[test]
    fn merging_only_adds_locks() {
        let application = RenderTargetPolicy::default().lock(UpscalerTechnique::Dlss);
        let environment = RenderTargetPolicy::default().lock(LightingTechnique::Solari);
        let merged = application.merged(&environment);
        assert!(merged.is_locked(UpscalerTechnique::Dlss));
        assert!(merged.is_locked(LightingTechnique::Solari));
        assert_eq!(application.merged(&default()), application);
    }
}
