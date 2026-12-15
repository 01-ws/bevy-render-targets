//! The swell: waves that move the water's surface, the height of the water
//! at a point, and things that float on it.
//!
//! A [`Swell`] is a sum of [`WAVES`] waves, each running its own way. Water
//! in a wave goes round in a circle, so crests are sharp and troughs are
//! wide (Gerstner's wave). The shader moves the sheet's vertices by the
//! same sum this module works out, so what the game is told here is what is
//! drawn:
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_water2::WaterLevel;
//!
//! fn keep_afloat(level: WaterLevel, mut boats: Query<&mut Transform, With<Name>>) {
//!     for mut boat in &mut boats {
//!         if let Some(surface) = level.at(boat.translation) {
//!             boat.translation.y = surface.height;
//!         }
//!     }
//! }
//! ```
//!
//! [`Floats`] does that, and tilts the thing with the surface, for anything
//! it is put on.

use bevy::{ecs::system::SystemParam, prelude::*};

use crate::{
    Water,
    bed::{Bed, DEEP},
};

/// How many waves a swell is the sum of.
pub const WAVES: usize = 8;
/// How many of them, the longest, move the surface. The shorter ones only
/// tilt its shading: a mesh fine enough to carry them would be most of the
/// frame.
pub const CARRIED: usize = 5;

/// Each wave's length, as a share of [`Water::swell_length`].
const LENGTHS: [f32; WAVES] = [1.0, 0.71, 0.53, 0.37, 0.27, 0.19, 0.13, 0.09];
/// How far each wave runs to the side of [`Water::swell_towards`], in
/// degrees. A sea is not one train of waves.
const TURNS: [f32; WAVES] = [0.0, 18.0, -24.0, 35.0, -12.0, 50.0, -42.0, 8.0];
/// Where each wave starts, in radians. Fixed: the water is the same on
/// every run.
const PHASES: [f32; WAVES] = [0.0, 2.1, 4.4, 1.3, 5.6, 3.2, 0.7, 4.9];
/// How the height of a wave falls with its length: a wave half as long is
/// this power of a half as high.
const FALL: f32 = 1.2;
/// The amplitudes of the carried waves sum to this share of
/// [`Water::swell`]. They are rarely all up at once: the larger waves then
/// stand about as high as asked, trough to crest.
const SUM: f32 = 0.75;
/// Gravity, in metres a second squared: it sets how fast a wave of a
/// length travels.
const GRAVITY: f32 = 9.81;
/// A wave feels the ground where the water is shallower than this share of
/// its length, and loses height from there to the shore.
const FEELS_GROUND: f32 = 0.25;
/// The share of its height a wave still has where the water ends: it is
/// what runs up the beach and back.
const AT_SHORE: f32 = 0.35;
/// How high over the level a wave runs up dry ground before it is spent,
/// in metres.
const RUN_UP: f32 = 0.5;
/// With [`Water::viscosity`] at 1, a wave half as long is this power of a
/// half lower again than in water.
const THICK_DAMPS: f32 = 2.0;
/// With [`Water::viscosity`] at 1, the waves go at this share less than
/// their speed in water.
const THICK_SLOWS: f32 = 0.6;

/// The share of its height a wave has left in water `depth` metres deep
/// (under 0: over dry ground), where `reach` is the depth it first feels
/// the ground at. The shader has the same curve.
pub fn ease(depth: f32, reach: f32) -> f32 {
    let smooth = |share: f32| {
        let share = share.clamp(0.0, 1.0);
        share * share * (3.0 - 2.0 * share)
    };
    if depth >= 0.0 {
        AT_SHORE + (1.0 - AT_SHORE) * smooth(depth / reach)
    } else {
        AT_SHORE * (1.0 - smooth(-depth / RUN_UP))
    }
}

