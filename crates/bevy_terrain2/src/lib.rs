//! Ground for Bevy.
//!
//! A [`Terrain`] is ground made where its entity is: rolling hills from
//! noise, with shapes laid over them by hand ([`shape`]): a stream's course,
//! a clearing, a path, a rim of higher ground to close the view. Its look is
//! layers of material (forest floor, moss, rock, gravel), each lying where
//! its rule says ([`splat`]): by slope, by height, in patches, or where a
//! shape left its mark.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_terrain2::{LayerRule, Terrain, TerrainLayer, TerrainPlugin, TerrainShape, TerrainViewer};
//!
//! fn make_ground(mut commands: Commands, assets: Res<AssetServer>) {
//!     commands.spawn((Camera3d::default(), TerrainViewer));
//!     commands.spawn(Terrain {
//!         shape: TerrainShape { size: Vec2::splat(200.0), ..default() },
//!         layers: vec![
//!             TerrainLayer::load(&assets, "floor", "textures/floor", 2.5, LayerRule::default()),
//!             TerrainLayer::load(&assets, "rock", "textures/rock", 3.0, LayerRule {
//!                 slope: [32.0, 90.0],
//!                 ..default()
//!             }),
//!         ],
//!         ..default()
//!     });
//! }
//! ```
//!
//! - **Shape.** The heights are worked out once, on a grid ([`Heightfield`]),
//!   when the terrain is added. [`TerrainMap`] holds them, with each layer's
//!   weight at every point, for the game to ask: what the height is, which
//!   way the ground faces, what lies there ([`TerrainGround`] for a world
//!   point).
//! - **Detail.** The ground is drawn in square chunks, each at one of
//!   [`LEVELS`](mesh::LEVELS) levels of detail, the coarsest whose cells are
//!   no larger on screen than [`TerrainDetail`] allows ([`mesh`]).
//! - **Layers.** Up to [`LAYERS`](splat::LAYERS). Each is laid by
//!   bevy_textures, against its repeat and larger far off; where two meet
//!   they blend by their own height maps. Their textures are made into
//!   arrays with every mip level when they have loaded.
//!
//! - **Shade.** What stands on the ground (a forest's crowns) keeps sky
//!   light off it: [`TerrainShade`] says how much, and the ground's ambient
//!   light is less by it.
//!
//! Rocks for the ground are in [`rocks`].
//!
//! Distances are metres and Y is up. A terrain is not turned or scaled.

use std::sync::Arc;

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    ecs::system::SystemParam,
    image::ImageLoaderSettings,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    prelude::*,
    render::render_resource::{AsBindGroup, AsBindGroupShaderType, ShaderType},
    shader::{ShaderRef, load_shader_library},
};

pub mod mesh;
pub mod noise;
pub mod rocks;
pub mod shape;
pub mod splat;

pub use shape::{Heightfield, Shaping, TerrainShape};
pub use splat::{LayerRule, WeightMap};

use splat::LAYERS;

/// Adds [`Terrain`].
pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "ground.wesl");
        embedded_asset!(app, "terrain.wesl");
        embedded_asset!(app, "terrain_prepass.wesl");
        if !app.is_plugin_added::<bevy_textures::TexturesPlugin>() {
            app.add_plugins(bevy_textures::TexturesPlugin);
        }
        app.add_plugins(MaterialPlugin::<GroundMaterial>::default())
            .init_resource::<TerrainDetail>()
            .add_systems(
                Update,
                (shape_terrain, dress_terrain, shade_ground, choose_levels, size_layers)
                    .chain()
                    .in_set(TerrainSystems),
            );
    }
}

/// The systems that make and keep the ground, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TerrainSystems;

/// The camera the ground's detail is chosen for.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct TerrainViewer;

/// How fine the ground is drawn: a chunk is drawn at the coarsest level
/// whose cells are no more than this many pixels across on screen. The
/// one setting of the rule; a measurement names it.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct TerrainDetail {
    pub pixels: f32,
}

impl Default for TerrainDetail {
    fn default() -> Self {
        Self { pixels: 8.0 }
    }
}

/// Ground, made where its entity is.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct Terrain {
    pub shape: TerrainShape,
    /// Its layers, the first lying wherever no other does.
    pub layers: Vec<TerrainLayer>,
    /// The side of a chunk, in metres.
    pub chunk_metres: f32,
    /// How the layers' textures are laid (bevy_textures).
    pub laying: bevy_textures::Textured,
    /// How far, in the layers' height maps, two layers blend into each
    /// other where they meet: small is a sharp edge.
    pub blend: f32,
    /// Ground brought in whole (an Unreal landscape, say): its heights and
    /// each layer's weights from images, in place of `shape` and the
    /// layers' rules.
    pub imported: Option<ImportedGround>,
}

/// A terrain's heights and layer weights from images. The heightmap is
/// one channel (8 or 16 bits); its first row is at the least Z. Each
/// weight image (one per layer, in the layers' order) covers the same
/// area at any resolution; its first channel is the weight.
#[derive(Clone, Debug)]
pub struct ImportedGround {
    pub heights: Handle<Image>,
    /// The metres the heightmap's least and greatest values stand for.
    pub height_range: [f32; 2],
    /// Metres from the heightmap's first column (row) to its last.
    pub size: Vec2,
    pub weights: Vec<Handle<Image>>,
}

