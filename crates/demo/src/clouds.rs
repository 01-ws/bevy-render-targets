//! Volumetric clouds over the scene.
//!
//! One dome around the camera, drawn in the transparent pass with a fragment
//! shader that marches a cloud layer (`clouds.wesl`). It blends over Bevy's
//! atmosphere, so the sky, the sun disc and the moon stay Bevy's; only the
//! sky pixels are shaded, because everything else is in front of the dome.
//!
//! The clouds are lit by the scene's sun and moon, reddened and dimmed here by
//! the air between the light and the cloud layer, so they follow the day
//! cycle and the day/night swap without any state of their own.
//!
//! The clouds are part of the sky only. They do not change the scene's light
//! unless cloud shade is switched on ([`Clouds::shade`], off by default): the
//! drifting layer would make every lighting and AO comparison depend on where
//! the clouds happen to be. With it on, a cloud in front of the sun shades
//! the street: [`CloudShade`] is what the layer lets through toward the scene,
//! worked out here from the same noise the shader marches. The scene is 150 m
//! across and a cloud is kilometres, so it is one number for the whole scene,
//! not a shadow that crosses it. The dome is drawn on [`CLOUD_LAYER`], which
//! the street probe's capture camera sees only while cloud shade is on.

use bevy::{
    anti_alias::taa::TemporalAntiAliasing,
    asset::{RenderAssetUsages, embedded_asset},
    camera::visibility::{NoFrustumCulling, RenderLayers},
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    light::NotShadowCaster,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Extent3d, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
        TextureDimension, TextureFormat,
    },
    shader::ShaderRef,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use bevy_render_targets::{RenderFeatures, UpscalerTechnique};

use crate::{MoonLight, ScaleProfile, SceneDetail, SunLight, env_parse};

/// Cloud settings, changed from the menus.
#[derive(Resource, Clone, Debug)]
pub(crate) struct Clouds {
    pub enabled: bool,
    /// How much of the sky is covered, 0 to 1.
    pub cover: f32,
    /// View steps; `None` follows the scene profile.
    pub steps: Option<u32>,
    /// A cloud in front of the sun dims the scene's light, and the street
    /// probe's cubemap has the clouds in it. Off by default
    /// (`BRT_CLOUD_SHADE=1` starts with it on): the clouds drift, so with
    /// it on no two runs are lit the same.
    pub shade: bool,
    /// How far the wind has carried the clouds, in km.
    drift: Vec3,
    /// Slow change of the cloud field, in noise tiles.
    evolution: f32,
    /// The wind stops: the clouds hold still where [`Clouds::freeze`] put
    /// them (determinism mode, see `capture.rs`).
    frozen: bool,
}

pub(crate) const DEFAULT_COVER: f32 = 0.45;

impl Default for Clouds {
    fn default() -> Self {
        Self {
            enabled: env_parse::<u32>("BRT_CLOUDS") != Some(0),
            cover: env_parse::<f32>("BRT_CLOUD_COVER")
                .unwrap_or(DEFAULT_COVER)
                .clamp(0.0, 1.0),
            steps: env_parse::<u32>("BRT_CLOUD_STEPS").map(|steps| steps.clamp(4, 96)),
            shade: env_parse::<u32>("BRT_CLOUD_SHADE").is_some_and(|on| on != 0),
            drift: Vec3::ZERO,
            evolution: 0.0,
            frozen: false,
        }
    }
}

impl Clouds {
    /// Stops the wind with the clouds where they are at the start, so that
    /// every run shows the same sky.
    pub(crate) fn freeze(&mut self) {
        self.drift = Vec3::ZERO;
        self.evolution = 0.0;
        self.frozen = true;
    }

    pub(crate) fn frozen(&self) -> bool {
        self.frozen
    }

    /// The clouds are drawn and shade the scene.
    pub(crate) fn shading(&self) -> bool {
        self.enabled && self.cover > 0.0 && self.shade
    }

    /// (view steps, light steps) at a cloud quality: [`SceneDetail::clouds_high`]
    /// is the full profile.
    pub(crate) fn steps_for(&self, profile: ScaleProfile) -> (u32, u32) {
        let (view, light) = profile.pick((28, 4), (16, 3));
        (self.steps.unwrap_or(view), light)
    }
}

