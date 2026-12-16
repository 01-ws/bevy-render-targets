//! The decision: does a change fit in the GPU memory that is free?
//!
//! Pure functions over [`Setup`]s, so that the rule is tested without a GPU.
//! `mod.rs` runs them every frame against the published budget.
//!
//! For one camera:
//!
//! 1. `running` is what runs now (what `sync_upscaler` and Solari's systems
//!    act on), `requested` what its [`RenderFeatures`] ask for, counting what
//!    could run apart from memory.
//! 2. The walk goes from `running` to `requested` one part at a time (Solari,
//!    its denoiser, the upscaler, the quality, frame generation). A part that
//!    switches something on is taken if its cost, less what it replaces,
//!    fits in what is free less the margin; otherwise it is refused. Switching
//!    something off is always taken.
//! 3. Every other choice a settings menu could make from there (each
//!    upscaler, each denoiser, each quality, frame generation) is priced the
//!    same way; one that does not fit is not offered.
//!
//! What runs is never refused: its memory is spent already. Solari is never
//! refused or left out of a menu either, on any GPU that can trace rays: it is
//! taken whatever is free, and its cost is counted against the parts after it.

use bevy::prelude::*;

use super::costs::Setup;
use crate::{
    LightingTechnique, RenderFeatures, RenderTarget, RendererCapabilities, SolariDenoiser,
    UpscalerQuality, UpscalerTechnique,
};

/// What the gate decides on: a target a policy can lock, or an upscaler
/// quality (which a policy cannot lock; the gate holds the camera at the one
/// it runs at instead).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Target(RenderTarget),
    Quality(UpscalerQuality),
}

impl Change {
    /// The change's name, for logs and menus.
    pub fn label(self) -> String {
        match self {
            Self::Target(RenderTarget::Upscaler(technique)) => technique.label().to_string(),
            Self::Target(RenderTarget::Lighting(LightingTechnique::Solari)) => "Solari".into(),
            Self::Target(RenderTarget::Denoiser(denoiser)) => denoiser.label().to_string(),
            Self::Target(RenderTarget::FrameGeneration) => "Frame generation".into(),
            Self::Target(target) => target.name().to_string(),
            Self::Quality(quality) => format!("Upscaler quality {}", quality.label()),
        }
    }
}

/// What can run on this device: what the capabilities and the denoiser
/// reasons say. Without the gate's own locks for what a camera asks for;
/// with them for what runs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Runnable {
    pub capabilities: RendererCapabilities,
    pub dlss_ray_reconstruction: bool,
    pub metalfx_denoiser: bool,
    pub svgf: bool,
}

impl Runnable {
    fn denoiser(&self, denoiser: SolariDenoiser) -> bool {
        match denoiser {
            SolariDenoiser::None => true,
            SolariDenoiser::DlssRayReconstruction => self.dlss_ray_reconstruction,
            SolariDenoiser::MetalFxDenoiser => self.metalfx_denoiser,
            SolariDenoiser::Svgf => self.svgf,
        }
    }

    fn frame_generation(&self, upscaler: UpscalerTechnique) -> bool {
        match upscaler {
            UpscalerTechnique::Fsr31 => self.capabilities.frame_generation_fsr,
            UpscalerTechnique::Dlss => self.capabilities.frame_generation_dlss,
            _ => false,
        }
    }
}

impl Setup {
    /// What a camera with `features` runs where `runnable` can run, as
    /// `sync_upscaler`, `effective_upscaler` and Solari's `sync_lighting`
    /// decide it. `held` is a quality the gate holds the camera at.
    pub(crate) fn of(
        features: &RenderFeatures,
        runnable: &Runnable,
        held: Option<UpscalerQuality>,
    ) -> Self {
        let solari =
            features.lighting == LightingTechnique::Solari && runnable.capabilities.lighting_solari;
        let denoiser = if solari && runnable.denoiser(features.solari_denoiser) {
            features.solari_denoiser
        } else {
            SolariDenoiser::None
        };
        let (upscaler, quality) = match denoiser {
            SolariDenoiser::DlssRayReconstruction | SolariDenoiser::MetalFxDenoiser => {
                let quality = if features.upscaler == UpscalerTechnique::Off {
                    UpscalerQuality::NativeAa
                } else {
                    features.upscaler_quality
                };
                let technique = if denoiser == SolariDenoiser::MetalFxDenoiser {
                    UpscalerTechnique::MetalFx
                } else {
                    UpscalerTechnique::Dlss
                };
                (technique, quality)
            }
            SolariDenoiser::None | SolariDenoiser::Svgf => {
                let upscaler = if runnable.capabilities.supports_upscaler(features.upscaler) {
                    features.upscaler
                } else {
                    UpscalerTechnique::Off
                };
                (upscaler, features.upscaler_quality)
            }
        };
        Self {
            solari,
            denoiser,
            upscaler,
            quality: held.unwrap_or(quality),
            frame_generation: features.frame_generation && runnable.frame_generation(upscaler),
        }
    }

