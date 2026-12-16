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
//! - **Foam** where the water meets something, in streaks on a current, on
//!   breaking crests and behind them, and along a shore: closed and white
//!   where it is new, lace where it is old.
//! - **Rain**: rings, as many as [`Water::rain`] says.
//! - **A mirror.** With [`Water::reflect`], what is above the water is drawn
//!   a second time from under it ([`mirror`]) and the surface shows that
//!   picture: the arcade over a flooded court, not just the sky.
//! - **Other liquids.** A [`Liquid`] is a preset of all of the above and
//!   more: tinted water (emerald, diamond blue), a swamp with scum on it,
//!   poison that froths green and bubbles, lava with a glowing crust
//!   ([`liquid`]).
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
    camera::visibility::{NoFrustumCulling, RenderLayers},
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    light::NotShadowCaster,
    mesh::{Indices, PrimitiveTopology},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    prelude::*,
    render::render_resource::{
        AsBindGroup, AsBindGroupShaderType, Extent3d, ShaderType, TextureDimension, TextureFormat,
    },
    shader::ShaderRef,
};

pub mod bed;
pub mod fill;
mod foam;
pub mod liquid;
pub mod mirror;
pub mod rings;
pub mod swell;
pub mod under;

pub use bed::{Bed, BedGiven, NotBed};
pub use fill::{Filled, Fills, Spring};
pub use liquid::Liquid;
pub use mirror::{MirrorCamera, WaterViewer};
pub use rings::{Rings, Splash, Stirs, Wanders};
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
            .init_resource::<WaterLayer>()
            .add_systems(Startup, make_ripples)
            .add_systems(
                Update,
                (
                    build,
                    bed::survey,
                    bed::hand_given,
                    fill::run,
                    mirror::maintain,
                    rings::wander,
                    swell::float,
                    rings::stir,
                    under::submerge,
                    liquid::light_glowing_sheets,
                )
                    .chain()
                    .in_set(WaterSystems),
            );
    }
}

/// The render layer the water is drawn on. A mirror stands under the water
/// ([`mirror`]) and must not see the water's own underside, which would
/// cover all it is there to show, so the water has a layer of its own: the
/// [`WaterViewer`] is given it, the mirror is not. Another camera that should
/// see water needs it in its `RenderLayers` too. Layer 9 unless the app
/// inserts its own.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterLayer(pub usize);

