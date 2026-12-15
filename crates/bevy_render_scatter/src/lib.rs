//! Scatter for Bevy.
//!
//! A forest is a few trees, many times. A scene file that says so (USD's
//! point instancers) is small; glTF cannot say it short of a node for every
//! copy. A [`ScatterTable`] (a `.scatter` file) is the whole list: every copy
//! the scene's author placed, sorted into cells, and for each kind of plant
//! its mesh at several levels of detail. Nothing in it is chosen for a
//! camera or a GPU.
//!
//! A table can also be made in code ([`ScatterTable::from_copies`]), from
//! copies placed by rules over the ground ([`grow`]), and drawn with meshes
//! made in code and any material ([`ScatterParts`],
//! [`ScatterMaterialPlugin`]): bevy_vegetation's trees are.
//!
//! What is drawn of it is decided as the game runs, by one rule
//! ([`ScatterDetail`]) applied from where the camera is:
//!
//! - a copy gets the level of detail whose triangles its size on screen can
//!   show (so many triangles for each pixel it covers);
//! - of copies too small on screen to tell apart, a share is drawn, and
//!   below a least size none;
//! - cells are placed and taken away as the camera moves;
//! - except that a kind whose author gave it a distance ([`Kind::whole_within`],
//!   as Unreal's cull distances do) has every copy within it drawn, as its
//!   author drew it.
//!
//! One setting scales the rule: [`ScatterDetail::LOW`] to
//! [`ScatterDetail::ULTRA`]. [`ScatterStats`] says what it came to, so a
//! measurement can name the detail it was taken at.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_render_scatter::{Scatter, ScatterDetail, ScatterPlugin, ScatterViewer};
//!
//! App::new()
//!     .add_plugins((DefaultPlugins, ScatterPlugin))
//!     .insert_resource(ScatterDetail::HIGH)
//!     .add_systems(Startup, |mut commands: Commands, assets: Res<AssetServer>| {
//!         commands.spawn((Camera3d::default(), ScatterViewer));
//!         commands.spawn(Scatter {
//!             table: assets.load("forest.scatter"),
//!             prototypes: Some(assets.load("trees.glb")),
//!         });
//!     })
//!     .run();
//! ```
//!
//! Each copy that is drawn is an ordinary entity with a `Mesh3d` and a
//! `StandardMaterial`, which is all Bevy needs to draw them together: it
//! batches entities that share a mesh and a material into instanced draws
//! and culls them on the GPU. Nothing here draws anything.
//!
//! What this is not: Bevy has no way to draw a copy without an entity, so
//! the number of copies in the world at once is bounded
//! ([`ScatterDetail::most_entities`], [`ScatterDetail::most_triangles`]),
//! and a forest to the horizon wants
//! impostors or merged far cells, which are not here yet.

pub mod grow;

use std::marker::PhantomData;
use std::ops::Range;

use bevy::{
    asset::{Asset, AssetLoader, LoadContext, io::Reader},
    gltf::{Gltf, GltfMaterial, GltfMesh},
    light::NotShadowCaster,
    platform::collections::HashMap,
    prelude::*,
};

/// Adds the [`ScatterTable`] asset, its loader, [`Scatter`],
/// [`ScatterDetail`] and [`ScatterStats`].
pub struct ScatterPlugin;

impl Plugin for ScatterPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<ScatterTable>()
            .register_asset_loader(ScatterLoader)
            .init_resource::<ScatterDetail>()
            .init_resource::<ScatterStats>()
            .configure_sets(
                Update,
                (Stage::Resolve, Stage::Place, Stage::Count)
                    .chain()
                    .in_set(ScatterSystems),
            )
            .add_systems(Update, (give_up_on_failed, resolve).in_set(Stage::Resolve))
            .add_systems(Update, count.in_set(Stage::Count))
            .add_plugins(ScatterMaterialPlugin::<StandardMaterial>::default());
    }
}

/// Draws scatters whose [`ScatterParts`] are of material `M`. The
/// [`ScatterPlugin`] adds it for `StandardMaterial`; add it for another
/// material a scatter is drawn with.
pub struct ScatterMaterialPlugin<M: Material>(PhantomData<M>);

impl<M: Material> Default for ScatterMaterialPlugin<M> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<M: Material> Plugin for ScatterMaterialPlugin<M> {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, resolve_made::<M>.in_set(Stage::Resolve))
            .add_systems(Update, place::<M>.in_set(Stage::Place));
    }
}

/// The systems that place scatters, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScatterSystems;

/// The steps of [`ScatterSystems`], in order.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Stage {
    Resolve,
    Place,
    Count,
}

/// On the camera the scatter is drawn for: detail is chosen by size on its
/// screen. With no such camera nothing is placed.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct ScatterViewer;

/// How much of a scatter is drawn: the rule every copy is put to, from where
/// the [`ScatterViewer`] is.
///
/// A copy's *size* is the width of its bounding sphere on screen, in pixels.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ScatterDetail {
    /// The triangles a copy may have for each pixel it covers. It is drawn
    /// at its finest level within that; where even its coarsest level has
    /// more, a share of the copies is drawn instead.
    pub triangles_per_pixel: f32,
    /// At this size and above every copy is drawn. Below it copies overlap
    /// more than they show, and the share drawn falls with the area a copy
    /// covers; those that are drawn are enlarged to keep the ground covered.
    pub full_pixels: f32,
    /// Below this size nothing is drawn.
    pub least_pixels: f32,
    /// At this size and above a copy casts shadows.
    pub shadow_pixels: f32,
    /// The most entities the scatters may have in the world together: Bevy
    /// needs one for each mesh of each copy. Where the rule comes to more,
    /// it is scaled down for all of them alike until it fits
    /// ([`ScatterStats::scale`]): everything is still there, coarser and
    /// thinner.
    pub most_entities: usize,
    /// The most triangles they may come to together, before culling. The
    /// rule alone follows the scene: where plants stand thick, or the view
    /// is a narrow one, it asks for more than a GPU has. It is scaled down
    /// to fit, as above.
    pub most_triangles: u64,
}

impl ScatterDetail {
    /// For a GPU that shares its memory with the system.
    ///
    /// The four differ more in how many copies are drawn than in how each
    /// is drawn: a plant reduced past what its leaves can take reads as
    /// broken, and fewer whole plants do not.
    pub const LOW: Self = Self {
        triangles_per_pixel: 0.012,
        full_pixels: 320.0,
        least_pixels: 4.0,
        shadow_pixels: 700.0,
        most_entities: 80_000,
        most_triangles: 8_000_000,
    };
    pub const MEDIUM: Self = Self {
        triangles_per_pixel: 0.025,
        full_pixels: 220.0,
        least_pixels: 4.0,
        shadow_pixels: 400.0,
        most_entities: 160_000,
        most_triangles: 20_000_000,
    };
    pub const HIGH: Self = Self {
        triangles_per_pixel: 0.045,
        full_pixels: 150.0,
        least_pixels: 4.0,
        shadow_pixels: 250.0,
        most_entities: 260_000,
        most_triangles: 45_000_000,
    };
    pub const ULTRA: Self = Self {
        triangles_per_pixel: 0.1,
        full_pixels: 80.0,
        least_pixels: 4.0,
        shadow_pixels: 120.0,
        most_entities: 400_000,
        most_triangles: 120_000_000,
    };

    /// What is drawn of a copy of this size on screen, of a kind with these
    /// levels (finest first): nothing, or a level and a share.
    pub fn choose(&self, size: f32, levels: &[Level]) -> Option<Choice> {
        if !(size.is_finite() && size >= self.least_pixels) || levels.is_empty() {
            return None;
        }
        let budget = self.triangles_per_pixel * std::f32::consts::FRAC_PI_4 * size * size;
        let level = levels
            .iter()
            .position(|level| level.triangles as f32 <= budget)
            .unwrap_or(levels.len() - 1);
        let afford = (budget / levels[level].triangles.max(1) as f32).min(1.0);
        let crowd = (size / self.full_pixels).powi(2).min(1.0);
        let share = (afford * crowd * SHARES as f32).round() as u8;
        (share > 0).then_some(Choice {
            level: level as u8,
            share,
            shadows: size >= self.shadow_pixels,
        })
    }

