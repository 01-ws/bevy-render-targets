//! Plants for Bevy, grown in code.
//!
//! A [`Species`] is a kind of plant: its form (a conifer, a broadleaved
//! tree, a tuft of grass), its size, and the textures of its bark and its
//! leaves. When its textures have loaded it is grown ([`Grown`]): a few
//! variants, each with its meshes at [`LEVELS`](build::LEVELS) levels of
//! detail, and the materials they are drawn with.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_vegetation::{Form, Shape, Species, SpeciesTextures, VegetationPlugin};
//!
//! fn plant_a_spruce(mut commands: Commands, assets: Res<AssetServer>) {
//!     commands.spawn(Species {
//!         shape: Shape { form: Form::Conifer, height: 22.0, ..default() },
//!         bark: Some(SpeciesTextures::load(&assets, "textures/spruce_bark", false)),
//!         foliage: SpeciesTextures::load(&assets, "textures/needles", true),
//!         ..default()
//!     });
//! }
//! ```
//!
//! - **Trees** ([`tree`]): a conifer's whorls of branches with sprigs of
//!   needles; a broadleaved tree's branches grown through its crown, with
//!   twigs of leaves ([`cluster`] draws the twigs from single leaves).
//! - **Grass** ([`grass`]): tufts of blades.
//! - **Leaves from an atlas** ([`atlas`]): each opaque island of a leaf
//!   texture is a card.
//! - **Wind** ([`Wind`]): every plant sways, its branches more than its
//!   trunk and its leaves flutter, in the main pass and in the prepass, so
//!   its shadow and its depth move with it.
//!
//! Placing them is the scatter crate's: each variant's levels are what
//! `bevy_render_scatter` draws, as its `ScatterParts` of
//! [`FoliageMaterial`].
//!
//! Metres, Y up. A plant's foot is its origin.

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    image::ImageLoaderSettings,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    prelude::*,
    render::render_resource::{
        AsBindGroup, AsBindGroupShaderType, Extent3d, ShaderType, TextureDimension, TextureFormat,
    },
    shader::{ShaderRef, load_shader_library},
};

pub mod atlas;
pub mod build;
pub mod cluster;
pub mod grass;
pub mod tree;

pub use atlas::{Card, Tip};
pub use tree::{Form, Shape};

/// Adds [`Species`], [`Wind`] and the [`FoliageMaterial`].
pub struct VegetationPlugin;

impl Plugin for VegetationPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "wind.wesl");
        embedded_asset!(app, "sway.wesl");
        embedded_asset!(app, "sway_prepass.wesl");
        app.add_plugins(MaterialPlugin::<FoliageMaterial>::default())
            .init_resource::<Wind>()
            .add_systems(Update, (grow, blow).chain().in_set(VegetationSystems));
    }
}

/// The systems that grow plants and move them, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VegetationSystems;

/// The wind every plant sways in.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    /// Which way it blows (X, Z), as long as its speed in metres a second.
    pub velocity: Vec2,
    /// How gusty, 0 to 1.
    pub gusts: f32,
    /// How far a part of a plant that sways fully moves for each metre a
    /// second of wind, in metres at the plant's size.
    pub bend: f32,
    /// How far a leaf's tip flutters in a wind of ten metres a second.
    pub flutter: f32,
}

impl Default for Wind {
    fn default() -> Self {
        Self {
            velocity: Vec2::new(2.0, 0.6),
            gusts: 0.4,
            bend: 0.035,
            flutter: 0.05,
        }
    }
}

/// The textures of a plant's bark or its leaves.
#[derive(Clone, Debug, Default)]
pub struct SpeciesTextures {
    /// Its colour (sRGB).
    pub colour: Handle<Image>,
    /// Its normals, OpenGL's way up.
    pub normal: Handle<Image>,
    /// For leaves: what of the texture is leaf, in its first channel.
    pub opacity: Option<Handle<Image>>,
}

impl SpeciesTextures {
    /// `<path>_colour.jpg`, `<path>_normal.jpg` and, with `opacity`,
    /// `<path>_opacity.jpg`; the last two read as numbers.
    pub fn load(assets: &AssetServer, path: &str, opacity: bool) -> Self {
        // On the CPU only: `grow` reads their texels and makes the textures
        // the GPU gets. Loaded for the GPU as well, they were held there
        // unused.
        let cpu_only = |path: String, srgb: bool| {
            assets
                .load_builder()
                .with_settings(move |settings: &mut ImageLoaderSettings| {
                    settings.is_srgb = srgb;
                    settings.asset_usage = RenderAssetUsages::MAIN_WORLD;
                })
                .load(path)
        };
        Self {
            colour: cpu_only(format!("{path}_colour.jpg"), true),
            normal: cpu_only(format!("{path}_normal.jpg"), false),
            opacity: opacity.then(|| cpu_only(format!("{path}_opacity.jpg"), false)),
        }
    }

