//! Temporal upscaling of a camera.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::camera::{Camera3d, CameraMainTextureUsages, Hdr, MainPassResolutionOverride};
use bevy::core_pipeline::prepass::{DepthPrepass, MotionVectorPrepass};
use bevy::diagnostic::FrameCount;
use bevy::log::{error, warn_once};
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use bevy::render::camera::{ExtractedCamera, MipBias, TemporalJitter};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::{ExtractedView, Msaa, ViewTarget};

use crate::FrameGenError;
use crate::building::{Building, OneBuild, Poll};
use crate::camera::{CameraFrame, ResizeGate, jitter, motion_vector_scale};
use crate::inputs::ViewInputs;
use crate::technique::{ActiveTechnique, Technique};

/// The last upscaler that could not be built or failed while running, and why.
static LAST_ERROR: Mutex<Option<(ActiveTechnique, String)>> = Mutex::new(None);

/// The last upscaler that could not be built or failed while running, and why.
///
/// A failed upscaler is not replaced by another one: the camera renders at full
/// resolution and this says why, so a settings menu can show it.
pub fn last_upscaler_error() -> Option<(ActiveTechnique, String)> {
    LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn record_error(technique: ActiveTechnique, error: &FrameGenError) {
    *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some((technique, error.to_string()));
}

/// Renders a camera below the resolution of its window and reconstructs the full picture, which is
/// anti-aliased on the way.
///
/// On a perspective `Camera3d` with [`Msaa::Off`] that covers its whole target. The component brings
/// the prepasses, the jitter and [`Hdr`] it needs; leave out other temporal anti-aliasing. Without a
/// technique that runs here ([`FrameGenSupport`](crate::FrameGenSupport)) the camera renders at full
/// resolution as if the component was not there.
///
/// Materials without a depth and motion vector prepass ghost, as with Bevy's own TAA.
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq)]
#[reflect(Component, Default, Clone, PartialEq)]
#[require(TemporalJitter, MipBias(0.0), DepthPrepass, MotionVectorPrepass, Hdr)]
pub struct Upscaling {
    /// What does it.
    pub technique: Technique,
    /// How far below the target's resolution is rendered.
    pub quality: UpscalingQuality,
    /// Sharpening of the result, 0 (none) to 1. FSR only: DLSS has none any more, use Bevy's
    /// `ContrastAdaptiveSharpening` there.
    pub sharpness: f32,
    /// Forget the frames before: set it on a camera cut, it goes back to `false` by itself.
    pub reset: bool,
}

/// What the picture's colour is multiplied by between the upscale and the screen.
///
/// An upscaler is given scene colour from before tonemapping. Where something changes the
/// exposure after it (Bevy's auto exposure does: it runs after the upscale), the colour the
/// upscaler has is that far from the picture that is shown, and an upscaler judges what to keep
/// of the frames before by it. Put this on the camera beside [`Upscaling`] and keep it at what
/// is applied after the upscale: for auto exposure, two to the power of the stops it adds; 1
/// where nothing does.
///
/// Without it an upscaler finds the exposure itself, which all of them can.
///
/// With it, XeSS is given it (`exposureScale`) and does not look for its own. The other
/// techniques still find theirs: they leave nothing behind what moves either way, where XeSS,
/// given colour brighter than it is shown, does (`docs/xess.md`, "Exposure").
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq)]
#[reflect(Component, Clone, PartialEq)]
pub struct UpscalingExposure(pub f32);

impl Default for Upscaling {
    fn default() -> Self {
        Self {
            technique: Technique::Auto,
            quality: UpscalingQuality::Quality,
            sharpness: 0.0,
            reset: false,
        }
    }
}

/// How far below the target's resolution is rendered, per axis.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UpscalingQuality {
    /// Full resolution: anti-aliasing alone (DLAA, FSR Native AA).
    NativeAa,
    /// 1 / 1.5.
    #[default]
    Quality,
    /// 1 / 1.7.
    Balanced,
    /// 1 / 2.
    Performance,
    /// 1 / 3.
    UltraPerformance,
}

impl UpscalingQuality {
    /// All of them, best picture first.
    pub const ALL: [Self; 5] = [
        Self::NativeAa,
        Self::Quality,
        Self::Balanced,
        Self::Performance,
        Self::UltraPerformance,
    ];

    /// The output resolution divided by the rendered one, per axis.
    pub fn ratio(self) -> f32 {
        match self {
            Self::NativeAa => 1.0,
            Self::Quality => 1.5,
            Self::Balanced => 1.7,
            Self::Performance => 2.0,
            Self::UltraPerformance => 3.0,
        }
    }

    /// The resolution to render at for `output`. FSR's; DLSS chooses its own, close to it.
    ///
    /// Rounded up, so the scale an upscaler is handed (`output / render`) is
    /// never above this quality's ratio. Rounded down, 2816 / 3 gave 938 and a
    /// scale of 3.0021, which MetalFX refuses where 3.0 is its maximum: Ultra
    /// Performance failed at almost every resolution on the A18 Pro.
    pub fn render_size(self, output: UVec2) -> UVec2 {
        // the small bias keeps an exact division (1920 / 1.5) from rounding up
        // on a float error
        ((output.as_vec2() / self.ratio()) - 1e-3)
            .ceil()
            .as_uvec2()
            .clamp(UVec2::ONE, output.max(UVec2::ONE))
    }
}

