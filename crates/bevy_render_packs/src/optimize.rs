//! The low-end pass: a pack's textures brought down to a size a small GPU
//! can hold.
//!
//! A scene published with 4K textures needs gigabytes of GPU memory before a
//! triangle is drawn. A pack that offers a low-end variant (`[low_end]` in its
//! manifest) can be installed with every texture larger than the variant's
//! size reduced to it: the same scene, the same files and names, a sixteenth
//! of the texture memory at 1024. It is a choice made at install, for the
//! machines that need it; nothing is reduced that is already small enough,
//! and a machine that can hold the scene as published is not asked to.
//!
//! What is reduced is found from the scene itself: the images the pack's glTF
//! files name. A colour texture (base colour, emissive) is averaged in linear
//! light, weighted by its alpha so a cut-out's edge keeps its colour; a data
//! texture (normals, roughness, occlusion) is averaged as the numbers it
//! holds. Textures embedded in a `.glb` are left as they are.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{DynamicImage, GenericImageView, ImageFormat};

use crate::Manifest;

/// What the pass did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Images the scene names.
    pub images: usize,
    /// Of those, the ones that were larger than the size and were reduced.
    pub reduced: usize,
    /// Their size on disk before and after.
    pub bytes_before: u64,
    pub bytes_after: u64,
}

/// A texture of the scene, and whether it holds colour.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Texture {
    path: PathBuf,
    colour: bool,
}