impl ImportedGround {
    /// Loads a heightmap and weight images as numbers, kept on the CPU
    /// (the ground is worked out from them).
    pub fn load(
        assets: &AssetServer,
        heightmap: &str,
        height_range: [f32; 2],
        size: Vec2,
        weights: &[String],
    ) -> Self {
        let numbers = |path: String, keep_grey: bool| {
            assets
                .load_builder()
                .with_settings(move |settings: &mut ImageLoaderSettings| {
                    settings.is_srgb = false;
                    settings.expand_grayscale = !keep_grey;
                    settings.asset_usage = RenderAssetUsages::MAIN_WORLD;
                })
                .load(path)
        };
        Self {
            heights: numbers(heightmap.to_string(), true),
            height_range,
            size,
            weights: weights.iter().map(|path| numbers(path.clone(), false)).collect(),
        }
    }
}

/// The first channel of an image as numbers 0 to 1, row by row from its
/// top: 8- and 16-bit one-, two- and four-channel images. `None` for a
/// format it does not read or an image whose pixels are not on the CPU.
pub fn first_channel(image: &Image) -> Option<(u32, u32, Vec<f32>)> {
    use bevy::render::render_resource::TextureFormat as F;
    let data = image.data.as_ref()?;
    let (width, height) = (image.width(), image.height());
    let (bytes, sixteen) = match image.texture_descriptor.format {
        F::R8Unorm => (1, false),
        F::Rg8Unorm => (2, false),
        F::Rgba8Unorm | F::Rgba8UnormSrgb | F::Bgra8Unorm | F::Bgra8UnormSrgb => (4, false),
        F::R16Unorm | F::R16Uint => (2, true),
        F::Rg16Unorm => (4, true),
        F::Rgba16Unorm | F::Rgba16Uint => (8, true),
        _ => return None,
    };
    let count = (width * height) as usize;
    if data.len() < count * bytes {
        return None;
    }
    let values = (0..count)
        .map(|index| {
            let at = index * bytes;
            if sixteen {
                u16::from_le_bytes([data[at], data[at + 1]]) as f32 / 65535.0
            } else {
                data[at] as f32 / 255.0
            }
        })
        .collect();
    Some((width, height, values))
}

impl Default for Terrain {
    fn default() -> Self {
        Self {
            shape: TerrainShape::default(),
            layers: Vec::new(),
            chunk_metres: 32.0,
            laying: bevy_textures::Textured {
                cells: Some(bevy_textures::Cells::default()),
                scales: Some(bevy_textures::Scales {
                    near: 12.0,
                    ..default()
                }),
                wander: Some(bevy_textures::Wander {
                    amount: 0.12,
                    metres: 14.0,
                }),
            },
            blend: 0.25,
            imported: None,
        }
    }
}

/// A layer of the ground's material.
#[derive(Clone, Debug)]
pub struct TerrainLayer {
    pub name: String,
    /// Its colour (sRGB), its normals (OpenGL's way up) and its data: red
    /// roughness, green height, blue ambient occlusion. All of one layer
    /// kind are one size.
    pub colour: Handle<Image>,
    pub normal: Handle<Image>,
    pub data: Handle<Image>,
    /// The metres one repeat of its textures covers.
    pub metres: f32,
    /// The metres one repeat of its normal and data maps covers, where it
    /// is not [`TerrainLayer::metres`]: an Unreal landscape's layer often
    /// repeats its colour every few metres and its normals and roughness
    /// every metre.
    pub normal_metres: Option<f32>,
    /// What its colour is multiplied by.
    pub tint: Color,
    pub rule: LayerRule,
}

impl TerrainLayer {
    /// A layer whose textures are `<path>_colour.jpg`, `<path>_normal.jpg`
    /// and `<path>_data.jpg`, the last two read as numbers and not colour.
    pub fn load(
        assets: &AssetServer,
        name: &str,
        path: &str,
        metres: f32,
        rule: LayerRule,
    ) -> Self {
        Self::load_with(assets, name, path, "jpg", metres, rule)
    }

    /// As [`TerrainLayer::load`], with the files' extension (`jpg`, `png`).
    pub fn load_with(
        assets: &AssetServer,
        name: &str,
        path: &str,
        extension: &str,
        metres: f32,
        rule: LayerRule,
    ) -> Self {
        // On the CPU only: the ground stacks each kind into one texture array
        // (`dress_terrain`), and that array is what the GPU gets. Loaded for
        // the GPU as well, every layer's textures were held there twice.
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
            name: name.to_string(),
            colour: cpu_only(format!("{path}_colour.{extension}"), true),
            normal: cpu_only(format!("{path}_normal.{extension}"), false),
            data: cpu_only(format!("{path}_data.{extension}"), false),
            metres,
            normal_metres: None,
            tint: Color::WHITE,
            rule,
        }
    }
}

