//! Which layer of the ground is where.
//!
//! A terrain's material has up to [`LAYERS`] layers: forest floor, moss,
//! rock, gravel. Each has a [`LayerRule`] for where it lies: on slopes
//! between two angles, between two heights, in patches, or where a shaping
//! left a mark (the stream's bed, the path). The rules are worked out here,
//! once, for every point of the heightfield; the shader reads the result as
//! two textures of four weights each and blends the layers by it, sharpened
//! by each layer's own height map where two meet.

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use crate::{noise::fractal, shape::Heightfield};

/// The most layers a terrain has.
pub const LAYERS: usize = 8;

/// Where a layer lies.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerRule {
    /// The slopes it lies on, in degrees from level: from, to.
    pub slope: [f32; 2],
    /// The heights it lies between, in metres.
    pub height: [f32; 2],
    /// It lies where these marks are, whatever the slope and height, as
    /// much as the mark is there.
    pub marks: Vec<String>,
    /// How patchy it is, 0 (everywhere its rule holds) to 1 (in scattered
    /// patches of it).
    pub patches: f32,
    /// How many metres across its patches are.
    pub patch_metres: f32,
    /// How strongly it lies where it may, against the others.
    pub strength: f32,
}

impl Default for LayerRule {
    fn default() -> Self {
        Self {
            slope: [0.0, 90.0],
            height: [-1.0e4, 1.0e4],
            marks: Vec::new(),
            patches: 0.0,
            patch_metres: 12.0,
            strength: 1.0,
        }
    }
}

/// How much stronger a layer lies where its mark is than an unmarked layer
/// where its rule holds.
const MARKED: f32 = 20.0;

/// How far a rule's edges are eased, in degrees and metres.
const SLOPE_EASE: f32 = 6.0;
const HEIGHT_EASE: f32 = 1.5;

fn within(value: f32, range: [f32; 2], ease: f32) -> f32 {
    let rise = ((value - (range[0] - ease)) / ease).clamp(0.0, 1.0);
    let fall = (((range[1] + ease) - value) / ease).clamp(0.0, 1.0);
    rise.min(fall)
}

impl LayerRule {
    /// How strongly the layer lies at a point of this slope (degrees),
    /// height and marks, with `patch` the layer's own noise there (-1 to
    /// 1).
    pub fn weight(&self, slope: f32, height: f32, marks: &[(String, f32)], patch: f32) -> f32 {
        let marked = self
            .marks
            .iter()
            .filter_map(|name| {
                marks
                    .iter()
                    .find(|(known, _)| known == name)
                    .map(|(_, value)| *value)
            })
            .fold(0.0, f32::max);
        if !self.marks.is_empty() {
            // A marked layer lies where its mark is, and all but takes
            // over there.
            return marked * self.strength * MARKED;
        }
        let patchy =
            ((patch * 1.6 + 1.0 - self.patches * 1.4).clamp(0.0, 1.0)).powf(1.0 + self.patches);
        self.strength
            * within(slope, self.slope, SLOPE_EASE)
            * within(height, self.height, HEIGHT_EASE)
            * (1.0 - self.patches + self.patches * patchy)
    }
}

/// Each point's weights for up to [`LAYERS`] layers, summing to 1. The
/// first layer lies where no other does.
pub fn weights(field: &Heightfield, rules: &[LayerRule], seed: u32) -> Vec<[f32; LAYERS]> {
    let count = rules.len().min(LAYERS);
    let mut out = Vec::with_capacity(field.heights.len());
    for z in 0..field.size.y as i32 {
        for x in 0..field.size.x as i32 {
            let at = field.origin + Vec2::new(x as f32, z as f32) * field.spacing;
            let normal = field.normal(x, z);
            let slope = normal.y.clamp(-1.0, 1.0).acos().to_degrees();
            let height = field.height(x, z);
            let index = z as usize * field.size.x as usize + x as usize;
            let marks: Vec<(String, f32)> = field
                .mark_names
                .iter()
                .cloned()
                .zip(field.marks[index])
                .collect();
            let mut weight = [0.0; LAYERS];
            for (index, rule) in rules.iter().take(count).enumerate() {
                let patch = fractal(
                    at,
                    rule.patch_metres,
                    4,
                    0.55,
                    seed ^ (index as u32 * 0x9e37),
                );
                weight[index] = rule.weight(slope, height, &marks, patch);
            }
            weight[0] = weight[0].max(0.05);
            let sum: f32 = weight.iter().sum();
            for value in &mut weight {
                *value /= sum;
            }
            out.push(weight);
        }
    }
    out
}

/// One layer's weight over a whole imported terrain: `values` row by row,
/// the first row at the least Z, 0 to 1, of any resolution (it is resampled
/// to the heightfield).
#[derive(Clone, Debug)]
pub struct WeightMap {
    pub width: u32,
    pub height: u32,
    pub values: Vec<f32>,
}

impl WeightMap {
    /// Bilinear value at `u`, `v` in 0..=1 across the map.
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        let fx = (u.clamp(0.0, 1.0) * (self.width - 1) as f32).max(0.0);
        let fy = (v.clamp(0.0, 1.0) * (self.height - 1) as f32).max(0.0);
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let at = |x: u32, y: u32| self.values[(y * self.width + x) as usize];
        let near = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
        let far = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
        near + (far - near) * ty
    }
}