impl Default for WaterLayer {
    fn default() -> Self {
        Self(9)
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
    /// How much of the mirror picture the surface shows, 0 to 1: at 1 the
    /// scene is reflected as glancing water reflects it, at 0 the surface
    /// shows the sky's light only, as with no mirror (which is still drawn
    /// while [`Water::reflect`] is on).
    pub reflection: f32,
    /// How much foam lies where the water meets something (a wall, a post,
    /// a sloping bank), 0 to 1 and over. 0.8 is a thin white line.
    pub edge_foam: f32,
    /// How far under the surface something has to come for that foam to
    /// show, in metres. The line breathes a little with the ripples and
    /// the clock, so it is not a painted stripe.
    pub edge_foam_depth: f32,
    /// How much foam a wave leaves on a shore ([`Water::shore`]): where it
    /// is as high as the water is deep, and the wash up a beach and back.
    /// 1 as it comes; 0 none.
    pub shore_foam: f32,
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
    /// How fast the water's clock runs: the swell, the ripples and the foam's drift, 1 as
    /// nature has them. At 2 the sea is livelier; much past 3 it looks like a film run fast
    /// (a deep-water wave goes as the root of gravity, so twice the clock looks like four
    /// times the gravity). Rings of rain and of things that fall in keep the real clock.
    pub pace: f32,
    /// How rough the surface is between its ripples, 0 (glass) to 1 (matt): it blurs the
    /// sun's glint and, past 0.1, the mirror picture.
    pub roughness: f32,
    /// How much it bends what is seen through it, and so how much it reflects head on
    /// ([`liquid::head_on`]): 1.33 is water's 2%, 1.6 molten glass or rock.
    pub ior: f32,
    /// How thick it is, 0 (water) to 1 (molten rock): the swell's shorter waves and the
    /// finer ripples die in it, the swell runs slower, rings and rain move it less, and
    /// bubbles rise slowly.
    pub viscosity: f32,
    /// The colour of its foam, white for water: the lace takes the water's own colour as
    /// well.
    pub foam_color: Color,
    /// How bright the light it gives off is where it is hottest, in nits (an emissive
    /// surface's unit, through the camera's exposure). 0: it does not glow.
    pub glow: f32,
    /// The colour of that light where [`Water::temperature`] is 0.
    pub glow_color: Color,
    /// It glows as a body this hot does, in kelvin: the middles of its cracks at this,
    /// yellow-orange at 1400 and over, their edges cooler and dull red. 0: in
    /// [`Water::glow_color`].
    pub temperature: f32,
    /// How much of the surface a crust covers, 0 (none) to 1: plates that float on it
    /// and drift with the flow, with the liquid (and its glow) in the cracks between them.
    /// Waves pull the cracks open; more of it gathers along a bank. Cooled rock on lava,
    /// scum on a swamp.
    pub crust: f32,
    /// How wide a plate of the crust is, in metres.
    pub crust_size: f32,
    /// The colour of the crust.
    pub crust_color: Color,
    /// How many bubbles rise in it and burst, 0 (none) to 1 (it boils). Through a crust
    /// they break it, and a hot liquid glows where they did.
    pub bubbles: f32,
    /// How wide a bubble grows before it bursts, in metres.
    pub bubble_size: f32,
    /// How much hot air over it wavers what is seen of the surface, 0 to 1.
    pub shimmer: f32,
    /// What its shallows look like: the water's own colour goes from this where it is
    /// shallow to [`Water::color`] over [`Water::clarity`] of depth. `None`: the same
    /// colour at every depth.
    pub shallow_color: Option<Color>,
    /// How much fine matter (silt, rock flour, mud) hangs in it, 0 to 1: its own colour
    /// shows through even a little of it, milky, and the sun's lines on its bed go.
    pub silt: f32,
    /// A thin film on its surface (oil), 0 to 1: rainbow colours that swirl with it and
    /// change with the angle it is seen at.
    pub sheen: f32,
    /// How much of a metal it is, 0 to 1: a metal reflects most of the light head on,
    /// in its own colour.
    pub metallic: f32,
    /// A rim where it meets something (congealed blood, tar thickened at its edge, a
    /// hot spring's mineral crust), in metres out from the edge. 0: none. It needs the
    /// camera's depth prepass, as the edge's foam does.
    pub rim: f32,
    /// The colour of that rim.
    pub rim_color: Color,
    /// How much of the surface slag covers, 0 to 1: lumpy islands, over any crust, that
    /// drift slower than the liquid and break up. They do not glow.
    pub slag: f32,
    /// How wide an island of slag is, in metres.
    pub slag_size: f32,
    /// The colour of the slag.
    pub slag_color: Color,
    /// The shape its surface takes of itself ([`Form`]): water's ripples, or the lumps
    /// of mud, the swells of tar, the folds of oil, the ropes of lava. Any form but
    /// [`Form::Ripples`] moves the sheet's vertices by [`Water::relief`].
    pub form: Form,
    /// How high that form stands, crest over hollow, in metres. 0: flat.
    pub relief: f32,
    /// How wide one of its features is (a lump, a fold, a rope), in metres.
    pub relief_size: f32,
    /// How fast the form changes, 1 as its kind has it; it also goes with
    /// [`Water::pace`]. The flow carries it at the flow's own speed.
    pub relief_speed: f32,
    /// How long the trail a thing leaves as it moves through it ([`Stirs`]) holds,
    /// in seconds, 0 to 7: the liquid is pushed aside where it went (a furrow in mud,
    /// a fold in oil, the crust of lava opened and glowing, a darker wake in blood) and
    /// closes up over that time. 0: none, only the rings water has.
    pub trail: f32,
}

/// The shape a liquid's surface takes of itself, besides the swell. Every
/// form but [`Form::Ripples`] is a height field that moves the sheet's
/// vertices (its mesh is made fine enough) and shades it, darker in its
/// hollows and glossier on its crests. [`WaterLevel`] and [`Floats`] do not
/// know it: it is centimetres, and they answer for the swell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Form {
    /// Water's: ripples in the shading only, and the swell. Plain water
    /// takes no other path.
    #[default]
    Ripples,
    /// Thick soft lumps, nearly still, settling slowly (mud).
    Lumps,
    /// Smooth heavy swells, very slow (tar, molten metal).
    Swells,
    /// Folds and swirls that the flow carries and turns (oil).
    Folds,
    /// Ropy folds across the flow and broad upwellings (lava).
    Ropes,
    /// Nearly still, a little slow motion (blood).
    Still,
}