    /// What is drawn of a copy of this size within its kind's
    /// [`Kind::whole_within`]: every such copy, as its author placed it, at
    /// the finest of its levels whose triangles its size can show (else its
    /// coarsest), however small it is. The author's distance stands for the
    /// share and the least size: small things the author meant to be seen
    /// (grass, pebbles, the props of a market) are not left out for being
    /// small. What all of them come to is still held to
    /// [`ScatterDetail::most_entities`] and [`ScatterDetail::most_triangles`],
    /// by drawing them whole over less of the distance.
    pub fn whole(&self, size: f32, levels: &[Level]) -> Option<Choice> {
        if levels.is_empty() || size.is_nan() {
            return None;
        }
        let budget = self.triangles_per_pixel * std::f32::consts::FRAC_PI_4 * size * size;
        let level = levels
            .iter()
            .position(|level| level.triangles as f32 <= budget)
            .unwrap_or(levels.len() - 1);
        Some(Choice {
            level: level as u8,
            share: SHARES,
            shadows: size >= self.shadow_pixels,
        })
    }

    /// The least size at which anything of a kind with these levels is
    /// drawn.
    fn least_size(&self, levels: &[Level]) -> f32 {
        let (mut low, mut high) = (self.least_pixels, self.least_pixels.max(1.0) * 4096.0);
        if self.choose(low, levels).is_some() {
            return low;
        }
        for _ in 0..24 {
            let middle = 0.5 * (low + high);
            if self.choose(middle, levels).is_some() {
                high = middle;
            } else {
                low = middle;
            }
        }
        high
    }
}

impl ScatterDetail {
    /// This detail scaled down: so much of the triangles for each pixel,
    /// and as much fewer copies.
    fn scaled(&self, scale: f32) -> Self {
        Self {
            triangles_per_pixel: self.triangles_per_pixel * scale,
            full_pixels: self.full_pixels / scale.sqrt(),
            ..*self
        }
    }
}

/// The detail is scaled down a step at a time, each this much of the last,
/// and no further than [`LEAST_SCALE`]: past that the farthest cells are
/// left out.
const SCALE_STEP: f32 = 0.8;
const LEAST_SCALE: f32 = 0.05;
/// How far over what it may have the scatter is let run before it is
/// scaled down, so that a view on the line does not go back and forth.
const OVER: f64 = 1.1;

impl Default for ScatterDetail {
    fn default() -> Self {
        Self::MEDIUM
    }
}

/// The four settings of [`ScatterDetail`] by name, for a menu and for a
/// measurement to say which it ran at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DetailPreset {
    Low,
    #[default]
    Medium,
    High,
    Ultra,
}

impl DetailPreset {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    pub fn detail(self) -> ScatterDetail {
        match self {
            Self::Low => ScatterDetail::LOW,
            Self::Medium => ScatterDetail::MEDIUM,
            Self::High => ScatterDetail::HIGH,
            Self::Ultra => ScatterDetail::ULTRA,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
        }
    }

    /// The preset a detail is, if it is one of them.
    pub fn of(detail: &ScatterDetail) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.detail() == *detail)
    }
}

/// A share is so many of [`SHARES`].
const SHARES: u8 = 64;

/// What is drawn of a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Choice {
    /// Which of its kind's levels.
    pub level: u8,
    /// The share of such copies that is drawn, in 64ths: 64 is all of them.
    pub share: u8,
    pub shadows: bool,
}

impl Choice {
    /// How much larger a copy is drawn for those of its like that are not:
    /// as much as keeps the ground covered, up to four parts in ten: more,
    /// and a far tree is no longer the size its author gave it.
    pub fn enlarged(&self) -> f32 {
        (SHARES as f32 / self.share.max(1) as f32).sqrt().min(1.4)
    }
}

/// Whether the copy at `index` is among a share's. A larger share keeps all
/// that a smaller one keeps, so copies do not change places as the share
/// changes.
pub fn kept(index: u32, share: u8) -> bool {
    (index.wrapping_mul(2_654_435_761) >> 26) < share as u32
}

/// The width of a sphere on screen, in pixels: `focal` is the height of the
/// view in pixels over twice the tangent of half its field of view.
pub fn size_on_screen(radius: f32, distance: f32, focal: f32) -> f32 {
    2.0 * radius * focal / distance.max(NEAREST)
}

/// No copy is taken to be nearer than this, in metres.
const NEAREST: f32 = 0.5;

/// What the scatters came to, this frame. A measurement that names
/// [`ScatterDetail`] and these can be compared with another.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ScatterStats {
    /// Copies in the tables.
    pub copies: usize,
    /// Copies in the world.
    pub drawn: usize,
    /// Entities they are: one for each mesh of each copy.
    pub entities: usize,
    /// Triangles of the copies in the world, before culling.
    pub triangles: u64,
    /// Copies the rule would draw that [`ScatterDetail::most_entities`] or
    /// [`ScatterDetail::most_triangles`] left out.
    pub beyond: usize,
    /// Scatters whose files are not in yet, or whose cells are still being
    /// placed.
    pub waiting: usize,
    /// How much of the detail asked for is given: 1, or less where the
    /// rule alone came to more than [`ScatterDetail::most_triangles`] or
    /// [`ScatterDetail::most_entities`] and was scaled down to fit.
    pub scale: f32,
}

impl Default for ScatterStats {
    fn default() -> Self {
        Self {
            copies: 0,
            drawn: 0,
            entities: 0,
            triangles: 0,
            beyond: 0,
            waiting: 0,
            scale: 1.0,
        }
    }
}

const MAGIC: &[u8; 8] = b"BRTSCAT3";
/// The format before kinds had [`Kind::whole_within`]; still read.
const MAGIC_2: &[u8; 8] = b"BRTSCAT2";
/// A copy in the file: position, rotation (a quaternion) and one scale.
const COPY: usize = 32;
/// Cells are swept in blocks of this many a side.
const BLOCK: i32 = 8;

/// One mesh of a [`Kind`].
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// The name of the mesh in the prototypes' glTF file.
    pub mesh: String,
    pub triangles: u32,
}

/// One kind of thing a table places: a plant, a rock.
#[derive(Clone, Debug, PartialEq)]
pub struct Kind {
    pub name: String,
    /// The radius of its bounding sphere as modelled, in metres.
    pub radius: f32,
    /// Its mesh, finest first.
    pub levels: Vec<Level>,
    /// The distance, in metres, within which its author drew every copy:
    /// Unreal's cull distance of a grass variety or a foliage type.
    /// Within it every copy is drawn ([`ScatterDetail::whole`]), and beyond
    /// it the rule decides as for any other kind. 0 is none (the rule
    /// alone), infinity everywhere (a cull distance of 0 in Unreal: never
    /// culled). Where all scatters together come to more than may be, the
    /// distance is shortened for all alike.
    pub whole_within: f32,
}

/// The copies of one kind in one cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub cell: IVec2,
    pub kind: usize,
    /// Its copies, as a range of [`ScatterTable::copies`].
    pub copies: Range<usize>,
    /// The box its copies' positions are in.
    pub min: Vec3,
    pub max: Vec3,
    /// The largest scale among them.
    pub scale: f32,
}

/// A copy: where, which way, how large.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

/// A group of neighbouring cells, swept or skipped as one.
#[derive(Clone, Debug)]
struct Block {
    min: Vec3,
    max: Vec3,
    /// The largest bounding radius among its copies.
    radius: f32,
    runs: Range<usize>,
}

/// Every copy of a scene's scatter, in cells.
#[derive(Asset, TypePath, Clone, Debug)]
pub struct ScatterTable {
    /// The side of a cell, in metres.
    pub cell_size: f32,
    pub kinds: Vec<Kind>,
    /// Sorted so that the cells of a block follow one another.
    pub runs: Vec<Run>,
    pub copies: Vec<Placement>,
    blocks: Vec<Block>,
    /// For each kind, how many copies it has and over how much ground.
    spread: Vec<Spread>,
}

/// How many copies a kind has in a table, and the area (square metres) of
/// the box their positions are in, seen from above.
#[derive(Clone, Copy, Debug, Default)]
struct Spread {
    copies: u32,
    area: f32,
}

/// What it costs to draw a kind whole within its author's distance, for
/// [`whole_reaches`].
#[derive(Clone, Copy, Debug)]
struct WholeCost {
    /// The author's distance (may be infinite).
    within: f32,
    copies: f64,
    /// Copies a square metre.
    density: f64,
    /// Triangles and entities a copy.
    triangles: f64,
    entities: f64,
}

