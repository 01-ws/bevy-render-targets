//! Water for Bevy.
//!
//! A [`Water`] component makes a sheet of water where its entity is:
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_water2::{Water, WaterPlugin, WaterViewer};
//!
//! App::new()
//!     .add_plugins((DefaultPlugins, WaterPlugin))
//!     .add_systems(Startup, |mut commands: Commands| {
//!         commands.spawn((Camera3d::default(), WaterViewer));
//!         commands.spawn((
//!             Water {
//!                 size: Vec2::new(40.0, 25.0),
//!                 flow: Vec2::new(0.6, 0.0),
//!                 ..default()
//!             },
//!             Transform::from_xyz(0.0, 0.4, 0.0),
//!         ));
//!     })
//!     .run();
//! ```
//!
//! What the surface does:
//!
//! - **A swell.** With [`Water::swell`] the surface itself moves: a sum of
//!   waves that run with [`Water::swell_towards`], sharp at the crest and
//!   wide in the trough, with foam where a crest is about to break. The game
//!   can ask how high the water stands anywhere ([`WaterLevel`]), and
//!   anything with [`Floats`] rides it ([`swell`]).
//! - **A shore.** With [`Water::shore`] the plugin reads the ground under
//!   the sheet ([`bed`]): the waves lose height where the water is shallow,
//!   run a little way up a beach and back, and leave foam where they do.
//! - **A horizon.** With [`Water::endless`] the sheet has no far edge.
//! - **Filling.** With [`Fills`] the water is not level at all: it runs
//!   over the ground from a [`Spring`], pools, and spills ([`fill`]).
//! - **Rings and wakes.** Anything with [`Stirs`] leaves rings where it
//!   moves through the water, and a [`Splash`] leaves one ([`rings`]).
//! - **Light in the water.** The sun through the ripples draws bright
//!   lines on a shallow bed, and a crest between the eye and a low sun
//!   glows. From under the surface the water is a window overhead and a
//!   mirror of the deep around it, and the camera is in the water's fog
//!   ([`under`]).
//! - **Ripples and flow.** Two layers of ripples, carried along by
//!   [`Water::flow`]; with no flow they still drift, as on a pond.
//! - **Depth.** What is under the water is seen through it, bent, and gives
//!   way to the water's own colour with the depth of water in front of it:
//!   clear at the edge, [`Water::color`] (lit like any surface, so a muddy
//!   flood is brown in the sun and not black) where there is more of it in
//!   the way than [`Water::clarity`]. The depth is the real one, from the
//!   camera's depth prepass.
//! - **Foam** where the water meets something, and in streaks on a current.
//! - **Rain**: rings, as many as [`Water::rain`] says.
//! - **A mirror.** With [`Water::reflect`], what is above the water is drawn
//!   a second time from under it ([`mirror`]) and the surface shows that
//!   picture: the arcade over a flooded court, not just the sky.
//!
//! The surface is Bevy's `StandardMaterial` with an extension, so the sun's
//! glint, shadows, fog and the sky's light on it are the renderer's own.
//!
//! Water that is not a level sheet (a simulated flood played from a
//! geometry cache, a fall) has a material of its own, [`white_water`]: clear
//! where it is slow and foam where it is fast.
//!
//! What a camera needs: a `DepthPrepass` for the depth (without one the
//! water is everywhere as deep as [`Water::clarity`]), and screen-space
//! transmission (Bevy's default) for what is under it to show.
//!
//! Distances are metres and the up axis is Y. The sheet is level; its swell
//! stands over and under that level.

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    camera::visibility::NoFrustumCulling,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    light::NotShadowCaster,
    mesh::{Indices, PrimitiveTopology},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat},
    shader::ShaderRef,
};

pub mod bed;
pub mod fill;
pub mod mirror;
pub mod rings;
pub mod swell;
pub mod under;

pub use bed::{Bed, NotBed};
pub use fill::{Filled, Fills, Spring};
pub use mirror::{MirrorCamera, WaterViewer};
pub use rings::{Rings, Splash, Stirs};
pub use swell::{Floats, Surface, Swell, WaterLevel};
pub use under::Underwater;

/// Adds [`Water`].
pub struct WaterPlugin;

