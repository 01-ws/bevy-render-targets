//! Wander: brightness that is not the same all over.
//!
//! No stretch of ground is one brightness. With [`Wander`] a surface's
//! colour is brighter here and darker there, in patches
//! [`Wander::metres`] across with smaller ones on them. The patches lie in
//! the world and not in the texture, so they are the same whatever the
//! texture does, and they suit textures with lines to keep (bricks,
//! planks) as well as those without.

use bevy::prelude::*;

/// A surface whose brightness wanders over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wander {
    /// How much, as a share either way: 0.1 is from 0.9 to 1.1.
    pub amount: f32,
    /// How many metres across the larger patches are.
    pub metres: f32,
}

impl Default for Wander {
    fn default() -> Self {
        Self {
            amount: 0.1,
            metres: 9.0,
        }
    }
}

impl Wander {
    /// What the shader is given: the amount, and the metres.
    pub(crate) fn uniform(wander: Option<Self>) -> Vec4 {
        match wander {
            Some(wander) if wander.amount > 0.0 => {
                Vec4::new(wander.amount.min(1.0), wander.metres.max(0.01), 0.0, 0.0)
            }
            _ => Vec4::new(0.0, 1.0, 0.0, 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wander_reaches_the_shader_within_its_bounds() {
        assert_eq!(Wander::uniform(None).x, 0.0);
        let wild = Wander {
            amount: 7.0,
            metres: 0.0,
        };
        let sent = Wander::uniform(Some(wild));
        assert!(sent.x == 1.0 && sent.y > 0.0);
    }
}
