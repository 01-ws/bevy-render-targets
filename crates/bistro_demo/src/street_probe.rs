//! What the street's glass reflects.
//!
//! A window reflects the houses across the street. The sky's environment map
//! has no houses in it, so a pane showed the horizon instead, wherever the
//! reflection was strong enough to see. This takes a cubemap of the scene
//! from the square in front of the bistro and gives it to everything outside
//! the bistro as its surroundings (Bevy's reflection probes, with the cubemap
//! filtered at run time by `GeneratedEnvironmentMapLight`). A pane then shows
//! house fronts, the sky above the roofs and the paving, and a wall in the
//! shade gets the light the sunlit paving throws back.
//!
//! The cubemap is taken one face a frame by a second camera, which is off the
//! rest of the time: after the scene has loaded, and again when the light
//! changes (the sun moves, the lamps come on, the exposure changes). It has
//! no parallax correction: the probe is the whole outdoors, not a room, so a
//! reflection is right in direction and only roughly right in place.
//!
//! `BISTRO_STREET_PROBE=0` leaves it out.

use bevy::{
    asset::RenderAssetUsages,
    camera::{Exposure, Hdr, RenderTarget, visibility::RenderLayers},
    core_pipeline::{
        prepass::ViewPrepassTextures,
        tonemapping::{DebandDither, Tonemapping},
    },
    light::{GeneratedEnvironmentMapLight, NotShadowCaster, ParallaxCorrection},
    pbr::{
        AtmosphereSettings, MeshViewBindGroup, ViewLightEntities, ViewShadowBindings,
        ViewTransmissionTexture,
    },
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_asset::RenderAssets,
        render_resource::{
            BindGroupEntry, BindGroupLayout, BindGroupLayoutEntry, BindingResource, BindingType,
            CommandEncoderDescriptor, ComputePassDescriptor, ComputePipeline, Extent3d,
            PipelineLayoutDescriptor, RawComputePipelineDescriptor, ShaderModuleDescriptor,
            ShaderSource, ShaderStages, StorageTextureAccess, TextureDimension, TextureFormat,
            TextureSampleType, TextureUsages, TextureViewDescriptor, TextureViewDimension,
        },
        renderer::{RenderDevice, RenderQueue},
        sync_world::RenderEntity,
        texture::GpuImage,
        view::{ViewDepthStencilTexture, ViewTarget},
    },
};

use bevy_render_targets::{LightingTechnique, RenderFeatures};

use crate::{
    LampLevel, MainView, NIGHT_EV, SKY_SHARE, SunLight,
    clouds::{CLOUD_LAYER, CloudShade, Clouds},
    daylight, env_parse,
};

/// The camera that takes the cubemap. Not the player's: see [`MainView`].
#[derive(Component)]
pub(crate) struct CaptureCamera;

/// A box of the outdoors that the cubemap lights.
#[derive(Component)]
struct StreetProbe;

/// Hides the disc of the sun or of the moon from the capture camera.
///
/// The disc is the light of the sun itself, which the scene already has from
/// its directional light, and it is too bright for the picture's format: a
/// cubemap with the disc in it comes out of the filter as speckle.
#[derive(Component)]
struct DiscCover;

/// The layer only the capture camera draws: the disc covers are on it.
const COVER_LAYER: usize = 5;
/// How far from the camera a cover is, and how big: 1.2 degrees across the
/// middle, over a disc of half a degree.
const COVER_DISTANCE: f32 = 900.0;
const COVER_RADIUS: f32 = 19.0;

/// Has the filtered cubemap, which the probes share.
#[derive(Component)]
struct CubemapFilter;

/// How sharp the street's reflections are: the side of a face of the cubemap
/// against the height of the player's view, in percent. 100 (the default,
/// `BISTRO_REFLECTION_RES`, and the menu's slider) gives a face as many
/// pixels across as the view is high, to the nearest power of two (which the
/// cubemap filter needs): 2048 at 2160 lines, 1024 at 1080. It was a fixed 256
/// before 2026-12-07, which drew the street in glass as blocks.
#[derive(Resource, Clone, Copy, Debug)]
pub(crate) struct ReflectionResolution {
    pub percent: f32,
}

impl Default for ReflectionResolution {
    fn default() -> Self {
        Self {
            percent: env_parse::<f32>("BISTRO_REFLECTION_RES")
                .unwrap_or(100.0)
                .clamp(25.0, 100.0),
        }
    }
}

/// The smallest and largest side of a face. 2048 is 200 MB of cubemap with
/// its filtered copy; more would cost more than a 4K view can show.
const FACE_MIN: u32 = 128;
const FACE_MAX: u32 = 2048;
/// Seconds a new view size has to hold before the cubemap follows it.
const RESIZE_SETTLE: f32 = 1.0;

