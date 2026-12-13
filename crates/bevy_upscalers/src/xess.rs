//! Intel XeSS super resolution on DirectX 12 and Vulkan.
//!
//! XeSS 3 exposes a plain C API in `libxess.dll`. The runtime is not shipped by
//! this crate; deploy Intel's signed DLL next to the executable, or build with
//! `auto-install`, which provisions it (see `runtime_dll` for where it is looked for).
//!
//! On DirectX 12 XeSS records into a command list of its own (see `native`).
//! On Vulkan it records into a command buffer of its own, and the device needs
//! features XeSS asks for while Bevy creates it (see `vulkan`).

mod vulkan;

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bevy::log::info;
use wgpu::hal::api::Dx12;
use windows::core::Interface;

use crate::FrameGenError;
use crate::native::{self, CommandLists};
use crate::runtime_dll::{Dll, Unavailable};
use crate::upscaling::UpscalingQuality;

const DLL: &str = "libxess.dll";
const WHAT: &str = "XeSS";

/// The runtime version when it can create a context on this device; why not otherwise.
pub(crate) fn available(device: &wgpu::Device) -> Result<String, Unavailable> {
    match XessUpscaler::new(device, UpscalingQuality::Quality, [64, 64], false) {
        Ok(upscaler) => {
            let version = upscaler.version.clone();
            info!("XeSS {version} available");
            drop(upscaler);
            Ok(version)
        }
        Err(error) => {
            let unavailable = Unavailable::from(error);
            info!("XeSS is off: {}", unavailable.reason);
            Err(unavailable)
        }
    }
}

/// `xess_result_t`, readable.
fn result_name(result: i32) -> &'static str {
    match result {
        2 => "XESS_RESULT_WARNING_OLD_DRIVER",
        1 => "XESS_RESULT_WARNING_NONEXISTING_FOLDER",
        0 => "XESS_RESULT_SUCCESS",
        -1 => "XESS_RESULT_ERROR_UNSUPPORTED_DEVICE",
        -2 => "XESS_RESULT_ERROR_UNSUPPORTED_DRIVER",
        -3 => "XESS_RESULT_ERROR_UNINITIALIZED",
        -4 => "XESS_RESULT_ERROR_INVALID_ARGUMENT",
        -5 => "XESS_RESULT_ERROR_DEVICE_OUT_OF_MEMORY",
        -6 => "XESS_RESULT_ERROR_DEVICE",
        -7 => "XESS_RESULT_ERROR_NOT_IMPLEMENTED",
        -8 => "XESS_RESULT_ERROR_INVALID_CONTEXT",
        -9 => "XESS_RESULT_ERROR_OPERATION_IN_PROGRESS",
        -10 => "XESS_RESULT_ERROR_UNSUPPORTED",
        -11 => "XESS_RESULT_ERROR_CANT_LOAD_LIBRARY",
        -12 => "XESS_RESULT_ERROR_WRONG_CALL_ORDER",
        _ => "XESS_RESULT_ERROR_UNKNOWN",
    }
}

pub(crate) use vulkan::register as register_vulkan;

/// What a failed `xess*CreateContext` means for the user.
fn create_context_hint(result: i32) -> &'static str {
    match result {
        -1 => "this GPU cannot run XeSS (it needs Shader Model 6.4 with DP4a, or Intel XMX)",
        -2 => {
            "the installed graphics driver is older than this XeSS runtime accepts; \
             update the GPU driver (on Intel, a driver from 2023 or later)"
        }
        -11 => "the XeSS runtime could not load one of its own libraries",
        _ => "see the XeSS result code",
    }
}

const XESS_QUALITY_ULTRA_PERFORMANCE: u32 = 100;
const XESS_QUALITY_PERFORMANCE: u32 = 101;
const XESS_QUALITY_BALANCED: u32 = 102;
const XESS_QUALITY_QUALITY: u32 = 103;
const XESS_QUALITY_AA: u32 = 106;

const XESS_INIT_FLAG_INVERTED_DEPTH: u32 = 1 << 1;
/// XeSS works out the exposure of the colour it is given.
///
/// It is given scene colour from before tonemapping, and Bevy's auto exposure
/// runs after the upscale, so that colour can be stops away from what is
/// shown. Intel's guide: "Correct exposure is essential to minimize ghosting
/// of moving objects". Every other upscaler here was already set to find the
/// exposure itself (FSR 3.1, FSR 4, DLSS, MetalFX); XeSS alone was given
/// neither this nor an exposure, and behind a panel crossing the view at
/// 16 m/s it left a second outline that the others did not, which grew with
/// the level of the colour it was handed (docs/xess.md, "Exposure").
const XESS_INIT_FLAG_ENABLE_AUTOEXPOSURE: u32 = 1 << 8;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Xess2d {
    x: u32,
    y: u32,
}

