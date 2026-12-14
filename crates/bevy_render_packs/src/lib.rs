//! Scene packs: a scene an application can show, as a folder with a manifest.
//!
//! A pack is a directory holding `pack.toml` and the assets it names. The
//! manifest is data: which files make the scene, where its cameras stand,
//! where its sun is, how far and how wide the view is. What draws it (the
//! camera's render features, the sky, the sun's light) is the application's
//! own pipeline, so a pack is added or dropped without a change to the
//! application's code. The demo of this workspace is built on nothing else:
//! it is one consumer of this crate, and a game can be another.
//!
//! Packs are found in two places under the folder that holds `assets/`:
//!
//! - `assets/packs/<id>/`: bundled with the application;
//! - `packs/<id>/`: installed afterwards (a download, or a development copy).
//!   These are read through the `packs://` asset source, which
//!   [`PacksPlugin`] registers.
//!
//! An installed pack replaces a bundled one of the same id.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_render_packs::{PacksPlugin, scan};
//!
//! let root = std::path::Path::new(".");
//! let (packs, problems) = scan(root);
//! App::new()
//!     .add_plugins(PacksPlugin) // before DefaultPlugins
//!     .add_plugins(DefaultPlugins);
//! // For each file of the pack to show:
//! // asset_server.load(format!("{}#Scene0", pack.asset(&file.path)))
//! # let _ = (packs, problems);
//! ```
//!
//! `docs/packs.md` has the manifest's fields.

pub mod install;
pub mod landscape;
pub mod optimize;

pub use landscape::{GroundLayer, GroundShape, GrowthSpec, RockSpec, SpeciesSpec, TerrainSpec};
pub mod pak;

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use serde::Deserialize;

/// Registers the `packs://` asset source: the folder where installed packs
/// are ([`installed_dir`]). Add it before `DefaultPlugins`.
pub struct PacksPlugin;

impl Plugin for PacksPlugin {
    fn build(&self, app: &mut App) {
        use bevy::asset::{AssetApp, io::AssetSourceBuilder};
        // A path that is not relative is taken as it is.
        let folder = packs_override().map_or_else(
            || SOURCE.to_string(),
            |folder| folder.to_string_lossy().into_owned(),
        );
        app.register_asset_source(SOURCE, AssetSourceBuilder::platform_default(&folder, None));
    }
}

/// The environment variable that names the folder of installed packs.
pub const PACKS_VARIABLE: &str = "BRT_PACKS";

fn packs_override() -> Option<PathBuf> {
    std::env::var_os(PACKS_VARIABLE)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
}

/// Where installed packs are: the folder `BRT_PACKS` names, or `packs` under
/// `root` (the folder that holds `assets/`).
///
/// A scene is gigabytes, and a machine has more than one build of a game on
/// it: a developer's tree, a package, the next package. With the variable
/// they share one folder of packs, and what one downloaded the others have.
pub fn installed_dir(root: &Path) -> PathBuf {
    packs_override().unwrap_or_else(|| root.join(SOURCE))
}

/// The manifest's file name in a pack's folder.
pub const MANIFEST: &str = "pack.toml";
/// The manifest format this build reads.
pub const FORMAT: u32 = 1;
/// The asset source installed packs are read through.
pub const SOURCE: &str = "packs";

/// `pack.toml`.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The manifest format, [`FORMAT`].
    pub format: u32,
    /// The pack's name on the command line and in the dev API: lower case
    /// letters, digits and dashes.
    pub id: String,
    /// The name the menus show.
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub summary: String,
    /// The pack's title picture, a file in its folder: what a list of packs
    /// shows it by.
    pub card: Option<String>,
    /// What a main menu says about the pack.
    #[serde(default)]
    pub page: Page,
    /// The SPDX name of the licence the pack's assets are under.
    pub license: String,
    /// Behaviour the pack's assets need beyond the manifest, by a name the
    /// application knows; empty when the manifest is the whole scene. An
    /// application refuses a pack whose profile it does not know.
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub view: View,
    #[serde(default)]
    pub sun: Sun,
    #[serde(default, rename = "file")]
    pub files: Vec<SceneFile>,
    #[serde(default, rename = "camera")]
    pub cameras: Vec<Camera>,
    /// Parts of the scene that are loaded with it and shown or hidden on
    /// demand: a scene's add-ons, each a [[file]] or several that name it.
    #[serde(default, rename = "layer")]
    pub layers: Vec<Layer>,
    /// Sheets of water in the scene: a pond, a canal, high water, a sea.
    #[serde(default, rename = "water")]
    pub water: Vec<WaterSheet>,
    /// What rides the water: nodes of the scene's files, by name.
    #[serde(default, rename = "float")]
    pub floats: Vec<Float>,
    /// Where water is let into a sheet that fills, or out of it.
    #[serde(default, rename = "spring")]
    pub springs: Vec<Spring>,
    /// Ground the engine makes ([`landscape`]).
    pub terrain: Option<TerrainSpec>,
    /// Plants the engine grows.
    #[serde(default, rename = "species")]
    pub species: Vec<SpeciesSpec>,
    /// Boulders the engine makes.
    #[serde(default, rename = "rock")]
    pub rocks: Vec<RockSpec>,
    /// Where the plants and boulders grow.
    #[serde(default, rename = "growth")]
    pub growth: Vec<GrowthSpec>,
    /// Geometry caches: meshes that are a different mesh every frame (a
    /// simulated flood, a collapse).
    #[serde(default, rename = "sequence")]
    pub sequences: Vec<Sequence>,
    /// Scatter: many copies of a few meshes (a forest, grass).
    #[serde(default, rename = "scatter")]
    pub scatters: Vec<ScatterEntry>,
    /// Lamps the scene file does not hold: a scene file has no area lights,
    /// and a lamp in a manifest can be read and changed without a modeller.
    #[serde(default, rename = "light")]
    pub lights: Vec<Light>,
    /// Decals: images laid on whatever surface is there.
    #[serde(default, rename = "decal")]
    pub decals: Vec<Decal>,
    /// What a material has that the scene file cannot say.
    #[serde(default, rename = "material")]
    pub materials: Vec<MaterialExtra>,
    /// Fog with depth in a part of the scene: the haze of a room, the mist
    /// over a pond.
    #[serde(default, rename = "fog")]
    pub fogs: Vec<Fog>,
    /// What the scene's cameras do to the picture.
    pub effects: Option<Effects>,
    /// Where the pack's files come from when they do not travel with the
    /// manifest ([`install`]).
    #[serde(default, rename = "source")]
    pub sources: Vec<Source>,
    /// What the scene needs of the machine, as published.
    pub needs: Option<Needs>,
    /// The variant offered to a machine that cannot hold the scene as
    /// published ([`optimize`]). A pack without one is installed one way.
    pub low_end: Option<LowEnd>,
}

/// What a main menu says about a pack: what a person reads before running
/// it. All of it is words and a picture; an application lays them out.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Page {
    /// One line under the pack's name: what it is for.
    pub tagline: String,
    /// What the scene is and how to use it, in a paragraph or two.
    pub about: String,
    /// What it demonstrates, a line each.
    pub demonstrates: Vec<String>,
    /// What running it tests, a line each: what a fault would show as, what
    /// its benchmark loads.
    pub tests: Vec<String>,
    /// The rendering features it uses, by name.
    pub features: Vec<String>,
    /// A second picture for the page, a file in the pack's folder.
    pub picture: Option<String>,
}

/// What a scene needs to run as it is published.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Needs {
    /// GPU memory in use with the scene up, in MiB, as measured.
    pub gpu_memory_mib: u32,
}

/// A pack's low-end variant: its textures reduced after the download.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LowEnd {
    /// The size, in pixels on the longer side, every larger texture of the
    /// scene is brought down to.
    pub texture_size: u32,
    /// GPU memory in use with the reduced scene up, in MiB, as measured.
    pub gpu_memory_mib: u32,
}

/// A part of the scene that can be shown or hidden while it runs. It is
/// loaded with the scene, so switching it is immediate.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// What `[[file]]` entries and the dev API name it by.
    pub id: String,
    /// The name the menus show.
    pub name: String,
    #[serde(default)]
    pub summary: String,
    /// Shown when the scene opens.
    #[serde(default)]
    pub on: bool,
    /// Its files are loaded with the scene, so that the first switch is as
    /// quick as every later one. A layer too heavy to hold in memory unasked
    /// says `false`, and is loaded when it is first switched on.
    #[serde(default = "Layer::default_preload")]
    pub preload: bool,
    /// Only for a GPU that runs the pack as published: a layer heavy enough
    /// that the GPUs the reduced variant is for cannot draw it at a rate
    /// worth showing. Elsewhere it is listed, and said not to be offered.
    #[serde(default)]
    pub full_only: bool,
}

impl Layer {
    fn default_preload() -> bool {
        true
    }
}

/// Scatter (placed by `bevy_render_scatter`): a table of copies
/// (`.scatter`) and the glTF file whose named meshes are copied.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScatterEntry {
    pub table: String,
    pub prototypes: String,
    /// The [`Layer`] it belongs to; without one it is always there.
    pub layer: Option<String>,
}

/// A geometry cache (`.geocache`, played by `bevy_render_geometry_cache`): a
/// mesh that is a different mesh every frame. It is in the scene's own
/// coordinates.
///
/// Its file may be missing where the pack is otherwise whole: a cache that
/// is not hosted anywhere yet is put in by hand. A layer whose cache is
/// missing is listed and said not to be installed.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sequence {
    pub path: String,
    /// The [`Layer`] it belongs to; without one it is always there.
    pub layer: Option<String>,
    /// How fast it plays against the speed it was made for.
    #[serde(default = "Sequence::default_speed")]
    pub speed: f32,
    /// It starts again when it ends, after `hold` seconds on its last frame.
    #[serde(default = "Sequence::default_repeat")]
    pub repeat: bool,
    #[serde(default = "Sequence::default_hold")]
    pub hold: f32,
}

