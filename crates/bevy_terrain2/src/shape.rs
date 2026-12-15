//! The ground's shape: noise, and shapes placed by hand on it.
//!
//! A [`TerrainShape`] is rolling ground from noise ([`noise`](crate::noise))
//! with [`Shaping`]s laid over it: hills and hollows, a rim of higher
//! ground round the edge, paths, flat clearings, and a stream's course with
//! its bed and banks, in that order whatever order they are given in. Water
//! is laid last: a stream cuts through a path or a clearing it runs across,
//! and nothing fills its bed. Each shaping can leave a *mark* where it
//! is (the stream's bed, the path), which the ground's layers read to grow
//! gravel or bare earth there ([`splat`](crate::splat)).
//!
//! [`Heightfield::of`] works it out on a grid. Everything is metres, about
//! the terrain's middle; Y is up.

use bevy::prelude::*;

use crate::noise::{fractal, ridged};

/// The most marks a terrain has.
pub const MARKS: usize = 8;

/// How the ground is shaped.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainShape {
    /// Width (X) and length (Z), in metres.
    pub size: Vec2,
    /// The distance between two heights of the grid, in metres.
    pub spacing: f32,
    /// What makes this ground and no other.
    pub seed: u32,
    /// How far the noise lifts the ground and lowers it, either way, in
    /// metres.
    pub relief: f32,
    /// How wide the largest hills of the noise are, in metres.
    pub feature: f32,
    /// How rough it is: the share of its height each half-size of the noise
    /// keeps, 0 to 1.
    pub roughness: f32,
    /// How much of the noise is ridged (crests, as worn hills have), 0 to 1.
    pub ridges: f32,
    /// How far, in metres, the noise is pushed about by more noise, so its
    /// hills are not round.
    pub warp: f32,
    /// What is laid over the noise, in order.
    pub shapes: Vec<Shaping>,
}

impl Default for TerrainShape {
    fn default() -> Self {
        Self {
            size: Vec2::splat(256.0),
            spacing: 0.5,
            seed: 1,
            relief: 6.0,
            feature: 120.0,
            roughness: 0.5,
            ridges: 0.3,
            warp: 20.0,
            shapes: Vec::new(),
        }
    }
}

/// A shape laid over the ground by hand.
#[derive(Clone, Debug, PartialEq)]
pub enum Shaping {
    /// A hill, or with a height under 0 a hollow, smooth all round. Its
    /// mark is where it is more than half its height.
    Hill {
        at: Vec2,
        radius: f32,
        height: f32,
        mark: Option<String>,
    },
    /// The ground made level within `radius` of `at`, at `height` (or the
    /// ground's own height there), and eased back over `edge` metres.
    Flat {
        at: Vec2,
        radius: f32,
        height: Option<f32>,
        edge: f32,
        mark: Option<String>,
    },
    /// A stream's course: a bed `width` wide at the heights the course
    /// gives (x, height, z), with banks `banks` wide up to the ground
    /// beside. The bed is marked `mark`, the banks `banks_mark`.
    Channel {
        course: Vec<Vec3>,
        width: f32,
        banks: f32,
        mark: Option<String>,
        banks_mark: Option<String>,
    },
    /// A path: the ground made nearly level across it, `width` wide, and
    /// marked.
    Path {
        course: Vec<Vec2>,
        width: f32,
        mark: Option<String>,
    },
    /// Higher ground along the edge, rising by `height` over the last
    /// `width` metres: what closes the view.
    Rim { width: f32, height: f32 },
    /// A stream that finds its own way down: a bed `width` wide, `depth`
    /// under the ground at its source, that never rises along its course,
    /// so water let in at its start runs to its end. Marked as a channel
    /// is.
    Stream {
        course: Vec<Vec2>,
        depth: f32,
        width: f32,
        banks: f32,
        mark: Option<String>,
        banks_mark: Option<String>,
    },
}

