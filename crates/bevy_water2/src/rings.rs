//! Rings on the water: what a thing leaves when it moves through the water,
//! bobs in it, or falls into it.
//!
//! Put [`Stirs`] on anything that is in the water. As it moves, rings spread
//! from where it has been; a boat under way leaves a wake, the V its rings
//! make together, and churned foam behind it. For something that happens
//! once (a stone thrown in), write a [`Splash`].
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_water2::{Floats, Splash, Stirs};
//!
//! fn launch_a_boat(mut commands: Commands, mut splashes: MessageWriter<Splash>) {
//!     commands.spawn((Floats::default(), Stirs { strength: 1.0, size: 1.5 }));
//!     splashes.write(Splash { at: Vec3::new(4.0, 0.0, 2.0), strength: 1.0 });
//! }
//! ```
//!
//! A sheet keeps its last [`RINGS`] rings and the shader draws them: they
//! tilt the surface's shading and carry foam. They are centimetres high, so
//! they do not move the surface and [`WaterLevel`](crate::WaterLevel) does
//! not count them.

use bevy::prelude::*;

use crate::{Filled, Water, WaterMaterial, bed::Bed, swell::surface_of};

/// How many rings a sheet of water keeps. A new one takes the place of the
/// oldest.
pub const RINGS: usize = 32;
/// How long a ring lasts, in seconds. The shader has the same.
pub const RING_LIFE: f32 = 7.0;
/// The slowest a thing moves through the water, or up and down in it,
/// before it leaves rings, in metres a second.
const STILL: f32 = 0.25;
/// The speed at which a thing stirs the water as much as its strength says.
const FULL_SPEED: f32 = 3.0;

/// Stirs the water it is in: rings spread from it as it moves.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
#[require(Transform)]
pub struct Stirs {
    /// How much, 0 to 1 and over: 1 is a boat under way.
    pub strength: f32,
    /// How big it is where it meets the water, in metres. It leaves a ring
    /// each time it has moved about that far.
    pub size: f32,
}

impl Default for Stirs {
    fn default() -> Self {
        Self {
            strength: 1.0,
            size: 1.0,
        }
    }
}

/// Moves its entity about where it started, on a smooth path that is the
/// same on every run (two slow waves each way, by `seed`): a stirring stick
/// for a showcase or a test, with [`Stirs`] beside it. It goes as far as
/// `reach` from its start (X, Z) and round its path in about `seconds`.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
#[require(Transform)]
pub struct Wanders {
    pub reach: Vec2,
    pub seconds: f32,
    pub seed: u32,
}

impl Default for Wanders {
    fn default() -> Self {
        Self {
            reach: Vec2::splat(1.5),
            seconds: 20.0,
            seed: 1,
        }
    }
}

impl Wanders {
    /// Where it is, from its start, `time` seconds in: within `reach`.
    pub fn offset(&self, time: f32) -> Vec2 {
        let seed = self.seed as f32;
        let turn = core::f32::consts::TAU / self.seconds.max(0.1);
        // Each way, two waves whose rates are not in a simple ratio, so the
        // path does not close soon; each starts where the seed puts it.
        let way = |rate: f32, other: f32, phase: f32| {
            (rate * turn * time + phase).sin() * 0.7
                + (other * turn * time + phase * 1.7).sin() * 0.3
        };
        Vec2::new(
            way(1.0, 2.31, seed * 1.37),
            way(1.41, 0.83, seed * 2.11 + 0.5),
        ) * self.reach
    }
}

/// Where a [`Wanders`] started.
#[derive(Component, Clone, Copy, Debug)]
pub(crate) struct WandersFrom(Vec3);

/// Moves everything that [`Wanders`].
pub(crate) fn wander(
    mut commands: Commands,
    time: Res<Time>,
    mut wandering: Query<(Entity, &Wanders, &mut Transform, Option<&WandersFrom>)>,
) {
    let now = time.elapsed_secs();
    for (entity, wanders, mut transform, from) in &mut wandering {
        let Some(WandersFrom(start)) = from.copied() else {
            commands
                .entity(entity)
                .insert(WandersFrom(transform.translation));
            continue;
        };
        let offset = wanders.offset(now);
        transform.translation = start + Vec3::new(offset.x, 0.0, offset.y);
    }
}