impl Plugin for WaterPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "water.wesl");
        embedded_asset!(app, "white_water.wesl");
        app.add_plugins(MaterialPlugin::<WaterMaterial>::default())
            .add_plugins(MaterialPlugin::<WhiteWaterMaterial>::default())
            .add_message::<Splash>()
            .add_systems(Startup, make_ripples)
            .add_systems(
                Update,
                (
                    build,
                    bed::survey,
                    fill::run,
                    mirror::maintain,
                    swell::float,
                    rings::stir,
                    under::submerge,
                )
                    .chain()
                    .in_set(WaterSystems),
            );
    }
}

/// The systems that build and keep the water, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaterSystems;

/// The material of a [`Water`] surface.
pub type WaterMaterial = ExtendedMaterial<StandardMaterial, WaterSurface>;

/// A sheet of water, centred on its entity and as wide and long as `size`:
/// level, or with a swell about that level. Change any field and the water
/// follows.
#[derive(Component, Clone, Debug, PartialEq)]
#[require(Transform, Visibility)]
pub struct Water {
    /// Width (X) and length (Z), in metres.
    pub size: Vec2,
    /// Which way and how fast the water runs over the ground (X, Z), in
    /// metres a second.
    pub flow: Vec2,
    /// What deep water looks like.
    pub color: Color,
    /// How far into the water one sees before it is all [`Water::color`],
    /// in metres.
    pub clarity: f32,
    /// How rough the surface is with ripples, 0 (a mirror) to 1.
    pub waves: f32,
    /// The size of the larger ripples, in metres.
    pub wave_length: f32,
    /// How much foam, 0 to 1.
    pub foam: f32,
    /// How hard it rains on it, 0 to 1.
    pub rain: f32,
    /// Mirror the scene in it ([`mirror`]). The scene is drawn a second
    /// time for it; off, the surface shows the sky's light only.
    pub reflect: bool,
    /// How high the swell's larger waves stand, trough to crest, in metres.
    /// At 0 the surface is level and only its ripples move.
    pub swell: f32,
    /// The length of the swell's longest wave, in metres. The others are
    /// shorter, down to a tenth of it.
    pub swell_length: f32,
    /// Where the swell runs to (X, Z). Only its direction counts.
    pub swell_towards: Vec2,
    /// How sharp the crests are, 0 (round, as in a pool) to 1 (as sharp as
    /// they get before they would fold over).
    pub chop: f32,
    /// Read the ground under the sheet ([`bed`]): the swell eases where the
    /// water is shallow, and foam washes the shore. The scene's meshes are
    /// read on the CPU when they come and when they change.
    pub shore: bool,
    /// The sheet has no far edge: past its `size` it is drawn on, level, to
    /// the horizon. The swell moves it, and [`WaterLevel`] answers for it,
    /// within its `size`.
    pub endless: bool,
}

impl Water {
    /// How high over its level something has to stand to be over the water
    /// and not ground under it ([`Bed::lip`]), in metres: a little more
    /// than its waves reach.
    pub fn lip(&self) -> f32 {
        self.swell.max(0.0) + 0.25
    }
}

impl Default for Water {
    fn default() -> Self {
        Self {
            size: Vec2::splat(20.0),
            flow: Vec2::ZERO,
            color: Color::linear_rgb(0.05, 0.16, 0.14),
            clarity: 1.2,
            waves: 0.35,
            wave_length: 1.6,
            foam: 0.5,
            rain: 0.0,
            reflect: true,
            swell: 0.0,
            swell_length: 12.0,
            swell_towards: Vec2::X,
            chop: 0.7,
            shore: false,
            endless: false,
        }
    }
}

/// What the plugin has built for a [`Water`].
#[derive(Component)]
pub(crate) struct Built {
    /// What the sheet's mesh was made for.
    shape: Shape,
    was: Water,
}

/// What decides a sheet's mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    /// How far its points span, along X and Z.
    span: Vec2,
    /// How many points it has along X and Z.
    points: UVec2,
    /// It goes on to the horizon.
    endless: bool,
    /// Its points are the middles of the cells of water that fills
    /// ([`fill`]); otherwise they are the corners of the sheet's cells.
    fills: bool,
}

impl Shape {
    fn of(water: &Water, fills: Option<&Fills>) -> Self {
        match fills {
            Some(fills) => {
                let cell = fills.cell_for(water.size);
                let points = (water.size / cell).ceil().max(Vec2::ONE);
                Self {
                    span: (points - 1.0) * cell,
                    points: points.as_uvec2(),
                    endless: false,
                    fills: true,
                }
            }
            None => Self {
                span: water.size,
                points: UVec2::splat(cells(water) + 1),
                endless: water.endless,
                fills: false,
            },
        }
    }
}

