//! Growth: copies placed by rules over the ground, not by hand.
//!
//! A forest is not laid one tree at a time. A [`GrowthRule`] says how a
//! kind of plant grows: how many to a square metre at most, how far apart,
//! how large, how far it leans. Where it may grow, and how well, is asked of
//! the caller for each place ([`grow`]'s `fitness`): the ground's height
//! there, which way it faces, and a chance from 0 to 1 (0 on a path, 1 in
//! a clearing; whatever the game's ground says).
//!
//! Plants are placed largest first. A plant with a footprint keeps every
//! later one with a footprint out of it: no tree grows in another's trunk,
//! and a boulder is not under a spruce. Plants without one (grass) grow
//! anywhere their chance allows.
//!
//! The same seed places the same plants: a scene grown here is the same on
//! every machine and every run.

use bevy::{platform::collections::HashMap, prelude::*};

use crate::Placement;

/// How a kind of plant grows.
#[derive(Clone, Debug, PartialEq)]
pub struct GrowthRule {
    /// The kinds of the table it places, one picked at random for each
    /// plant: the variants of one species.
    pub kinds: Vec<usize>,
    /// How many grow to a square metre where the chance is 1.
    pub density: f32,
    /// The least distance between two of these, in metres.
    pub spacing: f32,
    /// The least and the most size, as a scale of the kind's mesh.
    pub scale: [f32; 2],
    /// The radius kept clear round it at scale 1, in metres; 0 keeps none.
    pub footprint: f32,
    /// The most it leans from upright, in degrees.
    pub lean: f32,
    /// How much it stands with the ground's slope and not upright, 0 to 1:
    /// grass and stones lie with the ground, trees stand up.
    pub follow_ground: f32,
    /// How far into the ground it is set, as a share of its scale, in
    /// metres at scale 1: a trunk's foot under a slope's high side.
    pub sink: f32,
}

impl Default for GrowthRule {
    fn default() -> Self {
        Self {
            kinds: vec![0],
            density: 0.05,
            spacing: 2.0,
            scale: [0.8, 1.2],
            footprint: 0.0,
            lean: 2.0,
            follow_ground: 0.0,
            sink: 0.0,
        }
    }
}

/// The ground at a place, and how well a plant does there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fitness {
    pub height: f32,
    pub normal: Vec3,
    /// 0 (it does not grow here) to 1.
    pub chance: f32,
}

/// A number from 0 to 1 for a place and a seed.
fn random(cell: IVec2, seed: u32, salt: u32) -> f32 {
    let mut state = (cell.x as u32).wrapping_mul(0x9e37_79b9)
        ^ (cell.y as u32).wrapping_mul(0x85eb_ca6b)
        ^ seed.wrapping_mul(0xc2b2_ae35)
        ^ salt.wrapping_mul(0x27d4_eb2f);
    state ^= state >> 15;
    state = state.wrapping_mul(0x2c1b_3c6d);
    state ^= state >> 12;
    state = state.wrapping_mul(0x297a_2d39);
    state ^= state >> 15;
    (state >> 8) as f32 / (1u32 << 24) as f32
}

