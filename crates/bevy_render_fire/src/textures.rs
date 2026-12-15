//! The fire's textures, made when the plugin starts: nothing to ship or load.
//!
//! - **Puff** ([`puff`]): a soft round blot with a ragged edge, for smoke and
//!   the glow over the coals.
//! - **Spark** ([`spark`]): a small soft dot, stretched along its path by
//!   the particle's orientation.
//!
//! All are white with the shape in every channel, as the particles' colour
//! is the effect's ([`bevy_hanabi::ImageSampleMapping::Modulate`]).

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

/// Smooth noise in 0..1 from a 2D lattice of hashed values.
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let hash = |ix: i32, iy: i32| -> f32 {
        let mut h = (ix as u32).wrapping_mul(0x8da6_b343)
            ^ (iy as u32).wrapping_mul(0xd816_3841)
            ^ seed.wrapping_mul(0xcb1a_b31f);
        h ^= h >> 13;
        h = h.wrapping_mul(0x5bd1_e995);
        h ^= h >> 15;
        (h & 0xffff) as f32 / 65535.0
    };
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (ix, iy) = (x0 as i32, y0 as i32);
    let top = hash(ix, iy) + (hash(ix + 1, iy) - hash(ix, iy)) * sx;
    let bottom = hash(ix, iy + 1) + (hash(ix + 1, iy + 1) - hash(ix, iy + 1)) * sx;
    top + (bottom - top) * sy
}

