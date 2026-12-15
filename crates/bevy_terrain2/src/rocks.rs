//! Rocks: boulders made by noise, for the ground to have stones on it.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

use crate::noise::fractal;

/// A boulder about `radius` across each way and flatter than it is wide,
/// lumpy by `seed`. Its origin is where it meets the ground: a third of it
/// is under. `rings` is how finely it is made (8 is plain, 20 fine).
pub fn boulder(radius: f32, seed: u32, rings: u32) -> Mesh {
    let rings = rings.max(4);
    let sides = rings * 2;
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    for ring in 0..=rings {
        let polar = core::f32::consts::PI * ring as f32 / rings as f32;
        for side in 0..=sides {
            let around = core::f32::consts::TAU * (side % sides) as f32 / sides as f32;
            let out = Vec3::new(
                polar.sin() * around.cos(),
                polar.cos(),
                polar.sin() * around.sin(),
            );
            // Lumps of three sizes, read on the sphere so its seam is not
            // seen.
            let lump = 1.0
                + 0.22 * fractal(out.xz() * 1.3 + out.y * 0.7, 1.0, 3, 0.5, seed)
                + 0.12
                    * fractal(
                        Vec2::new(out.x + out.y, out.z) * 3.1,
                        1.0,
                        2,
                        0.5,
                        seed ^ 0x55,
                    );
            let flat = Vec3::new(1.0, 0.62, 0.85);
            let position = out * lump * flat * radius - Vec3::Y * radius * 0.2;
            positions.push(position.to_array());
            uvs.push([
                side as f32 / sides as f32 * 3.0,
                ring as f32 / rings as f32 * 1.5,
            ]);
        }
    }
    let wide = sides + 1;
    let mut indices = Vec::new();
    for ring in 0..rings {
        for side in 0..sides {
            let a = ring * wide + side;
            let (b, c, d) = (a + 1, a + wide, a + wide + 1);
            indices.extend([a, b, d, a, d, c]);
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices));
    mesh.compute_smooth_normals();
    if let Err(error) = mesh.generate_tangents() {
        warn!("terrain: a boulder has no tangents: {error}");
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boulder_is_about_its_size_and_partly_under_the_ground() {
        let mesh = boulder(1.0, 3, 12);
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!();
        };
        let low = positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let high = positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        let wide = positions.iter().map(|p| p[0].abs()).fold(0.0, f32::max);
        assert!(low < -0.4 && high > 0.2 && high < 0.8, "{low} {high}");
        assert!(wide > 0.7 && wide < 1.4, "{wide}");
        assert!(mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
        assert_ne!(
            boulder(1.0, 4, 12)
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .len(),
            0
        );
    }
}