/// Copies of plants over `area` (world X and Z), by `rules` in order.
/// `fitness(rule, at)` says what the ground is at `at` for the rule's
/// plants, or `None` where they cannot be.
pub fn grow(
    area: Rect,
    rules: &[GrowthRule],
    seed: u32,
    fitness: impl Fn(usize, Vec2) -> Option<Fitness>,
) -> Vec<(usize, Placement)> {
    const BUCKET: f32 = 4.0;
    let mut kept: HashMap<IVec2, Vec<(Vec2, f32)>> = HashMap::default();
    let bucket_of = |at: Vec2| (at / BUCKET).floor().as_ivec2();
    let mut out = Vec::new();
    for (rule_index, rule) in rules.iter().enumerate() {
        if rule.kinds.is_empty() || rule.density <= 0.0 {
            continue;
        }
        let rule_seed = seed.wrapping_add(rule_index as u32 * 7919);
        // One candidate to a cell of the spacing's size, kept with the
        // share that makes the density.
        let spacing = rule.spacing.max(0.05);
        let keep = (rule.density * spacing * spacing).min(1.0);
        let first = (area.min / spacing).floor().as_ivec2();
        let last = (area.max / spacing).ceil().as_ivec2();
        for z in first.y..last.y {
            for x in first.x..last.x {
                let cell = IVec2::new(x, z);
                if random(cell, rule_seed, 1) > keep {
                    continue;
                }
                let jitter = Vec2::new(random(cell, rule_seed, 2), random(cell, rule_seed, 3));
                let at = (cell.as_vec2() + jitter) * spacing;
                if !area.contains(at) {
                    continue;
                }
                let Some(ground) = fitness(rule_index, at) else {
                    continue;
                };
                if random(cell, rule_seed, 4) > ground.chance {
                    continue;
                }
                let scale =
                    rule.scale[0] + (rule.scale[1] - rule.scale[0]) * random(cell, rule_seed, 5);
                let radius = rule.footprint * scale;
                if radius > 0.0 {
                    let bucket = bucket_of(at);
                    let reach = (radius / BUCKET).ceil() as i32 + 1;
                    let crowded = (-reach..=reach).any(|dz| {
                        (-reach..=reach).any(|dx| {
                            kept.get(&(bucket + IVec2::new(dx, dz)))
                                .is_some_and(|others| {
                                    others.iter().any(|(other, other_radius)| {
                                        other.distance(at) < radius + other_radius
                                    })
                                })
                        })
                    });
                    if crowded {
                        continue;
                    }
                    kept.entry(bucket).or_default().push((at, radius));
                }
                let kind = rule.kinds[((random(cell, rule_seed, 6) * rule.kinds.len() as f32)
                    as usize)
                    .min(rule.kinds.len() - 1)];
                let yaw =
                    Quat::from_rotation_y(random(cell, rule_seed, 7) * core::f32::consts::TAU);
                let lean_axis = Vec3::new(
                    random(cell, rule_seed, 8) - 0.5,
                    0.0,
                    random(cell, rule_seed, 9) - 0.5,
                )
                .try_normalize()
                .unwrap_or(Vec3::X);
                let lean = Quat::from_axis_angle(
                    lean_axis,
                    rule.lean.to_radians() * random(cell, rule_seed, 10),
                );
                let follow = Quat::from_rotation_arc(Vec3::Y, ground.normal.normalize())
                    .slerp(Quat::IDENTITY, 1.0 - rule.follow_ground.clamp(0.0, 1.0));
                out.push((
                    kind,
                    Placement {
                        translation: Vec3::new(at.x, ground.height - rule.sink * scale, at.y),
                        rotation: (follow * lean * yaw).normalize(),
                        scale,
                    },
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(_: usize, _: Vec2) -> Option<Fitness> {
        Some(Fitness {
            height: 2.0,
            normal: Vec3::Y,
            chance: 1.0,
        })
    }

    #[test]
    fn plants_grow_as_densely_as_asked_and_the_same_every_time() {
        let area = Rect::new(-50.0, -50.0, 50.0, 50.0);
        let rule = GrowthRule {
            density: 0.1,
            spacing: 2.0,
            ..default()
        };
        let placed = grow(area, std::slice::from_ref(&rule), 7, flat);
        // 10,000 square metres at a tenth a square metre.
        assert!(
            (placed.len() as f32 - 1000.0).abs() < 100.0,
            "{}",
            placed.len()
        );
        assert!(
            placed
                .iter()
                .all(|(_, copy)| copy.translation.y == 2.0 && area.contains(copy.translation.xz()))
        );
        assert_eq!(grow(area, std::slice::from_ref(&rule), 7, flat), placed);
        assert_ne!(grow(area, &[rule], 8, flat), placed);
    }

    #[test]
    fn footprints_keep_plants_apart_and_chance_thins_them() {
        let area = Rect::new(0.0, 0.0, 60.0, 60.0);
        let trees = GrowthRule {
            kinds: vec![0, 1],
            density: 1.0,
            spacing: 1.0,
            scale: [1.0, 1.0],
            footprint: 1.5,
            ..default()
        };
        let placed = grow(area, std::slice::from_ref(&trees), 3, flat);
        for (index, (_, one)) in placed.iter().enumerate() {
            for (_, other) in &placed[index + 1..] {
                assert!(one.translation.distance(other.translation) >= 3.0 - 1e-4);
            }
        }
        // Both variants are used.
        assert!(
            placed.iter().any(|(kind, _)| *kind == 0) && placed.iter().any(|(kind, _)| *kind == 1)
        );
        // Where the chance is nothing, nothing grows; where it is half, about
        // half as many.
        let half = grow(
            area,
            &[GrowthRule {
                footprint: 0.0,
                ..trees.clone()
            }],
            3,
            |_, at| {
                (at.x > 30.0).then_some(Fitness {
                    height: 0.0,
                    normal: Vec3::Y,
                    chance: 0.5,
                })
            },
        );
        assert!(half.iter().all(|(_, copy)| copy.translation.x > 30.0));
        assert!((half.len() as f32 - 900.0).abs() < 120.0, "{}", half.len());
    }

    #[test]
    fn plants_that_follow_the_ground_lie_with_its_slope() {
        let slope = Vec3::new(0.5, 1.0, 0.0).normalize();
        let rule = GrowthRule {
            density: 1.0,
            spacing: 1.0,
            follow_ground: 1.0,
            lean: 0.0,
            ..default()
        };
        let placed = grow(Rect::new(0.0, 0.0, 5.0, 5.0), &[rule], 1, |_, _| {
            Some(Fitness {
                height: 0.0,
                normal: slope,
                chance: 1.0,
            })
        });
        for (_, copy) in placed {
            assert!((copy.rotation * Vec3::Y).dot(slope) > 0.999);
        }
    }
}