/// What a terrain is: its heights, and each layer's weight at each point.
/// On the terrain's entity once its shape is worked out.
#[derive(Component, Clone, Debug)]
pub struct TerrainMap(pub Arc<TerrainData>);

/// See [`TerrainMap`].
#[derive(Debug)]
pub struct TerrainData {
    pub field: Heightfield,
    /// For each point of the field, each layer's weight, summing to 1.
    pub weights: Vec<[f32; LAYERS]>,
    pub layer_names: Vec<String>,
}

impl TerrainData {
    /// The weight of the layer called `name` at `at` (relative to the
    /// terrain); 0 for a layer it does not have.
    pub fn layer_at(&self, name: &str, at: Vec2) -> f32 {
        let Some(layer) = self.layer_names.iter().position(|known| known == name) else {
            return 0.0;
        };
        let field = &self.field;
        let grid = ((at - field.origin) / field.spacing).round();
        let x = (grid.x as i32).clamp(0, field.size.x as i32 - 1) as usize;
        let z = (grid.y as i32).clamp(0, field.size.y as i32 - 1) as usize;
        self.weights[z * field.size.x as usize + x][layer]
    }
}

/// The height of the ground anywhere, for a game: a system parameter.
#[derive(SystemParam)]
pub struct TerrainGround<'w, 's> {
    terrains: Query<'w, 's, (&'static TerrainMap, &'static GlobalTransform)>,
}

/// The ground at a world point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundPoint {
    pub height: f32,
    pub normal: Vec3,
}

impl TerrainGround<'_, '_> {
    /// The ground under or over `point`, if a terrain covers it.
    pub fn at(&self, point: Vec3) -> Option<GroundPoint> {
        self.terrains.iter().find_map(|(map, transform)| {
            let place = transform.translation();
            let at = point.xz() - place.xz();
            map.0.field.covers(at).then(|| GroundPoint {
                height: place.y + map.0.field.height_at(at),
                normal: map.0.field.normal_at(at),
            })
        })
    }
}

/// The material of the ground.
pub type GroundMaterial = ExtendedMaterial<StandardMaterial, Ground>;

/// The ground's settings as the shader reads them (`ground.wesl`).
#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub struct GroundUniform {
    tiles: [Vec4; 2],
    tints: [Vec4; 8],
    /// xy: the terrain's X and Z of the shade's first texel. z: texels a
    /// metre; 0 is no shade.
    shade: Vec4,
    field: Vec4,
    cells: Vec4,
    scales: Vec4,
    wander: Vec4,
    blend: Vec4,
    /// Each layer's repeat for its normal and data maps, in metres.
    normal_tiles: [Vec4; 2],
}

/// The part of [`GroundMaterial`] that is ground: its layers, as arrays,
/// and where each lies.
///
/// It is bindless where `StandardMaterial` is, so the ground is drawn
/// bindless as Bevy draws the material it extends (as `bevy_textures`'
/// `Laying` is): its textures and sampler are then in binding arrays, and not
/// in a shader stage's directly bound slots (16 samplers on Apple's GPUs).
/// Bound directly, the ground's own sampler came after all of
/// `StandardMaterial`'s, one more than Metal has (a pack with a `[terrain]`
/// did not open on a Mac). Where the device has no binding arrays both are
/// bound as usual, at the bindings below.
///
/// The bindless index table (`ground.wesl`'s `GroundIndices`) is at binding
/// 100 and the settings at 101: bindings only the bindless layout has, which
/// cannot meet `StandardMaterial`'s (0 to 10) or its own resources' bindless
/// indices (100 to 107, which are not bindings there).
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
#[data(100, GroundUniform, binding_array(101))]
#[bindless(index_table(range(100..108), binding(100)))]
pub struct Ground {
    uniform: GroundUniform,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    colour: Handle<Image>,
    #[texture(103, dimension = "2d_array")]
    normal: Handle<Image>,
    #[texture(104, dimension = "2d_array")]
    data: Handle<Image>,
    /// The layers' weights, read texel by texel (with no sampler of their
    /// own). Eight-bit, so they may sit in the bindless arrays of filterable
    /// textures.
    #[texture(105)]
    splat_low: Handle<Image>,
    #[texture(106)]
    splat_high: Handle<Image>,
    /// How much sky light reaches the ground ([`TerrainShade`]), read texel
    /// by texel.
    #[texture(107)]
    shade: Handle<Image>,
}

impl AsBindGroupShaderType<GroundUniform> for Ground {
    fn as_bind_group_shader_type(
        &self,
        _: &bevy::render::render_asset::RenderAssets<bevy::render::texture::GpuImage>,
    ) -> GroundUniform {
        self.uniform
    }
}

/// How much of the sky's light reaches the ground under what stands on it:
/// a grid over the terrain, 1 in the open and less under a canopy. Put it
/// on the terrain's entity; the ground's ambient light (the sky's) is
/// multiplied by it, its sunlight is not (the sun's shadows are the
/// shadow maps').
#[derive(Component, Clone, Debug, PartialEq)]
pub struct TerrainShade {
    /// The terrain's X and Z of the first value.
    pub origin: Vec2,
    pub cell: f32,
    pub size: UVec2,
    /// Row by row along Z, 0 to 1.
    pub light: Vec<f32>,
}

