//! Textures that do not repeat, for Bevy.
//!
//! A texture laid over a beach or a hillside repeats, and from any height
//! the eye finds the grid. Put [`Untiled`] on anything that has a
//! `StandardMaterial` and it is drawn another way:
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_hex_tiling::{HexTilingPlugin, Untiled};
//!
//! fn lay_the_beach(mut commands: Commands, sand: Handle<StandardMaterial>, mesh: Handle<Mesh>) {
//!     commands.spawn((Mesh3d(mesh), MeshMaterial3d(sand), Untiled::default()));
//! }
//!
//! App::new().add_plugins((DefaultPlugins, HexTilingPlugin)).run();
//! ```
//!
//! - **Hexagonal cells.** The surface is laid with cells in its texture
//!   coordinates, [`Untiled::cells`] of them to one repeat. Each cell has
//!   its own copy of the material's textures, shifted by a chance that is
//!   the cell's own and turned by up to [`Untiled::turn`], and a pixel is
//!   the copies of the three cells nearest it, each by its share. No two
//!   stretches of the surface are then alike. Every map the material has
//!   is read this way (colour, normals, roughness and the rest): Bevy's own
//!   code reads them, three times.
//! - **Wander.** The brightness drifts by [`Untiled::variation`] in patches
//!   [`Untiled::variation_metres`] across, laid over the world and not over
//!   the texture: what the cells leave even, this does not.
//!
//! It suits surfaces with no lines to keep: sand, soil, grass, rock, rust,
//! plaster. A texture of bricks or planks has courses that have to meet,
//! and shifting and turning pieces of it breaks them: there, set
//! [`Untiled::cells`] to 0 and take the wander alone.
//!
//! The plugin gives the entity an [`UntiledMaterial`], a copy of its
//! `StandardMaterial` with the extension, and keeps the copy as the
//! original changes. Take [`Untiled`] off and the original is back.
//!
//! What it costs: three readings of each of the material's textures where
//! there was one. What it does not do: the depth and normal prepasses draw
//! the material as it was, so a normal prepass sees the repeating normal
//! map, and parallax mapping is taken per copy and is not blended in depth.

use bevy::{
    asset::embedded_asset,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};

/// Adds [`Untiled`].
pub struct HexTilingPlugin;

impl Plugin for HexTilingPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "hex_tiling.wesl");
        app.add_plugins(MaterialPlugin::<UntiledMaterial>::default())
            .init_resource::<Copies>()
            .add_systems(
                Update,
                (untile, follow, restore).chain().in_set(HexTilingSystems),
            );
    }
}

/// The systems that swap and keep the materials, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HexTilingSystems;

/// A `StandardMaterial` whose textures do not repeat.
pub type UntiledMaterial = ExtendedMaterial<StandardMaterial, HexTiling>;

/// On an entity with a `StandardMaterial`: its textures do not repeat.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Untiled {
    /// How many cells there are to one repeat of the texture. More cells
    /// are smaller pieces: 1 to 2 keeps a texture's larger shapes whole.
    /// 0: no cells, and the texture repeats as it did.
    pub cells: f32,
    /// The most a cell's copy is turned, either way, in radians. Half a
    /// turn is any way round; 0 keeps a texture that has an up.
    pub turn: f32,
    /// How sharply one cell's copy gives way to the next, 1 and over. At 1
    /// two copies fade through each other and blur where they meet; higher
    /// keeps each copy's detail nearer the seam.
    pub contrast: f32,
    /// How much the brightness wanders over the surface, as a share either
    /// way: 0.1 is from 0.9 to 1.1. 0: not at all.
    pub variation: f32,
    /// How many metres across the wander's larger patches are.
    pub variation_metres: f32,
}

impl Default for Untiled {
    fn default() -> Self {
        Self {
            cells: 1.5,
            turn: core::f32::consts::PI,
            contrast: 4.0,
            variation: 0.1,
            variation_metres: 9.0,
        }
    }
}

impl Untiled {
    /// The wander in brightness alone, for a texture with lines to keep:
    /// bricks, planks, tiles.
    pub fn wander_only() -> Self {
        Self {
            cells: 0.0,
            ..default()
        }
    }

    /// What tells one setting from another.
    fn key(&self) -> [u32; 5] {
        [
            self.cells.to_bits(),
            self.turn.to_bits(),
            self.contrast.to_bits(),
            self.variation.to_bits(),
            self.variation_metres.to_bits(),
        ]
    }
}

#[derive(Clone, Copy, Default, Debug, ShaderType)]
struct HexTilingUniform {
    /// x: cells to one repeat. y: the most a copy is turned, radians.
    /// z: how sharply copies give way. w: how much the brightness wanders.
    look: Vec4,
    /// x: the metres over which the brightness wanders.
    over: Vec4,
}