/// [`Upscaling`] in the render world, with the technique decided.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub(crate) struct ExtractedUpscaling {
    pub technique: ActiveTechnique,
    pub quality: UpscalingQuality,
    pub sharpness: f32,
    pub reset: bool,
    /// DLSS Ray Reconstruction instead of Super Resolution; the MetalFX denoised scaler instead
    /// of the temporal one.
    pub ray_reconstruction: bool,
    /// [`UpscalingExposure`], where the camera has one.
    pub exposure: Option<f32>,
}

/// The upscaler of a view.
#[derive(Component)]
pub(crate) struct ViewUpscaler {
    upscaler: Mutex<Upscaler>,
    built: Built,
    pub render: UVec2,
    phases: u32,
    /// The last frame is not in its history.
    fresh: bool,
    /// It did run for the frame that is being rendered.
    ran: AtomicBool,
    /// It did not run.
    broken: AtomicBool,
    /// What a native DirectX 12 upscaler is to run on, once everything before
    /// is submitted.
    #[cfg(all(windows, any(dlss, feature = "fsr4", feature = "xess")))]
    deferred: Mutex<Option<DeferredUpscale>>,
}

/// A frame waiting for the native DirectX 12 pass. Boxed: the inputs of each are hundreds of
/// bytes, and of different sizes.
#[cfg(all(windows, any(dlss, feature = "fsr4", feature = "xess")))]
enum DeferredUpscale {
    #[cfg(dlss)]
    Dlss(Box<crate::dlss::DlssUpscaleInputs>),
    #[cfg(feature = "fsr4")]
    Fsr4(Box<crate::fsr4::Fsr4UpscaleInputs>),
    #[cfg(feature = "xess")]
    Xess(Box<crate::xess::XessUpscaleInputs>),
}

/// What an upscaler is built for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Built {
    technique: ActiveTechnique,
    quality: UpscalingQuality,
    output: UVec2,
    /// FSR 4 needs to know whether the reverse-Z far plane is infinite.
    depth_infinite: bool,
    /// DLSS Ray Reconstruction instead of Super Resolution.
    ray_reconstruction: bool,
    /// The exposure is given ([`UpscalingExposure`]), so the upscaler is not to find its own.
    exposure_given: bool,
}

impl Built {
    fn gate_key(&self) -> (UVec2, UVec2) {
        let kind = UVec2::new(
            self.technique as u32,
            self.quality as u32
                | (self.depth_infinite as u32) << 16
                | (self.ray_reconstruction as u32) << 17
                | (self.exposure_given as u32) << 18,
        );
        (self.output, kind)
    }

    /// Whether an upscaler built for `self` may go on running while one for `other` is built.
    ///
    /// Only when the quality alone is another: the old one is of the same kind and size, so there
    /// is one more upscaler of that size in video memory for as long as the build takes, and the
    /// picture stays upscaled meanwhile instead of being rendered at full resolution, which under
    /// Solari is the heaviest frame there is, for as long as FSR's pipelines take to compile
    /// (seconds with DXC on DirectX 12). Another technique, Ray Reconstruction on or off or another
    /// size may need far more memory, and the two together did not always fit: the old one goes
    /// first.
    fn may_overlap(&self, other: &Self) -> bool {
        self.technique == other.technique
            && self.ray_reconstruction == other.ray_reconstruction
            && self.output == other.output
    }
}

/// The upscaler being built for a view, and what could not be built.
#[derive(Component, Default)]
pub(crate) struct UpscalerState {
    gate: ResizeGate,
    builds: OneBuild<Built, Upscaler>,
    /// So that it is not tried again every frame.
    failed: Option<Built>,
}

/// What became of the upscaler wanted for a view.
enum Step {
    /// Here it is.
    Built(Upscaler),
    /// The view's upscaler has to go before the wanted one is built ([`Built::may_overlap`]).
    DropCurrent,
    /// Not yet: the wish has to settle ([`ResizeGate`]), or a build runs.
    Waiting,
    /// It could not be built: upscaling is off.
    Failed,
}

impl UpscalerState {
    /// The upscaler for `wanted`, once it is built; starts building it. `current` is what the view
    /// has, if anything.
    fn build(&mut self, current: Option<Built>, wanted: Built, builder: &Builder) -> Step {
        // Counted every frame, also while a build for an older wish is waited for.
        let settled = self
            .gate
            .may_build(current.map(|built| built.gate_key()), wanted.gate_key());
        match self.builds.poll(&wanted) {
            Poll::Busy => return Step::Waiting,
            Poll::Done(result) => return self.built(wanted, result),
            Poll::Idle => {}
        }
        if self.failed == Some(wanted) {
            return Step::Failed;
        }
        if !settled {
            return Step::Waiting;
        }
        if current.is_some_and(|current| !current.may_overlap(&wanted)) {
            return Step::DropCurrent;
        }
        self.builds.start(wanted, Upscaler::build(wanted, builder));
        // What is built on this thread is there at once.
        match self.builds.poll(&wanted) {
            Poll::Done(result) => self.built(wanted, result),
            Poll::Busy | Poll::Idle => Step::Waiting,
        }
    }

