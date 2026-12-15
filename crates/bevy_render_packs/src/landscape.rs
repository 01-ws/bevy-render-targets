//! What a pack's manifest says of ground made by the engine, and of what
//! grows on it: `[terrain]` with its layers and shapes, `[[species]]`,
//! `[[rock]]` and `[[growth]]`. bevy_render_targets' `dress` makes them
//! into bevy_terrain2's ground, bevy_vegetation's plants and the scatter
//! crate's copies.

use std::collections::BTreeMap;

use serde::Deserialize;

/// Ground made by the engine (bevy_terrain2): rolling hills from noise and
/// shapes laid over them by hand, or ground brought in whole (`heightmap`):
/// a heightfield from an image and layers laid by their own weight images,
/// as an Unreal landscape is exported.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TerrainSpec {
    /// Width (x) and length (z), in metres, about its centre. With a
    /// `heightmap`, the metres from its first column (row) to its last.
    pub size: [f32; 2],
    /// A 16-bit greyscale PNG in the pack: the ground's heights, its first
    /// row at the least z, its first column at the least x. Makes the ground
    /// imported: no noise and no shapes, and each layer needs `weights`.
    #[serde(default)]
    pub heightmap: Option<String>,
    /// The metres the heightmap's black and white stand for.
    #[serde(default = "TerrainSpec::default_height_range")]
    pub height_range: [f32; 2],
    /// Where the ground's centre is, (x, z) in metres.
    #[serde(default)]
    pub centre: [f32; 2],
    /// Metres between two heights of its grid.
    #[serde(default = "TerrainSpec::default_spacing")]
    pub spacing: f32,
    #[serde(default)]
    pub seed: u32,
    /// How far the noise lifts and lowers the ground, either way, metres.
    #[serde(default = "TerrainSpec::default_relief")]
    pub relief: f32,
    /// How wide its largest hills are, metres.
    #[serde(default = "TerrainSpec::default_feature")]
    pub feature: f32,
    /// How rough, 0 to 1.
    #[serde(default = "TerrainSpec::default_roughness")]
    pub roughness: f32,
    /// How much of it is ridged, 0 to 1.
    #[serde(default = "TerrainSpec::default_ridges")]
    pub ridges: f32,
    /// How far its hills are pushed out of round, metres.
    #[serde(default = "TerrainSpec::default_warp")]
    pub warp: f32,
    /// The side of a chunk of its mesh, metres.
    #[serde(default = "TerrainSpec::default_chunk")]
    pub chunk: f32,
    /// How far two layers blend where they meet, in their height maps.
    #[serde(default = "TerrainSpec::default_blend")]
    pub blend: f32,
    /// How the layers' textures are laid, as a `[[material]]`'s `textured`
    /// says. Left out, imported ground is drawn as authored (its repeat at
    /// every distance, no cells, no wander) and ground made by the engine
    /// keeps bevy_terrain2's laying.
    #[serde(default)]
    pub textured: Option<crate::Textured>,
    #[serde(default, rename = "layer")]
    pub layers: Vec<GroundLayer>,
    #[serde(default, rename = "shape")]
    pub shapes: Vec<GroundShape>,
}

impl TerrainSpec {
    fn default_spacing() -> f32 {
        0.5
    }
    fn default_height_range() -> [f32; 2] {
        [0.0, 1.0]
    }
    fn default_relief() -> f32 {
        6.0
    }
    fn default_feature() -> f32 {
        120.0
    }
    fn default_roughness() -> f32 {
        0.5
    }
    fn default_ridges() -> f32 {
        0.3
    }
    fn default_warp() -> f32 {
        20.0
    }
    fn default_chunk() -> f32 {
        32.0
    }
    fn default_blend() -> f32 {
        0.25
    }
}