#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub(crate) struct WaterUniform {
    /// xy: the flow (world X and Z), m/s. z: the larger ripples' size, m.
    /// w: how steep the ripples are.
    flow: Vec4,
    /// x: foam, 0 to 1. y: rain, 0 to 1. z: 1 while there is a mirror
    /// picture. w: how far ripples push the mirror picture about.
    look: Vec4,
    /// rgb: the colour of the water's own body. a: how far one sees into
    /// it, in metres.
    body: Vec4,
    /// Each wave of the swell. xy: where it runs to. z: its wave number.
    /// w: its amplitude, in metres.
    waves: [Vec4; swell::WAVES],
    /// The same waves. x: how sharp. y: how fast its angle turns. z: where
    /// it starts. w: the depth of water it first feels the ground at.
    turning: [Vec4; swell::WAVES],
    /// xy: half the sheet's width and length. z: what the ground texture
    /// holds: 0 nothing, 1 the bed's height ([`bed`]), 2 water that fills
    /// ([`fill`]). w: how high the swell stands, in metres.
    sheet: Vec4,
    /// The ground texture's grid. xy: the world X and Z of its corner.
    /// z: cells a metre.
    grid: Vec4,
    /// The rings on the water ([`rings`]). xy: the world X and Z of each
    /// one's middle. z: when it began. w: its strength; 0 is no ring.
    rings: [Vec4; rings::RINGS],
}

/// The part of [`WaterMaterial`] that is water.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct WaterSurface {
    #[uniform(100)]
    uniform: WaterUniform,
    /// Ripples: slopes in red and green, height in blue, and in alpha the
    /// lace foam is drawn with. It tiles.
    #[texture(101)]
    #[sampler(102)]
    ripples: Handle<Image>,
    /// The scene above the water, from under it ([`mirror`]). It has no
    /// sampler of its own and is read with the ripples': a fragment shader
    /// has sixteen samplers on Metal and `StandardMaterial` with its sky,
    /// shadows and transmission uses fifteen, so a seventeenth here is a
    /// pipeline that cannot be made. The ripples' sampler repeats, which the
    /// shader keeps from mattering by never reading the picture at its edge.
    #[texture(103)]
    pub(crate) mirror: Option<Handle<Image>>,
    /// What is under the sheet, cell by cell: the height of the ground
    /// ([`bed`]), or the water that fills it ([`fill`]). Never both, so one
    /// texture does for both. It is read texel by texel, in the vertex
    /// shader too, and has no sampler.
    #[texture(
        104,
        sample_type = "float",
        filterable = false,
        visibility(vertex, fragment)
    )]
    pub(crate) ground: Option<Handle<Image>>,
}

impl WaterSurface {
    pub(crate) fn set_mirror(&mut self, picture: Option<Handle<Image>>) {
        self.uniform.look.z = if picture.is_some() { 1.0 } else { 0.0 };
        self.mirror = picture;
    }

    /// What the sheet's settings say, leaving what the plugin has found
    /// out for it (its mirror, its ground) as it is.
    fn set_water(&mut self, water: &Water) {
        let kept = self.uniform;
        self.uniform = uniform(water, kept.look.z > 0.5);
        self.uniform.sheet.z = kept.sheet.z;
        self.uniform.grid = kept.grid;
        self.uniform.rings = kept.rings;
    }

    pub(crate) fn set_rings(&mut self, rings: &Rings) {
        self.uniform.rings = rings.list;
    }

    pub(crate) fn set_bed(&mut self, bed: Option<&Bed>, picture: Option<Handle<Image>>) {
        self.uniform.sheet.z = if bed.is_some() { 1.0 } else { 0.0 };
        if let Some(bed) = bed {
            self.uniform.grid = Vec4::new(bed.origin.x, bed.origin.y, 1.0 / bed.cell, 0.0);
        }
        self.ground = picture;
    }

    pub(crate) fn set_fill(&mut self, filled: Option<&Filled>, picture: Option<Handle<Image>>) {
        self.uniform.sheet.z = if filled.is_some() { 2.0 } else { 0.0 };
        if let Some(filled) = filled {
            self.uniform.grid = Vec4::new(filled.origin.x, filled.origin.y, 1.0 / filled.cell, 0.0);
        }
        self.ground = picture;
    }
}

