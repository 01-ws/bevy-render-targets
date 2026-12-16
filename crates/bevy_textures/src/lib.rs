//! How textures are laid over surfaces, for Bevy.
//!
//! A `StandardMaterial` lays its textures one way: once a repeat, at one
//! size, the same all over. Over a beach or a hillside the eye finds the
//! repeat from any height, and from far off the texture is grain of one
//! size. Put [`Textured`] on anything that has a `StandardMaterial` and its
//! textures are laid by the techniques it names:
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_textures::{Cells, Scales, Textured, TexturesPlugin, Wander};
//!
//! fn lay_the_beach(mut commands: Commands, sand: Handle<StandardMaterial>, mesh: Handle<Mesh>) {
//!     commands.spawn((
//!         Mesh3d(mesh),
//!         MeshMaterial3d(sand),
//!         Textured {
//!             cells: Some(Cells::default()),
//!             scales: Some(Scales { near: 10.0, ..default() }),
//!             wander: Some(Wander::default()),
//!         },
//!     ));
//! }
//!
//! App::new().add_plugins((DefaultPlugins, TexturesPlugin)).run();
//! ```
//!
//! - **[`Cells`]** ([`cells`]): the texture without its repeat. The surface
//!   is laid with hexagonal cells that each shift and turn their own copy.
//! - **[`Scales`]** ([`scales`]): the texture at sizes that grow with
//!   distance, so the surface has shapes the eye can see from anywhere.
//! - **[`Wander`]** ([`wander`]): brightness that drifts over metres.
//! - **[`DetailNormal`]** ([`detail`]): a second normal map laid over the
//!   surface from the world, every few metres, as engines give large rocks
//!   and buildings their fine relief. A component of its own, with or
//!   without [`Textured`].
//!
//! And for any texture: its mip levels ([`mips`]), which Bevy does not
//! make for a PNG or a JPEG, and texture arrays with them.
//!
//! The laying is in shader functions any material can call with settings
//! of its own (`bevy_textures::lay`): bevy_terrain2's ground lays each of its
//! layers with them.
//!
//! Each is on its own and any may be left out. Every map the material has
//! is laid the same way (colour, normals, roughness and the rest): Bevy's
//! own code reads them, once for each reading the techniques ask for, which
//! is 1, 2, 3 or 6. The normal prepass lays the normal map from the same
//! readings, so a camera that takes its normals from the prepass, as one
//! with ambient occlusion does, draws the same surface.
//!
//! The plugin gives the entity a [`TexturedMaterial`], a copy of its
//! `StandardMaterial` with the extension, and keeps the copy as the
//! original changes. Take [`Textured`] off and the original is back.
//!
//! A material that Bevy draws bindless is drawn bindless when it is laid
//! this way too ([`Laying`]): its textures and samplers are in binding
//! arrays, so it does not count against a shader stage's directly bound
//! samplers (16 on Apple's GPUs). Where the device has no binding arrays it
//! is bound as usual, as is `StandardMaterial`. The shaders read the
//! material either way, as Bevy's own do (`BINDLESS`).
//!
//! What it does not do: deferred shading draws the material as it was; and
//! parallax mapping is taken per reading and is not blended in depth.

use bevy::{
    asset::embedded_asset,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    platform::collections::HashMap,
    prelude::*,
    render::{
        material_bind_groups::material_uses_bindless_resources,
        render_asset::RenderAssets,
        render_resource::{AsBindGroup, AsBindGroupShaderType, ShaderType},
        renderer::RenderDevice,
        texture::GpuImage,
    },
    shader::{ShaderRef, load_shader_library},
};

pub mod cells;
pub mod detail;
pub mod loading;
pub mod mips;
pub mod scales;
pub mod wander;

pub use cells::Cells;
pub use detail::DetailNormal;
pub use loading::{TextureLimit, TextureRole, TextureRoles};
pub use mips::{WantMips, stacked, stacked_within, with_mips, with_mips_keeping_coverage};
pub use scales::Scales;
pub use wander::Wander;

/// Adds [`Textured`].
pub struct TexturesPlugin;