impl Form {
    /// Every form, in order.
    pub const ALL: [Form; 6] = [
        Form::Ripples,
        Form::Lumps,
        Form::Swells,
        Form::Folds,
        Form::Ropes,
        Form::Still,
    ];

    /// Its name, as a pack's manifest says it (`form = "lumps"`).
    pub fn name(self) -> &'static str {
        match self {
            Form::Ripples => "ripples",
            Form::Lumps => "lumps",
            Form::Swells => "swells",
            Form::Folds => "folds",
            Form::Ropes => "ropes",
            Form::Still => "still",
        }
    }

    /// The form of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|form| form.name() == name)
    }

    /// How the shader knows it: 0 for ripples, 1 and on for the others.
    fn index(self) -> f32 {
        Self::ALL.iter().position(|form| *form == self).unwrap_or(0) as f32
    }
}

impl Water {
    /// Whether its surface has a form that moves its vertices.
    pub fn has_relief(&self) -> bool {
        self.form != Form::Ripples && self.relief > 0.0
    }
}

impl Water {
    /// How high over its level something has to stand to be over the water
    /// and not ground under it ([`Bed::lip`]), in metres: a little more
    /// than its waves reach.
    pub fn lip(&self) -> f32 {
        self.swell.max(0.0) + if self.has_relief() { self.relief } else { 0.0 } + 0.25
    }
}

