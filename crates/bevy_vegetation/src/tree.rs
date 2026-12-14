//! Trees: how they branch, and where their leaves are.
//!
//! A plant is grown as a skeleton of nodes (each a point with its radius
//! and the node it grew from) and a list of leaf cards. Two forms:
//!
//! - **Conifer** ([`conifer`]): a straight trunk with whorls of branches,
//!   longest at the bottom of the crown and shortening to the top, drooping
//!   low down and rising high up, with sprigs of needles along them; dead
//!   stubs below the crown.
//! - **Broadleaf** ([`broadleaf`]): a trunk up to the crown, and above it
//!   branches grown towards points scattered through the crown, each step
//!   towards the points nearest it (space colonisation, as Runions, Lane
//!   and Prusinkiewicz described it in 2007). Each branch is as thick as the
//!   branches above it need, and twigs of leaves grow at their ends.
//!
//! The same seed grows the same tree.

use bevy::{platform::collections::HashMap, prelude::*};

/// What kind of plant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Form {
    #[default]
    Conifer,
    Broadleaf,
    /// A tuft of blades (grass.rs).
    Grass,
}

/// How a species grows.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub form: Form,
    /// How tall a grown one is, in metres.
    pub height: f32,
    /// How far its crown reaches out, as a share of its height.
    pub crown: f32,
    /// Where its crown begins, as a share of its height.
    pub crown_base: f32,
    /// How long a leaf card is, in metres: a twig of leaves, a sprig of
    /// needles, a blade of grass.
    pub card: f32,
    /// How leafy, 0 to 1.
    pub leafiness: f32,
    /// How many metres of bark one repeat of its texture covers.
    pub bark_tile: f32,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            form: Form::Conifer,
            height: 20.0,
            crown: 0.2,
            crown_base: 0.25,
            card: 0.6,
            leafiness: 0.8,
            bark_tile: 1.2,
        }
    }
}

/// A point of a plant's skeleton.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub at: Vec3,
    pub parent: Option<usize>,
    pub radius: f32,
    /// Where it is in its sway, 0 to 1: the same along a branch.
    pub phase: f32,
}

/// A leaf card of a plant.
#[derive(Clone, Debug, PartialEq)]
pub struct Leaf {
    /// Where its stem is.
    pub stem: Vec3,
    /// From its stem to its tip, of length 1.
    pub direction: Vec3,
    /// Which way the card faces, of length 1.
    pub facing: Vec3,
    /// The normal it is lit with: bent out from the crown, so the crown is
    /// lit as a whole and not card by card.
    pub shading: Vec3,
    pub length: f32,
    /// Which card of the atlas it shows.
    pub card: usize,
    /// The coarsest level of detail it is drawn at, 0 to 3.
    pub keep: u8,
    /// How much it sways, 0 to 1, and where in its sway.
    pub sway: f32,
    pub phase: f32,
}

/// A plant's skeleton and leaves.
#[derive(Clone, Debug, Default)]
pub struct Plant {
    pub nodes: Vec<Node>,
    pub leaves: Vec<Leaf>,
    pub height: f32,
    /// How far it reaches from its foot, any way.
    pub reach: f32,
}

/// A run of numbers from 0 to 1 for a seed.
pub(crate) struct Random(u32);

impl Random {
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9).wrapping_add(0x7f4a_7c15) | 1)
    }

    pub(crate) fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }

    pub(crate) fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }
}

/// The coarsest level a leaf is kept at: every leaf at level 0, about half
/// at 1, a fifth at 2, a fifteenth at 3. A coarser level draws each leaf it
/// keeps larger, to cover as much.
fn keep(random: &mut Random) -> u8 {
    let pick = random.next();
    if pick < 0.065 {
        3
    } else if pick < 0.2 {
        2
    } else if pick < 0.5 {
        1
    } else {
        0
    }
}

/// A card's facing: square to `direction`, about `up`, tilted by `tilt`
/// radians about `direction`.
fn facing_for(direction: Vec3, up: Vec3, tilt: f32) -> Vec3 {
    let side = direction.cross(up).try_normalize().unwrap_or(Vec3::X);
    let face = side.cross(direction).normalize();
    Quat::from_axis_angle(direction, tilt) * face
}

fn finish(mut plant: Plant) -> Plant {
    let mut reach: f32 = 0.0;
    for node in &plant.nodes {
        reach = reach.max(node.at.length());
    }
    for leaf in &plant.leaves {
        reach = reach.max((leaf.stem + leaf.direction * leaf.length).length());
    }
    plant.reach = reach;
    plant
}

