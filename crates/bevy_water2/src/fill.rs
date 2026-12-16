//! Water that fills a space: it runs over the ground, pools where the
//! ground holds it, and spills over what it has filled.
//!
//! Put [`Fills`] on a [`Water`] and the sheet is no longer level. The plugin
//! reads the ground under it ([`Bed`]) and keeps, cell by cell, how much
//! water stands there and where it is going. A [`Spring`] lets water in (or
//! out, with a rate under 0). The surface drawn is that water, and
//! [`WaterLevel`](crate::WaterLevel) answers from it, so a crate with
//! [`Floats`](crate::Floats) sits on the floor until the water lifts it.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_water2::{Fills, Spring, Water};
//!
//! fn flood_the_yard(mut commands: Commands) {
//!     // The sheet's height is the brim: the highest the water can stand.
//!     commands.spawn((
//!         Water { size: Vec2::new(12.0, 8.0), ..default() },
//!         Fills::default(),
//!         Transform::from_xyz(0.0, 1.5, 0.0),
//!     ));
//!     // Two cubic metres a second, let in at one corner.
//!     commands.spawn((Spring { rate: 2.0, radius: 0.5 }, Transform::from_xyz(-5.0, 0.0, -3.0)));
//! }
//! ```
//!
//! The water is a height over each cell of the ground: it can run, pool,
//! slosh and fall over an edge as a sheet. It cannot overturn, splash or
//! pass under something; for that a game needs particles. Each cell passes
//! water to its four neighbours through a pipe as wide as the water there is
//! deep, which is the "virtual pipes" model of shallow water.

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use crate::{Water, WaterMaterial, bed::Bed, swell::Surface};

/// The texels of the texture a cell takes: its four floats, four bytes each
/// (`Filled::image`).
const TEXELS_A_CELL: u32 = 4;

/// Gravity, in metres a second squared.
const GRAVITY: f32 = 9.81;
/// The deepest water the pipes count on: deeper water runs no faster. It
/// bounds the step the simulation can take.
const DEEPEST_PIPE: f32 = 3.0;
/// The share of its flow a pipe keeps each second with nothing driving it:
/// what stills a pool that has been filled.
const KEPT_A_SECOND: f32 = 0.55;
/// Under this depth, in metres, a cell is dry: nothing floats on it and no
/// surface is drawn over it.
pub const DRY: f32 = 0.004;
/// The most steps taken in a frame. A slow frame then runs the water slow
/// rather than the frame slower.
const MOST_STEPS: u32 = 8;
/// The most cells along a side.
const MOST_CELLS: f32 = 320.0;

/// On a [`Water`]: it fills the ground under it rather than lying level.
/// The entity's height is the brim: the highest the water can stand, and
/// anything higher than that is a wall to it.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
#[require(Water)]
pub struct Fills {
    /// The side of a cell, in metres. 0: a 160th of the sheet's longer
    /// side. Water cannot pass through a gap narrower than a cell.
    pub cell: f32,
    /// The world height the water stands at when it starts: every cell of
    /// ground under it is that deep in water. `None`: it starts dry.
    pub from: Option<f32>,
}

impl Default for Fills {
    fn default() -> Self {
        Self {
            cell: 0.0,
            from: None,
        }
    }
}

impl Fills {
    /// The side of a cell for a sheet of `size`.
    pub fn cell_for(&self, size: Vec2) -> f32 {
        let least = size.max_element() / MOST_CELLS;
        if self.cell > 0.0 {
            self.cell.max(least)
        } else {
            (size.max_element() / 160.0).max(least)
        }
    }
}

/// Lets water into a [`Fills`] sheet where it is, or out of it.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
#[require(Transform)]
pub struct Spring {
    /// Cubic metres a second. Under 0 it is a drain.
    pub rate: f32,
    /// How far from its place it lets the water in, in metres.
    pub radius: f32,
}

impl Default for Spring {
    fn default() -> Self {
        Self {
            rate: 1.0,
            radius: 0.5,
        }
    }
}

/// The water of a [`Fills`] sheet, cell by cell. On the sheet's entity once
/// its ground has been read.
#[derive(Component, Clone, Debug)]
pub struct Filled {
    /// The world X and Z of the grid's corner.
    pub origin: Vec2,
    /// The side of a cell, in metres.
    pub cell: f32,
    /// How many cells there are along X and along Z.
    pub size: UVec2,
    /// The world height of the ground in each cell, row by row along Z.
    pub ground: Vec<f32>,
    /// How deep the water is in each cell, in metres.
    pub depth: Vec<f32>,
    /// How fast the water runs in each cell (X, Z), in metres a second.
    pub speed: Vec<Vec2>,
    /// What leaves each cell for its neighbours at +X, -X, +Z and -Z, in
    /// cubic metres a second.
    flow: Vec<[f32; 4]>,
    /// Seconds not yet simulated.
    owed: f32,
    picture: Handle<Image>,
}