/// The part of [`UntiledMaterial`] that lays the cells.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct HexTiling {
    #[uniform(100)]
    uniform: HexTilingUniform,
}

impl From<Untiled> for HexTiling {
    fn from(untiled: Untiled) -> Self {
        Self {
            uniform: HexTilingUniform {
                look: Vec4::new(
                    untiled.cells.max(0.0),
                    untiled.turn,
                    untiled.contrast.max(1.0),
                    untiled.variation.clamp(0.0, 1.0),
                ),
                over: Vec4::new(untiled.variation_metres.max(0.01), 0.0, 0.0, 0.0),
            },
        }
    }
}

impl MaterialExtension for HexTiling {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_hex_tiling/hex_tiling.wesl".into()
    }
}

/// The material an [`Untiled`] entity had, which it has again when
/// [`Untiled`] is taken off.
#[derive(Component, Clone, Debug)]
pub struct UntiledFrom(pub Handle<StandardMaterial>);

/// The copies made: one for each material and setting, shared by every
/// entity that has both.
#[derive(Resource, Default)]
struct Copies(HashMap<(AssetId<StandardMaterial>, [u32; 5]), Handle<UntiledMaterial>>);

/// Gives every [`Untiled`] entity its copy of its material, and a new one
/// when its settings change.
#[allow(clippy::type_complexity)]
fn untile(
    mut commands: Commands,
    mut copies: ResMut<Copies>,
    new: Query<(Entity, &Untiled, &MeshMaterial3d<StandardMaterial>)>,
    changed: Query<(Entity, &Untiled, &UntiledFrom), Changed<Untiled>>,
    standard: Res<Assets<StandardMaterial>>,
    mut untiled_materials: ResMut<Assets<UntiledMaterial>>,
) {
    let wanted = new
        .iter()
        .map(|(entity, untiled, material)| (entity, *untiled, material.0.clone()))
        .chain(
            changed
                .iter()
                .filter(|(entity, ..)| !new.contains(*entity))
                .map(|(entity, untiled, from)| (entity, *untiled, from.0.clone())),
        );
    for (entity, untiled, from) in wanted {
        // A material that has not arrived yet is copied when it has.
        let Some(base) = standard.get(&from) else {
            continue;
        };
        let copy = copies
            .0
            .entry((from.id(), untiled.key()))
            .or_insert_with(|| {
                untiled_materials.add(UntiledMaterial {
                    base: base.clone(),
                    extension: untiled.into(),
                })
            })
            .clone();
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((MeshMaterial3d(copy), UntiledFrom(from)));
    }
}

/// Keeps the copies as their materials change, and lets them go with them.
fn follow(
    mut events: MessageReader<AssetEvent<StandardMaterial>>,
    mut copies: ResMut<Copies>,
    standard: Res<Assets<StandardMaterial>>,
    mut untiled_materials: ResMut<Assets<UntiledMaterial>>,
) {
    for event in events.read() {
        match event {
            AssetEvent::Modified { id } => {
                let Some(base) = standard.get(*id) else {
                    continue;
                };
                for ((from, _), copy) in &copies.0 {
                    if from == id
                        && let Some(mut material) = untiled_materials.get_mut(copy)
                    {
                        material.base = base.clone();
                    }
                }
            }
            AssetEvent::Removed { id } | AssetEvent::Unused { id } => {
                copies.0.retain(|(from, _), _| from != id);
            }
            _ => {}
        }
    }
}

/// Gives an entity its own material back when [`Untiled`] is taken off it.
fn restore(
    mut commands: Commands,
    mut taken_off: RemovedComponents<Untiled>,
    had: Query<&UntiledFrom>,
) {
    for entity in taken_off.read() {
        if let Ok(from) = had.get(entity) {
            commands
                .entity(entity)
                .remove::<(MeshMaterial3d<UntiledMaterial>, UntiledFrom)>()
                .insert(MeshMaterial3d(from.0.clone()));
        }
    }
}