impl TerrainShade {
    /// The shade of discs of crown: each (X, Z, radius) keeps `opacity` of
    /// the sky off what is under its middle, less towards its edge; crowns
    /// over each other shade more.
    pub fn of_crowns(
        origin: Vec2,
        size: Vec2,
        cell: f32,
        crowns: &[(Vec2, f32)],
        opacity: f32,
    ) -> Self {
        let cell = cell.max(0.1);
        let cells = (size / cell).ceil().as_uvec2().max(UVec2::ONE);
        let mut cover = vec![0.0f32; (cells.x * cells.y) as usize];
        for &(at, radius) in crowns {
            let low = ((at - radius - origin) / cell)
                .floor()
                .as_ivec2()
                .max(IVec2::ZERO);
            let high = ((at + radius - origin) / cell)
                .ceil()
                .as_ivec2()
                .min(cells.as_ivec2() - 1);
            for z in low.y..=high.y {
                for x in low.x..=high.x {
                    let middle = origin + (Vec2::new(x as f32, z as f32) + 0.5) * cell;
                    let share = 1.0 - (middle.distance(at) / radius.max(0.01)).min(1.0);
                    cover[(z as u32 * cells.x + x as u32) as usize] +=
                        share * share * (3.0 - 2.0 * share);
                }
            }
        }
        Self {
            origin,
            cell,
            size: cells,
            light: cover.iter().map(|over| (-over * opacity).exp()).collect(),
        }
    }

    fn image(&self) -> Image {
        Image::new(
            bevy::render::render_resource::Extent3d {
                width: self.size.x,
                height: self.size.y,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            self.light
                .iter()
                .flat_map(|light| [(light.clamp(0.0, 1.0) * 255.0).round() as u8; 4])
                .collect(),
            bevy::render::render_resource::TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        )
    }
}

impl MaterialExtension for Ground {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_terrain2/terrain.wesl".into()
    }

    /// The normal prepass writes the ground's normals, layers and all: a
    /// camera with one takes its normals from it.
    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://bevy_terrain2/terrain_prepass.wesl".into()
    }
}

/// A chunk of a terrain: where it is on the heightfield, and the level its
/// mesh is at. Only that level is built and held: a chunk that changes level
/// is built again at the new one, and the old mesh goes (`choose_levels`).
#[derive(Component, Clone, Debug)]
pub struct TerrainChunk {
    /// The terrain it is a chunk of, and its place on that terrain's heightfield.
    pub terrain: Entity,
    pub place: mesh::ChunkPlace,
    /// Its middle, in the world, and the radius of a sphere round it.
    pub middle: Vec3,
    pub radius: f32,
    pub level: usize,
}

/// On a terrain once its chunks are in the world.
#[derive(Component, Clone, Copy, Debug)]
pub struct TerrainDressed;

/// Works out every new terrain's shape and its layers' weights. Imported
/// ground waits for its images.
fn shape_terrain(
    mut commands: Commands,
    terrains: Query<(Entity, &Terrain), Without<TerrainMap>>,
    images: Option<Res<Assets<Image>>>,
) {
    for (entity, terrain) in &terrains {
        let (field, weights) = if let Some(imported) = &terrain.imported {
            let Some(images) = images.as_deref() else {
                continue; // no image assets in this app: imported ground cannot load
            };
            match imported_ground(imported, images) {
                Some(Ok(made)) => made,
                Some(Err(why)) => {
                    warn!("terrain: {why}; the ground is left out");
                    commands.entity(entity).insert(TerrainDressed);
                    continue;
                }
                None => continue, // still loading
            }
        } else {
            let field = Heightfield::of(&terrain.shape);
            let rules: Vec<LayerRule> = terrain
                .layers
                .iter()
                .map(|layer| layer.rule.clone())
                .collect();
            let weights = splat::weights(&field, &rules, terrain.shape.seed);
            (field, weights)
        };
        commands
            .entity(entity)
            .insert(TerrainMap(Arc::new(TerrainData {
                field,
                weights,
                layer_names: terrain
                    .layers
                    .iter()
                    .map(|layer| layer.name.clone())
                    .collect(),
            })));
    }
}

/// The heightfield and weights of imported ground: `None` while its images
/// load, an error for images it cannot read.
#[allow(clippy::type_complexity)]
fn imported_ground(
    imported: &ImportedGround,
    images: &Assets<Image>,
) -> Option<Result<(Heightfield, Vec<[f32; LAYERS]>), String>> {
    let heights = images.get(&imported.heights)?;
    let mut maps = Vec::with_capacity(imported.weights.len());
    for handle in &imported.weights {
        let image = images.get(handle)?;
        let Some((width, height, values)) = first_channel(image) else {
            return Some(Err(format!(
                "a weight image is not 8- or 16-bit or not on the CPU ({:?})",
                image.texture_descriptor.format
            )));
        };
        if width < 2 || height < 2 {
            return Some(Err("a weight image is smaller than 2 by 2".into()));
        }
        maps.push(WeightMap { width, height, values });
    }
    let Some((width, height, values)) = first_channel(heights) else {
        return Some(Err(format!(
            "the heightmap is not 8- or 16-bit or not on the CPU ({:?})",
            heights.texture_descriptor.format
        )));
    };
    if width < 2 || height < 2 || width > 8193 || height > 8193 {
        return Some(Err(format!("the heightmap is {width} by {height}: 2 to 8193 a side")));
    }
    let [low, high] = imported.height_range;
    let field = Heightfield::from_heights(
        imported.size,
        UVec2::new(width, height),
        values.iter().map(|value| low + value * (high - low)).collect(),
    );
    let weights = splat::weights_from_maps(&field, &maps);
    Some(Ok((field, weights)))
}