/// Wind at the cloud layer, km per second (about 120 km/h: brisker than most
/// days, so a still view shows the sky moving), and how fast the field itself
/// changes. A day/night change speeds both up for its length
/// ([`crate::DayNight::cloud_speed`]).
const WIND: Vec3 = Vec3::new(0.028, 0.0, 0.018);
const EVOLUTION_PER_SECOND: f32 = 0.0008;
/// Extinction per km at full density.
const EXTINCTION: f32 = 45.0;
/// The dome sits behind the whole scene and in front of the far plane.
const DOME_RADIUS: f32 = 800.0;
/// The render layer of the dome. The player's view draws it; the street
/// probe's capture camera draws it only with [`Clouds::shade`] on, so the
/// cubemap that lights the street has no clouds in it otherwise.
pub(crate) const CLOUD_LAYER: usize = 6;

#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub(crate) struct CloudUniform {
    sun_direction: Vec4,
    sun_light: Vec4,
    moon_direction: Vec4,
    moon_light: Vec4,
    ambient_top: Vec4,
    ambient_bottom: Vec4,
    wind: Vec4,
    params: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub(crate) struct CloudMaterial {
    #[uniform(0)]
    uniform: CloudUniform,
    #[texture(1, dimension = "3d")]
    #[sampler(2)]
    noise: Handle<Image>,
}

impl Material for CloudMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://demo/clouds.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }

    /// Transparent meshes are drawn far to near; this puts the sky first.
    fn depth_bias(&self) -> f32 {
        -1.0e6
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // The camera is inside the dome.
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

#[derive(Component)]
struct CloudDome;

#[derive(Resource)]
struct NoiseTask(Task<Vec<u8>>);

/// The noise the shader samples, kept for [`CloudShade`].
#[derive(Resource)]
struct CloudField(Vec<u8>);

/// How much of the sun's light reaches the street through the clouds: 1 under
/// a clear sky, [`THROUGH_CLOUD`] under a thick cloud.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct CloudShade(pub f32);

impl Default for CloudShade {
    fn default() -> Self {
        Self(1.0)
    }
}

/// What a thick cloud lets through to the ground, scattered. It still counts
/// as sunlight here (the scene has no other light to give it to), so the
/// shadows under a cloud are fainter and not softer.
const THROUGH_CLOUD: f32 = 0.25;
/// The layer and its noise, in km, as in `clouds.wesl`.
const LAYER_BOTTOM: f32 = 1.5;
const LAYER_TOP: f32 = 3.7;
const SHAPE_TILE: f32 = 9.0;
const WEATHER_TILE: f32 = 61.0;

pub(crate) struct CloudsPlugin;

impl Plugin for CloudsPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "clouds.wesl");
        app.add_plugins(MaterialPlugin::<CloudMaterial>::default())
            .init_resource::<Clouds>()
            .init_resource::<CloudShade>()
            .add_systems(Startup, start_noise)
            .add_systems(
                Update,
                (spawn_dome, update_clouds, shade_ground)
                    .chain()
                    .after(crate::day_night_cycle),
            );
    }
}

fn start_noise(mut commands: Commands) {
    let task = AsyncComputeTaskPool::get().spawn(async { noise::generate() });
    commands.insert_resource(NoiseTask(task));
}

/// The dome's mesh and material, made once the noise is in.
#[derive(Resource)]
struct DomeAssets {
    mesh: Handle<Mesh>,
    material: Handle<CloudMaterial>,
}