/// A layer of the ground's material, and where it lies.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GroundLayer {
    pub name: String,
    /// Its textures, in the pack: `<textures>_colour.jpg`, `_normal.jpg`
    /// and `_data.jpg` (red roughness, green height, blue occlusion).
    pub textures: String,
    /// Their file kind: `jpg` or `png`.
    #[serde(default = "GroundLayer::default_extension")]
    pub extension: String,
    /// On imported ground: an 8-bit greyscale image in the pack, how much of
    /// this layer lies where, laid over the heightmap's whole area (first row
    /// at the least z). The layers' weights are shared out to sum to one.
    #[serde(default)]
    pub weights: Option<String>,
    /// The metres one repeat of them covers.
    #[serde(default = "GroundLayer::default_metres")]
    pub metres: f32,
    /// The metres one repeat of its normal and data maps covers, where it is
    /// not `metres` (an exported landscape layer whose normals repeat finer
    /// than its colour).
    #[serde(default)]
    pub normal_metres: Option<f32>,
    /// The slopes it lies on, degrees.
    #[serde(default = "GroundLayer::default_slope")]
    pub slope: [f32; 2],
    /// The heights it lies between, metres.
    #[serde(default = "GroundLayer::default_height")]
    pub height: [f32; 2],
    /// It lies where these marks are, whatever else.
    #[serde(default)]
    pub marks: Vec<String>,
    /// How patchy, 0 to 1, and how wide its patches.
    #[serde(default)]
    pub patches: f32,
    #[serde(default = "GroundLayer::default_patch_metres")]
    pub patch_metres: f32,
    #[serde(default = "GroundLayer::default_strength")]
    pub strength: f32,
    /// What its colour is multiplied by, sRGB.
    #[serde(default = "GroundLayer::default_tint")]
    pub tint: [f32; 3],
}

impl GroundLayer {
    fn default_metres() -> f32 {
        2.5
    }
    fn default_extension() -> String {
        "jpg".into()
    }
    fn default_slope() -> [f32; 2] {
        [0.0, 90.0]
    }
    fn default_height() -> [f32; 2] {
        [-1.0e4, 1.0e4]
    }
    fn default_patch_metres() -> f32 {
        12.0
    }
    fn default_strength() -> f32 {
        1.0
    }
    fn default_tint() -> [f32; 3] {
        [1.0; 3]
    }
}

/// A shape laid over the ground, by hand. Positions are (x, z).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum GroundShape {
    /// A hill, or with a height under 0 a hollow; marked where it is more
    /// than half its height.
    Hill {
        at: [f32; 2],
        radius: f32,
        height: f32,
        mark: Option<String>,
    },
    /// Level ground, at `height` or the ground's own there.
    Flat {
        at: [f32; 2],
        radius: f32,
        height: Option<f32>,
        #[serde(default = "default_edge")]
        edge: f32,
        mark: Option<String>,
    },
    /// A stream that finds its own way down its course.
    Stream {
        course: Vec<[f32; 2]>,
        #[serde(default = "default_depth")]
        depth: f32,
        width: f32,
        #[serde(default = "default_banks")]
        banks: f32,
        mark: Option<String>,
        banks_mark: Option<String>,
    },
    /// A path, made nearly level across.
    Path {
        course: Vec<[f32; 2]>,
        width: f32,
        mark: Option<String>,
    },
    /// Higher ground along the edge.
    Rim { width: f32, height: f32 },
}

fn default_edge() -> f32 {
    4.0
}
fn default_depth() -> f32 {
    0.8
}
fn default_banks() -> f32 {
    3.0
}