    fn built(&mut self, wanted: Built, result: Result<Upscaler, FrameGenError>) -> Step {
        match result {
            Ok(upscaler) => Step::Built(upscaler),
            Err(error) => {
                error!(
                    "upscaling is off: {:?} could not be built: {error}",
                    wanted.technique
                );
                record_error(wanted.technique, &error);
                self.failed = Some(wanted);
                Step::Failed
            }
        }
    }
}

enum Upscaler {
    #[cfg(feature = "fsr")]
    Fsr(Box<crate::fsr::FsrUpscaler>),
    #[cfg(dlss)]
    Dlss(crate::dlss::DlssUpscaler),
    #[cfg(all(windows, feature = "fsr4"))]
    Fsr4(Box<crate::fsr4::Fsr4Upscaler>),
    #[cfg(all(windows, feature = "xess"))]
    Xess(Box<crate::xess::XessUpscaler>),
    Fsr1(Box<crate::fsr1::Fsr1Upscaler>),
    #[cfg(target_vendor = "apple")]
    MetalFx(Box<crate::metalfx::MetalFxUpscaler>),
    #[cfg(target_vendor = "apple")]
    MetalFxDenoiser(Box<crate::metalfx::MetalFxDenoiser>),
}

/// What building takes.
struct Builder<'a> {
    device: &'a wgpu::Device,
    #[cfg(dlss)]
    ngx: Option<&'a std::sync::Arc<crate::dlss::Ngx>>,
}

impl Upscaler {
    fn build(built: Built, builder: &Builder) -> Building<Self> {
        match built.technique {
            #[cfg(feature = "fsr")]
            ActiveTechnique::Fsr => {
                let device = builder.device.clone();
                let render = built.quality.render_size(built.output).to_array();
                Building::on_thread(move || {
                    crate::fsr::FsrUpscaler::new(&device, render, built.output.to_array())
                        .map(|fsr| Self::Fsr(Box::new(fsr)))
                })
            }
            // On this thread: it submits to the queue, and is quick.
            #[cfg(dlss)]
            ActiveTechnique::Dlss if let Some(ngx) = builder.ngx => {
                let dlss = crate::dlss::DlssUpscaler::new(
                    ngx,
                    built.quality,
                    built.output.to_array(),
                    built.ray_reconstruction,
                );
                Building::Done(Some(dlss.map(Self::Dlss)))
            }
            #[cfg(all(windows, feature = "fsr4"))]
            ActiveTechnique::Fsr4 => {
                let device = builder.device.clone();
                let render = built.quality.render_size(built.output).to_array();
                Building::Done(Some(
                    crate::fsr4::Fsr4Upscaler::new(
                        &device,
                        render,
                        built.output.to_array(),
                        built.depth_infinite,
                    )
                    .map(|upscaler| Self::Fsr4(Box::new(upscaler))),
                ))
            }
            #[cfg(all(windows, feature = "xess"))]
            ActiveTechnique::Xess => {
                let device = builder.device.clone();
                Building::Done(Some(
                    crate::xess::XessUpscaler::new(
                        &device,
                        built.quality,
                        built.output.to_array(),
                        built.exposure_given,
                    )
                    .map(|upscaler| Self::Xess(Box::new(upscaler))),
                ))
            }
            // On this thread: three small pipelines.
            ActiveTechnique::Fsr1 => {
                let render = built.quality.render_size(built.output).to_array();
                Building::Done(Some(
                    crate::fsr1::Fsr1Upscaler::new(builder.device, render, built.output.to_array())
                        .map(|upscaler| Self::Fsr1(Box::new(upscaler))),
                ))
            }
            // On this thread: MetalFX compiles its pipelines when the scaler is created.
            #[cfg(target_vendor = "apple")]
            ActiveTechnique::MetalFx if built.ray_reconstruction => Building::Done(Some(
                crate::metalfx::MetalFxDenoiser::new(
                    builder.device,
                    built.quality,
                    built.output.to_array(),
                )
                .map(|denoiser| Self::MetalFxDenoiser(Box::new(denoiser))),
            )),
            #[cfg(target_vendor = "apple")]
            ActiveTechnique::MetalFx => Building::Done(Some(
                crate::metalfx::MetalFxUpscaler::new(
                    builder.device,
                    built.quality,
                    built.output.to_array(),
                )
                .map(|upscaler| Self::MetalFx(Box::new(upscaler))),
            )),
            #[allow(unreachable_patterns)]
            technique => {
                let _ = builder.device;
                Building::Done(Some(Err(FrameGenError::NotCompiledIn(technique))))
            }
        }
    }