impl MaterialExtension for WaterSurface {
    /// The swell moves the sheet's vertices.
    fn vertex_shader() -> ShaderRef {
        "embedded://bevy_water2/water.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_water2/water.wesl".into()
    }

    /// Not in the depth prepass: the depth under the water is what the
    /// prepass has to hold for the water to read.
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// The material of water that is thrown about, on any mesh: see
/// [`white_water`].
pub type WhiteWaterMaterial = ExtendedMaterial<StandardMaterial, WhiteWater>;

/// The part of [`WhiteWaterMaterial`] that says where the water is clear
/// and where it is foam. It reads how fast each vertex moves from the
/// alpha of the mesh's vertex colour, 0 (still) to 1 (as fast as it gets).
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct WhiteWater {
    #[uniform(100)]
    uniform: WhiteWaterUniform,
}

#[derive(Clone, Copy, Default, Debug, ShaderType)]
struct WhiteWaterUniform {
    /// rgb: the water's own tint where it is clear.
    tint: Vec4,
    /// x, y: the speed shares between which broken water turns to foam.
    /// z: how rough foam is.
    foam: Vec4,
    /// x, y: how tightly the surface bends (1 over the radius, in metres)
    /// where foam begins and where it is full. z: the size of the foam's
    /// own pattern, in metres. w: how much small ripples tilt what is
    /// clear.
    broken: Vec4,
}

impl MaterialExtension for WhiteWater {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_water2/white_water.wesl".into()
    }
}

/// A material for water that is thrown about (a simulated flood, a fall):
/// clear and glossy, with `tint` in it, and white foam where its surface is
/// broken (spray, crests, the edges of sheets) and it is moving fast.
/// `foam_from` and `foam_to` are the speeds, as shares of the fastest (the
/// vertex colour's alpha), between which broken water turns white: below
/// the first it is clear however broken.
///
/// Speed alone does not make foam: in a burst nearly all of the water is
/// fast, and all of it white is milk.
pub fn white_water(tint: Color, foam_from: f32, foam_to: f32) -> WhiteWaterMaterial {
    let tint = tint.to_linear();
    WhiteWaterMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.06,
            metallic: 0.0,
            reflectance: 0.35,
            specular_transmission: 0.97,
            ior: 1.33,
            // A sheet of thrown water is thin.
            thickness: 0.15,
            // A simulated surface has no inside and outside to speak of.
            double_sided: true,
            cull_mode: None,
            ..default()
        },
        extension: WhiteWater {
            uniform: WhiteWaterUniform {
                tint: Vec4::new(tint.red, tint.green, tint.blue, 1.0),
                foam: Vec4::new(foam_from, foam_to.max(foam_from + 1e-3), 0.65, 0.0),
                // Foam from a bend of 12 cm radius, all of it at 3 cm; a
                // pattern 25 cm across; ripples that tilt the surface by a
                // sixth.
                broken: Vec4::new(8.0, 32.0, 0.25, 0.3),
            },
        },
    }
}

/// The steepest a ripple gets, as a slope, with [`Water::waves`] at 1.
const STEEPEST: f32 = 0.22;
/// How far a ripple at its steepest pushes the mirror picture, as a share
/// of the picture's width.
const MIRROR_PUSH: f32 = 0.08;

/// The most cells a sheet's mesh has along a side.
const MOST_CELLS: u32 = 400;

/// How many cells the sheet's mesh needs along its longer side: one for a
/// level sheet, and five to the shortest wave that moves the surface.
fn cells(water: &Water) -> u32 {
    let swell = Swell::of(water);
    if swell.is_level() {
        return 1;
    }
    let cell = swell.shortest_carried() / 5.0;
    ((water.size.max_element() / cell).ceil() as u32).clamp(1, MOST_CELLS)
}

