//! The texture foam is drawn with.
//!
//! Foam on water is bubbles of every size. Where there is a lot of it, it is
//! a closed white mass with a lumpy top; as it ages the bubbles burst and
//! what is left is lace, the films between them, with clear water in the
//! holes; and it never lies evenly, but in rags and patches. One tiling
//! texture, made at start-up, holds the three things the shader needs to
//! draw that:
//!
//! - **red, the lace**: high on the films between bubbles and 0 in the
//!   middle of each, for bubbles of three sizes laid over each other. It is
//!   highest where three bubbles meet and uneven along a film, so the last
//!   of old foam is clumps and short pieces, not a net of lines;
//! - **green, the body**: the lumpy top of closed foam, high over each
//!   bubble;
//! - **blue, the patches**: slow blotches a tile or a part of one across,
//!   for foam that is thicker here and thinner there.
//!
//! Each channel is spread evenly over its range: as much of the texture is
//! over a half as under it, and so for every other level. The shader shows
//! the part of a channel that is over a threshold, so the share of the
//! surface it whitens is the amount of foam it was asked for.

use bevy::prelude::*;

/// The side of the texture, in texels.
pub(crate) const SIZE: usize = 512;

/// How many bubbles lie along the tile's side, for each of the three sizes,
/// and how much each size counts for in the lace.
const BUBBLES: [(i32, f32); 3] = [(7, 1.0), (17, 0.85), (41, 0.6)];

/// Where the bubble of a cell has its middle, in cells, for bubbles `along`
/// to the tile's side. The cells repeat with the tile.
fn bubble(cell: IVec2, along: i32) -> Vec2 {
    let wrapped = IVec2::new(cell.x.rem_euclid(along), cell.y.rem_euclid(along));
    let mut state = (wrapped.x as u32).wrapping_mul(0x9e37_79b9)
        ^ (wrapped.y as u32).wrapping_mul(0x85eb_ca6b)
        ^ (along as u32).wrapping_mul(0xc2b2_ae35)
        ^ 0x27d4_eb2f;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    cell.as_vec2() + Vec2::new(random(), random())
}

/// How far `at` (0 to 1 across the tile) is from the middles of the three
/// bubbles nearest it, nearest first, in cells, for bubbles `along` to the
/// side.
fn nearest_three(at: Vec2, along: i32) -> [f32; 3] {
    let scaled = at * along as f32;
    let cell = scaled.floor().as_ivec2();
    let mut nearest = [f32::MAX; 3];
    for dz in -1..=1 {
        for dx in -1..=1 {
            let mut distance = bubble(cell + IVec2::new(dx, dz), along).distance(scaled);
            for place in &mut nearest {
                if distance < *place {
                    core::mem::swap(&mut distance, place);
                }
            }
        }
    }
    nearest
}

/// A smooth wander that repeats with the tile: a few waves that each cross
/// it a whole number of times. `seed` picks which.
fn wander(at: Vec2, seed: u32, crossings: i32) -> f32 {
    let mut state = seed.wrapping_mul(0x9e37_79b9) ^ 0x51ed_270b;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    let mut sum = 0.0;
    let mut weight = 0.0;
    for _ in 0..10 {
        let across = Vec2::new(
            (random() * 2.0 - 1.0) * crossings as f32,
            (random() * 2.0 - 1.0) * crossings as f32,
        )
        .round();
        let across = if across == Vec2::ZERO {
            Vec2::X
        } else {
            across
        };
        let height = 1.0 / across.length();
        sum += height * (core::f32::consts::TAU * (across.dot(at) + random())).sin();
        weight += height;
    }
    sum / weight
}