/// A conifer of `shape`, its leaves cards of `cards` kinds.
pub fn conifer(shape: &Shape, cards: usize, seed: u32) -> Plant {
    let mut random = Random::new(seed);
    let height = shape.height;
    let root_radius = height * 0.013;
    let crown_base = height * shape.crown_base;
    let crown = height * shape.crown;
    let lean = Vec2::new(random.between(-1.0, 1.0), random.between(-1.0, 1.0)) * height * 0.008;
    let trunk_at = |y: f32| {
        let share = y / height;
        Vec3::new(
            lean.x * share * share + (share * 9.0).sin() * 0.02,
            y,
            lean.y * share * share,
        )
    };
    let trunk_radius = |y: f32| root_radius * (1.0 - y / height).max(0.0).powf(0.85) + 0.012;

    let mut plant = Plant {
        height,
        ..default()
    };
    let trunk_phase = random.next();
    let steps = (height / 0.6).ceil() as usize;
    for step in 0..=steps {
        let y = height * step as f32 / steps as f32;
        plant.nodes.push(Node {
            at: trunk_at(y),
            parent: step.checked_sub(1),
            radius: trunk_radius(y),
            phase: trunk_phase,
        });
    }
    let trunk_node = |y: f32| ((y / height * steps as f32).floor() as usize).min(steps);

    // Dead stubs below the crown.
    let mut y = height * 0.07;
    while y < crown_base {
        let azimuth = random.next() * core::f32::consts::TAU;
        let length = random.between(0.25, 1.0) * (0.5 + crown * 0.15);
        let out = Vec3::new(azimuth.cos(), random.between(-0.45, -0.1), azimuth.sin()).normalize();
        let parent = trunk_node(y);
        let base = plant.nodes.len();
        plant.nodes.push(Node {
            at: trunk_at(y) + out * length,
            parent: Some(parent),
            radius: 0.012 + 0.008 * length,
            phase: random.next(),
        });
        let _ = base;
        y += random.between(0.25, 0.5);
    }

    // Whorls of living branches.
    let mut y = crown_base;
    let mut whorl = 0u32;
    while y < height * 0.96 {
        let share = ((y - crown_base) / (height - crown_base)).clamp(0.0, 1.0);
        let count = 4 + (random.next() * 3.0) as u32;
        let turn = whorl as f32 * 2.399_963;
        for branch in 0..count {
            let azimuth = turn
                + branch as f32 * core::f32::consts::TAU / count as f32
                + random.between(-0.3, 0.3);
            let length = (crown * (1.0 - share).powf(0.85) * random.between(0.8, 1.15)).max(0.35);
            // Low branches droop, high ones rise.
            let pitch = (-24.0 + 34.0 * share + random.between(-6.0, 6.0)).to_radians();
            let out = Vec3::new(azimuth.cos(), 0.0, azimuth.sin());
            let start = trunk_at(y);
            let phase = random.next();
            let parent = trunk_node(y);
            let segments = 4;
            let mut previous = parent;
            let mut at = start;
            let mut points = Vec::new();
            for segment in 1..=segments {
                let bend = pitch + (segment as f32 * 7.0).to_radians() * (1.0 - share);
                let direction = (out * bend.cos() + Vec3::Y * bend.sin()).normalize();
                at += direction * length / segments as f32;
                let index = plant.nodes.len();
                let along = segment as f32 / segments as f32;
                plant.nodes.push(Node {
                    at,
                    parent: Some(previous),
                    radius: (0.011 + 0.007 * length) * (1.0 - along * 0.75),
                    phase,
                });
                points.push((at, direction, along));
                previous = index;
            }
            // Sprigs along it, in pairs, and one at its tip.
            let card_length = shape.card * (0.9 + 0.4 * length / crown.max(0.1)).min(1.4);
            let mut along_length = length * 0.08;
            let step = (card_length * 0.26).max(0.1) / shape.leafiness.max(0.2);
            while along_length < length {
                let along = along_length / length;
                let segment = ((along * segments as f32) as usize).min(segments - 1);
                let (point, direction, _) = points[segment];
                let stem = start
                    + (point - start)
                        * (along_length / ((segment + 1) as f32 * length / segments as f32))
                            .min(1.0);
                for side in [-1.0f32, 1.0] {
                    let spread = side * random.between(28.0, 50.0).to_radians();
                    let leaf_direction = (Quat::from_rotation_y(spread) * direction
                        + Vec3::Y * random.between(-0.15, 0.2))
                    .normalize();
                    let facing = facing_for(leaf_direction, Vec3::Y, random.between(-0.5, 0.5));
                    let outward = (stem - Vec3::new(0.0, stem.y, 0.0))
                        .try_normalize()
                        .unwrap_or(out);
                    plant.leaves.push(Leaf {
                        stem,
                        direction: leaf_direction,
                        facing,
                        shading: (facing * 0.4 + (outward + Vec3::Y * 0.35).normalize() * 0.6)
                            .normalize(),
                        length: card_length * random.between(0.8, 1.1),
                        card: ((random.next() * cards as f32) as usize)
                            .min(cards.saturating_sub(1)),
                        keep: keep(&mut random),
                        sway: (y / height) * 0.3 + along * 0.7,
                        phase,
                    });
                }
                // And one lying over the branch, so it is not seen bare from
                // above.
                if random.next() < 0.7 {
                    let leaf_direction =
                        (direction + Vec3::Y * random.between(0.0, 0.25)).normalize();
                    let facing = facing_for(leaf_direction, Vec3::Y, random.between(-0.25, 0.25));
                    plant.leaves.push(Leaf {
                        stem: stem + Vec3::Y * 0.04,
                        direction: leaf_direction,
                        facing,
                        shading: (facing * 0.3 + (out + Vec3::Y * 0.6).normalize() * 0.7)
                            .normalize(),
                        length: card_length * random.between(0.85, 1.15),
                        card: ((random.next() * cards as f32) as usize)
                            .min(cards.saturating_sub(1)),
                        keep: keep(&mut random),
                        sway: (y / height) * 0.3 + along * 0.7,
                        phase,
                    });
                }
                along_length += step * random.between(0.8, 1.2);
            }
            let (tip, direction, _) = *points.last().unwrap();
            let facing = facing_for(direction, Vec3::Y, random.between(-0.3, 0.3));
            plant.leaves.push(Leaf {
                stem: tip - direction * card_length * 0.3,
                direction,
                facing,
                shading: (facing * 0.4 + (out + Vec3::Y * 0.35).normalize() * 0.6).normalize(),
                length: card_length,
                card: ((random.next() * cards as f32) as usize).min(cards.saturating_sub(1)),
                keep: keep(&mut random),
                sway: (y / height) * 0.3 + 0.7,
                phase,
            });
        }
        y += random.between(0.32, 0.5) * (1.0 - share * 0.35);
        whorl += 1;
    }
    // The leader: sprigs standing up at the top.
    for index in 0..4 {
        let azimuth = index as f32 * 1.57 + random.next();
        let direction = Vec3::new(azimuth.cos() * 0.35, 1.0, azimuth.sin() * 0.35).normalize();
        let stem = trunk_at(height * 0.94);
        let facing = facing_for(direction, Vec3::new(azimuth.cos(), 0.0, azimuth.sin()), 0.0);
        plant.leaves.push(Leaf {
            stem,
            direction,
            facing,
            shading: (facing + Vec3::Y).normalize(),
            length: shape.card * 0.8,
            card: index % cards.max(1),
            keep: if index == 0 { 3 } else { 1 },
            sway: 0.5,
            phase: trunk_phase,
        });
    }
    finish(plant)
}

