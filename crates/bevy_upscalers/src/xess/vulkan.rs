//! XeSS on Vulkan.
//!
//! XeSS asks for device extensions and features that have to be enabled while
//! the device is created, so [`register`] hooks into Bevy's raw Vulkan
//! initialisation (the plugin has to be added before `DefaultPlugins`, as for
//! DLSS). What it asked for on Intel Xe and AMD RDNA2 with XeSS 3.0:
//!
//! - `VK_EXT_mutable_descriptor_type` and its `mutableDescriptorType`;
//! - core `shaderStorageImageWriteWithoutFormat`, which wgpu never enables
//!   (see `patches/wgpu-hal`: `PhysicalDeviceFeatures::core_mut`);
//! - `scalarBlockLayout`;
//! - `shaderInt8` and `shaderIntegerDotProduct`, which wgpu enables wherever
//!   the GPU has them.
//!
//! Anything else it asks for makes XeSS unavailable on Vulkan with the reason,
//! rather than a device that might not be created.

use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex};

use ash::vk;
use bevy::log::debug;
use bevy::render::renderer::raw_vulkan_init::RawVulkanInitSettings;
use wgpu::hal::api::Vulkan;
use wgpu::hal::vulkan::CreateDeviceCallbackArgs;

use super::{Init, Xess2d, XessUpscaleInputs, result_name};
use crate::FrameGenError;

type CreateContext = unsafe extern "system" fn(
    vk::Instance,
    vk::PhysicalDevice,
    vk::Device,
    *mut *mut c_void,
) -> i32;
pub(super) type Execute =
    unsafe extern "system" fn(*mut c_void, vk::CommandBuffer, *const ExecuteParams) -> i32;
type InstanceExtensions =
    unsafe extern "system" fn(*mut u32, *mut *const *const c_char, *mut u32) -> i32;
type DeviceExtensions = unsafe extern "system" fn(
    vk::Instance,
    vk::PhysicalDevice,
    *mut u32,
    *mut *const *const c_char,
) -> i32;
type DeviceFeatures =
    unsafe extern "system" fn(vk::Instance, vk::PhysicalDevice, *mut *mut c_void) -> i32;

/// The Vulkan entry points of `libxess.dll`.
#[derive(Clone, Copy)]
pub(super) struct Exports {
    create_context: CreateContext,
    pub init: Init,
    pub execute: Execute,
    instance_extensions: InstanceExtensions,
    device_extensions: DeviceExtensions,
    device_features: DeviceFeatures,
}

impl Exports {
    /// # Safety
    ///
    /// `library` is XeSS's.
    pub(super) unsafe fn load(library: &libloading::Library) -> Option<Self> {
        // SAFETY: the signatures are those of `xess_vk.h`.
        unsafe {
            Some(Self {
                create_context: *library.get(b"xessVKCreateContext\0").ok()?,
                init: *library.get(b"xessVKInit\0").ok()?,
                execute: *library.get(b"xessVKExecute\0").ok()?,
                instance_extensions: *library.get(b"xessVKGetRequiredInstanceExtensions\0").ok()?,
                device_extensions: *library.get(b"xessVKGetRequiredDeviceExtensions\0").ok()?,
                device_features: *library.get(b"xessVKGetRequiredDeviceFeatures\0").ok()?,
            })
        }
    }
}

/// `xess_vk_image_view_info`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ImageViewInfo {
    image_view: vk::ImageView,
    image: vk::Image,
    subresource_range: vk::ImageSubresourceRange,
    format: vk::Format,
    width: u32,
    height: u32,
}

/// `xess_vk_execute_params_t`.
#[repr(C)]
pub(super) struct ExecuteParams {
    color_texture: ImageViewInfo,
    velocity_texture: ImageViewInfo,
    depth_texture: ImageViewInfo,
    exposure_scale_texture: ImageViewInfo,
    responsive_pixel_mask_texture: ImageViewInfo,
    output_texture: ImageViewInfo,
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
}