fn uniform(water: &Water, mirrored: bool) -> WaterUniform {
    let swell = Swell::of(water);
    WaterUniform {
        waves: swell
            .waves
            .map(|wave| Vec4::new(wave.towards.x, wave.towards.y, wave.number, wave.height)),
        turning: swell
            .waves
            .map(|wave| Vec4::new(wave.sharp, wave.speed, wave.phase, wave.reach)),
        sheet: Vec4::new(
            water.size.x * 0.5,
            water.size.y * 0.5,
            0.0,
            water.swell.max(0.0),
        ),
        grid: Vec4::ZERO,
        rings: [Vec4::ZERO; rings::RINGS],
        flow: Vec4::new(
            water.flow.x,
            water.flow.y,
            water.wave_length.max(0.05),
            water.waves.clamp(0.0, 1.0) * STEEPEST,
        ),
        look: Vec4::new(
            water.foam.clamp(0.0, 1.0),
            water.rain.clamp(0.0, 1.0),
            if mirrored { 1.0 } else { 0.0 },
            MIRROR_PUSH,
        ),
        body: {
            let color = water.color.to_linear();
            Vec4::new(color.red, color.green, color.blue, water.clarity.max(0.01))
        },
    }
}

fn surface(water: &Water) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        // The ripples are in the normal; between them water is smooth.
        perceptual_roughness: 0.05,
        metallic: 0.0,
        // Water reflects 2% head on.
        reflectance: 0.35,
        specular_transmission: 1.0,
        ior: 1.33,
        // The shader puts the real depth here where it has one.
        thickness: water.clarity,
        attenuation_color: water.color,
        attenuation_distance: water.clarity.max(0.01),
        // Seen from under it too: a camera can go below the surface.
        double_sided: true,
        cull_mode: None,
        ..default()
    }
}

/// The ripple texture, shared by all water.
#[derive(Resource)]
pub(crate) struct Ripples(Handle<Image>);

fn make_ripples(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    commands.insert_resource(Ripples(images.add(ripples::image())));
}

/// How far past its edges an endless sheet is drawn, as a multiple of its
/// longer side and in metres at least: past any far plane.
const ENDLESS_TIMES: f32 = 60.0;
const ENDLESS_METRES: f32 = 40_000.0;

