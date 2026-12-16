//! The publish step's preparation of a pack: its scene textures as the GPU
//! holds them, made once from the authored source, instead of at every load.
//!
//! A pack is authored with PNG and JPEG textures. Loaded as they are, each is
//! decoded, given its mip levels and handed to the GPU as uncompressed 8-bit
//! texels: four bytes a texel for colour. [`prepare`] writes a copy of the pack
//! in which every texture its glTF files use is a Basis Universal file
//! (`.basis`, UASTC): one byte a texel, with every mip level, that the engine
//! turns at load into the GPU's own compressed format (BC7 on Windows and Linux
//! GPUs and Apple's that have it, ASTC on Apple's that do not, ETC2 elsewhere),
//! a quarter of the memory of the uncompressed texture. The authored pack is not
//! changed.
//!
//! How each texture is made follows how the scene's materials use it, as the
//! glTF says: a colour texture (base colour, emissive) is encoded as sRGB and
//! its levels averaged in linear light; a data texture (metallic-roughness,
//! occlusion) as linear numbers; a normal map with the encoder's normal-map
//! tuning. A cut-out's base colour (`alphaMode: MASK`) keeps as much of it over
//! its cutoff at every level as at the top, so foliage does not thin away with
//! distance (`brt_texels::levels_keeping_coverage`, as the engine's own loader
//! does for PNGs). Textures embedded in a glTF's buffers, and every other file,
//! are copied as they are.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use basis_universal::{BasisTextureFormat, ColorSpace, Compressor, CompressorParams};

/// What [`prepare`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prepared {
    /// Textures the pack's glTF files name.
    pub textures: usize,
    /// Of those, the ones encoded this time.
    pub encoded: usize,
    /// And the ones whose `.basis` from the last time was still right.
    pub kept: usize,
    /// The size on disk of the ones encoded this time, as authored and as written.
    pub bytes_before: u64,
    pub bytes_after: u64,
}

/// How a texture is used by the materials that name it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Use {
    /// A colour texture (base colour, emissive): sRGB.
    pub colour: bool,
    /// A normal map.
    pub normal: bool,
    /// The cutoff of a cut-out whose base colour it is.
    pub cutoff: Option<f32>,
}