impl Default for Water {
    fn default() -> Self {
        Self {
            size: Vec2::splat(20.0),
            flow: Vec2::ZERO,
            // A pack's default too: a sheet that says nothing of its colour has this.
            color: Color::srgb(0.25, 0.44, 0.41),
            clarity: 1.2,
            waves: 0.35,
            wave_length: 1.6,
            foam: 0.5,
            rain: 0.0,
            reflect: true,
            reflection: 1.0,
            edge_foam: 0.8,
            edge_foam_depth: 0.1,
            shore_foam: 1.0,
            swell: 0.0,
            swell_length: 12.0,
            swell_towards: Vec2::X,
            chop: 0.7,
            shore: false,
            endless: false,
            pace: 1.0,
            roughness: 0.05,
            ior: 1.33,
            viscosity: 0.0,
            foam_color: Color::WHITE,
            glow: 0.0,
            glow_color: Color::srgb(1.0, 0.35, 0.05),
            temperature: 0.0,
            crust: 0.0,
            crust_size: 1.5,
            crust_color: Color::srgb(0.07, 0.06, 0.055),
            bubbles: 0.0,
            bubble_size: 0.3,
            shimmer: 0.0,
            shallow_color: None,
            silt: 0.0,
            sheen: 0.0,
            metallic: 0.0,
            rim: 0.0,
            rim_color: Color::srgb(0.12, 0.02, 0.02),
            slag: 0.0,
            slag_size: 0.8,
            slag_color: Color::srgb(0.2, 0.18, 0.17),
            form: Form::Ripples,
            relief: 0.0,
            relief_size: 1.0,
            relief_speed: 1.0,
            trail: 0.0,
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
/// The water's settings as the shader reads them (`water.wesl`).
pub struct WaterUniform {
    /// xy: the flow (world X and Z), m/s. z: the larger ripples' size, m.
    /// w: how steep the ripples are.
    flow: Vec4,
    /// x: foam, 0 to 1. y: rain, 0 to 1. z: 0 with no mirror picture, 1
    /// with one, 2 with one that has the sky drawn in it. w: how far ripples
    /// push the mirror picture about.
    look: Vec4,
    /// rgb: the colour of the water's own body. a: how far one sees into
    /// it, in metres.
    body: Vec4,
    /// x: how much of the mirror picture shows, 0 to 1. y: how much foam
    /// where the water meets something. z: how far under the surface that
    /// foam starts, in metres. w: how much foam a shore's waves leave.
    tune: Vec4,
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
    /// z: cells a metre. w: how fast the water's clock runs ([`Water::pace`]).
    grid: Vec4,
    /// rgb: the colour of its foam. a: how much it reflects head on.
    froth: Vec4,
    /// rgb: the colour of its light where it has no temperature. a: how
    /// bright that light is where it is hottest, in nits; 0 is no glow.
    glow: Vec4,
    /// What floats on it. rgb: its colour. a: how much of the surface it
    /// covers, 0 to 1.
    crust: Vec4,
    /// x: its temperature, in kelvin (0: its light is `glow`'s colour).
    /// y: how thick it is, 0 to 1. z: how wide a plate of its crust is, m.
    /// w: how much hot air over it wavers it, 0 to 1.
    liquid: Vec4,
    /// x: how many bubbles, 0 to 1. y: how wide one grows, m. z: how wide
    /// an island of slag is, m. w: how long a trail through it holds, s.
    bubbles: Vec4,
    /// rgb: the colour of its shallows. a: how wide the things that stir it
    /// are, m ([`rings`]; kept as the settings change).
    shallow: Vec4,
    /// x: its sheen, 0 to 1. y: its silt, 0 to 1. z: how wide its rim
    /// is, m. w: how much of a metal it is, 0 to 1.
    film: Vec4,
    /// rgb: the colour of its rim. a: unused.
    rim: Vec4,
    /// rgb: the colour of its slag. a: how much of the surface it covers.
    slag: Vec4,
    /// x: its form (0 ripples, 1 lumps, 2 swells, 3 folds, 4 ropes, 5 still).
    /// y: how high it stands, m. z: how wide a feature is, m. w: how fast
    /// it changes.
    form: Vec4,
    /// The rings on the water ([`rings`]). xy: the world X and Z of each
    /// one's middle. z: when it began. w: its strength; 0 is no ring.
    rings: [Vec4; rings::RINGS],
}

/// The part of [`WaterMaterial`] that is water.
///
/// It is bindless where `StandardMaterial` is, so water is drawn bindless as
/// Bevy draws the material it extends (as `bevy_textures`' `Laying` is): its
/// textures and sampler are then in binding arrays, and not in a shader
/// stage's directly bound slots (16 samplers on Apple's GPUs). Bound
/// directly, the ripples' sampler came after all of `StandardMaterial`'s,
/// which with the transmission textures is one more than Metal has: a pack
/// with water did not open on a Mac. Where the device has no binding arrays
/// both are bound as usual, at the bindings below.
///
/// The bindless index table (`water.wesl`'s `WaterIndices`) is at binding
/// 100 and the settings at 101: bindings only the bindless layout has, which
/// cannot meet `StandardMaterial`'s (0 to 10) or its own resources' bindless
/// indices (100 to 105, which are not bindings there).
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
#[data(100, WaterUniform, binding_array(101))]
#[bindless(index_table(range(100..106), binding(100)))]
pub struct WaterSurface {
    uniform: WaterUniform,
    /// Ripples: slopes in red and green, height in blue. It tiles.
    #[texture(101)]
    #[sampler(102)]
    ripples: Handle<Image>,
    /// What foam is drawn with: its lace, its body and its patches. It
    /// tiles, and is read with the ripples' sampler.
    #[texture(105)]
    foam: Handle<Image>,
    /// The scene above the water, from under it ([`mirror`]). It has no
    /// sampler of its own and is read with the ripples'. The ripples'
    /// sampler repeats, which the shader keeps from mattering by never
    /// reading the picture at its edge.
    #[texture(103)]
    pub(crate) mirror: Option<Handle<Image>>,
    /// What is under the sheet, cell by cell: the height of the ground
    /// ([`bed`]), or the water that fills it ([`fill`]). Never both, so one
    /// texture does for both. It is read texel by texel, in the vertex
    /// shader too, and has no sampler. Its 32-bit floats are kept as the
    /// bytes of eight-bit texels (`Rgba8Unorm`: one a float for a bed, four
    /// a cell for a filling), which the shader puts back together exactly:
    /// a texture of that format may sit in Bevy's binding arrays on every
    /// backend, where one of 32-bit floats needs a feature to.
    #[texture(104, visibility(vertex, fragment))]
    pub(crate) ground: Option<Handle<Image>>,
}

impl AsBindGroupShaderType<WaterUniform> for WaterSurface {
    fn as_bind_group_shader_type(
        &self,
        _: &bevy::render::render_asset::RenderAssets<bevy::render::texture::GpuImage>,
    ) -> WaterUniform {
        self.uniform
    }
}

impl WaterSurface {
    /// The mirror picture, and whether the sky is drawn in it (Bevy's
    /// atmosphere draws it with no coverage, so the shader cannot tell it
    /// from nothing by the picture alone).
    pub(crate) fn set_mirror(&mut self, picture: Option<Handle<Image>>, sky: bool) {
        self.uniform.look.z = match (&picture, sky) {
            (None, _) => 0.0,
            (Some(_), false) => 1.0,
            (Some(_), true) => 2.0,
        };
        self.mirror = picture;
    }

    /// What [`Self::set_mirror`] was last given: the picture, and whether
    /// the sky is in it.
    pub(crate) fn mirror_of(&self) -> (Option<&Handle<Image>>, bool) {
        (self.mirror.as_ref(), self.uniform.look.z > 1.5)
    }

    /// What the sheet's settings say, leaving what the plugin has found
    /// out for it (its mirror, its ground) as it is.
    fn set_water(&mut self, water: &Water) {
        let kept = self.uniform;
        self.uniform = uniform(water, kept.look.z > 0.5);
        self.uniform.look.z = kept.look.z;
        self.uniform.sheet.z = kept.sheet.z;
        self.uniform.grid = kept.grid.with_w(water.pace);
        self.uniform.rings = kept.rings;
        self.uniform.shallow.w = kept.shallow.w;
    }

    pub(crate) fn set_rings(&mut self, rings: &Rings) {
        self.uniform.rings = rings.list;
        self.uniform.shallow.w = rings.width;
    }

    pub(crate) fn set_bed(&mut self, bed: Option<&Bed>, picture: Option<Handle<Image>>) {
        self.uniform.sheet.z = if bed.is_some() { 1.0 } else { 0.0 };
        if let Some(bed) = bed {
            self.uniform.grid = Vec4::new(
                bed.origin.x,
                bed.origin.y,
                1.0 / bed.cell,
                self.uniform.grid.w,
            );
        }
        self.ground = picture;
    }

    pub(crate) fn set_fill(&mut self, filled: Option<&Filled>, picture: Option<Handle<Image>>) {
        self.uniform.sheet.z = if filled.is_some() { 2.0 } else { 0.0 };
        if let Some(filled) = filled {
            self.uniform.grid = Vec4::new(
                filled.origin.x,
                filled.origin.y,
                1.0 / filled.cell,
                self.uniform.grid.w,
            );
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
///
/// Bindless where `StandardMaterial` is, as [`WaterSurface`] is: bound
/// directly it would hold `StandardMaterial` to its directly bound samplers,
/// all sixteen Metal has.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
#[data(100, WhiteWaterUniform, binding_array(101))]
#[bindless(index_table(range(100..101), binding(100)))]
pub struct WhiteWater {
    uniform: WhiteWaterUniform,
}

impl AsBindGroupShaderType<WhiteWaterUniform> for WhiteWater {
    fn as_bind_group_shader_type(
        &self,
        _: &bevy::render::render_asset::RenderAssets<bevy::render::texture::GpuImage>,
    ) -> WhiteWaterUniform {
        self.uniform
    }
}

/// White water's settings as the shader reads them (`white_water.wesl`).
#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub struct WhiteWaterUniform {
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
    // A form that moves the surface: six cells to a feature of it.
    let form_cell = water
        .has_relief()
        .then(|| water.relief_size.max(0.05) / 6.0);
    if swell.is_level() && form_cell.is_none() {
        return 1;
    }
    let swell_cell = if swell.is_level() {
        f32::MAX
    } else {
        swell.shortest_carried() / 5.0
    };
    let cell = swell_cell.min(form_cell.unwrap_or(f32::MAX));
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
        grid: Vec4::new(0.0, 0.0, 0.0, water.pace),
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
        tune: Vec4::new(
            water.reflection.clamp(0.0, 1.0),
            water.edge_foam.max(0.0),
            water.edge_foam_depth.max(0.0),
            water.shore_foam.max(0.0),
        ),
        froth: {
            let color = water.foam_color.to_linear();
            Vec4::new(color.red, color.green, color.blue, head_on(water))
        },
        shallow: {
            let color = water.shallow_color.unwrap_or(water.color).to_linear();
            Vec4::new(color.red, color.green, color.blue, 0.0)
        },
        film: Vec4::new(
            water.sheen.clamp(0.0, 1.0),
            water.silt.clamp(0.0, 1.0),
            water.rim.max(0.0),
            water.metallic.clamp(0.0, 1.0),
        ),
        rim: {
            let color = water.rim_color.to_linear();
            Vec4::new(color.red, color.green, color.blue, 0.0)
        },
        slag: {
            let color = water.slag_color.to_linear();
            Vec4::new(
                color.red,
                color.green,
                color.blue,
                water.slag.clamp(0.0, 1.0),
            )
        },
        form: if water.has_relief() {
            Vec4::new(
                water.form.index(),
                water.relief.min(2.0),
                water.relief_size.max(0.05),
                water.relief_speed.max(0.0),
            )
        } else {
            Vec4::ZERO
        },
        glow: {
            let color = water.glow_color.to_linear();
            Vec4::new(color.red, color.green, color.blue, water.glow.max(0.0))
        },
        crust: {
            let color = water.crust_color.to_linear();
            Vec4::new(
                color.red,
                color.green,
                color.blue,
                water.crust.clamp(0.0, 1.0),
            )
        },
        liquid: Vec4::new(
            if water.temperature > 0.0 {
                water.temperature.clamp(500.0, 6600.0)
            } else {
                0.0
            },
            water.viscosity.clamp(0.0, 1.0),
            water.crust_size.max(0.05),
            water.shimmer.clamp(0.0, 1.0),
        ),
        bubbles: Vec4::new(
            water.bubbles.clamp(0.0, 1.0),
            water.bubble_size.max(0.01),
            water.slag_size.max(0.05),
            water.trail.clamp(0.0, rings::RING_LIFE),
        ),
    }
}

/// How much a liquid of index `ior` reflects head on, as a share of what
/// water does: 1 at water's 1.33 exactly, so water is as it always was.
fn head_on_share(ior: f32) -> f32 {
    liquid::head_on(ior) / liquid::head_on(1.33)
}

/// How much `water` reflects head on: 2% for water, by its index for
/// another liquid, and most of the light for a metal.
fn head_on(water: &Water) -> f32 {
    let liquid = head_on_share(water.ior) * 0.02;
    liquid + (0.75 - liquid) * water.metallic.clamp(0.0, 1.0)
}

fn surface(water: &Water) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        // The ripples are in the normal; between them water is smooth.
        perceptual_roughness: water.roughness.clamp(0.0, 1.0),
        metallic: water.metallic.clamp(0.0, 1.0),
        // Water reflects 2% head on; Bevy's reflectance goes as the root of
        // that.
        reflectance: 0.35 * head_on_share(water.ior).sqrt(),
        specular_transmission: 1.0,
        ior: water.ior.max(1.0),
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

/// The textures all water shares: the ripples, and what foam is drawn with.
#[derive(Resource)]
pub(crate) struct Ripples {
    ripples: Handle<Image>,
    foam: Handle<Image>,
}

fn make_ripples(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    commands.insert_resource(Ripples {
        ripples: images.add(ripples::image()),
        foam: images.add(mipped(foam::SIZE, foam::texels())),
    });
}

/// A square texture that tiles, from its top level of `side` by `side`
/// texels, with every mip down to one texel.
fn mipped(side: usize, mut level: Vec<[u8; 4]>) -> Image {
    let size = side as u32;
    let mut side = side;
    let mut data = Vec::with_capacity(side * side * 4 * 4 / 3 + 4);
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
            width: size,
            height: size,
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
        // Water is mostly seen at a low angle, where a texel is many times
        // longer on the screen than it is wide.
        anisotropy_clamp: 16,
        ..ImageSamplerDescriptor::linear()
    });
    image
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
    layer: Res<WaterLayer>,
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
                        ripples: ripples.ripples.clone(),
                        foam: ripples.foam.clone(),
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
                    RenderLayers::layer(layer.0),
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

    /// Slopes in red and green (0.5 is level), height in blue, with every
    /// mip down to one texel.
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
        let level: Vec<[u8; 4]> = texels
            .iter()
            .map(|(height, slope)| {
                [
                    byte(0.5 + 0.5 * slope.x / steepest),
                    byte(0.5 + 0.5 * slope.y / steepest),
                    byte((height - low) / (high - low)),
                    255,
                ]
            })
            .collect();
        mipped(SIZE, level)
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
    fn the_uniform_is_laid_out_as_the_shader_reads_it() {
        // The shader's struct, field by field, in order.
        let source = include_str!("water.wesl");
        let start = source.find("struct WaterUniform {").expect("the struct");
        let body = &source[start..start + source[start..].find("\n}").expect("its end")];
        let fields: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("//") && line.contains(':'))
            .filter_map(|line| line.split(':').next())
            .collect();
        assert_eq!(
            fields,
            [
                "flow", "look", "body", "tune", "waves", "turning", "sheet", "grid", "froth",
                "glow", "crust", "liquid", "bubbles", "shallow", "film", "rim", "slag", "form",
                "rings"
            ]
        );
        // And Rust's, by size: sixteen vec4s, two arrays of the waves and
        // one of the rings.
        let vec4 = 16u64;
        assert_eq!(
            WaterUniform::min_size().get(),
            vec4 * (16 + 2 * swell::WAVES as u64 + rings::RINGS as u64)
        );
        // In the same order: what is written for the GPU has each field
        // where the shader reads it.
        let made = uniform(&Liquid::Lava.water(), false);
        let mut buffer =
            bevy::render::render_resource::encase::UniformBuffer::new(Vec::<u8>::new());
        buffer.write(&made).unwrap();
        let bytes = buffer.into_inner();
        let read = |index: usize| {
            let float = |at: usize| {
                let at = index * 16 + at * 4;
                f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
            };
            Vec4::new(float(0), float(1), float(2), float(3))
        };
        let grid = 4 + 2 * swell::WAVES + 1;
        assert_eq!(read(2), made.body);
        assert_eq!(read(grid), made.grid);
        assert_eq!(
            [
                read(grid + 1),
                read(grid + 2),
                read(grid + 3),
                read(grid + 4),
                read(grid + 5)
            ],
            [made.froth, made.glow, made.crust, made.liquid, made.bubbles]
        );
        assert_eq!(
            [
                read(grid + 6),
                read(grid + 7),
                read(grid + 8),
                read(grid + 9),
                read(grid + 10)
            ],
            [made.shallow, made.film, made.rim, made.slag, made.form]
        );
    }

    #[test]
    fn a_liquid_is_sent_as_the_shader_reads_it() {
        // Water: white foam, 2% head on, no light, no crust, nothing thick,
        // no bubbles, no shimmer.
        let water = uniform(&Water::default(), false);
        assert_eq!(water.froth, Vec4::new(1.0, 1.0, 1.0, 0.02));
        assert_eq!(water.glow.w, 0.0);
        assert_eq!(water.crust.w, 0.0);
        assert_eq!(
            (water.liquid.x, water.liquid.y, water.liquid.w),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(water.bubbles.x, 0.0);
        let material = surface(&Water::default());
        assert_eq!(
            (
                material.perceptual_roughness,
                material.reflectance,
                material.ior
            ),
            (0.05, 0.35, 1.33)
        );

        let lava = Liquid::Lava.water();
        let sent = uniform(&lava, false);
        assert_eq!(
            sent.liquid,
            Vec4::new(1450.0, 1.0, lava.crust_size, lava.shimmer)
        );
        assert_eq!(sent.glow.w, lava.glow);
        assert_eq!(sent.crust.w, lava.crust);
        assert!(sent.froth.w > 0.04, "lava reflects more head on than water");
        assert_eq!(
            sent.bubbles,
            Vec4::new(lava.bubbles, lava.bubble_size, lava.slag_size, lava.trail)
        );
        // Water holds no trail; only rings.
        assert_eq!(water.bubbles.w, 0.0);
        assert_eq!(sent.slag.w, lava.slag);
        // Water's shallows are its depth's colour: one colour at every depth.
        assert_eq!(water.shallow.xyz(), water.body.xyz());
        assert_eq!(water.film, Vec4::new(0.0, 0.0, 0.0, 0.0));
        assert_eq!(water.slag.w, 0.0);
        // A metal reflects most of the light head on.
        let mercury = uniform(&Liquid::Mercury.water(), false);
        assert!(mercury.froth.w > 0.7 && mercury.film.w == 1.0);
        assert_eq!(surface(&Liquid::Mercury.water()).metallic, 1.0);
        let rock = surface(&lava);
        assert!(rock.reflectance > 0.35 && rock.perceptual_roughness == lava.roughness);

        // Kept to what the shader can use.
        let wild = uniform(
            &Water {
                crust: 3.0,
                viscosity: -1.0,
                shimmer: 9.0,
                temperature: 90_000.0,
                bubbles: 2.0,
                bubble_size: 0.0,
                crust_size: 0.0,
                glow: -5.0,
                ..default()
            },
            false,
        );
        assert_eq!(wild.crust.w, 1.0);
        assert_eq!(wild.liquid, Vec4::new(6600.0, 0.0, 0.05, 1.0));
        assert_eq!(wild.bubbles.xy(), Vec2::new(1.0, 0.01));
        assert_eq!(wild.glow.w, 0.0);
    }

    #[test]
    fn the_new_settings_leave_the_water_as_it_was() {
        let water = Water::default();
        let made = uniform(&water, true);
        assert_eq!(made.tune, Vec4::new(1.0, 0.8, 0.1, 1.0));
        let tuned = uniform(
            &Water {
                reflection: 2.0,
                edge_foam: 0.3,
                edge_foam_depth: -1.0,
                shore_foam: 0.0,
                ..water
            },
            true,
        );
        // Kept to what the shader can use.
        assert_eq!(tuned.tune, Vec4::new(1.0, 0.3, 0.0, 0.0));
    }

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
    fn a_form_has_a_mesh_to_stand_on_and_water_does_not() {
        // Water: one cell, and nothing sent for a form.
        assert_eq!(cells(&Water::default()), 1);
        assert_eq!(uniform(&Water::default(), false).form, Vec4::ZERO);
        // A form with no height is no form.
        let flat = Water {
            form: Form::Lumps,
            ..default()
        };
        assert!(!flat.has_relief() && cells(&flat) == 1);
        // Mud in a 6 m pool: six cells to a lump of half a metre.
        let mud = Water {
            size: Vec2::splat(6.0),
            ..Liquid::Mud.water()
        };
        assert_eq!(cells(&mud), 72);
        let sent = uniform(&mud, false).form;
        assert_eq!(
            sent,
            Vec4::new(1.0, mud.relief, mud.relief_size, mud.relief_speed)
        );
        assert_eq!(uniform(&Liquid::Lava.water(), false).form.x, 4.0);
        // A swell and a form together: the finer of the two.
        let heaving = Water {
            size: Vec2::splat(60.0),
            swell: 0.8,
            ..Liquid::Lava.water()
        };
        assert!(
            cells(&heaving)
                > cells(&Water {
                    form: Form::Ripples,
                    ..heaving.clone()
                })
        );
        assert!(mud.lip() > Water::default().lip());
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
            foam: Handle::default(),
            mirror: None,
            ground: None,
        };
        let bed = Bed::empty(Vec2::new(3.0, 4.0), Vec2::splat(10.0), 0.3, 0.5);
        surface.set_bed(Some(&bed), Some(Handle::default()));
        surface.set_mirror(Some(Handle::default()), false);
        let mut rings = Rings::default();
        rings.width = 0.6;
        surface.set_rings(&rings);
        surface.set_water(&Water {
            rain: 1.0,
            pace: 2.0,
            ..water
        });
        assert_eq!(surface.uniform.look.y, 1.0);
        assert_eq!(surface.uniform.look.z, 1.0);
        assert_eq!(surface.uniform.sheet.z, 1.0);
        // How wide the things that stir it are stays too.
        assert_eq!(surface.uniform.shallow.w, 0.6);
        // The ground's grid stays; its w is the water's pace, from the settings.
        assert_eq!(surface.uniform.grid, Vec4::new(-2.0, -1.0, 2.0, 2.0));
    }

    /// Water is drawn bindless where `StandardMaterial` is (Bevy makes an
    /// extended material bindless only where base and extension both are):
    /// bound directly, the ripples' sampler was one more than the sixteen
    /// Apple's GPUs bind directly, and a pack with water did not open on a Mac.
    #[test]
    fn water_is_bindless_where_standard_material_is() {
        assert!(StandardMaterial::bindless_slot_count().is_some());
        assert!(<WaterMaterial as AsBindGroup>::bindless_slot_count().is_some());
        assert!(<WhiteWaterMaterial as AsBindGroup>::bindless_slot_count().is_some());
    }

    /// The grid's floats are the bytes of eight-bit texels; water.wesl's
    /// `float_of` puts them back together from what the GPU reads (each byte
    /// over 255), exactly. The same arithmetic, here.
    #[test]
    fn a_grid_float_comes_back_exactly_from_its_texel() {
        for value in [0.0f32, -0.0, 1.0, -3.25, 1234.567, f32::MIN_POSITIVE, 6.02e23, -1e-30] {
            let bytes = value.to_le_bytes();
            let read: Vec<f32> = bytes.iter().map(|&byte| byte as f32 / 255.0).collect();
            let back: Vec<u32> = read.iter().map(|&unorm| (unorm * 255.0).round() as u32).collect();
            let bits = back[0] | (back[1] << 8) | (back[2] << 16) | (back[3] << 24);
            assert_eq!(f32::from_bits(bits).to_bits(), value.to_bits(), "{value}");
        }
    }
}
