//! What the GPU memory goes to, by kind: the images (every texture an
//! `Image` asset made: a scene's, the menu's, the sky's), the meshes, and the
//! rest (render targets, shadow maps, the probe, Solari's scene, the
//! driver's own), which is what the driver reports less the first two.
//!
//! The render world adds up its images and meshes when it reads the budget
//! ([`super::poll`]), from their descriptors: the bytes they need, not what
//! the driver's allocator rounded them up to. It is the measure the memory
//! work is checked against (docs/gpu-memory.md): which kind a change saves,
//! and what stays behind when a scene is left.

use bevy::mesh::VertexBufferLayout;
use bevy::prelude::Resource;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{IndexFormat, TextureAspect, TextureDimension, TextureFormat};
use bevy::render::texture::GpuImage;

/// The images and meshes on the GPU, in bytes, as the render world last
/// added them up.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuMemoryUse {
    pub images: u64,
    pub image_count: u32,
    /// The meshes' own data: their vertices and indices.
    pub meshes: u64,
    pub mesh_count: u32,
    /// The meshes' vertices, all of them: what welding (`crate::weld`) is
    /// seen to take off on the GPU.
    pub mesh_vertices: u64,
    /// The buffers Bevy's mesh allocator holds the meshes in (its slabs),
    /// all of them: what is in use and what is not. A slab grows as meshes
    /// come, shrinks again once most of it is freed (CHALLENGES.md P27) and is
    /// let go when nothing is left in it, so this is at least `meshes`, and
    /// what it is more is room held for what may come.
    pub mesh_buffers: u64,
    pub mesh_slabs: u32,
}

impl GpuMemoryUse {
    pub(super) fn of(
        images: &RenderAssets<GpuImage>,
        meshes: &RenderAssets<RenderMesh>,
        allocator: Option<&MeshAllocator>,
    ) -> Self {
        let mut usage = Self::default();
        if let Some(allocator) = allocator {
            usage.mesh_buffers = allocator.slabs_size();
            usage.mesh_slabs = allocator.slab_count() as u32;
        }
        for (_, image) in images.iter() {
            let descriptor = &image.texture_descriptor;
            usage.images += texture_bytes(
                descriptor.format,
                descriptor.dimension,
                descriptor.size.width,
                descriptor.size.height,
                descriptor.size.depth_or_array_layers,
                descriptor.mip_level_count,
                descriptor.sample_count,
            );
            usage.image_count += 1;
        }
        for (_, mesh) in meshes.iter() {
            usage.meshes += mesh_bytes(mesh.vertex_count, mesh.layout.0.layout(), &mesh.buffer_info);
            usage.mesh_count += 1;
            usage.mesh_vertices += mesh.vertex_count as u64;
        }
        usage
    }
}

/// The bytes a texture of this shape holds, every level and layer.
pub fn texture_bytes(
    format: TextureFormat,
    dimension: TextureDimension,
    width: u32,
    height: u32,
    depth_or_layers: u32,
    levels: u32,
    samples: u32,
) -> u64 {
    let (block_width, block_height) = format.block_dimensions();
    let block = format
        .block_copy_size(None)
        .or_else(|| format.block_copy_size(Some(TextureAspect::DepthOnly)))
        .unwrap_or(4) as u64;
    let mut bytes = 0;
    for level in 0..levels.max(1) {
        let w = (width >> level).max(1);
        let h = (height >> level).max(1);
        // A 3D texture's depth halves with its levels; an array's layers do not.
        let d = match dimension {
            TextureDimension::D3 => (depth_or_layers >> level).max(1),
            _ => depth_or_layers.max(1),
        };
        let across = w.div_ceil(block_width) as u64;
        let down = h.div_ceil(block_height) as u64;
        bytes += across * down * d as u64 * block;
    }
    bytes * samples.max(1) as u64
}

fn mesh_bytes(vertices: u32, layout: &VertexBufferLayout, info: &RenderMeshBufferInfo) -> u64 {
    let vertex = vertices as u64 * layout.array_stride;
    let index = match info {
        RenderMeshBufferInfo::Indexed { count, index_format } => {
            *count as u64
                * match index_format {
                    IndexFormat::Uint16 => 2,
                    IndexFormat::Uint32 => 4,
                }
        }
        RenderMeshBufferInfo::NonIndexed => 0,
    };
    vertex + index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_chain_is_a_third_more_than_its_top_level() {
        let top = texture_bytes(TextureFormat::Rgba8UnormSrgb, TextureDimension::D2, 1024, 1024, 1, 1, 1);
        let chain = texture_bytes(TextureFormat::Rgba8UnormSrgb, TextureDimension::D2, 1024, 1024, 1, 11, 1);
        assert_eq!(top, 4 << 20);
        // 1024² down to 1²: 4 × (4^11 − 1) / 3 bytes, 4/3 of the top less a little.
        assert_eq!(chain, 4 * ((1u64 << 22) - 1) / 3);
    }

    #[test]
    fn block_compressed_and_two_channel_textures_take_their_own_size() {
        let bc7 = texture_bytes(TextureFormat::Bc7RgbaUnormSrgb, TextureDimension::D2, 1024, 1024, 1, 1, 1);
        assert_eq!(bc7, 1 << 20);
        let rg8 = texture_bytes(TextureFormat::Rg8Unorm, TextureDimension::D2, 1024, 1024, 1, 1, 1);
        assert_eq!(rg8, 2 << 20);
        let array = texture_bytes(TextureFormat::Rgba8Unorm, TextureDimension::D2, 512, 512, 6, 2, 1);
        assert_eq!(array, 6 * ((1 << 20) + (256 << 10)));
    }
}