/// The side of a face for a view `height` pixels high at `percent`.
fn face_size(height: u32, percent: f32) -> u32 {
    let wanted = (height as f32 * percent / 100.0).max(1.0);
    (2.0_f32.powf(wanted.log2().round()) as u32).clamp(FACE_MIN, FACE_MAX)
}
/// Where the cubemap is taken from: the square in front of the bistro's
/// door, above the heads and the scooter.
const VIEWPOINT: Vec3 = Vec3::new(-9.0, 3.0, -3.0);
/// The camera runs this long on one face before the first cubemap, so the
/// pipelines of its view are compiled by then and no mesh is missing.
const WARM_UP: f32 = 3.0;
/// The sky light's strength at which the cubemap is used as it was taken.
/// The sky light is turned down to this because nothing shades it; the
/// cubemap has the houses in it, which do. The menu's slider moves both.
const SKY_LIGHT: f32 = 0.35;
/// What the cubemap counts for when the lamps are fully on.
const LAMP_LIT: f32 = 0.35;
/// Frames between two faces of a cubemap that is taken while the demo runs.
const FACE_GAP: u32 = 7;
// How long the filter runs after the last face is not a constant: the
// convolution is time-sliced one item a frame (bevy_pbr's `filter_frames`),
// so the length follows the face size. See `capture`.

/// Which way each face of a cubemap looks and where its top is, in the order
/// of the texture's layers. Bevy looks cubemaps up with Z turned round.
const FACES: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::Z),
    (Vec3::NEG_Y, Vec3::NEG_Z),
    (Vec3::NEG_Z, Vec3::Y),
    (Vec3::Z, Vec3::Y),
];

/// The picture one face is drawn into, and the cubemap it is copied to.
#[derive(Resource, Clone)]
struct CaptureImages {
    face: Handle<Image>,
    cube: Handle<Image>,
    /// The side of a face, in pixels.
    side: u32,
}

/// In the render world: the face the capture camera drew this frame.
#[derive(Resource, Default)]
struct FaceToCopy(Option<(Handle<Image>, Handle<Image>, u32)>);

/// What the cubemap was taken under.
#[derive(Clone, Copy, PartialEq)]
struct Light {
    /// The way the sun shines.
    sun: Vec3,
    lux: f32,
    /// How far the lamps are on: their glass and their light.
    lamps: f32,
    ev100: f32,
    /// What the clouds let through of the sun.
    shade: f32,
    /// The clouds are in the cubemap (cloud shade is on).
    clouds: bool,
}

/// How bright the street is under a sun at this altitude (the sine of its
/// elevation), against the street at night: what the day cycle's exposure
/// follows. Between two cubemaps the last one is dimmed or brightened by it,
/// so dusk has no steps.
fn brightness(altitude: f32) -> f32 {
    const DAY_EV: f32 = 13.5;
    ((DAY_EV - NIGHT_EV) * daylight(altitude)).exp2()
}

impl Light {
    /// Whether the scene looks different enough for a new cubemap. A high
    /// sun changes the street slowly; near the horizon its colour and the
    /// length of the shadows change fast. The exposure matters for what
    /// glows: a lamp's glass has a fixed brightness on screen.
    fn differs(self, other: Self) -> bool {
        let turn = if self.altitude() < LOW_SUN.to_radians().sin() {
            LOW_SUN_TURN
        } else {
            HIGH_SUN_TURN
        };
        // A sun well under the horizon lights nothing, wherever it is.
        let up = self.altitude().max(other.altitude()) > SUN_GONE;
        // The exposure the day cycle sets follows the sun and is expected;
        // one set by hand is not.
        let expected = (brightness(self.altitude()) / brightness(other.altitude())).log2();
        (up && self.sun.angle_between(other.sun) > turn.to_radians())
            || (up && (self.lux - other.lux).abs() > 0.25 * self.lux.max(other.lux).max(100.0))
            || (self.lamps - other.lamps).abs() > 0.25
            || (self.ev100 - other.ev100 - expected).abs() > 0.5
            || (up && (self.shade - other.shade).abs() > 0.4)
            || self.clouds != other.clouds
    }

    /// The sine of the sun's elevation. A directional light shines along its
    /// forward axis, which is what `sun` is.
    fn altitude(self) -> f32 {
        -self.sun.y
    }

    /// With the part of a cloud in it: a street in a cloud's shade keeps the
    /// sky's share of the daylight.
    fn brightness(self) -> f32 {
        brightness(self.altitude()) * (SKY_SHARE + (1.0 - SKY_SHARE) * self.shade)
    }
}