/// Puts a terrain's chunks in the world once its layers' textures have
/// loaded.
#[allow(clippy::type_complexity)]
fn dress_terrain(
    mut commands: Commands,
    terrains: Query<(Entity, &Terrain, &TerrainMap, &GlobalTransform), Without<TerrainDressed>>,
    viewers: Query<(&GlobalTransform, &Projection, &Camera), With<TerrainViewer>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GroundMaterial>>,
) {
    for (entity, terrain, map, transform) in &terrains {
        let layers = &terrain.layers[..terrain.layers.len().min(LAYERS)];
        if layers.is_empty() {
            continue;
        }
        let ready = layers.iter().all(|layer| {
            [&layer.colour, &layer.normal, &layer.data]
                .iter()
                .all(|handle| images.get(*handle).is_some())
        });
        if !ready {
            continue;
        }
        // The layers' textures at the size the ground in view needs.
        let top = viewers
            .iter()
            .find(|(_, _, camera)| camera.is_active)
            .and_then(|(eye, projection, camera)| {
                layers_wanted(layers, &images, &map.0, transform.translation(), eye.translation(), projection, camera)
            });
        let Some((colour, normal, data)) = stack_layers(&images, layers, top) else {
            warn!("terrain: a layer's textures are not the size of the others of their kind");
            commands.entity(entity).insert(TerrainDressed);
            continue;
        };
        let data_map = &map.0;
        let [splat_low, splat_high] = splat::images(&data_map.field, &data_map.weights);
        let mut tiles = [Vec4::ONE; 2];
        let mut normal_tiles = [Vec4::ONE; 2];
        let mut tints = [Vec4::ONE; 8];
        for (index, layer) in layers.iter().enumerate() {
            tiles[index / 4][index % 4] = layer.metres.max(0.01);
            normal_tiles[index / 4][index % 4] =
                layer.normal_metres.unwrap_or(layer.metres).max(0.01);
            let tint = layer.tint.to_linear();
            tints[index] = Vec4::new(tint.red, tint.green, tint.blue, 1.0);
        }
        let place = transform.translation();
        let laying = bevy_textures::laying_uniform(terrain.laying);
        let material = materials.add(GroundMaterial {
            base: StandardMaterial {
                base_color: Color::WHITE,
                perceptual_roughness: 1.0,
                reflectance: 0.35,
                ..default()
            },
            extension: Ground {
                uniform: GroundUniform {
                    tiles,
                    normal_tiles,
                    tints,
                    field: Vec4::new(
                        data_map.field.origin.x,
                        data_map.field.origin.y,
                        1.0 / data_map.field.spacing,
                        layers.len() as f32,
                    ),
                    cells: laying[0],
                    scales: laying[1],
                    wander: laying[2],
                    blend: Vec4::new(terrain.blend.max(0.01), place.x, place.y, place.z),
                    shade: Vec4::ZERO,
                },
                colour: images.add(colour),
                normal: images.add(normal),
                data: images.add(data),
                splat_low: images.add(splat_low),
                splat_high: images.add(splat_high),
                shade: images.add(
                    TerrainShade {
                        origin: Vec2::ZERO,
                        cell: 1.0,
                        size: UVec2::ONE,
                        light: vec![1.0],
                    }
                    .image(),
                ),
            },
        });
        let cells = (terrain.chunk_metres / data_map.field.spacing)
            .round()
            .max(8.0) as u32;
        // Cells a side that every level halves evenly.
        let cells = cells.next_multiple_of(1 << (mesh::LEVELS - 1));
        let coarsest = mesh::LEVELS - 1;
        let chunks: Vec<Entity> = mesh::chunks(&data_map.field, cells)
            .into_iter()
            .map(|place_of| {
                let (middle, radius) = mesh::chunk_bounds(&data_map.field, place_of);
                let chunk = TerrainChunk {
                    terrain: entity,
                    place: place_of,
                    middle: place + middle,
                    radius,
                    level: coarsest,
                };
                commands
                    .spawn((
                        Mesh3d(meshes.add(mesh::chunk_mesh(&data_map.field, place_of, coarsest))),
                        MeshMaterial3d(material.clone()),
                        Transform::default(),
                        chunk,
                    ))
                    .id()
            })
            .collect();
        commands.entity(entity).add_children(&chunks).insert((
            TerrainDressed,
            TerrainLayerSize {
                material: material.clone(),
                top,
            },
        ));
    }
}

