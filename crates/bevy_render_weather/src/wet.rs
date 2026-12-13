//! Wet surfaces.
//!
//! As [`Weather::wetness`](crate::Weather::wetness) rises, every
//! [`StandardMaterial`] that takes water darkens (water fills the pores of a
//! rough surface and less light comes back out) and glosses over (the film
//! of water on top is smooth). Smooth, hard surfaces only gloss a little
//! more; metals do not darken. The materials are put back as it dries.
//!
//! This changes the materials themselves, on the CPU, in sixteen steps from
//! dry to wet: there is no shader of its own, so it works with any renderer
//! that reads [`StandardMaterial`], ray-traced lighting included.
//!
//! What follows from that:
//!
//! - A surface is wet whether or not it is under a roof. Say what stays
//!   dry: a material given to [`WetSurfaces::keep_dry`] is left alone.
//! - There are no puddles: the whole of a material is as wet as the rest.
//! - A material's dry values are remembered the first time it gets wet. To
//!   change one while it is wet, change it and call
//!   [`WetSurfaces::forget`], or change it while it is dry.

use bevy::{
    asset::{AssetEvent, AssetId},
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use crate::{Weather, WeatherSystems};

/// Dry to wet in this many steps: a material is written when the step
/// changes, not every frame.
const STEPS: f32 = 16.0;
/// What is left of a porous surface's colour when it is wet through.
const POROUS_WET: f32 = 0.45;
/// What is left of a surface's roughness when it is wet through.
const ROUGHNESS_WET: f32 = 0.3;
/// Water's reflectance, as [`StandardMaterial::reflectance`] counts it.
const WATER_REFLECTANCE: f32 = 0.35;

pub(crate) struct WetPlugin;

impl Plugin for WetPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WetSurfaces>()
            .add_systems(Update, wet_surfaces.after(WeatherSystems));
    }
}

/// Which materials get wet, and what they were dry.
#[derive(Resource, Debug)]
pub struct WetSurfaces {
    /// Off: materials are left (and put back) dry.
    pub enabled: bool,
    /// Materials that never get wet: indoors, under cover.
    kept_dry: HashSet<AssetId<StandardMaterial>>,
    /// Kept dry since the materials were last written: to be put back, if
    /// they were wet by then.
    newly_dry: Vec<AssetId<StandardMaterial>>,
    dry: HashMap<AssetId<StandardMaterial>, Dry>,
    /// The step the materials were last written at.
    step: u32,
}

impl Default for WetSurfaces {
    fn default() -> Self {
        Self {
            enabled: true,
            kept_dry: HashSet::default(),
            newly_dry: Vec::new(),
            dry: HashMap::default(),
            step: 0,
        }
    }
}

impl WetSurfaces {
    /// `material` never gets wet: it is indoors, or under cover. If it is
    /// wet now it is put back dry.
    pub fn keep_dry(&mut self, material: AssetId<StandardMaterial>) {
        if self.kept_dry.insert(material) {
            self.newly_dry.push(material);
        }
    }

    /// Forgets what `material` was dry: what it is now is taken as dry the
    /// next time it is written.
    pub fn forget(&mut self, material: AssetId<StandardMaterial>) {
        self.dry.remove(&material);
    }
}

#[derive(Clone, Copy, Debug)]
struct Dry {
    base_color: Color,
    perceptual_roughness: f32,
    reflectance: f32,
}

/// A material as wet as `wetness` (0 to 1), from what it is dry.
fn wetted(material: &mut StandardMaterial, dry: Dry, wetness: f32) {
    // Rough means porous: polished stone and paint take no water in.
    let porous = ((dry.perceptual_roughness - 0.45) / 0.4).clamp(0.0, 1.0);
    // Metal has no pores to fill.
    let darkening = wetness * porous * (1.0 - material.metallic);
    let keep = 1.0 - (1.0 - POROUS_WET) * darkening;
    let color = dry.base_color.to_linear();
    material.base_color = Color::linear_rgba(
        color.red * keep,
        color.green * keep,
        color.blue * keep,
        color.alpha,
    );
    material.perceptual_roughness =
        (dry.perceptual_roughness * (1.0 - (1.0 - ROUGHNESS_WET) * wetness)).max(0.045);
    material.reflectance = dry.reflectance
        + (WATER_REFLECTANCE - dry.reflectance) * wetness * (1.0 - material.metallic);
}