/// One wave of a swell.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wave {
    /// Where it runs to (X, Z), of length 1.
    pub towards: Vec2,
    /// Its wave number: 2 pi over its length, in radians a metre.
    pub number: f32,
    /// Its amplitude: how far its crest stands over the level, in metres.
    pub height: f32,
    /// How far the water goes forward and back, as a share of how far it
    /// goes up and down: 0 is a round wave, and the sum over a swell of
    /// `sharp * number * height` stays under 1, where a crest would fold.
    pub sharp: f32,
    /// How fast its angle turns, in radians a second.
    pub speed: f32,
    /// Where it starts, in radians.
    pub phase: f32,
    /// The depth of water it first feels the ground at, in metres.
    pub reach: f32,
}

/// What a swell has done to the water at a place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moved {
    /// How far the water is from where it rests (X, Y, Z), in metres.
    pub by: Vec3,
    /// The slope of the surface (along X, along Z), before the squeeze.
    pub slope: Vec2,
    /// How much the surface is drawn together there, 0 (as at rest) to
    /// under 1 (a crest about to fold). Foam comes where this is high.
    pub squeeze: f32,
}

impl Moved {
    /// The surface's normal there.
    pub fn normal(&self) -> Vec3 {
        Vec3::new(-self.slope.x, 1.0 - self.squeeze, -self.slope.y).normalize()
    }
}

/// The waves of a [`Water`], as the shader has them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swell {
    pub waves: [Wave; WAVES],
}

impl Swell {
    /// The swell a sheet of water has by its settings.
    pub fn of(water: &Water) -> Self {
        let towards = water.swell_towards.try_normalize().unwrap_or(Vec2::X);
        let length = water.swell_length.max(0.1);
        let chop = water.chop.clamp(0.0, 1.0);
        // A thick liquid damps a wave as the square of its wave number: the
        // short waves die and the long ones carry the swell. The heights
        // are still shared out to stand as high as asked.
        let thick = water.viscosity.clamp(0.0, 1.0);
        let weights = LENGTHS.map(|share| share.powf(FALL + THICK_DAMPS * thick));
        // And it is heavy and slow to move.
        let slow = 1.0 - THICK_SLOWS * thick;
        let carried: f32 = weights[..CARRIED].iter().sum();
        let unit = water.swell.max(0.0) * SUM / carried;
        let mut waves = [Wave::default(); WAVES];
        for (index, wave) in waves.iter_mut().enumerate() {
            let number = core::f32::consts::TAU / (length * LENGTHS[index]);
            let height = unit * weights[index];
            *wave = Wave {
                towards: Vec2::from_angle(TURNS[index].to_radians()).rotate(towards),
                number,
                height,
                // Each wave takes an equal share of the squeeze, so the
                // sum is `chop` at most and the surface never folds.
                sharp: if height > 0.0 {
                    chop / (number * height * WAVES as f32)
                } else {
                    0.0
                },
                // Deep water: a long wave travels faster than a short one.
                speed: (GRAVITY * number).sqrt() * slow,
                phase: PHASES[index],
                reach: length * LENGTHS[index] * FEELS_GROUND,
            };
        }
        Self { waves }
    }

    /// Whether the surface moves at all.
    pub fn is_level(&self) -> bool {
        self.waves.iter().all(|wave| wave.height == 0.0)
    }

    /// The length of the shortest wave that moves the surface, in metres.
    pub fn shortest_carried(&self) -> f32 {
        core::f32::consts::TAU / self.waves[CARRIED - 1].number
    }

    /// What the first `count` waves do to the water that rests at `rest`
    /// (world X and Z), `time` seconds in, in deep water.
    pub fn moved(&self, rest: Vec2, time: f32, count: usize) -> Moved {
        self.moved_in(rest, time, count, DEEP)
    }