    fn render_size(&self) -> UVec2 {
        match self {
            #[cfg(feature = "fsr")]
            Self::Fsr(upscaler) => upscaler.render_size().into(),
            #[cfg(dlss)]
            Self::Dlss(upscaler) => upscaler.render_size().into(),
            #[cfg(all(windows, feature = "fsr4"))]
            Self::Fsr4(upscaler) => upscaler.render_size().into(),
            #[cfg(all(windows, feature = "xess"))]
            Self::Xess(upscaler) => upscaler.render_size().into(),
            Self::Fsr1(upscaler) => upscaler.render_size().into(),
            #[cfg(target_vendor = "apple")]
            Self::MetalFx(upscaler) => upscaler.render_size().into(),
            #[cfg(target_vendor = "apple")]
            Self::MetalFxDenoiser(denoiser) => denoiser.render_size().into(),
        }
    }

    fn jitter_phase_count(&self) -> u32 {
        match self {
            #[cfg(feature = "fsr")]
            Self::Fsr(upscaler) => upscaler.jitter_phase_count(),
            #[cfg(dlss)]
            Self::Dlss(upscaler) => upscaler.jitter_phase_count(),
            #[cfg(all(windows, feature = "fsr4"))]
            Self::Fsr4(upscaler) => upscaler.jitter_phase_count(),
            #[cfg(all(windows, feature = "xess"))]
            Self::Xess(upscaler) => upscaler.jitter_phase_count(),
            Self::Fsr1(upscaler) => upscaler.jitter_phase_count(),
            #[cfg(target_vendor = "apple")]
            Self::MetalFx(upscaler) => upscaler.jitter_phase_count(),
            #[cfg(target_vendor = "apple")]
            Self::MetalFxDenoiser(denoiser) => denoiser.jitter_phase_count(),
        }
    }
}