/// Whether the last Vulkan device was created with what XeSS needs; why not.
/// `None`: no Vulkan device was created through Bevy's raw Vulkan init.
static DEVICE: Mutex<Option<Result<(), String>>> = Mutex::new(None);
/// A required instance extension that was missing.
static INSTANCE: Mutex<Option<String>> = Mutex::new(None);

fn set(slot: &Mutex<Option<Result<(), String>>>, value: Result<(), String>) {
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
}

/// Has Bevy create Vulkan devices with what XeSS needs, where they have it.
pub(crate) fn register(vulkan: &mut RawVulkanInitSettings) -> Result<(), FrameGenError> {
    let dll = super::find_dll()?;
    // SAFETY: XeSS's runtime; it stays loaded while the callbacks may run.
    let library = unsafe { libloading::Library::new(&dll) }.map_err(|error| {
        FrameGenError::Native(format!("XeSS loader {}: {error}", dll.display()))
    })?;
    // SAFETY: as above.
    let exports = unsafe { Exports::load(&library) }.ok_or_else(|| {
        FrameGenError::Native("the XeSS runtime has no Vulkan entry points".into())
    })?;
    let library = Arc::new(library);
    let kept = library.clone();
    // SAFETY: only adds extensions the instance supports.
    unsafe {
        vulkan.add_create_instance_callback(move |args, _| {
            let _library = &kept;
            let (mut count, mut names, mut api) = (0, std::ptr::null(), 0);
            // SAFETY: XeSS fills in its own static list.
            let result = (exports.instance_extensions)(&mut count, &mut names, &mut api);
            let missing = if result < 0 {
                Some(format!(
                    "xessVKGetRequiredInstanceExtensions returned {}",
                    result_name(result)
                ))
            } else if let Some(short) = api_version_short(
                api,
                // A plain query of the loader (the closure is in `unsafe`).
                args.entry.try_enumerate_instance_version().ok().flatten(),
            ) {
                Some(short)
            } else {
                let required = leaked(count, names);
                let supported = args
                    .entry
                    .enumerate_instance_extension_properties(None)
                    .unwrap_or_default();
                let missing: Vec<_> = required
                    .iter()
                    .filter(|required| {
                        !supported
                            .iter()
                            .any(|s| s.extension_name_as_c_str() == Ok(**required))
                    })
                    .collect();
                if missing.is_empty() {
                    for required in required {
                        if !args.extensions.contains(&required) {
                            args.extensions.push(required);
                        }
                    }
                    None
                } else {
                    Some(format!("the Vulkan instance lacks {missing:?}"))
                }
            };
            *INSTANCE.lock().unwrap_or_else(|e| e.into_inner()) = missing;
        });
    }
    // SAFETY: only enables what the adapter supports, and turns nothing off.
    unsafe {
        vulkan.add_create_device_callback(move |args, adapter, _| {
            let _library = &library;
            let instance = INSTANCE.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let result = match instance {
                Some(missing) => Err(missing),
                None => enable(args, adapter, &exports),
            };
            if let Err(reason) = &result {
                debug!("XeSS on Vulkan: {reason}");
            }
            set(&DEVICE, result);
        });
    }
    Ok(())
}

/// The Vulkan API version wgpu-hal asks for in `VkApplicationInfo`: 1.0 with a
/// 1.0 loader, otherwise 1.3, its maximum (`patches/wgpu-hal`,
/// `vulkan/instance.rs`, `init_with_callback`).
fn wgpu_instance_api_version(loader: Option<u32>) -> u32 {
    match loader {
        Some(version) if version >= vk::API_VERSION_1_1 => vk::API_VERSION_1_3,
        _ => vk::API_VERSION_1_0,
    }
}