/// Keeps a dome around the player's camera. The dome is the camera's child,
/// so it goes when the camera does (a scene change makes a new camera), and
/// the new camera gets one here.
fn spawn_dome(
    mut commands: Commands,
    task: Option<ResMut<NoiseTask>>,
    assets: Option<Res<DomeAssets>>,
    cameras: Query<Entity, crate::MainView>,
    domes: Query<(), With<CloudDome>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<CloudMaterial>>,
) {
    let Ok(camera) = cameras.single() else {
        return;
    };
    let (mesh, material) = if let Some(assets) = assets {
        if !domes.is_empty() {
            return;
        }
        (assets.mesh.clone(), assets.material.clone())
    } else {
        let Some(mut task) = task else {
            return;
        };
        let Some(data) = check_ready(&mut task.0) else {
            return;
        };
        commands.remove_resource::<NoiseTask>();
        commands.insert_resource(CloudField(data.clone()));

        let size = noise::SIZE as u32;
        let mut image = Image::new(
            Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: size,
            },
            TextureDimension::D3,
            data,
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            address_mode_w: ImageAddressMode::Repeat,
            ..ImageSamplerDescriptor::linear()
        });
        let assets = DomeAssets {
            mesh: meshes.add(Sphere::new(1.0).mesh().ico(2).expect("a small icosphere")),
            material: materials.add(CloudMaterial {
                uniform: CloudUniform::default(),
                noise: images.add(image),
            }),
        };
        let handles = (assets.mesh.clone(), assets.material.clone());
        commands.insert_resource(assets);
        handles
    };

    commands.spawn((
        CloudDome,
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::from_scale(Vec3::splat(DOME_RADIUS)),
        Visibility::Hidden,
        RenderLayers::layer(CLOUD_LAYER),
        NotShadowCaster,
        NoFrustumCulling,
        ChildOf(camera),
    ));
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn update_clouds(
    time: Res<Time>,
    day_night: Res<crate::DayNight>,
    interior: Option<Res<crate::Interior>>,
    own_clouds: Option<Res<crate::OwnClouds>>,
    mut clouds: ResMut<Clouds>,
    weather: Res<bevy_render_weather::Weather>,
    detail: Option<Res<SceneDetail>>,
    sun: Query<(&DirectionalLight, &Transform), (With<SunLight>, Without<MoonLight>)>,
    moon: Query<(&DirectionalLight, &Transform), (With<MoonLight>, Without<SunLight>)>,
    cameras: Query<(Has<TemporalAntiAliasing>, Option<&RenderFeatures>), crate::MainView>,
    mut domes: Query<(&MeshMaterial3d<CloudMaterial>, &mut Visibility), With<CloudDome>>,
    mut materials: ResMut<Assets<CloudMaterial>>,
) {
    let delta = time.delta_secs() * day_night.cloud_speed();
    let clouds = clouds.bypass_change_detection();
    if !clouds.frozen {
        clouds.drift += WIND * delta;
        clouds.evolution = (clouds.evolution + EVOLUTION_PER_SECOND * delta).fract();
    }

    let Ok((material, mut visibility)) = domes.single_mut() else {
        return;
    };
    let inside = interior.is_some_and(|interior| interior.0);
    // A sky that is a picture has the clouds it was taken with.
    let painted = own_clouds.is_some_and(|own| own.0);
    let wanted = if clouds.enabled && clouds.cover > 0.0 && !inside && !painted {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    visibility.set_if_neq(wanted);
    if wanted == Visibility::Hidden {
        return;
    }
    let Some(mut material) = materials.get_mut(&material.0) else {
        return;
    };

    // The sun's own colour is dimmed by the clouds for the ground; above the
    // clouds it is not.
    let light = |light: Option<(&DirectionalLight, &Transform)>, color: Option<Color>| {
        light.map_or((Vec3::Y, Vec3::ZERO), |(light, transform)| {
            let color = color.unwrap_or(light.color).to_linear();
            (
                transform.back().as_vec3(),
                Vec3::new(color.red, color.green, color.blue) * light.illuminance,
            )
        })
    };
    let (sun_direction, sun_lux) = light(sun.single().ok(), Some(crate::scenes::sun_color()));
    let (moon_direction, moon_lux) = light(moon.single().ok(), None);
    let lighting = CloudLighting::new(sun_direction, sun_lux, moon_direction, moon_lux);

    // Without a temporal resolve a ray offset that changes every frame would
    // show as shimmer, so it stays fixed.
    let temporal = cameras.single().is_ok_and(|(taa, features)| {
        taa || features.is_some_and(|features| {
            !matches!(
                features.upscaler,
                UpscalerTechnique::Off | UpscalerTechnique::Fsr1
            )
        })
    });
    let (steps, light_steps) =
        clouds.steps_for(detail.map_or(ScaleProfile::Full, |detail| detail.cloud_profile()));

    material.uniform = CloudUniform {
        sun_direction: sun_direction.extend(if temporal { 1.0 } else { 0.0 }),
        sun_light: with_flag(lighting.sun),
        moon_direction: moon_direction.extend(0.0),
        moon_light: with_flag(lighting.moon),
        ambient_top: lighting.ambient_top.extend(0.0),
        ambient_bottom: lighting.ambient_bottom.extend(0.0),
        wind: clouds.drift.extend(clouds.evolution),
        // The weather closes the sky over whatever a clear day has.
        params: Vec4::new(
            weather.cloud_cover(clouds.cover),
            EXTINCTION,
            steps as f32,
            light_steps as f32,
        ),
    };
}

/// Works out what the cloud layer lets through from the sun to the scene.
/// With cloud shade off it is all of it, whatever the sky shows.
fn shade_ground(
    clouds: Res<Clouds>,
    weather: Res<bevy_render_weather::Weather>,
    field: Option<Res<CloudField>>,
    sun: Query<&Transform, With<SunLight>>,
    mut shade: ResMut<CloudShade>,
) {
    let through = match (field, sun.single()) {
        (Some(field), Ok(sun)) if clouds.shading() => {
            sunlight_through(&field.0, &clouds, sun.back().as_vec3())
        }
        _ => 1.0,
    };
    // The weather's closed sky takes the sun whether or not the drifting
    // clouds are let shade the scene: it is the whole sky, and it holds still.
    let through = through * weather.sun_through();
    if (shade.0 - through).abs() > 1.0e-3 {
        shade.0 = through;
    }
}

/// How much of the sun's light gets through the layer to the scene, which is
/// at the origin of the cloud field. `to_sun` points at the sun.
fn sunlight_through(field: &[u8], clouds: &Clouds, to_sun: Vec3) -> f32 {
    const STEPS: usize = 12;
    // A sun under the horizon lights nothing; one just over it shines along
    // the layer for a hundred kilometres, which a flat layer cannot say much
    // about, so the clouds' share comes in over the first few degrees.
    let share = smoothstep(0.0, 0.12, to_sun.y);
    if share <= 0.0 {
        return 1.0;
    }
    let climb = to_sun.y.max(0.08);
    let step = (LAYER_TOP - LAYER_BOTTOM) / STEPS as f32;
    let mut depth = 0.0;
    for index in 0..STEPS {
        let height = (index as f32 + 0.5) / STEPS as f32;
        let altitude = LAYER_BOTTOM + height * (LAYER_TOP - LAYER_BOTTOM);
        let position = to_sun * (altitude / climb);
        depth += base_density(field, clouds, position, height) * step / climb;
    }
    let direct = (-depth * EXTINCTION).exp();
    let through = THROUGH_CLOUD + (1.0 - THROUGH_CLOUD) * direct;
    1.0 + (through - 1.0) * share
}

/// Cloud density (0..1) at a place, without the fine detail: `base_density`
/// of `clouds.wesl`.
fn base_density(field: &[u8], clouds: &Clouds, position: Vec3, height: f32) -> f32 {
    let p = position + clouds.drift;
    let weather = noise::lookup(
        field,
        Vec3::new(
            p.x / WEATHER_TILE,
            0.37 + clouds.evolution,
            p.z / WEATHER_TILE,
        ),
    );
    let cover = (clouds.cover + (weather.w - 0.5) * 1.5).clamp(0.0, 1.0);
    if cover <= 0.02 {
        return 0.0;
    }
    let top = 0.35 + 0.65 * (cover * 0.7 + weather.z * 0.5).clamp(0.0, 1.0);
    let profile = smoothstep(0.0, 0.08, height) * (1.0 - smoothstep(top * 0.55, top, height));
    if profile <= 1.0 - cover {
        return 0.0;
    }
    let shape = noise::lookup(field, p / SHAPE_TILE).x;
    ((shape * profile - (1.0 - cover)) / cover).clamp(0.0, 1.0) * cover
}

/// A light's colour, with 1 in `w` when it is worth marching toward.
fn with_flag(light: Vec3) -> Vec4 {
    light.extend(if light.max_element() > 1.0e-3 {
        1.0
    } else {
        0.0
    })
}

/// What lights the cloud layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CloudLighting {
    /// Sunlight and moonlight arriving at the layer, in lux per channel.
    pub sun: Vec3,
    pub moon: Vec3,
    /// Sky light on the top and the bottom of the layer, in nits.
    pub ambient_top: Vec3,
    pub ambient_bottom: Vec3,
}

