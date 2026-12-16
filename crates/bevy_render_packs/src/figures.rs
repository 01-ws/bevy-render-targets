//! What a pack's scene file needs on the GPU, found before it loads: each
//! texture its materials name, with its size and how the GPU will hold it,
//! and the bytes of the file's own buffers (its meshes as authored).
//!
//! The texture limit a scene is given is decided from this and from what is
//! free when it loads (`bevy_render_targets::gpu_memory`), so it is read from
//! the files' headers alone: from a folder, the first bytes of each image; from
//! a sealed pack, the sizes its index keeps ([`crate::sealed::Entry::image`]).
//! A pack sealed before the index kept them has each image read whole, and
//! says how many it had to.

use std::io::Read;
use std::path::Path;

use brt_texels::fit::{TexelLayout, TextureFigure};
use brt_texels::header::{HEAD, image_size};

use crate::Pack;
use crate::prepare::image_uses;

/// What [`scene_figures`] finds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneFigures {
    /// Each texture once, by its path in the pack.
    pub textures: Vec<(String, TextureFigure)>,
    /// The bytes of the scene file's buffers.
    pub buffer_bytes: u64,
    /// Textures whose size could not be found (a format not read here).
    pub unknown: Vec<String>,
    /// Images read whole for their size (a sealed pack whose index has none).
    pub read_whole: usize,
}

impl SceneFigures {
    /// The textures' figures, without their paths.
    pub fn figures(&self) -> Vec<TextureFigure> {
        self.textures.iter().map(|(_, figure)| *figure).collect()
    }
}

/// Reads `file` of `pack`, or its first `limit` bytes where it can.
fn read(pack: &Pack, file: &str, limit: Option<usize>) -> Result<Vec<u8>, String> {
    match &pack.sealed {
        Some(sealed) => sealed.read(file),
        None => {
            let path = pack.dir.join(file);
            let opened = std::fs::File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            let mut bytes = Vec::new();
            match limit {
                Some(limit) => opened.take(limit as u64).read_to_end(&mut bytes),
                None => (&opened).read_to_end(&mut bytes),
            }
            .map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(bytes)
        }
    }
}

/// How the GPU holds a texture of this use and size.
fn layout(compressed: bool, colour: bool, normal: bool) -> TexelLayout {
    if compressed {
        TexelLayout::Blocks4x4
    } else if normal && !colour {
        TexelLayout::Rg8
    } else {
        // Base colour, emissive, metallic-roughness, occlusion with them:
        // four channels. (An occlusion map on its own is held in one, so
        // this counts it high.)
        TexelLayout::Rgba8
    }
}

/// The textures and buffers of the glTF file `scene_file` in `pack`.
pub fn scene_figures(pack: &Pack, scene_file: &str) -> Result<SceneFigures, String> {
    let text = read(pack, scene_file, None)?;
    let scene: serde_json::Value =
        serde_json::from_slice(&text).map_err(|error| format!("{scene_file}: {error}"))?;
    let folder = Path::new(scene_file).parent().unwrap_or(Path::new(""));
    let mut figures = SceneFigures {
        buffer_bytes: scene["buffers"]
            .as_array()
            .map(|buffers| buffers.iter().filter_map(|buffer| buffer["byteLength"].as_u64()).sum())
            .unwrap_or(0),
        ..default()
    };
    for (_, relative, usage) in image_uses(&scene) {
        let file = folder.join(&relative).to_string_lossy().replace('\\', "/");
        let indexed = pack
            .sealed
            .as_ref()
            .and_then(|sealed| sealed.entries().get(&file).and_then(|entry| entry.image));
        let lower = file.to_ascii_lowercase();
        let compressed_name = lower.ends_with(".basis") || lower.ends_with(".ktx2");
        let size = match indexed {
            Some([width, height]) => Some((width, height, compressed_name)),
            None => {
                let whole = pack.sealed.is_some();
                let head = match read(pack, &file, (!whole).then_some(HEAD)) {
                    Ok(head) => head,
                    Err(_) => {
                        figures.unknown.push(file);
                        continue;
                    }
                };
                if whole {
                    figures.read_whole += 1;
                }
                image_size(&head).map(|size| (size.width, size.height, size.compressed))
            }
        };
        match size {
            Some((width, height, compressed)) => figures.textures.push((
                file,
                TextureFigure {
                    width,
                    height,
                    layout: layout(compressed, usage.colour, usage.normal),
                },
            )),
            None => figures.unknown.push(file),
        }
    }
    Ok(figures)
}

fn default() -> SceneFigures {
    SceneFigures::default()
}

