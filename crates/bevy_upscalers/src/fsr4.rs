//! AMD FSR Upscaling 4.x on DirectX 12.
//!
//! The FSR SDK 2.4 API is the same one introduced by FSR 3.1. The signed
//! `amd_fidelityfx_upscaler_dx12.dll` loader selects FSR 4 on RDNA 3/4 and the
//! 3.1.6 provider elsewhere; this module accepts only a 4.x provider. The
//! runtime DLL is not shipped by this crate; with `auto-install` the build
//! provisions it (see `runtime_dll` for where it is looked for).

use std::mem::ManuallyDrop;
use std::sync::Mutex;

use bevy::log::info;
use fsr_sdk::runtime::MovableRuntime;
use fsr_sdk::upscaler::dx12::MovableUpscaler;
use fsr_sdk::upscaler::{
    CameraParameters, DepthConvention, Dimensions, ExposureInput, ExposureMode, FrameParameters,
    FrameTimeMillis, HistoryAction, JitterOffsetPixels, MotionVectorScale, NativeMotionVectorScale,
    UpscaleResources, UpscalerOptions,
};
use wgpu::hal::api::Dx12;

use crate::FrameGenError;
use crate::native::{self, CommandLists};
use crate::runtime_dll::{Dll, Unavailable};

const WHAT: &str = "FSR 4";
const DLL: &str = "amd_fidelityfx_upscaler_dx12.dll";

/// The FSR 4 provider version when the runtime selects FSR 4 on this device.
///
/// AMD's loader silently picks its FSR 3.1.6 provider on GPUs that cannot run
/// FSR 4 (GPUs where AMD does not enable it). That is not FSR 4, so it is reported as
/// unavailable, with the provider it would have used, instead of running a
/// different upscaler under the FSR 4 name.
pub(crate) fn available(device: &wgpu::Device) -> Result<String, (Unavailable, Option<String>)> {
    let refused = |reason: String| Unavailable::from(FrameGenError::Native(reason));
    match Fsr4Upscaler::new(device, [32, 32], [64, 64], true) {
        Ok(mut upscaler) => {
            let provider = upscaler
                .upscaler
                .provider()
                .map(|provider| provider.name().to_string())
                .map_err(|error| {
                    let reason = format!("FSR runtime provider query failed: {error}");
                    (refused(reason), None)
                })?;
            drop(upscaler);
            info!("FSR provider: {provider}");
            if provider.trim_start().starts_with('4') {
                Ok(provider)
            } else {
                Err((
                    refused(format!(
                        "AMD's runtime only offers FSR {provider} on this GPU \
                         (FSR 4 needs an AMD RDNA GPU); not running it as FSR 4"
                    )),
                    Some(provider),
                ))
            }
        }
        Err(error) => {
            let unavailable = Unavailable::from(error);
            info!("FSR 4 is off: {}", unavailable.reason);
            Err((unavailable, None))
        }
    }
}

/// What FSR 4 reads and writes for one frame.
#[derive(Clone, Debug)]
pub(crate) struct Fsr4UpscaleInputs {
    pub color: wgpu::Texture,
    pub depth: wgpu::Texture,
    pub motion_vectors: wgpu::Texture,
    pub output: wgpu::Texture,
    pub jitter: [f32; 2],
    pub delta_ms: f32,
    pub near: f32,
    pub far: f32,
    pub fov_y: f32,
    pub aspect: f32,
    pub depth_infinite: bool,
    pub motion_vector_scale: [f32; 2],
    pub reset: bool,
}

pub(crate) struct Fsr4Upscaler {
    /// Destroyed in `drop`, once the GPU is done with it.
    upscaler: ManuallyDrop<MovableUpscaler>,
    render_size: [u32; 2],
    output_size: [u32; 2],
    lists: Option<CommandLists>,
}