impl Filled {
    /// A grid over `bed`, dry, or wet up to `from`.
    pub fn over(bed: &Bed, from: Option<f32>) -> Self {
        let cells = bed.height.len();
        let depth = bed
            .height
            .iter()
            .map(|ground| from.map_or(0.0, |level| (level - ground).max(0.0)))
            .collect();
        Self {
            origin: bed.origin,
            cell: bed.cell,
            size: bed.size,
            ground: bed.height.clone(),
            depth,
            speed: vec![Vec2::ZERO; cells],
            flow: vec![[0.0; 4]; cells],
            owed: 0.0,
            picture: Handle::default(),
        }
    }

    fn index(&self, x: usize, z: usize) -> usize {
        z * self.size.x as usize + x
    }

    /// How much water there is, in cubic metres.
    pub fn volume(&self) -> f32 {
        self.depth.iter().sum::<f32>() * self.cell * self.cell
    }

    /// The longest step the water can be moved by at once, in seconds.
    pub fn longest_step(&self) -> f32 {
        0.45 * self.cell / (GRAVITY * DEEPEST_PIPE).sqrt()
    }

    /// Lets `volume` cubic metres in about `at` (world X and Z), spread over
    /// the cells within `radius`; under 0, takes out as much of it as is
    /// there. Says how much went in or out.
    pub fn pour(&mut self, at: Vec2, radius: f32, volume: f32) -> f32 {
        let grid = (at - self.origin) / self.cell - 0.5;
        let reach = (radius / self.cell).max(0.5);
        let (wide, long) = (self.size.x as i32, self.size.y as i32);
        let mut cells = Vec::new();
        for z in (grid.y - reach).floor() as i32..=(grid.y + reach).ceil() as i32 {
            for x in (grid.x - reach).floor() as i32..=(grid.x + reach).ceil() as i32 {
                let inside = x >= 0 && z >= 0 && x < wide && z < long;
                if inside && Vec2::new(x as f32, z as f32).distance(grid) <= reach {
                    cells.push(self.index(x as usize, z as usize));
                }
            }
        }
        if cells.is_empty() {
            return 0.0;
        }
        let each = volume / (cells.len() as f32 * self.cell * self.cell);
        let mut moved = 0.0;
        for index in cells {
            let before = self.depth[index];
            self.depth[index] = (before + each).max(0.0);
            moved += (self.depth[index] - before) * self.cell * self.cell;
        }
        moved
    }

    /// Moves the water on by `step` seconds: no longer than
    /// [`Filled::longest_step`].
    pub fn step(&mut self, step: f32) {
        let (wide, long) = (self.size.x as usize, self.size.y as usize);
        let cell = self.cell;
        let kept = KEPT_A_SECOND.powf(step);
        // The neighbour at each of the four sides, where there is one.
        let beside = |x: usize, z: usize, side: usize| -> Option<usize> {
            let (x, z) = match side {
                0 if x + 1 < wide => (x + 1, z),
                1 if x > 0 => (x - 1, z),
                2 if z + 1 < long => (x, z + 1),
                3 if z > 0 => (x, z - 1),
                _ => return None,
            };
            Some(z * wide + x)
        };
        // What each pipe carries: more, the higher the water stands at
        // this end than at the other.
        for z in 0..long {
            for x in 0..wide {
                let here = z * wide + x;
                let depth = self.depth[here];
                if depth <= 0.0 {
                    self.flow[here] = [0.0; 4];
                    continue;
                }
                let stands = self.ground[here] + depth;
                let mut leaving = 0.0;
                for side in 0..4 {
                    let Some(there) = beside(x, z, side) else {
                        self.flow[here][side] = 0.0;
                        continue;
                    };
                    let drop = stands - (self.ground[there] + self.depth[there]);
                    // The pipe is as deep as the water that can get over
                    // the higher of the two grounds.
                    let sill = self.ground[here].max(self.ground[there]);
                    let over = (stands - sill).clamp(0.0, DEEPEST_PIPE);
                    let pushed = step * GRAVITY * drop * over;
                    let flow = (self.flow[here][side] * kept + pushed).max(0.0);
                    self.flow[here][side] = if over > 0.0 { flow } else { 0.0 };
                    leaving += self.flow[here][side];
                }
                // No more leaves a cell than is in it.
                let held = depth * cell * cell;
                if leaving * step > held {
                    let share = held / (leaving * step);
                    for flow in &mut self.flow[here] {
                        *flow *= share;
                    }
                }
            }
        }
        // What that does to each cell.
        const BACK: [usize; 4] = [1, 0, 3, 2];
        for z in 0..long {
            for x in 0..wide {
                let here = z * wide + x;
                let mut change = 0.0;
                let mut across = Vec2::ZERO;
                for side in 0..4 {
                    let out = self.flow[here][side];
                    let back = beside(x, z, side).map_or(0.0, |there| self.flow[there][BACK[side]]);
                    change += back - out;
                    let net = out - back;
                    match side {
                        0 => across.x += net,
                        1 => across.x -= net,
                        2 => across.y += net,
                        _ => across.y -= net,
                    }
                }
                let before = self.depth[here];
                let after = (before + change * step / (cell * cell)).max(0.0);
                self.depth[here] = after;
                // Through a cell's side goes its width times the water's
                // depth: half of what crosses both sides is what passes.
                let through = (0.5 * (before + after)).max(0.02) * cell;
                self.speed[here] = across * 0.5 / through;
            }
        }
    }