impl Use {
    fn merge(&mut self, other: Use) {
        self.colour |= other.colour;
        self.normal |= other.normal;
        self.cutoff = match (self.cutoff, other.cutoff) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
}

/// The name a prepared texture is written under, next to its source:
/// `textures/a.png` is `textures/a.png.basis`, so `a.png` and `a.jpg` stay
/// apart.
pub fn prepared_name(source: &str) -> String {
    format!("{source}.basis")
}

/// The PNG and JPEG textures one glTF document names by URI (what
/// [`prepare`] encodes), with how its materials use each: `(the URI as
/// written, its path relative to the glTF's folder, use)`.
pub fn uses_of(scene: &serde_json::Value) -> Vec<(String, String, Use)> {
    image_uses(scene)
        .into_iter()
        .filter(|(_, relative, _)| {
            let lower = relative.to_ascii_lowercase();
            lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg")
        })
        .collect()
}

/// Every image one glTF document names by URI (a prepared `.basis` or
/// `.ktx2` among them), with how its materials use each, as [`uses_of`].
pub fn image_uses(scene: &serde_json::Value) -> Vec<(String, String, Use)> {
    let list = |key: &str| scene[key].as_array().cloned().unwrap_or_default();
    let images = list("images");
    let textures = list("textures");
    let image_of = |texture: &serde_json::Value| -> Option<usize> {
        let index = texture["index"].as_u64()? as usize;
        textures.get(index)?["source"].as_u64().map(|i| i as usize).filter(|i| *i < images.len())
    };
    let mut uses = vec![Use::default(); images.len()];
    for material in list("materials") {
        let pbr = &material["pbrMetallicRoughness"];
        let cutoff = (material["alphaMode"].as_str() == Some("MASK"))
            .then(|| material["alphaCutoff"].as_f64().unwrap_or(0.5) as f32);
        if let Some(image) = image_of(&pbr["baseColorTexture"]) {
            uses[image].merge(Use { colour: true, normal: false, cutoff });
        }
        if let Some(image) = image_of(&material["emissiveTexture"]) {
            uses[image].merge(Use { colour: true, ..Use::default() });
        }
        if let Some(image) = image_of(&material["normalTexture"]) {
            uses[image].merge(Use { normal: true, ..Use::default() });
        }
        for slot in [&pbr["metallicRoughnessTexture"], &material["occlusionTexture"]] {
            if let Some(image) = image_of(slot) {
                uses[image].merge(Use::default());
            }
        }
    }
    let mut found = Vec::new();
    for (index, image) in images.iter().enumerate() {
        // An image in a buffer view or a data URI is part of another file.
        let Some(uri) = image["uri"].as_str().filter(|uri| !uri.starts_with("data:")) else {
            continue;
        };
        let mut relative = crate::optimize::percent_decode(uri);
        while let Some(rest) = relative.strip_prefix("./") {
            relative = rest.to_string();
        }
        let lower = relative.to_ascii_lowercase();
        let image = [".png", ".jpg", ".jpeg", ".basis", ".ktx2"]
            .iter()
            .any(|extension| lower.ends_with(extension));
        if !crate::safe_relative(&relative) || !image {
            continue;
        }
        found.push((uri.to_string(), relative, uses[index]));
    }
    found
}

/// `top` (RGBA, 8 bits a channel, `width` by `height`) as a UASTC Basis
/// Universal file with every mip level, encoded as `usage` says. `top` is
/// taken, and it and its levels are let go once the encoder has its own copy,
/// so a texture is held once while it encodes, not three times.
pub fn encode(top: Vec<u8>, width: u32, height: u32, usage: Use) -> Result<Vec<u8>, String> {
    let srgb = usage.colour && !usage.normal;
    let (levels, count) = match usage.cutoff.filter(|_| srgb) {
        Some(cutoff) => brt_texels::levels_keeping_coverage(&top, width, height, srgb, cutoff),
        None => brt_texels::levels(&top, width, height, srgb),
    };
    // The levels start with the top level itself.
    drop(top);
    let mut params = CompressorParams::new();
    params.set_basis_format(BasisTextureFormat::UASTC4x4);
    params.set_uastc_quality_level(basis_universal::UASTC_QUALITY_DEFAULT);
    if usage.normal {
        params.tune_for_normal_maps();
    } else {
        params.set_color_space(if srgb { ColorSpace::Srgb } else { ColorSpace::Linear });
    }
    params.set_generate_mipmaps(false);
    params.set_print_status_to_stdout(false);
    params.source_image_mut(0).init(&levels[..(width * height * 4) as usize], width, height, 4);
    // The levels below the top, as the engine's loader makes them.
    let (mut wide, mut high, mut at) = (width, height, (width * height * 4) as usize);
    for level in 1..count {
        wide = (wide / 2).max(1);
        high = (high / 2).max(1);
        let size = (wide * high * 4) as usize;
        params
            .source_mipmap_image_mut(0, level - 1)
            .init(&levels[at..at + size], wide, high, 4);
        at += size;
    }
    // The encoder copied every level in `init`.
    drop(levels);
    let mut compressor = Compressor::new(1);
    // SAFETY: the parameters are set through the crate's own setters, and the
    // source images through `init` with the slices' own sizes.
    unsafe {
        if !compressor.init(&params) {
            return Err("the Basis Universal encoder refused its parameters".into());
        }
        compressor
            .process()
            .map_err(|error| format!("the Basis Universal encoder failed: {error:?}"))?;
    }
    Ok(compressor.basis_file().to_vec())
}

/// What the encoder is asked for: part of each prepared texture's stamp, so a
/// change here encodes every texture again.
const ENCODING: &str = "uastc-default-own-levels-1";

/// What the last preparation of a pack wrote: each prepared texture's stamp
/// (what it was made from and how), and the source files' hashes. Kept beside
/// the prepared copy, not in it, so it is not published.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Stamps {
    encoded: BTreeMap<String, String>,
    sources: crate::sealed::HashCache,
}

