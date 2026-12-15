//! What a camera does to the picture once the world is drawn: what is out of focus, what moved
//! while the shutter was open, the air between the view and what it sees, the lens, the grade.
//!
//! Every one of these is Bevy's own effect. What is here is one component that says which of
//! them a camera has, [`CameraEffects`], and the systems that keep Bevy's components as it says.
//! The reason for it is the same as for [`RenderFeatures`](crate::RenderFeatures): an effect is
//! offered where it is right. Depth of field and motion blur were not, under any upscaler, in
//! Bevy 0.20.1 (CHALLENGES.md, P19 and P20; both are patched in this workspace and tested in
//! `bevy_upscalers/tests/app.rs`), and a game should not have to find that out for each.
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use bevy_render_targets::{CameraEffects, Focus, Shutter};
//! # fn setup(mut commands: Commands) {
//! commands.spawn((
//!     Camera3d::default(),
//!     CameraEffects {
//!         depth_of_field: Some(Focus::at(4.0)),
//!         motion_blur: Some(Shutter::default()),
//!         vignette: 0.3,
//!         ..default()
//!     },
//! ));
//! # }
//! ```
//!
//! The component owns the Bevy components it stands for: taking a field back to nothing takes
//! Bevy's component off the camera, also one the application put there itself.

use bevy::camera::Exposure;
use bevy::light::{FogVolume, VolumetricFog, VolumetricLight};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::post_process::dof::{DepthOfField, DepthOfFieldMode};
use bevy::post_process::effect_stack::{ChromaticAberration, Vignette};
use bevy::post_process::motion_blur::MotionBlur;
use bevy::prelude::*;
use bevy::render::view::ColorGrading;

/// The effects of one camera. Nothing by default.
#[derive(Component, Clone, Debug, Default, PartialEq, Reflect)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct CameraEffects {
    /// Depth of field: what is not at the distance in focus is blurred.
    pub depth_of_field: Option<Focus>,
    /// Motion blur: what moved in the frame is smeared along its way.
    pub motion_blur: Option<Shutter>,
    /// Fog with depth around the view, and the sun's shafts in it.
    pub air: Option<Air>,
    /// Haze over distance, thinner higher up: Bevy's distance fog, as an Unreal level's
    /// exponential height fog.
    pub haze: Option<Haze>,
    /// How much the picture darkens towards its corners, from 0 (not at all) to 1.
    pub vignette: f32,
    /// How far the colours part towards the picture's edge, from 0 (not at all); 0.02 is
    /// plain to see.
    pub chromatic_aberration: f32,
    /// The picture's colour.
    pub grade: Grade,
}

/// What is in focus, and how quickly the rest is not.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
#[reflect(Clone, PartialEq)]
pub struct Focus {
    /// The distance that is sharp, in metres.
    pub distance: f32,
    /// The aperture, in f-stops: the smaller, the more is blurred. A real lens has 1.4 to 22;
    /// at a game's distances 0.1 to 1 is what shows.
    pub f_stops: f32,
    /// Blur as a lens blurs, with bright points becoming discs, and not as a Gaussian. Costs
    /// a second texture the size of the picture.
    pub bokeh: bool,
}

impl Focus {
    /// In focus at `distance` metres, at an aperture that shows at a few metres.
    pub fn at(distance: f32) -> Self {
        Self {
            distance,
            f_stops: 0.25,
            bokeh: false,
        }
    }
}

/// How long the shutter is open.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
#[reflect(Clone, PartialEq)]
pub struct Shutter {
    /// The share of the frame the shutter is open for: 0.5 is a film camera's 180 degrees.
    pub angle: f32,
    /// Samples to each side of a pixel along its way: 1 to 4.
    pub samples: u32,
}

impl Default for Shutter {
    fn default() -> Self {
        Self {
            angle: 0.5,
            samples: 2,
        }
    }
}

