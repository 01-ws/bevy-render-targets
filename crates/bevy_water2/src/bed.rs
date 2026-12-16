//! The ground under the water: how high it is, cell by cell.
//!
//! With [`Water::shore`](crate::Water::shore) the plugin looks straight down
//! on everything under a sheet and keeps the height of the ground in a
//! [`Bed`]. The waves read it (they ease where the water is shallow), the
//! shader reads it (foam washes the shore), and so does water that fills a
//! space ([`fill`](crate::fill)): it runs over this ground.
//!
//! The bed is the highest surface that the water can cover: anything higher
//! over the level than [`Bed::lip`] is taken to stand over the water (a
//! jetty's deck, a bridge), and the ground under it is the bed. Where there
//! is nothing but such a thing, the bed is its height, and dry. Where there
//! is nothing at all, the water is deep.
//!
//! The survey reads the scene's meshes on the CPU, so the game and the
//! shader have the same numbers. It is made again when meshes come or go.
//! What moves on the water is left out: anything with
//! [`Floats`](crate::Floats) or [`NotBed`], and what hangs under it.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use crate::{Built, Fills, Floats, Water, WaterMaterial};

/// The most cells a bed has along a side.
const MOST_CELLS: f32 = 1024.0;
/// The smallest cell, in metres.
const SMALLEST_CELL: f32 = 0.05;
/// How high "no ground here" is kept: far under any water.
const NO_GROUND: f32 = -1.0e4;
/// The deepest the water is ever said to be, in metres.
pub const DEEP: f32 = 100.0;
/// Seconds without a new mesh before the ground is looked at again, and the
/// longest it waits while meshes keep coming.
const QUIET: f32 = 0.4;
const LONGEST_WAIT: f32 = 2.0;

/// On a [`Water`] whose [`Bed`] is given and not looked for: a game that
/// knows its ground (a heightfield) puts the bed there itself.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct BedGiven;

/// Keeps a mesh, and what hangs under it, out of the [`Bed`]: something that
/// moves, or that the water passes under.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct NotBed;

/// The height of the ground under a sheet of water, on a grid over the
/// sheet. On the [`Water`]'s entity once the plugin has looked.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Bed {
    /// The world X and Z of the grid's corner.
    pub origin: Vec2,
    /// The side of a cell, in metres.
    pub cell: f32,
    /// How many cells there are along X and along Z.
    pub size: UVec2,
    /// What stands higher than this over the sheet's level was taken to be
    /// over the water, not under it. In metres.
    pub lip: f32,
    /// The world height of the ground in each cell, row by row along Z.
    pub height: Vec<f32>,
}

impl Bed {
    /// The side of a cell for a sheet of `size`: as small as the most
    /// cells allow, and no smaller than 5 cm.
    pub fn cell_for(size: Vec2) -> f32 {
        (size.max_element() / MOST_CELLS).max(SMALLEST_CELL)
    }

    /// A bed over `size` metres about `centre`, in cells of `cell` metres,
    /// with nothing in it: deep water everywhere.
    pub fn empty(centre: Vec2, size: Vec2, lip: f32, cell: f32) -> Self {
        let cells = (size / cell).ceil().max(Vec2::ONE).as_uvec2();
        Self {
            origin: centre - size * 0.5,
            cell,
            size: cells,
            lip,
            height: vec![NO_GROUND; (cells.x * cells.y) as usize],
        }
    }

    fn cell_at(&self, x: i32, z: i32) -> f32 {
        let x = x.clamp(0, self.size.x as i32 - 1) as usize;
        let z = z.clamp(0, self.size.y as i32 - 1) as usize;
        self.height[z * self.size.x as usize + x]
    }

    /// The height of the ground under `at` (world X and Z), between the
    /// middles of the four cells about it. The shader reads the same four.
    pub fn height_at(&self, at: Vec2) -> f32 {
        let grid = (at - self.origin) / self.cell - 0.5;
        let low = grid.floor();
        let share = grid - low;
        let (x, z) = (low.x as i32, low.y as i32);
        let near = self.cell_at(x, z) + (self.cell_at(x + 1, z) - self.cell_at(x, z)) * share.x;
        let far = self.cell_at(x, z + 1)
            + (self.cell_at(x + 1, z + 1) - self.cell_at(x, z + 1)) * share.x;
        near + (far - near) * share.y
    }