/// Below this elevation, in degrees, the sun counts as low.
const LOW_SUN: f32 = 15.0;
/// How far the sun turns, in degrees, before a new cubemap is taken.
const HIGH_SUN_TURN: f32 = 15.0;
const LOW_SUN_TURN: f32 = 4.0;
/// The sine of the elevation under which the sun lights nothing any more,
/// not the sky either: 17 degrees under the horizon, where the day cycle has
/// it at no strength.
const SUN_GONE: f32 = -0.3;
/// Seconds between two cubemaps at least, once the demo runs.
const REST: f32 = 2.0;

#[derive(Resource, Default)]
pub(crate) struct Capture {
    /// Seconds the scene has been complete.
    ready: f32,
    meshes: usize,
    /// The face drawn this frame.
    face: Option<u32>,
    /// Faces still to draw after it.
    queued: u32,
    /// Frames the filter still runs.
    filter: u32,
    /// Frames until the next face is drawn.
    wait: u32,
    /// Seconds since the last cubemap was begun.
    rest: f32,
    /// The sun as it is now.
    now: Option<Light>,
    /// Cubemaps taken so far.
    taken: u32,
    light: Option<Light>,
    /// The exposure the cubemap in the making is taken with.
    ev100: f32,
}

impl Capture {
    /// Start over, as at the start of the demo: the scene changed, and what
    /// the cubemap shows is gone. The street gets its reflections back once
    /// the first two cubemaps of the new scene are in.
    pub(crate) fn restart(&mut self) {
        *self = Self::default();
    }

    /// No cubemap is being taken or filtered, and the first two are in (the
    /// second has the first one's light in it): what the street reflects
    /// stays as it is until the light changes.
    pub(crate) fn settled(&self) -> bool {
        self.taken >= 2 && self.queued == 0 && self.face.is_none() && self.filter == 0
    }

    /// Settled, and no new cubemap is due: the light now (the exposure among
    /// it) is not different enough from the one the cubemap was taken under
    /// to take another. One that is due waits until [`REST`] seconds after
    /// the last one began.
    pub(crate) fn current(&self) -> bool {
        self.settled()
            && match (self.now, self.light) {
                (Some(now), Some(taken)) => !now.differs(taken),
                _ => true,
            }
    }

    /// How far the first two cubemaps are, for the loading screen.
    pub(crate) fn progress(&self) -> String {
        if self.settled() {
            format!("{} cubemaps taken", self.taken)
        } else if self.queued > 0 || self.face.is_some() {
            format!(
                "cubemap {} of 2: face {} of 6",
                (self.taken + 1).min(2),
                6 - self.queued
            )
        } else if self.filter > 0 {
            format!("cubemap {} of 2: filtering", self.taken.clamp(1, 2))
        } else if self.taken == 0 {
            "waiting for the scene to be complete".into()
        } else {
            format!("cubemap {} of 2", (self.taken + 1).min(2))
        }
    }
}

pub(crate) struct StreetProbePlugin;

/// Whether the street has its cubemap. Without the atmosphere or its sky
/// light there is nothing for it to stand in for.
pub(crate) fn enabled() -> bool {
    env_parse::<u32>("BISTRO_STREET_PROBE") != Some(0)
        && std::env::var_os("BISTRO_NO_ATMOSPHERE").is_none()
        && std::env::var_os("BISTRO_NO_IBL").is_none()
}

impl Plugin for StreetProbePlugin {
    fn build(&self, app: &mut App) {
        // The menu's slider reads it whether or not the street has a cubemap.
        app.init_resource::<ReflectionResolution>();
        if !enabled() {
            return;
        }
        app.init_resource::<Capture>()
            .add_systems(Startup, spawn)
            .add_systems(
                Update,
                (
                    follow_resolution,
                    capture_clouds,
                    capture,
                    cover_discs,
                    light_probes,
                )
                    .chain(),
            );
    }

    fn finish(&self, app: &mut App) {
        if !app.world().contains_resource::<Capture>() {
            return;
        }
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<FaceToCopy>()
            .add_systems(ExtractSchedule, (extract_face, release_idle_capture_view))
            .add_systems(
                Render,
                copy_face
                    .after(RenderSystems::Render)
                    .before(RenderSystems::Cleanup),
            );
    }
}