/// Keeps an upscaler for every view that wants one, and renders the view at its resolution.
#[allow(clippy::type_complexity)]
pub(crate) fn prepare_upscalers(
    mut commands: Commands,
    device: Res<RenderDevice>,
    frame_count: Res<FrameCount>,
    #[cfg(dlss)] dlss: Option<Res<crate::DlssContext>>,
    mut views: Query<(
        Entity,
        &ExtractedView,
        &ExtractedUpscaling,
        &Msaa,
        &ExtractedCamera,
        &mut Camera3d,
        (Has<DepthPrepass>, Has<MotionVectorPrepass>),
        Option<&mut TemporalJitter>,
        Option<&mut MipBias>,
        Option<&mut ViewUpscaler>,
        Option<&mut UpscalerState>,
    )>,
    mut main_textures: Query<(
        &ExtractedCamera,
        &ExtractedView,
        &Msaa,
        &mut CameraMainTextureUsages,
    )>,
) {
    let mut upscaled = HashSet::new();
    let builder = Builder {
        device: device.wgpu_device(),
        #[cfg(dlss)]
        ngx: dlss.as_ref().map(|dlss| &dlss.0),
    };
    for (
        entity,
        view,
        upscaling,
        msaa,
        camera,
        mut camera_3d,
        prepasses,
        mut temporal_jitter,
        mut mip_bias,
        upscaler,
        state,
    ) in &mut views
    {
        let mut commands = commands.entity(entity);
        let Some(mut state) = state else {
            // Next frame.
            commands.insert(UpscalerState::default());
            full_resolution(&mut commands, temporal_jitter, mip_bias);
            continue;
        };
        let output = view.viewport.zw();
        if !usable(view, camera, msaa, prepasses, temporal_jitter.is_some()) {
            commands.remove::<ViewUpscaler>();
            full_resolution(&mut commands, temporal_jitter, mip_bias);
            continue;
        }
        let upscaler = match upscaler {
            Some(upscaler) if upscaler.broken.load(Ordering::Relaxed) => {
                state.failed = Some(upscaler.built);
                commands.remove::<ViewUpscaler>();
                None
            }
            upscaler => upscaler,
        };
        upscaled.insert((camera.target.clone(), view.target_format, *msaa));
        // The depth is read as a texture.
        camera_3d.depth_texture_usages = (TextureUsages::from(camera_3d.depth_texture_usages)
            | TextureUsages::TEXTURE_BINDING)
            .into();

        let wanted = Built {
            technique: upscaling.technique,
            quality: upscaling.quality,
            output,
            // CameraFrame only exists for perspective cameras, and Bevy's
            // perspective projection is infinite reverse-Z even when `far` is
            // finite (far is a culling distance).
            depth_infinite: true,
            ray_reconstruction: upscaling.ray_reconstruction,
            exposure_given: upscaling.exposure.is_some(),
        };
        let current = upscaler.as_deref().map(|upscaler| upscaler.built);
        let step = (current != Some(wanted)).then(|| state.build(current, wanted, &builder));
        // Without an upscaler that fits, the view renders at full resolution, as if there was no
        // upscaling: while the wish settles after a change of size (`ResizeGate`), for the frame
        // in which an upscaler goes before the next is built, while FSR builds on its thread, and
        // after a failure. Rendering at the size the upscaler will want instead would be lighter
        // (under Solari full resolution is native path tracing, the heaviest frame there is), but
        // without an upscaler nothing scales that up: Bevy would draw into a corner of the full
        // textures (`main_pass`), and that corner would be the picture.
        let (render, phases) = match (step, upscaler) {
            (Some(Step::Built(new)), _) => {
                let (render, phases) = (new.render_size(), new.jitter_phase_count());
                // Replaces the one there is, if any: only ever one of the same kind and size.
                commands.insert(ViewUpscaler {
                    upscaler: Mutex::new(new),
                    built: wanted,
                    render,
                    phases,
                    fresh: true,
                    ran: false.into(),
                    broken: false.into(),
                    #[cfg(all(windows, any(dlss, feature = "fsr4", feature = "xess")))]
                    deferred: Mutex::new(None),
                });
                (render, phases)
            }
            // The old one first, the new one next frame: both may not fit into video memory.
            // And after a failure, upscaling is off, as the log says: not left to the old one.
            (Some(Step::DropCurrent | Step::Failed), upscaler) => {
                if upscaler.is_some() {
                    commands.remove::<ViewUpscaler>();
                }
                full_resolution(&mut commands, temporal_jitter, mip_bias);
                continue;
            }
            // Maybe of another quality or technique, until the wanted one is built.
            (None | Some(Step::Waiting), Some(mut upscaler)) if upscaler.built.output == output => {
                let ran = upscaler.ran.swap(false, Ordering::Relaxed);
                upscaler.fresh = !ran;
                (upscaler.render, upscaler.phases)
            }
            (None | Some(Step::Waiting), upscaler) => {
                // Of another size, of no use any more: its memory goes before the new one comes.
                if upscaler.is_some() {
                    commands.remove::<ViewUpscaler>();
                }
                full_resolution(&mut commands, temporal_jitter, mip_bias);
                continue;
            }
        };
        if let Some(temporal_jitter) = &mut temporal_jitter {
            temporal_jitter.offset = jitter(frame_count.0, phases).into();
        }
        if let Some(mip_bias) = &mut mip_bias {
            mip_bias.0 = (render.x as f32 / output.x as f32).log2() - 1.0;
        }
        if render == output {
            commands.remove::<MainPassResolutionOverride>();
        } else {
            commands.insert(MainPassResolutionOverride(render));
        }
    }
    // The upscaled picture is written by compute. Cameras that are equal in all of this share their
    // main textures, and draw over each other's picture that way: it has to stay equal.
    for (camera, view, msaa, mut usages) in &mut main_textures {
        if upscaled.contains(&(camera.target.clone(), view.target_format, *msaa)) {
            usages.0 |= TextureUsages::STORAGE_BINDING;
            // The stand-in for NGX copies.
            #[cfg(dlss_stub)]
            {
                usages.0 |= TextureUsages::COPY_DST;
            }
        }
    }
}

/// Whether a view can be upscaled at all.
fn usable(
    view: &ExtractedView,
    camera: &ExtractedCamera,
    msaa: &Msaa,
    (depth, motion_vectors): (bool, bool),
    jitter: bool,
) -> bool {
    let output = view.viewport.zw();
    if *msaa != Msaa::Off {
        warn_once!("Upscaling needs Msaa::Off on its camera: rendering at full resolution");
        false
    } else if view.viewport.xy() != UVec2::ZERO
        || camera
            .physical_target_size
            .is_some_and(|size| size != output)
    {
        warn_once!("Upscaling needs a camera without a viewport: rendering at full resolution");
        false
    } else if view.target_format != TextureFormat::Rgba16Float {
        warn_once!("Upscaling needs Hdr on its camera: rendering at full resolution");
        false
    } else if !jitter {
        warn_once!("Upscaling needs TemporalJitter on its camera: rendering at full resolution");
        false
    } else if !depth || !motion_vectors {
        // `prepare_inputs` warns.
        false
    } else {
        // Below that there is nothing to reconstruct.
        output.min_element() >= 32
    }
}

/// Renders a view as if there was no upscaling.
fn full_resolution(
    commands: &mut EntityCommands,
    jitter: Option<Mut<TemporalJitter>>,
    mip_bias: Option<Mut<MipBias>>,
) {
    if let Some(mut jitter) = jitter {
        jitter.offset = Vec2::ZERO;
    }
    if let Some(mut mip_bias) = mip_bias {
        mip_bias.0 = 0.0;
    }
    commands.remove::<MainPassResolutionOverride>();
}

