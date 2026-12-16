//! Lamp shadow maps within a share of the GPU's memory.
//!
//! Bevy draws a spot light's shadow map into the directional lights' shadow
//! texture array, one layer at the sun's size each (16 MiB at 2048), and a
//! point light's into a cubemap of six faces. Every lamp whose author gave
//! it shadows holds its layer while it is in view: Atompunk Factory's 26
//! shadowed street lamps and the sun's three cascades were 464 MiB.
//!
//! A lamp's author's wish is kept ([`ShadowWish`]); twice a second the lamps
//! that wish for shadows are ranked by what they bring to the view (lit, in
//! view, brightest for their distance), and shadow maps are given to them in
//! that order while their layers fit the share: a sixteenth of the GPU's
//! budget, less the sun's cascades. A GPU with room keeps every shadow its
//! author gave; a smaller one keeps the near and bright ones, and the far
//! lamps light without shadow maps.

use std::time::{Duration, Instant};

use bevy::camera::primitives::{Frustum, Sphere};
use bevy::light::{CascadeShadowConfig, DirectionalLightShadowMap, PointLightShadowMap};
use bevy::math::Vec3A;
use bevy::prelude::*;

use super::GpuMemoryBudget;
use crate::{LightingTechnique, RenderFeatures, RendererCapabilities};

/// Whether a lamp's author gave it shadow maps. Its `shadow_maps_enabled` is
/// then set from this and the share ([`budget_shadows`]); set this, not that.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowWish(pub bool);

/// The share of the GPU's budget lamp and sun shadow maps may take: one part
/// in this many.
pub const SHARE: u64 = 16;

const INTERVAL: Duration = Duration::from_millis(500);

/// What one lamp's shadow map costs, in bytes: a layer (spot) or a cubemap
/// (point), of 32-bit depth.
fn cost(spot: bool, directional_size: usize, point_size: usize) -> u64 {
    let (side, faces) = if spot { (directional_size, 1) } else { (point_size, 6) };
    (side * side * 4 * faces) as u64
}

/// How much a lamp brings to the view: its intensity over the square of its
/// distance (no less than a metre), nothing when it is dark or out of view.
fn importance(intensity: f32, distance: f32, in_view: bool) -> f32 {
    if !in_view || intensity <= 0.0 {
        return 0.0;
    }
    intensity / distance.max(1.0).powi(2)
}

/// Which lamps get shadow maps: by importance, while their costs fit `room`.
/// `lamps` are (importance, cost); returns their indices.
pub fn choose(lamps: &[(f32, u64)], room: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..lamps.len()).filter(|&i| lamps[i].0 > 0.0).collect();
    order.sort_by(|&a, &b| lamps[b].0.total_cmp(&lamps[a].0));
    let mut left = room;
    order
        .into_iter()
        .filter(|&i| {
            let fits = lamps[i].1 <= left;
            if fits {
                left -= lamps[i].1;
            }
            fits
        })
        .collect()
}

