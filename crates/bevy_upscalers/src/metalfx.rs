//! Apple MetalFX temporal upscaling, and its denoised scaler for raytraced lighting, on Metal
//! (macOS, iOS).
//!
//! MetalFX ships with the system: there is nothing to link or install. Its temporal scaler is
//! encoded straight into a Metal command buffer, so it records into a wgpu command encoder of its
//! own (opened through `as_hal_mut`), which goes to the queue in the frame's order like any other.
//! Metal tracks hazards on wgpu's textures itself, so no barriers are needed around it.

use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLCommandBuffer, MTLDevice, MTLPixelFormat, MTLTexture, MTLTextureUsage};
use objc2_metal_fx::{
    MTLFXTemporalDenoisedScaler, MTLFXTemporalDenoisedScalerBase,
    MTLFXTemporalDenoisedScalerDescriptor, MTLFXTemporalScaler, MTLFXTemporalScalerBase,
    MTLFXTemporalScalerDescriptor,
};
use wgpu::hal::api::Metal;

use crate::FrameGenError;
use crate::upscaling::UpscalingQuality;

/// What [`MetalFxUpscaler::record`] reads and writes for one frame.
pub(crate) struct MetalFxUpscaleInputs<'a> {
    /// The frame, scene-linear, at the render resolution. `Rgba16Float`.
    pub color: &'a wgpu::Texture,
    /// Reversed-Z depth at the render resolution. `R32Float`.
    pub depth: &'a wgpu::Texture,
    /// Bevy's motion vectors at the render resolution. `Rg16Float`.
    pub motion_vectors: &'a wgpu::Texture,
    /// The upscaled frame, `Rgba16Float`, the output resolution large.
    pub output: &'a wgpu::Texture,
    /// How far the picture was moved this frame, in render pixels.
    pub jitter: [f32; 2],
    /// Turns Bevy's motion vectors into pixels towards the last frame.
    pub motion_vector_scale: [f32; 2],
    /// Forget the frames before this one: after a camera cut.
    pub reset: bool,
}

/// A MetalFX temporal scaler for one view at one pair of resolutions.
pub(crate) struct MetalFxUpscaler {
    scaler: Retained<ProtocolObject<dyn MTLFXTemporalScaler>>,
    render_size: [u32; 2],
    output_size: [u32; 2],
}

// SAFETY: the scaler is only used behind the view's mutex, one frame at a time; Metal objects may
// be used from any thread.
unsafe impl Send for MetalFxUpscaler {}
// SAFETY: as above.
unsafe impl Sync for MetalFxUpscaler {}

/// The Metal device behind `device`, if it is one.
fn metal_device(device: &wgpu::Device) -> Option<Retained<ProtocolObject<dyn MTLDevice>>> {
    // SAFETY: the handle is only retained and used for queries and creation.
    unsafe { device.as_hal::<Metal>().map(|hal| hal.raw_device().clone()) }
}

/// Whether the MetalFX temporal scaler runs on `device`; why not otherwise.
pub(crate) fn available(device: &wgpu::Device) -> Result<(), String> {
    let Some(raw) = metal_device(device) else {
        return Err("Metal only".into());
    };
    // SAFETY: a class method taking a valid device.
    if unsafe { MTLFXTemporalScalerDescriptor::supportsDevice(&raw) } {
        Ok(())
    } else {
        Err(format!(
            "{} does not support the MetalFX temporal scaler",
            raw.name()
        ))
    }
}

/// Whether the MetalFX denoised scaler runs on `device`; why not otherwise.
pub(crate) fn denoiser_available(device: &wgpu::Device) -> Result<(), String> {
    let Some(raw) = metal_device(device) else {
        return Err("Metal only".into());
    };
    // SAFETY: a class method taking a valid device.
    if unsafe { MTLFXTemporalDenoisedScalerDescriptor::supportsDevice(&raw) } {
        Ok(())
    } else {
        Err(format!(
            "{} does not support the MetalFX denoised scaler",
            raw.name()
        ))
    }
}