impl Shaping {
    /// The marks it leaves.
    fn marks(&self) -> Vec<&str> {
        match self {
            Shaping::Flat { mark, .. }
            | Shaping::Path { mark, .. }
            | Shaping::Hill { mark, .. } => mark.iter().map(String::as_str).collect(),
            Shaping::Channel {
                mark, banks_mark, ..
            }
            | Shaping::Stream {
                mark, banks_mark, ..
            } => mark.iter().chain(banks_mark).map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }
}

/// The nearest point to `at` on a course of points, how far it is, and how
/// far along the course (0 at its start, 1 at its end, by segment).
fn nearest_on(course: &[Vec2], at: Vec2) -> (Vec2, f32, usize, f32) {
    let mut best = (course[0], at.distance(course[0]), 0, 0.0);
    for (index, pair) in course.windows(2).enumerate() {
        let along = pair[1] - pair[0];
        let share = ((at - pair[0]).dot(along) / along.length_squared().max(1e-6)).clamp(0.0, 1.0);
        let point = pair[0] + along * share;
        let distance = at.distance(point);
        if distance < best.1 {
            best = (point, distance, index, share);
        }
    }
    best
}

/// How far along a course each of its points is.
fn lengths_of(course: &[Vec2]) -> Vec<f32> {
    let mut lengths = vec![0.0];
    for pair in course.windows(2) {
        lengths.push(lengths.last().unwrap() + pair[0].distance(pair[1]));
    }
    lengths
}

/// A stream's bed along its course: the height every metre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    lengths: Vec<f32>,
    beds: Vec<f32>,
}

impl Profile {
    const STEP: f32 = 1.0;

    fn bed_at(&self, along: f32) -> f32 {
        let at = (along / Self::STEP).max(0.0);
        let index = (at.floor() as usize).min(self.beds.len().saturating_sub(1));
        let next = (index + 1).min(self.beds.len() - 1);
        let share = (at - index as f32).clamp(0.0, 1.0);
        self.beds[index] + (self.beds[next] - self.beds[index]) * share
    }
}

fn smooth(edge0: f32, edge1: f32, value: f32) -> f32 {
    let share = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    share * share * (3.0 - 2.0 * share)
}

impl TerrainShape {
    /// The ground of the noise and the hills at `at`, before the shapes
    /// that level it.
    fn rolling(&self, at: Vec2) -> f32 {
        let seed = self.seed;
        let warped = at
            + Vec2::new(
                fractal(
                    at + Vec2::new(31.7, 7.3),
                    self.feature * 0.6,
                    3,
                    0.5,
                    seed ^ 0x51,
                ),
                fractal(
                    at + Vec2::new(-12.9, 44.1),
                    self.feature * 0.6,
                    3,
                    0.5,
                    seed ^ 0x93,
                ),
            ) * self.warp;
        let smooth_hills = fractal(warped, self.feature, 6, self.roughness, seed);
        let crests = ridged(warped, self.feature * 1.3, 5, self.roughness, seed ^ 0x2f) * 2.0 - 1.0;
        let mut height = (smooth_hills * (1.0 - self.ridges) + crests * self.ridges) * self.relief;
        for shape in &self.shapes {
            if let Shaping::Hill {
                at: middle,
                radius,
                height: lift,
                ..
            } = shape
            {
                let share = 1.0 - (at.distance(*middle) / radius.max(1e-3)).min(1.0);
                height += lift * share * share * (3.0 - 2.0 * share);
            }
        }
        height
    }