fn wet_surfaces(
    weather: Res<Weather>,
    mut surfaces: ResMut<WetSurfaces>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut events: MessageReader<AssetEvent<StandardMaterial>>,
) {
    let surfaces = surfaces.bypass_change_detection();
    let mut added = Vec::new();
    for event in events.read() {
        match event {
            AssetEvent::Added { id } => added.push(*id),
            AssetEvent::Removed { id } => {
                surfaces.dry.remove(id);
                surfaces.kept_dry.remove(id);
            }
            AssetEvent::Unused { id } => {
                surfaces.dry.remove(id);
            }
            _ => {}
        }
    }

    for id in std::mem::take(&mut surfaces.newly_dry) {
        if let Some(dry) = surfaces.dry.remove(&id)
            && let Some(mut material) = materials.get_mut(id)
        {
            wetted(&mut material, dry, 0.0);
        }
    }

    let wetness = if surfaces.enabled {
        weather.wetness()
    } else {
        0.0
    };
    let step = (wetness * STEPS).round() as u32;
    let wetness = step as f32 / STEPS;

    if step != surfaces.step {
        surfaces.step = step;
        let ids: Vec<_> = materials.ids().collect();
        for id in ids {
            write(surfaces, &mut materials, id, wetness);
        }
    } else if step > 0 {
        // Materials that arrived while it is wet.
        for id in added {
            write(surfaces, &mut materials, id, wetness);
        }
    }
    if step == 0 {
        surfaces.dry.clear();
    }
}

fn write(
    surfaces: &mut WetSurfaces,
    materials: &mut Assets<StandardMaterial>,
    id: AssetId<StandardMaterial>,
    wetness: f32,
) {
    if surfaces.kept_dry.contains(&id) {
        return;
    }
    let dry = match surfaces.dry.get(&id) {
        Some(dry) => *dry,
        None => {
            let Some(material) = materials.get(id) else {
                return;
            };
            // Glass and water are wet already; a blended surface is not a
            // thing rain soaks.
            if !matches!(material.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_)) {
                return;
            }
            let dry = Dry {
                base_color: material.base_color,
                perceptual_roughness: material.perceptual_roughness,
                reflectance: material.reflectance,
            };
            surfaces.dry.insert(id, dry);
            dry
        }
    };
    if let Some(mut material) = materials.get_mut(id) {
        wetted(&mut material, dry, wetness);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dry_of(material: &StandardMaterial) -> Dry {
        Dry {
            base_color: material.base_color,
            perceptual_roughness: material.perceptual_roughness,
            reflectance: material.reflectance,
        }
    }

    #[test]
    fn rough_stone_darkens_and_glosses_and_comes_back() {
        let mut stone = StandardMaterial {
            base_color: Color::linear_rgb(0.5, 0.4, 0.3),
            perceptual_roughness: 0.9,
            ..default()
        };
        let dry = dry_of(&stone);
        wetted(&mut stone, dry, 1.0);
        assert!((stone.base_color.to_linear().red - 0.5 * POROUS_WET).abs() < 1e-5);
        assert!((stone.perceptual_roughness - 0.27).abs() < 1e-5);
        assert!((stone.reflectance - WATER_REFLECTANCE).abs() < 1e-5);
        wetted(&mut stone, dry, 0.0);
        assert_eq!(stone.base_color, dry.base_color);
        assert_eq!(stone.perceptual_roughness, 0.9);
    }

    #[test]
    fn polished_and_metal_surfaces_keep_their_colour() {
        let mut marble = StandardMaterial {
            base_color: Color::linear_rgb(0.8, 0.8, 0.8),
            perceptual_roughness: 0.3,
            ..default()
        };
        let dry = dry_of(&marble);
        wetted(&mut marble, dry, 1.0);
        assert_eq!(marble.base_color.to_linear().red, 0.8);
        assert!(marble.perceptual_roughness < 0.3);

        let mut iron = StandardMaterial {
            base_color: Color::linear_rgb(0.5, 0.5, 0.5),
            perceptual_roughness: 0.9,
            metallic: 1.0,
            ..default()
        };
        let dry = dry_of(&iron);
        wetted(&mut iron, dry, 1.0);
        assert_eq!(iron.base_color.to_linear().red, 0.5);
        assert_eq!(iron.reflectance, dry.reflectance);
    }
}