/// The face the capture camera draws into and the cubemap it is copied to,
/// `side` pixels across.
///
/// Both live on the GPU only and start uninitialised: the camera draws the
/// whole face, and `copy_face` writes every texel of each cube face before the
/// filter reads it. Made with `Image::new_fill`, they carried their zeroes on
/// the CPU and uploaded them through a staging buffer: about 230 MB of each
/// at a face of 2048, at the start and on every change of size.
fn capture_images(images: &mut Assets<Image>, side: u32) -> CaptureImages {
    let size = Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let mut face = Image::new_uninit(
        size,
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    face.texture_descriptor.usage =
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC | TextureUsages::TEXTURE_BINDING;
    let mut cube = Image::new_uninit(
        Extent3d {
            depth_or_array_layers: 6,
            ..size
        },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    // Written face by face by `copy_face`.
    cube.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
    cube.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    CaptureImages {
        face: images.add(face),
        cube: images.add(cube),
        side,
    }
}

fn spawn(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    resolution: Res<ReflectionResolution>,
) {
    // `follow_resolution` keeps it at the view's size from here on.
    let height = windows
        .single()
        .map_or(1080, |window| window.physical_height());
    let captured = capture_images(&mut images, face_size(height, resolution.percent));
    info!(
        "street probe: cubemap faces {} pixels ({}% of {height} lines)",
        captured.side, resolution.percent
    );

    commands.spawn((
        CaptureCamera,
        Camera3d::default(),
        Camera {
            // Before the player's view, which then has this frame's face.
            order: -10,
            is_active: false,
            ..default()
        },
        RenderTarget::from(captured.face.clone()),
        Hdr,
        Msaa::Off,
        // The light as it is: the picture is a light source, not a picture.
        Tonemapping::None,
        DebandDither::Disabled,
        Exposure::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            aspect_ratio: 1.0,
            near: 0.1,
            far: 1000.0,
            ..default()
        }),
        Transform::from_translation(VIEWPOINT).looking_to(FACES[0].0, FACES[0].1),
        AtmosphereSettings::default(),
        capture_layers(false),
    ));
    let cover = meshes.add(Sphere::new(COVER_RADIUS));
    let black = materials.add(StandardMaterial {
        base_color: Color::BLACK,
        unlit: true,
        ..default()
    });
    // One for the sun and one for the moon.
    for _ in 0..2 {
        commands.spawn((
            DiscCover,
            Mesh3d(cover.clone()),
            MeshMaterial3d(black.clone()),
            RenderLayers::layer(COVER_LAYER),
            NotShadowCaster,
            Transform::from_translation(VIEWPOINT + Vec3::Y * COVER_DISTANCE),
        ));
    }

    // The outdoors: everything on the street side of the bistro's two fronts
    // and of its door. Each is a box with one side on that wall (the same
    // frames as the dining room's probes, which end inside the walls; the
    // glass is between the two, on this side) and the others far away.
    const FAR: f32 = 160.0;
    const BOTTOM: f32 = -12.0;
    const TOP: f32 = 60.0;
    const EDGE: f32 = 0.1;
    // (yaw in degrees, from and to along the box's X, from and to along its Z)
    let boxes = [
        // The front with the lanterns: the street is at -X.
        (28.6_f32, -FAR, -3.8_f32, -FAR, FAR),
        // The front with the terrace: the street is at +Z.
        (23.5, -FAR, FAR, 0.78, FAR),
        // In front of the door, between its jambs.
        (-25.5, -FAR, -0.3, -3.6, 0.2),
    ];
    for (yaw, x0, x1, z0, z1) in boxes {
        let (sin, cos) = yaw.to_radians().sin_cos();
        let (x, z) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
        let size = Vec3::new(x1 - x0, TOP - BOTTOM, z1 - z0);
        commands.spawn((
            StreetProbe,
            LightProbe {
                falloff: Vec3::new(EDGE / size.x, EDGE / size.y, EDGE / size.z),
            },
            ParallaxCorrection::None,
            Transform {
                translation: Vec3::new(x * cos - z * sin, (BOTTOM + TOP) * 0.5, x * sin + z * cos),
                rotation: Quat::from_rotation_y(-yaw.to_radians()),
                scale: size,
            },
        ));
    }
    commands.spawn(CubemapFilter);
    commands.insert_resource(captured);
}

/// What the capture camera draws: the scene and the disc covers, and the
/// clouds only when they shade the scene.
fn capture_layers(clouds: bool) -> RenderLayers {
    if clouds {
        RenderLayers::from_layers(&[0, COVER_LAYER, CLOUD_LAYER])
    } else {
        RenderLayers::from_layers(&[0, COVER_LAYER])
    }
}