/// Upscales the view, after [`copy_inputs`](crate::inputs::copy_inputs) and before everything else
/// that is post-processing.
pub(crate) fn upscale(
    view: ViewQuery<(
        &ExtractedUpscaling,
        &ViewUpscaler,
        &ViewInputs,
        &CameraFrame,
        &TemporalJitter,
        &ViewTarget,
        &ExtractedView,
        Option<&crate::RayReconstructionGuides>,
    )>,
    mut ctx: RenderContext,
) {
    let (upscaling, upscaler, inputs, camera, jitter, target, view, guides) = view.into_inner();
    let Some(color) = &inputs.color else { return };
    if !inputs.filled()
        || inputs.size != upscaler.render
        || view.viewport.zw() != upscaler.built.output
    {
        return;
    }
    // Ray Reconstruction waits for guide buffers of this resolution.
    let guides = guides.filter(|guides| guides.size == inputs.size);
    if upscaler.built.ray_reconstruction && guides.is_none() {
        warn_once!("ray reconstruction waits for RayReconstructionGuides on its view");
        return;
    }
    let _ = guides;
    let write = target.post_process_write();
    // Bevy jitters the projection, which moves the picture the other way.
    let jitter = (-jitter.offset).to_array();
    let reset = upscaling.reset || upscaler.fresh;
    let mut guard = upscaler.upscaler.lock().unwrap_or_else(|e| e.into_inner());
    let result: Result<(), FrameGenError> = match &mut *guard {
        #[cfg(feature = "fsr")]
        Upscaler::Fsr(fsr) => {
            // The FSR passes are recorded into their own command buffer; the
            // span brackets it in submission order.
            let diagnostics = ctx.diagnostic_recorder();
            let diagnostics = diagnostics.as_deref();
            let time_span = diagnostics.time_span(ctx.command_encoder(), "fsr3_upscale");
            let encoder = ctx.render_device().wgpu_device().create_command_encoder(
                &wgpu::CommandEncoderDescriptor {
                    label: Some("fsr_upscaling"),
                },
            );
            let result = fsr
                .record(
                    encoder,
                    &crate::fsr::FsrUpscaleInputs {
                        color,
                        depth: &inputs.depth,
                        motion_vectors: &inputs.motion_vectors,
                        output: write.destination_texture,
                        motion_vector_scale: motion_vector_scale(inputs.size),
                        jitter,
                        sharpness: upscaling.sharpness,
                        delta_ms: camera.delta_ms,
                        near: camera.near,
                        far: camera.far,
                        fov_y: camera.fov_y,
                        reset,
                    },
                )
                .map(|encoder| ctx.add_command_buffer(encoder.finish()));
            time_span.end(ctx.command_encoder());
            result
        }
        #[cfg(dlss)]
        Upscaler::Dlss(dlss) => {
            let inputs = crate::dlss::DlssUpscaleInputs {
                color: color.clone(),
                depth: inputs.depth.clone(),
                motion_vectors: inputs.motion_vectors.clone(),
                output: (**write.destination_texture).clone(),
                guides: guides.filter(|_| dlss.ray_reconstruction()).map(|guides| {
                    crate::dlss::DlssGuides {
                        diffuse_albedo: guides.diffuse_albedo.clone(),
                        specular_albedo: guides.specular_albedo.clone(),
                        normal_roughness: guides.normal_roughness.clone(),
                        specular_motion_vectors: None,
                    }
                }),
                motion_vector_scale: motion_vector_scale(inputs.size),
                jitter,
                delta_ms: camera.delta_ms,
                reset,
            };
            ctx.add_command_buffer(dlss.prepare(&inputs));
            if dlss.executes() {
                #[cfg(windows)]
                {
                    *upscaler.deferred.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(DeferredUpscale::Dlss(Box::new(inputs)));
                }
                Ok(())
            } else {
                dlss.evaluate(&inputs)
                    .map(|commands| commands.into_iter().for_each(|c| ctx.add_command_buffer(c)))
            }
        }
        #[cfg(all(windows, feature = "fsr4"))]
        Upscaler::Fsr4(fsr4) => {
            let inputs = crate::fsr4::Fsr4UpscaleInputs {
                color: color.clone(),
                depth: inputs.depth.clone(),
                motion_vectors: inputs.motion_vectors.clone(),
                output: (**write.destination_texture).clone(),
                jitter,
                delta_ms: camera.delta_ms,
                near: camera.near,
                far: camera.far,
                fov_y: camera.fov_y,
                aspect: upscaler.built.output.x as f32 / upscaler.built.output.y.max(1) as f32,
                depth_infinite: upscaler.built.depth_infinite,
                motion_vector_scale: motion_vector_scale(inputs.size),
                reset,
            };
            ctx.add_command_buffer(fsr4.prepare(ctx.render_device().wgpu_device(), &inputs));
            *upscaler.deferred.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(DeferredUpscale::Fsr4(Box::new(inputs)));
            Ok(())
        }
        #[cfg(all(windows, feature = "xess"))]
        Upscaler::Xess(xess) => {
            let inputs = crate::xess::XessUpscaleInputs {
                color: color.clone(),
                depth: inputs.depth.clone(),
                motion_vectors: inputs.motion_vectors.clone(),
                output: (**write.destination_texture).clone(),
                jitter,
                reset,
                exposure: upscaling.exposure.unwrap_or(1.0),
            };
            ctx.add_command_buffer(xess.prepare(ctx.render_device().wgpu_device(), &inputs));
            if xess.records() {
                // Vulkan: in the frame's order, like any other command buffer.
                xess.record(&inputs)
                    .map(|commands| ctx.add_command_buffer(commands))
            } else {
                *upscaler.deferred.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(DeferredUpscale::Xess(Box::new(inputs)));
                Ok(())
            }
        }
        Upscaler::Fsr1(fsr1) => {
            let device = ctx.render_device().wgpu_device().clone();
            let diagnostics = ctx.diagnostic_recorder();
            let diagnostics = diagnostics.as_deref();
            let encoder = ctx.command_encoder();
            let time_span = diagnostics.time_span(encoder, "fsr1_upscale");
            fsr1.record(
                &device,
                encoder,
                &crate::fsr1::Fsr1UpscaleInputs {
                    color,
                    depth: &inputs.depth,
                    motion_vectors: &inputs.motion_vectors,
                    output: write.destination_texture,
                    jitter,
                    sharpness: upscaling.sharpness,
                    reset,
                },
            );
            time_span.end(encoder);
            Ok(())
        }
        #[cfg(target_vendor = "apple")]
        Upscaler::MetalFx(metalfx) => metalfx
            .record(
                ctx.render_device().wgpu_device(),
                &crate::metalfx::MetalFxUpscaleInputs {
                    color,
                    depth: &inputs.depth,
                    motion_vectors: &inputs.motion_vectors,
                    output: write.destination_texture,
                    jitter,
                    motion_vector_scale: motion_vector_scale(inputs.size),
                    reset,
                },
            )
            .map(|commands| ctx.add_command_buffer(commands)),
        #[cfg(target_vendor = "apple")]
        Upscaler::MetalFxDenoiser(denoiser) => match guides {
            Some(guides) => denoiser
                .record(
                    ctx.render_device().wgpu_device(),
                    &crate::metalfx::MetalFxDenoiseInputs {
                        frame: crate::metalfx::MetalFxUpscaleInputs {
                            color,
                            depth: &inputs.depth,
                            motion_vectors: &inputs.motion_vectors,
                            output: write.destination_texture,
                            jitter,
                            motion_vector_scale: motion_vector_scale(inputs.size),
                            reset,
                        },
                        diffuse_albedo: &guides.diffuse_albedo,
                        specular_albedo: &guides.specular_albedo,
                        normal: &guides.normal_roughness,
                        roughness: &guides.roughness,
                        view_from_world: view.world_from_view.to_matrix().inverse().to_cols_array(),
                        clip_from_view: view.clip_from_view.to_cols_array(),
                    },
                )
                .map(|commands| ctx.add_command_buffer(commands)),
            // Checked above.
            None => Ok(()),
        },
    };
    match result {
        Ok(()) => upscaler.ran.store(true, Ordering::Relaxed),
        Err(error) => upscaler.failed(&error, target),
    }
}

