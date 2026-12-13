//! Rain.
//!
//! Five spheres around each [`WeatherCamera`](crate::WeatherCamera), from a
//! metre and a half out to twenty-four, with the streaks drawn on them by a
//! fragment shader (`rain.wesl`). They are ordinary transparent meshes, so
//! the scene's depth hides the rain behind a wall, and the nearer shells
//! stand for the nearer rain. The streaks are placed in the world, not on
//! the screen: turning the camera does not carry them round with it.
//!
//! Rain does not fall under a roof. A directional light pointing down,
//! leaning a little the way the rain does, [`RainCover`], gives next to no
//! light, but Bevy draws its
//! shadow map like any other, and that shadow map is exactly "where the sky
//! is not open": the rain shader reads it and draws no streak in the shade.
//! The same light carries lightning: a flash is this light, bright, for a
//! tenth of a second, so lightning does not reach under a roof either.
//!
//! What this is not: drops that land. There are no splashes, no ripples and
//! nothing runs down a wall.

use bevy::{
    asset::embedded_asset,
    camera::visibility::{NoFrustumCulling, RenderLayers},
    light::{CascadeShadowConfigBuilder, NotShadowCaster},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{Material, MaterialPipeline, MaterialPipelineKey, MaterialPlugin},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};

use crate::{Weather, WeatherCamera, WeatherSun, WeatherSystems, daylight_nits};

/// The shells' radii, in metres. The shader tells them apart by these.
const SHELLS: [f32; 5] = [1.5, 3.0, 6.0, 12.0, 24.0];
/// One more sphere, far out: the veil. Bevy's fog is on the scene's
/// surfaces and not on the sky, so a street in thick mist would stand under
/// a clear blue sky. The veil is the same fog over what is behind
/// everything: all of it along the horizon, less of it straight up, where
/// the way out of the mist is shorter.
const VEIL: f32 = 600.0;
/// How deep the layer of mist is taken to be, in metres.
const VEIL_DEPTH: f32 = 250.0;
/// How far from the camera the cover light's shadow map reaches: past the
/// last shell.
const COVER_REACH: f32 = 30.0;
/// How fast a drop falls, in a drizzle and in a downpour, metres per second.
const FALL_SLOW: f32 = 4.5;
const FALL_FAST: f32 = 9.5;
/// How much of the wind a falling drop takes up.
const WIND_TAKEN: f32 = 0.5;
/// How much of the rain's lean the cover light takes. Not all of it: in a
/// gale the rain leans thirty-odd degrees, and a light that leaned as far
/// put a whole street in the lee of the houses upwind, dry in a storm. Wind
/// in a street does not blow in one line; rain gets in everywhere but under
/// a roof, which is what this light is for.
const COVER_LEAN: f32 = 0.2;
/// What the cover light gives when there is no lightning: enough to be a
/// light, too little to see.
const COVER_LUX: f32 = 0.001;
/// A stroke of lightning, in lux on the ground.
const LIGHTNING_LUX: f32 = 30_000.0;
/// How much of what is behind a streak it hides, at the most.
const OPACITY: f32 = 0.34;

pub(crate) struct RainPlugin {
    pub layer: usize,
}

impl Plugin for RainPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "rain.wesl");
        app.add_plugins(MaterialPlugin::<RainMaterial>::default())
            .insert_resource(RainLayer(self.layer))
            .add_systems(Startup, setup)
            .add_systems(Update, (shells, update).chain().after(WeatherSystems));
    }
}

#[derive(Resource)]
struct RainLayer(usize);

/// The light that knows where the sky is open (see the module's text). Leave
/// it out of anything that counts or styles the scene's lights.
#[derive(Component, Clone, Copy, Debug)]
pub struct RainCover;

#[derive(Component)]
pub(crate) struct RainShell;

#[derive(Component)]
struct Veil;

#[derive(Resource)]
struct RainAssets {
    mesh: Handle<Mesh>,
    material: Handle<RainMaterial>,
}

#[derive(Clone, Copy, Default, Debug, ShaderType)]
struct RainUniform {
    /// rgb: what a streak sends to the eye, in nits. a: how much of what is
    /// behind it a streak hides.
    light: Vec4,
    /// xy: how far a drop drifts (world x and z) for each metre it falls.
    /// z: how fast it falls, m/s. w: how hard it rains, 0 to 1.
    fall: Vec4,
    /// xyz: the direction to the cover light. w: 1 while it is on.
    cover: Vec4,
    /// rgb: the mist's own light, in nits. a: how much of it there is in a
    /// metre (the fog's density).
    veil: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub(crate) struct RainMaterial {
    #[uniform(0)]
    uniform: RainUniform,
}

impl Material for RainMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_render_weather/rain.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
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
        // The camera is inside the shells.
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<RainMaterial>>,
) {
    commands.insert_resource(RainAssets {
        mesh: meshes.add(Sphere::new(1.0).mesh().ico(3).expect("a small icosphere")),
        material: materials.add(RainMaterial {
            uniform: RainUniform::default(),
        }),
    });
}