/// Everything of `pack` that a scene of it loads: the textures of each of
/// its glTF files (the scene, its layers, its scatter's prototypes) and each
/// image its manifest names (terrain layers, decals), once each.
pub fn pack_figures(pack: &Pack) -> Result<SceneFigures, String> {
    let files: Vec<String> = match &pack.sealed {
        Some(sealed) => sealed.paths().cloned().collect(),
        None => crate::sealed::files_of(&pack.dir)?,
    };
    let mut all = SceneFigures::default();
    let mut seen = std::collections::HashSet::new();
    for gltf in files.iter().filter(|file| file.to_ascii_lowercase().ends_with(".gltf")) {
        let figures = scene_figures(pack, gltf)?;
        all.buffer_bytes += figures.buffer_bytes;
        all.read_whole += figures.read_whole;
        all.unknown.extend(figures.unknown);
        for (path, figure) in figures.textures {
            if seen.insert(path.clone()) {
                all.textures.push((path, figure));
            }
        }
    }
    // Images the manifest names that no glTF does.
    let manifest = read(pack, crate::MANIFEST, None).unwrap_or_default();
    let manifest = String::from_utf8_lossy(&manifest);
    let named: Vec<&String> = files
        .iter()
        .filter(|file| {
            let lower = file.to_ascii_lowercase();
            [".png", ".jpg", ".jpeg", ".basis", ".ktx2"].iter().any(|ext| lower.ends_with(ext))
                && !seen.contains(*file)
                && manifest.contains(file.as_str())
        })
        .collect();
    for file in named {
        let indexed = pack
            .sealed
            .as_ref()
            .and_then(|sealed| sealed.entries().get(file).and_then(|entry| entry.image));
        let lower = file.to_ascii_lowercase();
        let compressed_name = lower.ends_with(".basis") || lower.ends_with(".ktx2");
        let size = match indexed {
            Some([width, height]) => Some((width, height, compressed_name)),
            None => {
                let whole = pack.sealed.is_some();
                if whole {
                    all.read_whole += 1;
                }
                read(pack, file, (!whole).then_some(HEAD))
                    .ok()
                    .and_then(|head| image_size(&head))
                    .map(|size| (size.width, size.height, size.compressed))
            }
        };
        seen.insert(file.clone());
        match size {
            Some((width, height, compressed)) => all.textures.push((
                file.clone(),
                TextureFigure {
                    width,
                    height,
                    layout: layout(compressed, true, false),
                },
            )),
            None => all.unknown.push(file.clone()),
        }
    }
    Ok(all)
}

/// The folder, beside the installed packs, where [`pack_figures_cached`]
/// keeps what it read.
pub const FIGURES_DIR: &str = ".figures";

fn layout_name(layout: TexelLayout) -> &'static str {
    match layout {
        TexelLayout::Rgba8 => "rgba8",
        TexelLayout::Rg8 => "rg8",
        TexelLayout::R8 => "r8",
        TexelLayout::Blocks4x4 => "blocks4x4",
    }
}

fn layout_of(name: &str) -> Option<TexelLayout> {
    Some(match name {
        "rgba8" => TexelLayout::Rgba8,
        "rg8" => TexelLayout::Rg8,
        "r8" => TexelLayout::R8,
        "blocks4x4" => TexelLayout::Blocks4x4,
        _ => return None,
    })
}