    /// What it switches on, for `in_use`.
    fn targets(&self) -> impl Iterator<Item = RenderTarget> {
        [
            self.solari
                .then_some(RenderTarget::Lighting(LightingTechnique::Solari)),
            (self.denoiser != SolariDenoiser::None)
                .then_some(RenderTarget::Denoiser(self.denoiser)),
            (self.upscaler != UpscalerTechnique::Off)
                .then_some(RenderTarget::Upscaler(self.upscaler)),
            self.frame_generation
                .then_some(RenderTarget::FrameGeneration),
        ]
        .into_iter()
        .flatten()
    }

    /// Whether `target` runs in this setup, so that it is never refused.
    pub(crate) fn in_use(&self, target: RenderTarget) -> bool {
        self.targets().any(|running| running == target)
    }
}

/// The parts of a setup, in the order the walk takes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Solari,
    Denoiser,
    Upscaler,
    Quality,
    FrameGeneration,
}

const PARTS: [Part; 5] = [
    Part::Solari,
    Part::Denoiser,
    Part::Upscaler,
    Part::Quality,
    Part::FrameGeneration,
];

/// What `setup` cannot hold together: no denoiser without Solari, frame
/// generation only with FSR 3.1 or DLSS.
fn normalized(mut setup: Setup) -> Setup {
    if !setup.solari {
        setup.denoiser = SolariDenoiser::None;
    }
    if !matches!(
        setup.upscaler,
        UpscalerTechnique::Fsr31 | UpscalerTechnique::Dlss
    ) {
        setup.frame_generation = false;
    }
    setup
}

/// `base` with `part` taken from `to`. A denoiser that upscales brings the
/// upscaler and quality it runs as; one that goes gives them back.
fn step(base: Setup, part: Part, to: &Setup) -> Setup {
    let mut next = base;
    match part {
        Part::Solari => {
            next.solari = to.solari;
            if !to.solari && base.denoiser.upscales() {
                next.upscaler = to.upscaler;
                next.quality = to.quality;
            }
        }
        Part::Denoiser => {
            if !base.solari {
                return base;
            }
            next.denoiser = to.denoiser;
            if to.denoiser.upscales() || base.denoiser.upscales() {
                next.upscaler = to.upscaler;
                next.quality = to.quality;
            }
        }
        Part::Upscaler => {
            // A denoiser that upscales is the upscaler; it moves with it.
            if base.denoiser.upscales() || to.denoiser.upscales() {
                return base;
            }
            next.upscaler = to.upscaler;
        }
        Part::Quality => next.quality = to.quality,
        Part::FrameGeneration => next.frame_generation = to.frame_generation,
    }
    normalized(next)
}

/// What taking `part` from `to` switches on; `None` when it only switches
/// something off (never refused).
fn switched_on(part: Part, to: &Setup) -> Option<Change> {
    match part {
        Part::Solari => to.solari.then_some(Change::Target(RenderTarget::Lighting(
            LightingTechnique::Solari,
        ))),
        Part::Denoiser => (to.denoiser != SolariDenoiser::None)
            .then_some(Change::Target(RenderTarget::Denoiser(to.denoiser))),
        Part::Upscaler => (to.upscaler != UpscalerTechnique::Off)
            .then_some(Change::Target(RenderTarget::Upscaler(to.upscaler))),
        Part::Quality => Some(Change::Quality(to.quality)),
        Part::FrameGeneration => to
            .frame_generation
            .then_some(Change::Target(RenderTarget::FrameGeneration)),
    }
}

