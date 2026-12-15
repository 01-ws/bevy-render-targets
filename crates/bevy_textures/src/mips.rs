//! Mip levels: a texture as it is to be read from afar.
//!
//! Bevy reads a PNG or a JPEG as one level. A texture of one level, seen
//! from far enough that a pixel covers many of its texels, is read at a few
//! of them and not all: ground and leaves shimmer and show patterns that
//! are not in the texture. A texture with every mip level is read at the
//! level whose texels are the size of the pixel.
//!
//! [`with_mips`] adds the levels to an image of four 8-bit channels; ask
//! for it as images load with [`WantMips`]. [`stacked`] makes several
//! images of one size into one texture array, with its levels, for a
//! material that picks among them (bevy_terrain2's ground does).
//!
//! A colour texture (an sRGB format) is averaged in linear light; any
//! other is averaged as the numbers it holds. A normal map's averaged
//! normals are shorter than one where the surface is rough; a shader that
//! reads one normalizes what it reads, as Bevy's does.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    platform::collections::HashSet,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

/// Images to give their mip levels to as they load.
#[derive(Resource, Default)]
pub struct WantMips(HashSet<AssetId<Image>>);

impl WantMips {
    /// `image` is given its levels when it has loaded.
    pub fn add(&mut self, image: &Handle<Image>) {
        self.0.insert(image.id());
    }

    /// The image with this id is given its levels when it has loaded.
    pub fn add_id(&mut self, image: AssetId<Image>) {
        self.0.insert(image);
    }
}

/// The value of an 8-bit sRGB channel in linear light.
fn linear_of(byte: u8) -> f32 {
    let value = byte as f32 / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// An 8-bit sRGB channel of a value in linear light.
fn byte_of(linear: f32) -> u8 {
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

/// Whether an image is one Bevy can be given levels for here: one layer of
/// four 8-bit channels, with its texels, and one level so far.
fn can_have_levels(image: &Image) -> bool {
    let descriptor = &image.texture_descriptor;
    matches!(
        descriptor.format,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    ) && descriptor.mip_level_count == 1
        && descriptor.size.depth_or_array_layers == 1
        && descriptor.dimension == TextureDimension::D2
        && image.data.is_some()
}

/// A sampler that reads every level, blending between them, and repeats.
fn repeating() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mipmap_filter: ImageFilterMode::Linear,
        // Ground and leaves are mostly seen at a low angle.
        anisotropy_clamp: 16,
        ..ImageSamplerDescriptor::linear()
    })
}

/// Gives `image` every mip level, and a sampler that reads them, if it is
/// one this can ([`can_have_levels`]). Says whether it did.
pub fn with_mips(image: &mut Image) -> bool {
    with_mips_cut(image, None)
}

/// The same for a cut-out whose alpha is read against `cutoff`
/// ([`levels_keeping_coverage`]).
pub fn with_mips_keeping_coverage(image: &mut Image, cutoff: f32) -> bool {
    with_mips_cut(image, Some(cutoff))
}

fn with_mips_cut(image: &mut Image, cutoff: Option<f32>) -> bool {
    if !can_have_levels(image) {
        return false;
    }
    let size = image.texture_descriptor.size;
    let srgb = image.texture_descriptor.format == TextureFormat::Rgba8UnormSrgb;
    let Some(top) = image.data.as_ref() else {
        return false;
    };
    let (data, count) = match cutoff {
        Some(cutoff) => levels_keeping_coverage(top, size.width, size.height, srgb, cutoff),
        None => levels(top, size.width, size.height, srgb),
    };
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = count;
    image.sampler = repeating();
    true
}

/// `layers`, all one size and of four 8-bit channels, as one texture array
/// with every level of each. With `srgb` the array holds colour. `None` if
/// they are not all one size or have no texels.
pub fn stacked(layers: &[&Image], srgb: bool) -> Option<Image> {
    let first = layers.first()?;
    let size = first.texture_descriptor.size;
    let mut data = Vec::new();
    let mut count = 1;
    for layer in layers {
        let own = layer.texture_descriptor.size;
        if own.width != size.width || own.height != size.height {
            return None;
        }
        let (levels, levels_count) = levels(layer.data.as_ref()?, size.width, size.height, srgb);
        data.extend_from_slice(&levels);
        count = levels_count;
    }
    // Bevy's texels of an array are layer after layer, each with all its
    // levels.
    let mut image = Image::new_uninit(
        Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: layers.len() as u32,
        },
        TextureDimension::D2,
        if srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = count;
    image.texture_view_descriptor = Some(bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..default()
    });
    image.sampler = repeating();
    Some(image)
}