    /// The names of the marks its shapes leave, in the order they are
    /// kept: [`MARKS`] at most.
    pub fn mark_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for shape in &self.shapes {
            for name in shape.marks() {
                if !names.iter().any(|known| known == name) {
                    names.push(name.to_string());
                }
            }
        }
        names.truncate(MARKS);
        names
    }

    /// The beds of its streams, each found from the ground before the
    /// water.
    pub fn profiles(&self, names: &[String]) -> Vec<Profile> {
        self.shapes
            .iter()
            .filter_map(|shape| match shape {
                Shaping::Stream { course, depth, .. } if course.len() >= 2 => Some((course, depth)),
                _ => None,
            })
            .map(|(course, depth)| {
                let lengths = lengths_of(course);
                let total = *lengths.last().unwrap();
                let steps = (total / Profile::STEP).ceil() as usize;
                let mut beds = Vec::with_capacity(steps + 1);
                let mut lowest = f32::MAX;
                let mut segment = 0;
                for step in 0..=steps {
                    let along = (step as f32 * Profile::STEP).min(total);
                    while segment + 2 < lengths.len() && lengths[segment + 1] < along {
                        segment += 1;
                    }
                    let span = (lengths[segment + 1] - lengths[segment]).max(1e-6);
                    let point = course[segment].lerp(
                        course[segment + 1],
                        ((along - lengths[segment]) / span).clamp(0.0, 1.0),
                    );
                    let ground = self.at_with(point, names, None).0;
                    lowest = lowest.min(ground - depth);
                    beds.push(lowest);
                }
                Profile { lengths, beds }
            })
            .collect()
    }

    /// The ground's height at `at`, and its marks there.
    pub fn at(&self, at: Vec2, names: &[String]) -> (f32, [f32; MARKS]) {
        let profiles = self.profiles(names);
        self.at_with(at, names, Some(&profiles))
    }

    /// The same, with its streams' beds worked out already; without them,
    /// the ground before the water.
    pub fn at_with(
        &self,
        at: Vec2,
        names: &[String],
        profiles: Option<&[Profile]>,
    ) -> (f32, [f32; MARKS]) {
        let mut height = self.rolling(at);
        let mut marks = [0.0f32; MARKS];
        let mut mark = |name: &Option<String>, value: f32| {
            if let Some(name) = name
                && let Some(index) = names.iter().position(|known| known == name)
            {
                marks[index] = marks[index].max(value);
            }
        };
        // The rim: nearer the edge, higher.
        let half = self.size * 0.5;
        let to_edge = (half.x - at.x.abs()).min(half.y - at.y.abs());
        let order = |shape: &&Shaping| match shape {
            Shaping::Hill { .. } => 0,
            Shaping::Rim { .. } => 1,
            Shaping::Path { .. } => 2,
            Shaping::Flat { .. } => 3,
            Shaping::Channel { .. } | Shaping::Stream { .. } => 4,
        };
        let stream_index = |shape: &Shaping| {
            self.shapes
                .iter()
                .filter(|other| matches!(other, Shaping::Stream { .. }))
                .position(|other| std::ptr::eq(other, shape))
        };
        let mut shapes: Vec<&Shaping> = self.shapes.iter().collect();
        shapes.sort_by_key(order);
        for shape in shapes {
            match shape {
                Shaping::Hill {
                    at: middle,
                    radius,
                    mark: name,
                    ..
                } => {
                    let share = 1.0 - (at.distance(*middle) / radius.max(1e-3)).min(1.0);
                    mark(name, smooth(0.25, 0.4, share * share * (3.0 - 2.0 * share)));
                }
                Shaping::Rim {
                    width,
                    height: rise,
                } => {
                    height += rise * (1.0 - smooth(0.0, *width, to_edge));
                }
                Shaping::Flat {
                    at: middle,
                    radius,
                    height: level,
                    edge,
                    mark: name,
                } => {
                    let level = level.unwrap_or_else(|| self.rolling(*middle));
                    let distance = at.distance(*middle);
                    let share = 1.0 - smooth(*radius, radius + edge.max(0.01), distance);
                    height += (level - height) * share;
                    mark(
                        name,
                        1.0 - smooth(radius * 0.8, *radius + edge * 0.5, distance),
                    );
                }
                // Before the water, there is none.
                Shaping::Channel { .. } | Shaping::Stream { .. } if profiles.is_none() => {}
                Shaping::Channel { course, .. } if course.len() < 2 => {}
                Shaping::Stream { course, .. } if course.len() < 2 => {}
                Shaping::Channel {
                    width,
                    banks,
                    mark: bed_mark,
                    banks_mark,
                    ..
                }
                | Shaping::Stream {
                    width,
                    banks,
                    mark: bed_mark,
                    banks_mark,
                    ..
                } => {
                    let (distance, bed) = match shape {
                        Shaping::Channel { course, .. } => {
                            let flat: Vec<Vec2> = course.iter().map(|point| point.xz()).collect();
                            let (_, distance, index, share) = nearest_on(&flat, at);
                            (
                                distance,
                                course[index].y + (course[index + 1].y - course[index].y) * share,
                            )
                        }
                        Shaping::Stream { course, .. } => {
                            let Some(profile) = stream_index(shape)
                                .and_then(|index| profiles.and_then(|all| all.get(index)))
                            else {
                                continue;
                            };
                            let (_, distance, index, share) = nearest_on(course, at);
                            let span = profile.lengths[index + 1] - profile.lengths[index];
                            (
                                distance,
                                profile.bed_at(profile.lengths[index] + span * share),
                            )
                        }
                        _ => continue,
                    };
                    let half_width = width * 0.5;
                    // The bed is nearly flat and a little deeper in its
                    // middle; the banks rise from it to the ground.
                    let across = (distance / half_width.max(1e-3)).min(1.0);
                    let floor = bed + across * across * 0.12;
                    let into_banks = smooth(half_width, half_width + banks.max(0.01), distance);
                    // Where the ground is lower than the bed already it is
                    // left alone: a stream is not raised on a bank.
                    if distance < half_width + banks && height > floor {
                        height = floor + (height - floor) * into_banks;
                    }
                    mark(
                        bed_mark,
                        1.0 - smooth(half_width * 0.7, half_width * 1.1, distance),
                    );
                    let bank =
                        1.0 - smooth(half_width + banks * 0.3, half_width + banks * 1.2, distance);
                    mark(
                        banks_mark,
                        bank * smooth(half_width * 0.6, half_width * 1.0, distance),
                    );
                }
                Shaping::Path {
                    course,
                    width,
                    mark: name,
                } => {
                    if course.is_empty() {
                        continue;
                    }
                    let (point, distance, _, _) = nearest_on(course, at);
                    let middle = self.rolling(point);
                    let share = 1.0 - smooth(width * 0.5, width * 0.5 + 1.5, distance);
                    height += (middle - height) * share * 0.8;
                    mark(name, 1.0 - smooth(width * 0.3, width * 0.6, distance));
                }
            }
        }
        (height, marks)
    }
}

