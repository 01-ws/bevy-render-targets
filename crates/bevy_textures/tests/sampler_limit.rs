//! A `TexturedMaterial` with every texture Bevy can give a `StandardMaterial`
//! draws on a device that has only 16 samplers in a shader stage, as Apple's
//! Metal GPUs have.
//!
//! Drawn bindless, as Bevy draws `StandardMaterial` where the device has
//! binding arrays, the material's samplers are in those arrays and do not
//! count against the 16. Drawn with each texture and sampler bound by
//! itself, they did: 17 fragment samplers and more, a pipeline wgpu refused
//! ("Too many bindings of type Samplers"). The dev-dependencies turn on all
//! of Bevy's texture features, so the material here has the most samplers
//! a `StandardMaterial` can have, and a detail map besides.
//!
//! It renders without a window, on the machine's GPU. Without a GPU it is
//! skipped, unless `bevy_textures_REQUIRE_GPU` is set.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::app::ScheduleRunnerPlugin;
use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{
    CachedPipelineState, Extent3d, PipelineCache, TextureDimension, TextureFormat, TextureUsages,
};
use bevy::render::renderer::RenderDevice;
use bevy::render::settings::{WgpuFeatures, WgpuLimits, WgpuSettings};
use bevy::render::view::Msaa;
use bevy::render::{Render, RenderApp, RenderPlugin, RenderSystems};
use bevy::shader::ShaderCacheError;
use bevy::window::ExitCondition;
use bevy::winit::WinitPlugin;
use bevy_textures::{DetailNormal, Textured, TexturedMaterial, TexturesPlugin};

/// What Apple's GPUs bind directly in a shader stage.
const SAMPLERS: u32 = 16;

const SIZE: u32 = 64;

/// The picture read back, and the errors of pipelines that failed.
#[derive(Resource, Clone, Default)]
struct Seen {
    picture: Arc<Mutex<Vec<u8>>>,
    failed: Arc<Mutex<Vec<String>>>,
}

#[test]
fn a_textured_material_with_every_texture_draws_with_16_samplers() {
    let seen = Seen::default();
    let Some(mut app) = app(seen.clone()) else {
        return;
    };
    let device = app.world().resource::<RenderDevice>().clone();
    assert_eq!(device.limits().max_samplers_per_shader_stage, SAMPLERS);
    if !device
        .features()
        .contains(WgpuFeatures::TEXTURE_BINDING_ARRAY)
    {
        // No binding arrays: nothing draws this material in 16 samplers,
        // and a real such device would not have Bevy's every texture feature.
        eprintln!("skipped: the device has no texture binding arrays");
        return;
    }

    let end = Instant::now() + Duration::from_secs(120);
    loop {
        app.update();
        // Bevy quits on a validation error of the GPU: a pipeline with more
        // samplers than the stage has.
        assert_eq!(app.should_exit(), None, "the app quit: a rendering error");
        let failed = seen.failed.lock().unwrap().clone();
        assert!(failed.is_empty(), "pipelines failed: {failed:#?}");
        if drawn(&seen) {
            break;
        }
        assert!(
            Instant::now() < end,
            "timed out: the textured cube is not in the picture"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    // And it drew the way that does not count against the 16.
    assert!(bevy_textures::textured_material_is_bindless(&device));
}

/// Whether the cube is in the middle of the picture: the clear colour is
/// black, and the cube is lit and glows.
fn drawn(seen: &Seen) -> bool {
    let picture = seen.picture.lock().unwrap();
    if picture.len() < (SIZE * SIZE * 4) as usize {
        return false;
    }
    let middle = ((SIZE / 2) * SIZE + SIZE / 2) as usize * 4;
    let texel = &picture[middle..middle + 3];
    texel.iter().map(|&value| u32::from(value)).sum::<u32>() > 60
}

/// An app that renders the cube into an image, on a device held to
/// [`SAMPLERS`]; `None` without a GPU.
fn app(seen: Seen) -> Option<App> {
    let render = RenderPlugin {
        render_creation: WgpuSettings {
            constrained_limits: Some(WgpuLimits {
                max_samplers_per_shader_stage: SAMPLERS,
                ..WgpuLimits::unlimited()
            }),
            ..default()
        }
        .into(),
        ..default()
    };
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .build()
            .disable::<WinitPlugin>()
            .set(render)
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .add(ScheduleRunnerPlugin::run_once()),
    )
    .add_plugins(TexturesPlugin)
    .insert_resource(ClearColor(Color::BLACK))
    .insert_resource(seen.clone())
    .add_systems(Startup, setup);
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        let failed = seen.failed.clone();
        render_app.add_systems(
            Render,
            (move |cache: Res<PipelineCache>| {
                for pipeline in cache.pipelines() {
                    // A shader that has not loaded yet is tried again; one that
                    // does not compile is not.
                    if let CachedPipelineState::Err(
                        error @ (ShaderCacheError::ProcessShaderError(_)
                        | ShaderCacheError::CreateShaderModule(_)),
                    ) = &pipeline.state
                    {
                        failed.lock().unwrap().push(error.to_string());
                    }
                }
            })
            .in_set(RenderSystems::Cleanup),
        );
    }
    app.finish();
    app.cleanup();
    if app.world().get_resource::<RenderDevice>().is_none() {
        assert!(
            std::env::var_os("bevy_textures_REQUIRE_GPU").is_none(),
            "no GPU to test on"
        );
        eprintln!("skipped: no GPU to test on");
        return None;
    }
    Some(app)
}