impl Plugin for TexturesPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "lay.wesl");
        load_shader_library!(app, "laying.wesl");
        embedded_asset!(app, "textures.wesl");
        embedded_asset!(app, "textures_prepass.wesl");
        app.add_plugins(MaterialPlugin::<TexturedMaterial>::default())
            .init_resource::<Copies>()
            .init_resource::<WantMips>()
            .init_resource::<TextureLimit>()
            .init_resource::<TextureRoles>()
            .add_systems(Startup, log_bindless)
            .add_systems(
                Update,
                (mips::give_mips, lay, follow, restore)
                    .chain()
                    .in_set(TexturesSystems),
            );
    }

    /// A scene's textures are prepared as they load ([`loading`]): the roles
    /// are read off each glTF, and the loader for PNG and JPEG is registered
    /// after Bevy's own (`bevy_render`'s `TexturePlugin::finish`), which makes
    /// it the one Bevy uses for an `Image` from those files. It hands any image
    /// that is not a scene texture back as Bevy's loader made it.
    fn finish(&self, app: &mut App) {
        let roles = app.world().resource::<TextureRoles>().clone();
        let limit = app.world().resource::<TextureLimit>().clone();
        if let Some(handlers) = app
            .world()
            .get_resource::<bevy::gltf::extensions::GltfExtensionHandlers>()
        {
            handlers
                .0
                .write_blocking()
                .push(Box::new(loading::ReadRoles(roles.clone())));
        }
        // The GPU's compressed formats, as Bevy's own loader is given them: a
        // prepared texture (`.basis`) becomes one of them as it loads.
        let compressed = app
            .world()
            .get_resource::<bevy::image::CompressedImageFormatSupport>()
            .map_or(bevy::image::CompressedImageFormats::NONE, |support| support.0);
        app.register_asset_loader(loading::SceneTextureLoader::new(roles, limit, compressed));
    }
}

/// Whether [`TexturedMaterial`] is drawn bindless on this device, which is
/// where `StandardMaterial` is (see [`Laying`]).
pub fn textured_material_is_bindless(device: &RenderDevice) -> bool {
    material_uses_bindless_resources::<TexturedMaterial>(device)
}

fn log_bindless(device: Option<Res<RenderDevice>>) {
    if let Some(device) = device {
        info!(
            "TexturedMaterial bindless: {} (StandardMaterial: {})",
            textured_material_is_bindless(&device),
            material_uses_bindless_resources::<StandardMaterial>(&device),
        );
    }
}

/// The systems that swap and keep the materials, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TexturesSystems;

/// A `StandardMaterial` whose textures are laid by this crate.
pub type TexturedMaterial = ExtendedMaterial<StandardMaterial, Laying>;

/// On an entity with a `StandardMaterial`: how its textures are laid. A
/// technique that is `None` is not used.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Textured {
    /// Without its repeat ([`cells`]).
    pub cells: Option<Cells>,
    /// At sizes that grow with distance ([`scales`]).
    pub scales: Option<Scales>,
    /// With brightness that drifts over metres ([`wander`]).
    pub wander: Option<Wander>,
}

impl Textured {
    /// No technique: what an entity with only a [`DetailNormal`] is laid by.
    pub const NONE: Self = Self {
        cells: None,
        scales: None,
        wander: None,
    };
}

impl Default for Textured {
    /// All three, each as it is by default: for ground with no lines to
    /// keep.
    fn default() -> Self {
        Self {
            cells: Some(Cells::default()),
            scales: Some(Scales::default()),
            wander: Some(Wander::default()),
        }
    }
}

impl Textured {
    /// The wander alone, for a texture with lines to keep: bricks, planks,
    /// tiles.
    pub fn wander_only() -> Self {
        Self {
            cells: None,
            scales: None,
            wander: Some(Wander::default()),
        }
    }

    /// How many times each of the material's textures is read for a pixel.
    pub fn readings(&self) -> u32 {
        let uniform = LayingUniform::from(*self);
        let per_size = if uniform.cells.x > 0.0 { 3 } else { 1 };
        let sizes = if uniform.scales.x > 0.0 { 2 } else { 1 };
        per_size * sizes
    }