    /// How deep water is at `at` when its surface is at `level`: under 0
    /// the ground is dry, and [`DEEP`] at most.
    pub fn depth_at(&self, at: Vec2, level: f32) -> f32 {
        (level - self.height_at(at)).min(DEEP)
    }

    /// Lays a triangle of the scene on the grid, seen from straight above.
    /// `ceiling` is the world height over which a surface stands over the
    /// water: `low` takes the highest surface under it and `high` the lowest
    /// over it.
    fn lay(&self, corners: [Vec3; 3], ceiling: f32, low: &mut [f32], high: &mut [f32]) {
        let grid = corners.map(|corner| (corner.xz() - self.origin) / self.cell - 0.5);
        let area = (grid[1] - grid[0]).perp_dot(grid[2] - grid[0]);
        // A wall has no ground under it.
        if area.abs() < 1e-6 {
            return;
        }
        let least = grid[0].min(grid[1]).min(grid[2]).ceil().max(Vec2::ZERO);
        let most = grid[0]
            .max(grid[1])
            .max(grid[2])
            .floor()
            .min(self.size.as_vec2() - 1.0);
        if least.x > most.x || least.y > most.y {
            return;
        }
        for z in least.y as usize..=most.y as usize {
            for x in least.x as usize..=most.x as usize {
                let at = Vec2::new(x as f32, z as f32);
                let one = (grid[1] - at).perp_dot(grid[2] - at) / area;
                let two = (grid[2] - at).perp_dot(grid[0] - at) / area;
                let three = 1.0 - one - two;
                if one < 0.0 || two < 0.0 || three < 0.0 {
                    continue;
                }
                let height = corners[0].y * one + corners[1].y * two + corners[2].y * three;
                let index = z * self.size.x as usize + x;
                if height <= ceiling {
                    low[index] = low[index].max(height);
                } else {
                    high[index] = high[index].min(height);
                }
            }
        }
    }

    /// Whether this is the grid a sheet of `size` about `centre` wants.
    fn fits(&self, centre: Vec2, size: Vec2, lip: f32, cell: f32) -> bool {
        let wanted = Self::empty(centre, size, lip, cell);
        self.size == wanted.size
            && self.cell == wanted.cell
            && self.lip == wanted.lip
            && self.origin.distance(wanted.origin) < 1e-3
    }

    /// The bed under a sheet whose level is `level`, from the scene's
    /// triangles in the world.
    pub fn of(
        centre: Vec2,
        size: Vec2,
        level: f32,
        lip: f32,
        cell: f32,
        triangles: impl IntoIterator<Item = [Vec3; 3]>,
    ) -> Self {
        let mut bed = Self::empty(centre, size, lip, cell);
        let mut low = vec![f32::MIN; bed.height.len()];
        let mut high = vec![f32::MAX; bed.height.len()];
        for corners in triangles {
            bed.lay(corners, level + lip, &mut low, &mut high);
        }
        for (index, height) in bed.height.iter_mut().enumerate() {
            *height = if low[index] > f32::MIN {
                low[index]
            } else if high[index] < f32::MAX {
                high[index]
            } else {
                NO_GROUND
            };
        }
        bed
    }

    /// The bed as a texture for the shader: one 32-bit float a cell, as the
    /// four bytes of an `Rgba8Unorm` texel (water.wesl puts it back
    /// together): a texture of that format may sit in Bevy's binding arrays
    /// on every backend.
    pub(crate) fn image(&self) -> Image {
        let mut image = Image::new(
            Extent3d {
                width: self.size.x,
                height: self.size.y,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            self.height
                .iter()
                .flat_map(|height| height.to_le_bytes())
                .collect(),
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = bevy::image::ImageSampler::nearest();
        image
    }
}

/// The triangles of a mesh, in the world.
pub(crate) fn triangles(mesh: &Mesh, transform: &GlobalTransform) -> Vec<[Vec3; 3]> {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return Vec::new();
    }
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return Vec::new();
    };
    let affine = transform.affine();
    let world: Vec<Vec3> = positions
        .iter()
        .map(|position| affine.transform_point3(Vec3::from(*position)))
        .collect();
    let corner = |index: usize| world.get(index).copied();
    let order: Vec<usize> = match mesh.indices() {
        Some(Indices::U16(indices)) => indices.iter().map(|index| *index as usize).collect(),
        Some(Indices::U32(indices)) => indices.iter().map(|index| *index as usize).collect(),
        None => (0..world.len()).collect(),
    };
    order
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|three| Some([corner(three[0])?, corner(three[1])?, corner(three[2])?]))
        .collect()
}