/// Why the instance wgpu creates is too old for XeSS, if it is.
///
/// `xessVKGetRequiredInstanceExtensions` also returns the lowest
/// `VkApplicationInfo::apiVersion` the runtime accepts (Vulkan 1.1 for XeSS
/// 2.x and 3.0, per Intel's XeSS-SR developer guide). wgpu-hal sets that field
/// itself, after the callback, so this can only compare and refuse. `0` is "no
/// requirement". `loader` is what `vkEnumerateInstanceVersion` returned, `None`
/// for a 1.0 loader.
fn api_version_short(required: u32, loader: Option<u32>) -> Option<String> {
    let requested = wgpu_instance_api_version(loader);
    // Major, minor, patch: the variant bits are 0 for desktop Vulkan.
    let triple = |v: u32| {
        (
            vk::api_version_major(v),
            vk::api_version_minor(v),
            vk::api_version_patch(v),
        )
    };
    (required != 0 && triple(requested) < triple(required)).then(|| {
        format!(
            "XeSS needs Vulkan {}.{} and the instance is created for {}.{}",
            vk::api_version_major(required),
            vk::api_version_minor(required),
            vk::api_version_major(requested),
            vk::api_version_minor(requested),
        )
    })
}

/// What XeSS asked for that this integration knows how to enable.
#[derive(Default, Debug)]
struct Wanted {
    core: Option<vk::PhysicalDeviceFeatures>,
    mutable_descriptor_type: bool,
    scalar_block_layout: bool,
    shader_int8: bool,
    shader_integer_dot_product: bool,
}

/// The `VkBool32`s of a feature structure, after its `sType` and `pNext`.
///
/// # Safety
///
/// `T` is a Vulkan feature structure: a header, then only `VkBool32`s.
unsafe fn bools<T>(features: &T) -> &[u32] {
    const HEADER: usize = size_of::<vk::BaseInStructure>();
    let count = (size_of::<T>() - HEADER) / size_of::<u32>();
    // SAFETY: see above.
    unsafe {
        std::slice::from_raw_parts(
            (features as *const T)
                .cast::<u8>()
                .add(HEADER)
                .cast::<u32>(),
            count,
        )
    }
}

/// The `VkBool32`s of the Vulkan 1.0 features.
fn core_bools(features: &vk::PhysicalDeviceFeatures) -> &[u32] {
    const COUNT: usize = size_of::<vk::PhysicalDeviceFeatures>() / size_of::<u32>();
    // SAFETY: `VkPhysicalDeviceFeatures` is only `VkBool32`s.
    unsafe {
        std::slice::from_raw_parts(
            (features as *const vk::PhysicalDeviceFeatures).cast(),
            COUNT,
        )
    }
}

