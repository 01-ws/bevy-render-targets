//! The flames: [`FlameMaterial`] on a card that turns about its vertical
//! axis to face the view (`flame.wesl`), playing the fire simulated as the
//! app started ([`crate::sim`]) from a flipbook atlas.
//!
//! A card's root is at its entity's origin and it rises along +Y; its width
//! and height are the entity's X and Y scale. A fire stands a few together,
//! a large slow one in the middle and smaller quicker ones about it, each
//! starting on a frame of its own and some mirrored, so no two look alike.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    mesh::{Indices, PrimitiveTopology},
    pbr::{Material, MaterialPlugin},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat},
    shader::ShaderRef,
    tasks::{AsyncComputeTaskPool, Task, block_on, futures_lite::future},
};

use crate::sim;

pub(crate) struct FlamePlugin;

impl Plugin for FlamePlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "flame.wesl");
        app.add_plugins(MaterialPlugin::<FlameMaterial>::default())
            .add_systems(Startup, start_baking)
            .add_systems(Update, finish_baking);
    }
}

/// The flipbook every flame plays: its image (filled in when the bake is
/// done; flames drawn before then show nothing), its hottest temperature,
/// and how much light each frame gives, for the fires' lights.
#[derive(Resource, Clone, Debug)]
pub struct FlameBook {
    pub atlas: Handle<Image>,
    pub hottest: f32,
    pub emission: Vec<f32>,
}

#[derive(Resource)]
struct Baking(Task<sim::Flipbook>);

fn start_baking(mut commands: Commands, images: Res<Assets<Image>>) {
    let atlas = images.reserve_handle();
    commands.insert_resource(FlameBook {
        atlas,
        hottest: 0.7,
        emission: Vec::new(),
    });
    let task = AsyncComputeTaskPool::get().spawn(async { sim::bake(7) });
    commands.insert_resource(Baking(task));
}

fn finish_baking(
    mut commands: Commands,
    baking: Option<ResMut<Baking>>,
    mut book: ResMut<FlameBook>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FlameMaterial>>,
) {
    let Some(mut baking) = baking else {
        return;
    };
    let Some(flipbook) = block_on(future::poll_once(&mut baking.0)) else {
        return;
    };
    commands.remove_resource::<Baking>();
    let hottest = flipbook
        .frames
        .iter()
        .flat_map(|frame| frame.heat.iter())
        .fold(0.05f32, |a, b| a.max(*b));
    let (width, height, data) = flipbook.atlas();
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    let _ = images.insert(&book.atlas, image);
    book.hottest = hottest;
    book.emission = flipbook.emission;
    // Flames made before the bake was done learn how hot it runs.
    for (_, material) in materials.iter_mut() {
        material.uniform.more.z = hottest;
    }
}

/// A flame's settings, for the shader.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct FlameUniform {
    /// x: nits at the hottest. y: the frame it starts on, 0 to 1. z: frames
    /// a second. w: 1 to mirror it.
    pub params: Vec4,
    /// x: how far frames are pushed along their motion. y: a seed for the
    /// card's lean. z: the simulation's hottest temperature.
    pub more: Vec4,
}

/// A flame card: the simulated fire, in nits through the view's exposure.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct FlameMaterial {
    #[uniform(0)]
    pub uniform: FlameUniform,
    #[texture(1)]
    #[sampler(2)]
    pub atlas: Handle<Image>,
}

impl FlameMaterial {
    /// A card of `book`'s fire, `nits` bright at its hottest, starting on
    /// the frame at `start` (0 to 1), playing `fps` frames a second, maybe
    /// mirrored.
    pub fn new(book: &FlameBook, nits: f32, start: f32, fps: f32, mirror: bool, seed: f32) -> Self {
        Self {
            uniform: FlameUniform {
                params: Vec4::new(nits, start, fps, if mirror { 1.0 } else { 0.0 }),
                more: Vec4::new(1.0, seed, book.hottest, 0.0),
            },
            atlas: book.atlas.clone(),
        }
    }
}

impl Material for FlameMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://bevy_render_fire/flame.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_render_fire/flame.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }
}

/// The card a flame is drawn on: one wide and one high, its root on the
/// origin.
pub fn flame_quad() -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [-0.5, 0.0, 0.0],
                [0.5, 0.0, 0.0],
                [0.5, 1.0, 0.0],
                [-0.5, 1.0, 0.0],
            ],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_UV_0,
            vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        )
        .with_inserted_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]))
}