/// The margin kept free: `max(minimum, fraction of the budget)`.
pub fn margin(budget: u64, minimum: u64, fraction: f32) -> u64 {
    minimum.max((budget as f64 * f64::from(fraction)) as u64)
}

/// Whether `need` more bytes fit in `free` with `margin` to spare. What
/// frees memory always fits.
pub fn fits(need: i64, free: u64, margin: u64) -> bool {
    need <= 0 || (need as u64).saturating_add(margin) <= free
}

/// What the gate knows of the memory when it decides.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Room {
    /// Available bytes, less what was just switched on and may not show in
    /// the driver's figures yet.
    pub free: u64,
    pub margin: u64,
    /// Extra room a refused change needs before it is taken again, so that
    /// a figure that wobbles does not switch it on and off.
    pub hysteresis: u64,
}

/// A change that does not fit, and what it needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    pub change: Change,
    pub need: u64,
    /// The camera asks for it (`false`: a menu could choose it).
    pub requested: bool,
}

/// The gate's decision for one camera.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Decision {
    /// What runs once the decision is carried out.
    pub planned: Setup,
    /// What is refused or not offered, without what runs.
    pub refused: Vec<Refused>,
    /// The quality the camera is held at, when the one asked for is refused.
    pub held_quality: Option<UpscalerQuality>,
    /// What the walk took: bytes now spoken for.
    pub taken: u64,
    /// The bytes free less the margin, after the walk, for the reasons.
    pub free: u64,
}

/// `features` with one change a settings menu would make.
fn with_change(features: &RenderFeatures, change: Change, running: &Setup) -> RenderFeatures {
    let mut changed = features.clone();
    match change {
        Change::Target(RenderTarget::Lighting(lighting)) => changed.lighting = lighting,
        Change::Target(RenderTarget::Denoiser(denoiser)) => changed.solari_denoiser = denoiser,
        Change::Target(RenderTarget::Upscaler(upscaler)) => changed.upscaler = upscaler,
        Change::Target(RenderTarget::FrameGeneration) => changed.frame_generation = true,
        Change::Target(RenderTarget::Ao(_)) => {}
        Change::Quality(quality) => {
            changed.upscaler_quality = quality;
            // Under a denoiser that upscales the menu's quality row selects
            // no upscaler for full resolution.
            if running.denoiser.upscales() {
                changed.upscaler = if quality == UpscalerQuality::NativeAa {
                    UpscalerTechnique::Off
                } else {
                    UpscalerTechnique::Dlss
                };
            }
        }
    }
    changed
}

fn part_of(change: Change) -> Option<Part> {
    match change {
        Change::Target(RenderTarget::Lighting(_)) => Some(Part::Solari),
        Change::Target(RenderTarget::Denoiser(_)) => Some(Part::Denoiser),
        Change::Target(RenderTarget::Upscaler(_)) => Some(Part::Upscaler),
        Change::Target(RenderTarget::FrameGeneration) => Some(Part::FrameGeneration),
        Change::Quality(_) => Some(Part::Quality),
        Change::Target(RenderTarget::Ao(_)) => None,
    }
}

/// Every change a settings menu could make from `planned`.
fn menu_changes(planned: &Setup) -> Vec<Change> {
    let mut changes = Vec::new();
    if !planned.solari {
        changes.push(Change::Target(RenderTarget::Lighting(
            LightingTechnique::Solari,
        )));
    } else {
        for denoiser in [
            SolariDenoiser::Svgf,
            SolariDenoiser::DlssRayReconstruction,
            SolariDenoiser::MetalFxDenoiser,
        ] {
            if planned.denoiser != denoiser {
                changes.push(Change::Target(RenderTarget::Denoiser(denoiser)));
            }
        }
    }
    if !planned.denoiser.upscales() {
        for upscaler in UpscalerTechnique::ALL {
            if upscaler != UpscalerTechnique::Off && upscaler != planned.upscaler {
                changes.push(Change::Target(RenderTarget::Upscaler(upscaler)));
            }
        }
    }
    if planned.upscales() {
        for quality in UpscalerQuality::ALL {
            if quality != planned.quality {
                changes.push(Change::Quality(quality));
            }
        }
    }
    if !planned.frame_generation {
        changes.push(Change::Target(RenderTarget::FrameGeneration));
    }
    changes
}