/// A 4 by 4 texture of one colour.
fn filled(images: &mut Assets<Image>, texel: [u8; 4], format: TextureFormat) -> Handle<Image> {
    images.add(Image::new_fill(
        Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &texel,
        format,
        RenderAssetUsages::RENDER_WORLD,
    ))
}

fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    seen: Res<Seen>,
) {
    let mut target = Image::new_target_texture(SIZE, SIZE, TextureFormat::Rgba8UnormSrgb, None);
    target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = images.add(target);
    let picture = seen.picture.clone();
    commands
        .spawn(Readback::texture(target.clone()))
        .observe(move |readback: On<ReadbackComplete>| {
            *picture.lock().unwrap() = readback.data.clone();
        });
    commands.spawn((
        Camera3d::default(),
        RenderTarget::from(target),
        Msaa::Off,
        Tonemapping::None,
        // The prepass lays the normal map too (textures_prepass.wesl).
        DepthPrepass,
        NormalPrepass,
        Transform::from_xyz(1.6, 1.2, 2.4).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(1.0, 2.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    let colour = |images: &mut Assets<Image>, texel| filled(images, texel, TextureFormat::Rgba8UnormSrgb);
    let data = |images: &mut Assets<Image>, texel| filled(images, texel, TextureFormat::Rgba8Unorm);
    let flat = [128, 128, 255, 255];
    let material = StandardMaterial {
        base_color_texture: Some(colour(&mut images, [200, 160, 120, 255])),
        emissive: LinearRgba::rgb(0.3, 0.3, 0.3),
        emissive_texture: Some(colour(&mut images, [255, 255, 255, 255])),
        metallic_roughness_texture: Some(data(&mut images, [0, 200, 30, 255])),
        occlusion_texture: Some(data(&mut images, [255, 255, 255, 255])),
        normal_map_texture: Some(data(&mut images, flat)),
        depth_map: Some(data(&mut images, [0, 0, 0, 255])),
        anisotropy_texture: Some(data(&mut images, [255, 128, 255, 255])),
        anisotropy_strength: 0.5,
        specular_transmission_texture: Some(data(&mut images, [0, 0, 0, 255])),
        thickness_texture: Some(data(&mut images, [0, 0, 0, 255])),
        diffuse_transmission_texture: Some(data(&mut images, [0, 0, 0, 255])),
        clearcoat: 0.5,
        clearcoat_texture: Some(data(&mut images, [255, 255, 255, 255])),
        clearcoat_roughness_texture: Some(data(&mut images, [255, 255, 255, 255])),
        clearcoat_normal_texture: Some(data(&mut images, flat)),
        specular_texture: Some(data(&mut images, [255, 255, 255, 255])),
        specular_tint_texture: Some(colour(&mut images, [255, 255, 255, 255])),
        ..default()
    };
    let mut detail = Image::new_fill(
        Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &flat,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    detail.sampler = DetailNormal::sampler();
    let cube = Mesh::from(Cuboid::from_length(1.0))
        .with_generated_tangents()
        .expect("a cuboid has what tangents need");
    commands.spawn((
        Mesh3d(meshes.add(cube)),
        MeshMaterial3d(materials.add(material)),
        Textured::default(),
        DetailNormal {
            texture: images.add(detail),
            metres: 0.5,
            strength: 1.0,
            green_down: false,
        },
    ));
}

/// What makes the test above draw bindless, without a GPU.
#[test]
fn the_extended_material_is_bindless_where_standard_material_is() {
    use bevy::render::render_resource::AsBindGroup;
    // Both declare bindless, so the extended material can be (Bevy makes an
    // extended material bindless only where base and extension both are).
    assert!(StandardMaterial::bindless_slot_count().is_some());
    assert!(<TexturedMaterial as AsBindGroup>::bindless_slot_count().is_some());
}
