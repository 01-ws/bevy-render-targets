//! Clusters: many leaves on one card.
//!
//! A broadleaved tree has tens of thousands of leaves; one card for each is
//! more than a frame can draw for a forest. A card of a twig with a dozen
//! leaves on it is drawn once for all of them. [`compose`] draws such twigs
//! from single leaves on an atlas, on the CPU, when the plant is grown:
//! each leaf turned out from the twig and laid over the ones before, its
//! normals turned with it.
//!
//! What comes out is a picture of [`TWIGS`] twigs side by side, its colour
//! (with the leaves' opacity in alpha) and its normals, and a card for
//! each twig.

use bevy::prelude::*;

use crate::atlas::{Card, Tip};

/// How many different twigs a cluster picture has.
pub const TWIGS: usize = 3;
/// The side of one twig's square, in texels.
pub const SIDE: usize = 512;

/// A picture of four bytes a texel.
#[derive(Clone, Debug)]
pub struct Texels {
    pub size: UVec2,
    pub data: Vec<u8>,
}

impl Texels {
    fn texel(&self, x: i32, y: i32) -> [f32; 4] {
        let x = x.clamp(0, self.size.x as i32 - 1) as usize;
        let y = y.clamp(0, self.size.y as i32 - 1) as usize;
        let at = (y * self.size.x as usize + x) * 4;
        let d = &self.data[at..at + 4];
        [d[0] as f32, d[1] as f32, d[2] as f32, d[3] as f32]
    }

    /// The same picture at another size, read between its texels.
    pub fn resized(&self, size: UVec2) -> Self {
        if size == self.size {
            return self.clone();
        }
        let mut data = Vec::with_capacity((size.x * size.y * 4) as usize);
        for y in 0..size.y {
            for x in 0..size.x {
                let uv = (Vec2::new(x as f32, y as f32) + 0.5) / size.as_vec2();
                data.extend(
                    self.sample(uv)
                        .map(|value| value.round().clamp(0.0, 255.0) as u8),
                );
            }
        }
        Self { size, data }
    }

    /// Read between texels at `uv` (0 to 1).
    pub fn sample(&self, uv: Vec2) -> [f32; 4] {
        let at = uv * self.size.as_vec2() - 0.5;
        let low = at.floor();
        let share = at - low;
        let (x, y) = (low.x as i32, low.y as i32);
        let a = self.texel(x, y);
        let b = self.texel(x + 1, y);
        let c = self.texel(x, y + 1);
        let d = self.texel(x + 1, y + 1);
        core::array::from_fn(|channel| {
            let near = a[channel] + (b[channel] - a[channel]) * share.x;
            let far = c[channel] + (d[channel] - c[channel]) * share.x;
            near + (far - near) * share.y
        })
    }
}

/// The leaves a cluster is drawn from.
pub struct Leaves<'a> {
    pub colour: &'a Texels,
    pub opacity: &'a Texels,
    pub normal: &'a Texels,
    pub cards: &'a [Card],
    pub tip: Tip,
}

/// A leaf laid on a twig's square: where its stem is (0 to 1 across the
/// square, V down), which way it points, how long it is (as a share of the
/// square) and which card it is.
#[derive(Clone, Copy, Debug)]
struct Laid {
    stem: Vec2,
    angle: f32,
    length: f32,
    width: f32,
    card: usize,
}

fn random(seed: u32, salt: u32) -> f32 {
    let mut state = seed.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b) ^ 0x27d4_eb2f;
    state ^= state >> 15;
    state = state.wrapping_mul(0x2c1b_3c6d);
    state ^= state >> 12;
    (state >> 8) as f32 / (1u32 << 24) as f32
}