/// Decides for one camera. `running` and `requested` are [`Setup::of`] its
/// features (with what runs, and with what could run apart from memory);
/// `runnable` is the second; `was_refused` says what the last decision
/// refused, for the hysteresis.
pub(crate) fn decide(
    features: &RenderFeatures,
    running: Setup,
    requested: Setup,
    runnable: &Runnable,
    output_pixels: u64,
    room: Room,
    was_refused: &dyn Fn(Change) -> bool,
) -> Decision {
    let bytes = |setup: &Setup| setup.bytes(output_pixels) as i64;
    let margin_for = |change: Change| {
        if was_refused(change) {
            room.margin + room.hysteresis
        } else {
            room.margin
        }
    };

    // From what runs to what is asked for, a part at a time. A refused part
    // is locked, and the camera's systems then run as if it were not asked
    // for: `effective` is the features as they will be read.
    let mut effective = features.clone();
    let mut requested = requested;
    let mut planned = running;
    let mut free = room.free;
    let mut taken = 0;
    let mut refused = Vec::new();
    let mut held_quality = None;
    for part in PARTS {
        let candidate = step(planned, part, &requested);
        if candidate == planned {
            continue;
        }
        let need = bytes(&candidate) - bytes(&planned);
        match switched_on(part, &requested) {
            // Solari is taken whatever is free: which lighting a game runs is
            // its developer's and its player's choice where the GPU can trace
            // rays. Its cost is still counted, so what comes after it is priced
            // against what is left.
            Some(change) if part != Part::Solari && !fits(need, free, margin_for(change)) => {
                match part {
                    Part::Solari => effective.lighting = LightingTechnique::Raster,
                    Part::Denoiser => effective.solari_denoiser = SolariDenoiser::None,
                    Part::Upscaler => effective.upscaler = UpscalerTechnique::Off,
                    Part::Quality => held_quality = Some(planned.quality),
                    Part::FrameGeneration => effective.frame_generation = false,
                }
                requested = Setup::of(&effective, runnable, held_quality);
                refused.push(Refused {
                    change,
                    need: need as u64,
                    requested: true,
                });
            }
            _ => {
                if need > 0 {
                    free = free.saturating_sub(need as u64);
                    taken += need as u64;
                }
                planned = candidate;
            }
        }
    }

    // From there, what a menu could choose.
    for change in menu_changes(&planned) {
        if refused.iter().any(|refused| refused.change == change) {
            continue;
        }
        let Some(part) = part_of(change) else {
            continue;
        };
        // Solari is always offered (see the walk above).
        if part == Part::Solari {
            continue;
        }
        let held = if matches!(change, Change::Quality(_)) {
            None
        } else {
            held_quality
        };
        let asked = Setup::of(&with_change(&effective, change, &planned), runnable, held);
        let candidate = step(planned, part, &asked);
        // Not something that could run here, or nothing changes.
        if candidate == planned || switched_on(part, &asked) != Some(change) {
            continue;
        }
        let need = bytes(&candidate) - bytes(&planned);
        if !fits(need, free, margin_for(change)) {
            refused.push(Refused {
                change,
                need: need as u64,
                requested: false,
            });
        }
    }

    // What runs, or will once this is carried out, is never refused.
    refused.retain(|refused| match refused.change {
        Change::Target(target) => !running.in_use(target) && !planned.in_use(target),
        Change::Quality(quality) => quality != planned.quality,
    });

    Decision {
        planned,
        refused,
        held_quality,
        taken,
        free: free.saturating_sub(room.margin),
    }
}

/// A set of changes that does not fit, as [`price`] finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PriceRefusal {
    /// The first part of the set that does not fit.
    pub change: Change,
    /// "needs about 1.6 GB of GPU memory; 0.4 GB free".
    pub reason: String,
}

impl std::fmt::Display for PriceRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.change.label(), self.reason)
    }
}

