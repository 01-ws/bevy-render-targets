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
//! use bevy_terrain::{LayerRule, Terrain, TerrainLayer, TerrainPlugin, TerrainShape, TerrainViewer};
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
    render::render_resource::{AsBindGroup, ShaderType},
    shader::{ShaderRef, load_shader_library},
};

pub mod mesh;
pub mod noise;
pub mod rocks;
pub mod shape;
pub mod splat;

pub use shape::{Heightfield, Shaping, TerrainShape};
pub use splat::LayerRule;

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
                (shape_terrain, dress_terrain, shade_ground, choose_levels)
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
        let linear = |path: String| {
            assets
                .load_builder()
                .with_settings(|settings: &mut ImageLoaderSettings| settings.is_srgb = false)
                .load(path)
        };
        Self {
            name: name.to_string(),
            colour: assets.load(format!("{path}_colour.jpg")),
            normal: linear(format!("{path}_normal.jpg")),
            data: linear(format!("{path}_data.jpg")),
            metres,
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

#[derive(Clone, Copy, Default, Debug, ShaderType)]
struct GroundUniform {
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
}

/// The part of [`GroundMaterial`] that is ground: its layers, as arrays,
/// and where each lies.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct Ground {
    #[uniform(100)]
    uniform: GroundUniform,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    colour: Handle<Image>,
    #[texture(103, dimension = "2d_array")]
    normal: Handle<Image>,
    #[texture(104, dimension = "2d_array")]
    data: Handle<Image>,
    /// The layers' weights, read texel by texel: a fragment shader has
    /// sixteen samplers on Metal and `StandardMaterial` uses fifteen, so the
    /// layers' is the last.
    #[texture(105, sample_type = "float", filterable = false)]
    splat_low: Handle<Image>,
    #[texture(106, sample_type = "float", filterable = false)]
    splat_high: Handle<Image>,
    /// How much sky light reaches the ground ([`TerrainShade`]), read texel
    /// by texel.
    #[texture(107, sample_type = "float", filterable = false)]
    shade: Handle<Image>,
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
        "embedded://bevy_terrain/terrain.wesl".into()
    }

    /// The normal prepass writes the ground's normals, layers and all: a
    /// camera with one takes its normals from it.
    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://bevy_terrain/terrain_prepass.wesl".into()
    }
}

/// A chunk of a terrain: its mesh at each level, and the level it is at.
#[derive(Component, Clone, Debug)]
pub struct TerrainChunk {
    pub levels: [Handle<Mesh>; mesh::LEVELS],
    /// Its middle, in the world, and the radius of a sphere round it.
    pub middle: Vec3,
    pub radius: f32,
    pub level: usize,
}

/// On a terrain once its chunks are in the world.
#[derive(Component, Clone, Copy, Debug)]
pub struct TerrainDressed;

/// Works out every new terrain's shape and its layers' weights.
fn shape_terrain(mut commands: Commands, terrains: Query<(Entity, &Terrain), Without<TerrainMap>>) {
    for (entity, terrain) in &terrains {
        let field = Heightfield::of(&terrain.shape);
        let rules: Vec<LayerRule> = terrain
            .layers
            .iter()
            .map(|layer| layer.rule.clone())
            .collect();
        let weights = splat::weights(&field, &rules, terrain.shape.seed);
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

/// Puts a terrain's chunks in the world once its layers' textures have
/// loaded.
#[allow(clippy::type_complexity)]
fn dress_terrain(
    mut commands: Commands,
    terrains: Query<(Entity, &Terrain, &TerrainMap, &GlobalTransform), Without<TerrainDressed>>,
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
        let stack =
            |images: &Assets<Image>, pick: fn(&TerrainLayer) -> &Handle<Image>, srgb: bool| {
                let each: Vec<Image> = layers
                    .iter()
                    .filter_map(|layer| images.get(pick(layer)).map(|image| rgba8(image, srgb)))
                    .collect();
                let refs: Vec<&Image> = each.iter().collect();
                bevy_textures::stacked(&refs, srgb)
            };
        let (Some(colour), Some(normal), Some(data)) = (
            stack(&images, |layer| &layer.colour, true),
            stack(&images, |layer| &layer.normal, false),
            stack(&images, |layer| &layer.data, false),
        ) else {
            warn!("terrain: a layer's textures are not the size of the others of their kind");
            commands.entity(entity).insert(TerrainDressed);
            continue;
        };
        let data_map = &map.0;
        let [splat_low, splat_high] = splat::images(&data_map.field, &data_map.weights);
        let mut tiles = [Vec4::ONE; 2];
        let mut tints = [Vec4::ONE; 8];
        for (index, layer) in layers.iter().enumerate() {
            tiles[index / 4][index % 4] = layer.metres.max(0.01);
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
                let levels = core::array::from_fn(|level| {
                    meshes.add(mesh::chunk_mesh(&data_map.field, place_of, level))
                });
                let (middle, radius) = mesh::chunk_bounds(&data_map.field, place_of);
                let chunk = TerrainChunk {
                    levels,
                    middle: place + middle,
                    radius,
                    level: coarsest,
                };
                commands
                    .spawn((
                        Mesh3d(chunk.levels[coarsest].clone()),
                        MeshMaterial3d(material.clone()),
                        Transform::default(),
                        chunk,
                    ))
                    .id()
            })
            .collect();
        commands
            .entity(entity)
            .add_children(&chunks)
            .insert(TerrainDressed);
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

/// Puts every chunk at the level its distance from the viewer asks for.
fn choose_levels(
    detail: Res<TerrainDetail>,
    viewers: Query<(&GlobalTransform, &Projection, &Camera), With<TerrainViewer>>,
    mut chunks: Query<(&mut TerrainChunk, &mut Mesh3d)>,
    terrains: Query<&Terrain>,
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
    let spacing = terrains
        .iter()
        .next()
        .map_or(0.5, |terrain| terrain.shape.spacing);
    let eye = eye.translation();
    for (mut chunk, mut mesh) in &mut chunks {
        let distance = (eye.distance(chunk.middle) - chunk.radius).max(0.5);
        let level = level_for(spacing, distance, focal, detail.pixels);
        if level != chunk.level {
            chunk.level = level;
            mesh.0 = chunk.levels[level].clone();
        }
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
                            tint: Color::WHITE,
                            rule: LayerRule::default(),
                        },
                        TerrainLayer {
                            name: "moss".into(),
                            colour: Handle::default(),
                            normal: Handle::default(),
                            data: Handle::default(),
                            metres: 2.0,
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