impl MetalFxUpscaler {
    /// Creates the scaler for `output`, rendering at what `quality` asks for.
    pub fn new(
        device: &wgpu::Device,
        quality: UpscalingQuality,
        output: [u32; 2],
    ) -> Result<Self, FrameGenError> {
        let native = |message: String| FrameGenError::Native(format!("MetalFX: {message}"));
        let raw = metal_device(device).ok_or_else(|| native("not a Metal device".into()))?;
        let render = quality.render_size(output.into()).to_array();
        // SAFETY: plain property setters on a fresh descriptor, then creation with a valid device.
        let scaler = unsafe {
            let scale = output[0] as f32 / render[0].max(1) as f32;
            let (min, max) = (
                MTLFXTemporalScalerDescriptor::supportedInputContentMinScaleForDevice(&raw),
                MTLFXTemporalScalerDescriptor::supportedInputContentMaxScaleForDevice(&raw),
            );
            if scale < min - 1e-3 || scale > max + 1e-3 {
                return Err(native(format!(
                    "a scale of {scale:.2} is outside what this GPU supports ({min:.2} to {max:.2})"
                )));
            }
            let descriptor = MTLFXTemporalScalerDescriptor::new();
            descriptor.setColorTextureFormat(MTLPixelFormat::RGBA16Float);
            descriptor.setDepthTextureFormat(MTLPixelFormat::R32Float);
            descriptor.setMotionTextureFormat(MTLPixelFormat::RG16Float);
            descriptor.setOutputTextureFormat(MTLPixelFormat::RGBA16Float);
            descriptor.setInputWidth(render[0] as usize);
            descriptor.setInputHeight(render[1] as usize);
            descriptor.setOutputWidth(output[0] as usize);
            descriptor.setOutputHeight(output[1] as usize);
            // The frame is scene-linear HDR, before tonemapping: MetalFX finds the exposure.
            // (Without it MetalFX clips at 2047.)
            descriptor.setAutoExposureEnabled(true);
            // Otherwise the pipelines compile in the background and the first frames come out
            // empty. Building happens once per size, where a stall is expected.
            descriptor.setRequiresSynchronousInitialization(true);
            descriptor
                .newTemporalScalerWithDevice(&raw)
                .ok_or_else(|| native("the temporal scaler could not be created".into()))?
        };
        // SAFETY: property getters.
        let (inputs, output_usage) = unsafe {
            (
                scaler.colorTextureUsage()
                    | scaler.depthTextureUsage()
                    | scaler.motionTextureUsage(),
                scaler.outputTextureUsage(),
            )
        };
        // The inputs are storage textures, the output is the view's main texture.
        let storage = MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite;
        let main = storage | MTLTextureUsage::RenderTarget;
        if !storage.contains(inputs) || !main.contains(output_usage) {
            return Err(native(format!(
                "it needs texture usages {inputs:?} (inputs) and {output_usage:?} (output)"
            )));
        }
        Ok(Self {
            scaler,
            render_size: render,
            output_size: output,
        })
    }

    pub fn render_size(&self) -> [u32; 2] {
        self.render_size
    }

    /// As many as for the other temporal techniques at this ratio.
    pub fn jitter_phase_count(&self) -> u32 {
        let ratio = self.output_size[0] as f32 / self.render_size[0].max(1) as f32;
        (8.0 * ratio * ratio).ceil() as u32
    }