/// Prices a whole set of changes at once: a camera that runs `running` at
/// `running_output` pixels and is to run `to` at `output_pixels`. It is the
/// walk [`decide`] makes the frame after the set is applied, so what this
/// takes the gate takes, and what this refuses the gate would refuse: the
/// parts are priced one after the other against the same room, and what one
/// part switches on is not free for the next. A larger output (a window made
/// fullscreen) first takes what the running setup grows by.
///
/// `Ok` is the bytes the set takes; `Err` the first part that does not fit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn price(
    to: &RenderFeatures,
    running: Setup,
    running_output: u64,
    runnable: &Runnable,
    output_pixels: u64,
    room: Room,
    was_refused: &dyn Fn(Change) -> bool,
) -> Result<u64, PriceRefusal> {
    let growth = running
        .bytes(output_pixels)
        .saturating_sub(running.bytes(running_output));
    let room = Room {
        free: room.free.saturating_sub(growth),
        ..room
    };
    let decision = decide(
        to,
        running,
        Setup::of(to, runnable, None),
        runnable,
        output_pixels,
        room,
        was_refused,
    );
    match decision.refused.iter().find(|refused| refused.requested) {
        Some(refused) => Err(PriceRefusal {
            change: refused.change,
            reason: reason(refused.need, decision.free),
        }),
        None => Ok(decision.taken + growth),
    }
}

/// "1.6 GB", rounded up (a need) or down (what is free) to a tenth.
pub(crate) fn gigabytes(bytes: u64, up: bool) -> String {
    let tenths = bytes as f64 / (1u64 << 30) as f64 * 10.0;
    let tenths = if up { tenths.ceil() } else { tenths.floor() };
    format!("{:.1} GB", tenths / 10.0)
}

/// Why a change was refused, as a menu shows it.
pub(crate) fn reason(need: u64, free: u64) -> String {
    format!(
        "needs about {} of GPU memory; {} free",
        gigabytes(need, true),
        gigabytes(free, false)
    )
}

#[cfg(test)]
mod tests {
    use super::super::costs::MIB;
    use super::*;

    const GIB: u64 = 1 << 30;
    const WUXGA: u64 = 1920 * 1200;
    const UHD: u64 = 3840 * 2160;

    fn everything() -> Runnable {
        Runnable {
            capabilities: RendererCapabilities {
                upscaler_fsr31: true,
                upscaler_fsr4: true,
                upscaler_dlss: true,
                upscaler_xess: true,
                upscaler_fsr1: true,
                upscaler_metalfx: false,
                frame_generation_fsr: true,
                frame_generation_dlss: true,
                lighting_solari: true,
                ..default()
            },
            dlss_ray_reconstruction: true,
            metalfx_denoiser: false,
            svgf: true,
        }
    }

    fn room(free: u64) -> Room {
        Room {
            free,
            margin: 256 * MIB,
            hysteresis: 64 * MIB,
        }
    }

    /// The decision for a camera that runs `running` and asks for `asked`.
    fn decide_for(running: &RenderFeatures, asked: &RenderFeatures, free: u64) -> Decision {
        let runnable = everything();
        decide(
            asked,
            Setup::of(running, &runnable, None),
            Setup::of(asked, &runnable, None),
            &runnable,
            WUXGA,
            room(free),
            &|_| false,
        )
    }

    fn refused(decision: &Decision, change: Change) -> Option<&Refused> {
        decision
            .refused
            .iter()
            .find(|refused| refused.change == change)
    }

    const SOLARI: Change = Change::Target(RenderTarget::Lighting(LightingTechnique::Solari));
    const XESS: Change = Change::Target(RenderTarget::Upscaler(UpscalerTechnique::Xess));
    const DLSS: Change = Change::Target(RenderTarget::Upscaler(UpscalerTechnique::Dlss));

    #[test]
    fn the_margin_is_the_larger_of_the_minimum_and_the_fraction() {
        assert!(margin(4 * GIB, 256 * MIB, 0.1).abs_diff(4 * GIB / 10) < 1024);
        assert_eq!(margin(GIB, 256 * MIB, 0.1), 256 * MIB);
        // A need fits only with the margin to spare; freeing always fits.
        assert!(fits(100, 356, 256));
        assert!(!fits(101, 356, 256));
        assert!(fits(-5, 0, 256));
    }

