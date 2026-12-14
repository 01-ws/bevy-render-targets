//! Grass: tufts of blades.
//!
//! A tuft is a dozen blades or so from one spot, each a strip of three
//! pieces that leans out and bends further towards its tip, showing a blade
//! of the atlas. A coarser level has half the blades, each wider.
//!
//! A blade is lit as the ground under it is, nearly: its normal is mostly
//! up. Grass lit blade by blade is a field of stripes.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

use crate::{
    atlas::{Card, Tip},
    build::LevelMeshes,
    tree::Random,
};

/// Blades of a tuft at each level.
const BLADES: [usize; 4] = [24, 12, 6, 3];

/// A tuft's mesh at `level`: blades about `height` metres tall from within
/// `spread` metres of its middle.
pub fn tuft(
    height: f32,
    spread: f32,
    cards: &[Card],
    tip: Tip,
    size: UVec2,
    level: usize,
    seed: u32,
) -> LevelMeshes {
    let level = level.min(BLADES.len() - 1);
    let mut random = Random::new(seed);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut colours = Vec::new();
    let mut indices = Vec::new();
    let count = BLADES[level];
    let widen = (BLADES[0] as f32 / count as f32).sqrt();
    for _ in 0..count {
        let card = cards[((random.next() * cards.len() as f32) as usize).min(cards.len() - 1)];
        let tall = height * random.between(0.6, 1.15);
        let wide = (tall / card.length_over_width(size, tip).max(4.0)) * 1.6 * widen;
        let angle = random.next() * core::f32::consts::TAU;
        let out = Vec3::new(angle.cos(), 0.0, angle.sin());
        let foot = out * spread * random.next().sqrt();
        let lean = random.between(0.15, 0.55);
        let across = Vec3::new(-out.z, 0.0, out.x);
        let phase = random.next();
        let first = positions.len() as u32;
        const PIECES: usize = 3;
        for step in 0..=PIECES {
            let along = step as f32 / PIECES as f32;
            // Leaning more the higher up it is.
            let bend = lean * along * along;
            let point = foot + Vec3::Y * tall * along * (1.0 - bend * 0.35) + out * tall * bend;
            let half = wide * 0.5 * (1.0 - along * 0.6);
            for side in [-0.5f32, 0.5] {
                positions.push((point + across * half * side * 2.0).to_array());
                normals.push((Vec3::Y * 0.85 + out * 0.15).normalize().to_array());
                uvs.push(card.uv(tip, side, along).to_array());
                colours.push([along * along, phase, along, 1.0]);
            }
        }
        for step in 0..PIECES as u32 {
            let a = first + step * 2;
            indices.extend([a, a + 1, a + 3, a, a + 3, a + 2]);
        }
    }
    let triangles = (indices.len() / 3) as u32;
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colours)
    .with_inserted_indices(Indices::U32(indices));
    if let Err(error) = mesh.generate_tangents() {
        warn!("vegetation: a tuft has no tangents: {error}");
    }
    LevelMeshes {
        bark: None,
        leaves: Some(mesh),
        triangles,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tuft_has_fewer_blades_at_each_level() {
        let cards = [Card {
            min: Vec2::new(0.1, 0.0),
            max: Vec2::new(0.15, 1.0),
        }];
        let mut before = u32::MAX;
        for level in 0..4 {
            let made = tuft(0.5, 0.15, &cards, Tip::Up, UVec2::splat(1024), level, 3);
            assert!(made.triangles < before);
            before = made.triangles;
        }
        let made = tuft(0.5, 0.15, &cards, Tip::Up, UVec2::splat(1024), 0, 3);
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) = made
            .leaves
            .as_ref()
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!();
        };
        let top = positions.iter().map(|p| p[1]).fold(0.0, f32::max);
        assert!(top > 0.3 && top < 0.6, "{top}");
        assert!(positions.iter().all(|p| p[1] >= 0.0));
    }
}