    /// What tells one setting from another.
    fn key(&self) -> [u32; 12] {
        let uniform = LayingUniform::from(*self);
        let mut key = [0; 12];
        for (index, value) in [uniform.cells, uniform.scales, uniform.wander]
            .iter()
            .flat_map(|part| part.to_array())
            .enumerate()
        {
            key[index] = value.to_bits();
        }
        key
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, ShaderType)]
struct LayingUniform {
    /// x: cells to one repeat; 0 is no cells. y: the most a copy is turned,
    /// radians. z: how sharply copies give way.
    cells: Vec4,
    /// x: the distance up to which the texture is its own size; 0 is one
    /// size. y: how many times larger each next size is. z: how much relief
    /// a size keeps of the one before.
    scales: Vec4,
    /// x: how much the brightness wanders. y: over how many metres.
    wander: Vec4,
    /// The detail normal ([`DetailNormal::uniform`]): x repeats a metre, 0
    /// is none; y its strength; z 1 if its green is down.
    detail: Vec4,
}

impl From<Textured> for LayingUniform {
    fn from(textured: Textured) -> Self {
        Self {
            cells: Cells::uniform(textured.cells),
            scales: Scales::uniform(textured.scales),
            wander: Wander::uniform(textured.wander),
            detail: Vec4::ZERO,
        }
    }
}

/// What a shader that lays its own textures with `bevy_textures::lay` is
/// given for `textured`: its cells, its scales and its wander, as the
/// functions there take them.
pub fn laying_uniform(textured: Textured) -> [Vec4; 3] {
    let uniform = LayingUniform::from(textured);
    [uniform.cells, uniform.scales, uniform.wander]
}

/// The part of [`TexturedMaterial`] that lays the textures.
///
/// It is bindless where `StandardMaterial` is, so the extended material is
/// drawn bindless as Bevy draws the material it extends: its textures and
/// samplers are then in binding arrays, and not in a shader stage's
/// directly bound slots (16 samplers on Apple's GPUs). Where the device has
/// no binding arrays both are bound as usual, at the bindings below.
///
/// The bindless index table (`laying.wesl`'s `LayingIndices`) is at binding
/// 100 and the settings at 101: bindings only the bindless layout has, which
/// cannot meet `StandardMaterial`'s (0 to 10) or its own resources' bindless
/// indices (100 to 102, which are not bindings there).
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
#[data(100, LayingUniform, binding_array(101))]
#[bindless(index_table(range(100..103), binding(100)))]
pub struct Laying {
    uniform: LayingUniform,
    /// The detail normal map, if there is one ([`DetailNormal`]).
    #[texture(101)]
    #[sampler(102)]
    detail: Option<Handle<Image>>,
}

impl Laying {
    /// The laying of `textured`, with `detail` over it.
    pub fn new(textured: Textured, detail: Option<&DetailNormal>) -> Self {
        let mut uniform = LayingUniform::from(textured);
        uniform.detail = DetailNormal::uniform(detail);
        Self {
            uniform,
            detail: detail
                .filter(|_| uniform.detail.x > 0.0)
                .map(|detail| detail.texture.clone()),
        }
    }
}

impl From<Textured> for Laying {
    fn from(textured: Textured) -> Self {
        Self::new(textured, None)
    }
}

impl AsBindGroupShaderType<LayingUniform> for Laying {
    fn as_bind_group_shader_type(&self, _: &RenderAssets<GpuImage>) -> LayingUniform {
        self.uniform
    }
}

impl MaterialExtension for Laying {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_textures/textures.wesl".into()
    }

    /// The normal prepass lays the normal map as the main pass lays the
    /// rest: a camera with one takes its normals from it.
    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://bevy_textures/textures_prepass.wesl".into()
    }
}

/// The material a [`Textured`] entity had, which it has again when
/// [`Textured`] is taken off.
#[derive(Component, Clone, Debug)]
pub struct TexturedFrom(pub Handle<StandardMaterial>);

/// The copies made: one for each material, setting and detail, shared by
/// every entity that has all three.
#[derive(Resource, Default)]
struct Copies(HashMap<CopyKey, Handle<TexturedMaterial>>);

type CopyKey = (
    AssetId<StandardMaterial>,
    [u32; 12],
    Option<(AssetId<Image>, [u32; 3])>,
);