/// How far each kind is drawn whole, so that together they come to no
/// more than `most_triangles` and `most_entities`: the budget is shared
/// out fairly between the kinds (water-filling). A kind that needs less
/// than an equal share is drawn whole over all of its author's distance;
/// the rest share what is left, each over as much of its distance as its
/// share pays for (copies a viewer has around it grow with the square of
/// the distance). So a forest of heavy trees with no coarser levels cannot
/// take the grass, the pebbles and the props of a market with it.
fn whole_reaches(costs: &[WholeCost], most_triangles: f64, most_entities: f64) -> Vec<f32> {
    let around = |cost: &WholeCost, reach: f64| {
        (cost.density * std::f64::consts::PI * reach * reach).min(cost.copies)
    };
    let mut reaches: Vec<f32> = costs.iter().map(|cost| cost.within).collect();
    for (budget, per) in [
        (
            most_triangles,
            (|cost: &WholeCost| cost.triangles) as fn(&WholeCost) -> f64,
        ),
        (most_entities, |cost: &WholeCost| cost.entities),
    ] {
        let full: Vec<f64> = costs
            .iter()
            .map(|cost| around(cost, cost.within as f64) * per(cost))
            .collect();
        let mut order: Vec<usize> = (0..costs.len()).collect();
        order.sort_by(|a, b| full[*a].total_cmp(&full[*b]));
        let mut left = budget.max(0.0);
        for (place, index) in order.iter().enumerate() {
            let share = left / (order.len() - place) as f64;
            let quota = full[*index].min(share);
            left -= quota;
            if full[*index] > quota {
                let cost = &costs[*index];
                let each = cost.density * std::f64::consts::PI * per(cost);
                let reach = if each > 0.0 {
                    (quota / each).sqrt() as f32
                } else {
                    cost.within
                };
                reaches[*index] = reaches[*index].min(reach);
            }
        }
    }
    reaches
}

/// Why a file is not a scatter table.
#[derive(Debug)]
pub enum TableError {
    Io(std::io::Error),
    Format(String),
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Format(what) => write!(f, "not a scatter table: {what}"),
        }
    }
}

impl std::error::Error for TableError {}

impl From<std::io::Error> for TableError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl ScatterTable {
    /// Reads a `.scatter` file's bytes (little-endian):
    ///
    /// ```text
    /// 8    "BRTSCAT3"
    /// f32  the side of a cell, in metres
    /// u32  kinds, u32 runs, u32 copies
    /// per kind:  u16 length of its name, the name (UTF-8), f32 radius,
    ///            f32 whole within (metres; 0 none, infinity everywhere),
    ///            u16 levels, and per level, finest first:
    ///                u16 length of its mesh's name, the name, u32 triangles
    /// per run:   i32 cell x, i32 cell z, u32 kind, u32 first copy,
    ///            u32 copies
    /// per copy:  f32 x 3 position, f32 x 4 rotation (x, y, z, w),
    ///            f32 scale
    /// ```
    ///
    /// A run is the copies of one kind in one cell; a copy's cell is its
    /// position's x and z over the cell's side, rounded down. A
    /// `"BRTSCAT2"` file is the same without "whole within" (0 for all).
    pub fn from_bytes(data: &[u8]) -> Result<Self, TableError> {
        let wrong = |what: &str| TableError::Format(what.into());
        let has_whole = match data.get(..8) {
            Some(magic) if data.len() >= 24 && magic == MAGIC => true,
            Some(magic) if data.len() >= 24 && magic == MAGIC_2 => false,
            _ => return Err(wrong("it does not begin with BRTSCAT3 or BRTSCAT2")),
        };
        let mut at: usize = 8;
        let mut take = |length: usize| -> Result<&[u8], TableError> {
            let end = at
                .checked_add(length)
                .filter(|end| *end <= data.len())
                .ok_or_else(|| TableError::Format("it ends before it says it does".into()))?;
            let bytes = &data[at..end];
            at = end;
            Ok(bytes)
        };
        let u16_of = |bytes: &[u8]| u16::from_le_bytes(bytes.try_into().unwrap()) as usize;
        let u32_of = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap()) as usize;
        let i32_of = |bytes: &[u8]| i32::from_le_bytes(bytes.try_into().unwrap());
        let f32_of = |bytes: &[u8]| f32::from_le_bytes(bytes.try_into().unwrap());
        let text = |bytes: &[u8]| {
            std::str::from_utf8(bytes)
                .map(str::to_string)
                .map_err(|_| TableError::Format("a name that is not text".into()))
        };
        let cell_size = f32_of(take(4)?);
        if !(cell_size.is_finite() && cell_size > 0.0) {
            return Err(wrong("a cell has no size"));
        }
        let kind_count = u32_of(take(4)?);
        let run_count = u32_of(take(4)?);
        let copy_count = u32_of(take(4)?);
        let mut kinds = Vec::with_capacity(kind_count.min(4096));
        for _ in 0..kind_count {
            let length = u16_of(take(2)?);
            let name = text(take(length)?)?;
            let radius = f32_of(take(4)?);
            if !(radius.is_finite() && radius > 0.0) {
                return Err(TableError::Format(format!("`{name}` has no size")));
            }
            let whole_within = if has_whole { f32_of(take(4)?) } else { 0.0 };
            if whole_within.is_nan() || whole_within < 0.0 {
                return Err(TableError::Format(format!(
                    "`{name}` is drawn whole within no distance"
                )));
            }
            let level_count = u16_of(take(2)?);
            if level_count == 0 || level_count > u8::MAX as usize {
                return Err(TableError::Format(format!(
                    "`{name}` has no mesh, or too many"
                )));
            }
            let mut levels = Vec::with_capacity(level_count);
            for _ in 0..level_count {
                let length = u16_of(take(2)?);
                let mesh = text(take(length)?)?;
                let triangles = u32_of(take(4)?) as u32;
                levels.push(Level { mesh, triangles });
            }
            kinds.push(Kind {
                name,
                radius,
                levels,
                whole_within,
            });
        }
        let mut listed = Vec::with_capacity(run_count.min(1 << 20));
        for _ in 0..run_count {
            let cell = IVec2::new(i32_of(take(4)?), i32_of(take(4)?));
            let kind = u32_of(take(4)?);
            let first = u32_of(take(4)?);
            let count = u32_of(take(4)?);
            if kind >= kinds.len() {
                return Err(wrong("a run of a kind the table does not have"));
            }
            if count == 0 || first.checked_add(count).is_none_or(|end| end > copy_count) {
                return Err(wrong("a run of copies the table does not hold"));
            }
            listed.push((cell, kind, first..first + count));
        }
        let raw = take(
            copy_count
                .checked_mul(COPY)
                .ok_or_else(|| wrong("more copies than can be"))?,
        )?;
        let copies: Vec<Placement> = raw
            .as_chunks::<COPY>()
            .0
            .iter()
            .map(|copy| {
                let value = |n: usize| f32_of(&copy[n * 4..n * 4 + 4]);
                Placement {
                    translation: Vec3::new(value(0), value(1), value(2)),
                    rotation: Quat::from_xyzw(value(3), value(4), value(5), value(6)).normalize(),
                    scale: value(7),
                }
            })
            .collect();
        if copies.iter().any(|copy| {
            !(copy.translation.is_finite() && copy.rotation.is_finite() && copy.scale > 0.0)
        }) {
            return Err(wrong("a copy that is nowhere, or of no size"));
        }