impl Fsr4Upscaler {
    pub fn new(
        device: &wgpu::Device,
        render_size: [u32; 2],
        output_size: [u32; 2],
        depth_infinite: bool,
    ) -> Result<Self, FrameGenError> {
        let dll = find_dll()?;
        let hal = unsafe {
            device
                .as_hal::<Dx12>()
                .ok_or_else(|| FrameGenError::Native("FSR 4 needs a DirectX 12 device".into()))?
        };
        let raw_device = hal.raw_device();

        let mut runtime = RUNTIME_LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
        let runtime = match &mut *runtime {
            Some(runtime) => runtime,
            None => runtime.insert(
                unsafe { MovableRuntime::load(&dll) }
                    .map_err(|error| FrameGenError::Native(format!("FSR 4 loader: {error}")))?,
            ),
        };
        let mut setup = unsafe { runtime.upscaler_dx12(raw_device) };
        let mut options = UpscalerOptions::new(
            Dimensions::new(render_size[0], render_size[1])
                .map_err(|error| FrameGenError::Native(format!("FSR 4 render size: {error}")))?,
            Dimensions::new(output_size[0], output_size[1])
                .map_err(|error| FrameGenError::Native(format!("FSR 4 output size: {error}")))?,
        );
        // Bevy uses an infinite reverse-Z projection and publishes RGBA16F HDR
        // colour before tonemapping. FSR's default profile is linear pre-exposure.
        // Bevy's perspective projection is always an infinite reverse-Z
        // projection; `far` is only a culling distance, not a depth clip.
        options.set_depth_convention(if depth_infinite {
            DepthConvention::ReversedInfinite
        } else {
            DepthConvention::ReversedFinite
        });
        // Bevy owns exposure in the HDR camera path; let FSR derive it from the
        // colour signal and the frame time rather than requiring a 1x1 texture.
        options.set_exposure_mode(ExposureMode::Automatic);
        let upscaler = setup
            .create(&options)
            .map_err(|error| FrameGenError::Native(format!("FSR 4 context: {error}")))?;

        info!(
            "FSR 4 context ready: {:?} -> {:?}, {}",
            render_size,
            output_size,
            dll.display()
        );
        Ok(Self {
            upscaler: ManuallyDrop::new(upscaler),
            render_size,
            output_size,
            lists: None,
        })
    }

    pub fn render_size(&self) -> [u32; 2] {
        self.render_size
    }

    pub fn jitter_phase_count(&self) -> u32 {
        let ratio = self.output_size[0] as f32 / self.render_size[0].max(1) as f32;
        (8.0 * ratio * ratio).ceil() as u32
    }