impl Sequence {
    fn default_speed() -> f32 {
        1.0
    }

    fn default_repeat() -> bool {
        true
    }

    fn default_hold() -> f32 {
        2.0
    }
}

/// A sheet of water. It is not a file: the engine makes it. In a [`Layer`]
/// it is an add-on like any other (high water that can be let in and out);
/// without one it is part of the scene. With a `swell` its surface moves
/// about the height given; without one it is level. With `fills` it is not
/// a level sheet at all: it runs over the ground from the scene's
/// [`Spring`]s, and the height given is the highest it can stand.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WaterSheet {
    /// The [`Layer`] it belongs to; without one it is always there.
    pub layer: Option<String>,
    /// Its middle: x, the height of its surface, z.
    pub centre: [f32; 3],
    /// How wide (x) and how long (z) it is, in metres.
    pub size: [f32; 2],
    /// Which way and how fast it runs (x, z), in metres a second.
    #[serde(default)]
    pub flow: [f32; 2],
    /// What deep water looks like, as sRGB.
    #[serde(default = "WaterSheet::default_color")]
    pub color: [f32; 3],
    /// How far into it one sees, in metres.
    #[serde(default = "WaterSheet::default_clarity")]
    pub clarity: f32,
    /// How rough it is with ripples, 0 to 1.
    #[serde(default = "WaterSheet::default_waves")]
    pub waves: f32,
    /// When it appears it comes up from this far under its height, in
    /// metres, over `rise_seconds`. Both 0: it is there at once.
    #[serde(default)]
    pub rise_from: f32,
    #[serde(default)]
    pub rise_seconds: f32,
    /// How high its larger waves stand, trough to crest, in metres. 0: the
    /// surface is level.
    #[serde(default)]
    pub swell: f32,
    /// The length of the swell's longest wave, in metres.
    #[serde(default = "WaterSheet::default_swell_length")]
    pub swell_length: f32,
    /// Where the swell runs to (x, z). Only the direction counts.
    #[serde(default = "WaterSheet::default_swell_towards")]
    pub swell_towards: [f32; 2],
    /// How sharp the crests are, 0 (round) to 1.
    #[serde(default = "WaterSheet::default_chop")]
    pub chop: f32,
    /// The ground under it is read: its waves ease where it is shallow and
    /// foam washes its shore.
    #[serde(default)]
    pub shore: bool,
    /// It has no far edge: past its `size` it is drawn on to the horizon.
    #[serde(default)]
    pub endless: bool,
    /// It fills the ground under it from the scene's springs.
    #[serde(default)]
    pub fills: bool,
    /// For water that fills: the side of a cell of it, in metres. 0: a
    /// 160th of its longer side.
    #[serde(default)]
    pub cell: f32,
    /// For water that fills: the height it stands at when the scene opens.
    /// Without one it starts dry.
    pub filled_to: Option<f32>,
    /// Over ground the engine makes (`[terrain]`): the height of its level
    /// is this many metres over the ground at its centre, and `centre`'s
    /// height is not used. A pond in a hollow is so deep however the hills
    /// came out.
    pub above_ground: Option<f32>,
}

/// Lets water into a [`WaterSheet`] that fills, where it is; with a rate
/// under 0 it lets water out. With `every` it runs for a part of each turn
/// of that many seconds: from `from` to `until`.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Spring {
    /// The [`Layer`] it belongs to; without one it is always there. Its
    /// turns are counted from when it appears.
    pub layer: Option<String>,
    pub position: [f32; 3],
    /// Cubic metres a second.
    pub rate: f32,
    /// How far from its place it lets the water in, in metres.
    #[serde(default = "Spring::default_radius")]
    pub radius: f32,
    /// Seconds for one turn. 0: it runs all the time.
    #[serde(default)]
    pub every: f32,
    /// When in a turn it starts and stops, in seconds.
    #[serde(default)]
    pub from: f32,
    #[serde(default)]
    pub until: f32,
}

impl Spring {
    fn default_radius() -> f32 {
        0.5
    }

    /// Whether it runs `seconds` after the scene opened.
    pub fn runs(&self, seconds: f32) -> bool {
        if self.every <= 0.0 {
            return true;
        }
        let turn = seconds.rem_euclid(self.every);
        turn >= self.from && turn < self.until
    }
}

/// Nodes of the scene's files that ride the water: each is set on the
/// surface of the [`WaterSheet`] it is over and leans with it.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Float {
    /// The nodes: every one whose name in its scene file starts with this.
    pub node: String,
    /// How deep the node's origin sits under the surface, in metres.
    #[serde(default)]
    pub draught: f32,
    /// How wide and long it is on the water (its own x and z), in metres.
    /// The surface is read across this.
    #[serde(default = "Float::default_size")]
    pub size: [f32; 2],
    /// How much it leans with the surface, 0 (stays upright) to 1.
    #[serde(default = "Float::default_lean")]
    pub lean: f32,
    /// How many seconds it takes to follow the surface: a heavy thing lags
    /// the waves. 0 follows at once.
    #[serde(default)]
    pub lag: f32,
    /// How far its lowest point is under its origin, in metres: where the
    /// water is too shallow to carry it, it sits on the ground.
    #[serde(default)]
    pub keel: f32,
    /// How much it stirs the water as it moves or bobs, 0 (not at all) to
    /// 1 (a boat under way) and over: rings spread from it, and a wake.
    #[serde(default)]
    pub stirs: f32,
}

impl Float {
    fn default_size() -> [f32; 2] {
        [1.0, 1.0]
    }

    fn default_lean() -> f32 {
        1.0
    }
}

impl WaterSheet {
    fn default_swell_length() -> f32 {
        12.0
    }

    fn default_swell_towards() -> [f32; 2] {
        [1.0, 0.0]
    }

    fn default_chop() -> f32 {
        0.7
    }

    fn default_color() -> [f32; 3] {
        [0.25, 0.44, 0.41]
    }

    fn default_clarity() -> f32 {
        1.2
    }

    fn default_waves() -> f32 {
        0.35
    }
}

/// A download the pack's files are taken from: its publisher's own archive,
/// pinned by size and SHA-256, and what of it the pack wants.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Where the archive is: `https://`, or `file://` for a local one.
    pub url: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, in lower-case hex.
    pub sha256: String,
    #[serde(default)]
    pub archive: Archive,
    /// For a zip: the files taken out of it, as globs over the names in the
    /// archive (`*` within a folder, `**` across folders). The rest is left.
    #[serde(default)]
    pub take: Vec<String>,
    /// For a zip: what is dropped from the front of each name taken.
    #[serde(default)]
    pub strip: String,
    /// For a zip: the folder of the pack the files taken are put in, where
    /// two sources would otherwise write the same names.
    #[serde(default)]
    pub into: String,
    /// For a single file: where it goes in the pack.
    pub path: Option<String>,
}

/// What a [`Source`] is.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Archive {
    /// A zip archive: `take` says which of its files the pack wants.
    #[default]
    Zip,
    /// A file used as it is: `path` says where it goes.
    File,
}

/// Whether a pack can be shown as it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Its files are there.
    Ready,
    /// Its manifest is there and its files are not: `bytes` to download
    /// ([`install::install`]).
    Fetch { bytes: u64 },
}

/// A path that stays inside the folder it is relative to, with forward
/// slashes: what a manifest or an archive may name.
pub fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The view the scene opens with.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// The vertical field of view, in degrees.
    #[serde(default = "View::default_fov")]
    pub fov_degrees: f32,
    /// The far plane, in metres.
    #[serde(default = "View::default_far")]
    pub far: f32,
    /// The exposure in daylight.
    #[serde(default = "View::default_exposure")]
    pub exposure_ev100: f32,
    /// Read, for the manifests that have it, and not used: it kept the view
    /// on a pack's static cameras. Every scene can be walked and flown.
    #[serde(default = "View::default_free_camera")]
    pub free_camera: bool,
}

impl View {
    fn default_fov() -> f32 {
        60.0
    }
    fn default_far() -> f32 {
        1000.0
    }
    fn default_exposure() -> f32 {
        13.5
    }
    fn default_free_camera() -> bool {
        true
    }
}

impl Default for View {
    fn default() -> Self {
        Self {
            fov_degrees: Self::default_fov(),
            far: Self::default_far(),
            exposure_ev100: Self::default_exposure(),
            free_camera: Self::default_free_camera(),
        }
    }
}

/// A lamp.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Light {
    #[serde(default)]
    pub name: String,
    pub kind: LightKind,
    /// The [`Layer`] it belongs to; without one it is always there.
    pub layer: Option<String>,
    pub position: [f32; 3],
    /// What a spot or an area light points at.
    pub look_at: Option<[f32; 3]>,
    /// An area light's width and height, in metres.
    pub size: Option<[f32; 2]>,
    /// Its colour, as linear RGB.
    #[serde(default = "Light::white")]
    pub color: [f32; 3],
    /// How much light it gives, in lumens: a 60 W bulb gives 800.
    pub lumens: f32,
    /// How far it reaches, in metres.
    #[serde(default = "Light::default_range")]
    pub range: f32,
    /// A spot's half angle at its edge, in degrees.
    #[serde(default = "Light::default_cone")]
    pub cone_deg: f32,
    /// Whether it casts shadows. A point or a spot; an area light casts none.
    #[serde(default)]
    pub shadows: bool,
}

impl Light {
    fn white() -> [f32; 3] {
        [1.0, 1.0, 1.0]
    }

