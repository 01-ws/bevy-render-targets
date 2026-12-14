//! Noise: smooth randomness that is the same on every run for one seed.

use bevy::prelude::*;

/// A number from 0 to 1 that is the cell's own, for a seed.
pub fn hash(cell: IVec2, seed: u32) -> f32 {
    let mut state = (cell.x as u32).wrapping_mul(0x8da6_b343)
        ^ (cell.y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    state ^= state >> 13;
    state = state.wrapping_mul(0x5bd1_e995);
    state ^= state >> 15;
    (state >> 8) as f32 / (1u32 << 24) as f32
}

/// A direction of length 1 that is the cell's own.
fn gradient(cell: IVec2, seed: u32) -> Vec2 {
    let angle = hash(cell, seed) * core::f32::consts::TAU;
    Vec2::new(angle.cos(), angle.sin())
}

/// Gradient noise at `at`, about -0.7 to 0.7, smooth, with features a
/// unit apart.
pub fn gradient_noise(at: Vec2, seed: u32) -> f32 {
    let cell = at.floor();
    let within = at - cell;
    let cell = cell.as_ivec2();
    let fade = within * within * within * (within * (within * 6.0 - 15.0) + 10.0);
    let dot = |offset: IVec2| gradient(cell + offset, seed).dot(within - offset.as_vec2());
    let low = dot(IVec2::ZERO) + (dot(IVec2::X) - dot(IVec2::ZERO)) * fade.x;
    let high = dot(IVec2::Y) + (dot(IVec2::ONE) - dot(IVec2::Y)) * fade.x;
    low + (high - low) * fade.y
}

/// Noise of several sizes summed, the largest `size` across: each next one
/// half the size and `gain` of the height. About -1 to 1.
pub fn fractal(at: Vec2, size: f32, octaves: u32, gain: f32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut height = 1.0;
    let mut total = 0.0;
    let mut place = at / size.max(1e-3);
    for octave in 0..octaves {
        sum += gradient_noise(place, seed.wrapping_add(octave * 7919)) * height;
        total += height * 0.7;
        height *= gain;
        // Turned a little each time, so the sizes do not line up.
        place = Vec2::new(place.x * 1.6 - place.y * 1.2, place.x * 1.2 + place.y * 1.6);
    }
    (sum / total.max(1e-6)).clamp(-1.0, 1.0)
}

/// The same with ridges: sharp crests where the noise crosses zero, as
/// worn hills have. 0 to 1.
pub fn ridged(at: Vec2, size: f32, octaves: u32, gain: f32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut height = 1.0;
    let mut total = 0.0;
    let mut place = at / size.max(1e-3);
    for octave in 0..octaves {
        let crest = 1.0 - (gradient_noise(place, seed.wrapping_add(octave * 104_729)) / 0.7).abs();
        sum += crest * crest * height;
        total += height;
        height *= gain;
        place = Vec2::new(place.x * 1.6 - place.y * 1.2, place.x * 1.2 + place.y * 1.6);
    }
    (sum / total.max(1e-6)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_the_same_for_a_seed_and_other_for_another() {
        let at = Vec2::new(3.7, -12.2);
        assert_eq!(fractal(at, 10.0, 5, 0.5, 4), fractal(at, 10.0, 5, 0.5, 4));
        assert_ne!(fractal(at, 10.0, 5, 0.5, 4), fractal(at, 10.0, 5, 0.5, 5));
    }

    #[test]
    fn noise_is_smooth_and_in_range() {
        let mut most: f32 = 0.0;
        for index in 0..4000 {
            let at = Vec2::new(index as f32 * 0.137, (index % 61) as f32 * 0.71);
            let here = fractal(at, 8.0, 5, 0.5, 1);
            let near = fractal(at + Vec2::splat(0.001), 8.0, 5, 0.5, 1);
            assert!((here - near).abs() < 0.01, "{at}");
            assert!((-1.0..=1.0).contains(&here));
            let crest = ridged(at, 8.0, 4, 0.5, 1);
            assert!((0.0..=1.0).contains(&crest));
            most = most.max(here.abs());
        }
        // It uses its range.
        assert!(most > 0.4, "{most}");
    }
}
