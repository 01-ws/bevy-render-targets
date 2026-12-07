//! # bevy_cortao
//!
//! A cross-platform, GPU-agnostic implementation of
//! **[CORTAO](https://github.com/theagentd/CORTAO)** (Circular Occluder
//! Ray-Traced Ambient Occlusion) for Bevy.
//!
//! CORTAO is a physically based screen-space ambient occlusion technique that
//! replaces horizon-based hemisphere slices with a screen-space proxy made of
//! circular occluders. It traces a small, fixed set of rays against those
//! occluders, producing both occlusion and bent normals.
//!
//! ## How it maps onto Bevy
//!
//! The reference implementation consists of three compute passes:
//!
//! 1. **Prepass**: linearizes depth and packs a low-precision normal into the
//!    low bits of a 32-bit value. The result is stored in a mip chain.
//! 2. **Main pass**: builds circular occluders from the packed buffer and
//!    ray-traces them, writing occlusion + bent normal.
//! 3. **Filter pass**: a sparse, depth/normal-aware bilateral prefilter that
//!    makes the result friendlier to a later temporal filter.
//!
//! This crate ports all three passes to WGSL so they run through Bevy's wgpu
//! renderer on Vulkan, DX12, Metal, and WebGPU. No compute-specific extensions,
//! HLSL `Gather` on integer textures, or 16-bit arithmetic are required.
//!
//! ## Usage
//!
//! ```rust,no_run
//! use bevy::prelude::*;
//! use bevy_cortao::{Cortao, CortaoPlugin};
//!
//! App::new()
//!     .add_plugins(DefaultPlugins)
//!     .add_plugins(CortaoPlugin)
//!     .add_systems(Startup, |mut commands: Commands| {
//!         commands.spawn((
//!             Camera3d::default(),
//!             Transform::from_xyz(0.0, 2.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
//!             Cortao::default(),
//!             Msaa::Off,
//!         ));
//!     })
//!     .run();
//! ```
//!
//! The plugin requires the camera's depth and normal prepasses (the `Cortao`
//! component requires them automatically) and non-multisampled rendering
//! (`Msaa::Off`).
//!
//! ## Output
//!
//! The filtered result is a viewport-sized `R32Uint` texture. Each texel is
//! packed with `pack4x8snorm` in the order `(occlusion, bent_normal.x,
//! bent_normal.y, bent_normal.z)`. Occlusion is in `[0, 1]`; bent normals are
//! in view space.
//!
//! For direct use in a game, the crate's optional composite pass multiplies the
//! camera color by the AO factor. If your renderer applies AO only to ambient
//! light, query [`CortaoViewResources`] from a render-world system and read
//! [`CortaoViewResources::filtered_output`] instead.

mod cortao;
mod lut;

pub use cortao::*;

/// Common CORTAO types, for `use bevy_cortao::prelude::*;`.
pub mod prelude {
    pub use crate::{Cortao, CortaoDisplay, CortaoPlugin};
}