    /// The same where the water is `depth` metres deep at rest: each wave
    /// has the share of its height that [`ease`] leaves it.
    pub fn moved_in(&self, rest: Vec2, time: f32, count: usize, depth: f32) -> Moved {
        let mut moved = Moved::default();
        for wave in &self.waves[..count.min(WAVES)] {
            let angle = wave.number * wave.towards.dot(rest) - wave.speed * time + wave.phase;
            let (sin, cos) = angle.sin_cos();
            let height = wave.height * ease(depth, wave.reach);
            let reach = wave.sharp * height;
            moved.by += Vec3::new(
                wave.towards.x * reach * cos,
                height * sin,
                wave.towards.y * reach * cos,
            );
            moved.slope += wave.towards * (wave.number * height * cos);
            moved.squeeze += wave.sharp * wave.number * height * sin;
        }
        moved
    }

    /// Where the water that is over `at` (world X and Z) at `time` rests,
    /// in deep water. A wave carries water sideways as well as up, so the
    /// water over a place is not the water that rests there.
    pub fn rest_under(&self, at: Vec2, time: f32) -> Vec2 {
        self.rest_with(at, time, &|_| DEEP)
    }

    fn rest_with(&self, at: Vec2, time: f32, depth: &dyn Fn(Vec2) -> f32) -> Vec2 {
        let mut rest = at;
        // Each step takes back the sideways move of the guess before. The
        // squeeze is under 1, so the steps close in.
        for _ in 0..6 {
            rest = at - self.moved_in(rest, time, CARRIED, depth(rest)).by.xz();
        }
        rest
    }

    /// The surface over `at` (world X and Z) at `time`, in deep water: how
    /// high it stands over the level, and what the waves have done there.
    pub fn over(&self, at: Vec2, time: f32) -> Moved {
        self.moved(self.rest_under(at, time), time, CARRIED)
    }

    /// The same over a [`Bed`], with the water's level at `level`. Also how
    /// deep the water is where it rests, before the waves.
    pub fn over_bed(&self, at: Vec2, time: f32, bed: &Bed, level: f32) -> (Moved, f32) {
        let depth = |rest: Vec2| bed.depth_at(rest, level);
        let rest = self.rest_with(at, time, &depth);
        let deep = depth(rest);
        (self.moved_in(rest, time, CARRIED, deep), deep)
    }
}

/// The water's surface at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// The height of the surface there, in the world.
    pub height: f32,
    /// Which way the surface faces there.
    pub normal: Vec3,
    /// How far the point asked about is under the surface, in metres. Under
    /// 0 it is over the water.
    pub depth: f32,
    /// How much water stands over the ground there, in metres: under 0 the
    /// ground is dry. Known where the sheet has a [`Bed`]; elsewhere it is
    /// [`DEEP`].
    pub water: f32,
}

impl Surface {
    /// The height of the ground under the water there, where it is known.
    pub fn ground(&self) -> Option<f32> {
        (self.water < DEEP).then_some(self.height - self.water)
    }
}

/// The height of the water anywhere, for a game: a system parameter.
///
/// The clock is the one the shader has (`Time::elapsed_secs_wrapped`), so
/// the answer is the surface that is drawn this frame.
#[derive(SystemParam)]
pub struct WaterLevel<'w, 's> {
    waters: Query<
        'w,
        's,
        (
            &'static Water,
            &'static GlobalTransform,
            Option<&'static Bed>,
            Option<&'static crate::fill::Filled>,
        ),
    >,
    time: Res<'w, Time>,
}

impl WaterLevel<'_, '_> {
    /// The surface of the water `point` is over or under, if it is within a
    /// sheet. Where two sheets overlap, the higher one.
    pub fn at(&self, point: Vec3) -> Option<Surface> {
        let time = self.time.elapsed_secs_wrapped();
        self.waters
            .iter()
            .filter_map(|(water, transform, bed, filled)| match filled {
                Some(filled) => filled.surface_at(point),
                None => surface_of(water, transform, bed, point, time),
            })
            .max_by(|one, other| one.height.total_cmp(&other.height))
    }
}