/// Where a [`Stirs`] was, for the plugin.
#[derive(Component, Clone, Copy, Debug)]
pub(crate) struct Stirred {
    /// Where it was a frame ago, and how far over the water.
    was: Vec3,
    over: f32,
    /// Where it left its last ring, and when.
    ring_at: Vec3,
    ring_when: f32,
}

/// Something lands in the water at `at`: one ring. Written by the game.
#[derive(Message, Clone, Copy, Debug)]
pub struct Splash {
    pub at: Vec3,
    /// How big, 0 to 1 and over.
    pub strength: f32,
}

/// The rings on a sheet of water, newest last written. On every [`Water`].
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Rings {
    /// Each ring: the world X and Z of its middle, when it began (on the
    /// shader's clock, `Time::elapsed_secs_wrapped`), and its strength; 0
    /// is no ring.
    pub list: [Vec4; RINGS],
    /// How wide the widest thing that has stirred it is, in metres: how wide
    /// a trail it leaves is ([`Water::trail`]).
    pub width: f32,
    next: usize,
}

impl Default for Rings {
    fn default() -> Self {
        Self {
            list: [Vec4::ZERO; RINGS],
            width: 0.0,
            next: 0,
        }
    }
}

impl Rings {
    /// Adds a ring, in place of the oldest.
    pub fn add(&mut self, at: Vec2, when: f32, strength: f32) {
        self.list[self.next] = Vec4::new(at.x, at.y, when, strength.max(0.0));
        self.next = (self.next + 1) % RINGS;
    }

    /// How many of its places hold a ring.
    pub fn count(&self) -> usize {
        self.list.iter().filter(|ring| ring.w > 0.0).count()
    }
}

/// Whether `point` is over a sheet, and how far over its surface.
fn over_water(
    water: &Water,
    transform: &GlobalTransform,
    bed: Option<&Bed>,
    filled: Option<&Filled>,
    point: Vec3,
    time: f32,
) -> Option<f32> {
    let surface = match filled {
        Some(filled) => filled.surface_at(point),
        None => surface_of(water, transform, bed, point, time),
    }?;
    // On dry ground there is nothing to stir.
    (surface.water > 0.02).then_some(-surface.depth)
}