/// `xess_d3d12_init_params_t` and `xess_vk_init_params_t`: the same layout,
/// with D3D12 pointers or Vulkan handles (all null here) in the last fields.
#[repr(C)]
struct InitParams {
    output_resolution: Xess2d,
    quality_setting: u32,
    init_flags: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    temp_buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    temp_texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
}

#[repr(C)]
struct XessD3d12ExecuteParams {
    color_texture: *mut c_void,
    velocity_texture: *mut c_void,
    depth_texture: *mut c_void,
    exposure_scale_texture: *mut c_void,
    responsive_pixel_mask_texture: *mut c_void,
    output_texture: *mut c_void,
    jitter_offset_x: f32,
    jitter_offset_y: f32,
    exposure_scale: f32,
    reset_history: u32,
    input_width: u32,
    input_height: u32,
    input_color_base: Xess2d,
    input_motion_vector_base: Xess2d,
    input_depth_base: Xess2d,
    input_responsive_mask_base: Xess2d,
    reserved0: Xess2d,
    output_color_base: Xess2d,
    descriptor_heap: *mut c_void,
    descriptor_heap_offset: u32,
}

type CreateContext = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
type Init = unsafe extern "system" fn(*mut c_void, *const InitParams) -> i32;
type Execute =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const XessD3d12ExecuteParams) -> i32;
type DestroyContext = unsafe extern "system" fn(*mut c_void) -> i32;
type GetInputResolution =
    unsafe extern "system" fn(*mut c_void, *const Xess2d, u32, *mut Xess2d) -> i32;
type SetVelocityScale = unsafe extern "system" fn(*mut c_void, f32, f32) -> i32;
type GetVersion = unsafe extern "system" fn(*mut XessVersion) -> i32;
type IsOptimalDriver = unsafe extern "system" fn(*mut c_void) -> i32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XessVersion {
    major: u16,
    minor: u16,
    patch: u16,
    reserved: u16,
}

/// The DirectX 12 entry points.
#[derive(Clone, Copy)]
struct D3d12Exports {
    create_context: CreateContext,
    init: Init,
    execute: Execute,
}

/// `libxess.dll` and its entry points.
struct XessLibrary {
    path: PathBuf,
    _library: libloading::Library,
    d3d12: Option<D3d12Exports>,
    vulkan: Option<vulkan::Exports>,
    destroy_context: DestroyContext,
    get_input_resolution: GetInputResolution,
    set_velocity_scale: SetVelocityScale,
    get_version: Option<GetVersion>,
    is_optimal_driver: Option<IsOptimalDriver>,
}

impl XessLibrary {
    fn load(path: &Path) -> Result<Self, FrameGenError> {
        unsafe {
            let library = libloading::Library::new(path).map_err(|error| {
                FrameGenError::Native(format!("XeSS loader {}: {error}", path.display()))
            })?;
            let d3d12 = (|| {
                Some(D3d12Exports {
                    create_context: *library.get(b"xessD3D12CreateContext\0").ok()?,
                    init: *library.get(b"xessD3D12Init\0").ok()?,
                    execute: *library.get(b"xessD3D12Execute\0").ok()?,
                })
            })();
            let vulkan = vulkan::Exports::load(&library);
            let destroy_context = *library
                .get(b"xessDestroyContext\0")
                .map_err(|error| FrameGenError::Native(format!("XeSS destroy export: {error}")))?;
            let get_input_resolution =
                *library.get(b"xessGetInputResolution\0").map_err(|error| {
                    FrameGenError::Native(format!("XeSS resolution export: {error}"))
                })?;
            let set_velocity_scale = *library
                .get(b"xessSetVelocityScale\0")
                .map_err(|error| FrameGenError::Native(format!("XeSS velocity export: {error}")))?;
            let get_version = library
                .get::<GetVersion>(b"xessGetVersion\0")
                .ok()
                .map(|f| *f);
            let is_optimal_driver = library
                .get::<IsOptimalDriver>(b"xessIsOptimalDriver\0")
                .ok()
                .map(|f| *f);
            Ok(Self {
                path: path.to_path_buf(),
                _library: library,
                d3d12,
                vulkan,
                destroy_context,
                get_input_resolution,
                set_velocity_scale,
                get_version,
                is_optimal_driver,
            })
        }
    }
}