/// The ground's heights on a grid, its marks, and their names.
#[derive(Clone, Debug)]
pub struct Heightfield {
    /// The world X and Z of the first height, relative to the terrain.
    pub origin: Vec2,
    pub spacing: f32,
    /// How many heights there are along X and along Z.
    pub size: UVec2,
    /// Row by row along Z.
    pub heights: Vec<f32>,
    /// Each height's marks, 0 to 1.
    pub marks: Vec<[f32; MARKS]>,
    pub mark_names: Vec<String>,
}

impl Heightfield {
    /// Works out `shape` on its grid.
    pub fn of(shape: &TerrainShape) -> Self {
        let spacing = shape.spacing.max(0.05);
        let size = (shape.size / spacing).round().as_uvec2() + UVec2::ONE;
        let origin = -(size - UVec2::ONE).as_vec2() * spacing * 0.5;
        let names = shape.mark_names();
        let profiles = shape.profiles(&names);
        let mut heights = Vec::with_capacity((size.x * size.y) as usize);
        let mut marks = Vec::with_capacity(heights.capacity());
        for z in 0..size.y {
            for x in 0..size.x {
                let at = origin + Vec2::new(x as f32, z as f32) * spacing;
                let (height, mark) = shape.at_with(at, &names, Some(&profiles));
                heights.push(height);
                marks.push(mark);
            }
        }
        Self {
            origin,
            spacing,
            size,
            heights,
            marks,
            mark_names: names,
        }
    }

    /// A heightfield brought in whole: `dims` heights along X and Z (row by
    /// row along Z, the first row at the least Z), spanning `size` metres
    /// from first to last, centred on the terrain like one worked out from
    /// a shape. No marks. The spacing is the X spacing; a grid whose Z
    /// spacing differs is stretched to it.
    pub fn from_heights(size: Vec2, dims: UVec2, heights: Vec<f32>) -> Self {
        assert!(dims.x >= 2 && dims.y >= 2, "a heightfield needs 2 heights a side");
        assert_eq!(heights.len(), (dims.x * dims.y) as usize, "one height per grid point");
        let spacing = (size.x / (dims.x - 1) as f32).max(1e-4);
        let origin = -(dims - UVec2::ONE).as_vec2() * spacing * 0.5;
        let count = heights.len();
        Self {
            origin,
            spacing,
            size: dims,
            heights,
            marks: vec![[0.0; MARKS]; count],
            mark_names: Vec::new(),
        }
    }

    fn index(&self, x: i32, z: i32) -> usize {
        let x = x.clamp(0, self.size.x as i32 - 1) as usize;
        let z = z.clamp(0, self.size.y as i32 - 1) as usize;
        z * self.size.x as usize + x
    }