/// Reduces every texture of `manifest`'s scene files in `pack_dir` that is
/// larger than `size` pixels on its longer side to `size`, in place.
/// `report` is called with how many images are done, of how many.
pub fn reduce_textures(
    pack_dir: &Path,
    manifest: &Manifest,
    size: u32,
    report: &mut dyn FnMut(u64, u64),
) -> Result<Summary, String> {
    let mut textures: BTreeMap<PathBuf, bool> = BTreeMap::new();
    for file in &manifest.files {
        if !file.path.to_ascii_lowercase().ends_with(".gltf") {
            continue;
        }
        for texture in scene_textures(&pack_dir.join(&file.path))? {
            // Colour wins: an image used both ways is rare, and averaging
            // data as colour is the smaller error.
            *textures.entry(texture.path).or_insert(false) |= texture.colour;
        }
    }
    let textures: Vec<Texture> = textures
        .into_iter()
        .map(|(path, colour)| Texture { path, colour })
        .collect();
    let total = textures.len() as u64;
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let summary = Mutex::new(Summary {
        images: textures.len(),
        ..Summary::default()
    });
    let failure: Mutex<Option<String>> = Mutex::new(None);
    // A 4K image is 64 MiB decoded: a few at a time, on a machine that is
    // doing this because it is small.
    let workers = std::thread::available_parallelism()
        .map_or(2, |count| count.get())
        .clamp(1, 6);
    let working = AtomicUsize::new(workers);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(texture) = textures.get(index) else {
                        break;
                    };
                    if failure.lock().unwrap().is_some() {
                        break;
                    }
                    match reduce(texture, size) {
                        Ok(Some((before, after))) => {
                            let mut summary = summary.lock().unwrap();
                            summary.reduced += 1;
                            summary.bytes_before += before;
                            summary.bytes_after += after;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            *failure.lock().unwrap() = Some(error);
                            break;
                        }
                    }
                    done.fetch_add(1, Ordering::Relaxed);
                }
                working.fetch_sub(1, Ordering::Relaxed);
            });
        }
        // The caller hears how far it is from its own thread.
        let mut said = u64::MAX;
        loop {
            let resting = working.load(Ordering::Relaxed) == 0;
            let finished = done.load(Ordering::Relaxed) as u64;
            if finished != said {
                said = finished;
                report(finished, total);
            }
            if resting {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
    if let Some(error) = failure.into_inner().unwrap() {
        return Err(error);
    }
    Ok(summary.into_inner().unwrap())
}

/// The images a glTF file names, with how each is used.
fn scene_textures(gltf: &Path) -> Result<Vec<Texture>, String> {
    let at = |error: &dyn std::fmt::Display| format!("{}: {error}", gltf.display());
    let text = std::fs::read_to_string(gltf).map_err(|error| at(&error))?;
    let scene: serde_json::Value = serde_json::from_str(&text).map_err(|error| at(&error))?;
    let folder = gltf.parent().unwrap_or(Path::new(""));
    let list = |key: &str| scene[key].as_array().cloned().unwrap_or_default();
    let images = list("images");
    let textures = list("textures");
    // texture index -> image index
    let image_of = |texture: &serde_json::Value| -> Option<usize> {
        let index = texture["index"].as_u64()? as usize;
        textures.get(index)?["source"].as_u64().map(|i| i as usize)
    };
    let mut colour = vec![false; images.len()];
    let mut used = vec![false; images.len()];
    for material in list("materials") {
        let pbr = &material["pbrMetallicRoughness"];
        for (slot, is_colour) in [
            (&pbr["baseColorTexture"], true),
            (&material["emissiveTexture"], true),
            (&pbr["metallicRoughnessTexture"], false),
            (&material["normalTexture"], false),
            (&material["occlusionTexture"], false),
        ] {
            if let Some(image) = image_of(slot).filter(|image| *image < images.len()) {
                used[image] = true;
                colour[image] |= is_colour;
            }
        }
    }
    let mut found = Vec::new();
    for (index, image) in images.iter().enumerate() {
        // An image in a buffer view or a data URI is part of another file.
        let Some(uri) = image["uri"]
            .as_str()
            .filter(|uri| !uri.starts_with("data:"))
        else {
            continue;
        };
        let mut relative = percent_decode(uri);
        // `./textures/a.png` is `textures/a.png`.
        while let Some(rest) = relative.strip_prefix("./") {
            relative = rest.to_string();
        }
        if !crate::safe_relative(&relative) {
            continue;
        }
        found.push(Texture {
            path: folder.join(relative),
            // An image no material uses is treated as data: nothing is lost.
            colour: used[index] && colour[index],
        });
    }
    Ok(found)
}

/// `%20` and its like in a glTF URI.
pub(crate) fn percent_decode(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
        match (bytes[at], bytes.get(at + 1), bytes.get(at + 2)) {
            (b'%', Some(&high), Some(&low)) if hex(high).is_some() && hex(low).is_some() => {
                out.push(hex(high).unwrap() * 16 + hex(low).unwrap());
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reduces one texture if it is larger than `size`: its bytes on disk before
/// and after, or `None` when it was small enough or is not a kind this pass
/// rewrites.
fn reduce(texture: &Texture, size: u32) -> Result<Option<(u64, u64)>, String> {
    let path = &texture.path;
    let at = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let format = match ImageFormat::from_path(path) {
        Ok(format @ (ImageFormat::Png | ImageFormat::Jpeg)) => format,
        _ => return Ok(None),
    };
    let Ok((width, height)) = image::image_dimensions(path) else {
        // Named by the scene and not there, or not readable: the scene's own
        // matter, and not made worse here.
        return Ok(None);
    };
    if width.max(height) <= size {
        return Ok(None);
    }
    let before = std::fs::metadata(path).map_err(|error| at(&error))?.len();
    let image = image::open(path).map_err(|error| at(&error))?;
    let scale = size as f64 / width.max(height) as f64;
    let to = (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    );
    let reduced = resample(&image, to, texture.colour);
    // Beside the original, then in its place: a pass that is stopped leaves
    // every texture whole, at one size or the other.
    let partial = path.with_extension("partial");
    reduced
        .save_with_format(&partial, format)
        .map_err(|error| at(&error))?;
    std::fs::rename(&partial, path).map_err(|error| at(&error))?;
    let after = std::fs::metadata(path).map_err(|error| at(&error))?.len();
    Ok(Some((before, after)))
}

/// `image` at `to` pixels, each the average of the pixels it covers: in
/// linear light and weighted by alpha for colour, as stored for data.
fn resample(image: &DynamicImage, to: (u32, u32), colour: bool) -> DynamicImage {
    let (width, height) = image.dimensions();
    let alpha = image.color().has_alpha();
    let grey = !image.color().has_color();
    let source = image.to_rgba8();
    let decode: Vec<f32> = (0..256)
        .map(|value| {
            let v = value as f32 / 255.0;
            if !colour {
                v
            } else if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect();
    let encode = |v: f32| -> u8 {
        let v = v.clamp(0.0, 1.0);
        let stored = if !colour {
            v
        } else if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (stored * 255.0 + 0.5) as u8
    };
    let mut out = image::RgbaImage::new(to.0, to.1);
    for y in 0..to.1 {
        // The rows and columns of the source this pixel covers.
        let y0 = (y as u64 * height as u64 / to.1 as u64) as u32;
        let y1 =
            (((y as u64 + 1) * height as u64).div_ceil(to.1 as u64) as u32).clamp(y0 + 1, height);
        for x in 0..to.0 {
            let x0 = (x as u64 * width as u64 / to.0 as u64) as u32;
            let x1 =
                (((x as u64 + 1) * width as u64).div_ceil(to.0 as u64) as u32).clamp(x0 + 1, width);
            let mut sum = [0.0f32; 3];
            let mut weighted = [0.0f32; 3];
            let mut alpha_sum = 0.0f32;
            let mut count = 0.0f32;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let pixel = source.get_pixel(sx, sy).0;
                    let a = pixel[3] as f32 / 255.0;
                    for channel in 0..3 {
                        let value = decode[pixel[channel] as usize];
                        sum[channel] += value;
                        weighted[channel] += value * a;
                    }
                    alpha_sum += a;
                    count += 1.0;
                }
            }
            let mut pixel = [0u8; 4];
            for channel in 0..3 {
                // Colour under a cut-out is the colour of what is there, not
                // of what was cut away.
                let value = if colour && alpha && alpha_sum > 0.0 {
                    weighted[channel] / alpha_sum
                } else {
                    sum[channel] / count
                };
                pixel[channel] = encode(value);
            }
            pixel[3] = (alpha_sum / count * 255.0 + 0.5) as u8;
            out.put_pixel(x, y, image::Rgba(pixel));
        }
    }
    let out = DynamicImage::ImageRgba8(out);
    // As it was: grey stays grey, and an image without alpha gains none.
    match (grey, alpha) {
        (true, true) => DynamicImage::ImageLumaA8(out.to_luma_alpha8()),
        (true, false) => DynamicImage::ImageLuma8(out.to_luma8()),
        (false, true) => out,
        (false, false) => DynamicImage::ImageRgb8(out.to_rgb8()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("brt-optimize-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("textures")).unwrap();
        root
    }

    const SCENE: &str = r#"{
        "asset": {"version": "2.0"},
        "images": [
            {"uri": "textures/wall%20colour.png"},
            {"uri": "./textures/wall_normal.png"},
            {"uri": "textures/small.png"},
            {"uri": "data:image/png;base64,AAAA"}
        ],
        "textures": [{"source": 0}, {"source": 1}, {"source": 2}],
        "materials": [{
            "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}},
            "normalTexture": {"index": 1},
            "occlusionTexture": {"index": 2}
        }]
    }"#;

    fn manifest() -> Manifest {
        crate::parse(
            "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"1\"\nlicense = \"x\"\n[[file]]\npath = \"scene.gltf\"\n[low_end]\ntexture_size = 1024\ngpu_memory_mib = 100\n",
        )
        .unwrap()
    }

    #[test]
    fn the_scenes_textures_are_found_with_their_use() {
        let root = scratch("find");
        std::fs::write(root.join("scene.gltf"), SCENE).unwrap();
        let found = scene_textures(&root.join("scene.gltf")).unwrap();
        assert_eq!(
            found,
            [
                Texture {
                    path: root.join("textures/wall colour.png"),
                    colour: true
                },
                Texture {
                    path: root.join("textures/wall_normal.png"),
                    colour: false
                },
                Texture {
                    path: root.join("textures/small.png"),
                    colour: false
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Only what is larger than the size is touched; colour is averaged in
    /// linear light, data as stored.
    #[test]
    fn textures_above_the_size_are_reduced_to_it() {
        let root = scratch("reduce");
        std::fs::write(root.join("scene.gltf"), SCENE).unwrap();
        // Black and white in halves: the average is not the same number in
        // linear light as in stored values.
        let halves = image::RgbImage::from_fn(16, 8, |x, _| {
            if x % 2 == 0 {
                image::Rgb([0, 0, 0])
            } else {
                image::Rgb([255, 255, 255])
            }
        });
        halves.save(root.join("textures/wall colour.png")).unwrap();
        halves.save(root.join("textures/wall_normal.png")).unwrap();
        image::RgbImage::new(4, 4)
            .save(root.join("textures/small.png"))
            .unwrap();
        let small_before = std::fs::read(root.join("textures/small.png")).unwrap();

        let mut last = (0, 0);
        let summary = reduce_textures(&root, &manifest(), 4, &mut |done, total| {
            last = (done, total)
        })
        .unwrap();
        assert_eq!((summary.images, summary.reduced), (3, 2));
        assert_eq!(last, (3, 3));

        let colour = image::open(root.join("textures/wall colour.png")).unwrap();
        assert_eq!(colour.dimensions(), (4, 2));
        // Half the light is 188 in sRGB, not 128.
        assert_eq!(colour.to_rgb8().get_pixel(0, 0).0, [188, 188, 188]);
        let data = image::open(root.join("textures/wall_normal.png")).unwrap();
        assert_eq!(data.dimensions(), (4, 2));
        assert_eq!(data.to_rgb8().get_pixel(0, 0).0, [128, 128, 128]);
        assert_eq!(
            std::fs::read(root.join("textures/small.png")).unwrap(),
            small_before
        );
        // Nothing of the pass is left beside the textures.
        assert_eq!(std::fs::read_dir(root.join("textures")).unwrap().count(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A cut-out's edge keeps the colour of what is there.
    #[test]
    fn colour_is_weighted_by_alpha() {
        let leaf = image::RgbaImage::from_fn(2, 2, |x, _| {
            if x == 0 {
                image::Rgba([0, 255, 0, 255])
            } else {
                image::Rgba([255, 0, 255, 0])
            }
        });
        let reduced = resample(&DynamicImage::ImageRgba8(leaf), (1, 1), true).to_rgba8();
        assert_eq!(reduced.get_pixel(0, 0).0, [0, 255, 0, 128]);
    }
}