impl Wanted {
    /// Reads the chain `xessVKGetRequiredDeviceFeatures` built.
    ///
    /// # Safety
    ///
    /// `chain` is a valid chain of Vulkan feature structures, or null.
    unsafe fn read(chain: *const c_void) -> Result<Self, String> {
        let mut wanted = Self::default();
        let mut next = chain.cast::<vk::BaseInStructure>();
        // Fields read and cleared on a copy; anything left over is unknown.
        fn rest<T>(copy: &T, what: vk::StructureType) -> Result<(), String> {
            // SAFETY: only called with Vulkan feature structures.
            if unsafe { bools(copy) }.iter().any(|b| *b != 0) {
                Err(format!(
                    "XeSS asks for {what:?} features this integration does not enable"
                ))
            } else {
                Ok(())
            }
        }
        while !next.is_null() {
            // SAFETY: see above.
            let header = unsafe { &*next };
            let s_type = header.s_type;
            // SAFETY: each structure is read as what its `sType` says it is.
            unsafe {
                match s_type {
                    vk::StructureType::PHYSICAL_DEVICE_FEATURES_2 => {
                        wanted.core = Some((*next.cast::<vk::PhysicalDeviceFeatures2>()).features);
                    }
                    vk::StructureType::PHYSICAL_DEVICE_VULKAN_1_2_FEATURES => {
                        let mut copy = *next.cast::<vk::PhysicalDeviceVulkan12Features>();
                        wanted.shader_int8 |= copy.shader_int8 != 0;
                        wanted.scalar_block_layout |= copy.scalar_block_layout != 0;
                        copy.shader_int8 = 0;
                        copy.scalar_block_layout = 0;
                        rest(&copy, s_type)?;
                    }
                    vk::StructureType::PHYSICAL_DEVICE_VULKAN_1_3_FEATURES => {
                        let mut copy = *next.cast::<vk::PhysicalDeviceVulkan13Features>();
                        wanted.shader_integer_dot_product |= copy.shader_integer_dot_product != 0;
                        copy.shader_integer_dot_product = 0;
                        rest(&copy, s_type)?;
                    }
                    vk::StructureType::PHYSICAL_DEVICE_MUTABLE_DESCRIPTOR_TYPE_FEATURES_EXT => {
                        let copy =
                            *next.cast::<vk::PhysicalDeviceMutableDescriptorTypeFeaturesEXT>();
                        wanted.mutable_descriptor_type |= copy.mutable_descriptor_type != 0;
                    }
                    vk::StructureType::PHYSICAL_DEVICE_SCALAR_BLOCK_LAYOUT_FEATURES => {
                        let copy = *next.cast::<vk::PhysicalDeviceScalarBlockLayoutFeatures>();
                        wanted.scalar_block_layout |= copy.scalar_block_layout != 0;
                    }
                    vk::StructureType::PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES => {
                        let mut copy = *next.cast::<vk::PhysicalDeviceShaderFloat16Int8Features>();
                        wanted.shader_int8 |= copy.shader_int8 != 0;
                        copy.shader_int8 = 0;
                        rest(&copy, s_type)?;
                    }
                    vk::StructureType::PHYSICAL_DEVICE_SHADER_INTEGER_DOT_PRODUCT_FEATURES => {
                        let copy =
                            *next.cast::<vk::PhysicalDeviceShaderIntegerDotProductFeatures>();
                        wanted.shader_integer_dot_product |= copy.shader_integer_dot_product != 0;
                    }
                    other => {
                        return Err(format!(
                            "XeSS asks for {other:?}, which this integration does not enable"
                        ));
                    }
                }
            }
            next = header.p_next;
        }
        Ok(wanted)
    }
}