    fn cell_of(&self, x: i32, z: i32) -> usize {
        let x = x.clamp(0, self.size.x as i32 - 1) as usize;
        let z = z.clamp(0, self.size.y as i32 - 1) as usize;
        self.index(x, z)
    }

    /// The water's surface at `point`, where there is water under or over
    /// it.
    pub fn surface_at(&self, point: Vec3) -> Option<Surface> {
        let grid = (point.xz() - self.origin) / self.cell - 0.5;
        if grid.x < -0.5
            || grid.y < -0.5
            || grid.x > self.size.x as f32 - 0.5
            || grid.y > self.size.y as f32 - 0.5
        {
            return None;
        }
        let low = grid.floor();
        let share = grid - low;
        let (x, z) = (low.x as i32, low.y as i32);
        let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dz)| self.cell_of(x + dx, z + dz));
        let weights = [
            (1.0 - share.x) * (1.0 - share.y),
            share.x * (1.0 - share.y),
            (1.0 - share.x) * share.y,
            share.x * share.y,
        ];
        // Only the wet corners say where the surface is: dry ground beside
        // the water is not a part of it.
        let mut wet = 0.0;
        let mut height = 0.0;
        let mut depth = 0.0;
        for (index, weight) in corners.into_iter().zip(weights) {
            if self.depth[index] > DRY {
                wet += weight;
                height += weight * (self.ground[index] + self.depth[index]);
                depth += weight * self.depth[index];
            }
        }
        if wet < 0.5 {
            return None;
        }
        let height = height / wet;
        let stands = |index: usize| {
            if self.depth[index] > DRY {
                self.ground[index] + self.depth[index]
            } else {
                height
            }
        };
        let slope = Vec2::new(
            (stands(corners[1]) - stands(corners[0]) + stands(corners[3]) - stands(corners[2]))
                * 0.5,
            (stands(corners[2]) - stands(corners[0]) + stands(corners[3]) - stands(corners[1]))
                * 0.5,
        ) / self.cell;
        Some(Surface {
            height,
            normal: Vec3::new(-slope.x, 1.0, -slope.y).normalize(),
            depth: height - point.y,
            water: depth / wet,
        })
    }

    /// What the shader draws from, four floats a cell: the height of the
    /// surface, the depth of the water, and its speed along X and Z. A dry
    /// cell beside water has the water's height where its ground is higher
    /// (the sheet runs level into a wall) and is just under its own ground
    /// where that is lower (the sheet dips into the ground at its edge).
    fn texels(&self) -> Vec<u8> {
        let (wide, long) = (self.size.x as i32, self.size.y as i32);
        let mut data = Vec::with_capacity(self.depth.len() * 16);
        for z in 0..long {
            for x in 0..wide {
                let here = self.index(x as usize, z as usize);
                let depth = self.depth[here];
                let under = self.ground[here] - 0.03;
                let surface = if depth > DRY {
                    self.ground[here] + depth
                } else {
                    let mut beside = f32::MIN;
                    for (dx, dz) in [
                        (1, 0),
                        (-1, 0),
                        (0, 1),
                        (0, -1),
                        (1, 1),
                        (-1, 1),
                        (1, -1),
                        (-1, -1),
                    ] {
                        let (nx, nz) = (x + dx, z + dz);
                        if nx < 0 || nz < 0 || nx >= wide || nz >= long {
                            continue;
                        }
                        let there = self.index(nx as usize, nz as usize);
                        if self.depth[there] > DRY {
                            beside = beside.max(self.ground[there] + self.depth[there]);
                        }
                    }
                    if beside > f32::MIN {
                        under.min(beside)
                    } else {
                        under
                    }
                };
                let speed = self.speed[here];
                for value in [surface, depth, speed.x, speed.y] {
                    data.extend(value.to_le_bytes());
                }
            }
        }
        data
    }

    /// The filling as a texture for the shader: four 32-bit floats a cell,
    /// as the bytes of four `Rgba8Unorm` texels side by side (water.wesl puts
    /// them back together), the same bytes as one `Rgba32Float` texel a cell:
    /// a texture of that format may sit in Bevy's binding arrays on every
    /// backend.
    fn image(&self) -> Image {
        let mut image = Image::new(
            Extent3d {
                width: self.size.x * TEXELS_A_CELL,
                height: self.size.y,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            self.texels(),
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = bevy::image::ImageSampler::nearest();
        image
    }
}

/// Starts the water of every [`Fills`] sheet once its ground is read, moves
/// it on each frame, and hands the shader its picture.
#[allow(clippy::type_complexity)]
pub(crate) fn run(
    mut commands: Commands,
    time: Res<Time>,
    mut waters: Query<(
        Entity,
        &Fills,
        Ref<Bed>,
        Option<&mut Filled>,
        &MeshMaterial3d<WaterMaterial>,
    )>,
    springs: Query<(&Spring, &GlobalTransform)>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    for (entity, fills, bed, filled, material) in &mut waters {
        let Some(mut filled) = filled else {
            let mut filled = Filled::over(&bed, fills.from);
            filled.picture = images.add(filled.image());
            if let Some(mut material) = materials.get_mut(&material.0) {
                material
                    .extension
                    .set_fill(Some(&filled), Some(filled.picture.clone()));
            }
            commands.entity(entity).insert(filled);
            continue;
        };
        // The ground was read again: the water stays where it was, as far
        // as the grid is the same.
        if bed.is_changed() && !bed.is_added() {
            if bed.size == filled.size {
                filled.ground.clone_from(&bed.height);
            } else {
                let picture = filled.picture.clone();
                *filled = Filled::over(&bed, fills.from);
                filled.picture = picture;
            }
        }

        filled.owed = (filled.owed + time.delta_secs()).min(0.25);
        let step = filled.longest_step();
        let steps = ((filled.owed / step).floor() as u32).min(MOST_STEPS);
        for _ in 0..steps {
            for (spring, place) in &springs {
                filled.pour(place.translation().xz(), spring.radius, spring.rate * step);
            }
            filled.step(step);
        }
        filled.owed = if steps == MOST_STEPS {
            0.0
        } else {
            filled.owed - steps as f32 * step
        };

        if steps > 0 {
            let data = filled.texels();
            let same_size = images.get(&filled.picture).is_some_and(|image| {
                image.texture_descriptor.size.width == filled.size.x * TEXELS_A_CELL
                    && image.texture_descriptor.size.height == filled.size.y
            });
            if same_size {
                if let Some(mut image) = images.get_mut(&filled.picture) {
                    image.data = Some(data);
                }
            } else {
                filled.picture = images.add(filled.image());
            }
            // A material keeps the texture it was bound with: touching it
            // has it bound again with the new one.
            if let Some(mut material) = materials.get_mut(&material.0) {
                material
                    .extension
                    .set_fill(Some(&filled), Some(filled.picture.clone()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tank `wide` by `long` cells of 10 cm, its floor at 0, with walls
    /// 2 m high round it and whatever `raised` adds to the floor.
    fn tank(wide: u32, long: u32, raised: impl Fn(u32, u32) -> f32) -> Filled {
        let mut height = Vec::new();
        for z in 0..long {
            for x in 0..wide {
                let wall = x == 0 || z == 0 || x == wide - 1 || z == long - 1;
                height.push(if wall { 2.0 } else { raised(x, z) });
            }
        }
        Filled::over(
            &Bed {
                origin: Vec2::ZERO,
                cell: 0.1,
                size: UVec2::new(wide, long),
                lip: 0.0,
                height,
            },
            None,
        )
    }

    fn run_for(filled: &mut Filled, seconds: f32) {
        let step = filled.longest_step();
        for _ in 0..(seconds / step) as usize {
            filled.step(step);
        }
    }

    #[test]
    fn poured_water_spreads_level_and_none_is_lost() {
        let mut filled = tank(40, 30, |_, _| 0.0);
        let poured = filled.pour(Vec2::new(1.5, 1.5), 1.0, 2.0);
        assert!((poured - 2.0).abs() < 1e-4);
        run_for(&mut filled, 40.0);
        assert!((filled.volume() - 2.0).abs() < 0.01, "{}", filled.volume());
        // 38 by 28 cells of floor, 10 cm each way: 10.64 square metres.
        let level = 2.0 / 10.64;
        for (x, z) in [(2usize, 2usize), (20, 15), (37, 27), (5, 25)] {
            let depth = filled.depth[filled.index(x, z)];
            assert!((depth - level).abs() < 0.01, "{x},{z}: {depth} for {level}");
        }
        // The walls are dry.
        assert!(filled.depth[filled.index(0, 10)] < 1e-4);
        // And the water has come to rest.
        let fastest = filled
            .speed
            .iter()
            .map(|speed| speed.length())
            .fold(0.0, f32::max);
        assert!(fastest < 0.05, "{fastest}");
    }

    #[test]
    fn water_fills_one_side_and_spills_over_a_sill_into_the_other() {
        // A sill 0.3 m high across the middle of the tank.
        let mut filled = tank(42, 20, |x, _| if x == 20 || x == 21 { 0.3 } else { 0.0 });
        let left = filled.index(8, 10);
        let right = filled.index(34, 10);
        // Let in over ten seconds, as a spring does.
        let let_in = |filled: &mut Filled, volume: f32| {
            let step = filled.longest_step();
            let steps = (10.0 / step) as usize;
            for _ in 0..steps {
                filled.pour(Vec2::new(1.0, 1.0), 0.4, volume / steps as f32);
                filled.step(step);
            }
        };
        // 0.2 m over the left half: under the sill.
        let_in(&mut filled, 0.2 * 19.0 * 18.0 * 0.01);
        run_for(&mut filled, 30.0);
        assert!(
            (filled.depth[left] - 0.2).abs() < 0.02,
            "{}",
            filled.depth[left]
        );
        assert_eq!(filled.depth[right], 0.0);
        // As much again, and more: it goes over.
        let_in(&mut filled, 0.5 * 19.0 * 18.0 * 0.01);
        run_for(&mut filled, 60.0);
        assert!(filled.depth[right] > 0.1, "{}", filled.depth[right]);
        // Both sides stand at one height once it is over the sill, or the
        // left stands at the sill.
        let (stands_left, stands_right) = (filled.depth[left], filled.depth[right]);
        assert!(stands_left >= 0.29 && stands_right <= stands_left + 0.02);
    }

    #[test]
    fn a_drain_takes_no_more_than_there_is() {
        let mut filled = tank(20, 20, |_, _| 0.0);
        filled.pour(Vec2::new(1.0, 1.0), 0.5, 0.5);
        let taken = filled.pour(Vec2::new(1.0, 1.0), 0.5, -3.0);
        assert!(taken < 0.0 && taken > -0.5 - 1e-4);
        assert!(filled.depth.iter().all(|depth| *depth >= 0.0));
    }

    #[test]
    fn the_surface_is_told_where_there_is_water() {
        let mut filled = tank(30, 30, |_, _| 0.5);
        assert!(filled.surface_at(Vec3::new(1.5, 0.0, 1.5)).is_none());
        filled.pour(Vec2::new(1.5, 1.5), 3.0, 0.4 * 7.84);
        run_for(&mut filled, 30.0);
        let surface = filled.surface_at(Vec3::new(1.5, 0.0, 1.5)).unwrap();
        assert!((surface.height - 0.9).abs() < 0.02, "{}", surface.height);
        assert!((surface.water - 0.4).abs() < 0.02);
        assert!((surface.ground().unwrap() - 0.5).abs() < 0.02);
        assert!(surface.normal.y > 0.99);
        // Off the grid there is none.
        assert!(filled.surface_at(Vec3::new(-1.0, 0.0, 1.0)).is_none());
        // A started level wets what is under it.
        let wet = Filled::over(
            &Bed {
                origin: Vec2::ZERO,
                cell: 0.1,
                size: UVec2::new(2, 1),
                lip: 0.0,
                height: vec![0.0, 1.0],
            },
            Some(0.4),
        );
        assert_eq!(wet.depth, vec![0.4, 0.0]);
    }
}
