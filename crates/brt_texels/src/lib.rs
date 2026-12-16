//! Mip levels of 8-bit texels, as plain arithmetic: no engine in it.
//!
//! Used where a texture's levels are made: by `bevy_textures` as a scene's
//! textures load, and by `bevy_render_packs` when a pack is published.
//! A colour texture is averaged in linear light; any other as the numbers it
//! holds. A cut-out keeps its coverage ([`levels_keeping_coverage`]).
//!
//! [`fit`] counts what a scene's textures take under each texture limit, and
//! the largest limit that fits a room.

pub mod fit;
pub mod header;

/// The value of an 8-bit sRGB channel in linear light.
pub fn linear_of(byte: u8) -> f32 {
    let value = byte as f32 / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// An 8-bit sRGB channel of a value in linear light.
pub fn byte_of(linear: f32) -> u8 {
    let value = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Every level below `top` (four bytes a texel, `width` by `height`), to
/// one texel: the levels' bytes one after another, and how many levels
/// there are, `top` among them. Each is half the one before, a texel the
/// mean of the four (or two) above it. With `srgb` the colour channels are
/// averaged in linear light; alpha never is.
pub fn levels(top: &[u8], width: u32, height: u32, srgb: bool) -> (Vec<u8>, u32) {
    let table: Vec<f32> = (0..=255u8).map(linear_of).collect();
    let mut data = top.to_vec();
    let mut level = top.to_vec();
    let (mut wide, mut high) = (width as usize, height as usize);
    let mut count = 1;
    while wide > 1 || high > 1 {
        let (half_wide, half_high) = ((wide / 2).max(1), (high / 2).max(1));
        let mut next = vec![0u8; half_wide * half_high * 4];
        for y in 0..half_high {
            for x in 0..half_wide {
                let mut sum = [0.0f32; 4];
                let mut taken = 0.0;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = (x * 2 + dx, y * 2 + dy);
                    if sx >= wide || sy >= high {
                        continue;
                    }
                    let at = (sy * wide + sx) * 4;
                    for channel in 0..4 {
                        let byte = level[at + channel];
                        sum[channel] += if srgb && channel < 3 {
                            table[byte as usize]
                        } else {
                            byte as f32
                        };
                    }
                    taken += 1.0;
                }
                let at = (y * half_wide + x) * 4;
                for channel in 0..4 {
                    let mean = sum[channel] / taken;
                    next[at + channel] = if srgb && channel < 3 {
                        byte_of(mean)
                    } else {
                        mean.round().clamp(0.0, 255.0) as u8
                    };
                }
            }
        }
        data.extend_from_slice(&next);
        level = next;
        wide = half_wide;
        high = half_high;
        count += 1;
    }
    (data, count)
}

/// The same, for a cut-out (leaves, grass): each level's alpha is scaled
/// so that as much of it is over `cutoff` as of the top level. Without
/// this a cut-out thins away with distance, as its averaged alpha falls
/// under the cutoff; a tree far off is a few sticks.
pub fn levels_keeping_coverage(
    top: &[u8],
    width: u32,
    height: u32,
    srgb: bool,
    cutoff: f32,
) -> (Vec<u8>, u32) {
    let (mut data, count) = levels(top, width, height, srgb);
    let cut = (cutoff.clamp(0.01, 0.99) * 255.0) as u8;
    let covered = |level: &[u8]| -> f32 {
        let texels = level.len() / 4;
        level
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|texel| texel[3] > cut)
            .count() as f32
            / texels.max(1) as f32
    };
    let wanted = covered(top);
    let (mut wide, mut high) = (width as usize, height as usize);
    let mut at = wide * high * 4;
    for _ in 1..count {
        wide = (wide / 2).max(1);
        high = (high / 2).max(1);
        let size = wide * high * 4;
        let level = &mut data[at..at + size];
        // The scale that covers as much: found by halving the interval.
        let (mut low, mut high_scale) = (0.0f32, 8.0f32);
        for _ in 0..16 {
            let middle = (low + high_scale) * 0.5;
            let share = level
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|texel| scaled(texel[3], middle) > cut)
                .count() as f32
                / (wide * high) as f32;
            if share < wanted {
                low = middle;
            } else {
                high_scale = middle;
            }
        }
        for texel in level.as_chunks_mut::<4>().0 {
            texel[3] = scaled(texel[3], high_scale);
        }
        at += size;
    }
    (data, count)
}

fn scaled(alpha: u8, scale: f32) -> u8 {
    (alpha as f32 * scale).round().min(255.0) as u8
}

