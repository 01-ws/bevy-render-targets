//! A scene's textures as they load: their mip levels, a largest size, and
//! as few channels as their material reads.
//!
//! Bevy reads a glTF's PNG and JPEG textures as one level of four 8-bit
//! channels at the size they were authored, and a scene's textures are most
//! of the GPU memory it takes (docs/gpu-memory.md). Here each is made, while
//! it loads and before it reaches the GPU:
//!
//! - **with every mip level** ([`crate::mips`]): a texture of one level
//!   shimmers from afar. Made while loading, on the loading threads, the
//!   levels are always there when the GPU first gets the texture; given
//!   afterwards they came too late for a texture the render world had already
//!   taken (and whose texels it no longer kept), which then stayed one level;
//! - **no larger than [`TextureLimit`]**: the top levels over it are left
//!   out, so a smaller GPU holds a scene with textures it can afford. Its
//!   full size shows only within a few metres of a surface;
//! - **with the channels its material reads**: a normal map's two (Bevy
//!   rebuilds the third, `TWO_COMPONENT_NORMAL_MAP`), an occlusion map's one.
//!
//! What a texture is to its material comes from the glTF itself, before its
//! textures are asked for ([`TextureRoles`], filled by a glTF extension
//! handler): never from its name. A texture any other slot reads, or two
//! materials read differently, keeps its four channels.
//!
//! Only a texture loaded for the GPU alone (`RenderAssetUsages::RENDER_WORLD`,
//! as the demo loads a scene's) is changed; any other image loads as Bevy
//! loads it.

use std::sync::{
    Arc, RwLock,
    atomic::{AtomicU32, Ordering},
};

use bevy::{
    asset::{AssetLoader, AssetPath, LoadContext, RenderAssetUsages, io::Reader},
    gltf::{
        GltfLoaderSettings,
        extensions::{ErasedGltfExtensionHandler, GltfExtensionHandler},
        gltf,
    },
    image::{
        CompressedImageFormats, ImageFilterMode, ImageLoader, ImageLoaderError,
        ImageLoaderSettings, ImageSampler,
    },
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{TextureDimension, TextureFormat},
};

use crate::mips::{levels, levels_keeping_coverage};

/// The largest side a scene's texture is given; none by default. Set it
/// before a scene loads: a texture already loaded keeps the size it has.
///
/// A texture can be given a limit of its own ([`Self::set_for`], what
/// texture streaming does), which then takes the place of the one for all.
#[derive(Resource, Clone, Default)]
pub struct TextureLimit {
    all: Arc<AtomicU32>,
    each: Arc<RwLock<HashMap<AssetPath<'static>, u32>>>,
}

impl TextureLimit {
    /// The limit for every texture without one of its own.
    pub fn get(&self) -> Option<u32> {
        match self.all.load(Ordering::Relaxed) {
            0 => None,
            side => Some(side),
        }
    }

    pub fn set(&self, side: Option<u32>) {
        self.all.store(side.unwrap_or(0), Ordering::Relaxed);
    }

    /// The limit the texture at `path` loads under: its own, or the one for
    /// all.
    pub fn for_path(&self, path: &AssetPath<'static>) -> Option<u32> {
        let each = self.each.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        match each.get(path) {
            Some(0) => None,
            Some(side) => Some(*side),
            None => self.get(),
        }
    }

    /// Gives the texture at `path` a limit of its own (`None`: as authored).
    pub fn set_for(&self, path: AssetPath<'static>, side: Option<u32>) {
        let mut each = self.each.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        each.insert(path, side.unwrap_or(0));
    }

    /// Takes every texture's own limit away.
    pub fn clear_each(&self) {
        let mut each = self.each.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        each.clear();
    }
}

/// What a texture is to the materials that read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextureRole {
    /// A normal map and nothing else: two channels.
    Normal,
    /// An occlusion map and nothing else: one channel.
    Occlusion,
    /// The base colour of a cut-out (alpha mask) and nothing else: levels
    /// that keep as much of it over `cutoff` as the top level has.
    Cutout { cutoff: f32 },
    /// A picture shown on screen no larger than `largest` texels across
    /// (a menu's card): the levels over that are left out.
    Shown { largest: u32 },
    /// Anything else: four channels, plain levels.
    Other,
}