    /// Records the scaler for a frame into a command buffer of its own.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        inputs: &MetalFxUpscaleInputs,
    ) -> Result<wgpu::CommandBuffer, FrameGenError> {
        let color = raw_texture(inputs.color)?;
        let depth = raw_texture(inputs.depth)?;
        let motion = raw_texture(inputs.motion_vectors)?;
        let output = raw_texture(inputs.output)?;
        let scaler = &self.scaler;
        // SAFETY: the textures match the formats and sizes the scaler was created for.
        unsafe {
            scaler.setColorTexture(Some(&color));
            scaler.setDepthTexture(Some(&depth));
            scaler.setMotionTexture(Some(&motion));
            scaler.setOutputTexture(Some(&output));
            scaler.setInputContentWidth(self.render_size[0] as usize);
            scaler.setInputContentHeight(self.render_size[1] as usize);
            // The same convention as FSR and XeSS: the other sign doubles thin lines.
            scaler.setJitterOffsetX(inputs.jitter[0]);
            scaler.setJitterOffsetY(inputs.jitter[1]);
            scaler.setMotionVectorScaleX(inputs.motion_vector_scale[0]);
            scaler.setMotionVectorScaleY(inputs.motion_vector_scale[1]);
            scaler.setDepthReversed(true);
            scaler.setReset(inputs.reset);
        }
        let commands = encode(device, |commands| {
            // SAFETY: a fresh command buffer, and everything the scaler reads is set.
            unsafe { scaler.encodeToCommandBuffer(commands) }
        })?;
        // wgpu's Metal command buffers do not retain what they use.
        let kept = (
            inputs.color.clone(),
            inputs.depth.clone(),
            inputs.motion_vectors.clone(),
            inputs.output.clone(),
        );
        commands.on_submitted_work_done(move || drop(kept));
        Ok(commands)
    }
}

/// One column of a `simd_float4x4`.
#[cfg(target_arch = "aarch64")]
type SimdColumn = core::arch::aarch64::float32x4_t;
/// One column of a `simd_float4x4`.
#[cfg(target_arch = "x86_64")]
type SimdColumn = core::arch::x86_64::__m128;

/// `simd_float4x4`: column-major like glam's, and passed like a C struct of four vectors.
#[repr(C)]
#[derive(Clone, Copy)]
struct SimdFloat4x4([SimdColumn; 4]);

impl SimdFloat4x4 {
    fn new(columns: &[f32; 16]) -> Self {
        let column = |at: usize| -> SimdColumn {
            let floats = [
                columns[at],
                columns[at + 1],
                columns[at + 2],
                columns[at + 3],
            ];
            // SAFETY: four floats are what the vector is made of.
            unsafe { core::mem::transmute::<[f32; 4], SimdColumn>(floats) }
        };
        Self([column(0), column(4), column(8), column(12)])
    }
}

// SAFETY: clang encodes `simd_float4x4` as a nameless struct with an array of four vectors, and a
// vector as nothing at all.
unsafe impl objc2::Encode for SimdFloat4x4 {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("?", &[objc2::Encoding::Array(4, &objc2::Encoding::None)]);
}

/// What [`MetalFxDenoiser::record`] reads and writes for one frame.
pub(crate) struct MetalFxDenoiseInputs<'a> {
    /// What the scaler reads too. The colour is Solari's noisy picture.
    pub frame: MetalFxUpscaleInputs<'a>,
    /// The base colour of what is not metal, at the render resolution like every guide.
    /// `Rgba8Unorm`.
    pub diffuse_albedo: &'a wgpu::Texture,
    /// What the surface reflects towards the camera. `Rgba8Unorm`.
    pub specular_albedo: &'a wgpu::Texture,
    /// The world-space normal in `xyz`. `Rgba16Float`.
    pub normal: &'a wgpu::Texture,
    /// The perceptual roughness. `R32Float`.
    pub roughness: &'a wgpu::Texture,
    /// The camera's matrices, column-major and without the jitter.
    pub view_from_world: [f32; 16],
    pub clip_from_view: [f32; 16],
}