    /// The height of grid point (x, z), clamped to the grid.
    pub fn height(&self, x: i32, z: i32) -> f32 {
        self.heights[self.index(x, z)]
    }

    /// Whether `at` (relative to the terrain) is over the grid.
    pub fn covers(&self, at: Vec2) -> bool {
        let far = self.origin + (self.size - UVec2::ONE).as_vec2() * self.spacing;
        at.x >= self.origin.x && at.y >= self.origin.y && at.x <= far.x && at.y <= far.y
    }

    /// The height at `at` (relative to the terrain), between the grid's
    /// points as the drawn triangles are.
    pub fn height_at(&self, at: Vec2) -> f32 {
        let grid = (at - self.origin) / self.spacing;
        let low = grid.floor();
        let share = grid - low;
        let (x, z) = (low.x as i32, low.y as i32);
        let near = self.height(x, z) + (self.height(x + 1, z) - self.height(x, z)) * share.x;
        let far =
            self.height(x, z + 1) + (self.height(x + 1, z + 1) - self.height(x, z + 1)) * share.x;
        near + (far - near) * share.y
    }

    /// Which way the ground faces at `at`.
    pub fn normal_at(&self, at: Vec2) -> Vec3 {
        let step = self.spacing;
        let dx = self.height_at(at + Vec2::X * step) - self.height_at(at - Vec2::X * step);
        let dz = self.height_at(at + Vec2::Y * step) - self.height_at(at - Vec2::Y * step);
        Vec3::new(-dx, 2.0 * step, -dz).normalize()
    }

    /// Which way the ground faces at grid point (x, z).
    pub fn normal(&self, x: i32, z: i32) -> Vec3 {
        let dx = self.height(x + 1, z) - self.height(x - 1, z);
        let dz = self.height(x, z + 1) - self.height(x, z - 1);
        Vec3::new(-dx, 2.0 * self.spacing, -dz).normalize()
    }

    /// The marks at `at`, between the grid's points.
    pub fn marks_at(&self, at: Vec2) -> [f32; MARKS] {
        let grid = ((at - self.origin) / self.spacing).round();
        self.marks[self.index(grid.x as i32, grid.y as i32)]
    }