/// A broadleaved tree of `shape`, its leaves cards of `cards` kinds.
pub fn broadleaf(shape: &Shape, cards: usize, seed: u32) -> Plant {
    let mut random = Random::new(seed);
    let height = shape.height;
    let crown_base = height * shape.crown_base;
    let crown = height * shape.crown;
    let middle = Vec3::new(0.0, crown_base + (height - crown_base) * 0.5, 0.0);
    let radii = Vec3::new(
        crown,
        (height - crown_base) * 0.52,
        crown * random.between(0.85, 1.1),
    );
    let mut plant = Plant {
        height,
        ..default()
    };

    // The trunk, a little crooked, up to the crown.
    let bend = Vec2::new(random.between(-1.0, 1.0), random.between(-1.0, 1.0)) * 0.03 * height;
    let steps = ((crown_base / 0.5).ceil() as usize).max(2);
    let trunk_phase = random.next();
    for step in 0..=steps {
        let share = step as f32 / steps as f32;
        let wobble = (share * core::f32::consts::PI).sin();
        plant.nodes.push(Node {
            at: Vec3::new(bend.x * wobble, crown_base * share, bend.y * wobble),
            parent: step.checked_sub(1),
            radius: 0.0,
            phase: trunk_phase,
        });
    }

    // Points through the crown for the branches to grow to.
    let wanted = (700.0 + 900.0 * shape.leafiness) as usize;
    let mut points = Vec::with_capacity(wanted);
    while points.len() < wanted {
        let candidate = Vec3::new(
            random.between(-1.0, 1.0),
            random.between(-1.0, 1.0),
            random.between(-1.0, 1.0),
        );
        if candidate.length_squared() > 1.0 {
            continue;
        }
        let at = middle + candidate * radii;
        if at.y < crown_base + 0.8 {
            continue;
        }
        points.push(at);
    }

    let step = 0.38;
    let influence = (crown * 0.45).clamp(2.0, 3.2);
    let kill = step * 2.0;
    let bucket = influence;
    let key = |at: Vec3| (at / bucket).floor().as_ivec3();
    let mut buckets: HashMap<IVec3, Vec<usize>> = HashMap::default();
    for (index, node) in plant.nodes.iter().enumerate() {
        buckets.entry(key(node.at)).or_default().push(index);
    }
    for _ in 0..120 {
        if points.is_empty() {
            break;
        }
        // Each point pulls the node nearest it, if any is near enough.
        let mut pulls: HashMap<usize, Vec3> = HashMap::default();
        for point in &points {
            let cell = key(*point);
            let mut best: Option<(usize, f32)> = None;
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if let Some(list) = buckets.get(&(cell + IVec3::new(dx, dy, dz))) {
                            for &index in list {
                                let distance = plant.nodes[index].at.distance(*point);
                                if distance < influence && best.is_none_or(|(_, d)| distance < d) {
                                    best = Some((index, distance));
                                }
                            }
                        }
                    }
                }
            }
            if let Some((index, _)) = best {
                *pulls.entry(index).or_default() += (*point - plant.nodes[index].at).normalize();
            }
        }
        if pulls.is_empty() {
            break;
        }
        let mut grown: Vec<(usize, Vec3)> = pulls.into_iter().collect();
        grown.sort_by_key(|(index, _)| *index);
        for (index, pull) in grown {
            let from = plant.nodes[index].at;
            let direction = (pull.normalize()
                + Vec3::Y * 0.12
                + Vec3::new(random.between(-0.1, 0.1), 0.0, random.between(-0.1, 0.1)))
            .normalize();
            let at = from + direction * step;
            let new = plant.nodes.len();
            plant.nodes.push(Node {
                at,
                parent: Some(index),
                radius: 0.0,
                phase: 0.0,
            });
            buckets.entry(key(at)).or_default().push(new);
        }
        points.retain(|point| {
            let cell = key(*point);
            !(-1..=1).any(|dz| {
                (-1..=1).any(|dy| {
                    (-1..=1).any(|dx| {
                        buckets
                            .get(&(cell + IVec3::new(dx, dy, dz)))
                            .is_some_and(|list| {
                                list.iter()
                                    .any(|&index| plant.nodes[index].at.distance(*point) < kill)
                            })
                    })
                })
            })
        });
    }

    // How thick each branch is: as thick as the branches above it need.
    let count = plant.nodes.len();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (index, node) in plant.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            children[parent].push(index);
        }
    }
    const TIP: f32 = 0.006;
    const PIPE: f32 = 2.4;
    for index in (0..count).rev() {
        let radius = if children[index].is_empty() {
            TIP
        } else {
            children[index]
                .iter()
                .map(|child| plant.nodes[*child].radius.powf(PIPE))
                .sum::<f32>()
                .powf(1.0 / PIPE)
        };
        plant.nodes[index].radius = radius;
    }
    // The trunk as thick as a tree of this height has, the twigs as thin
    // as they were: the radii between are brought to it by a power, which
    // keeps a thicker branch thicker.
    let wanted_root = height * 0.017;
    let root = plant.nodes[0].radius;
    if root > TIP * 1.01 {
        let power = ((TIP / wanted_root).ln() / (TIP / root).ln()).clamp(0.5, 4.0);
        for node in &mut plant.nodes {
            node.radius = (wanted_root * (node.radius / root).powf(power)).max(TIP);
        }
    }
    // A branch sways as one: each takes its phase from where it leaves its
    // parent.
    for index in 0..count {
        if let Some(parent) = plant.nodes[index].parent {
            let first = children[parent].first() == Some(&index);
            plant.nodes[index].phase = if first {
                plant.nodes[parent].phase
            } else {
                random.next()
            };
        }
    }

    // Twigs of leaves at the ends, and along the last of each branch.
    let mut depth = vec![u32::MAX; count];
    for index in (0..count).rev() {
        depth[index] = if children[index].is_empty() {
            0
        } else {
            children[index]
                .iter()
                .map(|child| depth[*child].saturating_add(1))
                .min()
                .unwrap_or(0)
        };
    }
    for index in 0..count {
        let node = &plant.nodes[index];
        let Some(parent) = node.parent else {
            continue;
        };
        if node.at.y < crown_base * 0.9 {
            continue;
        }
        let twigs = match depth[index] {
            0 => 2,
            1..=3 => usize::from(random.next() < 0.6 * shape.leafiness + 0.25),
            4 | 5 => usize::from(random.next() < 0.3 * shape.leafiness),
            _ => 0,
        };
        let along = (node.at - plant.nodes[parent].at).normalize();
        let outward = ((node.at - middle) / radii)
            .try_normalize()
            .unwrap_or(Vec3::Y);
        for _ in 0..twigs {
            let direction = (along * 0.6
                + outward * 0.6
                + Vec3::new(
                    random.between(-0.4, 0.4),
                    random.between(-0.2, 0.4),
                    random.between(-0.4, 0.4),
                ))
            .normalize();
            let facing = facing_for(direction, outward, random.between(-1.2, 1.2));
            plant.leaves.push(Leaf {
                stem: node.at,
                direction,
                facing,
                shading: (facing * 0.25 + outward * 0.75).normalize(),
                length: shape.card * random.between(0.8, 1.2),
                card: ((random.next() * cards as f32) as usize).min(cards.saturating_sub(1)),
                keep: keep(&mut random),
                sway: 0.35 + 0.65 * (1.0 - node.radius / (height * 0.017)).clamp(0.0, 1.0),
                phase: node.phase,
            });
        }
    }
    finish(plant)
}