impl ViewUpscaler {
    /// The frame stays as it was rendered, the next one is rendered at full resolution.
    fn failed(&self, error: &FrameGenError, target: &ViewTarget) {
        error!("upscaling failed: {:?}: {error}", self.built.technique);
        record_error(self.built.technique, error);
        self.broken.store(true, Ordering::Relaxed);
        // Back to the texture that was the source.
        target.post_process_write();
    }
}

/// Runs DLSS on DirectX 12.
///
/// wgpu does not let anything else record into its DirectX 12 command lists, so DLSS has its own,
/// which goes to the queue by itself. That has to be after everything recorded for the view so far,
/// and before everything that comes: hence the submission in the middle of the frame, where Vulkan
/// just adds a command buffer.
#[cfg(all(windows, any(dlss, feature = "fsr4", feature = "xess")))]
pub(crate) fn upscale_deferred(
    view: ViewQuery<(&ViewUpscaler, &ViewTarget)>,
    device: Res<RenderDevice>,
    mut commands: bevy::render::renderer::FlushCommands,
) {
    let (upscaler, target) = view.into_inner();
    let deferred = upscaler
        .deferred
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let Some(deferred) = deferred else { return };
    commands.flush();
    let mut guard = upscaler.upscaler.lock().unwrap_or_else(|e| e.into_inner());
    let result: Result<(), FrameGenError> = match (&mut *guard, deferred) {
        #[cfg(dlss)]
        (Upscaler::Dlss(dlss), DeferredUpscale::Dlss(inputs)) => dlss.evaluate(&inputs).map(|_| ()),
        #[cfg(feature = "fsr4")]
        (Upscaler::Fsr4(fsr4), DeferredUpscale::Fsr4(inputs)) => {
            fsr4.evaluate(&inputs, device.wgpu_device())
        }
        #[cfg(feature = "xess")]
        (Upscaler::Xess(xess), DeferredUpscale::Xess(inputs)) => {
            xess.evaluate(&inputs, device.wgpu_device())
        }
        _ => Ok(()),
    };
    if let Err(error) = result {
        upscaler.failed(&error, target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_sizes() {
        let output = UVec2::new(1920, 1080);
        let size = |quality: UpscalingQuality| quality.render_size(output);
        assert_eq!(size(UpscalingQuality::NativeAa), output);
        assert_eq!(size(UpscalingQuality::Quality), UVec2::new(1280, 720));
        assert_eq!(size(UpscalingQuality::Performance), UVec2::new(960, 540));
        assert_eq!(
            size(UpscalingQuality::UltraPerformance),
            UVec2::new(640, 360)
        );
        assert_eq!(
            UpscalingQuality::UltraPerformance.render_size(UVec2::ONE),
            UVec2::ONE
        );
    }

    #[test]
    fn the_scale_handed_to_an_upscaler_never_exceeds_the_quality_ratio() {
        for quality in UpscalingQuality::ALL {
            for width in [640u32, 900, 1080, 1440, 1600, 1762, 1920, 2560, 2816, 3840] {
                let render = quality.render_size(UVec2::new(width, width));
                let scale = width as f32 / render.x as f32;
                assert!(
                    scale <= quality.ratio() + 1e-4,
                    "{quality:?} at {width}: render {} is a scale of {scale}",
                    render.x
                );
                // and not more than one pixel above the exact size
                assert!(render.x as f32 <= width as f32 / quality.ratio() + 1.0);
            }
        }
    }

    #[test]
    fn qualities_go_down() {
        assert!(
            UpscalingQuality::ALL
                .windows(2)
                .all(|pair| pair[0].ratio() < pair[1].ratio())
        );
    }

    #[test]
    fn only_another_quality_is_built_beside_the_old_upscaler() {
        let built = Built {
            technique: ActiveTechnique::Fsr1,
            quality: UpscalingQuality::Quality,
            output: UVec2::new(1920, 1080),
            depth_infinite: true,
            ray_reconstruction: false,
            exposure_given: false,
        };
        let other = |change: fn(&mut Built)| {
            let mut other = built;
            change(&mut other);
            other
        };
        assert!(built.may_overlap(&other(|b| b.quality = UpscalingQuality::Performance)));
        assert!(!built.may_overlap(&other(|b| b.output = UVec2::new(2560, 1440))));
        assert!(!built.may_overlap(&other(|b| b.ray_reconstruction = true)));
        assert!(!built.may_overlap(&other(|b| b.technique = ActiveTechnique::Fsr)));
    }

    #[cfg(feature = "fsr")]
    #[test]
    fn a_failure_falls_back_to_full_resolution() {
        use crate::inputs::copy_inputs;
        use crate::scene::{app, camera, plain, run, run_until};
        use bevy::core_pipeline::Core3d;
        use bevy::render::RenderApp;

        #[derive(Resource, Clone, Default)]
        struct Sabotage(std::sync::Arc<AtomicBool>);

        impl Plugin for Sabotage {
            fn build(&self, app: &mut App) {
                app.add_plugins(crate::FrameGenPlugin::default());
                let render_app = app.sub_app_mut(RenderApp);
                render_app.insert_resource(self.clone()).add_systems(
                    Core3d,
                    (
                        replace_color::<false>
                            .after(copy_inputs)
                            .before(super::upscale),
                        replace_color::<true>.after(super::upscale),
                    ),
                );
            }
        }

        /// Gives FSR a colour it cannot read, or one it can.
        fn replace_color<const READABLE: bool>(
            on: Res<Sabotage>,
            device: Res<RenderDevice>,
            mut inputs: Query<&mut ViewInputs>,
        ) {
            for mut inputs in &mut inputs {
                if on.0.load(Ordering::Relaxed) {
                    inputs.color = Some(crate::textures::storage_texture(
                        device.wgpu_device(),
                        "sabotage",
                        inputs.size.to_array(),
                        if READABLE {
                            TextureFormat::Rgba16Float
                        } else {
                            TextureFormat::Rgba16Uint
                        },
                    ));
                }
            }
        }

        let on = Sabotage::default();
        let mut app = app(on.clone(), false);
        if !app.world().resource::<crate::FrameGenSupport>().fsr {
            eprintln!("skipped, no FSR");
            return;
        }
        let plain = plain(&mut app);
        camera(&mut app).insert(Upscaling {
            technique: Technique::Fsr,
            quality: UpscalingQuality::Performance,
            ..default()
        });
        let difference = |picture: &[f32]| {
            let squares = picture.iter().zip(&plain).map(|(a, b)| (a - b).powi(2));
            squares.sum::<f32>() / plain.len() as f32
        };
        // Hdr alone changes it for a moment.
        run(&mut app, 60);
        run_until(&mut app, "upscaling", |picture| difference(picture) > 1e-4);
        on.0.store(true, Ordering::Relaxed);
        run(&mut app, 30);
        run_until(&mut app, "full resolution", |picture| {
            difference(picture) < 1e-5
        });
    }
}
