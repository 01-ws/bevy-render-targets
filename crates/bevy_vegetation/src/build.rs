//! A plant's meshes at each level of detail.
//!
//! The bark is tubes round the skeleton's branches; the leaves are flat
//! cards. A coarser level has fewer sides to a tube, leaves out the thinner
//! branches, keeps fewer leaves and draws each larger (tree.rs's `keep`).
//!
//! Every vertex carries what the wind does to it in its colour (sway.wesl):
//! red, how much it sways (nothing at the foot of a trunk, most at the tip
//! of a thin branch); green, where in its sway it is, the same along a
//! branch; blue, how much it flutters (a leaf's tip).

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

use crate::{
    atlas::{Card, Tip},
    tree::{Plant, children_of},
};

/// How many levels of detail a plant has.
pub const LEVELS: usize = 4;
/// Sides to a tube, at each level.
const SIDES: [u32; LEVELS] = [8, 6, 4, 3];
/// The thinnest branch drawn at each level, in metres of radius.
const THINNEST: [f32; LEVELS] = [0.006, 0.02, 0.05, 0.12];
/// How much larger a leaf is drawn at each level: as much larger as covers
/// what the leaves it stands for covered (tree.rs's `keep` keeps a half, a
/// fifth and a fifteenth).
const ENLARGED: [f32; LEVELS] = [1.0, 1.45, 2.3, 3.9];

/// What a mesh is being made of.
#[derive(Default)]
struct Parts {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colours: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Parts {
    fn mesh(self) -> Option<Mesh> {
        if self.indices.is_empty() {
            return None;
        }
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colours)
        .with_inserted_indices(Indices::U32(self.indices));
        if let Err(error) = mesh.generate_tangents() {
            warn!("vegetation: a mesh has no tangents: {error}");
        }
        Some(mesh)
    }

    fn triangles(&self) -> u32 {
        (self.indices.len() / 3) as u32
    }
}

/// A plant's meshes at one level: its bark and its leaves, and how many
/// triangles they are.
pub struct LevelMeshes {
    pub bark: Option<Mesh>,
    pub leaves: Option<Mesh>,
    pub triangles: u32,
}

/// How a plant's leaves show their atlas.
pub struct CardsOf<'a> {
    pub cards: &'a [Card],
    pub tip: Tip,
    /// The atlas's size in texels, for the cards' shapes.
    pub size: UVec2,
}

/// A frame square to `along`, turned as little as can be from `previous`.
fn carried(previous: Vec3, along: Vec3) -> Vec3 {
    let side = previous - along * previous.dot(along);
    side.try_normalize()
        .unwrap_or_else(|| along.any_orthonormal_vector())
}

fn sway_of(plant: &Plant, at: Vec3, radius: f32) -> f32 {
    let root = plant
        .nodes
        .first()
        .map_or(0.1, |node| node.radius.max(0.01));
    let up = (at.y / plant.height.max(0.1)).clamp(0.0, 1.0);
    (up * up * 0.25 + (1.0 - radius / root).clamp(0.0, 1.0).powi(2) * 0.75).clamp(0.0, 1.0)
}