/// Gives a dressed terrain's ground its [`TerrainShade`] when it is put on
/// or changed.
#[allow(clippy::type_complexity)]
fn shade_ground(
    terrains: Query<
        (&TerrainShade, &Children),
        (
            With<TerrainDressed>,
            Or<(Changed<TerrainShade>, Added<TerrainDressed>)>,
        ),
    >,
    chunks: Query<&MeshMaterial3d<GroundMaterial>, With<TerrainChunk>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<GroundMaterial>>,
) {
    for (shade, children) in &terrains {
        let Some(handle) = children.iter().find_map(|child| chunks.get(child).ok()) else {
            continue;
        };
        let Some(mut material) = materials.get_mut(&handle.0) else {
            continue;
        };
        material.extension.shade = images.add(shade.image());
        material.extension.uniform.shade =
            Vec4::new(shade.origin.x, shade.origin.y, 1.0 / shade.cell, 0.0);
    }
}

/// An image as four 8-bit channels, in the colour space asked for: what a
/// texture array's layer has to be.
fn rgba8(image: &Image, srgb: bool) -> Image {
    use bevy::render::render_resource::TextureFormat;
    let mut copy = match image.texture_descriptor.format {
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => image.clone(),
        // 16-bit PNGs load as Rgba16Unorm, which `convert` does not take: keep
        // each channel's high byte rather than read 8-byte texels as 4.
        TextureFormat::Rgba16Unorm if image.data.is_some() => {
            let mut eight = image.clone();
            let data = image.data.as_ref().map(|data| {
                data.chunks_exact(2).map(|pair| pair[1]).collect::<Vec<u8>>()
            });
            eight.data = data;
            eight.texture_descriptor.format = TextureFormat::Rgba8Unorm;
            eight
        }
        _ => image
            .convert(TextureFormat::Rgba8Unorm)
            .unwrap_or_else(|| image.clone()),
    };
    copy.texture_descriptor.format = if srgb {
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
    } else {
        bevy::render::render_resource::TextureFormat::Rgba8Unorm
    };
    copy.asset_usage = RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD;
    copy
}

/// The most chunk meshes built in one frame: a camera that moves far does not
/// stall a frame, the nearest chunks are built first and the rest follow.
pub const BUILDS_PER_FRAME: usize = 64;

/// Puts every chunk at the level its distance from the viewer asks for,
/// building its mesh at that level and letting the one it had go: only the
/// level drawn is held, for each chunk.
fn choose_levels(
    detail: Res<TerrainDetail>,
    viewers: Query<(&GlobalTransform, &Projection, &Camera), With<TerrainViewer>>,
    mut chunks: Query<(Entity, &mut TerrainChunk, &mut Mesh3d)>,
    terrains: Query<&TerrainMap>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Some((eye, projection, camera)) = viewers.iter().find(|(_, _, camera)| camera.is_active)
    else {
        return;
    };
    let Projection::Perspective(perspective) = projection else {
        return;
    };
    let high = camera
        .physical_target_size()
        .map_or(1080.0, |size| size.y as f32);
    let focal = high / (2.0 * (perspective.fov * 0.5).tan());
    // The grid's own spacing: an imported heightmap's, not the shape's.
    let spacing = terrains.iter().next().map_or(0.5, |map| map.0.field.spacing);
    let eye = eye.translation();
    // The chunks whose level changes, nearest first.
    let mut wanted: Vec<(f32, Entity, usize)> = chunks
        .iter()
        .filter_map(|(entity, chunk, _)| {
            let distance = (eye.distance(chunk.middle) - chunk.radius).max(0.5);
            let level = level_for(spacing, distance, focal, detail.pixels);
            (level != chunk.level).then_some((distance, entity, level))
        })
        .collect();
    wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, entity, level) in wanted.into_iter().take(BUILDS_PER_FRAME) {
        let Ok((_, mut chunk, mut mesh)) = chunks.get_mut(entity) else {
            continue;
        };
        let Ok(map) = terrains.get(chunk.terrain) else {
            continue;
        };
        // The new level's mesh; the old one goes with its last handle.
        mesh.0 = meshes.add(mesh::chunk_mesh(&map.0.field, chunk.place, level));
        chunk.level = level;
    }
}

/// The size a dressed terrain's layer textures are held at: the largest side
/// their arrays keep (`None`: as authored), and the material that reads them.
#[derive(Component, Clone, Debug)]
pub struct TerrainLayerSize {
    pub material: Handle<GroundMaterial>,
    pub top: Option<u32>,
}

/// The side a layer's texture needs for one repeat of `metres` to be shown,
/// `distance` metres away with a lens of `focal` pixels: the next power of two
/// over the pixels it covers, no less than 256; `None` (as authored) when
/// that is the `authored` side or more.
pub fn layer_side(metres: f32, distance: f32, focal: f32, authored: u32) -> Option<u32> {
    let pixels = metres * focal / distance.max(0.05);
    let side = (pixels.max(256.0).min(u32::MAX as f32) as u32).next_power_of_two();
    (side < authored).then_some(side)
}