/// When the ground is next looked at.
#[derive(Default)]
pub(crate) struct Due {
    at: Option<f32>,
    since: Option<f32>,
}

/// Looks at the ground under every [`Water`] that has a shore or fills:
/// when the water is new or has moved, and when the scene's meshes come and
/// go.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn survey(
    mut commands: Commands,
    time: Res<Time>,
    mut due: Local<Due>,
    mut mesh_events: MessageReader<AssetEvent<Mesh>>,
    new_meshes: Query<(), (Added<Mesh3d>, Without<Water>)>,
    mut gone_meshes: RemovedComponents<Mesh3d>,
    waters: Query<
        (
            Entity,
            &Water,
            &GlobalTransform,
            &MeshMaterial3d<WaterMaterial>,
            Option<&Fills>,
            Option<&Bed>,
        ),
        (With<Built>, Without<BedGiven>),
    >,
    scene: Query<(Entity, &Mesh3d, &GlobalTransform), Without<Water>>,
    parents: Query<&ChildOf>,
    left_out: Query<(), Or<(With<Floats>, With<NotBed>)>>,
    meshes: Res<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    let now = time.elapsed_secs();
    let loaded = mesh_events
        .read()
        .filter(|event| matches!(event, AssetEvent::Added { .. }))
        .count();
    if loaded > 0 || !new_meshes.is_empty() || gone_meshes.read().count() > 0 {
        let since = *due.since.get_or_insert(now);
        due.at = Some((now + QUIET).min(since + LONGEST_WAIT));
    }
    let everything = due.at.is_some_and(|at| now >= at);
    if everything {
        due.at = None;
        due.since = None;
    }

    for (entity, water, transform, material, fills, bed) in &waters {
        if !water.shore && fills.is_none() {
            if bed.is_some() {
                commands.entity(entity).remove::<Bed>();
                if let Some(mut material) = materials.get_mut(&material.0) {
                    material.extension.set_bed(None, None);
                }
            }
            continue;
        }
        let centre = transform.translation();
        // Water that fills takes the sheet's height for its brim: what is
        // higher is a wall to it.
        let (lip, cell) = match fills {
            Some(fills) => (0.0, fills.cell_for(water.size)),
            None => (water.lip(), Bed::cell_for(water.size)),
        };
        if !everything && bed.is_some_and(|bed| bed.fits(centre.xz(), water.size, lip, cell)) {
            continue;
        }
        let half = water.size * 0.5;
        let within = |corners: &[Vec3; 3]| {
            let least = corners[0].min(corners[1]).min(corners[2]).xz();
            let most = corners[0].max(corners[1]).max(corners[2]).xz();
            least.x <= centre.x + half.x
                && most.x >= centre.x - half.x
                && least.y <= centre.z + half.y
                && most.y >= centre.z - half.y
        };
        let ground = scene
            .iter()
            .filter(|(mesh_entity, ..)| {
                !left_out.contains(*mesh_entity)
                    && !parents
                        .iter_ancestors(*mesh_entity)
                        .any(|above| left_out.contains(above))
            })
            .filter_map(|(_, mesh, mesh_transform)| {
                Some(triangles(meshes.get(&mesh.0)?, mesh_transform))
            })
            .flatten()
            .filter(within);
        let surveyed = Bed::of(centre.xz(), water.size, centre.y, lip, cell, ground);
        if bed == Some(&surveyed) {
            continue;
        }
        // The shader reads the bed of a sheet with a shore; water that
        // fills hands it its own picture.
        if fills.is_none()
            && let Some(mut material) = materials.get_mut(&material.0)
        {
            let picture = images.add(surveyed.image());
            material.extension.set_bed(Some(&surveyed), Some(picture));
        }
        commands.entity(entity).insert(surveyed);
    }
}