fn cover_light() -> impl Bundle {
    (
        RainCover,
        DirectionalLight {
            illuminance: COVER_LUX,
            color: Color::linear_rgb(0.75, 0.82, 1.0),
            shadow_maps_enabled: true,
            ..default()
        },
        CascadeShadowConfigBuilder {
            num_cascades: 1,
            minimum_distance: 0.1,
            maximum_distance: COVER_REACH,
            ..default()
        }
        .build(),
        Transform::default().looking_to(Vec3::NEG_Y, Vec3::X),
        Visibility::Hidden,
    )
}

/// Gives every weather camera its shells. They are the camera's children,
/// so they go when it does.
fn shells(
    mut commands: Commands,
    assets: Option<Res<RainAssets>>,
    layer: Res<RainLayer>,
    cameras: Query<Entity, With<WeatherCamera>>,
    shells: Query<&ChildOf, With<RainShell>>,
) {
    let Some(assets) = assets else {
        return;
    };
    for camera in &cameras {
        if shells.iter().any(|parent| parent.parent() == camera) {
            continue;
        }
        for radius in SHELLS {
            commands.spawn((
                RainShell,
                Mesh3d(assets.mesh.clone()),
                MeshMaterial3d(assets.material.clone()),
                Transform::from_scale(Vec3::splat(radius)),
                Visibility::Hidden,
                RenderLayers::layer(layer.0),
                NotShadowCaster,
                NoFrustumCulling,
                ChildOf(camera),
            ));
        }
        commands.spawn((
            RainShell,
            Veil,
            Mesh3d(assets.mesh.clone()),
            MeshMaterial3d(assets.material.clone()),
            Transform::from_scale(Vec3::splat(VEIL)),
            Visibility::Hidden,
            RenderLayers::layer(layer.0),
            NotShadowCaster,
            NoFrustumCulling,
            ChildOf(camera),
        ));
    }
}

#[allow(clippy::type_complexity)]
fn update(
    weather: Res<Weather>,
    assets: Option<Res<RainAssets>>,
    mut materials: ResMut<Assets<RainMaterial>>,
    lights: Query<(&DirectionalLight, &GlobalTransform, Option<&WeatherSun>), Without<RainCover>>,
    mut cover: Query<
        (&mut DirectionalLight, &mut Transform, &mut Visibility),
        (With<RainCover>, Without<RainShell>),
    >,
    mut shells: Query<(&mut Visibility, Has<Veil>), (With<RainShell>, Without<RainCover>)>,
    mut commands: Commands,
) {
    let Some(assets) = assets else {
        return;
    };
    let conditions = weather.conditions();
    let raining = conditions.rain > 0.0;
    let misty = conditions.visibility < crate::CLEAR_AIR;
    for (mut visibility, veil) in &mut shells {
        let wanted = if (veil && misty) || (!veil && raining) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
    }

    let speed = FALL_SLOW + (FALL_FAST - FALL_SLOW) * conditions.rain;
    let lean = weather.wind() * WIND_TAKEN / speed;
    let covering = Vec3::new(lean.x * COVER_LEAN, -1.0, lean.y * COVER_LEAN).normalize();

    // The cover light is there while there is rain to keep out, or lightning
    // to throw a shadow.
    let covered = raining || conditions.lightning > 0.0;
    // Made when first needed, and again if the application has swept the
    // scene's lights away (a level change that despawns every light).
    if covered && cover.is_empty() {
        commands.spawn(cover_light());
    }
    if let Ok((mut light, mut transform, mut visibility)) = cover.single_mut() {
        let wanted = if covered {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
        if covered {
            let illuminance = COVER_LUX + LIGHTNING_LUX * weather.flash();
            if light.illuminance != illuminance {
                light.illuminance = illuminance;
            }
            let wanted = Transform::default().looking_to(covering, Vec3::X);
            if transform.rotation.angle_between(wanted.rotation) > 1e-4 {
                *transform = wanted;
            }
        }
    }

    if !raining && !misty {
        return;
    }
    // A stroke of lightning lights the air and every drop in it.
    let air = daylight_nits(&weather, &lights)
        + Vec3::new(0.75, 0.82, 1.0) * LIGHTNING_LUX * weather.flash() / core::f32::consts::PI
            * 0.2;
    let density = if misty {
        crate::fog_density(conditions.visibility)
    } else {
        0.0
    };
    let uniform = RainUniform {
        // A streak is the sky seen through a drop: brighter than the air
        // around it.
        light: (air * 2.0).extend(OPACITY),
        fall: Vec4::new(lean.x, lean.y, speed, conditions.rain),
        cover: (-covering).extend(if raining { 1.0 } else { 0.0 }),
        veil: air.extend(density * VEIL_DEPTH),
    };
    if let Some(mut material) = materials.get_mut(&assets.material) {
        material.uniform = uniform;
    }
}