/// Enables what XeSS needs on the device being created; why not, with nothing
/// changed, where the GPU lacks some of it.
fn enable(
    args: &mut CreateDeviceCallbackArgs,
    adapter: &wgpu::hal::vulkan::Adapter,
    exports: &Exports,
) -> Result<(), String> {
    let shared = adapter.shared_instance();
    let instance = shared.raw_instance();
    let physical_device = adapter.raw_physical_device();
    let capabilities = adapter.physical_device_capabilities();

    let (mut count, mut names) = (0, std::ptr::null());
    // SAFETY: live handles; XeSS fills in a list of its own.
    let result = unsafe {
        (exports.device_extensions)(instance.handle(), physical_device, &mut count, &mut names)
    };
    if result < 0 {
        return Err(format!(
            "xessVKGetRequiredDeviceExtensions returned {}",
            result_name(result)
        ));
    }
    // SAFETY: what the call filled in.
    let extensions = unsafe { leaked(count, names) };
    let missing: Vec<_> = extensions
        .iter()
        .filter(|name| !capabilities.supports_extension(name))
        .collect();
    if !missing.is_empty() {
        return Err(format!("the GPU lacks Vulkan extensions {missing:?}"));
    }

    let mut chain = std::ptr::null_mut();
    // SAFETY: live handles; with a null chain XeSS builds one of its own.
    let result =
        unsafe { (exports.device_features)(instance.handle(), physical_device, &mut chain) };
    if result < 0 {
        return Err(format!(
            "xessVKGetRequiredDeviceFeatures returned {}",
            result_name(result)
        ));
    }
    // SAFETY: what the call built.
    let wanted = unsafe { Wanted::read(chain) }?;

    // What the GPU has.
    if shared.instance_api_version() < vk::API_VERSION_1_1 {
        return Err("the Vulkan instance is older than 1.1".into());
    }
    let mutable_extension = ash::ext::mutable_descriptor_type::NAME;
    let has_mutable_extension = capabilities.supports_extension(mutable_extension);
    let mut mutable = vk::PhysicalDeviceMutableDescriptorTypeFeaturesEXT::default();
    let mut scalar = vk::PhysicalDeviceScalarBlockLayoutFeatures::default();
    let mut int8 = vk::PhysicalDeviceShaderFloat16Int8Features::default();
    let mut dot = vk::PhysicalDeviceShaderIntegerDotProductFeatures::default();
    let mut all = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut scalar)
        .push_next(&mut int8)
        .push_next(&mut dot);
    if has_mutable_extension {
        all = all.push_next(&mut mutable);
    }
    // SAFETY: live handles; the instance has what was made core in 1.1.
    unsafe { instance.get_physical_device_features2(physical_device, &mut all) };
    let core = all.features;

    let mut lacking = Vec::new();
    if let Some(wanted_core) = &wanted.core {
        let has = core_bools(&core);
        if core_bools(wanted_core)
            .iter()
            .zip(has)
            .any(|(wanted, has)| *wanted != 0 && *has == 0)
        {
            lacking.push("a Vulkan 1.0 feature");
        }
    }
    if wanted.mutable_descriptor_type && mutable.mutable_descriptor_type == 0 {
        lacking.push("mutableDescriptorType");
    }
    if wanted.scalar_block_layout && scalar.scalar_block_layout == 0 {
        lacking.push("scalarBlockLayout");
    }
    // wgpu enables these two wherever the GPU has them.
    if wanted.shader_int8 && int8.shader_int8 == 0 {
        lacking.push("shaderInt8");
    }
    let dot_enabled = adapter
        .physical_device_capabilities()
        .properties()
        .api_version
        >= vk::API_VERSION_1_3
        || capabilities.supports_extension(ash::khr::shader_integer_dot_product::NAME);
    if wanted.shader_integer_dot_product && (dot.shader_integer_dot_product == 0 || !dot_enabled) {
        lacking.push("shaderIntegerDotProduct");
    }
    if !lacking.is_empty() {
        return Err(format!("the GPU lacks {}", lacking.join(", ")));
    }

    // Enable it.
    for name in extensions {
        if !args.extensions.contains(&name) {
            args.extensions.push(name);
        }
    }
    if let Some(wanted_core) = &wanted.core {
        let enabled = args.device_features.core_mut();
        const COUNT: usize = size_of::<vk::PhysicalDeviceFeatures>() / size_of::<u32>();
        // SAFETY: `VkPhysicalDeviceFeatures` is only `VkBool32`s.
        let enabled = unsafe {
            std::slice::from_raw_parts_mut(
                (enabled as *mut vk::PhysicalDeviceFeatures).cast::<u32>(),
                COUNT,
            )
        };
        for (enabled, wanted) in enabled.iter_mut().zip(core_bools(wanted_core)) {
            if *wanted != 0 {
                *enabled = vk::TRUE;
            }
        }
    }
    // wgpu chains neither of these. Leaked: they have to outlive the callback,
    // which is all that is known of when they are read.
    if wanted.scalar_block_layout {
        let feature =
            vk::PhysicalDeviceScalarBlockLayoutFeatures::default().scalar_block_layout(true);
        *args.create_info = args.create_info.push_next(Box::leak(Box::new(feature)));
    }
    if wanted.mutable_descriptor_type {
        let feature = vk::PhysicalDeviceMutableDescriptorTypeFeaturesEXT::default()
            .mutable_descriptor_type(true);
        *args.create_info = args.create_info.push_next(Box::leak(Box::new(feature)));
    }
    Ok(())
}