    fn handles(&self) -> impl Iterator<Item = &Handle<Image>> {
        [&self.colour, &self.normal]
            .into_iter()
            .chain(self.opacity.as_ref())
    }
}

/// A kind of plant, to be grown.
#[derive(Component, Clone, Debug)]
pub struct Species {
    pub shape: Shape,
    pub seed: u32,
    /// How many different plants of it are grown.
    pub variants: u32,
    /// Its bark; grass has none.
    pub bark: Option<SpeciesTextures>,
    /// Its leaves: an atlas of single leaves, sprigs or blades.
    pub foliage: SpeciesTextures,
    /// Which way the leaves point on their atlas.
    pub tip: Tip,
    /// What its leaves' colour is multiplied by.
    pub tint: Color,
    /// What its bark's colour is multiplied by.
    pub bark_tint: Color,
}

impl Default for Species {
    fn default() -> Self {
        Self {
            shape: Shape::default(),
            seed: 1,
            variants: 3,
            bark: None,
            foliage: SpeciesTextures::default(),
            tip: Tip::Up,
            tint: Color::WHITE,
            bark_tint: Color::WHITE,
        }
    }
}

/// A plant of a species, grown: for each level, its meshes and their
/// materials, and how many triangles they are.
#[derive(Clone, Debug)]
pub struct Variant {
    pub levels: Vec<Vec<(Handle<Mesh>, Handle<FoliageMaterial>)>>,
    pub triangles: Vec<u32>,
    /// How far it reaches from its foot, at scale 1.
    pub reach: f32,
}

/// On a [`Species`] once it is grown.
#[derive(Component, Clone, Debug)]
pub struct Grown {
    pub variants: Vec<Variant>,
}

/// The material of plants: Bevy's own, moved by the wind.
pub type FoliageMaterial = ExtendedMaterial<StandardMaterial, Sway>;

/// The wind's settings as the shaders read them (`wind.wesl`).
#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub struct SwayUniform {
    wind: Vec4,
    motion: Vec4,
}

/// The part of [`FoliageMaterial`] that is the wind.
///
/// Bindless where `StandardMaterial` is (as `bevy_textures`' `Laying` is),
/// so plants are drawn bindless as Bevy draws the material they extend: bound
/// directly, an extension holds `StandardMaterial` to its directly bound
/// samplers, all sixteen Apple's GPUs have. The bindless index table
/// (`wind.wesl`'s `SwayIndices`) is at binding 100 and the settings at 101.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, Default)]
#[data(100, SwayUniform, binding_array(101))]
#[bindless(index_table(range(100..101), binding(100)))]
pub struct Sway {
    uniform: SwayUniform,
}

impl AsBindGroupShaderType<SwayUniform> for Sway {
    fn as_bind_group_shader_type(
        &self,
        _: &bevy::render::render_asset::RenderAssets<bevy::render::texture::GpuImage>,
    ) -> SwayUniform {
        self.uniform
    }
}

impl MaterialExtension for Sway {
    fn vertex_shader() -> ShaderRef {
        "embedded://bevy_vegetation/sway.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://bevy_vegetation/sway_prepass.wesl".into()
    }
}

/// A picture of four 8-bit channels as an image with every mip level; a
/// cut-out keeps its coverage at each.
fn image_of(size: UVec2, data: Vec<u8>, srgb: bool, cut_out: bool) -> Image {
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
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    if cut_out {
        bevy_textures::with_mips_keeping_coverage(&mut image, 0.5);
    } else {
        bevy_textures::with_mips(&mut image);
    }
    image
}

/// An image's texels as four 8-bit channels.
fn texels_of(image: &Image) -> Option<cluster::Texels> {
    let format = image.texture_descriptor.format;
    let converted;
    let image = if matches!(
        format,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    ) {
        image
    } else {
        converted = image.convert(TextureFormat::Rgba8Unorm)?;
        &converted
    };
    let size = image.texture_descriptor.size;
    let texels = (size.width * size.height * 4) as usize;
    Some(cluster::Texels {
        size: UVec2::new(size.width, size.height),
        data: image.data.as_ref()?.get(..texels)?.to_vec(),
    })
}