/// The surface of one sheet at `point`, if `point` is within its edges.
/// With the sheet's [`Bed`] the waves are the ones that ease in the
/// shallows, as drawn.
pub fn surface_of(
    water: &Water,
    transform: &GlobalTransform,
    bed: Option<&Bed>,
    point: Vec3,
    time: f32,
) -> Option<Surface> {
    let local = transform.affine().inverse().transform_point3(point);
    if local.x.abs() > water.size.x * 0.5 || local.z.abs() > water.size.y * 0.5 {
        return None;
    }
    let level = transform.translation().y;
    // The water's own clock, as the shader has it.
    let time = time * water.pace;
    let swell = Swell::of(water);
    let (moved, deep) = match bed {
        Some(bed) => swell.over_bed(point.xz(), time, bed, level),
        None => (swell.over(point.xz(), time), DEEP),
    };
    let height = level + moved.by.y;
    Some(Surface {
        height,
        normal: moved.normal(),
        depth: height - point.y,
        water: if deep < DEEP { deep + moved.by.y } else { DEEP },
    })
}

/// Rides the water: each frame the entity is set on the surface of the
/// [`Water`] it is over, and leans with it. Off the water it is left alone.
///
/// It keeps its place and its heading; only its height and its lean are the
/// water's. The game moves it about as it would anything.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
#[require(Transform)]
pub struct Floats {
    /// How deep its origin sits under the surface, in metres. Under 0 it
    /// rides above.
    pub draught: f32,
    /// How wide and long it is on the water (its own X and Z), in metres.
    /// The surface is read across this, so a long hull spans the short
    /// waves that would toss a cork.
    pub size: Vec2,
    /// How much it leans with the surface, 0 (stays upright) to 1.
    pub lean: f32,
    /// How many seconds it takes to come most of the way to the surface:
    /// a heavy thing lags the waves. 0 follows at once.
    pub lag: f32,
    /// How far its lowest point is under its origin, in metres. Where the
    /// ground is known ([`Bed`]) and the water is too shallow to carry it,
    /// it sits on the ground.
    pub keel: f32,
}

impl Default for Floats {
    fn default() -> Self {
        Self {
            draught: 0.0,
            size: Vec2::splat(1.0),
            lean: 1.0,
            lag: 0.0,
            keel: 0.0,
        }
    }
}