        Ok(Self::assemble(cell_size, kinds, listed, copies))
    }

    /// A table of `copies`, each of a kind of `kinds`, in cells
    /// `cell_size` metres a side: a table made in code (by [`grow`], or
    /// anything else). Kinds are as a file lists them.
    pub fn from_copies(cell_size: f32, kinds: Vec<Kind>, placed: Vec<(usize, Placement)>) -> Self {
        let cell_size = cell_size.max(0.01);
        let cell_of = |at: Vec3| (at.xz() / cell_size).floor().as_ivec2();
        let mut placed: Vec<(usize, Placement)> = placed
            .into_iter()
            .filter(|(kind, copy)| {
                *kind < kinds.len() && copy.translation.is_finite() && copy.scale > 0.0
            })
            .collect();
        placed.sort_by_key(|(kind, copy)| {
            let cell = cell_of(copy.translation);
            (cell.x, cell.y, *kind)
        });
        let mut listed: Vec<(IVec2, usize, Range<usize>)> = Vec::new();
        for (index, (kind, copy)) in placed.iter().enumerate() {
            let cell = cell_of(copy.translation);
            match listed.last_mut() {
                Some((at, of, range)) if *at == cell && of == kind => range.end = index + 1,
                _ => listed.push((cell, *kind, index..index + 1)),
            }
        }
        let copies = placed.into_iter().map(|(_, copy)| copy).collect();
        Self::assemble(cell_size, kinds, listed, copies)
    }

    /// The table of runs of copies, sorted into blocks.
    fn assemble(
        cell_size: f32,
        kinds: Vec<Kind>,
        mut listed: Vec<(IVec2, usize, Range<usize>)>,
        copies: Vec<Placement>,
    ) -> Self {
        let block_of = |cell: IVec2| cell.div_euclid(IVec2::splat(BLOCK));
        listed.sort_by_key(|(cell, kind, _)| {
            let block = block_of(*cell);
            (block.x, block.y, cell.x, cell.y, *kind)
        });
        let runs: Vec<Run> = listed
            .into_iter()
            .map(|(cell, kind, range)| {
                let mut run = Run {
                    cell,
                    kind,
                    min: Vec3::INFINITY,
                    max: Vec3::NEG_INFINITY,
                    scale: 0.0,
                    copies: range,
                };
                for copy in &copies[run.copies.clone()] {
                    run.min = run.min.min(copy.translation);
                    run.max = run.max.max(copy.translation);
                    run.scale = run.scale.max(copy.scale);
                }
                run
            })
            .collect();
        let mut blocks: Vec<Block> = Vec::new();
        for (index, run) in runs.iter().enumerate() {
            let radius = kinds[run.kind].radius * run.scale;
            match blocks.last_mut() {
                Some(block) if block_of(runs[block.runs.start].cell) == block_of(run.cell) => {
                    block.min = block.min.min(run.min);
                    block.max = block.max.max(run.max);
                    block.radius = block.radius.max(radius);
                    block.runs.end = index + 1;
                }
                _ => blocks.push(Block {
                    min: run.min,
                    max: run.max,
                    radius,
                    runs: index..index + 1,
                }),
            }
        }
        let mut spread = vec![Spread::default(); kinds.len()];
        let mut bounds = vec![(Vec2::INFINITY, Vec2::NEG_INFINITY); kinds.len()];
        for run in &runs {
            spread[run.kind].copies += run.copies.len() as u32;
            let (low, high) = &mut bounds[run.kind];
            *low = low.min(run.min.xz());
            *high = high.max(run.max.xz());
        }
        for (spread, (low, high)) in spread.iter_mut().zip(bounds) {
            let size = (high - low).max(Vec2::ONE);
            spread.area = if size.is_finite() {
                size.x * size.y
            } else {
                1.0
            };
        }
        Self {
            cell_size,
            kinds,
            runs,
            copies,
            blocks,
            spread,
        }
    }
}

/// Loads `.scatter` files.
#[derive(Default, TypePath)]
pub struct ScatterLoader;

impl AssetLoader for ScatterLoader {
    type Asset = ScatterTable;
    type Settings = ();
    type Error = TableError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<ScatterTable, TableError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        ScatterTable::from_bytes(&bytes)
    }

    fn extensions(&self) -> &[&str] {
        &["scatter"]
    }
}

/// Places the copies of a [`ScatterTable`] around the [`ScatterViewer`], as
/// descendants of its entity. The entity's transform moves them all.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct Scatter {
    pub table: Handle<ScatterTable>,
    /// The glTF file whose named meshes the table's kinds are made of.
    /// `None` for a scatter whose meshes are made in code: it has
    /// [`ScatterParts`] of its own.
    pub prototypes: Option<Handle<Gltf>>,
}

/// The meshes of a [`Scatter`]'s kinds, each with the material it is drawn
/// with: for each kind (as the table lists them), for each level (finest
/// first), its parts. A scatter from a glTF file is given these; one made
/// in code is spawned with them.
#[derive(Component, Clone, Debug)]
pub struct ScatterParts<M: Material>(pub Vec<Vec<LevelParts<M>>>);

/// One level of one kind of a [`Scatter`]: its meshes, each with the
/// material it is drawn with.
pub type LevelParts<M> = Vec<(Handle<Mesh>, Handle<M>)>;

/// On a [`Scatter`] once its cells around the viewer are all placed: what
/// of it is in the world now.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placed {
    pub copies: usize,
    pub entities: usize,
    pub triangles: u64,
    /// Copies left out by [`ScatterDetail::most_entities`] or
    /// [`ScatterDetail::most_triangles`].
    pub beyond: usize,
}

/// On a [`Scatter`] whose table or prototypes could not be loaded: why. It is given
/// [`Placed`] with nothing in it as well, so that what waits for the scene to be placed does
/// not wait for it forever (a table the reader refused once kept a scene loading for good).
#[derive(Component, Clone, Debug)]
pub struct ScatterFailed(pub String);

/// A mesh of a level, with the material it is drawn with.
type Part = (Handle<Mesh>, Handle<StandardMaterial>);

/// A [`Scatter`] whose files are in: what is placed.
#[derive(Component)]
struct Resolved {
    runs: Vec<RunState>,
    /// Blocks with a run in the world.
    live: Vec<bool>,
    /// Where the viewer was when the cells were last gone through, and the
    /// focal length then.
    last: Option<(Vec3, f32)>,
    /// Cells are waiting for their turn to be placed.
    waiting: bool,
    now: Placed,
}

/// What is in the world of a run.
#[derive(Clone, Default)]
struct RunState {
    root: Option<Entity>,
    /// What was chosen, as a number: 0 is nothing.
    signature: u64,
    /// The size it was chosen at, when one choice was made for all its
    /// copies.
    size: f32,
    /// Whether it was chosen whole, within its kind's
    /// [`Kind::whole_within`].
    whole: bool,
    copies: u32,
    entities: u32,
    triangles: u64,
}

/// A scatter is gone through again when the viewer has moved this far.
const STEP: f32 = 0.5;
/// A run keeps what it has while its size on screen is within this of the
/// size it was chosen at.
const SETTLED: f32 = 0.12;
/// The most entities spawned in a frame; the rest wait, nearest first.
const SPAWNS_A_FRAME: usize = 24_000;

/// A scatter whose table or prototypes failed to load is given up on, with the reason.
fn give_up_on_failed(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    scatters: Query<(Entity, &Scatter), (Without<Resolved>, Without<ScatterFailed>)>,
) {
    for (entity, scatter) in &scatters {
        let failed = |id: bevy::asset::UntypedAssetId| match asset_server.get_load_state(id) {
            Some(bevy::asset::LoadState::Failed(error)) => Some(error.to_string()),
            _ => None,
        };
        let reason = failed(scatter.table.id().untyped()).or_else(|| {
            scatter
                .prototypes
                .as_ref()
                .and_then(|prototypes| failed(prototypes.id().untyped()))
        });
        if let Some(reason) = reason {
            error!("scatter: not placed, its files did not load: {reason}");
            commands
                .entity(entity)
                .insert((ScatterFailed(reason), Placed::default()));
        }
    }
}

fn resolve(
    mut commands: Commands,
    scatters: Query<(Entity, &Scatter), (Without<Resolved>, Without<ScatterFailed>)>,
    tables: Res<Assets<ScatterTable>>,
    gltfs: Res<Assets<Gltf>>,
    gltf_meshes: Res<Assets<GltfMesh>>,
    gltf_materials: Res<Assets<GltfMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (entity, scatter) in &scatters {
        let (Some(table), Some(gltf)) = (
            tables.get(&scatter.table),
            scatter
                .prototypes
                .as_ref()
                .and_then(|prototypes| gltfs.get(prototypes)),
        ) else {
            continue;
        };
        // A glTF file's materials are descriptions; Bevy makes a
        // `StandardMaterial` of each for the scenes it spawns, and so does
        // this, once for each, so that the copies share it.
        let mut made: HashMap<AssetId<GltfMaterial>, Handle<StandardMaterial>> = HashMap::default();
        let parts: Vec<Vec<Vec<Part>>> = table
            .kinds
            .iter()
            .map(|kind| {
                kind.levels
                    .iter()
                    .map(|level| {
                        let Some(mesh) = gltf
                            .named_meshes
                            .get(level.mesh.as_str())
                            .and_then(|mesh| gltf_meshes.get(mesh))
                        else {
                            warn!(
                                "scatter: the prototypes have no mesh named `{}`",
                                level.mesh
                            );
                            return Vec::new();
                        };
                        // A mesh of several materials is several meshes to
                        // Bevy: each is placed.
                        mesh.primitives
                            .iter()
                            .filter_map(|primitive| {
                                let handle = primitive.material.as_ref()?;
                                let described = gltf_materials.get(handle)?;
                                let material = made
                                    .entry(handle.id())
                                    .or_insert_with(|| {
                                        materials.add(
                                            bevy::pbr::gltf::standard_material_from_gltf_material(
                                                described,
                                            ),
                                        )
                                    })
                                    .clone();
                                Some((primitive.mesh.clone(), material))
                            })
                            .collect()
                    })
                    .collect()
            })
            .collect();
        commands
            .entity(entity)
            .insert((Resolved::of(table), ScatterParts(parts)));
    }
}