/// A MetalFX temporal denoised scaler for one view at one pair of resolutions: it denoises
/// raytraced lighting and upscales on the way (macOS 26, Apple silicon).
pub(crate) struct MetalFxDenoiser {
    scaler: Retained<ProtocolObject<dyn MTLFXTemporalDenoisedScaler>>,
    /// The two matrix setters are not in `objc2-metal-fx` 0.3.
    matrices: bool,
    render_size: [u32; 2],
    output_size: [u32; 2],
}

// SAFETY: as for `MetalFxUpscaler`.
unsafe impl Send for MetalFxDenoiser {}
// SAFETY: as above.
unsafe impl Sync for MetalFxDenoiser {}

impl MetalFxDenoiser {
    /// Creates the denoiser for `output`, rendering at what `quality` asks for.
    pub fn new(
        device: &wgpu::Device,
        quality: UpscalingQuality,
        output: [u32; 2],
    ) -> Result<Self, FrameGenError> {
        let native =
            |message: String| FrameGenError::Native(format!("MetalFX denoiser: {message}"));
        let raw = metal_device(device).ok_or_else(|| native("not a Metal device".into()))?;
        let render = quality.render_size(output.into()).to_array();
        // SAFETY: plain property setters on a fresh descriptor, then creation with a valid device.
        let scaler = unsafe {
            let scale = output[0] as f32 / render[0].max(1) as f32;
            let (min, max) = (
                MTLFXTemporalDenoisedScalerDescriptor::supportedInputContentMinScaleForDevice(&raw),
                MTLFXTemporalDenoisedScalerDescriptor::supportedInputContentMaxScaleForDevice(&raw),
            );
            if scale < min - 1e-3 || scale > max + 1e-3 {
                return Err(native(format!(
                    "a scale of {scale:.2} is outside what this GPU supports ({min:.2} to {max:.2})"
                )));
            }
            let descriptor = MTLFXTemporalDenoisedScalerDescriptor::new();
            descriptor.setColorTextureFormat(MTLPixelFormat::RGBA16Float);
            descriptor.setDepthTextureFormat(MTLPixelFormat::R32Float);
            descriptor.setMotionTextureFormat(MTLPixelFormat::RG16Float);
            descriptor.setDiffuseAlbedoTextureFormat(MTLPixelFormat::RGBA8Unorm);
            descriptor.setSpecularAlbedoTextureFormat(MTLPixelFormat::RGBA8Unorm);
            descriptor.setNormalTextureFormat(MTLPixelFormat::RGBA16Float);
            descriptor.setRoughnessTextureFormat(MTLPixelFormat::R32Float);
            descriptor.setOutputTextureFormat(MTLPixelFormat::RGBA16Float);
            descriptor.setInputWidth(render[0] as usize);
            descriptor.setInputHeight(render[1] as usize);
            descriptor.setOutputWidth(output[0] as usize);
            descriptor.setOutputHeight(output[1] as usize);
            // Scene-linear HDR before tonemapping, as for the scaler.
            descriptor.setAutoExposureEnabled(true);
            // Otherwise the first frames come out of a slower stand-in.
            descriptor.setRequiresSynchronousInitialization(true);
            descriptor
                .newTemporalDenoisedScalerWithDevice(&raw)
                .ok_or_else(|| native("the denoised scaler could not be created".into()))?
        };
        // SAFETY: property getters.
        let (inputs, output_usage) = unsafe {
            (
                scaler.colorTextureUsage()
                    | scaler.depthTextureUsage()
                    | scaler.motionTextureUsage()
                    | scaler.diffuseAlbedoTextureUsage()
                    | scaler.specularAlbedoTextureUsage()
                    | scaler.normalTextureUsage()
                    | scaler.roughnessTextureUsage(),
                scaler.outputTextureUsage(),
            )
        };
        // The inputs are storage textures, the output is the view's main texture.
        let storage = MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite;
        let main = storage | MTLTextureUsage::RenderTarget;
        if !storage.contains(inputs) || !main.contains(output_usage) {
            return Err(native(format!(
                "it needs texture usages {inputs:?} (inputs) and {output_usage:?} (output)"
            )));
        }
        // SAFETY: asks an object what it answers to.
        let matrices = unsafe {
            let answers = |selector: objc2::runtime::Sel| -> bool {
                objc2::msg_send![&*scaler, respondsToSelector: selector]
            };
            answers(objc2::sel!(setWorldToViewMatrix:))
                && answers(objc2::sel!(setViewToClipMatrix:))
        };
        if !matrices {
            warn_once("MetalFX denoiser: this system's scaler takes no view matrices");
        }
        Ok(Self {
            scaler,
            matrices,
            render_size: render,
            output_size: output,
        })
    }