/// For each node, the nodes that grew from it, thickest first.
pub fn children_of(plant: &Plant) -> Vec<Vec<usize>> {
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); plant.nodes.len()];
    for (index, node) in plant.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            children[parent].push(index);
        }
    }
    for list in &mut children {
        list.sort_by(|a, b| plant.nodes[*b].radius.total_cmp(&plant.nodes[*a].radius));
    }
    children
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conifer_is_a_cone_of_branches_on_a_trunk() {
        let shape = Shape::default();
        let plant = conifer(&shape, 3, 4);
        assert!((plant.height - 20.0).abs() < 1e-4);
        // Its widest branches are low in the crown and the top is narrow.
        let reach_at = |low: f32, high: f32| {
            plant
                .nodes
                .iter()
                .filter(|node| node.at.y > low && node.at.y < high)
                .map(|node| node.at.xz().length())
                .fold(0.0, f32::max)
        };
        assert!(reach_at(5.0, 9.0) > reach_at(15.0, 19.0) * 1.8);
        assert!(reach_at(5.0, 9.0) < shape.crown * shape.height * 1.4);
        assert!(plant.leaves.len() > 500, "{}", plant.leaves.len());
        assert!(
            plant
                .leaves
                .iter()
                .all(|leaf| leaf.card < 3 && (leaf.facing.length() - 1.0).abs() < 1e-3)
        );
        // Every level keeps fewer leaves than the one before.
        let kept = |level: u8| {
            plant
                .leaves
                .iter()
                .filter(|leaf| leaf.keep >= level)
                .count()
        };
        assert!(kept(0) > kept(1) && kept(1) > kept(2) && kept(2) > kept(3) && kept(3) > 0);
        // The same seed grows the same tree.
        assert_eq!(conifer(&shape, 3, 4).nodes, plant.nodes);
    }

    #[test]
    fn a_broadleaf_fills_its_crown_and_its_trunk_is_thickest() {
        let shape = Shape {
            form: Form::Broadleaf,
            height: 16.0,
            crown: 0.32,
            crown_base: 0.35,
            card: 0.9,
            ..default()
        };
        let plant = broadleaf(&shape, 3, 9);
        let root = plant.nodes[0].radius;
        assert!((root - 16.0 * 0.017).abs() < 0.02, "{root}");
        assert!(plant.nodes.iter().all(|node| node.radius <= root + 1e-4));
        assert!(plant.nodes.len() > 200, "{}", plant.nodes.len());
        let top = plant.nodes.iter().map(|node| node.at.y).fold(0.0, f32::max);
        assert!(top > 12.0 && top < 17.5, "{top}");
        let wide = plant
            .nodes
            .iter()
            .map(|node| node.at.xz().length())
            .fold(0.0, f32::max);
        assert!(wide > 3.0 && wide < 7.5, "{wide}");
        assert!(plant.leaves.len() > 150, "{}", plant.leaves.len());
        assert!(plant.reach > top * 0.8);
    }
}
