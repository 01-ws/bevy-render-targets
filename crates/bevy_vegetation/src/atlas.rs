//! Leaves on an atlas: where each is, found from what of it is opaque.
//!
//! An atlas of leaves (ambientCG's leaf sets, a sheet of grass blades) is
//! a picture with several leaves on it and nothing between. Each opaque
//! island of it is a card: its box, in the texture's coordinates, is what a
//! card of a plant shows.

use bevy::prelude::*;

/// Which way a card's leaf points on its atlas, from its stem to its tip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tip {
    /// Stem at the bottom, tip at the top: a leaf, a blade of grass.
    #[default]
    Up,
    /// Stem at the left, tip at the right: a sprig of needles.
    Right,
}

/// One leaf of an atlas: its box in the texture's coordinates (0 to 1,
/// V down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub min: Vec2,
    pub max: Vec2,
}

impl Card {
    /// How much longer than wide its leaf is, on an atlas `size` texels
    /// across, its tip pointing as `tip` says.
    pub fn length_over_width(&self, size: UVec2, tip: Tip) -> f32 {
        let texels = (self.max - self.min) * size.as_vec2();
        match tip {
            Tip::Up => texels.y / texels.x.max(1.0),
            Tip::Right => texels.x / texels.y.max(1.0),
        }
    }

    /// The texture coordinates at a point of the leaf: `across` from -0.5
    /// (its left, seen tip up) to 0.5, `along` from 0 (its stem) to 1 (its
    /// tip).
    pub fn uv(&self, tip: Tip, across: f32, along: f32) -> Vec2 {
        let span = self.max - self.min;
        match tip {
            Tip::Up => Vec2::new(
                self.min.x + (across + 0.5) * span.x,
                self.max.y - along * span.y,
            ),
            Tip::Right => Vec2::new(
                self.min.x + along * span.x,
                self.min.y + (0.5 - across) * span.y,
            ),
        }
    }
}

/// The cards of an atlas whose opacity is the first channel of `texels`
/// (four bytes a texel, `size` across): each opaque island larger than a
/// two-thousandth of the atlas, with a texel's margin round it.
pub fn find_cards(texels: &[u8], size: UVec2) -> Vec<Card> {
    let (wide, high) = (size.x as usize, size.y as usize);
    let opaque = |index: usize| texels[index * 4] > 127;
    let mut seen = vec![false; wide * high];
    let mut cards = Vec::new();
    let least = ((wide * high) / 2000).max(4);
    let mut stack = Vec::new();
    for start in 0..wide * high {
        if seen[start] || !opaque(start) {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut low, mut high_corner) = (UVec2::new(u32::MAX, u32::MAX), UVec2::ZERO);
        let mut count = 0;
        while let Some(index) = stack.pop() {
            count += 1;
            let (x, y) = (index % wide, index / wide);
            low = low.min(UVec2::new(x as u32, y as u32));
            high_corner = high_corner.max(UVec2::new(x as u32, y as u32));
            let mut visit = |nx: usize, ny: usize| {
                let next = ny * wide + nx;
                if !seen[next] && opaque(next) {
                    seen[next] = true;
                    stack.push(next);
                }
            };
            if x > 0 {
                visit(x - 1, y);
            }
            if x + 1 < wide {
                visit(x + 1, y);
            }
            if y > 0 {
                visit(x, y - 1);
            }
            if y + 1 < high {
                visit(x, y + 1);
            }
        }
        if count < least {
            continue;
        }
        let min = low.saturating_sub(UVec2::ONE).as_vec2() / size.as_vec2();
        let max = (high_corner + UVec2::splat(2)).min(size).as_vec2() / size.as_vec2();
        cards.push(Card { min, max });
    }
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_opaque_island_is_a_card_and_specks_are_not() {
        let size = UVec2::new(64, 32);
        let mut texels = vec![0u8; 64 * 32 * 4];
        let mut fill = |x0: u32, y0: u32, x1: u32, y1: u32| {
            for y in y0..y1 {
                for x in x0..x1 {
                    texels[((y * 64 + x) * 4) as usize] = 255;
                }
            }
        };
        fill(4, 4, 12, 28);
        fill(30, 10, 60, 14);
        fill(20, 20, 21, 21);
        let cards = find_cards(&texels, size);
        assert_eq!(cards.len(), 2);
        let tall = cards[0];
        assert!((tall.min.x - 3.0 / 64.0).abs() < 1e-6 && (tall.max.y - 29.0 / 32.0).abs() < 1e-6);
        assert!(tall.length_over_width(size, Tip::Up) > 2.0);
        assert!(cards[1].length_over_width(size, Tip::Right) > 5.0);
        // Its stem and its tip, either way round.
        assert_eq!(tall.uv(Tip::Up, 0.0, 0.0).y, tall.max.y);
        assert_eq!(tall.uv(Tip::Up, 0.0, 1.0).y, tall.min.y);
        assert_eq!(cards[1].uv(Tip::Right, 0.0, 1.0).x, cards[1].max.x);
    }
}