/// [`pack_figures`], read once and kept for a sealed pack whose index has no
/// image sizes (one sealed before it kept them), which otherwise has every
/// image read whole each time a scene of it loads. What is kept is in
/// [`FIGURES_DIR`] beside the pack's file, and holds while the file is the same
/// size and has the same date. Any other pack is read as it is: from its
/// index or its files' headers, which costs next to nothing.
pub fn pack_figures_cached(pack: &Pack) -> Result<SceneFigures, String> {
    let Some(sealed) = &pack.sealed else {
        return pack_figures(pack);
    };
    if sealed.entries().values().any(|entry| entry.image.is_some()) {
        return pack_figures(pack);
    }
    let stamp = std::fs::metadata(&pack.dir).ok().map(|meta| {
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs());
        (meta.len(), modified)
    });
    let cache = match (pack.dir.parent(), pack.dir.file_name()) {
        (Some(folder), Some(name)) => {
            Some(folder.join(FIGURES_DIR).join(format!("{}.json", name.to_string_lossy())))
        }
        _ => None,
    };
    let read_cache = || -> Option<SceneFigures> {
        let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(cache.as_ref()?).ok()?).ok()?;
        let (size, modified) = stamp?;
        if kept["size"].as_u64()? != size || kept["modified"].as_u64()? != modified {
            return None;
        }
        let mut textures = Vec::new();
        for texture in kept["textures"].as_array()? {
            textures.push((
                texture["path"].as_str()?.to_string(),
                TextureFigure {
                    width: texture["width"].as_u64()? as u32,
                    height: texture["height"].as_u64()? as u32,
                    layout: layout_of(texture["layout"].as_str()?)?,
                },
            ));
        }
        Some(SceneFigures {
            textures,
            buffer_bytes: kept["buffer_bytes"].as_u64()?,
            unknown: kept["unknown"]
                .as_array()?
                .iter()
                .filter_map(|path| path.as_str().map(str::to_string))
                .collect(),
            read_whole: 0,
        })
    };
    if let Some(kept) = read_cache() {
        return Ok(kept);
    }
    let figures = pack_figures(pack)?;
    if let (Some(cache), Some((size, modified))) = (&cache, stamp) {
        let kept = serde_json::json!({
            "size": size,
            "modified": modified,
            "buffer_bytes": figures.buffer_bytes,
            "unknown": figures.unknown,
            "textures": figures.textures.iter().map(|(path, figure)| serde_json::json!({
                "path": path,
                "width": figure.width,
                "height": figure.height,
                "layout": layout_name(figure.layout),
            })).collect::<Vec<_>>(),
        });
        // Kept where it can be: a folder that cannot be written only costs
        // the next load the same read again.
        if let Some(folder) = cache.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(cache, kept.to_string());
    }
    Ok(figures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::{Use, encode};

    #[test]
    fn a_layout_is_kept_by_its_name() {
        for layout in [TexelLayout::Rgba8, TexelLayout::Rg8, TexelLayout::R8, TexelLayout::Blocks4x4] {
            assert_eq!(layout_of(layout_name(layout)), Some(layout));
        }
        assert_eq!(layout_of("bc9"), None);
    }

    #[test]
    fn a_prepared_textures_size_is_read_from_its_header_as_the_transcoder_reads_it() {
        let (width, height) = (64u32, 32u32);
        let top = vec![128u8; (width * height * 4) as usize];
        let file = encode(top, width, height, Use { colour: true, normal: false, cutoff: None }).unwrap();
        let mut transcoder = basis_universal::Transcoder::new();
        transcoder.prepare_transcoding(&file).unwrap();
        let level = transcoder.image_level_description(&file, 0, 0).unwrap();
        let size = image_size(&file[..file.len().min(HEAD)]).expect("read");
        assert_eq!((size.width, size.height), (level.original_width, level.original_height));
        assert!(size.compressed);
    }

    #[test]
    fn a_prepared_scenes_textures_are_counted_as_blocks() {
        let dir = std::env::temp_dir().join(format!("brt-figures-prepared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("textures")).unwrap();
        let top = vec![200u8; 64 * 64 * 4];
        let file = encode(top, 64, 64, Use { colour: true, normal: false, cutoff: None }).unwrap();
        std::fs::write(dir.join("textures/a.png.basis"), file).unwrap();
        let gltf = serde_json::json!({
            "images": [{ "uri": "textures/a.png.basis" }],
            "textures": [{ "source": 0 }],
            "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }]
        });
        std::fs::write(dir.join("scene.gltf"), gltf.to_string()).unwrap();
        let mut pack = Pack::in_memory("t", "t", "");
        pack.dir = dir.clone();
        let found = scene_figures(&pack, "scene.gltf").unwrap();
        assert_eq!(
            found.textures,
            vec![(
                "textures/a.png.basis".to_string(),
                TextureFigure { width: 64, height: 64, layout: TexelLayout::Blocks4x4 }
            )]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folders_scene_has_its_textures_with_their_use() {
        let dir = std::env::temp_dir().join(format!("brt-figures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("textures")).unwrap();
        let png = |path: &Path, side: u32| {
            image::RgbaImage::from_pixel(side, side, image::Rgba([1, 2, 3, 255]))
                .save(path)
                .unwrap();
        };
        png(&dir.join("textures/a.png"), 64);
        png(&dir.join("textures/n.png"), 32);
        let gltf = serde_json::json!({
            "buffers": [{ "byteLength": 1000 }, { "byteLength": 24 }],
            "images": [{ "uri": "textures/a.png" }, { "uri": "textures/n.png" }],
            "textures": [{ "source": 0 }, { "source": 1 }],
            "materials": [{
                "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } },
                "normalTexture": { "index": 1 }
            }]
        });
        std::fs::write(dir.join("scene.gltf"), gltf.to_string()).unwrap();
        let mut pack = Pack::in_memory("t", "t", "");
        pack.dir = dir.clone();
        let found = scene_figures(&pack, "scene.gltf").unwrap();
        assert_eq!(found.buffer_bytes, 1024);
        assert!(found.unknown.is_empty(), "{:?}", found.unknown);
        let by_name: std::collections::HashMap<_, _> = found.textures.iter().cloned().collect();
        assert_eq!(
            by_name["textures/a.png"],
            TextureFigure { width: 64, height: 64, layout: TexelLayout::Rgba8 }
        );
        assert_eq!(
            by_name["textures/n.png"],
            TextureFigure { width: 32, height: 32, layout: TexelLayout::Rg8 }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