/// The side the layers' textures need from where the viewer is: the nearest
/// ground is under it, its height above the terrain away.
fn layers_wanted(
    layers: &[TerrainLayer],
    images: &Assets<Image>,
    data: &TerrainData,
    place: Vec3,
    eye: Vec3,
    projection: &Projection,
    camera: &Camera,
) -> Option<u32> {
    let Projection::Perspective(perspective) = projection else {
        return None;
    };
    let high = camera.physical_target_size().map_or(1080.0, |size| size.y as f32);
    let focal = high / (2.0 * (perspective.fov * 0.5).tan());
    let local = eye - place;
    let ground = data.field.height_at(Vec2::new(local.x, local.z));
    let distance = (local.y - ground).abs();
    let authored = layers
        .first()
        .and_then(|layer| images.get(&layer.colour))
        .map_or(u32::MAX, |image| image.width().max(image.height()));
    // The finest repeat any layer's maps have.
    let metres = layers
        .iter()
        .map(|layer| layer.metres.min(layer.normal_metres.unwrap_or(layer.metres)))
        .fold(f32::MAX, f32::min);
    layer_side(metres, distance, focal, authored)
}

/// A terrain's layers' textures as its three arrays (colour, normal, data),
/// none larger than `top` on its longer side.
fn stack_layers(images: &Assets<Image>, layers: &[TerrainLayer], top: Option<u32>) -> Option<(Image, Image, Image)> {
    let stack = |pick: fn(&TerrainLayer) -> &Handle<Image>, srgb: bool| {
        let each: Vec<Image> = layers
            .iter()
            .filter_map(|layer| images.get(pick(layer)).map(|image| rgba8(image, srgb)))
            .collect();
        let refs: Vec<&Image> = each.iter().collect();
        bevy_textures::stacked_within(&refs, srgb, top)
    };
    Some((
        stack(|layer| &layer.colour, true)?,
        stack(|layer| &layer.normal, false)?,
        stack(|layer| &layer.data, false)?,
    ))
}

/// Holds each terrain's layer textures at the size the ground in view needs
/// ([`layers_wanted`]): larger at once when the viewer comes down to the
/// ground, smaller when it is two sizes above what is needed. The arrays are
/// made again from the layers' images and the old ones go.
fn size_layers(
    viewers: Query<(&GlobalTransform, &Projection, &Camera), With<TerrainViewer>>,
    mut terrains: Query<(&Terrain, &TerrainMap, &GlobalTransform, &mut TerrainLayerSize)>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<GroundMaterial>>,
    mut last: Local<Option<std::time::Instant>>,
) {
    let now = std::time::Instant::now();
    if last.is_some_and(|last| now.duration_since(last) < std::time::Duration::from_millis(500)) {
        return;
    }
    *last = Some(now);
    let Some((eye, projection, camera)) = viewers.iter().find(|(_, _, camera)| camera.is_active) else {
        return;
    };
    for (terrain, map, transform, mut size) in &mut terrains {
        let layers = &terrain.layers[..terrain.layers.len().min(LAYERS)];
        let wanted = layers_wanted(layers, &images, &map.0, transform.translation(), eye.translation(), projection, camera);
        let order = |top: Option<u32>| top.unwrap_or(u32::MAX);
        let grow = order(wanted) > order(size.top);
        let shrink = order(wanted).saturating_mul(4) <= order(size.top);
        if !(grow || shrink) {
            continue;
        }
        let Some((colour, normal, data)) = stack_layers(&images, layers, wanted) else {
            continue;
        };
        let (colour, normal, data) = (images.add(colour), images.add(normal), images.add(data));
        if let Some(mut material) = materials.get_mut(&size.material) {
            material.extension.colour = colour;
            material.extension.normal = normal;
            material.extension.data = data;
        }
        info!(
            "terrain: layer textures from {} to {}",
            size.top.map_or("as authored".to_string(), |side| side.to_string()),
            wanted.map_or("as authored".to_string(), |side| side.to_string())
        );
        size.top = wanted;
    }
}