/// The air around the view: fog that has depth, lit by what lights the scene.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
#[reflect(Clone, PartialEq)]
pub struct Air {
    /// How thick the fog around the view is: the share of light it sends another way in each
    /// metre. 0 is none, and then the air is what a scene's own fog volumes are seen through.
    /// Bevy lights a fog volume as if the light had come through as much of it as the volume
    /// is across, so what is all round the view is dim for its thickness: 0.005 is a haze,
    /// and a mist in a place is better a volume the size of the place.
    pub density: f32,
    /// Its colour.
    pub color: Color,
    /// How far from the view it reaches, in metres. The fog is a box of twice this, kept around
    /// the view.
    pub reach: f32,
    /// The sun's and the moon's shafts in it: every directional light that casts shadows
    /// lights the fog through its shadow map.
    pub shafts: bool,
    /// How much light the fog has of itself, where no light reaches it.
    pub ambient: f32,
    /// Steps along each pixel's way through it: 32 to 128.
    pub steps: u32,
}

impl Default for Air {
    fn default() -> Self {
        Self {
            density: 0.005,
            color: Color::WHITE,
            reach: 60.0,
            shafts: true,
            ambient: 0.05,
            steps: 64,
        }
    }
}

/// Haze: what the air takes from the light of what is far off, and the light it gives in its
/// place. At height `y` it takes `density * e^(-falloff * (y - height))` of the light in each
/// metre (plus the second layer's), and what is `d` metres off keeps `e^(-that * d)` of it.
///
/// It is Bevy's [`DistanceFog`] (exponential), which is as thick along the whole of a view's
/// way as at its start: the thickness is taken at the camera's height, every frame. Unreal
/// integrates its height fog along the way, so looking down from high up or up into the sky
/// differs; along the ground, where a level is seen from, the two agree. The sky (a skybox
/// or the atmosphere) is not hazed.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
#[reflect(Clone, PartialEq)]
pub struct Haze {
    /// How much of the light it takes in each metre at `height`.
    pub density: f32,
    /// The height (y, metres) `density` is at.
    pub height: f32,
    /// How quickly it thins going up, in each metre.
    pub falloff: f32,
    /// A second layer on top: density, height and falloff.
    pub second: Option<Vec3>,
    /// The colour of its light, linear.
    pub color: Color,
    /// How bright `color` 1 is, in cd/m² (nits).
    pub brightness: f32,
}

impl Haze {
    /// How much of the light it takes in each metre at height `y`.
    pub fn density_at(&self, y: f32) -> f32 {
        let layer = |density: f32, height: f32, falloff: f32| {
            density * (-falloff * (y - height)).clamp(-80.0, 80.0).exp()
        };
        layer(self.density, self.height, self.falloff)
            + self
                .second
                .map_or(0.0, |second| layer(second.x, second.y, second.z))
    }

    /// The distance fog of a camera at height `eye_y`, with `exposure` (Bevy's
    /// [`Exposure::exposure`]) and the share `light` of its light that the daylight gives
    /// ([`HazeLight`]). Bevy's fog colour is what reaches the sensor, not exposed by the
    /// shader, so it is exposed here.
    pub fn fog(&self, eye_y: f32, exposure: f32, light: f32) -> DistanceFog {
        let color = self.color.to_linear() * (self.brightness * exposure * light.max(0.0));
        DistanceFog {
            color: Color::linear_rgb(color.red, color.green, color.blue),
            // No glow towards the sun: it reads every directional light's shadow map for
            // every pixel, and the converted Unreal levels have none (directional inscattering 0).
            directional_light_color: Color::NONE,
            directional_light_exponent: 8.0,
            falloff: FogFalloff::Exponential {
                density: self.density_at(eye_y),
            },
        }
    }
}

/// The share of a [`Haze`]'s light that the daylight gives now: 1 by day (the default, when
/// a camera has none), less at dusk, near 0 at night. The application keeps it with its sun.
#[derive(Component, Clone, Copy, Debug, PartialEq, Reflect)]
#[reflect(Component, Clone, PartialEq)]
pub struct HazeLight(pub f32);

/// The fog a camera's [`Haze`] makes now, kept by this module for every camera that has haze.
/// It is also the camera's [`DistanceFog`], unless the camera is [`HazeElsewhere`].
#[derive(Component, Clone, Debug)]
pub struct HazeFog(pub DistanceFog);

