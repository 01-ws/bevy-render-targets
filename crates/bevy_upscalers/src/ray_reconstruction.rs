//! Ray reconstruction: a denoiser for raytraced lighting that upscales on the way. DLSS Ray
//! Reconstruction on NVIDIA RTX GPUs, the MetalFX denoised scaler on Apple silicon.
//!
//! It takes the place of the vendor's upscaler on a camera, and reads what that reads plus guide
//! buffers which describe the surface behind every pixel. This crate does not know the renderer's
//! G-buffer: whoever does fills [`RayReconstructionGuides`] for the view, every frame, before
//! [`FrameGenSystems::Upscale`](crate::FrameGenSystems::Upscale).

use bevy::prelude::*;
use bevy::render::extract_component::ExtractComponent;

/// On a camera with [`Upscaling`](crate::Upscaling) whose technique is DLSS: DLSS Ray
/// Reconstruction instead of Super Resolution. Where it is MetalFX: the MetalFX denoised scaler
/// instead of the temporal scaler.
///
/// The camera's picture has to be lit by ray tracing without a denoiser of its own (noise is what
/// it is trained on), and the view needs [`RayReconstructionGuides`] in the render world. Where
/// it does not run ([`FrameGenSupport::dlss_ray_reconstruction`]
/// (crate::FrameGenSupport::dlss_ray_reconstruction),
/// [`FrameGenSupport::metalfx_denoiser`](crate::FrameGenSupport::metalfx_denoiser)), nothing
/// stands in for it: the camera
/// renders at full resolution, without an upscaler.
///
/// It can be extracted (`ExtractComponentPlugin::<RayReconstruction>`), so that whoever fills the
/// guide buffers finds the views that want them.
#[derive(Component, ExtractComponent, Reflect, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[extract_app(bevy::render::RenderApp)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct RayReconstruction;

/// The guide buffers of a view, in the render world: what DLSS Ray Reconstruction reads besides
/// colour, depth and motion vectors. One texel per pixel of the resolution the view is rendered
/// at, which is `MainPassResolutionOverride` where the view has one.
///
/// Make them with [`Self::new`], fill them every frame before
/// [`FrameGenSystems::Upscale`](crate::FrameGenSystems::Upscale).
#[derive(Component, Clone, Debug)]
pub struct RayReconstructionGuides {
    /// The resolution they were made for. Ray Reconstruction waits while it is not the view's.
    pub size: UVec2,
    /// Diffuse albedo: the base colour of what is not metal. [`Self::ALBEDO_FORMAT`].
    pub diffuse_albedo: wgpu::Texture,
    /// Specular albedo: what the surface reflects towards the camera, integrated over the
    /// hemisphere (the environment BRDF). [`Self::ALBEDO_FORMAT`].
    pub specular_albedo: wgpu::Texture,
    /// The world-space normal in `xyz` and the perceptual roughness in `w`.
    /// [`Self::NORMAL_ROUGHNESS_FORMAT`].
    pub normal_roughness: wgpu::Texture,
    /// The perceptual roughness once more, by itself: MetalFX reads it from a texture of its
    /// own. [`Self::ROUGHNESS_FORMAT`].
    pub roughness: wgpu::Texture,
}

impl RayReconstructionGuides {
    /// The format of both albedo guides.
    pub const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    /// The format of the normal and roughness guide.
    pub const NORMAL_ROUGHNESS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    /// The format of the roughness guide.
    pub const ROUGHNESS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

    /// Textures of `size` that compute shaders write and DLSS reads.
    pub fn new(device: &wgpu::Device, size: UVec2) -> Self {
        let texture = |label, format| {
            crate::textures::storage_texture(device, label, size.to_array(), format)
        };
        Self {
            size,
            diffuse_albedo: texture("rr_diffuse_albedo", Self::ALBEDO_FORMAT),
            specular_albedo: texture("rr_specular_albedo", Self::ALBEDO_FORMAT),
            normal_roughness: texture("rr_normal_roughness", Self::NORMAL_ROUGHNESS_FORMAT),
            roughness: texture("rr_roughness", Self::ROUGHNESS_FORMAT),
        }
    }
}