/// Vertical optical depth of the air above the cloud layer (Rayleigh, a
/// little haze, ozone), from the coefficients of Bevy's Earth atmosphere.
const AIR_DEPTH: Vec3 = Vec3::new(0.049, 0.116, 0.211);
/// How far below the ground's horizon the layer still sees the sun, degrees.
const HORIZON_DIP: f32 = 1.6;
const SKY_TINT: Vec3 = Vec3::new(0.34, 0.56, 1.0);
const GROUND_TINT: Vec3 = Vec3::new(0.62, 0.66, 0.74);
/// Sky luminance per lux of sunlight with the sun high.
const SKY_PER_LUX: f32 = 0.045;

impl CloudLighting {
    pub(crate) fn new(
        sun_direction: Vec3,
        sun_lux: Vec3,
        moon_direction: Vec3,
        moon_lux: Vec3,
    ) -> Self {
        let sky =
            sky_luminance(sun_direction.y, sun_lux) + sky_luminance(moon_direction.y, moon_lux);
        Self {
            sun: whiten(sun_lux) * air_transmittance(sun_direction.y),
            moon: whiten(moon_lux) * air_transmittance(moon_direction.y),
            ambient_top: sky * SKY_TINT,
            ambient_bottom: sky * GROUND_TINT * 0.4,
        }
    }
}