/// The camera's [`DistanceFog`] is someone else's to write (bevy_render_weather's, which
/// lays its weather over a clear day's fog): the haze is only kept in [`HazeFog`], for them.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct HazeElsewhere;

/// The camera's [`DistanceFog`] is the haze's: this module put it there.
#[derive(Component)]
struct HazeOwnsFog;

/// Whether two distance fogs look the same, as far as [`Haze::fog`] sets them.
fn same_fog(a: &DistanceFog, b: &DistanceFog) -> bool {
    let density = |fog: &DistanceFog| match fog.falloff {
        FogFalloff::Exponential { density } => Some(density),
        _ => None,
    };
    a.color == b.color
        && a.directional_light_color == b.directional_light_color
        && density(a) == density(b)
}

/// The picture's colour, as a grader would set it. Neutral by default.
///
/// There is no contrast here, though Bevy has one. Bevy's is `0.5 + (colour - 0.5) * contrast`
/// on the scene's light before it is tone mapped: a contrast of 1.05 takes 0.025 off every
/// value, and whatever is darker than that is black. In a scene lit by lamps that is most of
/// the picture (the Gallery, 12 December 2026: its mean went from 82 to 34). CHALLENGES.md,
/// B54.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
#[reflect(Default, Clone, PartialEq)]
pub struct Grade {
    /// Warmer (above 0) or cooler. It moves the white point's chromaticity, and a little is
    /// a lot: 0.02 is a warm picture, 0.15 a red one.
    pub temperature: f32,
    /// Towards magenta (above 0) or green, on the same scale.
    pub tint: f32,
    /// How much colour there is: 0 is grey, 1 as it is.
    pub saturation: f32,
    /// Contrast as Unreal's colour grading has it: about middle grey, on a log scale, so the
    /// darks go darker without anything going black: `(x / 0.18)^contrast * 0.18`. 1 is none;
    /// the converted Unreal levels use 1.1 to 1.35. Not Bevy's own contrast (see above).
    pub contrast: f32,
    /// Unreal's colour gamma, after the contrast: `x^(1 / gamma)`. 1 is none; under 1
    /// darkens the middle tones.
    pub gamma: f32,
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            temperature: 0.0,
            tint: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            gamma: 1.0,
        }
    }
}

impl Grade {
    /// Bevy's section gamma and gain that make [`Grade::contrast`] and [`Grade::gamma`]:
    /// Bevy grades `(x * gain)^(1 / gamma)`, and Unreal's
    /// `((x / 0.18)^c * 0.18)^(1 / g)` is that with gamma `g / c` and gain `0.18^((1 - c) / c)`.
    pub fn bevy_gamma_and_gain(&self) -> (f32, f32) {
        let contrast = self.contrast.max(0.01);
        let gamma = self.gamma.max(0.01);
        (gamma / contrast, 0.18_f32.powf((1.0 - contrast) / contrast))
    }
}

/// How much of the light that meets the air is sent on, and how much is lost, for each unit of
/// [`Air::density`]. Haze, mist and dust send on nearly all of it, which is why a shaft of sun
/// in a room is bright. Bevy's own default loses as much as it sends on (0.3 and 0.3): indoors,
/// where most of the air is in shadow, that is a murk that darkens the room and shows no shaft
/// (the Classroom, 12 December 2026).
pub(crate) const AIR_SCATTERS: f32 = 1.0;
pub(crate) const AIR_ABSORBS: f32 = 0.05;

/// The fog volume this module keeps around a camera with [`Air`].
#[derive(Component)]
struct AirAround(Entity);

/// A light this module gave [`VolumetricLight`] to, for a camera's shafts.
#[derive(Component)]
struct ShaftsForAir;

pub(crate) struct CameraEffectsPlugin;

impl Plugin for CameraEffectsPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<CameraEffects>().add_systems(
            PostUpdate,
            (apply_camera_effects, drop_camera_effects, keep_air, keep_haze).chain(),
        );
    }
}