    /// The value of the mark called `name` at `at`; 0 for a mark it does
    /// not have.
    pub fn mark_at(&self, name: &str, at: Vec2) -> f32 {
        self.mark_names
            .iter()
            .position(|known| known == name)
            .map_or(0.0, |index| self.marks_at(at)[index])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valley() -> TerrainShape {
        TerrainShape {
            size: Vec2::new(100.0, 80.0),
            spacing: 1.0,
            relief: 1.0,
            shapes: vec![
                Shaping::Rim {
                    width: 15.0,
                    height: 10.0,
                },
                Shaping::Channel {
                    course: vec![Vec3::new(-40.0, -1.0, 0.0), Vec3::new(40.0, -3.0, 0.0)],
                    width: 3.0,
                    banks: 4.0,
                    mark: Some("bed".into()),
                    banks_mark: Some("bank".into()),
                },
                Shaping::Flat {
                    at: Vec2::new(0.0, 25.0),
                    radius: 8.0,
                    height: Some(1.0),
                    edge: 4.0,
                    mark: Some("clearing".into()),
                },
                Shaping::Path {
                    course: vec![Vec2::new(-30.0, 30.0), Vec2::new(30.0, -30.0)],
                    width: 2.0,
                    mark: Some("path".into()),
                },
            ],
            ..default()
        }
    }

    #[test]
    fn a_stream_bed_falls_along_its_course_and_is_marked() {
        let field = Heightfield::of(&valley());
        let along: Vec<f32> = (-30..=30)
            .step_by(10)
            .map(|x| field.height_at(Vec2::new(x as f32, 0.0)))
            .collect();
        for pair in along.windows(2) {
            assert!(pair[1] <= pair[0] + 0.05, "{along:?}");
        }
        // The bed is where the course says.
        assert!((field.height_at(Vec2::new(-30.0, 0.0)) + 1.25).abs() < 0.05);
        assert!(field.mark_at("bed", Vec2::new(10.0, 0.0)) > 0.9);
        assert_eq!(field.mark_at("bed", Vec2::new(10.0, 12.0)), 0.0);
        assert!(field.mark_at("bank", Vec2::new(10.0, 3.0)) > 0.3);
        assert_eq!(field.mark_at("nothing", Vec2::ZERO), 0.0);
    }

    #[test]
    fn a_stream_finds_its_way_down_and_never_rises() {
        let shape = TerrainShape {
            size: Vec2::splat(120.0),
            spacing: 1.0,
            relief: 6.0,
            feature: 50.0,
            shapes: vec![
                Shaping::Hill {
                    at: Vec2::new(-50.0, -50.0),
                    radius: 60.0,
                    height: 12.0,
                    mark: None,
                },
                Shaping::Stream {
                    course: vec![
                        Vec2::new(-45.0, -45.0),
                        Vec2::new(0.0, -10.0),
                        Vec2::new(40.0, 30.0),
                    ],
                    depth: 0.8,
                    width: 3.0,
                    banks: 3.0,
                    mark: Some("bed".into()),
                    banks_mark: None,
                },
            ],
            ..default()
        };
        let field = Heightfield::of(&shape);
        let course = [
            Vec2::new(-45.0, -45.0),
            Vec2::new(0.0, -10.0),
            Vec2::new(40.0, 30.0),
        ];
        let mut before = f32::MAX;
        for pair in course.windows(2) {
            for step in 0..20 {
                let at = pair[0].lerp(pair[1], step as f32 / 20.0);
                let bed = field.height_at(at);
                assert!(bed <= before + 0.05, "rises to {bed} from {before} at {at}");
                before = bed;
                assert!(field.mark_at("bed", at) > 0.9);
            }
        }
        // At its source it is its depth under the ground that was there.
        let source = Vec2::new(-45.0, -45.0);
        let before = shape.at_with(source, &field.mark_names, None).0;
        assert!((field.height_at(source) - (before - 0.8)).abs() < 0.1);
    }

    #[test]
    fn a_clearing_is_level_and_the_rim_is_high() {
        let field = Heightfield::of(&valley());
        for at in [
            Vec2::new(0.0, 25.0),
            Vec2::new(5.0, 23.0),
            Vec2::new(-4.0, 28.0),
        ] {
            assert!((field.height_at(at) - 1.0).abs() < 0.05, "{at}");
            assert!(field.mark_at("clearing", at) > 0.9);
        }
        let middle = field.height_at(Vec2::new(20.0, -20.0));
        let edge = field.height_at(Vec2::new(49.5, -20.0));
        assert!(edge > middle + 5.0, "{edge} by {middle}");
    }

    #[test]
    fn the_grid_covers_the_size_and_its_heights_are_read_between_points() {
        let field = Heightfield::of(&valley());
        assert_eq!(field.size, UVec2::new(101, 81));
        assert!(field.covers(Vec2::new(-50.0, 40.0)) && !field.covers(Vec2::new(-50.5, 0.0)));
        let a = field.height(10, 10);
        let b = field.height(11, 10);
        let between = field.height_at(field.origin + Vec2::new(10.5, 10.0));
        assert!((between - (a + b) * 0.5).abs() < 1e-4);
        assert!(field.normal_at(Vec2::new(0.0, 25.0)).y > 0.99);
        assert_eq!(field.mark_names, vec!["bed", "bank", "clearing", "path"]);
    }
}

#[cfg(test)]
mod imported_tests {
    use super::*;

    #[test]
    fn an_imported_field_is_centred_and_read_between_its_points() {
        // 3 x 2 heights over 4 m by 2 m: spacing 2, first row at the least z.
        let field = Heightfield::from_heights(Vec2::new(4.0, 2.0), UVec2::new(3, 2), vec![0.0, 1.0, 2.0, 10.0, 11.0, 12.0]);
        assert_eq!(field.spacing, 2.0);
        assert_eq!(field.origin, Vec2::new(-2.0, -1.0));
        assert!(field.covers(Vec2::new(2.0, 1.0)) && !field.covers(Vec2::new(2.1, 0.0)));
        assert_eq!(field.height_at(Vec2::new(-2.0, -1.0)), 0.0);
        assert_eq!(field.height_at(Vec2::new(2.0, 1.0)), 12.0);
        assert!((field.height_at(Vec2::new(-1.0, 0.0)) - 5.5).abs() < 1e-5);
        assert_eq!(field.mark_at("anything", Vec2::ZERO), 0.0);
        assert_eq!(field.marks.len(), 6);
    }
}