/// Hands a given bed ([`BedGiven`]) to the shader, as the survey does a bed
/// it reads, so a shore made by the game is drawn as one: its depth, its
/// foam, its waves easing. Water that fills takes its bed in
/// [`fill`](crate::fill).
#[allow(clippy::type_complexity)]
pub(crate) fn hand_given(
    beds: Query<
        (&Bed, &MeshMaterial3d<WaterMaterial>),
        (
            With<BedGiven>,
            Without<Fills>,
            Or<(Changed<Bed>, Changed<MeshMaterial3d<WaterMaterial>>)>,
        ),
    >,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    for (bed, material) in &beds {
        if let Some(mut material) = materials.get_mut(&material.0) {
            let picture = images.add(bed.image());
            material.extension.set_bed(Some(bed), Some(picture));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square of ground, level at `height`, from `from` to `to` in X and Z.
    fn slab(from: f32, to: f32, height: f32) -> Vec<[Vec3; 3]> {
        let corner = |x: f32, z: f32| Vec3::new(x, height, z);
        vec![
            [corner(from, from), corner(from, to), corner(to, to)],
            [corner(from, from), corner(to, to), corner(to, from)],
        ]
    }

    #[test]
    fn the_bed_is_the_ground_and_not_what_stands_over_the_water() {
        // Ground 2 m down everywhere, a deck 1.5 m over the level on one
        // side, and a rock that just breaks the surface.
        let mut scene = slab(-10.0, 10.0, -2.0);
        scene.extend(slab(-10.0, -6.0, 1.5));
        scene.extend(slab(4.0, 6.0, 0.2));
        let bed = Bed::of(Vec2::ZERO, Vec2::splat(20.0), 0.0, 0.8, 0.05, scene);
        assert!((bed.depth_at(Vec2::new(0.0, 0.0), 0.0) - 2.0).abs() < 1e-3);
        // Under the deck the water is as deep as beside it.
        assert!((bed.depth_at(Vec2::new(-8.0, -8.0), 0.0) - 2.0).abs() < 1e-3);
        // The rock is dry.
        assert!((bed.depth_at(Vec2::new(5.0, 5.0), 0.0) + 0.2).abs() < 1e-3);
        // Higher water covers it.
        assert!(bed.depth_at(Vec2::new(5.0, 5.0), 0.5) > 0.29);
    }

    #[test]
    fn a_slope_is_read_between_its_cells_and_nothing_is_deep_water() {
        // A beach: 1 m up at z = -5 and 1 m down at z = 5.
        let corner = |x: f32, z: f32| Vec3::new(x, -z / 5.0, z);
        let beach = vec![
            [corner(-5.0, -5.0), corner(-5.0, 5.0), corner(5.0, 5.0)],
            [corner(-5.0, -5.0), corner(5.0, 5.0), corner(5.0, -5.0)],
        ];
        let bed = Bed::of(Vec2::ZERO, Vec2::splat(40.0), 0.0, 0.3, 0.05, beach);
        for z in [-3.0, -0.4, 0.0, 1.7, 4.0] {
            let depth = bed.depth_at(Vec2::new(0.3, z), 0.0);
            assert!((depth - z / 5.0).abs() < 0.01, "at {z}: {depth}");
        }
        // Past the beach there is no ground.
        assert_eq!(bed.depth_at(Vec2::new(15.0, 15.0), 0.0), DEEP);
        // With nothing at all, it is deep everywhere.
        let empty = Bed::empty(Vec2::ZERO, Vec2::splat(40.0), 0.3, 0.05);
        assert_eq!(empty.depth_at(Vec2::ZERO, 0.0), DEEP);
    }

    #[test]
    fn a_bed_has_a_cell_no_smaller_than_it_needs() {
        let wide = Vec2::new(400.0, 340.0);
        let sea = Bed::empty(Vec2::ZERO, wide, 0.5, Bed::cell_for(wide));
        assert_eq!(sea.size, UVec2::new(1024, 871));
        assert!(sea.fits(Vec2::ZERO, wide, 0.5, Bed::cell_for(wide)));
        assert!(!sea.fits(Vec2::new(3.0, 0.0), wide, 0.5, Bed::cell_for(wide)));
        let small = Vec2::new(4.0, 2.0);
        let pond = Bed::empty(Vec2::ZERO, small, 0.5, Bed::cell_for(small));
        assert_eq!(pond.cell, SMALLEST_CELL);
        assert_eq!(pond.size, UVec2::new(80, 40));
        assert_eq!(
            pond.image().texture_descriptor.format,
            TextureFormat::Rgba8Unorm
        );
    }
}