/// The scene's lights are tinted for the facades (a warm sun, a blue moon);
/// clouds lit by the full tint look dirty, so they take half of it.
fn whiten(lux: Vec3) -> Vec3 {
    lux.lerp(Vec3::splat(lux.max_element()), 0.6)
}

/// How bright the sky is, in nits (before the tint), from one light.
fn sky_luminance(sin_elevation: f32, lux: Vec3) -> f32 {
    let up = smoothstep(-0.2, 0.25, sin_elevation);
    lux.max_element() * SKY_PER_LUX * up * up
}

/// What is left of a light at the cloud layer after the air, by the sine of
/// its elevation over the ground's horizon.
pub(crate) fn air_transmittance(sin_elevation: f32) -> Vec3 {
    let elevation = sin_elevation.clamp(-1.0, 1.0).asin().to_degrees() + HORIZON_DIP;
    // Kasten and Young's air mass; past the horizon the path only gets longer.
    let air_mass = if elevation >= 0.0 {
        1.0 / (elevation.to_radians().sin() + 0.50572 * (elevation + 6.07995).powf(-1.6364))
    } else {
        37.9 * (-0.35 * elevation).exp()
    };
    // Then the planet is in the way.
    let lit = smoothstep(-4.5, -1.5, elevation);
    (-AIR_DEPTH * air_mass).exp() * lit
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The tileable noise the shader samples.
///
/// - R: cloud shape (Perlin-Worley).
/// - G: fine detail that erodes the edges (Worley).
/// - B: how high the tops reach (Perlin).
/// - A: where the clouds are (Perlin).
mod noise {
    use bevy::math::{Vec3, Vec4};

    pub(super) const SIZE: usize = 64;

    fn hash(x: i32, y: i32, z: i32, seed: u32) -> u32 {
        let mut h = (x as u32).wrapping_mul(0x8da6_b343)
            ^ (y as u32).wrapping_mul(0xd816_3841)
            ^ (z as u32).wrapping_mul(0xcb1a_b31f)
            ^ seed.wrapping_mul(0x9e37_79b9);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2c1b_3c6d);
        h ^= h >> 12;
        h = h.wrapping_mul(0x297a_2d39);
        h ^ (h >> 15)
    }

    const GRADIENTS: [[f32; 3]; 12] = [
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
        [1.0, -1.0, 0.0],
        [-1.0, -1.0, 0.0],
        [1.0, 0.0, 1.0],
        [-1.0, 0.0, 1.0],
        [1.0, 0.0, -1.0],
        [-1.0, 0.0, -1.0],
        [0.0, 1.0, 1.0],
        [0.0, -1.0, 1.0],
        [0.0, 1.0, -1.0],
        [0.0, -1.0, -1.0],
    ];

    /// Gradient noise in about -1..1 that repeats every `period` cells.
    fn perlin(p: Vec3, period: i32, seed: u32) -> f32 {
        let cell = p.floor();
        let f = p - cell;
        let (x, y, z) = (cell.x as i32, cell.y as i32, cell.z as i32);
        let fade = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        let corner = |dx: i32, dy: i32, dz: i32| {
            let h = hash(
                (x + dx).rem_euclid(period),
                (y + dy).rem_euclid(period),
                (z + dz).rem_euclid(period),
                seed,
            );
            Vec3::from(GRADIENTS[(h % 12) as usize])
                .dot(f - Vec3::new(dx as f32, dy as f32, dz as f32))
        };
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let plane = |dz: i32| {
            lerp(
                lerp(corner(0, 0, dz), corner(1, 0, dz), fade.x),
                lerp(corner(0, 1, dz), corner(1, 1, dz), fade.x),
                fade.y,
            )
        };
        lerp(plane(0), plane(1), fade.z)
    }

    /// Cell noise, 1 at a feature point and 0 one cell away, that repeats
    /// every `period` cells.
    fn worley(p: Vec3, period: i32, seed: u32) -> f32 {
        let cell = p.floor();
        let (x, y, z) = (cell.x as i32, cell.y as i32, cell.z as i32);
        let mut nearest = f32::MAX;
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let h = hash(
                        (x + dx).rem_euclid(period),
                        (y + dy).rem_euclid(period),
                        (z + dz).rem_euclid(period),
                        seed,
                    );
                    let point = Vec3::new(
                        (x + dx) as f32 + (h & 0x3ff) as f32 / 1024.0,
                        (y + dy) as f32 + ((h >> 10) & 0x3ff) as f32 / 1024.0,
                        (z + dz) as f32 + ((h >> 20) & 0x3ff) as f32 / 1024.0,
                    );
                    nearest = nearest.min(point.distance_squared(p));
                }
            }
        }
        1.0 - nearest.sqrt().min(1.0)
    }

    fn perlin_fbm(p: Vec3, frequency: i32, seed: u32) -> f32 {
        let octave = |scale: i32| {
            perlin(
                p * (frequency * scale) as f32,
                frequency * scale,
                seed + scale as u32,
            )
        };
        (octave(1) + 0.5 * octave(2) + 0.25 * octave(4)) / 1.75
    }

    fn worley_fbm(p: Vec3, frequency: i32, seed: u32) -> f32 {
        let octave = |scale: i32| {
            worley(
                p * (frequency * scale) as f32,
                frequency * scale,
                seed + scale as u32,
            )
        };
        0.625 * octave(1) + 0.25 * octave(2) + 0.125 * octave(4)
    }

    fn texel(p: Vec3) -> [f32; 4] {
        // Schneider's Perlin-Worley: Perlin for the connected shapes, Worley
        // for the billows.
        let perlin = 0.5 + 0.8 * perlin_fbm(p, 4, 11);
        let billows = worley_fbm(p, 4, 23);
        let perlin_worley = billows + perlin.clamp(0.0, 1.0) * (1.0 - billows);
        let finer = worley_fbm(p, 8, 37);
        let shape = (perlin_worley + 1.0 - finer) / (2.0 - finer);
        [
            shape,
            worley_fbm(p, 6, 41),
            perlin_fbm(p, 2, 59),
            perlin_fbm(p, 3, 67),
        ]
    }

    /// `SIZE`^3 RGBA8 texels.
    pub(super) fn generate() -> Vec<u8> {
        let slice = SIZE * SIZE;
        let mut values = vec![[0.0_f32; 4]; slice * SIZE];
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 8));
        let slices_per_thread = SIZE.div_ceil(threads);
        std::thread::scope(|scope| {
            for (chunk_index, chunk) in values.chunks_mut(slice * slices_per_thread).enumerate() {
                scope.spawn(move || {
                    for (index, value) in chunk.iter_mut().enumerate() {
                        let index = index + chunk_index * slice * slices_per_thread;
                        let (x, y, z) = (index % SIZE, index / SIZE % SIZE, index / slice);
                        let p =
                            Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5) / SIZE as f32;
                        *value = texel(p);
                    }
                });
            }
        });

        // Spread every channel over the whole range, so that "half cover"
        // means about half, whatever the noise's own distribution.
        let mut data = vec![0_u8; values.len() * 4];
        let mut sorted = vec![0.0_f32; values.len()];
        for channel in 0..4 {
            for (slot, value) in sorted.iter_mut().zip(&values) {
                *slot = value[channel];
            }
            sorted.sort_unstable_by(f32::total_cmp);
            let low = sorted[sorted.len() / 100];
            let high = sorted[sorted.len() - 1 - sorted.len() / 100];
            let scale = 1.0 / (high - low).max(1.0e-6);
            for (texel, value) in data.as_chunks_mut::<4>().0.iter_mut().zip(&values) {
                texel[channel] =
                    (((value[channel] - low) * scale).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
        data
    }

    /// The noise at `p` (in tiles), as a repeating, linear sampler reads it.
    pub(super) fn lookup(data: &[u8], p: Vec3) -> Vec4 {
        let p = p * SIZE as f32 - 0.5;
        let base = p.floor();
        let part = p - base;
        let at = |dx: i64, dy: i64, dz: i64| {
            let wrap =
                |value: f32, step: i64| (value as i64 + step).rem_euclid(SIZE as i64) as usize;
            let texel = sample(data, wrap(base.x, dx), wrap(base.y, dy), wrap(base.z, dz));
            Vec4::new(
                texel[0] as f32,
                texel[1] as f32,
                texel[2] as f32,
                texel[3] as f32,
            ) / 255.0
        };
        let along_x = |dy, dz| at(0, dy, dz).lerp(at(1, dy, dz), part.x);
        let along_y = |dz| along_x(0, dz).lerp(along_x(1, dz), part.y);
        along_y(0).lerp(along_y(1), part.z)
    }

    pub(super) fn sample(data: &[u8], x: usize, y: usize, z: usize) -> [u8; 4] {
        let index = ((z % SIZE * SIZE + y % SIZE) * SIZE + x % SIZE) * 4;
        [
            data[index],
            data[index + 1],
            data[index + 2],
            data[index + 3],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elevation(degrees: f32) -> f32 {
        degrees.to_radians().sin()
    }

    #[test]
    fn the_air_reddens_and_dims_a_low_sun() {
        let high = air_transmittance(elevation(60.0));
        let low = air_transmittance(elevation(2.0));
        assert!(high.min_element() > 0.75, "{high}");
        assert!(low.x > 2.0 * low.y && low.y > 2.0 * low.z, "{low}");
        assert!(low.x < high.x);
    }

    #[test]
    fn the_layer_is_lit_a_little_after_sunset_and_not_at_night() {
        // The sun is under the ground's horizon but not under the layer's.
        assert!(air_transmittance(elevation(-0.5)).x > 0.05);
        assert_eq!(air_transmittance(elevation(-8.0)), Vec3::ZERO);
        // No jump on the way down.
        let mut previous = air_transmittance(elevation(10.0)).x;
        for step in 1..=400 {
            let now = air_transmittance(elevation(10.0 - step as f32 * 0.05)).x;
            assert!(now <= previous + 1.0e-6 && previous - now < 0.03);
            previous = now;
        }
    }

    #[test]
    fn moonlight_takes_over_without_a_gap() {
        // The demo's lights: the moon is opposite the sun and fades in
        // around the horizon.
        let at = |degrees: f32| {
            let sun = Vec3::new(degrees.to_radians().cos(), elevation(degrees), 0.0);
            let night = 1.0 - smoothstep(-0.16, 0.16, sun.y);
            CloudLighting::new(
                sun,
                Vec3::splat(100_000.0) * crate::sun_strength(sun.y),
                -sun,
                Vec3::splat(30.0 * night),
            )
        };
        let noon = at(60.0);
        assert!(noon.sun.x > 80_000.0 && noon.moon == Vec3::ZERO);
        let midnight = at(-60.0);
        assert!(midnight.sun == Vec3::ZERO && midnight.moon.x > 20.0);
        assert!(midnight.ambient_top.z > 0.0);
        // Something lights the clouds at every hour.
        for step in 0..=240 {
            let lighting = at(-60.0 + step as f32 * 0.5);
            let total = lighting.sun + lighting.moon + lighting.ambient_top;
            assert!(
                total.max_element() > 0.3,
                "dark at step {step}: {lighting:?}"
            );
        }
    }

    #[test]
    fn the_noise_tiles_and_uses_the_whole_range() {
        let data = noise::generate();
        assert_eq!(data.len(), noise::SIZE.pow(3) * 4);
        for channel in 0..4 {
            let values = data.iter().skip(channel).step_by(4);
            assert_eq!(values.clone().min(), Some(&0));
            assert_eq!(values.clone().max(), Some(&255));
            let mean = values.map(|&v| v as f32).sum::<f32>() / noise::SIZE.pow(3) as f32;
            assert!(
                (70.0..185.0).contains(&mean),
                "channel {channel} mean {mean}"
            );
        }
        // The last texel next to the first one is as close as any neighbours.
        let last = noise::SIZE - 1;
        let mut across = 0.0;
        let mut inside = 0.0;
        for a in 0..noise::SIZE {
            for b in 0..noise::SIZE {
                for channel in [0, 3] {
                    let edge = noise::sample(&data, last, a, b)[channel] as f32
                        - noise::sample(&data, 0, a, b)[channel] as f32;
                    let middle = noise::sample(&data, 31, a, b)[channel] as f32
                        - noise::sample(&data, 32, a, b)[channel] as f32;
                    across += edge.abs();
                    inside += middle.abs();
                }
            }
        }
        assert!(across < inside * 1.5, "seam {across} against {inside}");
    }

    #[test]
    fn a_cloud_in_front_of_the_sun_shades_the_street() {
        let field = noise::generate();
        let high = Vec3::new(0.3, 0.9, 0.2).normalize();
        let at = |cover: f32, drift: f32, to_sun: Vec3| {
            let clouds = Clouds {
                enabled: true,
                cover,
                steps: None,
                shade: true,
                drift: Vec3::new(drift, 0.0, 0.6 * drift),
                evolution: 0.0,
                frozen: false,
            };
            sunlight_through(&field, &clouds, to_sun)
        };
        // No clouds, no shade; a sun under the horizon is not shaded either.
        assert_eq!(at(0.0, 3.0, high), 1.0);
        assert_eq!(at(1.0, 3.0, Vec3::new(0.9, -0.1, 0.0)), 1.0);
        // An overcast sky is mostly as dark as under a thick cloud.
        let overcast: Vec<f32> = (0..200).map(|i| at(1.0, i as f32 * 0.25, high)).collect();
        let dark = overcast
            .iter()
            .filter(|&&through| through < THROUGH_CLOUD + 0.05)
            .count();
        println!("under a thick cloud in {dark} of 200 samples at full cover");
        assert!(dark > 150);
        // Half cover: the sun is out some of the time and behind a cloud
        // some of the time, and never darker than under a thick cloud.
        let passing: Vec<f32> = (0..200).map(|i| at(0.45, i as f32 * 0.25, high)).collect();
        assert!(passing.iter().any(|&through| through > 0.95));
        assert!(passing.iter().any(|&through| through < 0.5));
        assert!(
            passing
                .iter()
                .all(|&through| through >= THROUGH_CLOUD - 1.0e-4)
        );
        // And it changes smoothly as the clouds drift (0.25 km a step here).
        let sunny = passing.iter().filter(|&&through| through > 0.9).count();
        println!("sun out in {sunny} of 200 samples at 0.45 cover");
    }

    #[test]
    fn steps_follow_the_profile_unless_set() {
        let mut clouds = Clouds {
            enabled: true,
            cover: 0.5,
            steps: None,
            shade: false,
            drift: Vec3::ZERO,
            evolution: 0.0,
            frozen: false,
        };
        assert!(clouds.steps_for(ScaleProfile::Igpu).0 < clouds.steps_for(ScaleProfile::Full).0);
        clouds.steps = Some(40);
        assert_eq!(clouds.steps_for(ScaleProfile::Igpu).0, 40);
    }

    #[test]
    fn clouds_shade_the_scene_only_when_asked() {
        if std::env::var_os("BRT_CLOUD_SHADE").is_none() {
            assert!(!Clouds::default().shade);
        }
        let mut clouds = Clouds {
            enabled: true,
            cover: 1.0,
            steps: None,
            shade: false,
            drift: Vec3::ZERO,
            evolution: 0.0,
            frozen: false,
        };
        assert!(!clouds.shading());
        clouds.shade = true;
        assert!(clouds.shading());
        // No clouds drawn, no shade.
        clouds.enabled = false;
        assert!(!clouds.shading());
    }
}