    /// Commands to submit before [`Self::evaluate`].
    pub fn prepare(
        &self,
        device: &wgpu::Device,
        inputs: &Fsr4UpscaleInputs,
    ) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fsr4_transitions"),
        });
        transition(
            &mut encoder,
            [&inputs.color, &inputs.depth, &inputs.motion_vectors],
            [&inputs.output],
        );
        encoder.finish()
    }

    /// Runs FSR 4 on its own DirectX 12 command list.
    pub fn evaluate(
        &mut self,
        inputs: &Fsr4UpscaleInputs,
        device: &wgpu::Device,
    ) -> Result<(), FrameGenError> {
        let color = native::raw_resource(&inputs.color);
        let depth = native::raw_resource(&inputs.depth);
        let motion = native::raw_resource(&inputs.motion_vectors);
        let output = native::raw_resource(&inputs.output);

        let jitter = JitterOffsetPixels::new(inputs.jitter[0], inputs.jitter[1])
            .map_err(|error| FrameGenError::Native(format!("FSR 4 jitter: {error}")))?;
        let frame_time = FrameTimeMillis::new(inputs.delta_ms)
            .map_err(|error| FrameGenError::Native(format!("FSR 4 frame time: {error}")))?;
        let camera = if inputs.depth_infinite {
            CameraParameters::new_infinite(inputs.near, inputs.fov_y, 1.0)
        } else {
            CameraParameters::new(inputs.near, inputs.far, inputs.fov_y, inputs.aspect)
        }
        .map_err(|error| FrameGenError::Native(format!("FSR 4 camera: {error}")))?;
        let mut frame = FrameParameters::new(
            jitter,
            frame_time,
            camera,
            if inputs.reset {
                HistoryAction::Reset
            } else {
                HistoryAction::Continue
            },
        );
        frame.set_motion_vector_scale(MotionVectorScale::Native(
            NativeMotionVectorScale::new(
                inputs.motion_vector_scale[0],
                inputs.motion_vector_scale[1],
            )
            .map_err(|error| FrameGenError::Native(format!("FSR 4 motion scale: {error}")))?,
        ));

        let resources = UpscaleResources::builder()
            .color(&color)
            .depth(&depth)
            .motion_vectors(&motion)
            .exposure(ExposureInput::Automatic)
            .output(&output)
            .build()
            .map_err(|error| FrameGenError::Native(format!("FSR 4 resources: {error}")))?;

        let upscaler = &mut self.upscaler;
        let kept = vec![
            inputs.color.clone(),
            inputs.depth.clone(),
            inputs.motion_vectors.clone(),
            inputs.output.clone(),
        ];
        native::execute(&mut self.lists, device, WHAT, kept, |list| {
            // SAFETY: the renderer transitions the resources in `prepare`, keeps
            // them alive in `kept`, and owns the queue/fence ordering.
            unsafe { upscaler.record(list, &resources, &frame) }
                .map_err(|error| FrameGenError::Native(format!("FSR 4 record: {error}")))
        })
    }
}

impl Drop for Fsr4Upscaler {
    fn drop(&mut self) {
        // The context's resources may still be in use by submitted frames: wait for them before
        // the fields go, the context first. Rebuilding on a quality change dropped it while the
        // GPU still ran it, and DirectX 12 then lost the device.
        if self.lists.as_mut().is_none_or(|lists| lists.wait()) {
            // SAFETY: dropped once, here, and not used after.
            unsafe { ManuallyDrop::drop(&mut self.upscaler) };
        }
        // Otherwise the GPU may still run it: it stays, rather than the device lost. The command
        // lists are kept by their own `drop`.
    }
}

fn transition<'a>(
    encoder: &mut wgpu::CommandEncoder,
    inputs: impl IntoIterator<Item = &'a wgpu::Texture>,
    outputs: impl IntoIterator<Item = &'a wgpu::Texture>,
) {
    let to = |state| {
        move |texture: &'a wgpu::Texture| wgpu::TextureTransition {
            texture,
            selector: None,
            state,
        }
    };
    let transitions: Vec<_> = inputs
        .into_iter()
        .map(to(wgpu::TextureUses::RESOURCE))
        .chain(
            outputs
                .into_iter()
                .map(to(wgpu::TextureUses::STORAGE_READ_WRITE)),
        )
        .collect();
    encoder.transition_resources(std::iter::empty(), transitions.into_iter());
}

/// AMD's runtime, loaded once for the process. Every context keeps it loaded as long as it lives;
/// it was loaded again for every context, which is every change of quality or size.
///
/// Behind a lock: the runtime is not `Sync`, and its calls are not to overlap.
static RUNTIME_LIBRARY: Mutex<Option<MovableRuntime>> = Mutex::new(None);

/// `amd_fidelityfx_upscaler_dx12.dll`, for `runtime_dll` to find.
const RUNTIME: Dll = Dll {
    name: DLL,
    what: WHAT,
    variable: "BEVY_RENDER_TARGETS_FSR4_DLL",
    legacy: "CORTAO_FSR4_DLL",
    provisioned: &crate::runtime_pins::FSR4,
};

/// The runtime to load: see `runtime_dll` for where it is looked for.
fn find_dll() -> Result<std::path::PathBuf, FrameGenError> {
    crate::runtime_dll::find(&RUNTIME)
}