impl Resolved {
    fn of(table: &ScatterTable) -> Self {
        Self {
            runs: vec![RunState::default(); table.runs.len()],
            live: vec![false; table.blocks.len()],
            last: None,
            waiting: true,
            now: Placed::default(),
        }
    }
}

/// Starts a scatter made in code once its table is in.
fn resolve_made<M: Material>(
    mut commands: Commands,
    scatters: Query<(Entity, &Scatter, &ScatterParts<M>), Without<Resolved>>,
    tables: Res<Assets<ScatterTable>>,
) {
    for (entity, scatter, parts) in &scatters {
        let Some(table) = tables.get(&scatter.table) else {
            continue;
        };
        if parts.0.len() != table.kinds.len() {
            warn!(
                "scatter: {} kinds of parts for a table of {} kinds",
                parts.0.len(),
                table.kinds.len()
            );
        }
        commands.entity(entity).insert(Resolved::of(table));
    }
}

/// How far a point is from a box; 0 inside it.
fn distance_to_box(point: Vec3, min: Vec3, max: Vec3) -> f32 {
    (point - point.clamp(min, max)).length()
}

/// What a run is to be: nothing, one choice for all its copies, or a choice
/// for each (where the viewer is so near that they differ).
#[derive(Clone, Copy)]
enum Plan {
    Nothing,
    All(Choice, f32),
    Each,
}

fn signature_of(choice: Choice) -> u64 {
    1 + choice.level as u64 + ((choice.share as u64) << 8) + ((choice.shadows as u64) << 16)
}

/// A run within reach, and what it is to be.
struct Planned {
    distance: f32,
    run: usize,
    plan: Plan,
    /// Chosen whole, within its kind's [`Kind::whole_within`].
    whole: bool,
    signature: u64,
    entities: usize,
    triangles: u64,
}

/// What going through a scatter's cells found.
struct Sweep {
    scatter: Entity,
    /// The viewer, in the scatter's own space.
    eye: Vec3,
    fresh: bool,
    /// Each kind's distance within which it is drawn whole (0 for none).
    within: Vec<f32>,
    plans: Vec<Planned>,
    /// Runs in the world that are to be nothing.
    gone: Vec<usize>,
}