/// Extension names XeSS returned, kept for good: wgpu holds on to them.
///
/// # Safety
///
/// `names` points to `count` C strings (or `count` is 0).
unsafe fn leaked(count: u32, names: *const *const c_char) -> Vec<&'static CStr> {
    if count == 0 || names.is_null() {
        return Vec::new();
    }
    // SAFETY: see above.
    unsafe { std::slice::from_raw_parts(names, count as usize) }
        .iter()
        // SAFETY: as above.
        .map(|name| {
            &*Box::leak(
                unsafe { CStr::from_ptr(*name) }
                    .to_owned()
                    .into_boxed_c_str(),
            )
        })
        .collect()
}

/// `xessVKCreateContext` on `device`, if it was created with what XeSS needs.
pub(super) fn create_context(
    device: &wgpu::Device,
    exports: &Exports,
    context: &mut *mut c_void,
) -> Result<i32, String> {
    match DEVICE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        Some(Ok(())) => {}
        Some(Err(reason)) => return Err(format!("not on this Vulkan device: {reason}")),
        None => {
            return Err("the Vulkan device was not created with what XeSS needs \
                        (add FrameGenPlugin before DefaultPlugins)"
                .into());
        }
    }
    // SAFETY: the handles are the device's own and only passed on; the context
    // is destroyed before the device goes.
    unsafe {
        let Some(hal) = device.as_hal::<Vulkan>() else {
            return Err("XeSS needs a DirectX 12 or Vulkan device".into());
        };
        let shared = hal.shared_instance();
        Ok((exports.create_context)(
            shared.raw_instance().handle(),
            hal.raw_physical_device(),
            hal.raw_device().handle(),
            context,
        ))
    }
}

/// A texture as XeSS wants it described, and the view that has to live as long
/// as the GPU uses it.
fn describe(texture: &wgpu::Texture) -> Result<(wgpu::TextureView, ImageViewInfo), FrameGenError> {
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    // One at a time: what `as_hal` returns holds a lock.
    // SAFETY: the raw handles are only copied.
    let image_view = unsafe { view.as_hal::<Vulkan>().map(|view| view.raw_handle()) };
    // SAFETY: as above.
    let image = unsafe {
        texture
            .as_hal::<Vulkan>()
            .map(|texture| texture.raw_handle())
    };
    let (Some(image_view), Some(image)) = (image_view, image) else {
        return Err(FrameGenError::Native("XeSS: not a Vulkan texture".into()));
    };
    let info = ImageViewInfo {
        image_view,
        image,
        subresource_range: vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        },
        format: format(texture.format())?,
        width: texture.width(),
        height: texture.height(),
    };
    Ok((view, info))
}

/// The Vulkan format of the textures XeSS is given.
fn format(format: wgpu::TextureFormat) -> Result<vk::Format, FrameGenError> {
    use wgpu::TextureFormat as F;
    Ok(match format {
        F::Rgba16Float => vk::Format::R16G16B16A16_SFLOAT,
        F::Rg16Float => vk::Format::R16G16_SFLOAT,
        F::R32Float => vk::Format::R32_SFLOAT,
        F::Rgba32Float => vk::Format::R32G32B32A32_SFLOAT,
        F::Rg11b10Ufloat => vk::Format::B10G11R11_UFLOAT_PACK32,
        F::Rgb10a2Unorm => vk::Format::A2B10G10R10_UNORM_PACK32,
        F::Rgba8Unorm => vk::Format::R8G8B8A8_UNORM,
        F::Rgba8UnormSrgb => vk::Format::R8G8B8A8_SRGB,
        F::Bgra8Unorm => vk::Format::B8G8R8A8_UNORM,
        F::Bgra8UnormSrgb => vk::Format::B8G8R8A8_SRGB,
        other => {
            return Err(FrameGenError::Native(format!(
                "XeSS on Vulkan: texture format {other:?} is not mapped"
            )));
        }
    })
}

