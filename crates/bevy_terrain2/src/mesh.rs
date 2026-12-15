//! The ground's meshes: square chunks, each at a few levels of detail.
//!
//! A chunk at level 0 has a vertex at every point of the heightfield; each
//! next level has one at every second point of the one before. A chunk is
//! drawn at the coarsest level whose cells are no larger on screen than the
//! terrain's detail says ([`TerrainDetail`](crate::TerrainDetail)). Where a
//! chunk meets a neighbour of another level, their edges do not quite meet:
//! a skirt hangs from every edge, down past the gap, so that no light shows
//! through it.
//!
//! Every level takes its normals from the heightfield at its finest, so the
//! ground's light does not change as a chunk changes level.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

use crate::shape::Heightfield;

/// How many levels of detail a chunk has.
pub const LEVELS: usize = 4;

/// A chunk's corner and its size, in points of the heightfield.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkPlace {
    pub first: UVec2,
    /// Cells along X and Z at level 0.
    pub cells: UVec2,
}

/// The chunks that cover a heightfield, `cells` cells a side (fewer at the
/// far edges).
pub fn chunks(field: &Heightfield, cells: u32) -> Vec<ChunkPlace> {
    let total = field.size - UVec2::ONE;
    let mut out = Vec::new();
    let mut z = 0;
    while z < total.y {
        let mut x = 0;
        while x < total.x {
            out.push(ChunkPlace {
                first: UVec2::new(x, z),
                cells: UVec2::new(cells.min(total.x - x), cells.min(total.y - z)),
            });
            x += cells;
        }
        z += cells;
    }
    out
}

/// A chunk's mesh at `level`: its position is relative to the terrain, its
/// texture coordinates are the terrain's X and Z in metres, and it has
/// tangents for the layers' normal maps.
pub fn chunk_mesh(field: &Heightfield, place: ChunkPlace, level: usize) -> Mesh {
    let step = 1u32 << level;
    // The points along each side: every `step`th, and the last.
    let along = |first: u32, cells: u32| -> Vec<u32> {
        let mut points: Vec<u32> = (0..=cells)
            .step_by(step as usize)
            .map(|offset| first + offset)
            .collect();
        if *points.last().unwrap() != first + cells {
            points.push(first + cells);
        }
        points
    };
    let xs = along(place.first.x, place.cells.x);
    let zs = along(place.first.y, place.cells.y);
    let (wide, long) = (xs.len() as u32, zs.len() as u32);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let point = |x: u32, z: u32| -> (Vec3, Vec3) {
        let at = field.origin + Vec2::new(x as f32, z as f32) * field.spacing;
        (
            Vec3::new(at.x, field.height(x as i32, z as i32), at.y),
            field.normal(x as i32, z as i32),
        )
    };
    for &z in &zs {
        for &x in &xs {
            let (position, normal) = point(x, z);
            positions.push(position.to_array());
            normals.push(normal.to_array());
            uvs.push([position.x, position.z]);
        }
    }
    let mut indices = Vec::new();
    for row in 0..long - 1 {
        for column in 0..wide - 1 {
            let near = row * wide + column;
            let far = near + wide;
            indices.extend([near, far, far + 1, near, far + 1, near + 1]);
        }
    }

    // The skirt: each edge's points again, lower, joined to the edge from
    // both sides.
    let depth = field.spacing * step as f32 * 2.0 + 0.5;
    let mut edge: Vec<u32> = (0..wide).collect();
    edge.extend((1..long).map(|row| row * wide + wide - 1));
    edge.extend((0..wide - 1).rev().map(|column| (long - 1) * wide + column));
    edge.extend((1..long - 1).rev().map(|row| row * wide));
    let first_low = positions.len() as u32;
    for &index in &edge {
        let [x, y, z] = positions[index as usize];
        positions.push([x, y - depth, z]);
        normals.push(normals[index as usize]);
        uvs.push(uvs[index as usize]);
    }
    let count = edge.len() as u32;
    for index in 0..count {
        let next = (index + 1) % count;
        let (top, top_next) = (edge[index as usize], edge[next as usize]);
        let (low, low_next) = (first_low + index, first_low + next);
        indices.extend([top, low, low_next, top, low_next, top_next]);
        indices.extend([top, low_next, low, top, top_next, low_next]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices));
    if let Err(error) = mesh.generate_tangents() {
        warn!("terrain: a chunk has no tangents: {error}");
    }
    mesh
}

/// A chunk's middle and the radius of a sphere round it, relative to the
/// terrain.
pub fn chunk_bounds(field: &Heightfield, place: ChunkPlace) -> (Vec3, f32) {
    let mut low = Vec3::splat(f32::MAX);
    let mut high = Vec3::splat(f32::MIN);
    for z in place.first.y..=place.first.y + place.cells.y {
        for x in place.first.x..=place.first.x + place.cells.x {
            let at = field.origin + Vec2::new(x as f32, z as f32) * field.spacing;
            let position = Vec3::new(at.x, field.height(x as i32, z as i32), at.y);
            low = low.min(position);
            high = high.max(position);
        }
    }
    ((low + high) * 0.5, (high - low).length() * 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::TerrainShape;

    fn field() -> Heightfield {
        Heightfield::of(&TerrainShape {
            size: Vec2::new(40.0, 30.0),
            spacing: 0.5,
            ..default()
        })
    }

    #[test]
    fn the_chunks_cover_the_field_once() {
        let field = field();
        let all = chunks(&field, 32);
        // 80 by 60 cells: three chunks across and two along, the last of
        // each shorter.
        assert_eq!(all.len(), 6);
        let cells: u32 = all.iter().map(|chunk| chunk.cells.x * chunk.cells.y).sum();
        assert_eq!(cells, 80 * 60);
        assert_eq!(all[2].cells, UVec2::new(16, 32));
    }

    #[test]
    fn each_level_has_a_quarter_of_the_triangles_and_the_same_corners() {
        let field = field();
        let place = chunks(&field, 32)[0];
        let mut before = usize::MAX;
        for level in 0..LEVELS {
            let mesh = chunk_mesh(&field, place, level);
            let top = (32 >> level) * (32 >> level) * 2;
            let triangles = mesh.indices().unwrap().len() / 3;
            // The top, and the skirt's two sides on each edge.
            let edge = 4 * (32 >> level);
            assert_eq!(triangles, top + edge * 4, "level {level}");
            assert!(triangles < before);
            before = triangles;
            assert!(mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!();
            };
            // Its first corner is the field's first point, at every level.
            assert_eq!(positions[0][0], field.origin.x);
            assert_eq!(positions[0][1], field.height(0, 0));
        }
        let (middle, radius) = chunk_bounds(&field, place);
        assert!(radius > 11.0 && middle.x < 0.0);
    }
}