#[allow(clippy::type_complexity)]
fn place<M: Material>(
    mut commands: Commands,
    detail: Res<ScatterDetail>,
    viewers: Query<(&GlobalTransform, &Projection, &Camera), With<ScatterViewer>>,
    mut scatters: Query<(
        Entity,
        &Scatter,
        &GlobalTransform,
        &mut Resolved,
        Option<&mut Placed>,
        &ScatterParts<M>,
    )>,
    tables: Res<Assets<ScatterTable>>,
    mut stats: ResMut<ScatterStats>,
    mut again: Local<bool>,
    mut over_at: Local<Option<(f32, Vec3, f32)>>,
) {
    let Some((view, Projection::Perspective(perspective), camera)) = viewers.iter().next() else {
        return;
    };
    let height = camera
        .physical_viewport_size()
        .map_or(1080.0, |size| size.y as f32);
    let focal = height / (2.0 * (perspective.fov * 0.5).tan());
    // The detail asked for, scaled to what fits (below). A change of
    // either goes through every cell afresh.
    let asked = *detail;
    let rescaled = std::mem::take(&mut *again);
    if detail.is_changed() && !rescaled {
        *over_at = None;
        if stats.scale != 1.0 {
            stats.bypass_change_detection().scale = 1.0;
        }
    }
    let scale = stats.scale;
    let changed = detail.is_changed() || rescaled;
    let detail = asked.scaled(scale);
    let size_of = |kind: &Kind, scale: f32, distance: f32| {
        size_on_screen(kind.radius * scale, distance, focal)
    };
    // Kinds drawn whole within their authors' distances: each kind's
    // distance, shortened where all of them together would come to more
    // than may be ([`whole_reaches`]), and over less of it again where all
    // must be scaled down (as many fewer copies as the rule's share gives
    // elsewhere).
    let mut reaches: HashMap<Entity, Vec<f32>> = HashMap::default();
    {
        let mut costs = Vec::new();
        let mut owners = Vec::new();
        for (entity, scatter, _, _, _, all_parts) in &scatters {
            let Some(table) = tables.get(&scatter.table) else {
                continue;
            };
            for (index, kind) in table.kinds.iter().enumerate() {
                if kind.whole_within <= 0.0 {
                    continue;
                }
                let spread = table.spread[index];
                let coarsest = kind.levels.len().saturating_sub(1);
                costs.push(WholeCost {
                    within: kind.whole_within,
                    copies: spread.copies as f64,
                    density: spread.copies as f64 / spread.area.max(1.0) as f64,
                    triangles: kind.levels.get(coarsest).map_or(0, |level| level.triangles) as f64,
                    entities: all_parts
                        .0
                        .get(index)
                        .and_then(|levels| levels.get(coarsest))
                        .map_or(1, Vec::len) as f64,
                });
                owners.push((entity, index, table.kinds.len()));
            }
        }
        let whole = whole_reaches(
            &costs,
            asked.most_triangles as f64,
            asked.most_entities as f64,
        );
        for ((entity, index, kinds), reach) in owners.into_iter().zip(whole) {
            reaches.entry(entity).or_insert_with(|| vec![0.0; kinds])[index] = reach;
        }
    }
    let shorten = scale.sqrt();
    let choose = |kind: &Kind, within: f32, size: f32, distance: f32| -> (Option<Choice>, bool) {
        if within > 0.0 && distance <= within * shorten {
            (detail.whole(size, &kind.levels), true)
        } else {
            (detail.choose(size, &kind.levels), false)
        }
    };

    // First what every scatter would have, by the rule alone; then what
    // they may have together.
    let mut sweeps: Vec<Sweep> = Vec::new();
    let (mut wanted_entities, mut wanted_triangles) = (0usize, 0u64);
    for (entity, scatter, transform, mut resolved, _, all_parts) in &mut scatters {
        let Some(table) = tables.get(&scatter.table) else {
            continue;
        };
        // Sizes on screen are the same in the scatter's own space: its
        // scale is in the radius and in the distance alike.
        let eye = transform
            .affine()
            .inverse()
            .transform_point3(view.translation());
        let fresh = changed || resolved.last.is_none();
        let moved = resolved
            .last
            .is_none_or(|(at, was)| at.distance(eye) > STEP || (was / focal - 1.0).abs() > 0.02);
        if !(fresh || moved || resolved.waiting) {
            wanted_entities += resolved.now.entities;
            wanted_triangles += resolved.now.triangles;
            continue;
        }
        let resolved = &mut *resolved;
        resolved.last = Some((eye, focal));

        // The least size at which anything of this table is drawn: a block
        // whose largest copy is smaller is passed over whole.
        let least = table
            .kinds
            .iter()
            .map(|kind| detail.least_size(&kind.levels))
            .fold(f32::INFINITY, f32::min);
        // Nor is a block passed over within the reach of a kind drawn whole.
        let within = reaches.remove(&entity).unwrap_or_default();
        let within_of = |kind: usize| within.get(kind).copied().unwrap_or(0.0);
        let whole_reach = within.iter().fold(0.0, |far: f32, reach| far.max(*reach)) * shorten;
        let mut sweep = Sweep {
            scatter: entity,
            eye,
            fresh,
            within: within.clone(),
            plans: Vec::new(),
            gone: Vec::new(),
        };
        for (block_index, block) in table.blocks.iter().enumerate() {
            let distance = distance_to_box(eye, block.min, block.max);
            if size_on_screen(block.radius, distance, focal) < least && distance > whole_reach {
                // (Afresh, every block is looked into: a sweep that was
                // thrown away for a change of scale may have marked it.)
                if std::mem::take(&mut resolved.live[block_index]) || fresh {
                    sweep.gone.extend(
                        block
                            .runs
                            .clone()
                            .filter(|run| resolved.runs[*run].root.is_some()),
                    );
                }
                continue;
            }
            resolved.live[block_index] = true;
            for index in block.runs.clone() {
                let run = &table.runs[index];
                let kind = &table.kinds[run.kind];
                let Some(parts) = all_parts.0.get(run.kind) else {
                    continue;
                };
                let state = &resolved.runs[index];
                let distance = distance_to_box(eye, run.min, run.max);
                let mut planned = Planned {
                    distance,
                    run: index,
                    plan: Plan::Nothing,
                    whole: false,
                    signature: 0,
                    entities: 0,
                    triangles: 0,
                };
                if distance < table.cell_size {
                    // The viewer is so near that its copies differ: a
                    // choice for each.
                    planned.plan = Plan::Each;
                    for copy_index in run.copies.clone() {
                        let copy = &table.copies[copy_index];
                        let far = copy.translation.distance(eye);
                        if let (Some(choice), _) = choose(
                            kind,
                            within_of(run.kind),
                            size_of(kind, copy.scale, far),
                            far,
                        ) && kept(copy_index as u32, choice.share)
                        {
                            planned.signature = planned
                                .signature
                                .wrapping_mul(0x100_0000_01b3)
                                .wrapping_add(signature_of(choice) + ((copy_index as u64) << 20));
                            planned.entities += parts[choice.level as usize].len();
                            planned.triangles +=
                                kind.levels[choice.level as usize].triangles as u64;
                        }
                    }
                    sweep.plans.push(planned);
                    continue;
                }
                let size = size_of(kind, run.scale, distance);
                let (choice, whole) = choose(kind, within_of(run.kind), size, distance);
                planned.whole = whole;
                // What it has is kept while it is about the size it was
                // chosen at: a run on a boundary does not flicker. (Not
                // across its author's distance.)
                let held = !fresh
                    && state.root.is_some()
                    && state.size > 0.0
                    && state.whole == whole
                    && (size / state.size - 1.0).abs() < SETTLED;
                if held {
                    planned.signature = state.signature;
                    planned.entities = state.entities as usize;
                    planned.triangles = state.triangles;
                    sweep.plans.push(planned);
                    continue;
                }
                match choice {
                    Some(choice) => {
                        let copies = run.copies.len() * choice.share as usize / SHARES as usize;
                        planned.plan = Plan::All(choice, size);
                        planned.signature = signature_of(choice);
                        planned.entities = copies * parts[choice.level as usize].len();
                        planned.triangles =
                            copies as u64 * kind.levels[choice.level as usize].triangles as u64;
                        sweep.plans.push(planned);
                    }
                    None => {
                        if state.root.is_some() {
                            sweep.gone.push(index);
                        }
                    }
                }
            }
        }
        wanted_entities += sweep
            .plans
            .iter()
            .map(|planned| planned.entities)
            .sum::<usize>();
        wanted_triangles += sweep
            .plans
            .iter()
            .map(|planned| planned.triangles)
            .sum::<u64>();
        sweeps.push(sweep);
    }

    // No more entities and no more triangles than there may be: the
    // detail is scaled down a step, or up one where there is room again,
    // and the cells are gone through afresh next frame.
    let over = (wanted_entities as f64 / detail.most_entities.max(1) as f64)
        .max(wanted_triangles as f64 / detail.most_triangles.max(1) as f64);
    // Up again only where the next step up is not one that was over from
    // this same view: what is drawn need not shrink in proportion to the
    // scale (a share falls with its square, a kind drawn whole loses whole
    // runs), and a scale that went back and forth would place nothing.
    let here = view.translation();
    let up = (scale / SCALE_STEP).min(1.0);
    let up_was_over = over_at.is_some_and(|(at_scale, at, at_focal)| {
        up >= at_scale * 0.999
            && at.distance(here) <= STEP
            && (at_focal / focal - 1.0).abs() <= 0.02
    });
    let step = if over > OVER && scale > LEAST_SCALE {
        *over_at = Some((scale, here, focal));
        Some(scale * SCALE_STEP)
    } else if scale < 1.0 && over / (SCALE_STEP as f64) < 1.0 / OVER && !up_was_over {
        Some(up)
    } else {
        None
    };
    if let Some(step) = step
        && !sweeps.is_empty()
    {
        stats.bypass_change_detection().scale = step;
        *again = true;
        return;
    }
    // At the least scale and still over: every scatter gives up the same
    // share of what it wanted, its farthest cells first.
    let within = if over > OVER { 1.0 / over } else { 1.0 };

    let mut spawns = SPAWNS_A_FRAME;
    for mut sweep in sweeps {
        let Ok((entity, scatter, _, mut resolved, placed, all_parts)) =
            scatters.get_mut(sweep.scatter)
        else {
            continue;
        };
        let Some(table) = tables.get(&scatter.table) else {
            continue;
        };
        let resolved = &mut *resolved;
        let eye = sweep.eye;
        let mut beyond = 0;
        if within < 1.0 {
            sweep
                .plans
                .sort_by(|a, b| a.distance.total_cmp(&b.distance));
            let most_entities = sweep
                .plans
                .iter()
                .map(|planned| planned.entities)
                .sum::<usize>() as f64
                * within;
            let most_triangles = sweep
                .plans
                .iter()
                .map(|planned| planned.triangles)
                .sum::<u64>() as f64
                * within;
            let (mut entities, mut triangles) = (0.0, 0.0);
            let kept_plans = sweep
                .plans
                .iter()
                .position(|planned| {
                    entities += planned.entities as f64;
                    triangles += planned.triangles as f64;
                    entities > most_entities || triangles > most_triangles
                })
                .unwrap_or(sweep.plans.len());
            for planned in sweep.plans.drain(kept_plans..) {
                beyond += table.runs[planned.run].copies.len();
                if resolved.runs[planned.run].root.is_some() {
                    sweep.gone.push(planned.run);
                }
            }
        }

        for index in sweep.gone {
            let state = std::mem::take(&mut resolved.runs[index]);
            if let Some(root) = state.root {
                commands.entity(root).despawn();
            }
        }

        for planned in &sweep.plans {
            resolved.runs[planned.run].whole = planned.whole;
        }
        // What differs from what is there is placed, the nearest first, as
        // much as a frame may spawn; the rest waits for the next.
        let mut changes: Vec<Planned> = sweep
            .plans
            .into_iter()
            .filter(|planned| resolved.runs[planned.run].signature != planned.signature)
            .collect();
        changes.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        resolved.waiting = false;
        for planned in changes {
            if spawns == 0 {
                resolved.waiting = true;
                break;
            }
            let run = &table.runs[planned.run];
            let kind = &table.kinds[run.kind];
            let Some(parts) = all_parts.0.get(run.kind) else {
                continue;
            };
            if let Some(root) = resolved.runs[planned.run].root.take() {
                commands.entity(root).despawn();
            }
            let mut state = RunState {
                signature: planned.signature,
                whole: planned.whole,
                ..default()
            };
            let (mut lit, mut unlit) = (Vec::new(), Vec::new());
            for copy_index in run.copies.clone() {
                let copy = &table.copies[copy_index];
                let choice = match planned.plan {
                    Plan::All(choice, size) => {
                        state.size = size;
                        Some(choice)
                    }
                    Plan::Each => {
                        let far = copy.translation.distance(eye);
                        let within = sweep.within.get(run.kind).copied().unwrap_or(0.0);
                        choose(kind, within, size_of(kind, copy.scale, far), far).0
                    }
                    Plan::Nothing => None,
                };
                let Some(choice) = choice.filter(|choice| kept(copy_index as u32, choice.share))
                else {
                    continue;
                };
                let level = choice.level as usize;
                let transform = Transform {
                    translation: copy.translation,
                    rotation: copy.rotation,
                    scale: Vec3::splat(copy.scale * choice.enlarged()),
                };
                state.copies += 1;
                state.entities += parts[level].len() as u32;
                state.triangles += kind.levels[level].triangles as u64;
                let into = if choice.shadows { &mut lit } else { &mut unlit };
                into.extend(
                    parts[level]
                        .iter()
                        .map(|(mesh, material)| (mesh.clone(), material.clone(), transform)),
                );
            }
            if state.entities > 0 {
                let root = commands
                    .spawn((Transform::default(), Visibility::Inherited, ChildOf(entity)))
                    .id();
                state.root = Some(root);
                spawns = spawns.saturating_sub(state.entities as usize);
                commands.spawn_batch(lit.into_iter().map(move |(mesh, material, transform)| {
                    (
                        Mesh3d(mesh),
                        MeshMaterial3d(material),
                        transform,
                        ChildOf(root),
                    )
                }));
                commands.spawn_batch(unlit.into_iter().map(move |(mesh, material, transform)| {
                    (
                        Mesh3d(mesh),
                        MeshMaterial3d(material),
                        transform,
                        ChildOf(root),
                        NotShadowCaster,
                    )
                }));
            }
            resolved.runs[planned.run] = state;
        }

        let mut now = Placed {
            beyond,
            ..default()
        };
        for state in &resolved.runs {
            now.copies += state.copies as usize;
            now.entities += state.entities as usize;
            now.triangles += state.triangles;
        }
        resolved.now = now;
        if !resolved.waiting {
            match placed {
                Some(mut placed) => {
                    if *placed != now {
                        *placed = now;
                    }
                }
                None => {
                    if sweep.fresh {
                        info!(
                            "scatter: {} of {} copies placed as {} entities, {} triangles",
                            now.copies,
                            table.copies.len(),
                            now.entities,
                            now.triangles
                        );
                    }
                    commands.entity(entity).insert(now);
                }
            }
        }
    }
}