/// Writes `pack_dir` into `out_dir` with every texture its glTF files name by
/// URI as a `.basis` file next to the source, and the glTF files pointing at
/// it. A source texture nothing else names (the manifest does not) is left out
/// of the copy. What is already in `out_dir` from the last time is kept where
/// it is still right: a texture is encoded again only when its source or how
/// it is used changed (`stamps` names the file that remembers), a file is
/// copied only when it changed, and what the pack no longer has is removed.
/// `threads` textures are encoded at once. `report` is called with how many
/// textures are done, of how many.
pub fn prepare(
    pack_dir: &Path,
    out_dir: &Path,
    stamps_path: &Path,
    threads: usize,
    report: &(dyn Fn(u64, u64) + Sync),
) -> Result<Prepared, String> {
    let manifest_text = std::fs::read_to_string(pack_dir.join(crate::MANIFEST))
        .map_err(|error| format!("{}: {error}", pack_dir.display()))?;
    let files = crate::sealed::files_of(pack_dir)?;
    let mut stamps: Stamps = std::fs::read(stamps_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();

    // Every texture, once, with every use any glTF makes of it.
    let mut textures: BTreeMap<PathBuf, Use> = BTreeMap::new();
    let mut documents = Vec::new();
    for gltf in files.iter().filter(|file| file.to_ascii_lowercase().ends_with(".gltf")) {
        let path = pack_dir.join(gltf);
        let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let scene: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        let folder = Path::new(gltf.as_str()).parent().unwrap_or(Path::new("")).to_path_buf();
        for (_, relative, usage) in uses_of(&scene) {
            textures.entry(folder.join(relative)).or_default().merge(usage);
        }
        documents.push((gltf.to_string(), scene));
    }

    let mut wanted: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let named_elsewhere = |texture: &Path| {
        let name = texture.to_string_lossy().replace('\\', "/");
        manifest_text.contains(&name)
    };
    let create_parent = |target: &Path| -> Result<(), String> {
        match target.parent() {
            Some(parent) => std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display())),
            None => Ok(()),
        }
    };
    let gltf_names: Vec<&String> = documents.iter().map(|(name, _)| name).collect();
    for file in &files {
        let relative = PathBuf::from(file);
        if textures.contains_key(&relative) && !named_elsewhere(&relative) {
            continue;
        }
        wanted.insert(file.clone());
        if gltf_names.contains(&file) {
            continue; // written below, pointing at the prepared textures
        }
        let (source, target) = (pack_dir.join(file), out_dir.join(file));
        let same = match (std::fs::metadata(&source), std::fs::metadata(&target)) {
            (Ok(from), Ok(to)) => {
                from.len() == to.len()
                    && matches!((from.modified(), to.modified()), (Ok(a), Ok(b)) if b >= a)
            }
            _ => false,
        };
        if !same {
            create_parent(&target)?;
            std::fs::copy(&source, &target).map_err(|error| format!("{}: {error}", source.display()))?;
        }
    }

    // The manifest, which the pack's file list leaves out (it is sealed apart).
    let manifest_target = out_dir.join(crate::MANIFEST);
    if std::fs::read_to_string(&manifest_target).ok().as_deref() != Some(manifest_text.as_str()) {
        create_parent(&manifest_target)?;
        std::fs::write(&manifest_target, &manifest_text)
            .map_err(|error| format!("{}: {error}", manifest_target.display()))?;
    }

    // The textures to encode: the ones whose stamp is not what they would get now.
    let mut work = Vec::new();
    let mut summary = Prepared { textures: textures.len(), ..Prepared::default() };
    for (relative, usage) in &textures {
        let name = prepared_name(&relative.to_string_lossy()).replace('\\', "/");
        wanted.insert(name.clone());
        let sha = stamps.sources.sha256(&pack_dir.join(relative))?;
        let stamp = format!("{ENCODING}|{usage:?}|{sha}");
        if stamps.encoded.get(&name) == Some(&stamp) && out_dir.join(&name).is_file() {
            summary.kept += 1;
            continue;
        }
        work.push((relative.clone(), *usage, name, stamp));
    }

    let total = work.len() as u64;
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some((relative, usage, name, stamp)) = work.get(index) else {
                    break;
                };
                let source = pack_dir.join(relative);
                let result = (|| -> Result<(u64, u64), String> {
                    let bytes = std::fs::read(&source).map_err(|error| error.to_string())?;
                    let before = bytes.len() as u64;
                    let decoded = image::load_from_memory(&bytes).map_err(|error| error.to_string())?;
                    drop(bytes);
                    let image = decoded.into_rgba8();
                    let (width, height) = image.dimensions();
                    let encoded = encode(image.into_raw(), width, height, *usage)?;
                    let target = out_dir.join(name);
                    create_parent(&target)?;
                    std::fs::write(&target, &encoded).map_err(|error| error.to_string())?;
                    Ok((before, encoded.len() as u64))
                })();
                match result {
                    Ok((before, after)) => results.lock().unwrap().push((name.clone(), stamp.clone(), before, after)),
                    Err(error) => failures.lock().unwrap().push(format!("{}: {error}", source.display())),
                }
                let finished = done.fetch_add(1, Ordering::Relaxed) as u64 + 1;
                report(finished, total);
            });
        }
    });
    for (name, stamp, before, after) in results.into_inner().unwrap() {
        stamps.encoded.insert(name, stamp);
        summary.encoded += 1;
        summary.bytes_before += before;
        summary.bytes_after += after;
    }
    // What was done is remembered even when something failed.
    if let Some(parent) = stamps_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    stamps.encoded.retain(|name, _| wanted.contains(name));
    let bytes = serde_json::to_vec(&stamps).map_err(|error| error.to_string())?;
    std::fs::write(stamps_path, bytes).map_err(|error| format!("{}: {error}", stamps_path.display()))?;
    let failures = failures.into_inner().unwrap();
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }

    // The glTF files, pointing at what was written.
    for (gltf, mut scene) in documents {
        if let Some(images) = scene["images"].as_array_mut() {
            for image in images {
                let Some(uri) = image["uri"].as_str().map(str::to_string) else {
                    continue;
                };
                let lower = uri.to_ascii_lowercase();
                if uri.starts_with("data:")
                    || !(lower.ends_with(".png") || lower.ends_with(".jpg") || lower.ends_with(".jpeg"))
                {
                    continue;
                }
                image["uri"] = serde_json::Value::String(prepared_name(&uri));
                if let Some(object) = image.as_object_mut() {
                    object.remove("mimeType");
                }
            }
        }
        let target = out_dir.join(&gltf);
        let text = serde_json::to_string(&scene).map_err(|error| error.to_string())?;
        if std::fs::read_to_string(&target).ok().as_deref() != Some(text.as_str()) {
            create_parent(&target)?;
            std::fs::write(&target, text).map_err(|error| format!("{}: {error}", target.display()))?;
        }
    }

    // What the pack no longer has.
    if out_dir.is_dir() {
        for file in crate::sealed::files_of(out_dir)? {
            if !wanted.contains(&file) {
                let stale = out_dir.join(&file);
                std::fs::remove_file(&stale).map_err(|error| format!("{}: {error}", stale.display()))?;
            }
        }
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_texture_is_used_as_its_materials_say() {
        let scene = serde_json::json!({
            "images": [
                {"uri": "textures/leaf.png"},
                {"uri": "textures/leaf_n.png"},
                {"uri": "textures/orm.jpg"},
                {"uri": "data:image/png;base64,AAAA"},
                {"uri": "textures/stone%20wall.png"}
            ],
            "textures": [{"source": 0}, {"source": 1}, {"source": 2}, {"source": 3}, {"source": 4}],
            "materials": [
                {
                    "alphaMode": "MASK",
                    "alphaCutoff": 0.4,
                    "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 2}},
                    "normalTexture": {"index": 1}
                },
                {"pbrMetallicRoughness": {"baseColorTexture": {"index": 4}}, "occlusionTexture": {"index": 2}}
            ]
        });
        let uses = uses_of(&scene);
        // The data URI is part of the glTF, not a file of its own.
        assert_eq!(uses.len(), 4);
        let of = |relative: &str| uses.iter().find(|(_, r, _)| r == relative).map(|(_, _, u)| *u).unwrap();
        assert_eq!(of("textures/leaf.png"), Use { colour: true, normal: false, cutoff: Some(0.4) });
        assert_eq!(of("textures/leaf_n.png"), Use { colour: false, normal: true, cutoff: None });
        assert_eq!(of("textures/orm.jpg"), Use::default());
        assert_eq!(of("textures/stone wall.png"), Use { colour: true, normal: false, cutoff: None });
    }

    #[test]
    fn a_prepared_texture_is_written_next_to_its_source() {
        assert_eq!(prepared_name("textures/a.png"), "textures/a.png.basis");
        assert_ne!(prepared_name("a.png"), prepared_name("a.jpg"));
    }

    #[test]
    fn a_texture_encodes_to_a_basis_file_with_its_levels() {
        // 8 by 8, a chequer with alpha: four levels.
        let top: Vec<u8> = (0..64u32)
            .flat_map(|i| if (i % 8 + i / 8) % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 128] })
            .collect();
        let file = encode(top, 8, 8, Use { colour: true, normal: false, cutoff: Some(0.5) }).unwrap();
        // A Basis Universal file begins with its signature, "sB".
        assert_eq!(&file[..2], b"sB");
        let transcoder = basis_universal::Transcoder::new();
        assert_eq!(transcoder.image_count(&file), 1);
        assert_eq!(transcoder.image_level_count(&file, 0), 4);
    }

    #[test]
    fn a_pack_is_prepared_again_only_where_it_changed() {
        let root = std::env::temp_dir().join(format!("brt-prepare-{}", std::process::id()));
        let (pack, out) = (root.join("pack"), root.join("out"));
        let stamps = root.join("out.prepare.json");
        std::fs::create_dir_all(pack.join("textures")).unwrap();
        std::fs::write(pack.join(crate::MANIFEST), "id = \"t\"\n").unwrap();
        let write_png = |shade: u8| {
            image::RgbaImage::from_pixel(8, 8, image::Rgba([shade, 0, 0, 255]))
                .save(pack.join("textures/a.png"))
                .unwrap()
        };
        write_png(10);
        std::fs::write(pack.join("textures/unused.png"), b"kept as it is").unwrap();
        let scene = serde_json::json!({
            "images": [{"uri": "textures/a.png", "mimeType": "image/png"}],
            "textures": [{"source": 0}],
            "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}]
        });
        std::fs::write(pack.join("scene.gltf"), scene.to_string()).unwrap();
        let quiet = |_: u64, _: u64| {};

        let first = prepare(&pack, &out, &stamps, 2, &quiet).unwrap();
        assert_eq!((first.textures, first.encoded, first.kept), (1, 1, 0));
        assert!(out.join("textures/a.png.basis").is_file());
        // The source texture the scene alone names is not in the copy; any other file is.
        assert!(!out.join("textures/a.png").exists());
        assert!(out.join("textures/unused.png").is_file());
        let gltf: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(out.join("scene.gltf")).unwrap()).unwrap();
        assert_eq!(gltf["images"][0]["uri"], "textures/a.png.basis");
        assert!(gltf["images"][0].get("mimeType").is_none());

        let again = prepare(&pack, &out, &stamps, 2, &quiet).unwrap();
        assert_eq!((again.encoded, again.kept), (0, 1));

        std::thread::sleep(std::time::Duration::from_millis(20));
        write_png(200);
        let changed = prepare(&pack, &out, &stamps, 2, &quiet).unwrap();
        assert_eq!((changed.encoded, changed.kept), (1, 0));
        let _ = std::fs::remove_dir_all(&root);
    }
}