/// Gives shadow maps to the lamps that matter most, within the share.
#[allow(clippy::type_complexity)]
pub fn budget_shadows(
    budget: Option<Res<GpuMemoryBudget>>,
    directional_map: Res<DirectionalLightShadowMap>,
    point_map: Res<PointLightShadowMap>,
    cameras: Query<(&Camera, &GlobalTransform, &Frustum, Option<&RenderFeatures>), With<Camera3d>>,
    capabilities: Option<Res<RendererCapabilities>>,
    suns: Query<(&DirectionalLight, Option<&CascadeShadowConfig>)>,
    mut spots: Query<(&mut SpotLight, &GlobalTransform, &ShadowWish, Option<&InheritedVisibility>), Without<PointLight>>,
    mut points: Query<(&mut PointLight, &GlobalTransform, &ShadowWish, Option<&InheritedVisibility>), Without<SpotLight>>,
    mut last: Local<Option<Instant>>,
) {
    let now = Instant::now();
    if last.is_some_and(|last| now.duration_since(last) < INTERVAL) {
        return;
    }
    *last = Some(now);
    // Without a budget, the author's wish as it is.
    let Some(budget) = budget else {
        for (mut spot, _, wish, _) in &mut spots {
            if spot.shadow_maps_enabled != wish.0 {
                spot.shadow_maps_enabled = wish.0;
            }
        }
        for (mut point, _, wish, _) in &mut points {
            if point.shadow_maps_enabled != wish.0 {
                point.shadow_maps_enabled = wish.0;
            }
        }
        return;
    };
    let Some((_, eye, frustum, features)) = cameras
        .iter()
        .filter(|(camera, ..)| camera.is_active)
        .max_by_key(|(camera, ..)| camera.order)
    else {
        return;
    };
    let eye = eye.translation();
    let (directional_size, point_size) = (directional_map.size, point_map.size);
    let cascades: u64 = suns
        .iter()
        .filter(|(sun, _)| sun.shadow_maps_enabled)
        .map(|(_, config)| config.map_or(4, |config| config.bounds.len()) as u64)
        .sum();
    // Solari traces the lamps' shadows: shadow maps would be drawn for nothing.
    let solari = features.is_some_and(|features| {
        features.lighting == LightingTechnique::Solari
            && capabilities.as_deref().is_some_and(|capabilities| capabilities.supports_lighting(LightingTechnique::Solari))
    });
    let room = if solari { 0 } else { budget.budget / SHARE };
    let room = room.saturating_sub(cascades * cost(true, directional_size, point_size));
    let in_view = |at: Vec3, range: f32| {
        frustum.intersects_sphere(
            &Sphere {
                center: Vec3A::from(at),
                radius: range,
            },
            true,
        )
    };
    let mut lamps: Vec<(f32, u64)> = Vec::new();
    // A lamp counts when its author gave it shadows, it is not hidden and its
    // reach is in view.
    for (spot, at, wish, shown) in &spots {
        let at = at.translation();
        let seen = wish.0 && shown.is_none_or(|shown| shown.get()) && in_view(at, spot.range);
        let weight = importance(spot.intensity, at.distance(eye), seen);
        lamps.push((weight, cost(true, directional_size, point_size)));
    }
    let spot_count = lamps.len();
    for (point, at, wish, shown) in &points {
        let at = at.translation();
        let seen = wish.0 && shown.is_none_or(|shown| shown.get()) && in_view(at, point.range);
        let weight = importance(point.intensity, at.distance(eye), seen);
        lamps.push((weight, cost(false, directional_size, point_size)));
    }
    let chosen = choose(&lamps, room);
    let mut on = vec![false; lamps.len()];
    for index in chosen {
        on[index] = true;
    }
    for (index, (mut spot, ..)) in spots.iter_mut().enumerate() {
        if spot.shadow_maps_enabled != on[index] {
            spot.shadow_maps_enabled = on[index];
        }
    }
    for (index, (mut point, ..)) in points.iter_mut().enumerate() {
        let on = on[spot_count + index];
        if point.shadow_maps_enabled != on {
            point.shadow_maps_enabled = on;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brightest_near_lamps_get_shadows_while_they_fit() {
        let layer = cost(true, 2048, 1024);
        assert_eq!(layer, 16 << 20);
        // Four lamps, room for two layers: the two that bring the most.
        let lamps = [(1.0, layer), (5.0, layer), (0.0, layer), (3.0, layer)];
        assert_eq!(choose(&lamps, 2 * layer), vec![1, 3]);
        // Room for all: every lamp that brings anything.
        assert_eq!(choose(&lamps, 100 * layer), vec![1, 3, 0]);
        // A dark or unseen lamp brings nothing.
        assert_eq!(importance(100.0, 10.0, false), 0.0);
        assert_eq!(importance(0.0, 10.0, true), 0.0);
        assert!(importance(100.0, 2.0, true) > importance(100.0, 20.0, true));
    }
}