/// A sheet's mesh: a grid of points in its own X and Z, facing up, and for
/// an endless sheet a skirt from its edge to far away. The shader moves the
/// grid; the skirt's far edge it leaves where it is.
fn sheet(shape: Shape) -> Mesh {
    let (wide, long) = (shape.points.x.max(2), shape.points.y.max(2));
    let half = shape.span * 0.5;
    let mut positions = Vec::with_capacity((wide * long) as usize);
    let mut uvs = Vec::with_capacity(positions.capacity());
    for z in 0..long {
        for x in 0..wide {
            let share = Vec2::new(x as f32 / (wide - 1) as f32, z as f32 / (long - 1) as f32);
            let at = -half + shape.span * share;
            positions.push([at.x, 0.0, at.y]);
            // Water that fills reads its cell by this: the middle of the
            // cell each point stands for.
            uvs.push(if shape.fills {
                [
                    (x as f32 + 0.5) / shape.points.x as f32,
                    (z as f32 + 0.5) / shape.points.y as f32,
                ]
            } else {
                [share.x, share.y]
            });
        }
    }
    let mut indices = Vec::with_capacity(((wide - 1) * (long - 1) * 6) as usize);
    for z in 0..long - 1 {
        for x in 0..wide - 1 {
            let near = z * wide + x;
            let far = near + wide;
            indices.extend([near, far, far + 1, near, far + 1, near + 1]);
        }
    }
    if shape.endless {
        // The grid's edge, once round, and the same points far out.
        let mut edge: Vec<u32> = (0..wide).collect();
        edge.extend((1..long).map(|z| z * wide + wide - 1));
        edge.extend((0..wide - 1).rev().map(|x| (long - 1) * wide + x));
        edge.extend((1..long - 1).rev().map(|z| z * wide));
        let far = (ENDLESS_TIMES * shape.span.max_element()).max(ENDLESS_METRES)
            / half.max_element().max(1e-3);
        let first = positions.len() as u32;
        for point in &edge {
            let [x, _, z] = positions[*point as usize];
            positions.push([x * far, 0.0, z * far]);
            uvs.push(uvs[*point as usize]);
        }
        let count = edge.len() as u32;
        for index in 0..count {
            let next = (index + 1) % count;
            let (inner, inner_next) = (edge[index as usize], edge[next as usize]);
            let (outer, outer_next) = (first + index, first + next);
            indices.extend([inner, outer, outer_next, inner, outer_next, inner_next]);
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(
        Mesh::ATTRIBUTE_NORMAL,
        vec![[0.0, 1.0, 0.0]; positions.len()],
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_indices(Indices::U32(indices))
}

/// Gives a [`Water`] its mesh and material, and keeps them as it changes.
#[allow(clippy::type_complexity)]
fn build(
    mut commands: Commands,
    ripples: Option<Res<Ripples>>,
    mut waters: Query<
        (
            Entity,
            &Water,
            Option<&Fills>,
            Option<&mut Built>,
            Option<&MeshMaterial3d<WaterMaterial>>,
        ),
        Or<(Changed<Water>, Changed<Fills>, Without<Built>)>,
    >,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    let Some(ripples) = ripples else {
        return;
    };
    for (entity, water, fills, built, material) in &mut waters {
        let shape = Shape::of(water, fills);
        match (built, material) {
            (Some(mut built), Some(material)) => {
                if built.was == *water && built.shape == shape {
                    continue;
                }
                if built.shape != shape {
                    commands
                        .entity(entity)
                        .insert(Mesh3d(meshes.add(sheet(shape))));
                    built.shape = shape;
                }
                if let Some(mut material) = materials.get_mut(&material.0) {
                    material.base = surface(water);
                    material.extension.set_water(water);
                }
                built.was = water.clone();
            }
            _ => {
                let material = materials.add(WaterMaterial {
                    base: surface(water),
                    extension: WaterSurface {
                        uniform: uniform(water, false),
                        ripples: ripples.0.clone(),
                        mirror: None,
                        ground: None,
                    },
                });
                commands.entity(entity).insert((
                    Mesh3d(meshes.add(sheet(shape))),
                    MeshMaterial3d(material),
                    NotShadowCaster,
                    // The shader moves the sheet out of the flat box its
                    // mesh has.
                    NoFrustumCulling,
                    Rings::default(),
                    Built {
                        shape,
                        was: water.clone(),
                    },
                ));
            }
        }
    }
}

/// The ripple texture: a sum of waves whose lengths divide the tile, so it
/// repeats without a seam.
mod ripples {
    use super::*;

    pub(super) const SIZE: usize = 256;
    const WAVES: usize = 48;

    /// A wave: how many times it crosses the tile each way, how high it is
    /// and where it starts.
    struct Wave {
        across: Vec2,
        height: f32,
        phase: f32,
    }

    fn waves() -> Vec<Wave> {
        // A fixed seed: the water is the same on every run.
        let mut state = 0x2545_f491u32;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        (0..WAVES)
            .map(|index| {
                // From one crossing of the tile to twenty: the long ones
                // carry the shape, the short ones the sparkle.
                let length = 1.0 + 19.0 * (index as f32 / (WAVES - 1) as f32).powf(1.6);
                let angle = random() * core::f32::consts::TAU;
                let across = Vec2::new(
                    (angle.cos() * length).round(),
                    (angle.sin() * length).round(),
                );
                let across = if across == Vec2::ZERO {
                    Vec2::X
                } else {
                    across
                };
                Wave {
                    across,
                    height: across.length().powf(-1.4),
                    phase: random() * core::f32::consts::TAU,
                }
            })
            .collect()
    }

    /// The height and its slopes at `at` (0 to 1 across the tile).
    fn sample(waves: &[Wave], at: Vec2) -> (f32, Vec2) {
        let mut height = 0.0;
        let mut slope = Vec2::ZERO;
        for wave in waves {
            let angle = core::f32::consts::TAU * wave.across.dot(at) + wave.phase;
            height += wave.height * angle.sin();
            slope += wave.across * (wave.height * angle.cos());
        }
        (height, slope)
    }

    /// How many bubbles the foam's lace has along the tile's side.
    const BUBBLES: i32 = 12;

    /// Where the bubble of a cell of the lace has its middle, in cells. The
    /// cells repeat with the tile.
    fn bubble(cell: IVec2) -> Vec2 {
        let wrapped = IVec2::new(cell.x.rem_euclid(BUBBLES), cell.y.rem_euclid(BUBBLES));
        let mut state = (wrapped.x as u32).wrapping_mul(0x9e37_79b9)
            ^ (wrapped.y as u32).wrapping_mul(0x85eb_ca6b)
            ^ 0x27d4_eb2f;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        cell.as_vec2() + Vec2::new(random(), random())
    }

    /// Foam's lace at `at` (0 to 1 across the tile): 1 on the films between
    /// bubbles, falling to 0 in the middle of each. The films are where a
    /// point is as near to a second bubble as to the nearest.
    pub(super) fn lace(at: Vec2) -> f32 {
        let scaled = at * BUBBLES as f32;
        let cell = scaled.floor().as_ivec2();
        let (mut nearest, mut next) = (f32::MAX, f32::MAX);
        for dz in -1..=1 {
            for dx in -1..=1 {
                let distance = bubble(cell + IVec2::new(dx, dz)).distance(scaled);
                if distance < nearest {
                    next = nearest;
                    nearest = distance;
                } else if distance < next {
                    next = distance;
                }
            }
        }
        1.0 - ((next - nearest) / 0.7).clamp(0.0, 1.0)
    }

    /// Slopes in red and green (0.5 is level), height in blue, the foam's
    /// lace in alpha, with every mip down to one texel.
    pub(super) fn image() -> Image {
        let waves = waves();
        let texels: Vec<(f32, Vec2)> = (0..SIZE * SIZE)
            .map(|index| {
                let at = Vec2::new((index % SIZE) as f32, (index / SIZE) as f32) / SIZE as f32;
                sample(&waves, at)
            })
            .collect();
        let steepest = texels
            .iter()
            .map(|(_, slope)| slope.abs().max_element())
            .fold(1e-6, f32::max);
        let (low, high) = texels
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), texel| {
                (low.min(texel.0), high.max(texel.0))
            });
        let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut level: Vec<[u8; 4]> = texels
            .iter()
            .enumerate()
            .map(|(index, (height, slope))| {
                let at = Vec2::new((index % SIZE) as f32, (index / SIZE) as f32) / SIZE as f32;
                [
                    byte(0.5 + 0.5 * slope.x / steepest),
                    byte(0.5 + 0.5 * slope.y / steepest),
                    byte((height - low) / (high - low)),
                    byte(lace(at)),
                ]
            })
            .collect();

        let mut data = Vec::with_capacity(SIZE * SIZE * 4 * 4 / 3 + 4);
        let mut side = SIZE;
        let mut levels = 0;
        loop {
            data.extend(level.iter().flatten());
            levels += 1;
            if side == 1 {
                break;
            }
            let half = side / 2;
            level = (0..half * half)
                .map(|index| {
                    let (x, y) = (index % half * 2, index / half * 2);
                    let mut sum = [0u32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let texel = level[(y + dy) * side + x + dx];
                        for channel in 0..4 {
                            sum[channel] += texel[channel] as u32;
                        }
                    }
                    sum.map(|channel| ((channel + 2) / 4) as u8)
                })
                .collect();
            side = half;
        }

        // `Image::new` takes one level of texels; this has them all.
        let mut image = Image::new_uninit(
            Extent3d {
                width: SIZE as u32,
                height: SIZE as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.data = Some(data);
        image.texture_descriptor.mip_level_count = levels;
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            mipmap_filter: ImageFilterMode::Linear,
            ..ImageSamplerDescriptor::linear()
        });
        image
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_ripples_tile() {
            let waves = waves();
            for at in [Vec2::new(0.13, 0.71), Vec2::new(0.5, 0.02)] {
                let (height, slope) = sample(&waves, at);
                for step in [Vec2::X, Vec2::Y, Vec2::ONE] {
                    let (again, slope_again) = sample(&waves, at + step);
                    assert!((height - again).abs() < 1e-3, "{height} {again}");
                    assert!((slope - slope_again).length() < 1e-2);
                }
            }
        }

        #[test]
        fn the_texture_has_every_mip_and_uses_its_range() {
            let image = image();
            assert_eq!(image.texture_descriptor.mip_level_count, 9);
            let data = image.data.as_ref().unwrap();
            // 256^2 + 128^2 + ... + 1 texels of four bytes.
            assert_eq!(data.len(), 87381 * 4);
            let top = &data[..SIZE * SIZE * 4];
            for channel in 0..3 {
                let values = top.iter().skip(channel).step_by(4);
                let (low, high) = values.fold((255u8, 0u8), |(low, high), value| {
                    (low.min(*value), high.max(*value))
                });
                assert!(low < 40 && high > 215, "channel {channel}: {low} to {high}");
            }
            // The lace uses its range too, and repeats with the tile.
            let films = top.iter().skip(3).step_by(4);
            let (thin, thick) = films.fold((255u8, 0u8), |(low, high), value| {
                (low.min(*value), high.max(*value))
            });
            assert!(thin < 40 && thick > 235, "lace: {thin} to {thick}");
            for at in [Vec2::new(0.13, 0.71), Vec2::new(0.999, 0.02)] {
                for step in [Vec2::X, Vec2::Y, Vec2::ONE] {
                    assert!((lace(at) - lace(at + step)).abs() < 1e-3);
                }
            }
            // The last mip is the level surface.
            let last = &data[data.len() - 4..];
            assert!((last[0] as i32 - 128).abs() <= 2 && (last[1] as i32 - 128).abs() <= 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_surface_is_water() {
        let water = Water::default();
        let material = surface(&water);
        assert_eq!(material.ior, 1.33);
        assert_eq!(material.specular_transmission, 1.0);
        assert_eq!(material.attenuation_distance, water.clarity);
        let still = uniform(
            &Water {
                waves: 0.0,
                ..default()
            },
            false,
        );
        assert_eq!(still.flow.w, 0.0);
        assert_eq!(uniform(&water, true).look.z, 1.0);
    }

    #[test]
    fn a_level_sheet_is_one_cell_and_a_swell_has_a_mesh_to_carry_it() {
        let level = Water::default();
        assert_eq!(cells(&level), 1);
        assert!(
            uniform(&level, false)
                .waves
                .iter()
                .all(|wave| wave.w == 0.0)
        );
        let sea = Water {
            size: Vec2::new(60.0, 30.0),
            swell: 0.8,
            swell_length: 12.0,
            ..default()
        };
        // The shortest wave that moves the surface is 3.24 m: five cells to
        // it, over 60 m.
        assert_eq!(cells(&sea), 93);
        let shape = Shape::of(&sea, None);
        assert_eq!(shape.points, UVec2::splat(94));
        assert_eq!(sheet(shape).count_vertices(), 94 * 94);
        let wide = Water {
            size: Vec2::splat(5000.0),
            ..sea.clone()
        };
        assert_eq!(cells(&wide), MOST_CELLS);
        let sent = uniform(&sea, false);
        assert!(sent.waves[0].w > sent.waves[1].w && sent.waves[7].w > 0.0);
        assert!(sent.turning[0].y < sent.turning[7].y);
        assert_eq!(sent.sheet, Vec4::new(30.0, 15.0, 0.0, 0.8));
    }

    #[test]
    fn an_endless_sheet_has_a_skirt_and_filling_water_a_point_to_a_cell() {
        let pond = Water {
            size: Vec2::new(8.0, 4.0),
            ..default()
        };
        let level = Shape::of(&pond, None);
        assert_eq!(sheet(level).count_vertices(), 4);
        // Round a sheet of four points there are four more, far out.
        let endless = sheet(Shape {
            endless: true,
            ..level
        });
        assert_eq!(endless.count_vertices(), 8);
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
            endless.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("no positions");
        };
        let farthest = positions.iter().map(|at| at[0].abs()).fold(0.0, f32::max);
        assert!(farthest >= ENDLESS_METRES);
        assert!(positions.iter().all(|at| at[1] == 0.0));

        // Water that fills: cells of 5 cm for the longer side over 160.
        let fills = Fills::default();
        let filling = Shape::of(&pond, Some(&fills));
        assert_eq!(filling.points, UVec2::new(160, 80));
        assert!((filling.span - Vec2::new(7.95, 3.95)).length() < 1e-4);
        // The grid the simulation makes over the same sheet has as many
        // cells as the mesh has points.
        let cell = fills.cell_for(pond.size);
        let bed = Bed::empty(Vec2::ZERO, pond.size, 0.0, cell);
        assert_eq!(bed.size, filling.points);
    }

    #[test]
    fn what_the_plugin_found_out_stays_when_the_settings_change() {
        let water = Water::default();
        let mut surface = WaterSurface {
            uniform: uniform(&water, false),
            ripples: Handle::default(),
            mirror: None,
            ground: None,
        };
        let bed = Bed::empty(Vec2::new(3.0, 4.0), Vec2::splat(10.0), 0.3, 0.5);
        surface.set_bed(Some(&bed), Some(Handle::default()));
        surface.set_mirror(Some(Handle::default()));
        surface.set_water(&Water { rain: 1.0, ..water });
        assert_eq!(surface.uniform.look.y, 1.0);
        assert_eq!(surface.uniform.look.z, 1.0);
        assert_eq!(surface.uniform.sheet.z, 1.0);
        assert_eq!(surface.uniform.grid, Vec4::new(-2.0, -1.0, 2.0, 0.0));
    }
}