    #[test]
    fn a_request_that_does_not_fit_is_refused_and_one_that_fits_is_taken() {
        let taa = RenderFeatures::default();
        let xess = RenderFeatures {
            upscaler: UpscalerTechnique::Xess,
            ..default()
        };
        // XeSS at 1920x1200 asks for about 300 MiB over TAA.
        let tight = decide_for(&taa, &xess, 400 * MIB);
        let refusal = refused(&tight, XESS).expect("refused");
        assert!(refusal.requested);
        assert_eq!(tight.planned.upscaler, UpscalerTechnique::Off);

        let roomy = decide_for(&taa, &xess, 2 * GIB);
        assert!(refused(&roomy, XESS).is_none());
        assert_eq!(roomy.planned.upscaler, UpscalerTechnique::Xess);
        assert!(roomy.taken > 200 * MIB);
    }

    #[test]
    fn what_a_feature_replaces_is_credited() {
        // From DLSS to XeSS: XeSS needs only its difference from DLSS.
        let dlss = RenderFeatures {
            upscaler: UpscalerTechnique::Dlss,
            ..default()
        };
        let xess = RenderFeatures {
            upscaler: UpscalerTechnique::Xess,
            ..default()
        };
        let difference = Setup::of(&xess, &everything(), None).bytes(WUXGA)
            - Setup::of(&dlss, &everything(), None).bytes(WUXGA);
        let alone = Setup::of(&xess, &everything(), None).bytes(WUXGA)
            - Setup::of(&RenderFeatures::default(), &everything(), None).bytes(WUXGA);
        assert!(difference < alone);
        let free = 256 * MIB + difference + MIB;
        assert!(refused(&decide_for(&dlss, &xess, free), XESS).is_none());
        // From TAA the same room is not enough.
        assert!(refused(&decide_for(&RenderFeatures::default(), &xess, free), XESS).is_some());
    }

    #[test]
    fn what_runs_is_never_refused() {
        let solari = RenderFeatures {
            lighting: LightingTechnique::Solari,
            upscaler: UpscalerTechnique::Dlss,
            ..default()
        };
        let decision = decide_for(&solari, &solari, 0);
        assert!(refused(&decision, SOLARI).is_none());
        assert!(refused(&decision, DLSS).is_none());
        // Everything else is not offered with nothing free.
        assert!(refused(&decision, XESS).is_some_and(|refused| !refused.requested));
        assert!(refused(&decision, Change::Target(RenderTarget::FrameGeneration)).is_some());
        // Switching off is never refused.
        let decision = decide_for(&solari, &RenderFeatures::default(), 0);
        assert!(decision.refused.iter().all(|refused| !refused.requested));
        assert!(!decision.planned.solari);
    }

    #[test]
    fn a_menu_is_not_offered_what_does_not_fit_and_is_once_it_does() {
        let taa = RenderFeatures::default();
        let small = decide_for(&taa, &taa, 400 * MIB);
        // XeSS needs about 300 MiB at 1920x1200 over the margin; FSR 3.1 is
        // small. Solari, which needs more than a GB, is offered all the same.
        assert!(refused(&small, XESS).is_some_and(|refused| !refused.requested));
        assert!(refused(
            &small,
            Change::Target(RenderTarget::Upscaler(UpscalerTechnique::Fsr31))
        )
        .is_none());
        assert!(refused(&small, SOLARI).is_none());
        let large = decide_for(&taa, &taa, 4 * GIB);
        assert!(large.refused.is_empty(), "{:?}", large.refused);
    }

    #[test]
    fn solari_is_taken_and_offered_whatever_is_free() {
        let taa = RenderFeatures::default();
        let solari = RenderFeatures {
            lighting: LightingTechnique::Solari,
            ..default()
        };
        // Asked for with nothing free: taken, its cost counted.
        let decision = decide_for(&taa, &solari, 0);
        assert!(refused(&decision, SOLARI).is_none());
        assert!(decision.planned.solari);
        assert!(decision.taken > 0);
        // Offered to a menu with nothing free.
        assert!(refused(&decide_for(&taa, &taa, 0), SOLARI).is_none());
        // What comes after it is priced against what is left: XeSS asked for
        // with Solari, in room for Solari and the margin only, is refused.
        let solari_xess = RenderFeatures {
            lighting: LightingTechnique::Solari,
            upscaler: UpscalerTechnique::Xess,
            ..default()
        };
        let cost = |features: &RenderFeatures| Setup::of(features, &everything(), None).bytes(WUXGA);
        let room_for_solari = cost(&solari) - cost(&taa) + 256 * MIB + 16 * MIB;
        let decision = decide_for(&taa, &solari_xess, room_for_solari);
        assert!(decision.planned.solari);
        assert!(refused(&decision, XESS).is_some_and(|refused| refused.requested));
    }

