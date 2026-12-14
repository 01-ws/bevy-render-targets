//! Scales: a texture at sizes that grow with distance.
//!
//! A texture made to be seen from a few metres is fine grain from thirty,
//! and grain all of one size is a pattern however it is shuffled. With
//! [`Scales`] the texture is its own size up to [`Scales::near`]; past
//! that it is drawn larger, by [`Scales::step`] each time the distance
//! grows by that much, each size fading into the next. From any distance
//! the surface then has shapes of a size the eye can see, as ground does.
//!
//! A larger size keeps less of the normal map's relief ([`Scales::relief`]):
//! ground that is rough by the hand's width is not as rough by the room's.
//!
//! The sizes are turned and shifted against each other, so where two show
//! together their repeats do not fall on each other. The price is that the
//! surface's detail is not fixed to it: as the eye moves away, what was
//! one size of grain gives way to the next.

use bevy::prelude::*;

/// A texture drawn larger the farther off it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scales {
    /// Up to this distance from the eye, in metres, the texture is the
    /// size it was made.
    pub near: f32,
    /// How many times larger each next size is, over 1. The distance grows
    /// by as much between one size and the next.
    pub step: f32,
    /// How much of the normal map's relief a size keeps of the one before
    /// it, 0 to 1.
    pub relief: f32,
}

impl Default for Scales {
    fn default() -> Self {
        Self {
            near: 8.0,
            step: 4.0,
            relief: 0.75,
        }
    }
}

impl Scales {
    /// What the shader is given: the near distance, the step, the relief.
    pub(crate) fn uniform(scales: Option<Self>) -> Vec4 {
        match scales {
            Some(scales) if scales.near > 0.0 => Vec4::new(
                scales.near,
                scales.step.max(1.01),
                scales.relief.clamp(0.0, 1.0),
                0.0,
            ),
            // One size: a step and a relief of 1 change nothing.
            _ => Vec4::new(0.0, 1.0, 1.0, 0.0),
        }
    }

    /// The two sizes a surface `distance` metres off is drawn at, the even
    /// one first, and the share each has, as the shader works them out
    /// (`laying.wesl`). Size 0 is the texture as it was made; size `n` is
    /// `step` to the `n` times larger.
    pub fn sizes_at(&self, distance: f32) -> [(u32, f32); 2] {
        let level = ((distance.max(1e-3) / self.near).ln() / self.step.max(1.01).ln()).max(0.0);
        let low = level.floor() as u32;
        let between = level - level.floor();
        let eased = between * between * (3.0 - 2.0 * between);
        if low.is_multiple_of(2) {
            [(low, 1.0 - eased), (low + 1, eased)]
        } else {
            [(low + 1, eased), (low, 1.0 - eased)]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_close_the_texture_is_the_size_it_was_made() {
        let scales = Scales::default();
        for distance in [0.0, 0.5, 3.0, 8.0] {
            assert_eq!(
                scales.sizes_at(distance),
                [(0, 1.0), (1, 0.0)],
                "{distance}"
            );
        }
        // Four times as far it is all the next size, and sixteen times the
        // one after.
        let [even, odd] = scales.sizes_at(32.1);
        assert!(odd.0 == 1 && odd.1 > 0.999 && even.1 < 0.001);
        let [even, odd] = scales.sizes_at(128.5);
        assert!(even.0 == 2 && even.1 > 0.999 && odd.1 < 0.001);
    }

    #[test]
    fn a_size_changes_only_while_it_has_no_share() {
        // Each of the shader's two readings keeps to the even sizes or to
        // the odd ones, so the size a reading draws jumps only where the
        // reading counts for nothing.
        let scales = Scales::default();
        let mut before = scales.sizes_at(0.1);
        let mut distance = 0.1;
        while distance < 3000.0 {
            distance *= 1.003;
            let now = scales.sizes_at(distance);
            for slot in 0..2 {
                assert_eq!(now[slot].0 % 2, slot as u32);
                let (share, was) = (now[slot].1, before[slot].1);
                assert!(
                    (share - was).abs() < 0.02,
                    "at {distance}: {was} to {share}"
                );
                if now[slot].0 != before[slot].0 {
                    assert!(
                        share < 0.02 && was < 0.02,
                        "at {distance}: {before:?} to {now:?}"
                    );
                }
            }
            assert!((now[0].1 + now[1].1 - 1.0).abs() < 1e-5);
            before = now;
        }
    }

    #[test]
    fn no_scales_is_one_size_for_the_shader() {
        assert_eq!(Scales::uniform(None).x, 0.0);
        let none = Scales {
            near: 0.0,
            ..default()
        };
        assert_eq!(Scales::uniform(Some(none)), Vec4::new(0.0, 1.0, 1.0, 0.0));
        let narrow = Scales {
            step: 0.5,
            relief: 3.0,
            ..default()
        };
        let sent = Scales::uniform(Some(narrow));
        assert!(sent.y > 1.0 && sent.z == 1.0);
    }
}