/// The cubemap lights the street. The clouds are in it only with cloud shade
/// on; otherwise they are sky the player sees and nothing else.
/// Keeps the cubemap's faces at [`ReflectionResolution`] of the player's view.
/// A new size takes a new cubemap, the way the first one is taken; the street
/// keeps its reflections until it is whole (`light_probes`), and the old
/// cubemap and its filtered maps are released then. A size is followed once
/// it has held for [`RESIZE_SETTLE`] seconds, so a window-mode switch that
/// passes through other sizes builds one new set, not one for each.
#[allow(clippy::too_many_arguments)]
fn follow_resolution(
    mut commands: Commands,
    time: Res<Time>,
    mut settling: Local<Option<(u32, f32)>>,
    setting: Res<ReflectionResolution>,
    views: Query<&Camera, MainView>,
    mut captured: ResMut<CaptureImages>,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<Capture>,
    mut cameras: Query<&mut RenderTarget, With<CaptureCamera>>,
    filters: Query<Entity, With<CubemapFilter>>,
) {
    let Some(height) = views
        .single()
        .ok()
        .and_then(|camera| camera.physical_target_size())
        .map(|size| size.y)
    else {
        return;
    };
    let side = face_size(height, setting.percent);
    if side == captured.side {
        *settling = None;
        return;
    }
    let held = match *settling {
        Some((wanted, held)) if wanted == side => held + time.delta_secs(),
        _ => 0.0,
    };
    *settling = Some((side, held));
    // Not while a cubemap is being taken: its faces go to the images it began with.
    if held < RESIZE_SETTLE || state.queued > 0 || state.filter > 0 {
        return;
    }
    *settling = None;
    info!(
        "street probe: cubemap faces {} -> {side} pixels",
        captured.side
    );
    *captured = capture_images(&mut images, side);
    for mut target in &mut cameras {
        *target = RenderTarget::from(captured.face.clone());
    }
    // Bevy sizes the filtered maps from the first cubemap it is given.
    for filter in &filters {
        commands
            .entity(filter)
            .remove::<(GeneratedEnvironmentMapLight, EnvironmentMapLight)>();
    }
    state.taken = 0;
    state.face = None;
    state.wait = 0;
    state.light = None;
    // The warm-up again: the new face texture is drawn into for a while before
    // the first face is kept, as at the start.
    state.ready = state.ready.min(0.5);
}

fn capture_clouds(clouds: Res<Clouds>, mut cameras: Query<&mut RenderLayers, With<CaptureCamera>>) {
    let wanted = capture_layers(clouds.shading());
    for mut layers in &mut cameras {
        if *layers != wanted {
            *layers = wanted.clone();
        }
    }
}

/// Runs the capture camera: one face a frame while a cubemap is being taken.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn capture(
    time: Res<Time>,
    mut state: ResMut<Capture>,
    captured: Res<CaptureImages>,
    meshes: Query<(), With<Mesh3d>>,
    suns: Query<(&DirectionalLight, &GlobalTransform), With<SunLight>>,
    lamps: Res<LampLevel>,
    shade: Res<CloudShade>,
    clouds: Res<Clouds>,
    views: Query<(&Exposure, &RenderFeatures), MainView>,
    mut cameras: Query<
        (&mut Camera, &mut Transform, &mut Exposure),
        (With<CaptureCamera>, Without<SunLight>),
    >,
) {
    let (Ok((view, features)), Ok((mut camera, mut transform, mut exposure))) =
        (views.single(), cameras.single_mut())
    else {
        return;
    };
    // The cubemap is of the Bistro's street, from a point on its square: the
    // other scenes are lit by their own sky.
    if !crate::scenes::current().is_bistro() {
        if camera.is_active {
            camera.is_active = false;
        }
        return;
    }
    // Solari lights the scene by tracing rays and has no use for the cubemap.
    if features.lighting == LightingTechnique::Solari && state.queued == 0 {
        state.face = None;
        if camera.is_active {
            camera.is_active = false;
        }
        return;
    }

    // The scene is complete when no mesh has joined it for a while.
    let count = meshes.iter().count();
    if count != state.meshes || count == 0 {
        state.meshes = count;
        state.ready = 0.0;
    } else {
        state.ready += time.delta_secs();
    }

    let light = suns.single().ok().map(|(sun, transform)| Light {
        sun: transform.forward().as_vec3(),
        lux: sun.illuminance,
        lamps: (lamps.glow + lamps.lights) * 0.5,
        ev100: view.ev100,
        shade: shade.0,
        clouds: clouds.shading(),
    });

    state.rest += time.delta_secs();
    state.now = light;

    // The face drawn last frame is in the cubemap now.
    if state.face.take().is_some() && state.queued == 0 {
        state.taken += 1;
        // One item of the filter a frame, so the filter needs a frame per
        // item: the whole map is filtered once `filter` reaches 0 again. The
        // extra frames are the ones the component takes to reach the render
        // world, plus one so the last item (the irradiance pass) is in.
        state.filter = bevy::pbr::generate::filter_frames(captured.side) + 2;
    } else if state.filter > 0 {
        state.filter -= 1;
    }

    if state.queued == 0 && state.ready > 0.5 {
        // The first cubemap waits for the camera's pipelines; the second has
        // the first one's light in it (what the street throws back).
        let wanted = match (state.taken, state.light, light) {
            (0, ..) => state.ready > 0.5 + WARM_UP,
            (1, ..) => state.filter == 0,
            (_, Some(taken), Some(now)) => state.rest > REST && now.differs(taken),
            _ => false,
        };
        if wanted {
            state.rest = 0.0;
            state.queued = 6;
            state.light = light;
            state.ev100 = view.ev100;
            info!("street probe: cubemap {}", state.taken + 1);
        }
    }

    if state.queued > 0 && state.wait > 0 {
        // Between two faces of a later cubemap.
        state.wait -= 1;
        if camera.is_active {
            camera.is_active = false;
        }
    } else if state.queued > 0 {
        // A face costs a frame about half as much again (the sun's shadow
        // maps are drawn for this view too). The first two cubemaps are taken
        // at once, while the demo starts; later ones a face at a time with
        // frames between, so that no two slow frames come together.
        if state.taken >= 2 {
            state.wait = FACE_GAP;
        }
        let face = 6 - state.queued;
        state.queued -= 1;
        state.face = Some(face);
        let (forward, up) = FACES[face as usize];
        *transform = Transform::from_translation(VIEWPOINT).looking_to(forward, up);
        exposure.ev100 = state.ev100;
        camera.is_active = true;
    } else {
        // Warming up: the camera draws, nothing is copied.
        let warming = state.taken == 0 && state.ready > 0.5;
        if camera.is_active != warming {
            camera.is_active = warming;
        }
    }
}