/// Records XeSS for a frame into a command buffer of its own: XeSS leaves
/// pipelines and descriptor sets bound that wgpu would not know of.
pub(super) fn record(
    device: &wgpu::Device,
    context: *mut c_void,
    execute: Execute,
    render_size: [u32; 2],
    inputs: &XessUpscaleInputs,
) -> Result<wgpu::CommandBuffer, FrameGenError> {
    let (color_view, color) = describe(&inputs.color)?;
    let (motion_view, velocity) = describe(&inputs.motion_vectors)?;
    let (depth_view, depth) = describe(&inputs.depth)?;
    let (output_view, output) = describe(&inputs.output)?;
    let params = ExecuteParams {
        color_texture: color,
        velocity_texture: velocity,
        depth_texture: depth,
        exposure_scale_texture: ImageViewInfo::default(),
        responsive_pixel_mask_texture: ImageViewInfo::default(),
        output_texture: output,
        // The same convention as on DirectX 12 (see `XessUpscaler::evaluate`).
        jitter_offset_x: inputs.jitter[0],
        jitter_offset_y: inputs.jitter[1],
        exposure_scale: 1.0,
        reset_history: u32::from(inputs.reset),
        input_width: render_size[0],
        input_height: render_size[1],
        input_color_base: Xess2d::default(),
        input_motion_vector_base: Xess2d::default(),
        input_depth_base: Xess2d::default(),
        input_responsive_mask_base: Xess2d::default(),
        reserved0: Xess2d::default(),
        output_color_base: Xess2d::default(),
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("xess"),
    });
    // SAFETY: the command buffer is only recorded into, and not touched by wgpu
    // meanwhile; what it uses is kept until the GPU is done.
    let result = unsafe {
        encoder.as_hal_mut::<Vulkan, _, _>(|encoder| {
            encoder.map(|encoder| execute(context, encoder.raw_handle(), &params))
        })
    };
    match result {
        None => return Err(FrameGenError::Native("XeSS: not a Vulkan encoder".into())),
        Some(result) if result < 0 => {
            return Err(FrameGenError::Native(format!(
                "xessVKExecute returned {} ({result})",
                result_name(result)
            )));
        }
        Some(_) => {}
    }
    let commands = encoder.finish();
    let kept = (
        [color_view, motion_view, depth_view, output_view],
        inputs.clone(),
    );
    commands.on_submitted_work_done(move || drop(kept));
    Ok(commands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wgpu_asks_for_1_3_unless_the_loader_is_1_0() {
        assert_eq!(wgpu_instance_api_version(None), vk::API_VERSION_1_0);
        assert_eq!(
            wgpu_instance_api_version(Some(vk::API_VERSION_1_0)),
            vk::API_VERSION_1_0
        );
        assert_eq!(
            wgpu_instance_api_version(Some(vk::API_VERSION_1_1)),
            vk::API_VERSION_1_3
        );
        assert_eq!(
            wgpu_instance_api_version(Some(vk::make_api_version(0, 1, 4, 300))),
            vk::API_VERSION_1_3
        );
    }

    #[test]
    fn xess_api_version_is_compared_with_what_wgpu_asks_for() {
        let loader = Some(vk::make_api_version(0, 1, 4, 300));
        // No requirement, and the documented 1.1.
        assert_eq!(api_version_short(0, loader), None);
        assert_eq!(api_version_short(vk::API_VERSION_1_1, loader), None);
        assert_eq!(api_version_short(vk::API_VERSION_1_3, loader), None);
        // wgpu never asks for more than 1.3.
        let short = api_version_short(vk::make_api_version(0, 1, 4, 0), loader).unwrap();
        assert!(short.contains("1.4") && short.contains("1.3"), "{short}");
        // A 1.0 loader: wgpu asks for 1.0.
        assert!(api_version_short(vk::API_VERSION_1_1, None).is_some());
    }
}