impl GroundShape {
    /// The marks it leaves.
    pub fn marks(&self) -> Vec<&str> {
        match self {
            GroundShape::Flat { mark, .. }
            | GroundShape::Path { mark, .. }
            | GroundShape::Hill { mark, .. } => mark.iter().map(String::as_str).collect(),
            GroundShape::Stream {
                mark, banks_mark, ..
            } => mark.iter().chain(banks_mark).map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }
}

/// A kind of plant, grown by the engine (bevy_vegetation).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SpeciesSpec {
    pub id: String,
    /// `conifer`, `broadleaf` or `grass`.
    pub form: String,
    /// How tall a grown one is, metres.
    pub height: f32,
    /// How far its crown reaches out, as a share of its height; for grass,
    /// how far its blades spread.
    #[serde(default = "SpeciesSpec::default_crown")]
    pub crown: f32,
    /// Where its crown begins, as a share of its height.
    #[serde(default = "SpeciesSpec::default_crown_base")]
    pub crown_base: f32,
    /// How long a leaf card is, metres.
    #[serde(default = "SpeciesSpec::default_card")]
    pub card: f32,
    /// How leafy, 0 to 1.
    #[serde(default = "SpeciesSpec::default_leafiness")]
    pub leafiness: f32,
    /// Its bark's textures in the pack (`_colour.jpg`, `_normal.jpg`);
    /// grass has none.
    pub bark: Option<String>,
    #[serde(default = "SpeciesSpec::default_bark_tile")]
    pub bark_tile: f32,
    /// Its leaves' atlas in the pack (`_colour.jpg`, `_normal.jpg`,
    /// `_opacity.jpg`).
    pub foliage: String,
    /// Which way a leaf points on the atlas: `up` or `right`.
    #[serde(default = "SpeciesSpec::default_tip")]
    pub tip: String,
    /// What its leaves' colour is multiplied by, sRGB.
    #[serde(default = "SpeciesSpec::default_tint")]
    pub tint: [f32; 3],
    /// What its bark's colour is multiplied by, sRGB.
    #[serde(default = "SpeciesSpec::default_tint")]
    pub bark_tint: [f32; 3],
    #[serde(default = "SpeciesSpec::default_variants")]
    pub variants: u32,
    #[serde(default)]
    pub seed: u32,
}

impl SpeciesSpec {
    fn default_crown() -> f32 {
        0.2
    }
    fn default_crown_base() -> f32 {
        0.25
    }
    fn default_card() -> f32 {
        0.6
    }
    fn default_leafiness() -> f32 {
        0.8
    }
    fn default_bark_tile() -> f32 {
        1.2
    }
    fn default_tip() -> String {
        "up".into()
    }
    fn default_tint() -> [f32; 3] {
        [1.0; 3]
    }
    fn default_variants() -> u32 {
        3
    }
}

/// Boulders, made by the engine (bevy_terrain2's rocks).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RockSpec {
    pub id: String,
    /// About how wide one is at scale 1, metres.
    #[serde(default = "RockSpec::default_radius")]
    pub radius: f32,
    /// Its textures in the pack (`_colour.jpg`, `_normal.jpg`).
    pub textures: String,
    #[serde(default = "RockSpec::default_variants")]
    pub variants: u32,
    #[serde(default)]
    pub seed: u32,
}

impl RockSpec {
    fn default_radius() -> f32 {
        1.0
    }
    fn default_variants() -> u32 {
        4
    }
}

/// Where a species or a rock grows, and how thickly (the scatter crate's
/// growth rules).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GrowthSpec {
    /// A `[[species]]` id, or
    pub species: Option<String>,
    /// a `[[rock]]` id.
    pub rock: Option<String>,
    /// How many to a square metre where it does best.
    pub density: f32,
    /// The least distance between two of these, metres.
    pub spacing: f32,
    /// The least and the most size, as a scale.
    #[serde(default = "GrowthSpec::default_scale")]
    pub scale: [f32; 2],
    /// The radius kept clear round one at scale 1, metres.
    #[serde(default)]
    pub footprint: f32,
    /// The most it leans from upright, degrees.
    #[serde(default = "GrowthSpec::default_lean")]
    pub lean: f32,
    /// How much it lies with the ground's slope, 0 to 1.
    #[serde(default)]
    pub follow_ground: f32,
    /// How far into the ground it is set, metres at scale 1.
    #[serde(default)]
    pub sink: f32,
    /// The ground layers it grows on, each with how well (0 to 1); none
    /// given: everywhere.
    #[serde(default)]
    pub on: BTreeMap<String, f32>,
    /// Marks it does not grow on (a path, a stream's bed).
    #[serde(default)]
    pub avoid: Vec<String>,
    /// The slopes it grows on, degrees.
    #[serde(default = "GrowthSpec::default_slope")]
    pub slope: [f32; 2],
    /// How much it grows in groups, 0 to 1, and how wide they are.
    #[serde(default)]
    pub patches: f32,
    #[serde(default = "GrowthSpec::default_patch_metres")]
    pub patch_metres: f32,
}