/// Keeps a cover between the capture camera and each light's disc.
fn cover_discs(
    lights: Query<
        &GlobalTransform,
        (
            With<DirectionalLight>,
            Without<bevy_render_weather::RainCover>,
        ),
    >,
    mut covers: Query<&mut Transform, With<DiscCover>>,
) {
    for (light, mut cover) in lights.iter().zip(&mut covers) {
        // A directional light shines along its forward axis: it is behind.
        let place = VIEWPOINT + light.back() * COVER_DISTANCE;
        if cover.translation.distance(place) > 0.5 {
            cover.translation = place;
        }
    }
}

/// Gives the street's probes the cubemap, at the strength of the sky light.
/// The Debug menu's "Street reflections" row takes it away again.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn light_probes(
    mut commands: Commands,
    debug: Option<Res<crate::display::DebugView>>,
    state: Res<Capture>,
    weather_sky: Res<crate::WeatherSky>,
    images: Res<CaptureImages>,
    views: Query<&EnvironmentMapLight, MainView>,
    cameras: Query<(Entity, Option<&EnvironmentMapLight>), (With<CaptureCamera>, With<Camera3d>)>,
    filters: Query<
        (
            Entity,
            Option<&EnvironmentMapLight>,
            Has<GeneratedEnvironmentMapLight>,
        ),
        (With<CubemapFilter>, Without<StreetProbe>, Without<Camera3d>),
    >,
    mut probes: Query<
        (Entity, Option<&mut EnvironmentMapLight>),
        (With<StreetProbe>, Without<CubemapFilter>, Without<Camera3d>),
    >,
) {
    let Ok((filter, filtered, generated)) = filters.single() else {
        return;
    };
    // The capture camera sees the scene under the sky the player's view has:
    // without it everything in the shade would be black in the cubemap.
    if let (Ok(sky), Ok((camera, own))) = (views.single(), cameras.single())
        && own.is_none_or(|own| {
            own.diffuse_map != sky.diffuse_map
                || own.specular_map != sky.specular_map
                || own.intensity != sky.intensity
        })
    {
        commands.entity(camera).insert(sky.clone());
    }
    // The cubemap is the light times the exposure it was taken with.
    // Less what the weather has put into it (`WeatherSky`): that is in the
    // cubemap already, which was taken under the same sky.
    let sky = views.single().map_or(SKY_LIGHT, |sky| sky.intensity) / weather_sky.0;
    let exposure = Exposure { ev100: state.ev100 }.exposure();
    // Between two cubemaps the street gets brighter or darker with the sun.
    let since = match (state.now, state.light) {
        (Some(now), Some(taken)) => now.brightness() / taken.brightness(),
        _ => 1.0,
    };
    // With the lamps on, the square the cubemap is taken from is the
    // best-lit place in the scene, and its lamps are in the picture next to
    // what they light.
    let lamps = state.now.map_or(0.0, |now| now.lamps.clamp(0.0, 1.0));
    let intensity = sky / SKY_LIGHT * since * (1.0 + (LAMP_LIT - 1.0) * lamps) / exposure;

    // The filter runs for a few frames once a cubemap is whole: the street
    // goes from the old cubemap to the new one in one step, and the filter
    // costs nothing the rest of the time.
    let filtering = state.filter > 0;
    if filtering && !generated {
        commands
            .entity(filter)
            .insert(GeneratedEnvironmentMapLight {
                environment_map: images.cube.clone(),
                intensity,
                ..default()
            });
    } else if !filtering && generated {
        commands
            .entity(filter)
            .remove::<GeneratedEnvironmentMapLight>();
    }

    // The probes get the light once the first cubemap is whole: half a
    // cubemap would be a street lit from three sides.
    let whole = state.taken > 1 || (state.taken == 1 && state.filter == 0);
    let shown =
        debug.is_none_or(|debug| debug.street_reflections) && crate::scenes::current().is_bistro();
    let Some(filtered) = filtered.filter(|_| whole && shown) else {
        if !shown {
            for (probe, light) in &probes {
                if light.is_some() {
                    commands.entity(probe).remove::<EnvironmentMapLight>();
                }
            }
        }
        return;
    };
    for (probe, light) in &mut probes {
        match light {
            // A cubemap of another size has filtered maps of its own.
            Some(mut light)
                if light.specular_map != filtered.specular_map
                    || light.diffuse_map != filtered.diffuse_map =>
            {
                *light = EnvironmentMapLight {
                    intensity,
                    ..filtered.clone()
                };
            }
            Some(mut light) => {
                if (light.intensity - intensity).abs() > 1e-3 * intensity {
                    light.intensity = intensity;
                }
            }
            None => {
                commands.entity(probe).insert(EnvironmentMapLight {
                    intensity,
                    ..filtered.clone()
                });
            }
        }
    }
}