/// Each texture file's role, by its asset path, as the glTF files that read
/// it say. Filled as a glTF starts loading, read as its textures load.
#[derive(Resource, Clone, Default)]
pub struct TextureRoles(Arc<RwLock<HashMap<AssetPath<'static>, TextureRole>>>);

impl TextureRoles {
    pub fn get(&self, path: &AssetPath<'static>) -> Option<TextureRole> {
        let roles = self.0.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        roles.get(path).copied()
    }

    /// The picture at `path` is shown no larger than `largest` texels
    /// across ([`TextureRole::Shown`]). Say so before loading it; load it for
    /// the GPU alone (`RenderAssetUsages::RENDER_WORLD`).
    pub fn show(&self, path: impl Into<AssetPath<'static>>, largest: u32) {
        let mut roles = self.0.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        roles.insert(path.into(), TextureRole::Shown { largest });
    }

    /// `role` for `path`; a file that already has another becomes
    /// [`TextureRole::Other`].
    fn note(&self, path: AssetPath<'static>, role: TextureRole) {
        let mut roles = self.0.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        roles
            .entry(path)
            .and_modify(|had| {
                if *had != role {
                    *had = TextureRole::Other;
                }
            })
            .or_insert(role);
    }
}

/// The glTF extension handler that reads the roles off a glTF's materials.
#[derive(Clone)]
pub(crate) struct ReadRoles(pub TextureRoles);

impl GltfExtensionHandler for ReadRoles {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::new(self.clone())
    }

    fn on_root(
        &mut self,
        load_context: &mut LoadContext<'_>,
        gltf: &gltf::Gltf,
        _settings: &GltfLoaderSettings,
    ) {
        let file = load_context.path().clone();
        for (image, role) in roles_of(gltf) {
            let Some(gltf_image) = gltf.images().nth(image) else {
                continue;
            };
            let gltf::image::Source::Uri { uri, .. } = gltf_image.source() else {
                continue;
            };
            if uri.starts_with("data:") {
                continue;
            }
            if let Ok(path) = file.resolve_embed_str(&percent_decoded(uri)) {
                self.0.note(path, role);
            }
        }
    }
}

/// Each image of `gltf` that a material reads, and its role there.
fn roles_of(gltf: &gltf::Gltf) -> HashMap<usize, TextureRole> {
    let mut uses: HashMap<usize, Vec<TextureRole>> = HashMap::default();
    let mut add = |texture: gltf::Texture<'_>, role: TextureRole| {
        uses.entry(texture.source().index()).or_default().push(role);
    };
    for material in gltf.materials() {
        let pbr = material.pbr_metallic_roughness();
        if let Some(info) = pbr.base_color_texture() {
            let role = match material.alpha_mode() {
                gltf::material::AlphaMode::Mask => TextureRole::Cutout {
                    cutoff: material.alpha_cutoff().unwrap_or(0.5),
                },
                _ => TextureRole::Other,
            };
            add(info.texture(), role);
        }
        if let Some(info) = pbr.metallic_roughness_texture() {
            add(info.texture(), TextureRole::Other);
        }
        if let Some(info) = material.emissive_texture() {
            add(info.texture(), TextureRole::Other);
        }
        if let Some(normal) = material.normal_texture() {
            add(normal.texture(), TextureRole::Normal);
        }
        if let Some(occlusion) = material.occlusion_texture() {
            add(occlusion.texture(), TextureRole::Occlusion);
        }
        if let Some(info) = material
            .transmission()
            .and_then(|transmission| transmission.transmission_texture())
        {
            add(info.texture(), TextureRole::Other);
        }
        if let Some(info) = material.volume().and_then(|volume| volume.thickness_texture()) {
            add(info.texture(), TextureRole::Other);
        }
        if let Some(specular) = material.specular() {
            for info in [specular.specular_texture(), specular.specular_color_texture()]
                .into_iter()
                .flatten()
            {
                add(info.texture(), TextureRole::Other);
            }
        }
        // Any other extension's textures (clearcoat, anisotropy, ...): a
        // texture there is read as Bevy's handlers read it, all four channels.
        if let Some(extensions) = material.extensions() {
            for value in extensions.values() {
                for texture in texture_indices(value) {
                    if let Some(texture) = gltf.textures().nth(texture) {
                        add(texture, TextureRole::Other);
                    }
                }
            }
        }
    }
    uses.into_iter()
        .map(|(image, roles)| {
            let first = roles[0];
            let role = if roles.iter().all(|role| *role == first) {
                first
            } else {
                TextureRole::Other
            };
            (image, role)
        })
        .collect()
}