/// Bevy's components on a camera, as its [`CameraEffects`] says.
fn apply_camera_effects(
    mut commands: Commands,
    mut cameras: Query<(Entity, &CameraEffects, Option<&mut ColorGrading>), Changed<CameraEffects>>,
) {
    for (entity, effects, grading) in &mut cameras {
        let mut camera = commands.entity(entity);
        match effects.depth_of_field {
            Some(focus) => {
                camera.insert(DepthOfField {
                    mode: if focus.bokeh {
                        DepthOfFieldMode::Bokeh
                    } else {
                        DepthOfFieldMode::Gaussian
                    },
                    focal_distance: focus.distance.max(0.01),
                    aperture_f_stops: focus.f_stops.max(0.001),
                    ..default()
                });
            }
            None => {
                camera.remove::<DepthOfField>();
            }
        }
        match effects.motion_blur {
            Some(shutter) if shutter.samples > 0 && shutter.angle > 0.0 => {
                camera.insert(MotionBlur {
                    shutter_angle: shutter.angle,
                    samples: shutter.samples,
                });
            }
            _ => {
                camera.remove::<MotionBlur>();
            }
        }
        match effects.air {
            Some(air) => {
                camera.insert(VolumetricFog {
                    ambient_intensity: air.ambient,
                    step_count: air.steps.clamp(8, 256),
                    ..default()
                });
            }
            None => {
                camera.remove::<VolumetricFog>();
            }
        }
        if effects.vignette > 0.0 {
            camera.insert(Vignette {
                intensity: effects.vignette.min(1.0),
                ..default()
            });
        } else {
            camera.remove::<Vignette>();
        }
        if effects.chromatic_aberration > 0.0 {
            camera.insert(ChromaticAberration {
                intensity: effects.chromatic_aberration,
                ..default()
            });
        } else {
            camera.remove::<ChromaticAberration>();
        }
        let grade = |grading: &mut ColorGrading| {
            grading.global.temperature = effects.grade.temperature;
            grading.global.tint = effects.grade.tint;
            grading.global.post_saturation = effects.grade.saturation;
            // The same in the shadows, the middle and the highlights: a curve over all of it.
            let (gamma, gain) = effects.grade.bevy_gamma_and_gain();
            for section in [&mut grading.shadows, &mut grading.midtones, &mut grading.highlights] {
                section.gamma = gamma;
                section.gain = gain;
            }
        };
        match grading {
            Some(mut grading) => grade(&mut grading),
            None => {
                let mut grading = ColorGrading::default();
                grade(&mut grading);
                camera.insert(grading);
            }
        }
    }
}

/// A camera whose [`CameraEffects`] is taken away has none.
fn drop_camera_effects(
    mut commands: Commands,
    mut dropped: RemovedComponents<CameraEffects>,
    mut gradings: Query<&mut ColorGrading>,
) {
    for entity in dropped.read() {
        let Ok(mut camera) = commands.get_entity(entity) else {
            continue;
        };
        camera.remove::<(
            DepthOfField,
            MotionBlur,
            VolumetricFog,
            Vignette,
            ChromaticAberration,
        )>();
        if let Ok(mut grading) = gradings.get_mut(entity) {
            let neutral = ColorGrading::default();
            grading.global.temperature = neutral.global.temperature;
            grading.global.tint = neutral.global.tint;
            grading.global.post_saturation = neutral.global.post_saturation;
            grading.shadows = neutral.shadows;
            grading.midtones = neutral.midtones;
            grading.highlights = neutral.highlights;
        }
    }
}