/// `libxess.dll`, loaded once for the process and shared by every context. It was loaded again
/// for every context, which is every change of quality or size.
static LIBRARY: Mutex<Option<Arc<XessLibrary>>> = Mutex::new(None);

/// The runtime, loaded the first time it is asked for.
fn library() -> Result<Arc<XessLibrary>, FrameGenError> {
    let mut library = LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(library) = &*library {
        return Ok(library.clone());
    }
    let loaded = Arc::new(XessLibrary::load(&find_dll()?)?);
    *library = Some(loaded.clone());
    Ok(loaded)
}

/// What XeSS reads and writes for one frame.
#[derive(Clone, Debug)]
pub(crate) struct XessUpscaleInputs {
    pub color: wgpu::Texture,
    pub depth: wgpu::Texture,
    pub motion_vectors: wgpu::Texture,
    pub output: wgpu::Texture,
    pub jitter: [f32; 2],
    pub reset: bool,
    /// What the colour is multiplied by before it is shown; 1 where XeSS finds the exposure
    /// itself.
    pub exposure: f32,
}

pub(crate) struct XessUpscaler {
    /// Dropped after the context is destroyed (`drop`).
    library: Arc<XessLibrary>,
    context: *mut c_void,
    render_size: [u32; 2],
    output_size: [u32; 2],
    backend: Backend,
    /// The runtime version, `major.minor.patch`.
    pub version: String,
}

/// What XeSS runs on.
enum Backend {
    Dx12 {
        execute: Execute,
        lists: Option<CommandLists>,
    },
    Vulkan {
        execute: vulkan::Execute,
        device: wgpu::Device,
    },
}

// SAFETY: the context is only used from the render thread through the mutex in
// `ViewUpscaler`, and `CommandLists` serializes its own DX12 list reuse.
unsafe impl Send for XessUpscaler {}