impl GrowthSpec {
    fn default_scale() -> [f32; 2] {
        [0.8, 1.2]
    }
    fn default_lean() -> f32 {
        2.0
    }
    fn default_slope() -> [f32; 2] {
        [0.0, 90.0]
    }
    fn default_patch_metres() -> f32 {
        30.0
    }
}

/// Whether the landscape tables of a manifest make sense: what `check`
/// asks of them.
pub(crate) fn check(
    terrain: Option<&TerrainSpec>,
    species: &[SpeciesSpec],
    rocks: &[RockSpec],
    growth: &[GrowthSpec],
) -> Result<(), String> {
    let finite = |values: &[f32]| values.iter().all(|value| value.is_finite());
    if let Some(terrain) = terrain {
        let at = |what: &str| format!("terrain: {what}");
        if !finite(&[
            terrain.size[0],
            terrain.size[1],
            terrain.spacing,
            terrain.relief,
            terrain.feature,
            terrain.roughness,
            terrain.ridges,
            terrain.warp,
            terrain.chunk,
            terrain.blend,
        ]) {
            return Err(at("a number that is not one"));
        }
        if terrain.size.iter().any(|side| *side <= 0.0)
            || terrain.spacing <= 0.0
            || terrain.chunk <= 0.0
        {
            return Err(at("size, spacing and chunk must be above 0"));
        }
        if let Some(heightmap) = &terrain.heightmap {
            // Imported ground: its grid is the image's, checked when it loads.
            if !crate::safe_relative(heightmap) || !heightmap.to_ascii_lowercase().ends_with(".png") {
                return Err(at("heightmap: a .png path inside the pack"));
            }
            if !finite(&terrain.height_range)
                || terrain.height_range[0] >= terrain.height_range[1]
                || !finite(&terrain.centre)
            {
                return Err(at("height_range: least then most, in metres"));
            }
            if !terrain.shapes.is_empty() {
                return Err(at("imported ground (heightmap) takes no [[terrain.shape]]"));
            }
            for layer in &terrain.layers {
                match &layer.weights {
                    Some(weights) if crate::safe_relative(weights) => {}
                    _ => {
                        return Err(at(&format!(
                            "layer `{}`: imported ground needs `weights`, an image in the pack",
                            layer.name
                        )));
                    }
                }
                if !layer.marks.is_empty() {
                    return Err(at(&format!("layer `{}`: imported ground has no marks", layer.name)));
                }
            }
        } else if (terrain.size[0].max(terrain.size[1]) / terrain.spacing) > 4096.0 {
            return Err(at("more than 4096 heights a side: a larger spacing"));
        }
        if terrain.layers.is_empty() || terrain.layers.len() > 8 {
            return Err(at("from 1 to 8 [[terrain.layer]]"));
        }
        let mut marks: Vec<&str> = Vec::new();
        for shape in &terrain.shapes {
            for mark in shape.marks() {
                if !marks.contains(&mark) {
                    marks.push(mark);
                }
            }
            let course = match shape {
                GroundShape::Stream { course, .. } | GroundShape::Path { course, .. } => {
                    Some(course)
                }
                _ => None,
            };
            if course.is_some_and(|course| course.len() < 2) {
                return Err(at("a stream or a path has a course of two points at least"));
            }
        }
        if marks.len() > 8 {
            return Err(at("its shapes leave more than 8 marks"));
        }
        for layer in &terrain.layers {
            if !matches!(layer.extension.as_str(), "jpg" | "png") {
                return Err(at(&format!("layer `{}`: extension is jpg or png", layer.name)));
            }
            if layer.metres <= 0.0
                || !finite(&[
                    layer.metres,
                    layer.patches,
                    layer.patch_metres,
                    layer.strength,
                ])
            {
                return Err(at(&format!("layer `{}`: metres above 0", layer.name)));
            }
            if layer
                .normal_metres
                .is_some_and(|metres| !(metres.is_finite() && metres > 0.0))
            {
                return Err(at(&format!("layer `{}`: normal_metres above 0", layer.name)));
            }
            if let Some(mark) = layer
                .marks
                .iter()
                .find(|mark| !marks.contains(&mark.as_str()))
            {
                return Err(at(&format!(
                    "layer `{}`: no shape leaves the mark `{mark}`",
                    layer.name
                )));
            }
        }
    }
    for (index, kind) in species.iter().enumerate() {
        let at = |what: &str| format!("species `{}`: {what}", kind.id);
        if species[..index].iter().any(|other| other.id == kind.id) {
            return Err(at("its id is taken"));
        }
        if !matches!(kind.form.as_str(), "conifer" | "broadleaf" | "grass") {
            return Err(at("form is conifer, broadleaf or grass"));
        }
        if !matches!(kind.tip.as_str(), "up" | "right") {
            return Err(at("tip is up or right"));
        }
        if !finite(&[
            kind.height,
            kind.crown,
            kind.crown_base,
            kind.card,
            kind.leafiness,
            kind.bark_tile,
        ]) || kind.height <= 0.0
            || kind.card <= 0.0
        {
            return Err(at("height and card above 0"));
        }
        if kind.form != "grass" && kind.bark.is_none() {
            return Err(at("a tree has a bark"));
        }
    }
    for (index, rock) in rocks.iter().enumerate() {
        if rocks[..index].iter().any(|other| other.id == rock.id) {
            return Err(format!("rock `{}`: its id is taken", rock.id));
        }
        if !(rock.radius.is_finite() && rock.radius > 0.0) {
            return Err(format!("rock `{}`: radius above 0", rock.id));
        }
    }
    for (index, rule) in growth.iter().enumerate() {
        let at = |what: &str| format!("growth {}: {what}", index + 1);
        if terrain.is_none() {
            return Err(at("there is no [terrain] to grow on"));
        }
        match (&rule.species, &rule.rock) {
            (Some(id), None) if species.iter().any(|kind| &kind.id == id) => {}
            (None, Some(id)) if rocks.iter().any(|rock| &rock.id == id) => {}
            _ => {
                return Err(at(
                    "one species or one rock, by an id that is in the manifest",
                ));
            }
        }
        if !finite(&[
            rule.density,
            rule.spacing,
            rule.scale[0],
            rule.scale[1],
            rule.footprint,
            rule.lean,
            rule.follow_ground,
            rule.sink,
            rule.patches,
            rule.patch_metres,
        ]) || rule.density <= 0.0
            || rule.spacing <= 0.0
            || rule.scale[0] <= 0.0
            || rule.scale[1] < rule.scale[0]
        {
            return Err(at("density and spacing above 0, scale from low to high"));
        }
        // Spacing sets the most there can be: one to its square.
        if rule.density * rule.spacing * rule.spacing > 1.0 + 1e-4 {
            return Err(at(
                "more to a square metre than its spacing leaves room for",
            ));
        }
        if let Some(terrain) = terrain
            && let Some(layer) = rule
                .on
                .keys()
                .find(|name| !terrain.layers.iter().any(|layer| &layer.name == *name))
        {
            return Err(at(&format!("there is no terrain layer `{layer}`")));
        }
    }
    Ok(())
}