fn count(
    scatters: Query<(&Scatter, Option<&Resolved>)>,
    tables: Res<Assets<ScatterTable>>,
    mut stats: ResMut<ScatterStats>,
) {
    let mut now = ScatterStats {
        scale: stats.scale,
        ..default()
    };
    for (scatter, resolved) in &scatters {
        now.copies += tables
            .get(&scatter.table)
            .map_or(0, |table| table.copies.len());
        match resolved {
            Some(resolved) => {
                now.drawn += resolved.now.copies;
                now.entities += resolved.now.entities;
                now.triangles += resolved.now.triangles;
                now.beyond += resolved.now.beyond;
                now.waiting += resolved.waiting as usize;
            }
            None => now.waiting += 1,
        }
    }
    if *stats != now {
        *stats = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type KindIn<'a> = (&'a str, f32, &'a [(&'a str, u32)]);

    fn file(
        cell: f32,
        kinds: &[KindIn],
        runs: &[(i32, i32, u32, u32, u32)],
        copies: &[[f32; 8]],
    ) -> Vec<u8> {
        file_whole(cell, kinds, Some(&vec![0.0; kinds.len()]), runs, copies)
    }

    /// A file with each kind's "whole within"; `None` writes a BRTSCAT2
    /// file, which has none.
    fn file_whole(
        cell: f32,
        kinds: &[KindIn],
        whole: Option<&[f32]>,
        runs: &[(i32, i32, u32, u32, u32)],
        copies: &[[f32; 8]],
    ) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(if whole.is_some() { MAGIC } else { MAGIC_2 });
        data.extend(cell.to_le_bytes());
        data.extend((kinds.len() as u32).to_le_bytes());
        data.extend((runs.len() as u32).to_le_bytes());
        data.extend((copies.len() as u32).to_le_bytes());
        for (index, (name, radius, levels)) in kinds.iter().enumerate() {
            data.extend((name.len() as u16).to_le_bytes());
            data.extend(name.as_bytes());
            data.extend(radius.to_le_bytes());
            if let Some(whole) = whole {
                data.extend(whole[index].to_le_bytes());
            }
            data.extend((levels.len() as u16).to_le_bytes());
            for (mesh, triangles) in *levels {
                data.extend((mesh.len() as u16).to_le_bytes());
                data.extend(mesh.as_bytes());
                data.extend(triangles.to_le_bytes());
            }
        }
        for (x, z, kind, first, count) in runs {
            data.extend(x.to_le_bytes());
            data.extend(z.to_le_bytes());
            data.extend(kind.to_le_bytes());
            data.extend(first.to_le_bytes());
            data.extend(count.to_le_bytes());
        }
        for copy in copies {
            for value in copy {
                data.extend(value.to_le_bytes());
            }
        }
        data
    }

    const TREE: KindIn = (
        "Tree",
        6.0,
        &[
            ("Tree", 300_000),
            ("Tree.lod1", 30_000),
            ("Tree.lod2", 1_500),
        ],
    );
    const GRASS: KindIn = ("Grass", 0.4, &[("Grass", 600), ("Grass.lod1", 40)]);

    #[test]
    fn a_table_made_from_copies_is_in_runs_of_one_cell_and_one_kind() {
        let kinds = vec![
            Kind {
                name: "spruce".into(),
                radius: 4.0,
                levels: vec![Level {
                    mesh: "spruce".into(),
                    triangles: 4000,
                }],
                whole_within: 0.0,
            },
            Kind {
                name: "grass".into(),
                radius: 0.3,
                levels: vec![Level {
                    mesh: "grass".into(),
                    triangles: 40,
                }],
                whole_within: 80.0,
            },
        ];
        let copy = |x: f32, z: f32| Placement {
            translation: Vec3::new(x, 0.0, z),
            rotation: Quat::IDENTITY,
            scale: 1.0,
        };
        let placed = vec![
            (1, copy(1.0, 1.0)),
            (0, copy(20.0, 1.0)),
            (0, copy(2.0, 3.0)),
            (1, copy(3.0, 2.0)),
            (5, copy(3.0, 2.0)),
        ];
        let table = ScatterTable::from_copies(8.0, kinds, placed);
        // A kind that is not in the table is left out.
        assert_eq!(table.copies.len(), 4);
        for run in &table.runs {
            for copy in &table.copies[run.copies.clone()] {
                assert_eq!((copy.translation.xz() / 8.0).floor().as_ivec2(), run.cell);
            }
        }
        // Cell (0, 0) has a run of each kind; cell (2, 0) one of spruce.
        assert_eq!(table.runs.len(), 3);
        let grass = table.runs.iter().find(|run| run.kind == 1).unwrap();
        assert_eq!(grass.copies.len(), 2);
    }

    #[test]
    fn a_table_reads_back_in_cells_and_blocks() {
        let copies = [
            [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, 1.5],
            [4.0, 0.0, 9.0, 0.0, 1.0, 0.0, 0.0, 0.5],
            [900.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0],
            [2.0, 1.0, 2.0, 0.0, 0.0, 0.0, 1.0, 2.0],
        ];
        // Listed out of order: the far cell first.
        let table = ScatterTable::from_bytes(&file(
            16.0,
            &[TREE, GRASS],
            &[(56, 0, 0, 2, 1), (0, 0, 1, 3, 1), (0, 0, 0, 0, 2)],
            &copies,
        ))
        .unwrap();
        assert_eq!(table.cell_size, 16.0);
        assert_eq!(table.kinds[0].levels[2].mesh, "Tree.lod2");
        assert_eq!(table.kinds[1].radius, 0.4);
        // Cell (0, 0) first, its kinds in order, then the far cell.
        let order: Vec<_> = table
            .runs
            .iter()
            .map(|run| (run.cell.x, run.kind))
            .collect();
        assert_eq!(order, [(0, 0), (0, 1), (56, 0)]);
        let trees = &table.runs[0];
        assert_eq!(trees.copies, 0..2);
        assert_eq!(
            (trees.min, trees.max),
            (Vec3::new(1.0, 0.0, 3.0), Vec3::new(4.0, 2.0, 9.0))
        );
        assert_eq!(trees.scale, 1.5);
        assert_eq!(
            table.copies[1].rotation,
            Quat::from_xyzw(0.0, 1.0, 0.0, 0.0)
        );
        // Two blocks: the near cell's runs, and the far cell's.
        assert_eq!(table.blocks.len(), 2);
        assert_eq!(table.blocks[0].runs, 0..2);
        assert_eq!(table.blocks[0].radius, 9.0);
        assert_eq!(table.blocks[0].min, Vec3::new(1.0, 0.0, 2.0));
    }

    #[test]
    fn what_is_not_a_table_is_refused() {
        let copies = [[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0]];
        let good = file(16.0, &[TREE], &[(0, 0, 0, 0, 1)], &copies);
        assert!(ScatterTable::from_bytes(&good).is_ok());
        assert!(ScatterTable::from_bytes(b"BRTSCAT1................").is_err());
        // A run of copies the table does not hold, of a kind it does not
        // have, a cell of no size, a kind with no mesh.
        assert!(
            ScatterTable::from_bytes(&file(16.0, &[TREE], &[(0, 0, 0, 0, 2)], &copies)).is_err()
        );
        assert!(
            ScatterTable::from_bytes(&file(16.0, &[TREE], &[(0, 0, 1, 0, 1)], &copies)).is_err()
        );
        assert!(
            ScatterTable::from_bytes(&file(0.0, &[TREE], &[(0, 0, 0, 0, 1)], &copies)).is_err()
        );
        assert!(
            ScatterTable::from_bytes(&file(
                16.0,
                &[("Tree", 6.0, &[])],
                &[(0, 0, 0, 0, 1)],
                &copies
            ))
            .is_err()
        );
        let mut cut = good;
        cut.truncate(cut.len() - 1);
        assert!(ScatterTable::from_bytes(&cut).is_err());
    }

    fn levels(kind: KindIn) -> Vec<Level> {
        kind.2
            .iter()
            .map(|(mesh, triangles)| Level {
                mesh: mesh.to_string(),
                triangles: *triangles,
            })
            .collect()
    }

    #[test]
    fn a_copy_gets_the_detail_its_size_can_show() {
        let detail = ScatterDetail::MEDIUM;
        let tree = levels(TREE);
        // Filling a 4K screen: as modelled. Smaller: coarser, all of them.
        let near = detail.choose(8000.0, &tree).unwrap();
        assert_eq!((near.level, near.share, near.shadows), (0, 64, true));
        assert_eq!(detail.choose(2400.0, &tree).unwrap().level, 1);
        let middle = detail.choose(600.0, &tree).unwrap();
        assert_eq!((middle.level, middle.share), (2, 64));
        // Too small for its coarsest mesh: a share of them, without shadows.
        let far = detail.choose(110.0, &tree).unwrap();
        assert_eq!(far.level, 2);
        assert!(far.share < 32 && !far.shadows, "{far:?}");
        assert!(far.enlarged() > 1.0 && far.enlarged() <= 1.4);
        assert_eq!(near.enlarged(), 1.0);
        // And at last none.
        assert_eq!(detail.choose(20.0, &tree), None);
        assert_eq!(detail.choose(3.0, &levels(GRASS)), None);
        assert_eq!(detail.choose(f32::NAN, &tree), None);
    }

    #[test]
    fn within_its_authors_distance_every_copy_is_drawn() {
        let detail = ScatterDetail::MEDIUM;
        let tree = levels(TREE);
        let grass = levels(GRASS);
        // However small: all of them, at the finest level the size can show.
        for size in [2.0, 20.0, 110.0] {
            let whole = detail.whole(size, &grass).unwrap();
            assert_eq!(whole.share, SHARES, "{size}");
            assert_eq!(whole.enlarged(), 1.0);
        }
        // Where the rule alone draws a share of them, or none.
        assert!(detail.choose(110.0, &tree).unwrap().share < SHARES);
        assert_eq!(detail.choose(3.0, &grass), None);
        assert_eq!(detail.whole(110.0, &tree).unwrap().level, 2);
        assert_eq!(detail.whole(8000.0, &tree).unwrap().level, 0);
        assert!(detail.whole(8000.0, &tree).unwrap().shadows);
        assert_eq!(detail.whole(f32::NAN, &tree), None);
        assert_eq!(detail.whole(100.0, &[]), None);
    }

    #[test]
    fn a_heavy_kind_cannot_take_the_whole_distance_of_the_others() {
        // Grass: 2 a square metre, 80 triangles, within 80 m. Pines: 834
        // over 500 m by 500 m, 40,000 triangles and no coarser level, within
        // 350 m. Props: a few, everywhere.
        let grass = WholeCost {
            within: 80.0,
            copies: 400_000.0,
            density: 2.0,
            triangles: 80.0,
            entities: 1.0,
        };
        let pines = WholeCost {
            within: 350.0,
            copies: 834.0,
            density: 834.0 / 250_000.0,
            triangles: 40_000.0,
            entities: 2.0,
        };
        let props = WholeCost {
            within: f32::INFINITY,
            copies: 70.0,
            density: 70.0 / 10_000.0,
            triangles: 10_000.0,
            entities: 1.0,
        };
        let reaches = whole_reaches(&[grass, pines, props], 20e6, 160_000.0);
        // All the grass and the props, as their authors drew them...
        assert_eq!(reaches[0], 80.0);
        assert_eq!(reaches[2], f32::INFINITY);
        // ...and the pines over what is left.
        let pines_drawn = 834.0f64
            .min(pines.density * std::f64::consts::PI * (reaches[1] as f64).powi(2))
            * 40_000.0;
        assert!(reaches[1] < 350.0 && reaches[1] > 50.0, "{reaches:?}");
        let grass_drawn = 2.0 * std::f64::consts::PI * 80.0f64.powi(2) * 80.0;
        assert!(
            pines_drawn + grass_drawn + 700_000.0 <= 20e6 * 1.001,
            "{pines_drawn}"
        );
        // Where there is room for all, all are drawn over all their distance.
        assert_eq!(
            whole_reaches(&[grass, pines, props], 1e9, 1e9),
            vec![80.0, 350.0, f32::INFINITY]
        );
        // And a budget of nothing draws nothing whole.
        assert!(whole_reaches(&[grass], 0.0, 0.0)[0] == 0.0);
    }

    #[test]
    fn a_table_says_how_far_its_kinds_are_drawn_whole() {
        let copies = [[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0]];
        let runs = [(0, 0, 0, 0, 1)];
        let whole = [80.0, f32::INFINITY];
        let table = ScatterTable::from_bytes(&file_whole(
            16.0,
            &[GRASS, TREE],
            Some(&whole),
            &runs,
            &copies,
        ))
        .unwrap();
        assert_eq!(table.kinds[0].whole_within, 80.0);
        assert_eq!(table.kinds[1].whole_within, f32::INFINITY);
        // A BRTSCAT2 file has none: the rule alone.
        let table =
            ScatterTable::from_bytes(&file_whole(16.0, &[GRASS, TREE], None, &runs, &copies))
                .unwrap();
        assert!(table.kinds.iter().all(|kind| kind.whole_within == 0.0));
        // Nor a distance that is not one.
        for bad in [f32::NAN, -1.0] {
            let data = file_whole(16.0, &[GRASS], Some(&[bad]), &runs, &copies);
            assert!(ScatterTable::from_bytes(&data).is_err(), "{bad}");
        }
    }

    #[test]
    fn more_detail_never_draws_less() {
        let presets = [
            ScatterDetail::LOW,
            ScatterDetail::MEDIUM,
            ScatterDetail::HIGH,
            ScatterDetail::ULTRA,
        ];
        for kind in [TREE, GRASS] {
            let levels = levels(kind);
            for size in [5.0, 20.0, 60.0, 150.0, 400.0, 1200.0, 5000.0] {
                let drawn: Vec<_> = presets
                    .iter()
                    .map(|detail| {
                        detail.choose(size, &levels).map_or(0.0, |choice| {
                            levels[choice.level as usize].triangles as f32 * choice.share as f32
                        })
                    })
                    .collect();
                assert!(drawn.is_sorted(), "{} at {size}: {drawn:?}", kind.0);
            }
            // The least size anything is drawn at is where the rule says.
            for detail in presets {
                let least = detail.least_size(&levels);
                assert!(detail.choose(least * 1.01, &levels).is_some());
                assert!(
                    least <= detail.least_pixels || detail.choose(least * 0.98, &levels).is_none()
                );
            }
        }
    }

    #[test]
    fn a_larger_share_keeps_what_a_smaller_one_kept() {
        for share in 1..=SHARES {
            let kept_now = (0..20_000).filter(|index| kept(*index, share)).count();
            let expected = 20_000.0 * share as f32 / SHARES as f32;
            assert!(
                (kept_now as f32 - expected).abs() < expected * 0.1 + 30.0,
                "{share}: {kept_now}"
            );
            assert!((0..2_000).all(|index| !kept(index, share - 1) || kept(index, share)));
        }
        assert!((0..2_000).all(|index| kept(index, SHARES) && !kept(index, 0)));
    }

    #[test]
    fn sizes_and_distances() {
        // A sphere of 1 m radius, 10 m away, a 1080-pixel view of 60 degrees.
        let focal = 1080.0 / (2.0 * (30.0f32).to_radians().tan());
        assert!((size_on_screen(1.0, 10.0, focal) - 187.06).abs() < 0.1);
        // Never nearer than half a metre.
        assert_eq!(
            size_on_screen(1.0, 0.0, focal),
            size_on_screen(1.0, 0.5, focal)
        );
        let (min, max) = (Vec3::ZERO, Vec3::splat(2.0));
        assert_eq!(distance_to_box(Vec3::ONE, min, max), 0.0);
        assert_eq!(distance_to_box(Vec3::new(5.0, 1.0, 1.0), min, max), 3.0);
        assert_eq!(distance_to_box(Vec3::new(5.0, 6.0, 1.0), min, max), 5.0);
    }
    #[test]
    fn a_table_that_does_not_load_is_given_up_on_not_waited_for() {
        let folder = std::env::temp_dir().join(format!("scatter-fail-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("bad.scatter"), b"BRTSCAT9 this is no table").unwrap();
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::asset::AssetPlugin {
                file_path: folder.to_string_lossy().into_owned(),
                ..default()
            },
        ))
        .init_asset::<ScatterTable>()
        .register_asset_loader(ScatterLoader)
        .add_systems(Update, give_up_on_failed);
        let table = app.world().resource::<AssetServer>().load("bad.scatter");
        let scatter = app
            .world_mut()
            .spawn(Scatter {
                table,
                prototypes: None,
            })
            .id();
        for _ in 0..200 {
            app.update();
            if app.world().get::<ScatterFailed>(scatter).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let failed = app.world().get::<ScatterFailed>(scatter).expect("given up on");
        assert!(failed.0.contains("scatter"), "{}", failed.0);
        assert_eq!(app.world().get::<Placed>(scatter), Some(&Placed::default()));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