/// The leaves of twig `twig`: up a stem from the bottom of the square,
/// turned out to either side by turns, smaller towards the tip, and one at
/// the tip.
fn lay(leaves: &Leaves, size: UVec2, twig: usize, seed: u32) -> Vec<Laid> {
    let seed = seed.wrapping_add(twig as u32 * 101);
    let count = 9 + (random(seed, 1) * 4.0) as usize;
    let mut laid = Vec::new();
    for index in 0..count {
        let along = 0.12 + 0.78 * index as f32 / count as f32;
        let side = if index % 2 == 0 { 1.0 } else { -1.0 };
        let card = ((random(seed, 10 + index as u32) * leaves.cards.len() as f32) as usize)
            .min(leaves.cards.len() - 1);
        let shape = leaves.cards[card].length_over_width(size, leaves.tip);
        let length = (0.34 - 0.12 * along) * (0.85 + 0.3 * random(seed, 30 + index as u32));
        let spread = (38.0 + 28.0 * random(seed, 50 + index as u32)).to_radians();
        laid.push(Laid {
            stem: Vec2::new(
                0.5 + (random(seed, 70 + index as u32) - 0.5) * 0.03,
                0.98 - along * 0.86,
            ),
            angle: side * spread,
            length,
            width: length / shape.max(0.2),
            card,
        });
    }
    let card =
        ((random(seed, 99) * leaves.cards.len() as f32) as usize).min(leaves.cards.len() - 1);
    let shape = leaves.cards[card].length_over_width(size, leaves.tip);
    laid.push(Laid {
        stem: Vec2::new(0.5, 0.14),
        angle: (random(seed, 98) - 0.5) * 0.4,
        length: 0.2,
        width: 0.2 / shape.max(0.2),
        card,
    });
    laid
}

