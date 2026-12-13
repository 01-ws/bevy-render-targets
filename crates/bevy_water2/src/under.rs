//! Under the water: what a camera sees when it goes below the surface.
//!
//! The surface itself is drawn from below by the water's shader: a window
//! overhead, and a mirror of the deep around it. This module does the rest
//! for every [`WaterViewer`]: while the camera is under a sheet's surface it
//! has [`Underwater`], and a `DistanceFog` in the water's colour that takes
//! the view away within a few times the water's clarity. When it comes up,
//! the fog it had before is put back.
//!
//! A game reads [`Underwater`] for what else it wants there: a muffled
//! sound, a tint, bubbles.

use bevy::{
    camera::Exposure,
    pbr::{DistanceFog, FogFalloff},
    prelude::*,
};

use crate::{Filled, Water, WaterViewer, bed::Bed, swell::surface_of};

/// How far one sees under water, as a multiple of [`Water::clarity`].
const SEEN_UNDER: f32 = 2.5;
/// Light is lost on the way down: by this many metres there is a third of
/// it left, times the clarity.
const DIMS_OVER: f32 = 4.0;

/// On a [`WaterViewer`] camera while it is under the water.
#[derive(Component, Clone, Debug)]
pub struct Underwater {
    /// How far under the surface it is, in metres.
    pub depth: f32,
    /// The fog the camera had when it went under.
    before: Option<DistanceFog>,
}

/// What the brightest sun would send back from a white, matt, level thing,
/// in nits: what lights the water from above.
fn daylight(lights: &Query<(&DirectionalLight, &GlobalTransform)>) -> f32 {
    lights
        .iter()
        .map(|(light, transform)| {
            let up = transform.back().y.max(0.0);
            // A tenth of it for the sky, with the sun at the horizon too.
            light.illuminance * (up * 0.9 + 0.1) / core::f32::consts::PI
        })
        .fold(0.0, f32::max)
}

/// The fog a camera has `depth` metres under `water` in that light.
fn fog_under(water: &Water, depth: f32, light: f32, exposure: f32) -> DistanceFog {
    let color = water.color.to_linear();
    let left = (-depth / (DIMS_OVER * water.clarity.max(0.05))).exp();
    // Bevy's fog colour is what reaches the sensor, so it is exposed here.
    let bright = 0.6 * light * exposure * left;
    DistanceFog {
        color: Color::linear_rgb(
            color.red * bright,
            color.green * bright,
            color.blue * bright,
        ),
        directional_light_color: Color::NONE,
        directional_light_exponent: 8.0,
        falloff: FogFalloff::from_visibility(water.clarity.max(0.05) * SEEN_UNDER),
    }
}

/// Puts every [`WaterViewer`] that is under a surface in the water's fog,
/// and takes it out again when it comes up.
#[allow(clippy::type_complexity)]
pub(crate) fn submerge(
    mut commands: Commands,
    time: Res<Time>,
    waters: Query<(&Water, &GlobalTransform, Option<&Bed>, Option<&Filled>)>,
    lights: Query<(&DirectionalLight, &GlobalTransform)>,
    mut cameras: Query<
        (
            Entity,
            &GlobalTransform,
            Option<&Exposure>,
            Option<&DistanceFog>,
            Option<&mut Underwater>,
        ),
        With<WaterViewer>,
    >,
) {
    let now = time.elapsed_secs_wrapped();
    for (camera, transform, exposure, fog, under) in &mut cameras {
        let eye = transform.translation();
        // The deepest it is under any sheet.
        let deepest = waters
            .iter()
            .filter_map(|(water, sheet, bed, filled)| {
                let surface = match filled {
                    Some(filled) => filled.surface_at(eye),
                    None => surface_of(water, sheet, bed, eye, now),
                }?;
                (surface.depth > 0.0).then_some((water, surface.depth))
            })
            .max_by(|one, other| one.1.total_cmp(&other.1));
        match (deepest, under) {
            (Some((water, depth)), under) => {
                let exposure = exposure.copied().unwrap_or_default().exposure();
                let wanted = fog_under(water, depth, daylight(&lights), exposure);
                match under {
                    Some(mut under) => under.depth = depth,
                    None => {
                        commands.entity(camera).insert(Underwater {
                            depth,
                            before: fog.cloned(),
                        });
                    }
                }
                commands.entity(camera).insert(wanted);
            }
            (None, Some(under)) => {
                let mut camera = commands.entity(camera);
                camera.remove::<Underwater>();
                match &under.before {
                    Some(before) => camera.insert(before.clone()),
                    None => camera.remove::<DistanceFog>(),
                };
            }
            (None, None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_under_the_surface_is_in_the_water_s_fog_until_it_comes_up() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .add_systems(Update, submerge);
        app.world_mut().spawn((
            Water {
                size: Vec2::splat(50.0),
                clarity: 4.0,
                ..default()
            },
            Transform::from_xyz(0.0, 2.0, 0.0),
        ));
        app.world_mut().spawn((
            DirectionalLight {
                illuminance: 100_000.0,
                ..default()
            },
            Transform::default().looking_to(Vec3::new(0.0, -1.0, -0.2), Vec3::Y),
        ));
        let mist = DistanceFog {
            falloff: FogFalloff::from_visibility(900.0),
            ..default()
        };
        let diver = app
            .world_mut()
            .spawn((
                WaterViewer,
                mist.clone(),
                Transform::from_xyz(3.0, 0.5, 3.0),
            ))
            .id();
        let walker = app
            .world_mut()
            .spawn((WaterViewer, Transform::from_xyz(3.0, 3.0, 3.0)))
            .id();
        app.update();
        app.update();
        let under = app.world().get::<Underwater>(diver).unwrap();
        assert!((under.depth - 1.5).abs() < 1e-3);
        let fog = app.world().get::<DistanceFog>(diver).unwrap();
        // One sees ten metres in water that is clear for four.
        let FogFalloff::Exponential { density } = fog.falloff else {
            panic!("not the fog of water");
        };
        let FogFalloff::Exponential { density: at_ten } = FogFalloff::from_visibility(10.0) else {
            panic!();
        };
        assert!((density - at_ten).abs() < 1e-6);
        assert!(fog.color.to_linear().green > 0.0);
        assert!(app.world().get::<Underwater>(walker).is_none());
        assert!(app.world().get::<DistanceFog>(walker).is_none());

        // Up again: the mist it had is back.
        app.world_mut()
            .get_mut::<Transform>(diver)
            .unwrap()
            .translation
            .y = 2.5;
        app.update();
        app.update();
        assert!(app.world().get::<Underwater>(diver).is_none());
        let FogFalloff::Exponential { density } =
            app.world().get::<DistanceFog>(diver).unwrap().falloff
        else {
            panic!();
        };
        let FogFalloff::Exponential { density: misty } = mist.falloff else {
            panic!();
        };
        assert_eq!(density, misty);
    }

    #[test]
    fn deeper_water_is_darker() {
        let water = Water::default();
        let shallow = fog_under(&water, 0.5, 20_000.0, 1e-4).color.to_linear();
        let deep = fog_under(&water, 8.0, 20_000.0, 1e-4).color.to_linear();
        assert!(shallow.green > deep.green * 2.0);
        assert!(deep.green > 0.0);
    }
}