/// The texture indices in an extension's JSON: every `{"index": n}` under a
/// key that names a texture (`clearcoatTexture`, `anisotropyTexture`, ...).
fn texture_indices(value: &gltf::json::Value) -> Vec<usize> {
    let mut found = Vec::new();
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        if let Some(object) = value.as_object() {
            for (key, inner) in object {
                if key.ends_with("Texture") {
                    if let Some(index) = inner.get("index").and_then(|index| index.as_u64()) {
                        found.push(index as usize);
                    }
                }
                stack.push(inner);
            }
        } else if let Some(array) = value.as_array() {
            stack.extend(array);
        }
    }
    found
}

/// A URI's `%xx` escapes decoded, as Bevy's glTF loader decodes it.
fn percent_decoded(uri: &str) -> String {
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).ok();
            if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(byte);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| uri.to_owned())
}

/// Bevy's image loader, and then the levels, the limit and the channels
/// for a texture loaded for the GPU alone.
#[derive(Clone, TypePath)]
pub(crate) struct SceneTextureLoader {
    pub inner: ImageLoader,
    pub roles: TextureRoles,
    pub limit: TextureLimit,
}

impl SceneTextureLoader {
    pub(crate) fn new(
        roles: TextureRoles,
        limit: TextureLimit,
        compressed: CompressedImageFormats,
    ) -> Self {
        Self {
            // The GPU's compressed formats: what a prepared texture is turned
            // into as it loads (a PNG or a JPEG is never compressed).
            inner: ImageLoader::new(compressed),
            roles,
            limit,
        }
    }
}

impl AssetLoader for SceneTextureLoader {
    type Asset = Image;
    type Settings = ImageLoaderSettings;
    type Error = ImageLoaderError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        settings: &ImageLoaderSettings,
        load_context: &mut LoadContext<'_>,
    ) -> Result<Image, Self::Error> {
        let mut image = self.inner.load(reader, settings, load_context).await?;
        if settings.asset_usage == RenderAssetUsages::RENDER_WORLD {
            let role = self
                .roles
                .get(load_context.path())
                .unwrap_or(TextureRole::Other);
            let own = self.limit.for_path(load_context.path());
            if image.texture_descriptor.mip_level_count > 1 {
                // A prepared texture (`brt-pack prepare`) comes with its levels and its
                // channels: only the ones over the limit are left out.
                let limit = match role {
                    TextureRole::Shown { largest } => {
                        Some(own.map_or(largest, |limit| limit.min(largest)))
                    }
                    _ => own,
                };
                drop_levels_over(&mut image, limit);
            } else {
                prepare(&mut image, role, own);
            }
        }
        Ok(image)
    }

    fn extensions(&self) -> &[&str] {
        &["png", "jpg", "jpeg", "basis", "ktx2"]
    }
}

/// `image` (one level of four 8-bit channels, as Bevy reads a PNG or a
/// JPEG) with every level, none of them larger than `limit`, and the
/// channels its `role` needs. Says whether it changed it; an image of
/// another shape is left as it is.
pub fn prepare(image: &mut Image, role: TextureRole, limit: Option<u32>) -> bool {
    let descriptor = &image.texture_descriptor;
    let srgb = match descriptor.format {
        TextureFormat::Rgba8UnormSrgb => true,
        TextureFormat::Rgba8Unorm => false,
        _ => return false,
    };
    if descriptor.mip_level_count != 1
        || descriptor.size.depth_or_array_layers != 1
        || descriptor.dimension != TextureDimension::D2
    {
        return false;
    }
    let Some(top) = image.data.as_ref() else {
        return false;
    };
    let (width, height) = (descriptor.size.width, descriptor.size.height);
    let (data, count) = match role {
        TextureRole::Cutout { cutoff } => levels_keeping_coverage(top, width, height, srgb, cutoff),
        _ => levels(top, width, height, srgb),
    };

    // The levels over the limit are left out.
    let limit = match role {
        TextureRole::Shown { largest } => Some(limit.map_or(largest, |limit| limit.min(largest))),
        _ => limit,
    };
    let mut skip = 0;
    let mut offset = 0usize;
    let (mut w, mut h) = (width, height);
    if let Some(limit) = limit {
        while w.max(h) > limit && skip + 1 < count {
            offset += w as usize * h as usize * 4;
            w = (w / 2).max(1);
            h = (h / 2).max(1);
            skip += 1;
        }
    }
    let kept = &data[offset..];
    let (data, format) = match (role, srgb) {
        (TextureRole::Normal, false) => (channels(kept, 2), TextureFormat::Rg8Unorm),
        (TextureRole::Occlusion, false) => (channels(kept, 1), TextureFormat::R8Unorm),
        _ => (kept.to_vec(), descriptor.format),
    };

    image.data = Some(data);
    let descriptor = &mut image.texture_descriptor;
    descriptor.size.width = w;
    descriptor.size.height = h;
    descriptor.mip_level_count = count - skip;
    descriptor.format = format;
    image.sampler = reading_levels(&image.sampler);
    true
}