/// Draws [`TWIGS`] twigs of `leaves`, side by side: the colour (alpha is
/// opacity) and the normals of the picture, and each twig's card on it.
pub fn compose(leaves: &Leaves, seed: u32) -> (Texels, Texels, Vec<Card>) {
    let wide = SIDE * TWIGS;
    let size = UVec2::new(wide as u32, SIDE as u32);
    let mut colour = vec![0u8; wide * SIDE * 4];
    let mut normal = vec![0u8; wide * SIDE * 4];
    // The twig's own colour and its normal, facing out.
    let wood = [74.0, 58.0, 40.0];
    const SAMPLES: [Vec2; 4] = [
        Vec2::new(0.25, 0.25),
        Vec2::new(0.75, 0.25),
        Vec2::new(0.25, 0.75),
        Vec2::new(0.75, 0.75),
    ];
    let atlas_size = leaves.colour.size;
    let mut cards = Vec::new();
    for twig in 0..TWIGS {
        let laid = lay(leaves, atlas_size, twig, seed);
        for y in 0..SIDE {
            for x in 0..SIDE {
                let mut sum_colour = [0.0f32; 4];
                let mut sum_normal = [0.0f32; 3];
                for sample in SAMPLES {
                    let at = (Vec2::new(x as f32, y as f32) + sample) / SIDE as f32;
                    // The last leaf laid is on top.
                    let mut hit = None;
                    for leaf in laid.iter().rev() {
                        let direction = Vec2::new(leaf.angle.sin(), -leaf.angle.cos());
                        let right = Vec2::new(-direction.y, direction.x);
                        let from = at - leaf.stem;
                        let along = from.dot(direction) / leaf.length;
                        let across = from.dot(right) / leaf.width;
                        if !(0.0..=1.0).contains(&along) || across.abs() > 0.5 {
                            continue;
                        }
                        let uv = leaves.cards[leaf.card].uv(leaves.tip, across, along);
                        if leaves.opacity.sample(uv)[0] < 128.0 {
                            continue;
                        }
                        hit = Some((leaf, uv));
                        break;
                    }
                    match hit {
                        Some((leaf, uv)) => {
                            let texel = leaves.colour.sample(uv);
                            let packed = leaves.normal.sample(uv);
                            // The leaf's own normal, turned as the leaf is
                            // (on the picture, Y up).
                            let n = Vec2::new(packed[0] / 127.5 - 1.0, packed[1] / 127.5 - 1.0);
                            let (sin, cos) = leaf.angle.sin_cos();
                            let turned = Vec2::new(n.x * cos + n.y * sin, -n.x * sin + n.y * cos);
                            for channel in 0..3 {
                                sum_colour[channel] += texel[channel];
                            }
                            sum_colour[3] += 255.0;
                            sum_normal[0] += turned.x;
                            sum_normal[1] += turned.y;
                            sum_normal[2] += packed[2] / 127.5 - 1.0;
                        }
                        None => {
                            // The twig, thinner towards its tip.
                            let thickness = 0.006 + 0.008 * at.y;
                            if (at.x - 0.5).abs() < thickness && at.y > 0.1 && at.y < 0.99 {
                                for channel in 0..3 {
                                    sum_colour[channel] += wood[channel];
                                }
                                sum_colour[3] += 255.0;
                                sum_normal[2] += 1.0;
                            }
                        }
                    }
                }
                let at = (y * wide + twig * SIDE + x) * 4;
                let covered = sum_colour[3] / 255.0;
                for channel in 0..3 {
                    colour[at + channel] = (sum_colour[channel] / covered.max(1.0)).round() as u8;
                }
                colour[at + 3] = (sum_colour[3] / 4.0).round() as u8;
                let n = Vec3::from_array(sum_normal)
                    .try_normalize()
                    .unwrap_or(Vec3::Z);
                normal[at] = ((n.x * 0.5 + 0.5) * 255.0).round() as u8;
                normal[at + 1] = ((n.y * 0.5 + 0.5) * 255.0).round() as u8;
                normal[at + 2] = ((n.z * 0.5 + 0.5) * 255.0).round() as u8;
                normal[at + 3] = 255;
            }
        }
        cards.push(Card {
            min: Vec2::new(twig as f32 / TWIGS as f32, 0.0),
            max: Vec2::new((twig + 1) as f32 / TWIGS as f32, 1.0),
        });
    }
    (
        Texels { size, data: colour },
        Texels { size, data: normal },
        cards,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An atlas of one leaf: an upright diamond in the middle, green, its
    /// normal straight out.
    fn atlas() -> (Texels, Texels, Texels, Vec<Card>) {
        let side = 64u32;
        let mut colour = Vec::new();
        let mut opacity = Vec::new();
        let mut normal = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let at = Vec2::new(x as f32 - 32.0, y as f32 - 32.0);
                let inside = at.x.abs() / 12.0 + at.y.abs() / 28.0 < 1.0;
                colour.extend([40, 140, 50, 255]);
                opacity.extend(if inside { [255; 4] } else { [0, 0, 0, 255] });
                normal.extend([128, 128, 255, 255]);
            }
        }
        let size = UVec2::splat(side);
        let opacity = Texels {
            size,
            data: opacity,
        };
        let cards = crate::atlas::find_cards(&opacity.data, size);
        (
            Texels { size, data: colour },
            opacity,
            Texels { size, data: normal },
            cards,
        )
    }

    #[test]
    fn a_cluster_has_leaves_on_a_twig_and_room_between() {
        let (colour, opacity, normal, cards) = atlas();
        assert_eq!(cards.len(), 1);
        let leaves = Leaves {
            colour: &colour,
            opacity: &opacity,
            normal: &normal,
            cards: &cards,
            tip: Tip::Up,
        };
        let (picture, normals, twigs) = compose(&leaves, 7);
        assert_eq!(twigs.len(), TWIGS);
        assert_eq!(picture.size, UVec2::new((SIDE * TWIGS) as u32, SIDE as u32));
        let covered = picture
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|texel| texel[3] > 127)
            .count() as f32
            / (SIDE * SIDE * TWIGS) as f32;
        // Leaves fill some of it, not all.
        assert!(covered > 0.15 && covered < 0.7, "{covered}");
        // Where it is covered it is the leaves' green, and its normals face
        // out of the card.
        let leafy: Vec<&[u8; 4]> = picture
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|texel| texel[3] == 255)
            .collect();
        let green = leafy
            .iter()
            .filter(|texel| texel[1] > texel[0] && texel[1] > texel[2])
            .count();
        assert!(green as f32 > leafy.len() as f32 * 0.9);
        let facing = normals
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .zip(picture.data.as_chunks::<4>().0)
            .filter(|(n, c)| c[3] == 255 && n[2] > 200)
            .count();
        assert!(facing as f32 > leafy.len() as f32 * 0.9);
        // The same seed draws the same twigs.
        assert_eq!(compose(&leaves, 7).0.data, picture.data);
    }
}