/// The coarsest level whose cells, `spacing` metres at level 0 and twice
/// as wide each level after, are no more than `pixels` across on screen
/// at `distance` with a lens of `focal` pixels.
pub fn level_for(spacing: f32, distance: f32, focal: f32, pixels: f32) -> usize {
    let room = pixels * distance / (spacing * focal).max(1e-6);
    if room < 2.0 {
        return 0;
    }
    (room.log2().floor() as usize).min(mesh::LEVELS - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_textures_are_held_at_what_the_ground_in_view_shows() {
        let focal = 1080.0 / (2.0 * (45f32.to_radians() * 0.5).tan());
        // A 1.25 m repeat from eye height: about 960 pixels, so 1024 of 2048.
        assert_eq!(layer_side(1.25, 1.7, focal, 2048), Some(1024));
        // Down at the ground: as authored.
        assert_eq!(layer_side(1.25, 0.3, focal, 2048), None);
        // High above it: never under 256.
        assert_eq!(layer_side(1.25, 500.0, focal, 2048), Some(256));
    }

    #[test]
    fn crowns_shade_the_ground_under_them_and_not_the_open() {
        let shade = TerrainShade::of_crowns(
            Vec2::ZERO,
            Vec2::splat(40.0),
            1.0,
            &[(Vec2::new(10.0, 10.0), 4.0), (Vec2::new(11.0, 10.0), 4.0)],
            0.5,
        );
        assert_eq!(shade.size, UVec2::splat(40));
        let at = |x: usize, z: usize| shade.light[z * 40 + x];
        assert_eq!(at(30, 30), 1.0);
        // Under two crowns there is less light than at one's edge.
        assert!(
            at(10, 10) < at(12, 12) && at(12, 12) < 1.0,
            "{} {}",
            at(10, 10),
            at(12, 12)
        );
        assert!(at(10, 10) > 0.2, "{}", at(10, 10));
    }

    #[test]
    fn near_ground_is_fine_and_far_ground_coarse() {
        // A lens of 1000 pixels, cells of half a metre, 8 pixels a cell.
        assert_eq!(level_for(0.5, 10.0, 1000.0, 8.0), 0);
        assert_eq!(level_for(0.5, 70.0, 1000.0, 8.0), 0);
        assert_eq!(level_for(0.5, 130.0, 1000.0, 8.0), 1);
        assert_eq!(level_for(0.5, 260.0, 1000.0, 8.0), 2);
        assert_eq!(level_for(0.5, 5000.0, 1000.0, 8.0), mesh::LEVELS - 1);
        // A finer setting is a finer level at the same distance.
        assert_eq!(level_for(0.5, 260.0, 1000.0, 2.0), 0);
    }

    #[test]
    fn a_terrain_is_shaped_once_and_told_by_its_map() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(Update, shape_terrain);
        let terrain = app
            .world_mut()
            .spawn((
                Terrain {
                    shape: TerrainShape {
                        size: Vec2::splat(40.0),
                        spacing: 1.0,
                        shapes: vec![Shaping::Flat {
                            at: Vec2::ZERO,
                            radius: 6.0,
                            height: Some(2.0),
                            edge: 3.0,
                            mark: Some("clearing".into()),
                        }],
                        ..default()
                    },
                    layers: vec![
                        TerrainLayer {
                            name: "floor".into(),
                            colour: Handle::default(),
                            normal: Handle::default(),
                            data: Handle::default(),
                            metres: 2.0,
                            normal_metres: None,
                            tint: Color::WHITE,
                            rule: LayerRule::default(),
                        },
                        TerrainLayer {
                            name: "moss".into(),
                            colour: Handle::default(),
                            normal: Handle::default(),
                            data: Handle::default(),
                            metres: 2.0,
                            normal_metres: None,
                            tint: Color::WHITE,
                            rule: LayerRule {
                                marks: vec!["clearing".into()],
                                ..default()
                            },
                        },
                    ],
                    ..default()
                },
                Transform::from_xyz(100.0, 5.0, 0.0),
                GlobalTransform::from_xyz(100.0, 5.0, 0.0),
            ))
            .id();
        app.update();
        let map = app.world().get::<TerrainMap>(terrain).unwrap().clone();
        assert!((map.0.field.height_at(Vec2::ZERO) - 2.0).abs() < 1e-3);
        assert!(map.0.layer_at("moss", Vec2::ZERO) > 0.9);
        assert!(map.0.layer_at("floor", Vec2::new(15.0, 15.0)) > 0.9);
        assert_eq!(map.0.layer_at("snow", Vec2::ZERO), 0.0);

        let mut ground = bevy::ecs::system::SystemState::<TerrainGround>::new(app.world_mut());
        let ground = ground.get(app.world()).unwrap();
        let point = ground.at(Vec3::new(101.0, 0.0, 1.0)).unwrap();
        assert!((point.height - 7.0).abs() < 1e-3, "{}", point.height);
        assert!(ground.at(Vec3::new(0.0, 0.0, 0.0)).is_none());
    }
}

#[cfg(test)]
mod imported_tests {
    use super::*;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    #[test]
    fn a_16_bit_heightmap_reads_as_numbers() {
        let data: Vec<u8> = [0u16, 32768, 65535, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
        let image = Image::new(
            Extent3d { width: 2, height: 2, depth_or_array_layers: 1 },
            TextureDimension::D2,
            data,
            TextureFormat::R16Unorm,
            RenderAssetUsages::MAIN_WORLD,
        );
        let (width, height, values) = first_channel(&image).unwrap();
        assert_eq!((width, height), (2, 2));
        assert_eq!(values[0], 0.0);
        assert!((values[1] - 0.5).abs() < 1e-4);
        assert_eq!(values[2], 1.0);
    }

    /// The ground is drawn bindless where `StandardMaterial` is (Bevy makes
    /// an extended material bindless only where base and extension both
    /// are): bound directly, it had one sampler more than Apple's GPUs have.
    #[test]
    fn the_ground_is_bindless_where_standard_material_is() {
        use bevy::render::render_resource::AsBindGroup;
        assert!(StandardMaterial::bindless_slot_count().is_some());
        assert!(<GroundMaterial as AsBindGroup>::bindless_slot_count().is_some());
    }
}