    fn default_range() -> f32 {
        20.0
    }

    fn default_cone() -> f32 {
        35.0
    }
}

/// What kind of lamp a [`Light`] is.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LightKind {
    /// Shines all round.
    Point,
    /// A cone towards `look_at`.
    Spot,
    /// A lit rectangle facing `look_at`, `size` across.
    Area,
}

/// A decal: an image laid on whatever surface is there (a mark, a stain, a
/// painted line).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Decal {
    #[serde(default)]
    pub name: String,
    /// The [`Layer`] it belongs to; without one it is always there.
    pub layer: Option<String>,
    /// The image, a file in the pack with transparency.
    pub image: String,
    /// A point on the surface it lies on.
    pub position: [f32; 3],
    /// The way that surface faces.
    pub normal: [f32; 3],
    /// How wide and how high it is, in metres.
    pub size: [f32; 2],
    /// Turned about the normal, in degrees.
    #[serde(default)]
    pub turn_deg: f32,
}

/// Fog with depth in a box of the scene. The sun's shafts show in it. A box
/// the size of the place and no larger: the fog is lit as if the light had
/// come through as much of it as the box is across.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fog {
    #[serde(default)]
    pub name: String,
    /// The [`Layer`] it belongs to; without one it is always there.
    pub layer: Option<String>,
    /// The box's middle.
    pub centre: [f32; 3],
    /// How far across it is in x, y and z, in metres.
    pub size: [f32; 3],
    /// How thick it is: the share of light it sends another way in each
    /// metre. 0.02 is a haze, 0.1 a mist, 0.3 a fog.
    pub density: f32,
    /// Its colour, as linear RGB.
    #[serde(default = "Light::white")]
    pub color: [f32; 3],
}

/// What a material of the scene has that its file cannot say. glTF has no
/// height map for parallax mapping and no light that goes through a thin
/// thing.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MaterialExtra {
    /// The material's name in the scene file.
    pub name: String,
    /// A height map, a file in the pack: white is high. With it the surface
    /// has depth where it is flat (parallax mapping).
    pub depth_map: Option<String>,
    /// How deep the height map's black is, as a share of the texture's size.
    #[serde(default = "MaterialExtra::default_depth")]
    pub parallax_depth: f32,
    /// How much of the light that falls on its back comes through, 0 to 1:
    /// paper, a leaf, a curtain.
    pub diffuse_transmission: Option<f32>,
    /// How it is laid over what is behind it, where a scene file can only
    /// say "blended".
    pub blend: Option<Blend>,
    /// How its textures are laid over it: `textured = {}` for ground with
    /// no lines to keep, or with the fields of [`Textured`].
    pub textured: Option<Textured>,
}

/// How a material's textures are laid ([`MaterialExtra::textured`]): in
/// cells that each shift and turn their own copy, so the texture does not
/// repeat; at sizes that grow with distance; and with a brightness that
/// wanders over metres. Each part is left out by a 0.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Textured {
    /// Cells to one repeat of the texture. 0: no cells, which is what
    /// bricks and planks want.
    #[serde(default = "Textured::default_cells")]
    pub cells: f32,
    /// The most a cell's copy is turned, either way, in degrees.
    #[serde(default = "Textured::default_turn")]
    pub turn_deg: f32,
    /// How sharply one cell's copy gives way to the next, 1 and over.
    #[serde(default = "Textured::default_contrast")]
    pub contrast: f32,
    /// The distance, in metres, up to which the texture is the size it was
    /// made; past it, it is drawn larger. 0: one size at every distance.
    #[serde(default = "Textured::default_scales_from")]
    pub scales_from: f32,
    /// How many times larger each next size is, over 1.
    #[serde(default = "Textured::default_scales_step")]
    pub scales_step: f32,
    /// How much of the normal map's relief a size keeps of the one before,
    /// 0 to 1.
    #[serde(default = "Textured::default_relief")]
    pub relief: f32,
    /// How much the brightness wanders, as a share either way, 0 to 1.
    #[serde(default = "Textured::default_wander")]
    pub wander: f32,
    /// How many metres across the wander's larger patches are.
    #[serde(default = "Textured::default_wander_metres")]
    pub wander_metres: f32,
}

impl Textured {
    fn default_cells() -> f32 {
        1.5
    }

    fn default_turn() -> f32 {
        180.0
    }

    fn default_contrast() -> f32 {
        4.0
    }

    fn default_scales_from() -> f32 {
        8.0
    }

    fn default_scales_step() -> f32 {
        4.0
    }

    fn default_relief() -> f32 {
        0.75
    }

    fn default_wander() -> f32 {
        0.1
    }

    fn default_wander_metres() -> f32 {
        9.0
    }
}

/// How a material that is not opaque is laid over what is behind it
/// ([`MaterialExtra::blend`]).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Blend {
    /// What is behind is multiplied by its colour, as a filter does: tinted
    /// glass, a film on a window, a coloured liquid. White changes nothing;
    /// two filters darken more than one, whichever is in front.
    Multiply,
    /// Its colour is added to what is behind, as light is: a beam, a ghost,
    /// a hologram. Black changes nothing.
    Add,
}

impl MaterialExtra {
    fn default_depth() -> f32 {
        0.05
    }
}

/// What the scene's cameras do to the picture once the world is drawn. Each
/// part that is left out is not done.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    /// Depth of field.
    pub focus: Option<FocusSpec>,
    /// Motion blur.
    pub shutter: Option<ShutterSpec>,
    /// Fog with depth, and the sun's shafts in it.
    pub air: Option<AirSpec>,
    /// How much the picture darkens towards its corners, 0 to 1.
    #[serde(default)]
    pub vignette: f32,
    /// How far the colours part towards the picture's edge; 0.02 is plain.
    #[serde(default)]
    pub chromatic_aberration: f32,
    /// The picture's colour.
    pub grade: Option<GradeSpec>,
}

/// What is in focus ([`Effects::focus`]).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FocusSpec {
    /// The distance that is sharp, in metres.
    pub distance: f32,
    /// The aperture in f-stops: the smaller, the more is blurred.
    #[serde(default = "FocusSpec::default_f_stops")]
    pub f_stops: f32,
    /// Blur as a lens blurs: bright points become discs.
    #[serde(default)]
    pub bokeh: bool,
}

impl FocusSpec {
    fn default_f_stops() -> f32 {
        0.25
    }
}

/// How long the shutter is open ([`Effects::shutter`]).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ShutterSpec {
    /// The share of the frame the shutter is open for; 0.5 is a film
    /// camera's.
    #[serde(default = "ShutterSpec::default_angle")]
    pub angle: f32,
    /// Samples to each side of a pixel along its way.
    #[serde(default = "ShutterSpec::default_samples")]
    pub samples: u32,
}

impl ShutterSpec {
    fn default_angle() -> f32 {
        0.5
    }

    fn default_samples() -> u32 {
        2
    }
}

/// The air around the view ([`Effects::air`]).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AirSpec {
    /// How thick it is: 0.02 is a haze, 0.1 a fog.
    pub density: f32,
    /// Its colour, as linear RGB.
    #[serde(default = "Light::white")]
    pub color: [f32; 3],
    /// How far from the view it reaches, in metres.
    #[serde(default = "AirSpec::default_reach")]
    pub reach: f32,
    /// The sun's shafts in it.
    #[serde(default = "AirSpec::yes")]
    pub shafts: bool,
}

impl AirSpec {
    fn default_reach() -> f32 {
        60.0
    }

    fn yes() -> bool {
        true
    }
}

/// The picture's colour ([`Effects::grade`]). Neutral where left out.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GradeSpec {
    /// Warmer (above 0) or cooler: 0.02 is a warm picture, 0.15 a red one.
    #[serde(default)]
    pub temperature: f32,
    /// Towards magenta (above 0) or green, on the same scale.
    #[serde(default)]
    pub tint: f32,
    /// 0 is grey, 1 as it is.
    #[serde(default = "GradeSpec::one")]
    pub saturation: f32,
}

impl GradeSpec {
    fn one() -> f32 {
        1.0
    }
}

/// Where the sun stands when the scene opens.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sun {
    /// Degrees; 0 has the sun over +Z, 90 over +X.
    pub azimuth_deg: f32,
    /// Degrees above the horizon.
    pub elevation_deg: f32,
    /// The sunlight's colour before the air has had its say, as sRGB: white
    /// unless the scene is graded warmer or cooler. The atmosphere reddens
    /// a low sun by itself; a colour here is on top of that.
    #[serde(default = "Sun::white")]
    pub color: [f32; 3],
}

impl Sun {
    fn white() -> [f32; 3] {
        [1.0, 1.0, 1.0]
    }
}

impl Default for Sun {
    fn default() -> Self {
        Self {
            azimuth_deg: 0.0,
            elevation_deg: 35.0,
            color: Self::white(),
        }
    }
}

/// A glTF file of the scene, relative to the pack's folder.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneFile {
    pub path: String,
    /// The [`Layer`] the file belongs to; without one it is always shown.
    pub layer: Option<String>,
    /// How far the file's point lights reach, in metres. A scene file gives a
    /// light's strength and seldom its reach, and a renderer that lights by
    /// reach needs one: ten thousand candles that each reach across the
    /// building are ten thousand lights on every pixel.
    pub light_range: Option<f32>,
    /// The file has lamps: its materials are searched for them, and they come
    /// on with the day/night cycle.
    #[serde(default)]
    pub lamps: bool,
    /// What is in the file is under a roof: weather does not wet it.
    #[serde(default)]
    pub indoors: bool,
    /// The file has an animation, which plays and repeats: a character
    /// that walks, a door that swings.
    #[serde(default)]
    pub animated: bool,
    /// The file may be missing where the pack is otherwise whole: one that
    /// is not hosted anywhere yet and is put in by hand. A layer whose file
    /// is missing is listed and said not to be installed.
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub translation: [f32; 3],
    /// Degrees about Y, X and Z, applied in that order.
    #[serde(default)]
    pub rotation_deg: [f32; 3],
    #[serde(default = "SceneFile::default_scale")]
    pub scale: f32,
}