/// The levels of `image` (a texture with its levels, of one layer, in any
/// format) larger than `limit` on their longer side, left out. Says whether it
/// left any out.
pub fn drop_levels_over(image: &mut Image, limit: Option<u32>) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    let descriptor = &image.texture_descriptor;
    if descriptor.size.depth_or_array_layers != 1 || descriptor.dimension != TextureDimension::D2 {
        return false;
    }
    let format = descriptor.format;
    let (block_width, block_height) = format.block_dimensions();
    let Some(block_bytes) = format.block_copy_size(None) else {
        return false;
    };
    let level_bytes = |w: u32, h: u32| {
        w.div_ceil(block_width) as usize * h.div_ceil(block_height) as usize * block_bytes as usize
    };
    let (mut w, mut h) = (descriptor.size.width, descriptor.size.height);
    let count = descriptor.mip_level_count;
    let (mut skip, mut offset) = (0, 0usize);
    // A compressed texture's top level is a whole number of blocks.
    let whole = |w: u32, h: u32| w.is_multiple_of(block_width) && h.is_multiple_of(block_height);
    while w.max(h) > limit && skip + 1 < count && whole((w / 2).max(1), (h / 2).max(1)) {
        offset += level_bytes(w, h);
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        skip += 1;
    }
    let Some(data) = image.data.as_mut() else {
        return false;
    };
    if skip == 0 || offset > data.len() {
        return false;
    }
    data.drain(..offset);
    let descriptor = &mut image.texture_descriptor;
    descriptor.size.width = w;
    descriptor.size.height = h;
    descriptor.mip_level_count = count - skip;
    true
}

/// The first `keep` channels of each four-channel texel.
fn channels(data: &[u8], keep: usize) -> Vec<u8> {
    data.chunks_exact(4)
        .flat_map(|texel| texel[..keep].iter().copied())
        .collect()
}