/// The fog itself: a volume around each camera that has [`Air`], and the lights that shine
/// through it.
#[allow(clippy::type_complexity)]
fn keep_air(
    mut commands: Commands,
    cameras: Query<(Entity, &CameraEffects, &GlobalTransform)>,
    mut volumes: Query<(Entity, &AirAround, &mut FogVolume, &mut Transform)>,
    lights: Query<(
        Entity,
        &DirectionalLight,
        Has<VolumetricLight>,
        Has<ShaftsForAir>,
    )>,
) {
    let air_of = |camera: Entity| {
        cameras
            .get(camera)
            .ok()
            .and_then(|(_, effects, at)| Some((effects.air.filter(|air| air.density > 0.0)?, at)))
    };
    let mut kept = Vec::new();
    for (volume, around, mut fog, mut transform) in &mut volumes {
        let Some((air, at)) = air_of(around.0) else {
            commands.entity(volume).despawn();
            continue;
        };
        kept.push(around.0);
        if fog.density_factor != air.density {
            fog.density_factor = air.density;
        }
        if fog.fog_color != air.color {
            fog.fog_color = air.color;
        }
        // Around the view to the metre: fog has no detail to slide, and a volume that moves
        // with every step of the view is a transform changed every frame.
        let centre = at.translation().round();
        let size = Vec3::splat(air.reach.max(1.0) * 2.0);
        if transform.translation != centre || transform.scale != size {
            transform.translation = centre;
            transform.scale = size;
        }
    }
    let mut shafts = false;
    for (camera, effects, at) in &cameras {
        // Air of no density is still air: the scene's own fog volumes are seen through it,
        // with the sun's shafts in them.
        shafts |= effects.air.is_some_and(|air| air.shafts);
        let Some(air) = effects.air.filter(|air| air.density > 0.0) else {
            continue;
        };
        if !kept.contains(&camera) {
            commands.spawn((
                AirAround(camera),
                FogVolume {
                    density_factor: air.density,
                    fog_color: air.color,
                    scattering: AIR_SCATTERS,
                    absorption: AIR_ABSORBS,
                    ..default()
                },
                Transform::from_translation(at.translation().round())
                    .with_scale(Vec3::splat(air.reach.max(1.0) * 2.0)),
            ));
        }
    }
    for (light, sun, volumetric, ours) in &lights {
        let wanted = shafts && sun.shadow_maps_enabled;
        if wanted && !volumetric {
            commands
                .entity(light)
                .insert((VolumetricLight, ShaftsForAir));
        } else if !wanted && ours {
            commands
                .entity(light)
                .remove::<(VolumetricLight, ShaftsForAir)>();
        }
    }
}