impl SceneFile {
    fn default_scale() -> f32 {
        1.0
    }

    pub fn transform(&self) -> Transform {
        let [yaw, pitch, roll] = self.rotation_deg.map(f32::to_radians);
        Transform {
            translation: Vec3::from(self.translation),
            rotation: Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll),
            scale: Vec3::splat(self.scale),
        }
    }
}

/// A static camera: a position with what it looks at or along, or an orbit.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub name: String,
    pub position: Option<[f32; 3]>,
    pub look_at: Option<[f32; 3]>,
    pub forward: Option<[f32; 3]>,
    pub orbit: Option<OrbitSpec>,
    /// This camera's vertical field of view, in degrees, where it differs
    /// from the view's.
    pub fov_degrees: Option<f32>,
}

/// A camera that walks a circle around `centre`, looking outwards; or,
/// with `inwards`, at the centre. With `swing_deg` it does not go all the
/// way round: it swings that many degrees to and fro along the circle,
/// about the side of it that is towards +Z.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OrbitSpec {
    pub centre: [f32; 3],
    pub radius: f32,
    /// Seconds for one turn.
    pub period: f32,
    /// Degrees the view looks down from level.
    #[serde(default)]
    pub tilt_deg: f32,
    /// Looks at the centre and not away from it.
    #[serde(default)]
    pub inwards: bool,
    /// The arc it swings over, in degrees; 0 goes all the way round.
    #[serde(default)]
    pub swing_deg: f32,
}

/// Where a pack was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// `assets/packs/<id>`, shipped with the demo.
    Bundled,
    /// `packs/<id>`, installed afterwards.
    Installed,
}

/// A pack that can be shown.
#[derive(Clone, Debug)]
pub struct Pack {
    pub manifest: Manifest,
    pub origin: Origin,
    pub state: State,
    /// The size its textures were reduced to, if it was installed as its
    /// low-end variant.
    pub reduced_to: Option<u32>,
    /// The pack's folder on disk.
    pub dir: PathBuf,
    /// The folder's own name, which its asset paths are built from.
    folder: String,
}

impl Pack {
    /// The asset path of one of the pack's files, as the asset server takes it.
    pub fn asset(&self, file: &str) -> String {
        match self.origin {
            Origin::Bundled => format!("packs/{}/{file}", self.folder),
            Origin::Installed => format!("{SOURCE}://{}/{file}", self.folder),
        }
    }

    /// A pack that exists only in memory, for tests.
    pub fn in_memory(id: &str, name: &str, profile: &str) -> Self {
        Self {
            manifest: Manifest {
                format: FORMAT,
                id: id.into(),
                name: name.into(),
                version: "0.0.0".into(),
                summary: String::new(),
                card: None,
                page: Page::default(),
                license: String::new(),
                profile: profile.into(),
                view: View::default(),
                sun: Sun::default(),
                files: Vec::new(),
                cameras: Vec::new(),
                layers: Vec::new(),
                water: Vec::new(),
                floats: Vec::new(),
                springs: Vec::new(),
                terrain: None,
                species: Vec::new(),
                rocks: Vec::new(),
                growth: Vec::new(),
                sequences: Vec::new(),
                scatters: Vec::new(),
                lights: Vec::new(),
                decals: Vec::new(),
                materials: Vec::new(),
                fogs: Vec::new(),
                effects: None,
                sources: Vec::new(),
                needs: None,
                low_end: None,
            },
            origin: Origin::Installed,
            state: State::Ready,
            reduced_to: None,
            dir: PathBuf::new(),
            folder: id.into(),
        }
    }
}