    pub fn render_size(&self) -> [u32; 2] {
        self.render_size
    }

    /// As many as for the other temporal techniques at this ratio.
    pub fn jitter_phase_count(&self) -> u32 {
        let ratio = self.output_size[0] as f32 / self.render_size[0].max(1) as f32;
        (8.0 * ratio * ratio).ceil() as u32
    }

    /// Records the denoiser for a frame into a command buffer of its own.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        inputs: &MetalFxDenoiseInputs,
    ) -> Result<wgpu::CommandBuffer, FrameGenError> {
        let frame = &inputs.frame;
        let textures = [
            frame.color,
            frame.depth,
            frame.motion_vectors,
            frame.output,
            inputs.diffuse_albedo,
            inputs.specular_albedo,
            inputs.normal,
            inputs.roughness,
        ];
        let mut raw = Vec::with_capacity(textures.len());
        for texture in textures {
            raw.push(raw_texture(texture)?);
        }
        let scaler = &self.scaler;
        // SAFETY: the textures match the formats and sizes the denoiser was created for.
        unsafe {
            scaler.setColorTexture(Some(&raw[0]));
            scaler.setDepthTexture(Some(&raw[1]));
            scaler.setMotionTexture(Some(&raw[2]));
            scaler.setOutputTexture(Some(&raw[3]));
            scaler.setDiffuseAlbedoTexture(Some(&raw[4]));
            scaler.setSpecularAlbedoTexture(Some(&raw[5]));
            scaler.setNormalTexture(Some(&raw[6]));
            scaler.setRoughnessTexture(Some(&raw[7]));
            scaler.setJitterOffsetX(frame.jitter[0]);
            scaler.setJitterOffsetY(frame.jitter[1]);
            scaler.setMotionVectorScaleX(frame.motion_vector_scale[0]);
            scaler.setMotionVectorScaleY(frame.motion_vector_scale[1]);
            scaler.setDepthReversed(true);
            scaler.setShouldResetHistory(frame.reset);
            if self.matrices {
                let world_to_view = SimdFloat4x4::new(&inputs.view_from_world);
                let view_to_clip = SimdFloat4x4::new(&inputs.clip_from_view);
                let _: () = objc2::msg_send![&**scaler, setWorldToViewMatrix: world_to_view];
                let _: () = objc2::msg_send![&**scaler, setViewToClipMatrix: view_to_clip];
            }
        }
        let commands = encode(device, |commands| {
            // SAFETY: a fresh command buffer, and everything the denoiser reads is set.
            unsafe { scaler.encodeToCommandBuffer(commands) }
        })?;
        // wgpu's Metal command buffers do not retain what they use.
        let kept = textures.map(wgpu::Texture::clone);
        commands.on_submitted_work_done(move || drop(kept));
        Ok(commands)
    }
}

/// Says `message` once in the log.
fn warn_once(message: &str) {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| bevy::log::warn!("{message}"));
}

/// The Metal texture behind `texture`, retained.
fn raw_texture(
    texture: &wgpu::Texture,
) -> Result<Retained<ProtocolObject<dyn MTLTexture>>, FrameGenError> {
    // SAFETY: the handle is retained, and the texture kept until the GPU is done.
    unsafe {
        texture
            .as_hal::<Metal>()
            .map(|texture| texture.raw_handle().retain())
    }
    .ok_or_else(|| FrameGenError::Native("MetalFX: not a Metal texture".into()))
}