/// Gives every entity with [`Textured`] or [`DetailNormal`] its copy of its
/// material, and a new one when either changes.
#[allow(clippy::type_complexity)]
fn lay(
    mut commands: Commands,
    mut copies: ResMut<Copies>,
    new: Query<
        (
            Entity,
            Option<&Textured>,
            Option<&DetailNormal>,
            &MeshMaterial3d<StandardMaterial>,
        ),
        Or<(With<Textured>, With<DetailNormal>)>,
    >,
    changed: Query<
        (Entity, Option<&Textured>, Option<&DetailNormal>, &TexturedFrom),
        Or<(Changed<Textured>, Changed<DetailNormal>)>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut textured_materials: ResMut<Assets<TexturedMaterial>>,
) {
    let wanted = new
        .iter()
        .map(|(entity, textured, detail, material)| {
            (entity, textured.copied(), detail.cloned(), material.0.clone())
        })
        .chain(
            changed
                .iter()
                .filter(|(entity, ..)| !new.contains(*entity))
                .map(|(entity, textured, detail, from)| {
                    (entity, textured.copied(), detail.cloned(), from.0.clone())
                }),
        )
        .collect::<Vec<_>>();
    for (entity, textured, detail, from) in wanted {
        // A material that has not arrived yet is copied when it has.
        let Some(base) = standard.get(&from) else {
            continue;
        };
        let textured = textured.unwrap_or(Textured::NONE);
        let copy = copies
            .0
            .entry((from.id(), textured.key(), DetailNormal::key(detail.as_ref())))
            .or_insert_with(|| {
                textured_materials.add(TexturedMaterial {
                    base: base.clone(),
                    extension: Laying::new(textured, detail.as_ref()),
                })
            })
            .clone();
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((MeshMaterial3d(copy), TexturedFrom(from)));
    }
}

/// Keeps the copies as their materials change, and lets them go with them.
fn follow(
    mut events: MessageReader<AssetEvent<StandardMaterial>>,
    mut copies: ResMut<Copies>,
    standard: Res<Assets<StandardMaterial>>,
    mut textured_materials: ResMut<Assets<TexturedMaterial>>,
) {
    for event in events.read() {
        match event {
            AssetEvent::Modified { id } => {
                let Some(base) = standard.get(*id) else {
                    continue;
                };
                for ((from, ..), copy) in &copies.0 {
                    if from == id
                        && let Some(mut material) = textured_materials.get_mut(copy)
                    {
                        material.base = base.clone();
                    }
                }
            }
            AssetEvent::Removed { id } | AssetEvent::Unused { id } => {
                copies.0.retain(|(from, ..), _| from != id);
            }
            _ => {}
        }
    }
}