/// What a view's render entity holds of the GPU's memory: its main and depth
/// textures, its shadow maps, and the bind groups that refer to them.
type ViewMemory = (
    ViewTarget,
    ViewDepthStencilTexture,
    ViewPrepassTextures,
    ViewTransmissionTexture,
    ViewShadowBindings,
    ViewLightEntities,
    MeshViewBindGroup,
);

/// Takes the view's textures off the capture camera's render entity while the
/// camera is off.
///
/// Bevy (`extract_cameras`) takes only the camera's own components off an
/// inactive camera; what the render systems inserted for its view stays, and
/// holds the textures (a face-sized main texture and depth, the view's shadow
/// maps) after the texture cache has let them go. The camera is off between
/// cubemaps, most of the time, so they were kept for nothing. The render
/// systems insert all of it again on the first frame the camera draws.
///
/// This is preferred to a shorter [`FACE_GAP`]: the cache reuses a texture
/// only up to two frames after its last use, which would also take the gap
/// that keeps two slow frames apart, and it would not help between cubemaps.
#[allow(clippy::type_complexity)]
fn release_idle_capture_view(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, &Camera), With<CaptureCamera>>>,
    holding: Query<
        (),
        Or<(
            With<ViewTarget>,
            With<ViewShadowBindings>,
            With<MeshViewBindGroup>,
        )>,
    >,
) {
    for (entity, camera) in &cameras {
        if !camera.is_active && holding.contains(entity) {
            commands.entity(entity).remove::<ViewMemory>();
        }
    }
}

fn extract_face(
    state: Extract<Option<Res<Capture>>>,
    images: Extract<Option<Res<CaptureImages>>>,
    mut face: ResMut<FaceToCopy>,
) {
    face.0 = match (state.as_ref(), images.as_ref()) {
        (Some(state), Some(images)) => state
            .face
            .map(|face| (images.face.clone(), images.cube.clone(), face)),
        _ => None,
    };
}

/// The brightest a texel of the cubemap may be, in the capture's own units
/// (the light times the exposure it was taken with, in which a sunlit white
/// wall is about 1): four stops over that wall.
///
/// The disc covers keep the sun out of the picture, but not its reflections:
/// in window glass, metal and the scooter's paint it is a thousand times
/// brighter than any lit surface. Kept, those few texels came out of the
/// filter as hot spots that every bumpy surface picked up as glints, in the
/// shade as much as in the sun (an environment light knows no shadows): the
/// whole street looked metallic, and as the camera jitter moved the normal
/// map under them the glints jumped every frame. Sky, walls and paving are far
/// under this ceiling and are kept as they are; the sun's own light comes from
/// its directional light anyway.
const CUBEMAP_CEILING: f32 = 16.0;