/// Each point's weights from per-layer maps laid over the whole field,
/// shared out to sum to 1. Where no layer has any weight, the first lies.
pub fn weights_from_maps(field: &Heightfield, maps: &[WeightMap]) -> Vec<[f32; LAYERS]> {
    let count = maps.len().min(LAYERS);
    let (nx, nz) = (field.size.x.max(2), field.size.y.max(2));
    let mut out = Vec::with_capacity(field.heights.len());
    for z in 0..field.size.y {
        let v = z as f32 / (nz - 1) as f32;
        for x in 0..field.size.x {
            let u = x as f32 / (nx - 1) as f32;
            let mut weight = [0.0; LAYERS];
            for (index, map) in maps.iter().take(count).enumerate() {
                weight[index] = map.sample(u, v).max(0.0);
            }
            let sum: f32 = weight.iter().sum();
            if sum <= 1e-4 {
                weight = [0.0; LAYERS];
                weight[0] = 1.0;
            } else {
                for value in &mut weight {
                    *value /= sum;
                }
            }
            out.push(weight);
        }
    }
    out
}

/// The weights as two textures of four 8-bit weights a point (layers 0 to
/// 3, then 4 to 7), the size of the heightfield. A point's eight bytes sum
/// to 255, nearly.
pub fn images(field: &Heightfield, weights: &[[f32; LAYERS]]) -> [Image; 2] {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let make = |first: usize| {
        let data = weights
            .iter()
            .flat_map(|weight| {
                [
                    byte(weight[first]),
                    byte(weight[first + 1]),
                    byte(weight[first + 2]),
                    byte(weight[first + 3]),
                ]
            })
            .collect();
        Image::new(
            Extent3d {
                width: field.size.x,
                height: field.size.y,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        )
    };
    [make(0), make(4)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::{Shaping, TerrainShape};

    #[test]
    fn a_rule_lies_within_its_slopes_and_heights_and_where_marked() {
        let rock = LayerRule {
            slope: [30.0, 90.0],
            ..default()
        };
        assert_eq!(rock.weight(10.0, 0.0, &[], 0.0), 0.0);
        assert_eq!(rock.weight(50.0, 0.0, &[], 0.0), 1.0);
        let between = rock.weight(27.0, 0.0, &[], 0.0);
        assert!(between > 0.0 && between < 1.0);
        let gravel = LayerRule {
            marks: vec!["bed".into()],
            ..default()
        };
        let marks = vec![("bed".to_string(), 0.5)];
        assert_eq!(gravel.weight(0.0, 0.0, &marks, 0.0), MARKED * 0.5);
        assert_eq!(gravel.weight(0.0, 0.0, &[], 0.0), 0.0);
        let low = LayerRule {
            height: [-5.0, 2.0],
            ..default()
        };
        assert_eq!(low.weight(0.0, 10.0, &[], 0.0), 0.0);
    }

    #[test]
    fn weights_sum_to_one_and_the_stream_is_gravel() {
        let shape = TerrainShape {
            size: Vec2::splat(40.0),
            spacing: 1.0,
            relief: 1.0,
            shapes: vec![Shaping::Channel {
                course: vec![Vec3::new(-20.0, 0.0, 0.0), Vec3::new(20.0, -1.0, 0.0)],
                width: 3.0,
                banks: 3.0,
                mark: Some("bed".into()),
                banks_mark: None,
            }],
            ..default()
        };
        let field = Heightfield::of(&shape);
        let rules = vec![
            LayerRule::default(),
            LayerRule {
                marks: vec!["bed".into()],
                ..default()
            },
        ];
        let all = weights(&field, &rules, 3);
        for weight in &all {
            assert!((weight.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        }
        let index = |at: Vec2| {
            let grid = ((at - field.origin) / field.spacing).round().as_uvec2();
            (grid.y * field.size.x + grid.x) as usize
        };
        assert!(all[index(Vec2::new(5.0, 0.0))][1] > 0.9);
        assert!(all[index(Vec2::new(5.0, 15.0))][0] > 0.99);
        let [low, high] = images(&field, &all);
        assert_eq!(low.texture_descriptor.size.width, field.size.x);
        let texel = &low.data.as_ref().unwrap()[index(Vec2::new(5.0, 0.0)) * 4..][..4];
        assert!(texel[1] > 220, "{texel:?}");
        assert!(high.data.as_ref().unwrap().iter().all(|byte| *byte == 0));
    }
}

#[cfg(test)]
mod imported_tests {
    use super::*;

    #[test]
    fn weights_from_maps_share_out_and_fall_back_to_the_first_layer() {
        let field = Heightfield::from_heights(Vec2::new(1.0, 1.0), UVec2::new(2, 2), vec![0.0; 4]);
        // layer 0: left column only; layer 1: everywhere half; nothing at bottom right for 0.
        let a = WeightMap { width: 2, height: 2, values: vec![1.0, 0.0, 1.0, 0.0] };
        let b = WeightMap { width: 2, height: 2, values: vec![1.0, 1.0, 0.0, 0.0] };
        let w = weights_from_maps(&field, &[a, b]);
        assert_eq!(w.len(), 4);
        assert!((w[0][0] - 0.5).abs() < 1e-6 && (w[0][1] - 0.5).abs() < 1e-6);
        assert!((w[1][1] - 1.0).abs() < 1e-6);
        // bottom right has no weight in either map: the first layer lies.
        assert_eq!(w[3][0], 1.0);
        for point in &w {
            assert!((point.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn a_weight_map_is_read_between_its_texels() {
        let map = WeightMap { width: 2, height: 1, values: vec![0.0, 1.0] };
        assert!((map.sample(0.25, 0.0) - 0.25).abs() < 1e-6);
    }
}