/// `sampler` blending between the levels, as it was otherwise: its own
/// addressing, filters and anisotropy (a glTF's sampler takes the app's
/// default anisotropy). The app's default sampler is left to the app, whose
/// default reads levels (`ImageSamplerDescriptor::linear`).
fn reading_levels(sampler: &ImageSampler) -> ImageSampler {
    match sampler {
        ImageSampler::Descriptor(descriptor) => {
            let mut descriptor = descriptor.clone();
            descriptor.mipmap_filter = ImageFilterMode::Linear;
            ImageSampler::Descriptor(descriptor)
        }
        ImageSampler::Default => ImageSampler::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::Extent3d;

    fn image(side: u32, format: TextureFormat) -> Image {
        let data = (0..side * side)
            .flat_map(|index| [(index % 256) as u8, 128, 255, 200])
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
            RenderAssetUsages::RENDER_WORLD,
        )
    }

    #[test]
    fn a_prepared_texture_keeps_its_levels_under_the_limit() {
        // BC7, 16 by 16 with its five levels: 16 + 4 + 1 + 1 + 1 blocks of 16 bytes.
        let mut image = Image::new(
            Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
            TextureDimension::D2,
            (0..23u32 * 16).map(|byte| (byte / 16) as u8).collect(),
            TextureFormat::Bc7RgbaUnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor.mip_level_count = 5;
        assert!(drop_levels_over(&mut image, Some(4)));
        // 16 and 8 left out; 4 is the top, a whole block.
        assert_eq!(image.texture_descriptor.size.width, 4);
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
        assert_eq!(image.data.as_ref().unwrap().len(), 3 * 16);
        // The first block left is the 4 by 4 level's.
        assert_eq!(image.data.as_ref().unwrap()[0], 20);
        // Nothing over a limit of 4: nothing more to leave out, and never past a whole block.
        assert!(!drop_levels_over(&mut image, Some(2)));
        assert!(!drop_levels_over(&mut image, None));
    }

    #[test]
    fn a_texture_gets_every_level() {
        let mut colour = image(64, TextureFormat::Rgba8UnormSrgb);
        assert!(prepare(&mut colour, TextureRole::Other, None));
        assert_eq!(colour.texture_descriptor.mip_level_count, 7);
        assert_eq!(colour.texture_descriptor.size.width, 64);
        // 64² down to 1²: (4^7 − 1) / 3 texels, four bytes each.
        assert_eq!(colour.data.as_ref().unwrap().len(), 4 * ((1 << 14) - 1) / 3);
    }

    #[test]
    fn a_limit_leaves_out_the_levels_over_it() {
        let mut colour = image(64, TextureFormat::Rgba8UnormSrgb);
        prepare(&mut colour, TextureRole::Other, Some(16));
        let descriptor = &colour.texture_descriptor;
        assert_eq!((descriptor.size.width, descriptor.size.height), (16, 16));
        assert_eq!(descriptor.mip_level_count, 5);
        // 16² + 8² + 4² + 2² + 1², four bytes each.
        assert_eq!(colour.data.as_ref().unwrap().len(), 4 * (256 + 64 + 16 + 4 + 1));
    }

    #[test]
    fn a_normal_map_keeps_two_channels_and_occlusion_one() {
        let mut normal = image(8, TextureFormat::Rgba8Unorm);
        prepare(&mut normal, TextureRole::Normal, None);
        assert_eq!(normal.texture_descriptor.format, TextureFormat::Rg8Unorm);
        assert_eq!(normal.data.as_ref().unwrap().len(), 2 * (64 + 16 + 4 + 1));
        assert_eq!(&normal.data.as_ref().unwrap()[..4], &[0, 128, 1, 128]);

        let mut occlusion = image(8, TextureFormat::Rgba8Unorm);
        prepare(&mut occlusion, TextureRole::Occlusion, None);
        assert_eq!(occlusion.texture_descriptor.format, TextureFormat::R8Unorm);
        assert_eq!(occlusion.data.as_ref().unwrap().len(), 64 + 16 + 4 + 1);
    }

    #[test]
    fn a_colour_texture_is_never_cut_to_fewer_channels() {
        // An sRGB texture a glTF calls a normal map is not one: four channels.
        let mut colour = image(8, TextureFormat::Rgba8UnormSrgb);
        prepare(&mut colour, TextureRole::Normal, None);
        assert_eq!(colour.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
    }

    #[test]
    fn a_texture_with_levels_already_is_left_as_it_is() {
        let mut done = image(8, TextureFormat::Rgba8Unorm);
        prepare(&mut done, TextureRole::Other, None);
        let before = done.data.clone();
        assert!(!prepare(&mut done, TextureRole::Normal, Some(2)));
        assert_eq!(done.data, before);
    }

    #[test]
    fn roles_come_from_the_materials_and_a_shared_texture_keeps_its_channels() {
        let json = r#"{
            "asset": {"version": "2.0"},
            "images": [{"uri": "n.png"}, {"uri": "o.png"}, {"uri": "leaf.png"}, {"uri": "both.png"}, {"uri": "cc.png"}],
            "textures": [{"source": 0}, {"source": 1}, {"source": 2}, {"source": 3}, {"source": 4}],
            "materials": [
                {"normalTexture": {"index": 0}, "occlusionTexture": {"index": 1},
                 "pbrMetallicRoughness": {"metallicRoughnessTexture": {"index": 3}}},
                {"alphaMode": "MASK", "alphaCutoff": 0.3,
                 "pbrMetallicRoughness": {"baseColorTexture": {"index": 2}},
                 "normalTexture": {"index": 3}},
                {"normalTexture": {"index": 4},
                 "extensions": {"KHR_materials_clearcoat": {"clearcoatNormalTexture": {"index": 4}}}}
            ]
        }"#;
        let gltf = gltf::Gltf::from_slice(json.as_bytes()).unwrap();
        let roles = roles_of(&gltf);
        assert_eq!(roles[&0], TextureRole::Normal);
        assert_eq!(roles[&1], TextureRole::Occlusion);
        assert_eq!(roles[&2], TextureRole::Cutout { cutoff: 0.3 });
        // Roughness in one material, a normal map in another.
        assert_eq!(roles[&3], TextureRole::Other);
        // Also read by an extension.
        assert_eq!(roles[&4], TextureRole::Other);
    }

    #[test]
    fn escapes_in_a_uri_are_decoded() {
        assert_eq!(percent_decoded("T_Rock%20Wall_N.png"), "T_Rock Wall_N.png");
        assert_eq!(percent_decoded("plain.png"), "plain.png");
        assert_eq!(percent_decoded("bad%2"), "bad%2");
    }
}
