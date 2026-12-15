//! Detail: a second normal map, laid over the surface from the world.
//!
//! A rock thirty metres across, or a house's wall, has one texture over it
//! all: at arm's length a texel is a hand's width, and the surface is
//! smooth where it should be rough. Engines lay a small normal map over
//! such surfaces, repeated every few metres in world space and seen from
//! three sides (a "world-aligned" or triplanar texture), and blend it into
//! the surface's own normals. Unreal's rock and building materials do,
//! with `WorldAlignedTexture` and `BlendAngleCorrectedNormals`.
//!
//! [`DetailNormal`] does that: its texture is read on the three planes of
//! the world, at [`DetailNormal::metres`] a repeat, each weighted by how
//! much the surface faces it, and blended into the material's normal
//! (after its own normal map), in the main pass and the normal prepass
//! alike. It does not need the mesh's texture coordinates or tangents.

use bevy::{
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
};

/// On an entity with a `StandardMaterial` (with or without [`Textured`]):
/// a normal map laid over its surface from the world.
///
/// [`Textured`]: crate::Textured
#[derive(Component, Clone, Debug, PartialEq)]
pub struct DetailNormal {
    /// A tangent-space normal map that repeats. Load it as linear data
    /// ([`DetailNormal::sampler`] says how it is best read).
    pub texture: Handle<Image>,
    /// The metres of one repeat in the world.
    pub metres: f32,
    /// How strongly it tilts the surface's normal: 1 as the map is, 0 not
    /// at all, over 1 more than the map.
    pub strength: f32,
    /// The map's green channel points down (DirectX, as Unreal's and most
    /// game engines' normal maps), not up (OpenGL, as glTF's).
    pub green_down: bool,
}

impl DetailNormal {
    /// What the shader is given: x the repeats a metre (0 is none), y the
    /// strength, z 1 if green is down.
    pub(crate) fn uniform(detail: Option<&Self>) -> Vec4 {
        match detail {
            Some(detail) if detail.metres > 0.0 && detail.strength > 0.0 => Vec4::new(
                1.0 / detail.metres,
                detail.strength,
                if detail.green_down { 1.0 } else { 0.0 },
                0.0,
            ),
            _ => Vec4::ZERO,
        }
    }

    /// What tells one detail from another, with its texture.
    pub(crate) fn key(detail: Option<&Self>) -> Option<(AssetId<Image>, [u32; 3])> {
        detail.map(|detail| {
            let uniform = Self::uniform(Some(detail));
            (
                detail.texture.id(),
                [uniform.x.to_bits(), uniform.y.to_bits(), uniform.z.to_bits()],
            )
        })
    }

    /// The sampler a detail map wants: it repeats, with every level blended
    /// and 16 times anisotropic, as surfaces are often seen at a low angle.
    pub fn sampler() -> ImageSampler {
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            address_mode_w: ImageAddressMode::Repeat,
            mipmap_filter: ImageFilterMode::Linear,
            anisotropy_clamp: 16,
            ..ImageSamplerDescriptor::linear()
        })
    }
}