/// The three things at `at` (0 to 1 across the tile), before they are
/// spread over their range: the lace, the body, the patches.
fn sample(at: Vec2) -> [f32; 3] {
    // Bubbles are not laid out by ruler, and a film between two is not a
    // straight line: the place read is pushed about, in wide bends and in
    // tight ones.
    let push = Vec2::new(wander(at, 11, 5), wander(at, 23, 5))
        + 0.5 * Vec2::new(wander(at, 13, 19), wander(at, 29, 19));
    // The films are not of one width,
    let width = 0.3 + 0.22 * wander(at, 37, 4);
    // nor as strong all along: a film breaks first in the middle of its
    // run and holds longest where it meets others.
    let uneven = 0.5 + 0.5 * wander(at, 43, 23);
    let mut lace: f32 = 0.0;
    let mut body = 0.0;
    for (along, counts) in BUBBLES {
        let [nearest, next, third] = nearest_three(at + push * 0.5 / along as f32, along);
        let film = 1.0 - ((next - nearest) / width.max(0.08)).clamp(0.0, 1.0);
        let meeting = 1.0 - ((third - nearest) / 0.45).clamp(0.0, 1.0);
        lace = lace.max(film * film * counts * (0.45 + 0.3 * uneven + 0.55 * meeting));
        // A dome over each bubble.
        body += counts * (1.0 - (nearest / 0.75).min(1.0).powi(2));
    }
    let patches = wander(at, 53, 3) + 0.45 * wander(at, 71, 9);
    [lace, body, patches]
}

/// Each value's place among all of them, 0 (the least) to 1: the channel
/// spread evenly over its range.
fn spread(values: &[f32]) -> Vec<f32> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|one, other| values[*one].total_cmp(&values[*other]));
    let mut places = vec![0.0; values.len()];
    let last = (values.len() - 1).max(1) as f32;
    for (place, index) in order.into_iter().enumerate() {
        places[index] = place as f32 / last;
    }
    places
}

/// The texture's top level: lace, body and patches in red, green and blue.
pub(crate) fn texels() -> Vec<[u8; 4]> {
    let samples: Vec<[f32; 3]> = (0..SIZE * SIZE)
        .map(|index| sample(Vec2::new((index % SIZE) as f32, (index / SIZE) as f32) / SIZE as f32))
        .collect();
    let channels: Vec<Vec<f32>> = (0..3)
        .map(|channel| {
            spread(
                &samples
                    .iter()
                    .map(|sample| sample[channel])
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    (0..SIZE * SIZE)
        .map(|index| {
            [
                byte(channels[0][index]),
                byte(channels[1][index]),
                byte(channels[2][index]),
                255,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_foam_tiles() {
        for at in [
            Vec2::new(0.13, 0.71),
            Vec2::new(0.999, 0.02),
            Vec2::new(0.5, 0.5),
        ] {
            let here = sample(at);
            for step in [Vec2::X, Vec2::Y, Vec2::ONE] {
                let there = sample(at + step);
                for channel in 0..3 {
                    assert!(
                        (here[channel] - there[channel]).abs() < 2e-3,
                        "channel {channel} at {at}: {} and {}",
                        here[channel],
                        there[channel]
                    );
                }
            }
        }
    }

    #[test]
    fn each_channel_is_spread_evenly_over_its_range() {
        let texels = texels();
        assert_eq!(texels.len(), SIZE * SIZE);
        for channel in 0..3 {
            // As much of it over each quarter as under it, to a part in a
            // hundred: the share of the surface a threshold whitens is the
            // amount of foam asked for.
            for (level, share) in [(64u8, 0.75), (128, 0.5), (192, 0.25)] {
                let over = texels
                    .iter()
                    .filter(|texel| texel[channel] >= level)
                    .count();
                let found = over as f32 / texels.len() as f32;
                assert!(
                    (found - share).abs() < 0.01,
                    "channel {channel} over {level}: {found}"
                );
            }
        }
    }

    #[test]
    fn spread_keeps_the_order_and_fills_the_range() {
        let places = spread(&[0.3, -2.0, 9.0, 0.31]);
        assert_eq!(places, vec![1.0 / 3.0, 0.0, 1.0, 2.0 / 3.0]);
    }
}