/// A command buffer of its own with what `record` encodes into it.
fn encode(
    device: &wgpu::Device,
    record: impl FnOnce(&ProtocolObject<dyn MTLCommandBuffer>),
) -> Result<wgpu::CommandBuffer, FrameGenError> {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("metalfx"),
    });
    // SAFETY: the command buffer is fresh, with no pass open, and only encoded into.
    let encoded = unsafe {
        encoder.as_hal_mut::<Metal, _, _>(|encoder| {
            encoder
                .and_then(|encoder| encoder.raw_command_buffer())
                .map(record)
                .is_some()
        })
    };
    if !encoded {
        return Err(FrameGenError::Native(
            "MetalFX: no Metal command buffer to encode into".into(),
        ));
    }
    Ok(encoder.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textures::storage_texture;
    use half::f16;

    /// Performance: half the output size.
    const RENDER: [u32; 2] = [64, 64];
    const OUTPUT: [u32; 2] = [128, 128];

    /// Upscales a frame `pixel(x, y)` gives, 8 frames still, and reads back the output.
    fn upscale(pixel: impl Fn(u32, u32) -> [f32; 3]) -> Option<Vec<[f32; 3]>> {
        let (_, device, queue) = crate::textures::test_gpu_with(
            wgpu::Backends::METAL,
            wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES,
        )?;
        if let Err(reason) = available(&device) {
            eprintln!("skipped: {reason}");
            return None;
        }
        let mut upscaler =
            MetalFxUpscaler::new(&device, UpscalingQuality::Performance, OUTPUT).expect("built");
        assert_eq!(upscaler.render_size(), RENDER);
        let texture = |size, format| storage_texture(&device, "test", size, format);
        let color = texture(RENDER, wgpu::TextureFormat::Rgba16Float);
        let depth = texture(RENDER, wgpu::TextureFormat::R32Float);
        let motion = texture(RENDER, wgpu::TextureFormat::Rg16Float);
        // Like the view's main texture.
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test"),
            size: wgpu::Extent3d {
                width: OUTPUT[0],
                height: OUTPUT[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut texels = Vec::new();
        for y in 0..RENDER[1] {
            for x in 0..RENDER[0] {
                let [r, g, b] = pixel(x, y);
                texels.extend([r, g, b, 1.0].map(f16::from_f32));
            }
        }
        let write = |texture: &wgpu::Texture, bytes: &[u8], texel: u32| {
            queue.write_texture(
                texture.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(RENDER[0] * texel),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: RENDER[0],
                    height: RENDER[1],
                    depth_or_array_layers: 1,
                },
            );
        };
        write(&color, bytemuck::cast_slice(&texels), 8);
        let texel_count = (RENDER[0] * RENDER[1]) as usize;
        write(&depth, bytemuck::cast_slice(&vec![0.5f32; texel_count]), 4);
        write(
            &motion,
            bytemuck::cast_slice(&vec![f16::ZERO; texel_count * 2]),
            4,
        );
        // wgpu clears a texture it has not seen written before it is read, and MetalFX writes
        // behind its back: a sentinel makes it written, and shows if MetalFX did not.
        let sentinel = vec![f16::from_f32(-7.0); (OUTPUT[0] * OUTPUT[1] * 4) as usize];
        queue.write_texture(
            output.as_image_copy(),
            bytemuck::cast_slice(&sentinel),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(OUTPUT[0] * 8),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: OUTPUT[0],
                height: OUTPUT[1],
                depth_or_array_layers: 1,
            },
        );

        let mut commands = Vec::new();
        for frame in 0..8u32 {
            let [x, y] = crate::jitter(frame, upscaler.jitter_phase_count());
            let inputs = MetalFxUpscaleInputs {
                color: &color,
                depth: &depth,
                motion_vectors: &motion,
                output: &output,
                jitter: [-x, -y],
                motion_vector_scale: crate::camera::motion_vector_scale(RENDER.into()),
                reset: frame == 0,
            };
            commands.push(upscaler.record(&device, &inputs).expect("recorded"));
        }
        let row = (OUTPUT[0] * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test"),
            size: (row * OUTPUT[1]) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: OUTPUT[0],
                height: OUTPUT[1],
                depth_or_array_layers: 1,
            },
        );
        commands.push(encoder.finish());
        queue.submit(commands);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = readback.slice(..).get_mapped_range().expect("mapped");
        let mut pixels = Vec::new();
        for y in 0..OUTPUT[1] {
            let line: &[f16] =
                bytemuck::cast_slice(&data[(y * row) as usize..][..(OUTPUT[0] * 8) as usize]);
            pixels.extend(line.chunks(4).map(|p| [p[0], p[1], p[2]].map(f16::to_f32)));
        }
        Some(pixels)
    }

    /// A flat grey wall, lit evenly, through the denoised scaler: 8 frames still.
    #[test]
    fn the_denoiser_keeps_a_flat_wall_flat() {
        let Some((_, device, queue)) = crate::textures::test_gpu_with(
            wgpu::Backends::METAL,
            wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES,
        ) else {
            return;
        };
        if let Err(reason) = denoiser_available(&device) {
            eprintln!("skipped: {reason}");
            return;
        }
        let mut denoiser =
            MetalFxDenoiser::new(&device, UpscalingQuality::Performance, OUTPUT).expect("built");
        assert_eq!(denoiser.render_size(), RENDER);
        assert!(
            denoiser.matrices,
            "the matrix setters are there on macOS 26"
        );
        let count = (RENDER[0] * RENDER[1]) as usize;
        let filled = |format, bytes: &[u8], texel: u32| {
            let texture = storage_texture(&device, "test", RENDER, format);
            queue.write_texture(
                texture.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(RENDER[0] * texel),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: RENDER[0],
                    height: RENDER[1],
                    depth_or_array_layers: 1,
                },
            );
            texture
        };
        let half = |texel: [f32; 4]| -> Vec<f16> {
            (0..count).flat_map(|_| texel.map(f16::from_f32)).collect()
        };
        let color = filled(
            wgpu::TextureFormat::Rgba16Float,
            bytemuck::cast_slice(&half([0.25, 0.25, 0.25, 1.0])),
            8,
        );
        let depth = filled(
            wgpu::TextureFormat::R32Float,
            bytemuck::cast_slice(&vec![0.5f32; count]),
            4,
        );
        let motion = filled(
            wgpu::TextureFormat::Rg16Float,
            bytemuck::cast_slice(&vec![f16::ZERO; count * 2]),
            4,
        );
        let diffuse = filled(wgpu::TextureFormat::Rgba8Unorm, &vec![128u8; count * 4], 4);
        let specular = filled(wgpu::TextureFormat::Rgba8Unorm, &vec![10u8; count * 4], 4);
        // Facing the camera, which looks down -z.
        let normal = filled(
            wgpu::TextureFormat::Rgba16Float,
            bytemuck::cast_slice(&half([0.0, 0.0, 1.0, 0.8])),
            8,
        );
        let roughness = filled(
            crate::RayReconstructionGuides::ROUGHNESS_FORMAT,
            bytemuck::cast_slice(&vec![0.8f32; count]),
            4,
        );
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test"),
            size: wgpu::Extent3d {
                width: OUTPUT[0],
                height: OUTPUT[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let sentinel = vec![f16::from_f32(-7.0); (OUTPUT[0] * OUTPUT[1] * 4) as usize];
        queue.write_texture(
            output.as_image_copy(),
            bytemuck::cast_slice(&sentinel),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(OUTPUT[0] * 8),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: OUTPUT[0],
                height: OUTPUT[1],
                depth_or_array_layers: 1,
            },
        );
        // An infinite reversed-Z projection of 90 degrees, as Bevy's.
        let clip_from_view = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.1, 0.0,
        ];
        let view_from_world = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        // One frame at a time, as a renderer submits them: the denoiser waits for the frame before.
        for frame in 0..8u32 {
            let [x, y] = crate::jitter(frame, denoiser.jitter_phase_count());
            let inputs = MetalFxDenoiseInputs {
                frame: MetalFxUpscaleInputs {
                    color: &color,
                    depth: &depth,
                    motion_vectors: &motion,
                    output: &output,
                    jitter: [-x, -y],
                    motion_vector_scale: crate::camera::motion_vector_scale(RENDER.into()),
                    reset: frame == 0,
                },
                diffuse_albedo: &diffuse,
                specular_albedo: &specular,
                normal: &normal,
                roughness: &roughness,
                view_from_world,
                clip_from_view,
            };
            queue.submit([denoiser.record(&device, &inputs).expect("recorded")]);
        }
        let row = (OUTPUT[0] * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test"),
            size: (row * OUTPUT[1]) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: OUTPUT[0],
                height: OUTPUT[1],
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = readback.slice(..).get_mapped_range().expect("mapped");
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        for y in 0..OUTPUT[1] {
            let line: &[f16] =
                bytemuck::cast_slice(&data[(y * row) as usize..][..(OUTPUT[0] * 8) as usize]);
            for pixel in line.chunks(4) {
                for channel in &pixel[..3] {
                    let value = channel.to_f32();
                    assert!(value.is_finite(), "{value}");
                    low = low.min(value);
                    high = high.max(value);
                }
            }
        }
        eprintln!("denoised 0.25 grey: {low} to {high}");
        assert!(low > 0.2 && high < 0.3, "{low} to {high}");
    }

    #[test]
    fn flat_colour_stays_flat() {
        let Some(pixels) = upscale(|_, _| [0.5, 0.25, 0.125]) else {
            return;
        };
        for pixel in &pixels {
            for (got, want) in pixel.iter().zip([0.5, 0.25, 0.125]) {
                assert!((got - want).abs() < 0.02, "{pixel:?}");
            }
        }
    }

    #[test]
    fn hdr_survives() {
        let Some(pixels) = upscale(|_, _| [8.0, 2.0, 0.5]) else {
            return;
        };
        for pixel in &pixels {
            for (got, want) in pixel.iter().zip([8.0f32, 2.0, 0.5]) {
                assert!((got - want).abs() < want * 0.05, "{pixel:?}");
            }
        }
    }

    #[test]
    fn very_bright_light_keeps_its_level_and_hue() {
        // Like a lamp's emissive: far above 1, next to something dark.
        let lamp = [4000.0f32, 1500.0, 600.0];
        let Some(pixels) = upscale(|x, _| if x < 32 { [0.1; 3] } else { lamp }) else {
            return;
        };
        // Away from the edge.
        let pixel = pixels[64 * OUTPUT[0] as usize + 100];
        for (got, want) in pixel.iter().zip(lamp) {
            assert!((got - want).abs() < want * 0.02, "{pixel:?}");
        }
    }

    #[test]
    fn an_edge_stays_where_it_is() {
        let Some(pixels) = upscale(|x, _| if x < 32 { [0.0; 3] } else { [1.0; 3] }) else {
            return;
        };
        let width = OUTPUT[0] as usize;
        for y in 8..OUTPUT[1] as usize - 8 {
            let line = &pixels[y * width..][..width];
            assert!(line[..56].iter().all(|p| p[0] < 0.05), "row {y}: {line:?}");
            assert!(line[72..].iter().all(|p| p[0] > 0.95), "row {y}: {line:?}");
        }
    }
}