/// Noise of a few octaves, about 0..1.
fn fractal(x: f32, y: f32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    for octave in 0..4 {
        sum += value_noise(x * frequency, y * frequency, seed + octave) * amplitude;
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / 0.9375
}

fn image(size: UVec2, texel: impl Fn(u32, u32) -> f32) -> Image {
    let mut data = Vec::with_capacity((size.x * size.y * 4) as usize);
    for y in 0..size.y {
        for x in 0..size.x {
            let value = (texel(x, y).clamp(0.0, 1.0) * 255.0).round() as u8;
            data.extend_from_slice(&[value, value, value, value]);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

/// A soft round blot with a ragged edge.
pub fn puff() -> Image {
    let side = 64;
    image(UVec2::splat(side), |x, y| {
        let u = (x as f32 + 0.5) / side as f32 * 2.0 - 1.0;
        let v = (y as f32 + 0.5) / side as f32 * 2.0 - 1.0;
        let r = (u * u + v * v).sqrt();
        let ragged = fractal(u * 2.5 + 3.0, v * 2.5 + 7.0, 3);
        let edge = 0.55 + 0.4 * ragged;
        let inside = (1.0 - r / edge).clamp(0.0, 1.0);
        inside * inside * (3.0 - 2.0 * inside)
    })
}

/// A small soft dot.
pub fn spark() -> Image {
    let side = 16;
    image(UVec2::splat(side), |x, y| {
        let u = (x as f32 + 0.5) / side as f32 * 2.0 - 1.0;
        let v = (y as f32 + 0.5) / side as f32 * 2.0 - 1.0;
        let r = (u * u + v * v).sqrt();
        (1.0 - r).clamp(0.0, 1.0).powf(1.5)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texel(image: &Image, x: u32, y: u32) -> u8 {
        let width = image.texture_descriptor.size.width;
        image.data.as_ref().unwrap()[((y * width + x) * 4) as usize]
    }

    #[test]
    fn a_puff_is_round_and_soft() {
        let puff = puff();
        assert!(texel(&puff, 32, 32) > 200);
        assert_eq!(texel(&puff, 0, 0), 0);
        assert_eq!(texel(&spark(), 0, 0), 0);
        assert!(texel(&spark(), 8, 8) > 100);
    }
}

/// How charred the wood is along a log, 0 at the end out of the fire (`v`
/// 0, the cylinder's foot) to 1 at the end in it (`v` 1, its top, which
/// leans in over the coals).
fn char_along(v: f32) -> f32 {
    let t = ((v - 0.38) / 0.3).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The distance from a point to the nearest edge between cells (a cracked
/// surface's cracks), in cell units, wrapping every `cells` across.
fn crack_distance(x: f32, y: f32, cells: f32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let mut first = f32::MAX;
    let mut second = f32::MAX;
    for oy in -1..=1 {
        for ox in -1..=1 {
            let gx = cx + ox as f32;
            let gy = cy + oy as f32;
            let wrapped = gx.rem_euclid(cells);
            let jx = value_noise(wrapped * 7.1, gy * 3.3, 41);
            let jy = value_noise(wrapped * 5.7, gy * 9.1, 43);
            let dx = gx + 0.15 + 0.7 * jx - x;
            let dy = gy + 0.15 + 0.7 * jy - y;
            let d = (dx * dx + dy * dy).sqrt();
            if d < first {
                second = first;
                first = d;
            } else if d < second {
                second = d;
            }
        }
    }
    second - first
}

fn rgba_image(size: UVec2, srgb: bool, texel: impl Fn(f32, f32) -> [f32; 3]) -> Image {
    let mut data = Vec::with_capacity((size.x * size.y * 4) as usize);
    for y in 0..size.y {
        for x in 0..size.x {
            let u = (x as f32 + 0.5) / size.x as f32;
            let v = (y as f32 + 0.5) / size.y as f32;
            let colour = texel(u, v);
            for channel in colour {
                data.push((channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            data.push(255);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        if srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::ClampToEdge,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

/// The cracks in a log's char: cells pulled out of shape by noise, longer
/// along the log than around it, so they are not a honeycomb.
fn warped_crack(u: f32, v: f32) -> f32 {
    let wu = u * 9.0 + 0.9 * (fractal(u * 3.0, v * 4.0, 71) - 0.5);
    let wv = v * 13.0 + 1.6 * (fractal(u * 4.0, v * 2.5, 73) - 0.5);
    crack_distance(wu, wv, 9.0)
}

/// A log's colour around and along it (a cylinder's side): bark with grain
/// running along it at the end out of the fire, charcoal broken into
/// blocks by cracks at the end in it.
pub fn log_colour() -> Image {
    let size = UVec2::new(128, 256);
    rgba_image(size, true, |u, v| {
        let grain = fractal(u * 24.0, v * 3.0, 51);
        let knots = fractal(u * 6.0, v * 9.0, 53);
        let bark = [
            0.3 + 0.12 * grain - 0.05 * knots,
            0.2 + 0.08 * grain - 0.04 * knots,
            0.12 + 0.05 * grain,
        ];
        let charred = char_along(v);
        let crack = warped_crack(u, v);
        let block = 0.035 + 0.035 * fractal(u * 30.0, v * 30.0, 57);
        // The cracks between the blocks are darker still; ash greys the
        // blocks' faces a little where the char is old.
        let ash = 0.06 * fractal(u * 14.0, v * 20.0, 59) * charred;
        let char = block * (0.4 + 0.6 * (crack * 6.0).min(1.0)) + ash;
        let mix = |a: f32, b: f32| a + (b - a) * charred;
        [mix(bark[0], char), mix(bark[1], char * 0.95), mix(bark[2], char * 0.9)]
    })
}

/// Where a log glows: the cracks in its char, orange, brightest deepest in
/// the fire; nothing on the bark.
pub fn log_glow() -> Image {
    let size = UVec2::new(128, 256);
    rgba_image(size, true, |u, v| {
        let charred = char_along(v);
        let crack = warped_crack(u, v);
        let line = (1.0 - crack / 0.045).clamp(0.0, 1.0);
        // Only some cracks glow, in patches, and the deepest char most.
        let patches = fractal(u * 5.0, v * 7.0, 67);
        let gate = ((patches - 0.48) / 0.2).clamp(0.0, 1.0);
        let embers = fractal(u * 8.0, v * 12.0, 61);
        let glow = line * line * gate * charred.powi(3) * (0.4 + 0.6 * embers);
        // A deep orange: wood's embers, not white-hot metal.
        [glow, glow * 0.2, glow * 0.025]
    })
}