/// The distance fog of each camera with [`Haze`], at the camera's height and exposure, every
/// frame; taken off again (only where this module put it) when the haze goes.
#[allow(clippy::type_complexity)]
fn keep_haze(
    mut commands: Commands,
    mut cameras: Query<
        (
            Entity,
            Option<&CameraEffects>,
            &GlobalTransform,
            Option<&Exposure>,
            Option<&HazeLight>,
            Option<&mut HazeFog>,
            Option<&mut DistanceFog>,
            Has<HazeElsewhere>,
            Has<HazeOwnsFog>,
        ),
        Or<(With<CameraEffects>, With<HazeFog>, With<HazeOwnsFog>)>,
    >,
) {
    for (camera, effects, at, exposure, light, kept, fog, elsewhere, owned) in &mut cameras {
        let Some(haze) = effects.and_then(|effects| effects.haze) else {
            if kept.is_some() {
                commands.entity(camera).remove::<HazeFog>();
            }
            if owned {
                commands.entity(camera).remove::<(DistanceFog, HazeOwnsFog)>();
            }
            continue;
        };
        let wanted = haze.fog(
            at.translation().y,
            exposure.copied().unwrap_or_default().exposure(),
            light.map_or(1.0, |light| light.0),
        );
        match kept {
            Some(mut kept) => {
                if !same_fog(&kept.0, &wanted) {
                    kept.0 = wanted.clone();
                }
            }
            None => {
                commands.entity(camera).insert(HazeFog(wanted.clone()));
            }
        }
        if elsewhere {
            if owned {
                commands.entity(camera).remove::<HazeOwnsFog>();
            }
            continue;
        }
        match fog {
            Some(mut fog) => {
                if !same_fog(&fog, &wanted) {
                    *fog = wanted;
                }
                if !owned {
                    commands.entity(camera).insert(HazeOwnsFog);
                }
            }
            None => {
                commands.entity(camera).insert((wanted, HazeOwnsFog));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn haze_is_distance_fog_at_the_view_s_height_exposed_and_lit_by_day() {
        let mut app = app();
        let haze = Haze {
            density: 0.001,
            height: -8.0,
            falloff: 0.0139,
            second: None,
            color: Color::linear_rgb(0.24, 0.33, 0.45),
            brightness: 5556.0,
        };
        let camera = app
            .world_mut()
            .spawn((
                CameraEffects {
                    haze: Some(haze),
                    ..default()
                },
                Transform::from_xyz(0.0, 2.0, 0.0),
                GlobalTransform::from_translation(Vec3::new(0.0, 2.0, 0.0)),
                Exposure { ev100: 11.29 },
            ))
            .id();
        app.update();
        let fog = app.world().get::<DistanceFog>(camera).expect("the haze's fog");
        let FogFalloff::Exponential { density } = fog.falloff else {
            panic!("exponential fog");
        };
        // The thickness at the camera's height, 10 metres over the haze's own.
        assert!((density - 0.001 * (-0.139_f32).exp()).abs() < 1e-7);
        // Its light as the sensor gets it: 5556 nits of 0.33 at EV100 11.29 is about 0.61.
        let green = fog.color.to_linear().green;
        assert!((green - 0.33 * 5556.0 * Exposure { ev100: 11.29 }.exposure()).abs() < 1e-4);
        assert!((green - 0.61).abs() < 0.01, "{green}");
        // Higher up it thins; at night it gives no light.
        app.world_mut()
            .entity_mut(camera)
            .insert((
                GlobalTransform::from_translation(Vec3::new(0.0, 100.0, 0.0)),
                HazeLight(0.0),
            ));
        app.update();
        let fog = app.world().get::<DistanceFog>(camera).unwrap();
        let FogFalloff::Exponential { density: high } = fog.falloff else {
            panic!("exponential fog");
        };
        assert!(high < density * 0.3);
        assert_eq!(fog.color.to_linear().green, 0.0);

        // A camera whose fog is someone else's keeps the haze in `HazeFog` only.
        app.world_mut().entity_mut(camera).insert(HazeElsewhere);
        app.world_mut().entity_mut(camera).remove::<DistanceFog>();
        app.update();
        assert!(app.world().get::<DistanceFog>(camera).is_none());
        assert!(app.world().get::<HazeFog>(camera).is_some());

        // No haze: no fog of the haze's, and a fog that is someone else's stays.
        app.world_mut().entity_mut(camera).remove::<HazeElsewhere>();
        app.update();
        assert!(app.world().get::<DistanceFog>(camera).is_some());
        app.world_mut().get_mut::<CameraEffects>(camera).unwrap().haze = None;
        app.update();
        assert!(app.world().get::<DistanceFog>(camera).is_none());
        assert!(app.world().get::<HazeFog>(camera).is_none());
        app.world_mut().entity_mut(camera).insert(DistanceFog::default());
        app.update();
        assert!(app.world().get::<DistanceFog>(camera).is_some());
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(CameraEffectsPlugin);
        app
    }

    #[test]
    fn a_camera_has_what_its_effects_say_and_no_more() {
        let mut app = app();
        let camera = app
            .world_mut()
            .spawn((
                GlobalTransform::default(),
                CameraEffects {
                    depth_of_field: Some(Focus::at(4.0)),
                    motion_blur: Some(Shutter::default()),
                    vignette: 0.3,
                    ..default()
                },
            ))
            .id();
        app.update();
        let world = app.world();
        assert_eq!(
            world.get::<DepthOfField>(camera).unwrap().focal_distance,
            4.0
        );
        assert_eq!(world.get::<MotionBlur>(camera).unwrap().samples, 2);
        assert_eq!(world.get::<Vignette>(camera).unwrap().intensity, 0.3);
        assert!(world.get::<ChromaticAberration>(camera).is_none());
        assert!(world.get::<VolumetricFog>(camera).is_none());

        // One is taken back, another is added.
        let mut effects = app.world_mut().get_mut::<CameraEffects>(camera).unwrap();
        effects.depth_of_field = None;
        effects.chromatic_aberration = 0.02;
        app.update();
        let world = app.world();
        assert!(world.get::<DepthOfField>(camera).is_none());
        assert!(world.get::<ChromaticAberration>(camera).is_some());
        assert!(world.get::<MotionBlur>(camera).is_some());

        // Without the component there are none.
        app.world_mut().entity_mut(camera).remove::<CameraEffects>();
        app.update();
        let world = app.world();
        assert!(world.get::<MotionBlur>(camera).is_none());
        assert!(world.get::<Vignette>(camera).is_none());
        assert!(world.get::<ChromaticAberration>(camera).is_none());
    }

    #[test]
    fn the_grade_is_the_cameras_and_goes_back_to_neutral() {
        let mut app = app();
        let camera = app
            .world_mut()
            .spawn((
                GlobalTransform::default(),
                CameraEffects {
                    grade: Grade {
                        temperature: 0.2,
                        saturation: 0.8,
                        ..default()
                    },
                    ..default()
                },
            ))
            .id();
        app.update();
        let grading = app.world().get::<ColorGrading>(camera).unwrap();
        assert_eq!(grading.global.temperature, 0.2);
        assert_eq!(grading.global.post_saturation, 0.8);
        // No contrast asked: Bevy's sections stay neutral.
        assert_eq!(grading.midtones.gamma, 1.0);
        assert!((grading.midtones.gain - 1.0).abs() < 1e-6);
        app.world_mut().entity_mut(camera).remove::<CameraEffects>();
        app.update();
        let grading = app.world().get::<ColorGrading>(camera).unwrap();
        assert_eq!(grading.global.temperature, 0.0);
        assert_eq!(grading.global.post_saturation, 1.0);
    }

    #[test]
    fn unreal_contrast_keeps_middle_grey_and_never_goes_black() {
        let grade = Grade {
            contrast: 1.3,
            gamma: 0.95,
            ..Grade::default()
        };
        let (gamma, gain) = grade.bevy_gamma_and_gain();
        let bevy = |x: f32| (x * gain).powf(1.0 / gamma);
        let unreal = |x: f32| ((x / 0.18).powf(1.3) * 0.18).powf(1.0 / 0.95);
        for x in [0.001_f32, 0.01, 0.05, 0.18, 0.5, 1.0, 4.0, 40.0] {
            assert!((bevy(x) - unreal(x)).abs() <= 1e-4 * unreal(x).max(1.0), "{x}");
            assert!(bevy(x) > 0.0);
        }
        // Without gamma, middle grey stays where it is.
        let (gamma, gain) = Grade {
            contrast: 1.3,
            ..Grade::default()
        }
        .bevy_gamma_and_gain();
        assert!(((0.18 * gain).powf(1.0 / gamma) - 0.18).abs() < 1e-5);
    }

    #[test]
    fn air_is_a_volume_round_the_view_and_shafts_from_the_sun() {
        let mut app = app();
        let sun = app
            .world_mut()
            .spawn(DirectionalLight {
                shadow_maps_enabled: true,
                ..default()
            })
            .id();
        let lamp = app
            .world_mut()
            .spawn(DirectionalLight {
                shadow_maps_enabled: false,
                ..default()
            })
            .id();
        let camera = app
            .world_mut()
            .spawn((
                GlobalTransform::from_xyz(10.4, 2.0, -3.6),
                CameraEffects {
                    air: Some(Air::default()),
                    ..default()
                },
            ))
            .id();
        app.update();
        app.update();
        let world = app.world_mut();
        assert!(world.get::<VolumetricFog>(camera).is_some());
        let mut volumes = world.query::<(&FogVolume, &Transform)>();
        let (fog, at) = volumes.single(world).unwrap();
        assert_eq!(fog.density_factor, 0.005);
        assert!(fog.scattering > fog.absorption * 10.0);
        assert_eq!(at.translation, Vec3::new(10.0, 2.0, -4.0));
        assert_eq!(at.scale, Vec3::splat(120.0));
        assert!(world.get::<VolumetricLight>(sun).is_some());
        // A light without shadows has nothing to make shafts of.
        assert!(world.get::<VolumetricLight>(lamp).is_none());

        // No air: no volume, and the sun is as it was.
        world.get_mut::<CameraEffects>(camera).unwrap().air = None;
        app.update();
        app.update();
        let world = app.world_mut();
        assert!(world.get::<VolumetricFog>(camera).is_none());
        assert_eq!(world.query::<&FogVolume>().iter(world).count(), 0);
        assert!(world.get::<VolumetricLight>(sun).is_none());
    }
}