/// Puts everything that [`Floats`] on the water.
pub(crate) fn float(
    level: WaterLevel,
    time: Res<Time>,
    parents: Query<&GlobalTransform>,
    mut floating: Query<(&Floats, &mut Transform, &GlobalTransform, Option<&ChildOf>)>,
) {
    for (floats, mut transform, global, parent) in &mut floating {
        let (_, rotation, place) = global.to_scale_rotation_translation();
        // Its heading: its own forward, laid flat.
        let forward = (rotation * Vec3::NEG_Z).with_y(0.0);
        let forward = forward.try_normalize().unwrap_or(Vec3::NEG_Z);
        let side = forward.cross(Vec3::Y);
        let half = floats.size.max(Vec2::splat(0.01)) * 0.5;
        let corners = [
            place + side * half.x + forward * half.y,
            place - side * half.x + forward * half.y,
            place + side * half.x - forward * half.y,
            place - side * half.x - forward * half.y,
        ];
        let Some(middle) = level.at(place) else {
            continue;
        };
        // The water under each corner; a corner past the sheet's edge has
        // the middle's.
        let heights = corners.map(|corner| level.at(corner).map_or(middle.height, |at| at.height));
        let height = (heights.iter().sum::<f32>() + middle.height) / 5.0;
        // The plane through the four corners.
        let rise_side = (heights[0] + heights[2] - heights[1] - heights[3]) / (4.0 * half.x);
        let rise_forward = (heights[0] + heights[1] - heights[2] - heights[3]) / (4.0 * half.y);
        let up = (Vec3::Y - side * rise_side - forward * rise_forward).normalize();
        let up = Vec3::Y.lerp(up, floats.lean.clamp(0.0, 1.0)).normalize();
        let level_heading = Quat::from_rotation_arc(Vec3::NEG_Z, forward);
        let wanted_rotation = Quat::from_rotation_arc(Vec3::Y, up) * level_heading;
        // Afloat, or aground where the water does not carry it.
        let afloat = height - floats.draught;
        let aground = middle.ground().map(|ground| ground + floats.keel);
        let wanted_place = place.with_y(aground.map_or(afloat, |aground| afloat.max(aground)));

        let share = if floats.lag > 0.0 {
            1.0 - (-time.delta_secs() / floats.lag).exp()
        } else {
            1.0
        };
        let new_place = place.lerp(wanted_place, share);
        let new_rotation = rotation.slerp(wanted_rotation, share);

        // The transform is the entity's own; the surface is the world's.
        let (local_place, local_rotation) =
            match parent.and_then(|parent| parents.get(parent.parent()).ok()) {
                Some(parent) => {
                    let back = parent.affine().inverse();
                    let (_, parent_rotation, _) = parent.to_scale_rotation_translation();
                    (
                        back.transform_point3(new_place),
                        parent_rotation.inverse() * new_rotation,
                    )
                }
                None => (new_place, new_rotation),
            };
        if transform.translation != local_place {
            transform.translation = local_place;
        }
        if transform.rotation != local_rotation {
            transform.rotation = local_rotation;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sea() -> Water {
        Water {
            size: Vec2::splat(200.0),
            swell: 1.2,
            swell_length: 18.0,
            swell_towards: Vec2::new(1.0, 0.4),
            chop: 0.8,
            ..default()
        }
    }

    /// A few places and times, spread out, the same on every run.
    fn samples() -> impl Iterator<Item = (Vec2, f32)> {
        (0..400).map(|index| {
            let index = index as f32;
            (
                Vec2::new((index * 7.31) % 150.0 - 75.0, (index * 3.77) % 150.0 - 75.0),
                (index * 0.613) % 90.0,
            )
        })
    }

    #[test]
    fn still_water_is_level() {
        let swell = Swell::of(&Water::default());
        assert!(swell.is_level());
        for (at, time) in samples() {
            let moved = swell.over(at, time);
            assert_eq!(moved.by, Vec3::ZERO);
            assert_eq!(moved.normal(), Vec3::Y);
        }
    }

    #[test]
    fn the_height_told_is_the_height_drawn() {
        // The shader moves the water that rests at a place. Asked about
        // the place that water is then over, the answer is its height.
        let swell = Swell::of(&sea());
        for (rest, time) in samples() {
            let drawn = swell.moved(rest, time, CARRIED);
            let over = rest + drawn.by.xz();
            let found = swell.rest_under(over, time);
            assert!((found - rest).length() < 1e-3, "{found} for {rest}");
            assert!((swell.over(over, time).by.y - drawn.by.y).abs() < 1e-3);
        }
    }

    #[test]
    fn a_crest_never_folds() {
        for chop in [0.0, 0.5, 1.0, 7.0] {
            let swell = Swell::of(&Water { chop, ..sea() });
            let most: f32 = swell
                .waves
                .iter()
                .map(|wave| wave.sharp * wave.number * wave.height)
                .sum();
            assert!(most <= 1.0 + 1e-5, "chop {chop}: {most}");
            for (rest, time) in samples() {
                assert!(swell.moved(rest, time, WAVES).squeeze < 1.0);
            }
        }
    }

    #[test]
    fn the_swell_stands_about_as_high_as_asked() {
        let water = sea();
        let swell = Swell::of(&water);
        let (low, high) = samples().fold((f32::MAX, f32::MIN), |(low, high), (at, time)| {
            let height = swell.over(at, time).by.y;
            (low.min(height), high.max(height))
        });
        let stood = high - low;
        assert!(
            stood > water.swell * 0.7 && stood < water.swell * 1.5,
            "asked {}, stood {stood}",
            water.swell
        );
    }

    #[test]
    fn a_thick_liquid_has_slower_heavier_waves() {
        let water = sea();
        let lava = Water {
            viscosity: 1.0,
            ..sea()
        };
        let (thin, thick) = (Swell::of(&water), Swell::of(&lava));
        // Water is as it was without the setting.
        assert_eq!(
            Swell::of(&Water {
                viscosity: 0.0,
                ..sea()
            }),
            thin
        );
        // The short waves die, the long ones carry it; all of them slower.
        let share = |swell: &Swell, index: usize| swell.waves[index].height / swell.waves[0].height;
        assert!(share(&thick, 4) < share(&thin, 4) * 0.2);
        assert!(thick.waves[0].height > thin.waves[0].height);
        for (one, other) in thin.waves.iter().zip(&thick.waves) {
            assert!((other.speed / one.speed - 0.4).abs() < 1e-5);
            assert_eq!(one.number, other.number);
        }
        // It still stands about as high as asked, and never folds.
        let (low, high) = samples().fold((f32::MAX, f32::MIN), |(low, high), (at, time)| {
            let height = thick.over(at, time).by.y;
            (low.min(height), high.max(height))
        });
        assert!(
            high - low > lava.swell * 0.7 && high - low < lava.swell * 1.6,
            "{}",
            high - low
        );
        for (rest, time) in samples() {
            assert!(thick.moved(rest, time, WAVES).squeeze < 1.0);
        }
        // And the game is told the surface that is drawn.
        for (rest, time) in samples().take(50) {
            let drawn = thick.moved(rest, time, CARRIED);
            let over = rest + drawn.by.xz();
            assert!((thick.over(over, time).by.y - drawn.by.y).abs() < 1e-3);
        }
    }

    #[test]
    fn a_long_wave_outruns_a_short_one() {
        let swell = Swell::of(&sea());
        for pair in swell.waves.windows(2) {
            let speed = |wave: &Wave| wave.speed / wave.number;
            assert!(speed(&pair[0]) > speed(&pair[1]));
        }
    }

    #[test]
    fn the_surface_is_asked_for_within_the_sheet_only() {
        let water = Water {
            size: Vec2::new(10.0, 4.0),
            ..sea()
        };
        let sheet = GlobalTransform::from(Transform::from_xyz(100.0, 3.0, 0.0));
        let inside = surface_of(&water, &sheet, None, Vec3::new(104.0, 0.0, 1.0), 2.0).unwrap();
        assert!((inside.height - 3.0).abs() < water.swell);
        assert!((inside.depth - inside.height).abs() < 1e-6);
        // Without a bed the ground is not known.
        assert_eq!(inside.water, DEEP);
        assert!(inside.ground().is_none());
        assert!(surface_of(&water, &sheet, None, Vec3::new(106.0, 0.0, 0.0), 2.0).is_none());
        assert!(surface_of(&water, &sheet, None, Vec3::new(100.0, 0.0, 2.5), 2.0).is_none());
    }

    /// A beach under the sea: the ground is at the level at x = 0 and
    /// falls a metre in eight towards -X.
    fn beach() -> Bed {
        let corner = |x: f32, z: f32| Vec3::new(x, x / 8.0, z);
        Bed::of(
            Vec2::ZERO,
            Vec2::splat(200.0),
            0.0,
            sea().lip(),
            0.25,
            [
                [
                    corner(-100.0, -100.0),
                    corner(-100.0, 100.0),
                    corner(100.0, 100.0),
                ],
                [
                    corner(-100.0, -100.0),
                    corner(100.0, 100.0),
                    corner(100.0, -100.0),
                ],
            ],
        )
    }

    #[test]
    fn a_wave_eases_from_where_it_feels_the_ground_to_the_shore() {
        assert_eq!(ease(DEEP, 4.0), 1.0);
        assert_eq!(ease(4.0, 4.0), 1.0);
        assert!((ease(0.0, 4.0) - AT_SHORE).abs() < 1e-6);
        assert!(ease(2.0, 4.0) > AT_SHORE && ease(2.0, 4.0) < 1.0);
        assert!(ease(-0.25, 4.0) > 0.0 && ease(-0.25, 4.0) < AT_SHORE);
        assert_eq!(ease(-RUN_UP, 4.0), 0.0);
        assert_eq!(ease(-3.0, 4.0), 0.0);

        // Over the beach the waves stand lower the shallower the water.
        let swell = Swell::of(&sea());
        let bed = beach();
        let stands = |x: f32| {
            let (low, high) = (0..200).fold((f32::MAX, f32::MIN), |(low, high), index| {
                let time = index as f32 * 0.37;
                let height = swell
                    .over_bed(Vec2::new(x, index as f32 * 0.9 - 90.0), time, &bed, 0.0)
                    .0
                    .by
                    .y;
                (low.min(height), high.max(height))
            });
            high - low
        };
        let (deep, shallow, ashore) = (stands(-80.0), stands(-6.0), stands(8.0));
        assert!(deep > 0.9, "{deep}");
        assert!(
            shallow < deep * 0.75 && shallow > deep * 0.3,
            "{shallow} of {deep}"
        );
        assert!(ashore < 0.01, "{ashore}");
    }

    #[test]
    fn over_a_bed_the_height_told_is_still_the_height_drawn() {
        // The shader moves the water that rests at a place by the waves
        // that the depth there leaves.
        let swell = Swell::of(&sea());
        let bed = beach();
        for (rest, time) in samples() {
            let depth = bed.depth_at(rest, 0.0);
            let drawn = swell.moved_in(rest, time, CARRIED, depth);
            let over = rest + drawn.by.xz();
            let (told, _) = swell.over_bed(over, time, &bed, 0.0);
            assert!(
                (told.by.y - drawn.by.y).abs() < 2e-3,
                "{} for {}",
                told.by.y,
                drawn.by.y
            );
        }
    }

    #[test]
    fn what_floats_runs_aground_where_the_water_is_too_shallow() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .add_systems(Update, float);
        app.world_mut().spawn((
            Water {
                shore: true,
                ..sea()
            },
            beach(),
            Transform::default(),
        ));
        let boat = Floats {
            draught: 0.3,
            keel: 0.5,
            ..default()
        };
        // In 5 m of water, and on the beach where the ground is 1 m up.
        let afloat = app
            .world_mut()
            .spawn((boat, Transform::from_xyz(-40.0, 9.0, 0.0)))
            .id();
        let aground = app
            .world_mut()
            .spawn((boat, Transform::from_xyz(8.0, 9.0, 0.0)))
            .id();
        app.update();
        app.update();
        let height = |entity| app.world().get::<Transform>(entity).unwrap().translation.y;
        assert!(height(afloat).abs() < 1.2);
        // The ground is 1 m up there and its keel half a metre under it.
        assert!((height(aground) - 1.5).abs() < 0.02, "{}", height(aground));
    }

    #[test]
    fn what_floats_is_set_on_the_surface() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .add_systems(Update, float);
        let water = sea();
        app.world_mut()
            .spawn((water.clone(), Transform::from_xyz(0.0, 5.0, 0.0)));
        let cork = app
            .world_mut()
            .spawn((
                Floats {
                    draught: 0.1,
                    size: Vec2::splat(0.05),
                    ..default()
                },
                Transform::from_xyz(12.0, 40.0, -7.0),
            ))
            .id();
        let ashore = app
            .world_mut()
            .spawn((Floats::default(), Transform::from_xyz(500.0, 40.0, 0.0)))
            .id();
        // Twice: once for the transforms to reach the world, once to float.
        app.update();
        app.update();
        let time = app.world().resource::<Time>().elapsed_secs_wrapped();
        let place = app.world().get::<Transform>(cork).unwrap().translation;
        let surface = 5.0 + Swell::of(&water).over(Vec2::new(12.0, -7.0), time).by.y;
        assert!(
            (place.y - (surface - 0.1)).abs() < 0.02,
            "{} against {surface}",
            place.y
        );
        assert_eq!(place.xz(), Vec2::new(12.0, -7.0));
        // Off the water nothing touches it.
        assert_eq!(
            app.world().get::<Transform>(ashore).unwrap().translation.y,
            40.0
        );
    }
}