impl XessUpscaler {
    /// `exposure_given`: the exposure comes with every frame
    /// ([`XessUpscaleInputs::exposure`]), so XeSS is not to find its own; the two would multiply.
    pub fn new(
        device: &wgpu::Device,
        quality: UpscalingQuality,
        output_size: [u32; 2],
        exposure_given: bool,
    ) -> Result<Self, FrameGenError> {
        let library = library()?;

        let version = library
            .get_version
            .map(|get_version| {
                let mut version = XessVersion::default();
                let result = unsafe { get_version(&mut version) };
                if result >= 0 {
                    format!("{}.{}.{}", version.major, version.minor, version.patch)
                } else {
                    "unknown".to_string()
                }
            })
            .unwrap_or_else(|| "unknown".to_string());

        let mut context = std::ptr::null_mut();
        // SAFETY: the device handles are only passed on; the context is destroyed
        // before the device goes (the upscaler is dropped with the render world).
        let raw_dx12 = unsafe { device.as_hal::<Dx12>().map(|hal| hal.raw_device().as_raw()) };
        let (result, call, backend, init) = if let Some(raw_device) = raw_dx12 {
            let exports = library.d3d12.ok_or_else(|| {
                FrameGenError::Native(format!(
                    "XeSS {version}: the runtime has no DirectX 12 entry points"
                ))
            })?;
            let result = unsafe { (exports.create_context)(raw_device, &mut context) };
            let backend = Backend::Dx12 {
                execute: exports.execute,
                lists: None,
            };
            (result, "xessD3D12CreateContext", backend, exports.init)
        } else {
            let exports = library.vulkan.ok_or_else(|| {
                FrameGenError::Native(format!(
                    "XeSS {version}: the runtime has no Vulkan entry points"
                ))
            })?;
            let result = vulkan::create_context(device, &exports, &mut context)
                .map_err(|reason| FrameGenError::Native(format!("XeSS {version}: {reason}")))?;
            let backend = Backend::Vulkan {
                execute: exports.execute,
                device: device.clone(),
            };
            (result, "xessVKCreateContext", backend, exports.init)
        };
        if result < 0 {
            return Err(FrameGenError::Native(format!(
                "XeSS {version}: {call} returned {} ({result}): {}",
                result_name(result),
                create_context_hint(result),
            )));
        }
        if let Some(is_optimal_driver) = library.is_optimal_driver {
            let result = unsafe { is_optimal_driver(context) };
            if result == 2 {
                bevy::log::warn!(
                    "XeSS {version}: the graphics driver is older than recommended \
                     (XESS_RESULT_WARNING_OLD_DRIVER); XeSS runs, but update the driver"
                );
            }
        }

        let params = InitParams {
            output_resolution: Xess2d {
                x: output_size[0],
                y: output_size[1],
            },
            quality_setting: quality_value(quality),
            // Bevy publishes reverse-Z depth.
            init_flags: XESS_INIT_FLAG_INVERTED_DEPTH
                | if exposure_given {
                    0
                } else {
                    XESS_INIT_FLAG_ENABLE_AUTOEXPOSURE
                },
            creation_node_mask: 0,
            visible_node_mask: 0,
            temp_buffer_heap: std::ptr::null_mut(),
            buffer_heap_offset: 0,
            temp_texture_heap: std::ptr::null_mut(),
            texture_heap_offset: 0,
            pipeline_library: std::ptr::null_mut(),
        };
        let result = unsafe { init(context, &params) };
        if result < 0 {
            unsafe { (library.destroy_context)(context) };
            return Err(FrameGenError::Native(format!(
                "XeSS {version}: initialising the context returned {} ({result})",
                result_name(result)
            )));
        }

        let mut render = Xess2d::default();
        let result = unsafe {
            (library.get_input_resolution)(
                context,
                &Xess2d {
                    x: output_size[0],
                    y: output_size[1],
                },
                quality_value(quality),
                &mut render,
            )
        };
        if result < 0 || render.x == 0 || render.y == 0 {
            unsafe { (library.destroy_context)(context) };
            return Err(FrameGenError::Native(format!(
                "XeSS {version}: xessGetInputResolution returned {} ({result})",
                result_name(result)
            )));
        }

        // Bevy's motion vectors are `current - previous` in texture coordinates
        // (top-down, like XeSS's pixel space). XeSS wants the way back to the
        // previous frame in pixels: negate both axes, exactly like FSR and DLSS
        // (`camera::motion_vector_scale`). Flipping only X (as before) sent
        // every vertical motion the wrong way and smeared the reprojection.
        let result = unsafe {
            (library.set_velocity_scale)(context, -(render.x as f32), -(render.y as f32))
        };
        if result < 0 {
            unsafe { (library.destroy_context)(context) };
            return Err(FrameGenError::Native(format!(
                "XeSS {version}: xessSetVelocityScale returned {} ({result})",
                result_name(result)
            )));
        }

        info!(
            "XeSS {version} context ready on {}: {:?} -> {:?}, {}",
            backend.name(),
            [render.x, render.y],
            output_size,
            library.path.display()
        );
        Ok(Self {
            library,
            context,
            render_size: [render.x, render.y],
            output_size,
            backend,
            version,
        })
    }

    pub fn render_size(&self) -> [u32; 2] {
        self.render_size
    }

    pub fn jitter_phase_count(&self) -> u32 {
        let ratio = self.output_size[0] as f32 / self.render_size[0].max(1) as f32;
        (8.0 * ratio * ratio).ceil() as u32
    }