/// `plant`'s meshes at `level`, its bark repeating every `bark_tile`
/// metres.
pub fn level(plant: &Plant, level: usize, bark_tile: f32, cards: &CardsOf) -> LevelMeshes {
    let level = level.min(LEVELS - 1);
    let mut bark = Parts::default();
    let children = children_of(plant);
    let sides = SIDES[level];
    let thinnest = THINNEST[level];
    let tile = bark_tile.max(0.05);

    // Each chain: a node, and on from it through the thickest of each
    // node's children. The others start chains of their own, at the node
    // they grew from.
    let mut starts = vec![0usize];
    for list in &children {
        starts.extend(list.iter().skip(1));
    }
    for start in starts {
        let mut chain = Vec::new();
        if let Some(parent) = plant.nodes[start].parent {
            chain.push((plant.nodes[parent].at, plant.nodes[start].radius));
        }
        let mut at = Some(start);
        while let Some(index) = at {
            let node = &plant.nodes[index];
            if node.radius < thinnest && index != 0 {
                break;
            }
            chain.push((node.at, node.radius));
            at = children[index].first().copied();
        }
        if chain.len() < 2 {
            continue;
        }
        let phase = plant.nodes[start].phase;
        let around = ((core::f32::consts::TAU * chain[0].1 / tile).round()).max(1.0);
        let first = bark.positions.len() as u32;
        let mut side_axis = (chain[1].0 - chain[0].0)
            .normalize()
            .any_orthonormal_vector();
        let mut length = 0.0;
        for (ring, &(point, radius)) in chain.iter().enumerate() {
            let along = if ring + 1 < chain.len() {
                (chain[ring + 1].0 - point).normalize()
            } else {
                (point - chain[ring - 1].0).normalize()
            };
            if ring > 0 {
                length += point.distance(chain[ring - 1].0);
            }
            side_axis = carried(side_axis, along);
            let other = along.cross(side_axis);
            let sway = sway_of(plant, point, radius);
            for side in 0..=sides {
                let angle = core::f32::consts::TAU * side as f32 / sides as f32;
                let out = side_axis * angle.cos() + other * angle.sin();
                bark.positions.push((point + out * radius).to_array());
                bark.normals.push(out.to_array());
                bark.uvs
                    .push([around * side as f32 / sides as f32, length / tile]);
                bark.colours.push([sway, phase, 0.0, 1.0]);
            }
        }
        let wide = sides + 1;
        for ring in 0..chain.len() as u32 - 1 {
            for side in 0..sides {
                let a = first + ring * wide + side;
                let (b, c, d) = (a + 1, a + wide, a + wide + 1);
                indices_quad(&mut bark.indices, a, b, c, d);
            }
        }
    }

    let mut leaves = Parts::default();
    let enlarged = ENLARGED[level];
    for leaf in plant
        .leaves
        .iter()
        .filter(|leaf| leaf.keep as usize >= level)
    {
        let Some(card) = cards.cards.get(leaf.card) else {
            continue;
        };
        let length = leaf.length * enlarged;
        let width = length / card.length_over_width(cards.size, cards.tip).max(0.15);
        let side = leaf.facing.cross(leaf.direction).normalize();
        let first = leaves.positions.len() as u32;
        // The stem end moves less than the tip in a wind.
        let base_sway = leaf.sway;
        for (along, across) in [(0.0, -0.5), (0.0, 0.5), (1.0, -0.5), (1.0, 0.5)] {
            let point = leaf.stem + leaf.direction * length * along + side * width * across;
            leaves.positions.push(point.to_array());
            leaves.normals.push(leaf.shading.to_array());
            leaves
                .uvs
                .push(card.uv(cards.tip, across, along).to_array());
            leaves
                .colours
                .push([(base_sway + along * 0.15).min(1.0), leaf.phase, along, 1.0]);
        }
        indices_quad(&mut leaves.indices, first, first + 1, first + 2, first + 3);
    }
    let triangles = bark.triangles() + leaves.triangles();
    LevelMeshes {
        bark: bark.mesh(),
        leaves: leaves.mesh(),
        triangles,
    }
}

/// Two triangles of the quad a (start, left), b (start, right), c (end,
/// left), d (end, right), wound as Bevy draws front faces.
fn indices_quad(indices: &mut Vec<u32>, a: u32, b: u32, c: u32, d: u32) {
    indices.extend([a, b, d, a, d, c]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Shape, conifer};

    #[test]
    fn coarser_levels_have_fewer_triangles_and_wind_in_their_colours() {
        let plant = conifer(&Shape::default(), 2, 5);
        let cards = [
            Card {
                min: Vec2::new(0.0, 0.0),
                max: Vec2::new(1.0, 0.3),
            },
            Card {
                min: Vec2::new(0.0, 0.4),
                max: Vec2::new(1.0, 0.7),
            },
        ];
        let of = CardsOf {
            cards: &cards,
            tip: Tip::Right,
            size: UVec2::splat(1024),
        };
        let mut before = u32::MAX;
        for index in 0..LEVELS {
            let made = level(&plant, index, 1.2, &of);
            assert!(made.triangles < before, "level {index}: {}", made.triangles);
            before = made.triangles;
            assert!(made.bark.is_some() && made.leaves.is_some());
        }
        let finest = level(&plant, 0, 1.2, &of);
        let Some(bevy::mesh::VertexAttributeValues::Float32x4(colours)) = finest
            .bark
            .as_ref()
            .unwrap()
            .attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("no colours");
        };
        // The trunk's foot does not sway; the branches' tips do.
        assert!(colours[0][0] < 0.05);
        assert!(colours.iter().any(|colour| colour[0] > 0.6));
        assert!(
            finest.triangles > 3000 && before < finest.triangles / 5,
            "{} {before}",
            finest.triangles
        );
    }
}