/// Grows every species whose textures have loaded.
fn grow(
    mut commands: Commands,
    species: Query<(Entity, &Species), Without<Grown>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FoliageMaterial>>,
) {
    for (entity, kind) in &species {
        let ready = kind
            .foliage
            .handles()
            .chain(kind.bark.iter().flat_map(SpeciesTextures::handles))
            .all(|handle| images.get(handle).is_some());
        if !ready {
            continue;
        }
        let texels =
            |images: &Assets<Image>, handle: &Handle<Image>| images.get(handle).and_then(texels_of);
        let (Some(colour), Some(normal)) = (
            texels(&images, &kind.foliage.colour),
            texels(&images, &kind.foliage.normal),
        ) else {
            warn!("vegetation: a species' leaf textures cannot be read");
            commands.entity(entity).insert(Grown {
                variants: Vec::new(),
            });
            continue;
        };
        // A normal map or an opacity of another size than the colour is
        // read at the colour's.
        let normal = normal.resized(colour.size);
        let opacity = kind
            .foliage
            .opacity
            .as_ref()
            .and_then(|handle| texels(&images, handle))
            .map(|opacity| opacity.resized(colour.size))
            .unwrap_or_else(|| cluster::Texels {
                size: colour.size,
                data: colour
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|texel| [texel[3]; 4])
                    .collect(),
            });
        let atlas_cards = atlas::find_cards(&opacity.data, opacity.size);
        if atlas_cards.is_empty() || opacity.size != colour.size || normal.size != colour.size {
            warn!(
                "vegetation: a species' leaf atlas has no leaves, or its textures differ in size"
            );
            commands.entity(entity).insert(Grown {
                variants: Vec::new(),
            });
            continue;
        }
        // The leaves: the atlas as it is, its opacity in alpha; or, for a
        // broadleaved tree, twigs drawn from its leaves.
        let (leaf_colour, leaf_normal, cards, tip, size) = match kind.shape.form {
            Form::Broadleaf => {
                let leaves = cluster::Leaves {
                    colour: &colour,
                    opacity: &opacity,
                    normal: &normal,
                    cards: &atlas_cards,
                    tip: kind.tip,
                };
                let (twigs, twig_normals, twig_cards) = cluster::compose(&leaves, kind.seed);
                let size = twigs.size;
                (twigs.data, twig_normals.data, twig_cards, Tip::Up, size)
            }
            _ => {
                let mut data = colour.data.clone();
                for (texel, alpha) in data
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(opacity.data.as_chunks::<4>().0)
                {
                    texel[3] = alpha[0];
                }
                (
                    data,
                    normal.data.clone(),
                    atlas_cards,
                    kind.tip,
                    colour.size,
                )
            }
        };
        let leaf_material = materials.add(FoliageMaterial {
            base: StandardMaterial {
                base_color: kind.tint,
                base_color_texture: Some(images.add(image_of(size, leaf_colour, true, true))),
                normal_map_texture: Some(images.add(image_of(size, leaf_normal, false, false))),
                alpha_mode: AlphaMode::Mask(0.5),
                // Both faces, with the normal they were given: a leaf's
                // back is not the dark side of the crown.
                cull_mode: None,
                double_sided: false,
                perceptual_roughness: 0.62,
                reflectance: 0.3,
                ..default()
            },
            extension: Sway::default(),
        });
        let bark_material = kind.bark.as_ref().map(|bark| {
            let colour = texels(&images, &bark.colour)
                .map(|t| images.add(image_of(t.size, t.data, true, false)));
            let normal = texels(&images, &bark.normal)
                .map(|t| images.add(image_of(t.size, t.data, false, false)));
            materials.add(FoliageMaterial {
                base: StandardMaterial {
                    base_color: kind.bark_tint,
                    base_color_texture: colour,
                    normal_map_texture: normal,
                    perceptual_roughness: 0.9,
                    reflectance: 0.25,
                    ..default()
                },
                extension: Sway::default(),
            })
        });

        let cards_of = build::CardsOf {
            cards: &cards,
            tip,
            size,
        };
        let variants = (0..kind.variants.max(1))
            .map(|variant| {
                let seed = kind.seed.wrapping_add(variant * 7919);
                let plant = match kind.shape.form {
                    Form::Conifer => Some(tree::conifer(&kind.shape, cards.len(), seed)),
                    Form::Broadleaf => Some(tree::broadleaf(&kind.shape, cards.len(), seed)),
                    Form::Grass => None,
                };
                let mut levels = Vec::new();
                let mut triangles = Vec::new();
                for level in 0..build::LEVELS {
                    let made = match &plant {
                        Some(plant) => build::level(plant, level, kind.shape.bark_tile, &cards_of),
                        None => grass::tuft(
                            kind.shape.height,
                            kind.shape.crown * kind.shape.height,
                            &cards,
                            tip,
                            size,
                            level,
                            seed,
                        ),
                    };
                    let mut parts = Vec::new();
                    if let (Some(mesh), Some(material)) = (made.bark, &bark_material) {
                        parts.push((meshes.add(mesh), material.clone()));
                    }
                    if let Some(mesh) = made.leaves {
                        parts.push((meshes.add(mesh), leaf_material.clone()));
                    }
                    levels.push(parts);
                    triangles.push(made.triangles);
                }
                Variant {
                    levels,
                    triangles,
                    reach: plant
                        .as_ref()
                        .map_or(kind.shape.height, |plant| plant.reach),
                }
            })
            .collect();
        commands.entity(entity).insert(Grown { variants });
    }
}