    pub fn prepare(
        &self,
        device: &wgpu::Device,
        inputs: &XessUpscaleInputs,
    ) -> wgpu::CommandBuffer {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("xess_transitions"),
        });
        transition(
            &mut encoder,
            [&inputs.color, &inputs.depth, &inputs.motion_vectors],
            [&inputs.output],
        );
        encoder.finish()
    }

    /// Whether it records into a command buffer in the frame's order (Vulkan),
    /// rather than executing on the queue by itself once what came before is
    /// submitted (DirectX 12).
    pub fn records(&self) -> bool {
        matches!(self.backend, Backend::Vulkan { .. })
    }

    /// The Vulkan commands for a frame; after [`Self::prepare`]'s.
    pub fn record(&self, inputs: &XessUpscaleInputs) -> Result<wgpu::CommandBuffer, FrameGenError> {
        let Backend::Vulkan { execute, device } = &self.backend else {
            return Err(FrameGenError::Native("XeSS: not on Vulkan".into()));
        };
        vulkan::record(device, self.context, *execute, self.render_size, inputs)
    }

    /// Executes a frame on DirectX 12, after everything recorded so far is submitted.
    pub fn evaluate(
        &mut self,
        inputs: &XessUpscaleInputs,
        device: &wgpu::Device,
    ) -> Result<(), FrameGenError> {
        let Backend::Dx12 { execute, lists } = &mut self.backend else {
            return Err(FrameGenError::Native("XeSS: not on DirectX 12".into()));
        };
        let execute = *execute;
        let color = native::raw_resource(&inputs.color).as_raw();
        let depth = native::raw_resource(&inputs.depth).as_raw();
        let motion = native::raw_resource(&inputs.motion_vectors).as_raw();
        let output = native::raw_resource(&inputs.output).as_raw();
        let params = XessD3d12ExecuteParams {
            color_texture: color,
            velocity_texture: motion,
            depth_texture: depth,
            exposure_scale_texture: std::ptr::null_mut(),
            responsive_pixel_mask_texture: std::ptr::null_mut(),
            output_texture: output,
            // `inputs.jitter` is already in the FSR/DLSS/XeSS convention (the
            // sample offset, x right, y down; see `upscaling::upscale`). XeSS
            // documents the same projection shear as FSR, so both axes pass
            // through. Negating Y (as before) made XeSS accumulate every frame
            // half a jitter step off vertically, which blurs and doubles edges.
            jitter_offset_x: inputs.jitter[0],
            jitter_offset_y: inputs.jitter[1],
            exposure_scale: inputs.exposure,
            reset_history: u32::from(inputs.reset),
            input_width: self.render_size[0],
            input_height: self.render_size[1],
            input_color_base: Xess2d::default(),
            input_motion_vector_base: Xess2d::default(),
            input_depth_base: Xess2d::default(),
            input_responsive_mask_base: Xess2d::default(),
            reserved0: Xess2d::default(),
            output_color_base: Xess2d::default(),
            descriptor_heap: std::ptr::null_mut(),
            descriptor_heap_offset: 0,
        };

        let context = self.context;
        let kept = vec![
            inputs.color.clone(),
            inputs.depth.clone(),
            inputs.motion_vectors.clone(),
            inputs.output.clone(),
        ];
        native::execute(lists, device, WHAT, kept, |list| {
            let result = unsafe { execute(context, list.as_raw(), &params) };
            if result < 0 {
                Err(FrameGenError::Native(format!(
                    "xessD3D12Execute returned {} ({result})",
                    result_name(result)
                )))
            } else {
                Ok(())
            }
        })
    }
}

impl Backend {
    fn name(&self) -> &'static str {
        match self {
            Backend::Dx12 { .. } => "DirectX 12",
            Backend::Vulkan { .. } => "Vulkan",
        }
    }
}

impl Drop for XessUpscaler {
    fn drop(&mut self) {
        let done = match &mut self.backend {
            Backend::Dx12 {
                lists: Some(lists), ..
            } => lists.wait(),
            Backend::Dx12 { lists: None, .. } => true,
            // The context's resources may still be in use by submitted frames.
            Backend::Vulkan { device, .. } => crate::gpu_wait::wait_for_gpu(device, WHAT),
        };
        if !done {
            // The GPU may still run it: the context stays, rather than the device lost. The
            // command lists are kept by their own `drop`.
            return;
        }
        if !self.context.is_null() {
            unsafe { (self.library.destroy_context)(self.context) };
            self.context = std::ptr::null_mut();
        }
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

fn quality_value(quality: UpscalingQuality) -> u32 {
    match quality {
        UpscalingQuality::UltraPerformance => XESS_QUALITY_ULTRA_PERFORMANCE,
        UpscalingQuality::Performance => XESS_QUALITY_PERFORMANCE,
        UpscalingQuality::Balanced => XESS_QUALITY_BALANCED,
        UpscalingQuality::Quality => XESS_QUALITY_QUALITY,
        UpscalingQuality::NativeAa => XESS_QUALITY_AA,
    }
}

/// `libxess.dll`, for `runtime_dll` to find.
const RUNTIME: Dll = Dll {
    name: DLL,
    what: WHAT,
    variable: "BEVY_RENDER_TARGETS_XESS_DLL",
    legacy: "CORTAO_XESS_DLL",
    provisioned: &crate::runtime_pins::XESS,
};

/// The runtime to load: see `runtime_dll` for where it is looked for.
pub(crate) fn find_dll() -> Result<PathBuf, FrameGenError> {
    crate::runtime_dll::find(&RUNTIME)
}