    #[test]
    fn a_quality_that_renders_more_is_held_when_it_does_not_fit() {
        let performance = RenderFeatures {
            lighting: LightingTechnique::Solari,
            upscaler: UpscalerTechnique::Dlss,
            upscaler_quality: UpscalerQuality::Performance,
            ..default()
        };
        let native = RenderFeatures {
            upscaler_quality: UpscalerQuality::NativeAa,
            ..performance.clone()
        };
        let decision = decide_for(&performance, &native, 300 * MIB);
        assert_eq!(decision.held_quality, Some(UpscalerQuality::Performance));
        assert!(
            refused(&decision, Change::Quality(UpscalerQuality::NativeAa))
                .is_some_and(|refused| refused.requested)
        );
        // A quality that renders less is always taken.
        let ultra = RenderFeatures {
            upscaler_quality: UpscalerQuality::UltraPerformance,
            ..performance.clone()
        };
        let decision = decide_for(&performance, &ultra, 0);
        assert_eq!(decision.held_quality, None);
        assert_eq!(decision.planned.quality, UpscalerQuality::UltraPerformance);
    }

    #[test]
    fn several_requests_at_start_up_share_the_room() {
        // FSR 3.1 and its frame generation asked for at once, at full
        // resolution: each fits alone, not both. The walk takes the upscaler
        // first and refuses what no longer fits after it.
        let taa = RenderFeatures {
            upscaler_quality: UpscalerQuality::NativeAa,
            ..default()
        };
        let both = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr31,
            frame_generation: true,
            ..taa.clone()
        };
        let fsr = RenderFeatures {
            frame_generation: false,
            ..both.clone()
        };
        let runnable = everything();
        let fsr_alone = Setup::of(&fsr, &runnable, None).bytes(WUXGA)
            - Setup::of(&taa, &runnable, None).bytes(WUXGA);
        let decision = decide_for(&taa, &both, 256 * MIB + fsr_alone + 50 * MIB);
        assert_eq!(decision.planned.upscaler, UpscalerTechnique::Fsr31);
        assert!(!decision.planned.frame_generation);
        assert!(
            refused(&decision, Change::Target(RenderTarget::FrameGeneration))
                .is_some_and(|refused| refused.requested)
        );
        // And a quality asked for with Solari is priced after the upscaler
        // that lowers the render size: Solari at full resolution with DLSS
        // Native AA is held at the quality that fits.
        let solari = RenderFeatures {
            lighting: LightingTechnique::Solari,
            upscaler: UpscalerTechnique::Dlss,
            upscaler_quality: UpscalerQuality::NativeAa,
            ..default()
        };
        let solari_alone = Setup {
            solari: true,
            ..Setup::default()
        }
        .bytes(WUXGA)
            - Setup::default().bytes(WUXGA);
        let decision = decide_for(
            &RenderFeatures::default(),
            &solari,
            256 * MIB + solari_alone,
        );
        assert!(decision.planned.solari);
        assert_eq!(decision.planned.upscaler, UpscalerTechnique::Dlss);
        assert_eq!(decision.held_quality, Some(UpscalerQuality::Quality));
    }

    #[test]
    fn a_refused_change_needs_more_room_to_come_back() {
        let taa = RenderFeatures::default();
        let xess = RenderFeatures {
            upscaler: UpscalerTechnique::Xess,
            ..default()
        };
        let runnable = everything();
        let need = Setup::of(&xess, &runnable, None).bytes(WUXGA)
            - Setup::of(&taa, &runnable, None).bytes(WUXGA);
        let just = 256 * MIB + need;
        let decide_with = |was: bool| {
            decide(
                &xess,
                Setup::of(&taa, &runnable, None),
                Setup::of(&xess, &runnable, None),
                &runnable,
                WUXGA,
                room(just),
                &|change| was && change == XESS,
            )
        };
        assert!(refused(&decide_with(false), XESS).is_none());
        assert!(refused(&decide_with(true), XESS).is_some());
    }

    #[test]
    fn ray_reconstruction_replaces_the_upscaler() {
        // Solari with DLSS: Ray Reconstruction needs its own cost less DLSS's.
        let solari_dlss = RenderFeatures {
            lighting: LightingTechnique::Solari,
            upscaler: UpscalerTechnique::Dlss,
            ..default()
        };
        let rr = RenderFeatures {
            solari_denoiser: SolariDenoiser::DlssRayReconstruction,
            ..solari_dlss.clone()
        };
        let runnable = everything();
        let with_rr = Setup::of(&rr, &runnable, None);
        assert_eq!(with_rr.upscaler, UpscalerTechnique::Dlss);
        assert!(with_rr.denoiser.upscales());
        let need = with_rr.bytes(UHD) - Setup::of(&solari_dlss, &runnable, None).bytes(UHD);
        let alone =
            super::super::costs::DLSS_RAY_RECONSTRUCTION.bytes(UHD, with_rr.render_pixels(UHD));
        assert!(need < alone);
        // While it runs, DLSS is in use and never refused.
        let decision = decide_for(&rr, &rr, 0);
        assert!(refused(&decision, DLSS).is_none());
    }

    #[test]
    fn a_set_is_priced_whole_not_part_by_part() {
        // From TAA at full resolution: FSR 3.1 fits alone, frame generation
        // fits alone, both together do not.
        let taa = RenderFeatures {
            upscaler_quality: UpscalerQuality::NativeAa,
            ..default()
        };
        let fsr = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr31,
            ..taa.clone()
        };
        let both = RenderFeatures {
            frame_generation: true,
            ..fsr.clone()
        };
        let runnable = everything();
        let running = Setup::of(&taa, &runnable, None);
        let cost = |features: &RenderFeatures| {
            Setup::of(features, &runnable, None).bytes(WUXGA) - running.bytes(WUXGA)
        };
        let fsr_alone = cost(&fsr);
        let free = 256 * MIB + fsr_alone + 50 * MIB;
        let price_of = |to: &RenderFeatures, output: u64| {
            price(to, running, WUXGA, &runnable, output, room(free), &|_| {
                false
            })
        };
        assert_eq!(price_of(&fsr, WUXGA), Ok(fsr_alone));
        let refusal = price_of(&both, WUXGA).expect_err("the set does not fit");
        assert_eq!(
            refusal.change,
            Change::Target(RenderTarget::FrameGeneration)
        );
        assert!(refusal
            .to_string()
            .starts_with("Frame generation: needs about"));
        // Switching off is free: from the set back to TAA always fits.
        let all_on = Setup::of(&both, &runnable, None);
        assert!(price(&taa, all_on, WUXGA, &runnable, WUXGA, room(0), &|_| false).is_ok());
    }

    #[test]
    fn a_larger_output_takes_room_before_the_set() {
        // The same switch fits in the window and not once the window is 4K:
        // the running view grows first.
        let taa = RenderFeatures::default();
        let fsr = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr31,
            ..default()
        };
        let runnable = everything();
        let running = Setup::of(&taa, &runnable, None);
        let need = Setup::of(&fsr, &runnable, None).bytes(UHD) - running.bytes(UHD);
        let growth = running.bytes(UHD) - running.bytes(WUXGA);
        let price_with =
            |free: u64| price(&fsr, running, WUXGA, &runnable, UHD, room(free), &|_| false);
        // Enough for the switch at 4K, not for the view growing to 4K too.
        assert!(price_with(256 * MIB + need + MIB).is_err());
        assert_eq!(
            price_with(256 * MIB + need + growth + MIB),
            Ok(need + growth)
        );
        // Only growing takes room but is never refused: nothing is switched on.
        assert_eq!(
            price(&taa, running, WUXGA, &runnable, UHD, room(0), &|_| false),
            Ok(growth)
        );
    }

    #[test]
    fn the_reason_says_what_is_needed_and_what_is_free() {
        assert_eq!(
            reason(1_600 * MIB, 410 * MIB),
            "needs about 1.6 GB of GPU memory; 0.4 GB free"
        );
        assert_eq!(gigabytes(GIB + 1, true), "1.1 GB");
        assert_eq!(gigabytes(GIB + GIB / 20, false), "1.0 GB");
    }
}