/// Gives the images in [`WantMips`] their levels as they load.
pub(crate) fn give_mips(
    mut events: MessageReader<AssetEvent<Image>>,
    mut wanted: ResMut<WantMips>,
    mut images: ResMut<Assets<Image>>,
) {
    for event in events.read() {
        let AssetEvent::LoadedWithDependencies { id } = event else {
            continue;
        };
        if !wanted.0.remove(id) {
            continue;
        }
        if let Some(mut image) = images.get_mut(*id) {
            with_mips(&mut image);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(side: u32, texel: impl Fn(u32, u32) -> [u8; 4], format: TextureFormat) -> Image {
        let data = (0..side * side)
            .flat_map(|index| texel(index % side, index / side))
            .collect();
        Image::new(
            Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            format,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        )
    }

    #[test]
    fn every_level_down_to_one_texel() {
        let mut checks = image(
            8,
            |x, y| {
                if (x + y) % 2 == 0 {
                    [255; 4]
                } else {
                    [0, 0, 0, 255]
                }
            },
            TextureFormat::Rgba8Unorm,
        );
        assert!(with_mips(&mut checks));
        assert_eq!(checks.texture_descriptor.mip_level_count, 4);
        let data = checks.data.as_ref().unwrap();
        // 64 + 16 + 4 + 1 texels.
        assert_eq!(data.len(), 85 * 4);
        // A fine chequer is grey from the first level down.
        assert_eq!(&data[64 * 4..64 * 4 + 4], &[128, 128, 128, 255]);
        assert_eq!(&data[data.len() - 4..], &[128, 128, 128, 255]);
        // Once is enough.
        assert!(!with_mips(&mut checks));
    }

    #[test]
    fn colour_is_averaged_in_linear_light() {
        // Black and white in sRGB average to the sRGB of half the light,
        // which is 188, not 128.
        let mut checks = image(
            2,
            |x, _| {
                if x == 0 {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 255]
                }
            },
            TextureFormat::Rgba8UnormSrgb,
        );
        assert!(with_mips(&mut checks));
        let data = checks.data.as_ref().unwrap();
        assert_eq!(&data[16..20], &[188, 188, 188, 255]);
    }

    #[test]
    fn a_cut_out_keeps_its_coverage_far_off() {
        // Scattered specks, three in ten covered: averaged, they fall under
        // a cutoff of a half and the cut-out is gone.
        let speck = |x: u32, y: u32| {
            let hash = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 1000;
            if hash < 300 {
                [255; 4]
            } else {
                [0, 0, 0, (hash % 90) as u8]
            }
        };
        let mut lines = image(16, speck, TextureFormat::Rgba8UnormSrgb);
        let mut plain = lines.clone();
        assert!(with_mips(&mut plain));
        assert!(with_mips_keeping_coverage(&mut lines, 0.5));
        let share = |image: &Image, from: usize, texels: usize| {
            image.data.as_ref().unwrap()[from * 4..(from + texels) * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|texel| texel[3] > 127)
                .count() as f32
                / texels as f32
        };
        let top = share(&lines, 0, 256);
        assert!(top > 0.2 && top < 0.45, "{top}");
        // The levels of 8 by 8 and 4 by 4, after 256 and 256 + 64 texels:
        // kept near the top's share, where plain averaging is not.
        for (from, texels) in [(256, 64), (320, 16)] {
            let kept = share(&lines, from, texels);
            let plain = share(&plain, from, texels);
            assert!((kept - top).abs() < 0.13, "{kept} for {top}");
            assert!(
                (kept - top).abs() <= (plain - top).abs(),
                "{kept} and {plain} for {top}"
            );
        }
    }

    #[test]
    fn layers_of_one_size_stack_into_an_array() {
        let red = image(4, |_, _| [255, 0, 0, 255], TextureFormat::Rgba8UnormSrgb);
        let green = image(4, |_, _| [0, 255, 0, 255], TextureFormat::Rgba8UnormSrgb);
        let array = stacked(&[&red, &green], true).unwrap();
        assert_eq!(array.texture_descriptor.size.depth_or_array_layers, 2);
        assert_eq!(array.texture_descriptor.mip_level_count, 3);
        let data = array.data.as_ref().unwrap();
        // Each layer is 16 + 4 + 1 texels, the second after the first.
        assert_eq!(data.len(), 2 * 21 * 4);
        assert_eq!(&data[21 * 4..21 * 4 + 4], &[0, 255, 0, 255]);
        let small = image(2, |_, _| [0; 4], TextureFormat::Rgba8UnormSrgb);
        assert!(stacked(&[&red, &small], true).is_none());
    }
}