/// Gives an entity its own material back when [`Textured`] or
/// [`DetailNormal`] is taken off it. One that still has the other is laid
/// again by it ([`lay`]) on the next update.
fn restore(
    mut commands: Commands,
    mut textured_off: RemovedComponents<Textured>,
    mut detail_off: RemovedComponents<DetailNormal>,
    had: Query<&TexturedFrom>,
) {
    let taken_off: Vec<Entity> = textured_off.read().chain(detail_off.read()).collect();
    for entity in taken_off {
        if let Ok(from) = had.get(entity) {
            commands
                .entity(entity)
                .remove::<(MeshMaterial3d<TexturedMaterial>, TexturedFrom)>()
                .insert(MeshMaterial3d(from.0.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<StandardMaterial>()
            .init_asset::<TexturedMaterial>()
            .init_resource::<Copies>()
            .add_systems(Update, (lay, follow, restore).chain());
        app
    }

    #[test]
    fn a_textured_entity_has_a_copy_of_its_material_and_gets_its_own_back() {
        let mut app = app();
        let sand = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                perceptual_roughness: 0.9,
                ..default()
            });
        let beach = app
            .world_mut()
            .spawn((MeshMaterial3d(sand.clone()), Textured::default()))
            .id();
        let dune = app
            .world_mut()
            .spawn((MeshMaterial3d(sand.clone()), Textured::default()))
            .id();
        let wall = app
            .world_mut()
            .spawn((MeshMaterial3d(sand.clone()), Textured::wander_only()))
            .id();
        app.update();

        let copy_of = |app: &App, entity| {
            app.world()
                .get::<MeshMaterial3d<TexturedMaterial>>(entity)
                .map(|material| material.0.clone())
        };
        let copy = copy_of(&app, beach).expect("a copy");
        assert!(
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(beach)
                .is_none()
        );
        // The same material and setting share one copy; another setting
        // has another.
        assert_eq!(copy_of(&app, dune), Some(copy.clone()));
        assert_ne!(copy_of(&app, wall), Some(copy.clone()));
        let made = app.world().resource::<Assets<TexturedMaterial>>();
        assert_eq!(made.get(&copy).unwrap().base.perceptual_roughness, 0.9);
        assert_eq!(made.get(&copy).unwrap().extension.uniform.cells.x, 1.5);
        let wall_copy = copy_of(&app, wall).unwrap();
        assert_eq!(made.get(&wall_copy).unwrap().extension.uniform.cells.x, 0.0);

        // The copy follows its material.
        app.world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .get_mut(&sand)
            .unwrap()
            .perceptual_roughness = 0.4;
        app.update();
        app.update();
        let made = app.world().resource::<Assets<TexturedMaterial>>();
        assert_eq!(made.get(&copy).unwrap().base.perceptual_roughness, 0.4);

        // A change of setting is another copy.
        app.world_mut().get_mut::<Textured>(beach).unwrap().scales = None;
        app.update();
        assert_ne!(copy_of(&app, beach), Some(copy.clone()));
        assert_eq!(copy_of(&app, dune), Some(copy));

        // Taken off, the entity has its own material again.
        app.world_mut().entity_mut(beach).remove::<Textured>();
        app.update();
        assert!(copy_of(&app, beach).is_none());
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(beach)
                .map(|material| material.0.id()),
            Some(sand.id())
        );
    }

    #[test]
    fn a_detail_normal_alone_lays_the_material_and_goes_with_it() {
        let mut app = app();
        app.init_asset::<Image>();
        let stone = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
        let rock = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let detail = DetailNormal {
            texture: stone.clone(),
            metres: 4.0,
            strength: 1.5,
            green_down: true,
        };
        let cliff = app
            .world_mut()
            .spawn((MeshMaterial3d(rock.clone()), detail.clone()))
            .id();
        let boulder = app
            .world_mut()
            .spawn((MeshMaterial3d(rock.clone()), detail.clone(), Textured::wander_only()))
            .id();
        app.update();
        let copy_of = |app: &App, entity| {
            app.world()
                .get::<MeshMaterial3d<TexturedMaterial>>(entity)
                .map(|material| material.0.clone())
                .expect("a copy")
        };
        let made = app.world().resource::<Assets<TexturedMaterial>>();
        let laid = &made.get(&copy_of(&app, cliff)).unwrap().extension;
        assert_eq!(laid.uniform.detail, Vec4::new(0.25, 1.5, 1.0, 0.0));
        assert_eq!(laid.uniform.cells.x, 0.0);
        assert_eq!(laid.detail.as_ref().map(Handle::id), Some(stone.id()));
        // With Textured as well, both are in the one copy.
        let both = &made.get(&copy_of(&app, boulder)).unwrap().extension;
        assert_eq!(both.uniform.detail.x, 0.25);
        assert!(both.uniform.wander.x > 0.0);

        // Taken off, the material is its own; the boulder keeps its laying.
        app.world_mut().entity_mut(cliff).remove::<DetailNormal>();
        app.world_mut().entity_mut(boulder).remove::<DetailNormal>();
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(cliff)
                .map(|material| material.0.id()),
            Some(rock.id())
        );
        let made = app.world().resource::<Assets<TexturedMaterial>>();
        let boulder_now = &made.get(&copy_of(&app, boulder)).unwrap().extension;
        assert_eq!(boulder_now.uniform.detail, Vec4::ZERO);
        assert!(boulder_now.detail.is_none());
    }

    #[test]
    fn each_technique_adds_its_readings() {
        let none = Textured {
            cells: None,
            scales: None,
            wander: None,
        };
        assert_eq!(none.readings(), 1);
        assert_eq!(Textured::wander_only().readings(), 1);
        assert_eq!(
            Textured {
                cells: Some(Cells::default()),
                ..none
            }
            .readings(),
            3
        );
        assert_eq!(
            Textured {
                scales: Some(Scales::default()),
                ..none
            }
            .readings(),
            2
        );
        assert_eq!(Textured::default().readings(), 6);
        // Settings that differ are told apart; settings that are the same
        // are not.
        assert_ne!(none.key(), Textured::default().key());
        assert_eq!(Textured::default().key(), Textured::default().key());
    }
}