/// Copies the face the capture camera has just drawn into the cubemap,
/// holding each texel under [`CUBEMAP_CEILING`] (its colour kept).
fn copy_face(
    face: Res<FaceToCopy>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut pipeline: Local<Option<(BindGroupLayout, ComputePipeline)>>,
) {
    let Some((from, cube, layer)) = &face.0 else {
        return;
    };
    let (Some(from), Some(cube)) = (images.get(from), images.get(cube)) else {
        return;
    };
    let (layout, pipeline) = pipeline.get_or_insert_with(|| {
        let layout = device.create_bind_group_layout(
            "street_probe_face",
            &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::COMPUTE,
                    ty: BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: TextureFormat::Rgba16Float,
                        view_dimension: TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        );
        let module = device.create_and_validate_shader_module(ShaderModuleDescriptor {
            label: Some("street_probe_face"),
            source: ShaderSource::Wgsl(
                format!(
                    "const CEILING: f32 = {CUBEMAP_CEILING:?};
@group(0) @binding(0) var face: texture_2d<f32>;
@group(0) @binding(1) var cube_face: texture_storage_2d<rgba16float, write>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    if (any(id.xy >= textureDimensions(face))) {{
        return;
    }}
    let color = textureLoad(face, id.xy, 0);
    let peak = max(color.r, max(color.g, color.b));
    let scale = select(1.0, CEILING / peak, peak > CEILING);
    textureStore(cube_face, id.xy, vec4(color.rgb * scale, color.a));
}}"
                )
                .into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("street_probe_face"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&RawComputePipelineDescriptor {
            label: Some("street_probe_face"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: default(),
            cache: None,
        });
        (layout, pipeline)
    });
    let target = cube.texture.create_view(&TextureViewDescriptor {
        label: Some("street_probe_face"),
        dimension: Some(TextureViewDimension::D2),
        base_array_layer: *layer,
        array_layer_count: Some(1),
        base_mip_level: 0,
        mip_level_count: Some(1),
        ..default()
    });
    let bind_group = device.create_bind_group(
        "street_probe_face",
        layout,
        &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&from.texture_view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&target),
            },
        ],
    );
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("street_probe_face"),
    });
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
            label: Some("street_probe_face"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &*bind_group, &[]);
        let side = from.texture_descriptor.size.width;
        pass.dispatch_workgroups(side.div_ceil(8), side.div_ceil(8), 1);
    }
    queue.submit([encoder.finish()]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_follow_the_view_in_powers_of_two() {
        // 100% is the view's height, to the nearest power of two.
        assert_eq!(face_size(2160, 100.0), 2048);
        assert_eq!(face_size(1080, 100.0), 1024);
        assert_eq!(face_size(1440, 100.0), 1024);
        assert_eq!(face_size(2160, 50.0), 1024);
        assert_eq!(face_size(2160, 25.0), 512);
        // Never past the ends.
        assert_eq!(face_size(8640, 100.0), FACE_MAX);
        assert_eq!(face_size(200, 25.0), FACE_MIN);
        for height in [600, 720, 900, 1080, 1440, 1600, 2160] {
            for percent in [25.0, 50.0, 75.0, 100.0] {
                assert!(face_size(height, percent).is_power_of_two());
            }
        }
    }

    #[test]
    fn a_cubemap_due_for_another_exposure_is_not_current() {
        let light = Light {
            sun: Vec3::new(0.3, -0.8, 0.5).normalize(),
            lux: 100_000.0,
            lamps: 0.0,
            ev100: 13.5,
            shade: 1.0,
            clouds: false,
        };
        let mut capture = Capture {
            taken: 3,
            light: Some(light),
            now: Some(light),
            ..default()
        };
        assert!(capture.settled() && capture.current());
        // A metering puts the camera back to its starting exposure, two
        // stops from the one the cubemap was taken with: a new one is due,
        // after the rest.
        capture.now = Some(Light {
            ev100: 11.5,
            ..light
        });
        assert!(capture.settled());
        assert!(!capture.current());
        // Within half a stop it is not.
        capture.now = Some(Light {
            ev100: 13.2,
            ..light
        });
        assert!(capture.current());
    }

    #[test]
    fn full_resolution_by_default() {
        if std::env::var_os("BISTRO_REFLECTION_RES").is_none() {
            assert_eq!(ReflectionResolution::default().percent, 100.0);
        }
    }
}