/// Leaves rings where things stir the water, and hands each sheet's rings
/// to its shader.
#[allow(clippy::type_complexity)]
pub(crate) fn stir(
    mut commands: Commands,
    time: Res<Time>,
    mut splashes: MessageReader<Splash>,
    mut stirring: Query<(Entity, &Stirs, &GlobalTransform, Option<&mut Stirred>)>,
    mut waters: Query<(
        &Water,
        &GlobalTransform,
        Option<&Bed>,
        Option<&Filled>,
        &mut Rings,
        &MeshMaterial3d<WaterMaterial>,
    )>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    let now = time.elapsed_secs_wrapped();
    let frame = time.delta_secs().max(1e-4);
    let mut new_rings: Vec<(Vec3, f32, f32)> = splashes
        .read()
        .map(|splash| (splash.at, splash.strength, 0.0))
        .collect();

    for (entity, stirs, transform, stirred) in &mut stirring {
        let place = transform.translation();
        // How far over the water it is, on the first sheet it is over.
        let over = waters.iter().find_map(|(water, sheet, bed, filled, ..)| {
            over_water(water, sheet, bed, filled, place, now)
        });
        let Some(mut stirred) = stirred else {
            commands.entity(entity).insert(Stirred {
                was: place,
                over: over.unwrap_or(0.0),
                ring_at: place,
                ring_when: now,
            });
            continue;
        };
        let along = (place - stirred.was).xz().length() / frame;
        // Up and down against the water, not with it: a thing that rides
        // a wave does not stir it.
        let bobbing = over.map_or(0.0, |over| (over - stirred.over).abs() / frame);
        stirred.was = place;
        stirred.over = over.unwrap_or(0.0);
        // Out of the water, or well clear of it, it stirs nothing.
        if over.is_none_or(|over| over.abs() >= stirs.size + 1.0) {
            stirred.ring_at = place;
            stirred.ring_when = now;
            continue;
        }
        let since = (now - stirred.ring_when).rem_euclid(3600.0);
        let moved = (place - stirred.ring_at).xz().length();
        let spacing = stirs.size.max(0.3) * 0.8;
        let under_way = along > STILL && moved >= spacing;
        let bobs = bobbing > STILL && since > 0.6;
        if under_way || bobs {
            let speed = if under_way { along } else { bobbing * 1.5 };
            let strength = stirs.strength * (speed / FULL_SPEED).clamp(0.15, 1.2);
            new_rings.push((place, strength, stirs.size));
            stirred.ring_at = place;
            stirred.ring_when = now;
        }
    }

    for (water, transform, bed, filled, mut rings, material) in &mut waters {
        let mut added = false;
        for (at, strength, size) in &new_rings {
            if over_water(water, transform, bed, filled, *at, now).is_some() {
                rings.add(at.xz(), now, *strength);
                rings.width = rings.width.max(*size);
                added = true;
            }
        }
        if added && let Some(mut material) = materials.get_mut(&material.0) {
            material.extension.set_rings(&rings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wanderer_keeps_within_its_reach_moves_smoothly_and_repeats() {
        let wanders = Wanders {
            reach: Vec2::new(2.0, 1.0),
            seconds: 12.0,
            seed: 3,
        };
        let mut was = wanders.offset(0.0);
        let mut far = Vec2::ZERO;
        for step in 1..2000 {
            let time = step as f32 * 0.05;
            let at = wanders.offset(time);
            assert!(at.x.abs() <= 2.0 + 1e-4 && at.y.abs() <= 1.0 + 1e-4);
            // No jumps: at most a couple of metres a second.
            assert!((at - was).length() < 0.15, "{at} after {was}");
            far = far.max(at.abs());
            was = at;
        }
        // It goes about its reach, and the same way on every run.
        assert!(far.x > 1.4 && far.y > 0.7, "{far}");
        assert_eq!(wanders.offset(17.3), wanders.offset(17.3));
        assert_ne!(
            wanders.offset(5.0),
            Wanders { seed: 4, ..wanders }.offset(5.0)
        );
    }

    #[test]
    fn a_new_ring_takes_the_place_of_the_oldest() {
        let mut rings = Rings::default();
        assert_eq!(rings.count(), 0);
        for index in 0..RINGS + 3 {
            rings.add(Vec2::splat(index as f32), index as f32, 1.0);
        }
        assert_eq!(rings.count(), RINGS);
        // The first three places hold the last three rings.
        assert_eq!(rings.list[2].z, (RINGS + 2) as f32);
        assert_eq!(rings.list[3].z, 3.0);
    }

    #[test]
    fn a_thing_under_way_leaves_rings_and_a_thing_at_rest_does_not() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, AssetPlugin::default()))
            .init_asset::<WaterMaterial>()
            .add_message::<Splash>()
            .add_systems(Update, (advance, stir).chain());
        fn advance(time: Res<Time>, mut boats: Query<&mut Transform, With<Name>>) {
            for mut boat in &mut boats {
                boat.translation.x += 4.0 * time.delta_secs().max(1.0 / 60.0);
            }
        }
        let water = app
            .world_mut()
            .spawn((
                Water {
                    size: Vec2::splat(400.0),
                    ..default()
                },
                Rings::default(),
                MeshMaterial3d::<WaterMaterial>(Handle::default()),
                Transform::default(),
            ))
            .id();
        app.world_mut().spawn((
            Stirs::default(),
            Name::new("under way"),
            Transform::default(),
        ));
        app.world_mut()
            .spawn((Stirs::default(), Transform::from_xyz(50.0, 0.0, 50.0)));
        // Far over the water: it stirs nothing.
        app.world_mut().spawn((
            Stirs::default(),
            Name::new("flying"),
            Transform::from_xyz(0.0, 30.0, 9.0),
        ));
        for _ in 0..90 {
            app.update();
        }
        let rings = app.world().get::<Rings>(water).unwrap();
        assert!(rings.count() >= 3, "{}", rings.count());
        // All of them on the boat's course.
        assert!(
            rings
                .list
                .iter()
                .filter(|ring| ring.w > 0.0)
                .all(|ring| ring.y.abs() < 1e-3)
        );

        // A splash is a ring where it lands; off the water it is none.
        app.world_mut().write_message(Splash {
            at: Vec3::new(-90.0, 0.0, 70.0),
            strength: 1.0,
        });
        app.world_mut().write_message(Splash {
            at: Vec3::new(900.0, 0.0, 0.0),
            strength: 1.0,
        });
        app.update();
        let rings = app.world().get::<Rings>(water).unwrap();
        assert!(
            rings
                .list
                .iter()
                .any(|ring| ring.x == -90.0 && ring.y == 70.0)
        );
        assert!(!rings.list.iter().any(|ring| ring.x == 900.0));
    }
}