/// The three cells a place is drawn from and the share each has of it, as
/// the shader works them out: for the tests.
#[cfg(test)]
fn cells_at(place: Vec2) -> [(IVec2, f32); 3] {
    let skewed = Vec2::new(place.x - place.y * 0.577_350_27, place.y * 1.154_700_5);
    let low = skewed.floor().as_ivec2();
    let within = skewed - skewed.floor();
    let rest = 1.0 - within.x - within.y;
    let upper = if rest <= 0.0 { 1.0 } else { 0.0 };
    let way = 2.0 * upper - 1.0;
    let flip = upper as i32;
    [
        (low + IVec2::new(flip, flip), -rest * way),
        (low + IVec2::new(flip, 1 - flip), upper - within.y * way),
        (low + IVec2::new(1 - flip, flip), upper - within.x * way),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Places spread over a few repeats, the same on every run.
    fn places() -> impl Iterator<Item = Vec2> {
        (0..2000).map(|index| {
            let index = index as f32;
            Vec2::new((index * 0.7311) % 9.0 - 4.5, (index * 0.3779) % 9.0 - 4.5)
        })
    }

    #[test]
    fn the_three_shares_are_of_one_whole() {
        for place in places() {
            let cells = cells_at(place);
            let sum: f32 = cells.iter().map(|(_, share)| share).sum();
            assert!((sum - 1.0).abs() < 1e-4, "{place}: {sum}");
            assert!(
                cells
                    .iter()
                    .all(|(_, share)| *share >= -1e-5 && *share <= 1.0 + 1e-5)
            );
        }
    }

    #[test]
    fn the_corners_of_a_triangle_have_one_each_of_three_colours() {
        // The shader gives each of its three readings one colour, so a
        // reading changes cell only where its share is nothing.
        let colour = |cell: IVec2| (cell.x - cell.y).rem_euclid(3);
        for place in places() {
            let cells = cells_at(place);
            let mut colours = cells.map(|(cell, _)| colour(cell));
            colours.sort();
            assert_eq!(colours, [0, 1, 2], "{place}: {cells:?}");
        }
    }

    #[test]
    fn a_cell_has_all_of_its_own_middle_and_none_of_the_far_side() {
        // In the skewed grid a cell's middle is a whole point: (2, 1) is at
        // x = 2 + 1 * 0.5, y = 1 * 0.866.
        let middle = Vec2::new(2.5, 0.866_025_4);
        let nearest = cells_at(middle + Vec2::new(0.01, 0.003))
            .into_iter()
            .max_by(|one, other| one.1.total_cmp(&other.1))
            .unwrap();
        assert_eq!(nearest.0, IVec2::new(2, 1));
        assert!(nearest.1 > 0.97);
        // A whole cell away it has no share: it is not one of the three.
        let far = cells_at(middle + Vec2::new(1.3, 0.2));
        assert!(far.iter().all(|(cell, _)| *cell != IVec2::new(2, 1)));
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<StandardMaterial>()
            .init_asset::<UntiledMaterial>()
            .init_resource::<Copies>()
            .add_systems(Update, (untile, follow, restore).chain());
        app
    }

    #[test]
    fn an_untiled_entity_has_a_copy_of_its_material_and_gets_its_own_back() {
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
            .spawn((MeshMaterial3d(sand.clone()), Untiled::default()))
            .id();
        let dune = app
            .world_mut()
            .spawn((MeshMaterial3d(sand.clone()), Untiled::default()))
            .id();
        let wall = app
            .world_mut()
            .spawn((MeshMaterial3d(sand.clone()), Untiled::wander_only()))
            .id();
        app.update();

        let copy_of = |app: &App, entity| {
            app.world()
                .get::<MeshMaterial3d<UntiledMaterial>>(entity)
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
        let made = app.world().resource::<Assets<UntiledMaterial>>();
        assert_eq!(made.get(&copy).unwrap().base.perceptual_roughness, 0.9);
        assert_eq!(made.get(&copy).unwrap().extension.uniform.look.x, 1.5);
        let wall_copy = copy_of(&app, wall).unwrap();
        assert_eq!(made.get(&wall_copy).unwrap().extension.uniform.look.x, 0.0);

        // The copy follows its material.
        app.world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .get_mut(&sand)
            .unwrap()
            .perceptual_roughness = 0.4;
        app.update();
        app.update();
        let made = app.world().resource::<Assets<UntiledMaterial>>();
        assert_eq!(made.get(&copy).unwrap().base.perceptual_roughness, 0.4);

        // A change of setting is another copy.
        app.world_mut().get_mut::<Untiled>(beach).unwrap().cells = 2.0;
        app.update();
        assert_ne!(copy_of(&app, beach), Some(copy.clone()));
        assert_eq!(copy_of(&app, dune), Some(copy));

        // Taken off, the entity has its own material again.
        app.world_mut().entity_mut(beach).remove::<Untiled>();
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
    fn the_settings_reach_the_shader_within_their_bounds() {
        let tiling: HexTiling = Untiled {
            cells: -3.0,
            contrast: 0.2,
            variation: 7.0,
            variation_metres: 0.0,
            ..default()
        }
        .into();
        assert_eq!(tiling.uniform.look.x, 0.0);
        assert_eq!(tiling.uniform.look.z, 1.0);
        assert_eq!(tiling.uniform.look.w, 1.0);
        assert!(tiling.uniform.over.x > 0.0);
    }
}