/// Reads and checks the manifest in `dir`.
pub fn read(dir: &Path, origin: Origin) -> Result<Pack, String> {
    let path = dir.join(MANIFEST);
    let text =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let manifest = parse(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    // A pack whose files come from elsewhere is there to be downloaded until
    // every source is in; one that names no source has to be whole.
    let missing = manifest
        .files
        .iter()
        .filter(|file| !file.optional)
        .find(|file| !dir.join(&file.path).is_file());
    let state = if manifest.sources.is_empty() {
        if let Some(file) = missing {
            return Err(format!(
                "{}: `{}` is not in the pack",
                path.display(),
                file.path
            ));
        }
        State::Ready
    } else if missing.is_none() && install::sources_done(dir, &manifest.sources) {
        State::Ready
    } else {
        State::Fetch {
            bytes: manifest.sources.iter().map(|source| source.size).sum(),
        }
    };
    let folder = dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{}: the folder has no usable name", dir.display()))?
        .to_string();
    let reduced_to = manifest
        .low_end
        .map(|low_end| low_end.texture_size)
        .filter(|size| install::reduced_mark(dir, *size).is_file());
    Ok(Pack {
        manifest,
        origin,
        state,
        reduced_to,
        dir: dir.to_path_buf(),
        folder,
    })
}

/// Parses and checks a manifest's text.
pub fn parse(text: &str) -> Result<Manifest, String> {
    let manifest: Manifest = toml::from_str(text).map_err(|error| error.to_string())?;
    if manifest.format != FORMAT {
        return Err(format!(
            "manifest format {} (this build reads format {FORMAT})",
            manifest.format
        ));
    }
    let id_ok = !manifest.id.is_empty()
        && manifest
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !id_ok {
        return Err(format!(
            "id `{}`: lower case letters, digits and dashes",
            manifest.id
        ));
    }
    if manifest.name.trim().is_empty() {
        return Err("name is empty".into());
    }
    if manifest
        .card
        .as_deref()
        .is_some_and(|card| !safe_relative(card))
    {
        return Err("card: a picture inside the pack".into());
    }
    if manifest
        .page
        .picture
        .as_deref()
        .is_some_and(|picture| !safe_relative(picture))
    {
        return Err("page.picture: a picture inside the pack".into());
    }
    if manifest.profile.is_empty() && manifest.files.is_empty() && manifest.terrain.is_none() {
        return Err("no [[file]] and no [terrain]: the pack has no scene".into());
    }
    for file in &manifest.files {
        if !safe_relative(&file.path) {
            return Err(format!(
                "file `{}`: a path inside the pack, with forward slashes",
                file.path
            ));
        }
        if !(file.scale.is_finite() && file.scale > 0.0) {
            return Err(format!("file `{}`: scale must be above 0", file.path));
        }
        if file
            .light_range
            .is_some_and(|range| !(range.is_finite() && range > 0.0))
        {
            return Err(format!("file `{}`: light_range must be above 0", file.path));
        }
        if let Some(layer) = &file.layer
            && !manifest.layers.iter().any(|known| known.id == *layer)
        {
            return Err(format!(
                "file `{}`: there is no [[layer]] with the id `{layer}`",
                file.path
            ));
        }
    }
    for scatter in &manifest.scatters {
        let at = |what: &str| format!("scatter `{}`: {what}", scatter.table);
        if !safe_relative(&scatter.table) || !safe_relative(&scatter.prototypes) {
            return Err(at("its table and its prototypes are files inside the pack"));
        }
        if let Some(layer) = &scatter.layer
            && !manifest.layers.iter().any(|known| known.id == *layer)
        {
            return Err(at(&format!("there is no [[layer]] with the id `{layer}`")));
        }
    }
    for sequence in &manifest.sequences {
        let at = |what: &str| format!("sequence `{}`: {what}", sequence.path);
        if !safe_relative(&sequence.path) {
            return Err(at("a file inside the pack"));
        }
        if !(sequence.speed.is_finite() && sequence.speed > 0.0) {
            return Err(at("speed must be above 0"));
        }
        if !(sequence.hold.is_finite() && sequence.hold >= 0.0) {
            return Err(at("hold is not below 0"));
        }
        if let Some(layer) = &sequence.layer
            && !manifest.layers.iter().any(|known| known.id == *layer)
        {
            return Err(at(&format!("there is no [[layer]] with the id `{layer}`")));
        }
    }
    for (index, water) in manifest.water.iter().enumerate() {
        let at = |what: &str| format!("water {}: {what}", index + 1);
        let filled_to = water.filled_to.unwrap_or(0.0);
        let above_ground = water.above_ground.unwrap_or(0.0);
        let numbers = water
            .centre
            .iter()
            .chain(&water.size)
            .chain(&water.flow)
            .chain(&water.color)
            .chain(&water.swell_towards)
            .chain([
                &water.clarity,
                &water.waves,
                &water.rise_from,
                &water.rise_seconds,
                &water.swell,
                &water.swell_length,
                &water.chop,
                &water.cell,
                &filled_to,
                &above_ground,
            ]);
        if !numbers.clone().all(|number| number.is_finite()) {
            return Err(at("a number that is not one"));
        }
        if water.size.iter().any(|side| *side <= 0.0) {
            return Err(at("size must be above 0 both ways"));
        }
        if water.clarity <= 0.0 {
            return Err(at("clarity must be above 0"));
        }
        if water.rise_from < 0.0 || water.rise_seconds < 0.0 {
            return Err(at("rise_from and rise_seconds are not below 0"));
        }
        if water.swell < 0.0 || water.swell_length <= 0.0 {
            return Err(at("swell is not below 0 and swell_length must be above 0"));
        }
        if water.swell > 0.0 && water.swell_towards == [0.0, 0.0] {
            return Err(at("swell_towards must point somewhere"));
        }
        if !(0.0..=1.0).contains(&water.chop) {
            return Err(at("chop is from 0 to 1"));
        }
        if water.cell < 0.0 {
            return Err(at("cell is not below 0"));
        }
        if water.fills && (water.swell > 0.0 || water.endless || water.shore) {
            return Err(at(
                "water that fills has no swell, no shore and is not endless",
            ));
        }
        if !water.fills && (water.cell > 0.0 || water.filled_to.is_some()) {
            return Err(at("cell and filled_to are for water that fills"));
        }
        if let Some(layer) = &water.layer
            && !manifest.layers.iter().any(|known| known.id == *layer)
        {
            return Err(at(&format!("there is no [[layer]] with the id `{layer}`")));
        }
    }
    for (index, float) in manifest.floats.iter().enumerate() {
        let at = |what: &str| format!("float {}: {what}", index + 1);
        let numbers = float.size.iter().chain([
            &float.draught,
            &float.lean,
            &float.lag,
            &float.keel,
            &float.stirs,
        ]);
        if !numbers.clone().all(|number| number.is_finite()) {
            return Err(at("a number that is not one"));
        }
        if float.node.trim().is_empty() {
            return Err(at("node must name the nodes that float"));
        }
        if float.size.iter().any(|side| *side <= 0.0) {
            return Err(at("size must be above 0 both ways"));
        }
        if !(0.0..=1.0).contains(&float.lean) {
            return Err(at("lean is from 0 to 1"));
        }
        if float.lag < 0.0 || float.stirs < 0.0 {
            return Err(at("lag and stirs are not below 0"));
        }
        if manifest.water.is_empty() {
            return Err(at("there is no [[water]] for it to float on"));
        }
    }
    landscape::check(
        manifest.terrain.as_ref(),
        &manifest.species,
        &manifest.rocks,
        &manifest.growth,
    )?;
    for (index, spring) in manifest.springs.iter().enumerate() {
        let at = |what: &str| format!("spring {}: {what}", index + 1);
        let numbers = spring.position.iter().chain([
            &spring.rate,
            &spring.radius,
            &spring.every,
            &spring.from,
            &spring.until,
        ]);
        if !numbers.clone().all(|number| number.is_finite()) {
            return Err(at("a number that is not one"));
        }
        if spring.radius <= 0.0 {
            return Err(at("radius must be above 0"));
        }
        if spring.every < 0.0 || spring.from < 0.0 || spring.until < spring.from {
            return Err(at(
                "every and from are not below 0, and until is not before from",
            ));
        }
        if spring.every > 0.0 && spring.until > spring.every {
            return Err(at("until is within a turn of `every` seconds"));
        }
        if !manifest.water.iter().any(|water| water.fills) {
            return Err(at("there is no [[water]] that fills"));
        }
        if let Some(layer) = &spring.layer
            && !manifest.layers.iter().any(|known| known.id == *layer)
        {
            return Err(at(&format!("there is no [[layer]] with the id `{layer}`")));
        }
    }
    for (index, layer) in manifest.layers.iter().enumerate() {
        let id_ok = !layer.id.is_empty()
            && layer
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !id_ok || layer.name.trim().is_empty() {
            return Err(format!(
                "layer `{}`: an id of lower case letters, digits and dashes, and a name",
                layer.id
            ));
        }
        if manifest.layers[..index]
            .iter()
            .any(|other| other.id == layer.id)
        {
            return Err(format!("layer `{}` is there twice", layer.id));
        }
    }
    for source in &manifest.sources {
        let at = |what: &str| format!("source `{}`: {what}", source.url);
        if !(source.url.starts_with("https://") || source.url.starts_with("file://")) {
            return Err(at("an https:// address (or file:// for a local archive)"));
        }
        if source.size == 0 {
            return Err(at("size: the archive's size in bytes"));
        }
        let hex = source.sha256.len() == 64
            && source
                .sha256
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
        if !hex {
            return Err(at("sha256: 64 lower-case hex digits"));
        }
        match source.archive {
            Archive::Zip => {
                if source.take.is_empty() {
                    return Err(at("take: which files of the archive the pack wants"));
                }
                if source.path.is_some() {
                    return Err(at("path is for a single file; a zip has `take`"));
                }
                let into = source.into.trim_end_matches('/');
                if !(into.is_empty() || safe_relative(into)) {
                    return Err(at("into: a folder inside the pack"));
                }
            }
            Archive::File => {
                if !source.path.as_deref().is_some_and(safe_relative) {
                    return Err(at("path: where the file goes, inside the pack"));
                }
                if !source.take.is_empty() || !source.strip.is_empty() || !source.into.is_empty() {
                    return Err(at(
                        "take, strip and into are for a zip; a single file has `path`",
                    ));
                }
            }
        }
    }
    let layer_known = |layer: &Option<String>| {
        layer
            .as_ref()
            .is_none_or(|layer| manifest.layers.iter().any(|known| known.id == *layer))
    };
    for light in &manifest.lights {
        let at = |what: &str| format!("light `{}`: {what}", light.name);
        if !layer_known(&light.layer) {
            return Err(at("there is no [[layer]] with its layer's id"));
        }
        if !(light.lumens.is_finite() && light.lumens >= 0.0 && light.range > 0.0) {
            return Err(at("lumens of 0 or more and a range above 0"));
        }
        let aimed = light
            .look_at
            .is_some_and(|look_at| Vec3::from(look_at).distance(Vec3::from(light.position)) > 1e-4);
        match light.kind {
            LightKind::Point => {}
            LightKind::Spot if !aimed => {
                return Err(at("a spot needs a `look_at` that is not its position"));
            }
            LightKind::Spot => {
                if !(1.0..=89.0).contains(&light.cone_deg) {
                    return Err(at("cone_deg: from 1 to 89"));
                }
            }
            LightKind::Area if !aimed => {
                return Err(at(
                    "an area light needs a `look_at` that is not its position",
                ));
            }
            LightKind::Area => {
                if !light
                    .size
                    .is_some_and(|[wide, high]| wide > 0.0 && high > 0.0)
                {
                    return Err(at("an area light needs a `size` above 0"));
                }
            }
        }
    }
    for fog in &manifest.fogs {
        let at = |what: &str| format!("fog `{}`: {what}", fog.name);
        if !layer_known(&fog.layer) {
            return Err(at("there is no [[layer]] with its layer's id"));
        }
        if !(fog.density >= 0.0 && fog.size.iter().all(|side| *side > 0.0)) {
            return Err(at("a density of 0 or more and a size above 0"));
        }
    }
    for decal in &manifest.decals {
        let at = |what: &str| format!("decal `{}`: {what}", decal.image);
        if !safe_relative(&decal.image) {
            return Err(at("its image is a file inside the pack"));
        }
        if !layer_known(&decal.layer) {
            return Err(at("there is no [[layer]] with its layer's id"));
        }
        if Vec3::from(decal.normal).length() < 1e-4 {
            return Err(at("normal has no length"));
        }
        if !(decal.size[0] > 0.0 && decal.size[1] > 0.0) {
            return Err(at("a size above 0"));
        }
    }
    for material in &manifest.materials {
        let at = |what: &str| format!("material `{}`: {what}", material.name);
        if material.name.trim().is_empty() {
            return Err("a [[material]] has no name".into());
        }
        if material
            .depth_map
            .as_deref()
            .is_some_and(|map| !safe_relative(map))
        {
            return Err(at("its depth map is a file inside the pack"));
        }
        if !(0.0..=1.0).contains(&material.parallax_depth) {
            return Err(at("parallax_depth: from 0 to 1"));
        }
        if material
            .diffuse_transmission
            .is_some_and(|through| !(0.0..=1.0).contains(&through))
        {
            return Err(at("diffuse_transmission: from 0 to 1"));
        }
        if let Some(laid) = material.textured {
            let numbers = [
                laid.cells,
                laid.turn_deg,
                laid.contrast,
                laid.scales_from,
                laid.scales_step,
                laid.relief,
                laid.wander,
                laid.wander_metres,
            ];
            if !numbers.iter().all(|number| number.is_finite()) {
                return Err(at("textured: a number that is not one"));
            }
            if laid.cells < 0.0 || laid.contrast < 1.0 {
                return Err(at("textured: cells from 0, contrast from 1"));
            }
            if !(0.0..=180.0).contains(&laid.turn_deg) {
                return Err(at("textured: turn_deg from 0 to 180"));
            }
            if laid.scales_from < 0.0 || laid.scales_step <= 1.0 {
                return Err(at("textured: scales_from from 0, scales_step over 1"));
            }
            if !(0.0..=1.0).contains(&laid.relief) || !(0.0..=1.0).contains(&laid.wander) {
                return Err(at("textured: relief and wander from 0 to 1"));
            }
            if laid.wander_metres <= 0.0 {
                return Err(at("textured: wander_metres above 0"));
            }
        }
    }
    if let Some(effects) = &manifest.effects {
        if effects
            .focus
            .is_some_and(|focus| !(focus.distance > 0.0 && focus.f_stops > 0.0))
        {
            return Err("effects.focus: a distance and f_stops above 0".into());
        }
        if effects
            .shutter
            .is_some_and(|shutter| !(0.0..=2.0).contains(&shutter.angle) || shutter.samples > 16)
        {
            return Err("effects.shutter: an angle from 0 to 2 and up to 16 samples".into());
        }
        if effects
            .air
            .is_some_and(|air| !(air.density >= 0.0 && air.reach > 0.0))
        {
            return Err("effects.air: a density of 0 or more and a reach above 0".into());
        }
        if !(0.0..=1.0).contains(&effects.vignette)
            || !(0.0..=1.0).contains(&effects.chromatic_aberration)
        {
            return Err("effects: vignette and chromatic_aberration from 0 to 1".into());
        }
    }
    if let Some(low_end) = manifest.low_end {
        if !(64..=8192).contains(&low_end.texture_size) {
            return Err("low_end.texture_size: from 64 to 8192 pixels".into());
        }
        if manifest
            .needs
            .is_some_and(|needs| low_end.gpu_memory_mib >= needs.gpu_memory_mib)
        {
            return Err("low_end.gpu_memory_mib: less than needs.gpu_memory_mib".into());
        }
    }
    let view = &manifest.view;
    if !(5.0..=150.0).contains(&view.fov_degrees) {
        return Err("view.fov_degrees: from 5 to 150".into());
    }
    if !(view.far.is_finite() && view.far > 1.0) {
        return Err("view.far: more than 1 metre".into());
    }
    if !(-90.0..=90.0).contains(&manifest.sun.elevation_deg) {
        return Err("sun.elevation_deg: from -90 to 90".into());
    }
    for camera in &manifest.cameras {
        if camera.name.trim().is_empty() {
            return Err("a [[camera]] has no name".into());
        }
        let at = |what: &str| format!("camera `{}`: {what}", camera.name);
        if camera
            .fov_degrees
            .is_some_and(|fov| !(5.0..=150.0).contains(&fov))
        {
            return Err(at("fov_degrees: from 5 to 150"));
        }
        match (
            camera.orbit,
            camera.position,
            camera.look_at,
            camera.forward,
        ) {
            (Some(orbit), None, None, None) => {
                if !(orbit.period > 0.0 && orbit.radius >= 0.0) {
                    return Err(at(
                        "an orbit needs a period above 0 and a radius of 0 or more",
                    ));
                }
            }
            (Some(_), ..) => return Err(at("an orbit, or a position, not both")),
            (None, Some(position), Some(look_at), None) => {
                if Vec3::from(position).distance(Vec3::from(look_at)) < 1e-4 {
                    return Err(at("look_at is the position itself"));
                }
            }
            (None, Some(_), None, Some(forward)) => {
                if Vec3::from(forward).length() < 1e-4 {
                    return Err(at("forward has no length"));
                }
            }
            _ => {
                return Err(at(
                    "give `position` with `look_at` or `forward`, or an `orbit`",
                ));
            }
        }
    }
    Ok(manifest)
}

/// Whether version `a` is later than version `b`: compared number by number
/// (`1.10.0` is later than `1.9.3`). A version that is not numbers and dots
/// is later than nothing and has nothing later than it.
pub fn later(a: &str, b: &str) -> bool {
    let numbers = |version: &str| -> Option<Vec<u64>> {
        version
            .trim()
            .split('.')
            .map(|part| part.parse().ok())
            .collect()
    };
    match (numbers(a), numbers(b)) {
        (Some(a), Some(b)) => {
            let len = a.len().max(b.len());
            let at = |version: &[u64], index: usize| version.get(index).copied().unwrap_or(0);
            (0..len)
                .map(|index| at(&a, index).cmp(&at(&b, index)))
                .find(|order| order.is_ne())
                .is_some_and(|order| order.is_gt())
        }
        _ => false,
    }
}

/// The packs under `root` (the folder that holds `assets/`): the bundled
/// ones, then the installed ones, an installed pack replacing a bundled one of
/// its id. Sorted by name, the bundled ones first. A folder whose manifest
/// does not read is reported and left out.
///
/// One exception to "replacing": a bundled manifest of a later `version` than
/// the installed pack's is the manifest. The engine was updated and its pack
/// has changed; the copy of the manifest that was installed with the old one
/// knows nothing of it. Where the installed folder has everything the later
/// manifest names, the pack is that manifest over the installed files. Where
/// it does not (a new layer, with a source of its own) the pack is one to be
/// downloaded, and installing it again downloads only the sources that are
/// not in yet. So a manifest that changes has to change its `version`.
pub fn scan(root: &Path) -> (Vec<Pack>, Vec<String>) {
    let mut packs: Vec<Pack> = Vec::new();
    let mut problems = Vec::new();
    for (folder, origin) in [
        (root.join("assets").join("packs"), Origin::Bundled),
        (installed_dir(root), Origin::Installed),
    ] {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.join(MANIFEST).is_file())
            .collect();
        dirs.sort();
        for dir in dirs {
            match read(&dir, origin) {
                Ok(pack) => {
                    if let Some(bundled) = packs.iter_mut().find(|other| {
                        other.manifest.id == pack.manifest.id
                            && later(&other.manifest.version, &pack.manifest.version)
                    }) {
                        // What is still to download: the sources the installed
                        // folder has no mark for.
                        let bytes: u64 = bundled
                            .manifest
                            .sources
                            .iter()
                            .filter(|source| {
                                !install::sources_done(&dir, std::slice::from_ref(source))
                            })
                            .map(|source| source.size)
                            .sum();
                        let whole = bytes == 0
                            && bundled
                                .manifest
                                .files
                                .iter()
                                .filter(|file| !file.optional)
                                .all(|file| dir.join(&file.path).is_file());
                        if whole {
                            // The later manifest, over the installed files.
                            // The small files that came with it (the
                            // manifest itself, the card's picture, the
                            // notices) go into the installed folder, which
                            // is then the later pack in full: without this
                            // an updated pack had no picture, its card being
                            // a file no source brings. Where the folder
                            // cannot be written the pack runs all the same.
                            let _ = install::copy_small_files(&bundled.dir, &dir);
                            let manifest = bundled.manifest.clone();
                            *bundled = Pack {
                                manifest,
                                state: State::Ready,
                                ..pack
                            };
                        } else {
                            bundled.state = State::Fetch { bytes };
                            bundled.reduced_to = pack.reduced_to;
                        }
                        continue;
                    }
                    packs.retain(|other| other.manifest.id != pack.manifest.id);
                    packs.push(pack);
                }
                Err(problem) => problems.push(problem),
            }
        }
    }
    packs.sort_by(|a, b| {
        (a.origin != Origin::Bundled, &a.manifest.name)
            .cmp(&(b.origin != Origin::Bundled, &b.manifest.name))
    });
    (packs, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASSROOM: &str = r#"
format = 1
id = "classroom"
name = "Classroom"
version = "1.0.0"
license = "CC0-1.0"

[view]
fov_degrees = 39.6
far = 200.0
exposure_ev100 = 10.5
free_camera = false

[sun]
azimuth_deg = 59.05
elevation_deg = 27.2

[[file]]
path = "classroom2.glb"
lamps = true

[[camera]]
name = "Pupil"
position = [2.576, 1.094, 4.466]
forward = [-0.252, 0.011, -0.968]
"#;

    #[test]
    fn a_manifest_reads() {
        let manifest = parse(CLASSROOM).unwrap();
        assert_eq!(manifest.id, "classroom");
        assert_eq!(manifest.profile, "");
        assert!(!manifest.view.free_camera);
        assert_eq!(manifest.files.len(), 1);
        assert!(manifest.files[0].lamps);
        assert_eq!(manifest.files[0].transform(), Transform::IDENTITY);
        assert_eq!(manifest.cameras[0].name, "Pupil");
    }

    #[test]
    fn a_manifest_has_a_page() {
        let text = CLASSROOM.replace(
            "[view]",
            r#"[page]
tagline = "A closed room"
about = "A room."
demonstrates = ["Indirect light", "Lamps at night"]
tests = ["Ambient occlusion under the desks"]
features = ["CORTAO"]
picture = "page.jpg"

[view]"#,
        );
        let page = parse(&text).unwrap().page;
        assert_eq!(page.tagline, "A closed room");
        assert_eq!(page.demonstrates.len(), 2);
        assert_eq!(page.features, ["CORTAO"]);
        // A pack without one has an empty page, and a picture stays in the pack.
        assert_eq!(parse(CLASSROOM).unwrap().page, Page::default());
        let outside = text.replace("page.jpg", "../page.jpg");
        assert!(parse(&outside).unwrap_err().contains("page.picture"));
    }

    #[test]
    fn what_a_manifest_leaves_out_has_a_default() {
        let manifest = parse(
            "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"1\"\nlicense = \"CC0-1.0\"\n[[file]]\npath = \"a.glb\"\n",
        )
        .unwrap();
        assert_eq!(manifest.view, View::default());
        assert_eq!(manifest.sun, Sun::default());
        assert!(manifest.view.free_camera);
        assert!(manifest.cameras.is_empty());
    }

    #[test]
    fn a_manifest_that_is_wrong_says_how() {
        let with = |from: &str, to: &str| CLASSROOM.replace(from, to);
        for (text, problem) in [
            (with("format = 1", "format = 2"), "format 2"),
            (
                with("id = \"classroom\"", "id = \"Class Room\""),
                "lower case",
            ),
            (
                with("path = \"classroom2.glb\"", "path = \"../x.glb\""),
                "inside the pack",
            ),
            (
                with("fov_degrees = 39.6", "fov_degrees = 200"),
                "fov_degrees",
            ),
            (
                with("elevation_deg = 27.2", "elevation_deg = 120"),
                "elevation_deg",
            ),
            (with("forward = [-0.252, 0.011, -0.968]", ""), "look_at"),
            (with("lamps = true", "lamp = true"), "unknown field"),
            (
                format!(
                    "{CLASSROOM}\n[[source]]\nurl = \"ftp://x/a.zip\"\nsize = 1\nsha256 = \"00\"\ntake = [\"*\"]\n"
                ),
                "https://",
            ),
            (
                format!(
                    "{CLASSROOM}\n[[source]]\nurl = \"https://x/a.zip\"\nsize = 1\nsha256 = \"00\"\ntake = [\"*\"]\n"
                ),
                "sha256",
            ),
            (
                with(
                    "name = \"Pupil\"",
                    "name = \"Pupil\"
fov_degrees = 2.0",
                ),
                "camera `Pupil`: fov_degrees",
            ),
        ] {
            let error = parse(&text).unwrap_err();
            assert!(error.contains(problem), "{problem}: {error}");
        }
        // Without files a pack has no scene, unless a profile brings one.
        let empty = "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"1\"\nlicense = \"x\"\n";
        assert!(parse(empty).unwrap_err().contains("no [[file]]"));
        assert!(parse(&format!("{empty}profile = \"bistro\"\n")).is_ok());
    }

    #[test]
    fn an_installed_pack_replaces_a_bundled_one_of_its_id() {
        let root = std::env::temp_dir().join(format!("brt-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |folder: &str, name: &str| {
            let dir = root.join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("classroom2.glb"), b"glTF").unwrap();
            std::fs::write(
                dir.join(MANIFEST),
                CLASSROOM.replace("name = \"Classroom\"", &format!("name = \"{name}\"")),
            )
            .unwrap();
        };
        write("assets/packs/classroom", "Bundled");
        write("packs/classroom", "Installed");
        // A folder whose manifest does not read is reported, not shown.
        std::fs::create_dir_all(root.join("packs/broken")).unwrap();
        std::fs::write(root.join("packs/broken").join(MANIFEST), "format = 1").unwrap();

        let (packs, problems) = scan(&root);
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].manifest.name, "Installed");
        assert_eq!(
            packs[0].asset("classroom2.glb"),
            "packs://classroom/classroom2.glb"
        );
        assert_eq!(problems.len(), 1, "{problems:?}");

        std::fs::remove_dir_all(root.join("packs")).unwrap();
        let (packs, _) = scan(&root);
        assert_eq!(
            packs[0].asset("classroom2.glb"),
            "packs/classroom/classroom2.glb"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn water_is_read_and_has_to_make_sense() {
        let manifest = |water: &str| {
            format!(
                "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"1\"\nlicense = \"x\"\n[[file]]\npath = \"a.glb\"\n[[layer]]\nid = \"flood\"\nname = \"Flood\"\n[[water]]\n{water}"
            )
        };
        let read = parse(&manifest(
            "layer = \"flood\"\ncentre = [0.0, 0.3, 0.0]\nsize = [70.0, 45.0]\nflow = [0.4, 0.1]",
        ))
        .unwrap();
        assert_eq!(read.water.len(), 1);
        assert_eq!(read.water[0].layer.as_deref(), Some("flood"));
        assert_eq!(read.water[0].clarity, 1.2);
        assert_eq!(read.water[0].rise_seconds, 0.0);
        assert_eq!(read.water[0].swell, 0.0);
        assert!(read.floats.is_empty());

        let wrong = |water: &str| parse(&manifest(water)).unwrap_err();
        assert!(wrong("centre = [0, 0, 0]\nsize = [0.0, 4.0]").contains("size"));
        assert!(
            wrong("layer = \"tide\"\ncentre = [0, 0, 0]\nsize = [4.0, 4.0]").contains("`tide`")
        );
        assert!(wrong("centre = [0, 0, 0]\nsize = [4.0, 4.0]\nclarity = 0.0").contains("clarity"));

        // A sea: a swell, and what rides it.
        let sea = "centre = [0, 0, 0]\nsize = [200.0, 200.0]\nswell = 0.6\nswell_length = 14.0\nswell_towards = [1.0, 0.4]";
        let read = parse(&manifest(&format!(
            "{sea}\n[[float]]\nnode = \"Buoy\"\ndraught = 0.3\nsize = [0.8, 0.8]\nlag = 0.2"
        )))
        .unwrap();
        assert_eq!(read.water[0].swell, 0.6);
        assert_eq!(read.water[0].chop, 0.7);
        assert_eq!(read.floats.len(), 1);
        assert_eq!(read.floats[0].node, "Buoy");
        assert_eq!(read.floats[0].lean, 1.0);
        assert!(wrong(&format!("{sea}\nchop = 1.5")).contains("chop"));
        assert!(wrong(&format!("{sea}\nswell_length = 0.0")).contains("swell_length"));
        assert!(
            wrong("centre = [0, 0, 0]\nsize = [4.0, 4.0]\nswell = 0.5\nswell_towards = [0.0, 0.0]")
                .contains("swell_towards")
        );
        assert!(wrong(&format!("{sea}\n[[float]]\nnode = \"Buoy\"\nlean = 2.0")).contains("lean"));
        assert!(wrong(&format!("{sea}\n[[float]]\nnode = \" \"")).contains("node"));
        let dry = "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"1\"\nlicense = \"x\"\n[[file]]\npath = \"a.glb\"\n[[float]]\nnode = \"Buoy\"";
        assert!(parse(dry).unwrap_err().contains("[[water]]"));

        // A sea with a shore and no far edge.
        let read = parse(&manifest(&format!("{sea}\nshore = true\nendless = true"))).unwrap();
        assert!(read.water[0].shore && read.water[0].endless && !read.water[0].fills);

        // Water that fills, and the springs that fill it.
        let tank = "centre = [0, 2.0, 0]\nsize = [12.0, 8.0]\nfills = true\ncell = 0.1";
        let read = parse(&manifest(&format!(
            "{tank}\n[[spring]]\nposition = [1, 0, 1]\nrate = 4.0\nevery = 60.0\nfrom = 5.0\nuntil = 30.0\n[[spring]]\nposition = [5, 0, 1]\nrate = -6.0"
        )))
        .unwrap();
        assert!(read.water[0].fills);
        assert_eq!(read.water[0].cell, 0.1);
        assert_eq!(read.springs.len(), 2);
        let spring = &read.springs[0];
        assert!(!spring.runs(2.0) && spring.runs(5.0) && spring.runs(29.0) && !spring.runs(30.0));
        assert!(spring.runs(65.0) && !spring.runs(95.0));
        assert!(read.springs[1].runs(1234.0));
        assert!(
            wrong(&format!(
                "{tank}\n[[spring]]\nlayer = \"tide\"\nposition = [0, 0, 0]\nrate = 1.0"
            ))
            .contains("`tide`")
        );
        assert!(wrong(&format!("{tank}\nswell = 0.5")).contains("fills"));
        assert!(wrong(&format!("{sea}\ncell = 0.1")).contains("cell"));
        assert!(
            wrong(&format!(
                "{sea}\n[[spring]]\nposition = [0, 0, 0]\nrate = 1.0"
            ))
            .contains("fills")
        );
        assert!(
            wrong(&format!(
                "{tank}\n[[spring]]\nposition = [0, 0, 0]\nrate = 1.0\nevery = 10.0\nuntil = 20.0"
            ))
            .contains("until")
        );
    }

    #[test]
    fn lamps_decals_materials_and_effects_are_read_and_have_to_make_sense() {
        let manifest = |more: &str| {
            format!(
                "format = 1
id = \"a\"
name = \"A\"
version = \"1\"
license = \"x\"
{more}
[[file]]
path = \"a.glb\""
            )
        };
        let read = parse(&manifest(
            "[effects]
vignette = 0.3
[effects.focus]
distance = 4.0
[effects.air]
density = 0.03
[[light]]
kind = \"area\"
position = [0.0, 3.0, 0.0]
look_at = [0.0, 0.0, 0.0]
size = [1.2, 0.6]
lumens = 12000.0
[[light]]
kind = \"point\"
position = [1.0, 1.0, 1.0]
lumens = 800.0
shadows = true
[[decal]]
image = \"decals/arrow.png\"
position = [0.0, 1.0, -6.0]
normal = [0.0, 0.0, 1.0]
size = [0.8, 0.8]
[[fog]]
centre = [0.0, 1.5, 0.0]
size = [8.0, 3.0, 10.0]
density = 0.1
[[material]]
name = \"Cobbles\"
depth_map = \"textures/height.png\"
[[material]]
name = \"Paper\"
diffuse_transmission = 0.6
[[material]]
name = \"Pane\"
blend = \"multiply\"
[[material]]
name = \"Sand\"
textured = {}
[[material]]
name = \"Bricks\"
textured = { cells = 0.0, scales_from = 0.0, wander = 0.15 }",
        ))
        .unwrap();
        let sand = read
            .materials
            .iter()
            .find(|material| material.name == "Sand")
            .unwrap();
        let laid = sand.textured.unwrap();
        assert_eq!(
            (laid.cells, laid.turn_deg, laid.contrast),
            (1.5, 180.0, 4.0)
        );
        assert_eq!(
            (laid.scales_from, laid.scales_step, laid.relief),
            (8.0, 4.0, 0.75)
        );
        let bricks = read
            .materials
            .iter()
            .find(|material| material.name == "Bricks")
            .unwrap();
        assert_eq!(bricks.textured.unwrap().cells, 0.0);
        assert_eq!(bricks.textured.unwrap().scales_from, 0.0);
        assert_eq!(bricks.textured.unwrap().wander, 0.15);
        assert!(read.materials[0].textured.is_none());
        assert_eq!(read.lights.len(), 2);
        assert_eq!(read.lights[0].kind, LightKind::Area);
        assert_eq!(read.lights[0].range, 20.0);
        assert!(read.lights[1].shadows);
        assert_eq!(read.decals[0].turn_deg, 0.0);
        assert_eq!(read.fogs[0].color, [1.0, 1.0, 1.0]);
        assert_eq!(read.materials[0].parallax_depth, 0.05);
        assert_eq!(read.materials[1].diffuse_transmission, Some(0.6));
        assert_eq!(read.materials[2].blend, Some(Blend::Multiply));
        assert_eq!(read.materials[0].blend, None);
        let effects = read.effects.unwrap();
        assert_eq!(effects.focus.unwrap().f_stops, 0.25);
        assert!(effects.air.unwrap().shafts);
        assert!(effects.shutter.is_none());

        let wrong = |more: &str| parse(&manifest(more)).unwrap_err();
        assert!(
            wrong(
                "[[light]]
kind = \"area\"
position = [0.0, 3.0, 0.0]
look_at = [0.0, 0.0, 0.0]
lumens = 1.0"
            )
            .contains("size")
        );
        assert!(
            wrong(
                "[[light]]
kind = \"spot\"
position = [0.0, 3.0, 0.0]
lumens = 1.0"
            )
            .contains("look_at")
        );
        assert!(
            wrong(
                "[[decal]]
image = \"../arrow.png\"
position = [0.0, 1.0, -6.0]
normal = [0.0, 0.0, 1.0]
size = [0.8, 0.8]"
            )
            .contains("inside the pack")
        );
        assert!(
            wrong(
                "[[material]]
name = \"Paper\"
diffuse_transmission = 1.5"
            )
            .contains("from 0 to 1")
        );
        assert!(
            wrong(
                "[[material]]
name = \"Sand\"
textured = { turn_deg = 270.0 }"
            )
            .contains("turn_deg")
        );
        assert!(
            wrong(
                "[[material]]
name = \"Sand\"
textured = { scales_step = 1.0 }"
            )
            .contains("scales_step")
        );
        assert!(
            wrong(
                "[effects.focus]
distance = 0.0"
            )
            .contains("effects.focus")
        );
    }

    #[test]
    fn scatter_and_sequences_name_files_inside_the_pack() {
        let manifest = |more: &str| {
            format!(
                "format = 1
id = \"a\"
name = \"A\"
version = \"1\"
license = \"x\"
[[file]]
path = \"a.glb\"
[[layer]]
id = \"flood\"
name = \"Flood\"
{more}"
            )
        };
        let read = parse(&manifest(
            "[[scatter]]
table = \"scatter/trees.scatter\"
prototypes = \"protos/trees.glb\"
[[sequence]]
layer = \"flood\"
path = \"flood/flood.geocache\"
speed = 0.75",
        ))
        .unwrap();
        assert_eq!(read.scatters.len(), 1);
        assert_eq!(read.scatters[0].prototypes, "protos/trees.glb");
        assert_eq!(read.scatters[0].layer, None);
        assert_eq!(read.sequences[0].speed, 0.75);
        assert!(read.sequences[0].repeat);

        let wrong = |more: &str| parse(&manifest(more)).unwrap_err();
        assert!(
            wrong(
                "[[scatter]]
table = \"../trees.scatter\"
prototypes = \"trees.glb\""
            )
            .contains("inside the pack")
        );
        assert!(
            wrong(
                "[[scatter]]
table = \"t.scatter\"
prototypes = \"t.glb\"
layer = \"tide\""
            )
            .contains("`tide`")
        );
        assert!(
            wrong(
                "[[sequence]]
path = \"f.geocache\"
speed = 0.0"
            )
            .contains("speed")
        );
    }

    #[test]
    fn a_pack_is_whole_without_its_optional_files() {
        let root = std::env::temp_dir().join(format!("brt-packs-optional-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("packs/a");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.glb"), b"glTF").unwrap();
        let manifest = |optional: bool| {
            format!(
                r#"format = 1
id = "a"
name = "A"
version = "1"
license = "x"
[[file]]
path = "a.glb"
[[layer]]
id = "knight"
name = "Knight"
[[file]]
path = "knight/knight.glb"
layer = "knight"
animated = true
optional = {optional}
"#
            )
        };
        std::fs::write(dir.join(MANIFEST), manifest(true)).unwrap();
        let pack = read(&dir, Origin::Installed).unwrap();
        assert_eq!(pack.state, State::Ready);
        assert!(pack.manifest.files[1].animated && pack.manifest.files[1].optional);
        // The same file not marked optional: the pack is not whole.
        std::fs::write(dir.join(MANIFEST), manifest(false)).unwrap();
        assert!(
            read(&dir, Origin::Installed)
                .unwrap_err()
                .contains("knight/knight.glb")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(later("1.1.0", "1.0.0"));
        assert!(later("1.10", "1.9.3"));
        assert!(later("2", "1.9"));
        assert!(!later("1.0", "1.0.0"));
        assert!(!later("1.0.0", "1.1.0"));
        assert!(!later("next", "1.0.0"));
        assert!(!later("1.0.0", "next"));
    }

    #[test]
    fn a_later_bundled_manifest_is_fetched_over_an_older_install() {
        let root = std::env::temp_dir().join(format!("brt-packs-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let source = |n: u8, size: u64| {
            format!(
                "[[source]]\nurl = \"https://example.org/{n}.zip\"\nsize = {size}\nsha256 = \"{}\"\ntake = [\"*\"]\n",
                format!("{n:02x}").repeat(32)
            )
        };
        let manifest = |version: &str, sources: &str| {
            format!(
                "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"{version}\"\nlicense = \"x\"\n[[file]]\npath = \"a.glb\"\n{sources}"
            )
        };
        // Installed at 1.0.0 with its one source in.
        let installed = root.join("packs/a");
        std::fs::create_dir_all(installed.join(install::FETCH_DIR)).unwrap();
        std::fs::write(installed.join("a.glb"), b"glTF").unwrap();
        std::fs::write(installed.join(MANIFEST), manifest("1.0.0", &source(1, 100))).unwrap();
        std::fs::write(
            installed
                .join(install::FETCH_DIR)
                .join(format!("{}.done", "01".repeat(32))),
            "",
        )
        .unwrap();
        // The engine ships 1.1.0, which downloads a second source.
        let bundled = root.join("assets/packs/a");
        std::fs::create_dir_all(&bundled).unwrap();
        let both = format!("{}{}", source(1, 100), source(2, 250));
        std::fs::write(bundled.join(MANIFEST), manifest("1.1.0", &both)).unwrap();
        std::fs::write(bundled.join("card.jpg"), b"a picture").unwrap();

        let (packs, problems) = scan(&root);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].manifest.version, "1.1.0");
        assert_eq!(packs[0].origin, Origin::Bundled);
        // Only the source that is not in yet is to be downloaded.
        assert_eq!(packs[0].state, State::Fetch { bytes: 250 });

        // The second source in as well, the installed manifest still the old
        // one: the later manifest over the installed files, and whole.
        std::fs::write(
            installed
                .join(install::FETCH_DIR)
                .join(format!("{}.done", "02".repeat(32))),
            "",
        )
        .unwrap();
        let (packs, _) = scan(&root);
        assert_eq!(packs[0].manifest.version, "1.1.0");
        assert_eq!(packs[0].origin, Origin::Installed);
        assert_eq!(packs[0].state, State::Ready);
        assert_eq!(packs[0].asset("a.glb"), "packs://a/a.glb");
        // And the installed folder has what came with the later manifest:
        // its picture, and the manifest itself.
        assert!(installed.join("card.jpg").is_file());
        assert!(
            std::fs::read_to_string(installed.join(MANIFEST))
                .unwrap()
                .contains("1.1.0")
        );

        // The same version installed: the installed pack is the pack.
        std::fs::write(installed.join(MANIFEST), manifest("1.1.0", &source(1, 100))).unwrap();
        let (packs, _) = scan(&root);
        assert_eq!(packs[0].origin, Origin::Installed);
        assert_eq!(packs[0].state, State::Ready);
        assert_eq!(packs[0].manifest.sources.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The packs in this repository's `assets/packs` read, and each has the
    /// files its manifest names: what ships is what the build understands.
    #[test]
    fn the_packs_that_ship_read() {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/packs");
        let mut read = Vec::new();
        for entry in std::fs::read_dir(&shipped).unwrap() {
            let dir = entry.unwrap().path();
            let Ok(text) = std::fs::read_to_string(dir.join("pack.toml")) else {
                continue;
            };
            let manifest =
                parse(&text).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
            assert_eq!(
                Some(manifest.id.as_str()),
                dir.file_name().and_then(|name| name.to_str())
            );
            read.push(manifest);
        }
        let range = read
            .iter()
            .find(|manifest| manifest.id == "proving-ground")
            .expect("the Proving Ground ships");
        // Its two yards: the range, which moves, and the gallery beside it.
        for file in &range.files {
            assert!(shipped.join("proving-ground").join(&file.path).is_file());
        }
        assert!(range.files[0].animated);
        assert_ne!(range.files[1].transform(), Transform::IDENTITY);
        // Its second camera goes along the front of it and back.
        let orbit = range.cameras[1].orbit.expect("a camera that moves");
        assert!(orbit.inwards && orbit.swing_deg > 0.0);
        assert!(read.iter().any(|manifest| manifest.id == "classroom"));

        // The Harbour ships whole too: a sea with a swell and a shore, a
        // basin that fills from its springs, and what floats on both.
        let harbour = read
            .iter()
            .find(|manifest| manifest.id == "harbour")
            .expect("the Harbour ships");
        for file in &harbour.files {
            assert!(shipped.join("harbour").join(&file.path).is_file());
        }
        let sea = &harbour.water[0];
        assert!(sea.swell > 0.0 && sea.shore && sea.endless && !sea.fills);
        let basin = &harbour.water[1];
        assert!(basin.fills && basin.filled_to.is_none());
        assert!(harbour.springs.iter().any(|spring| spring.rate > 0.0));
        assert!(harbour.springs.iter().any(|spring| spring.rate < 0.0));
        assert!(harbour.floats.iter().any(|float| float.stirs > 0.0));
        assert!(harbour.floats.iter().any(|float| float.keel > 0.0));
    }
}