/// Gives every plant's material the wind and the time.
fn blow(
    wind: Res<Wind>,
    time: Res<Time>,
    mut materials: ResMut<Assets<FoliageMaterial>>,
    mut before: Local<Option<f32>>,
) {
    let now = time.elapsed_secs_wrapped();
    let previous = before.replace(now).unwrap_or(now);
    let uniform = SwayUniform {
        wind: Vec4::new(
            wind.velocity.x,
            wind.velocity.y,
            wind.gusts.clamp(0.0, 1.0),
            now,
        ),
        motion: Vec4::new(wind.bend.max(0.0), wind.flutter.max(0.0), previous, 0.0),
    };
    for (_, material) in materials.iter_mut() {
        material.extension.uniform = uniform;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(size: u32, texel: impl Fn(u32, u32) -> [u8; 4], srgb: bool) -> Image {
        let data = (0..size * size)
            .flat_map(|index| texel(index % size, index / size))
            .collect();
        Image::new(
            Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            if srgb {
                TextureFormat::Rgba8UnormSrgb
            } else {
                TextureFormat::Rgba8Unorm
            },
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        )
    }

    #[test]
    fn a_species_is_grown_once_its_textures_are_in() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<Mesh>()
            .init_asset::<FoliageMaterial>()
            .add_systems(Update, grow);
        // Two upright blades of grass on a small atlas.
        let blades = |x: u32, y: u32| {
            if (8..12).contains(&x) || (40..44).contains(&x) && y > 4 && y < 60 {
                [255; 4]
            } else {
                [0, 0, 0, 255]
            }
        };
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let colour = images.add(picture(64, |_, _| [60, 140, 40, 255], true));
        let normal = images.add(picture(64, |_, _| [128, 128, 255, 255], false));
        let opacity = images.add(picture(64, blades, false));
        let grass = app
            .world_mut()
            .spawn(Species {
                shape: Shape {
                    form: Form::Grass,
                    height: 0.5,
                    crown: 0.3,
                    ..default()
                },
                variants: 2,
                foliage: SpeciesTextures {
                    colour,
                    normal,
                    opacity: Some(opacity),
                },
                ..default()
            })
            .id();
        app.update();
        let grown = app.world().get::<Grown>(grass).expect("grown");
        assert_eq!(grown.variants.len(), 2);
        let variant = &grown.variants[0];
        assert_eq!(variant.levels.len(), build::LEVELS);
        assert!(variant.triangles[0] > variant.triangles[3]);
        assert!(variant.levels.iter().all(|parts| parts.len() == 1));
        let materials = app.world().resource::<Assets<FoliageMaterial>>();
        let leaf = materials.get(&variant.levels[0][0].1).unwrap();
        assert_eq!(leaf.base.alpha_mode, AlphaMode::Mask(0.5));
        let images = app.world().resource::<Assets<Image>>();
        let texture = images
            .get(leaf.base.base_color_texture.as_ref().unwrap())
            .unwrap();
        assert!(texture.texture_descriptor.mip_level_count > 1);
    }

    /// Plants are drawn bindless where `StandardMaterial` is (Bevy makes an
    /// extended material bindless only where base and extension both are):
    /// bound directly, the extension holds `StandardMaterial` to the sixteen
    /// samplers Apple's GPUs bind directly.
    #[test]
    fn plants_are_bindless_where_standard_material_is() {
        assert!(StandardMaterial::bindless_slot_count().is_some());
        assert!(<FoliageMaterial as AsBindGroup>::bindless_slot_count().is_some());
    }
}
