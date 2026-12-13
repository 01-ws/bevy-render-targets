//! The plugin in an app that renders without a window.
#![cfg(feature = "fsr")]

mod common;
#[path = "common/scene.rs"]
mod scene;

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Hdr, MainPassResolutionOverride, RenderTarget};
use bevy::core_pipeline::prepass::{DepthPrepass, MotionVectorPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::camera::{ExtractedCamera, MipBias, TemporalJitter};
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::view::Msaa;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy_upscalers::prelude::*;
use common::{any_gpu, gpu, psnr};
use scene::{Picture, SIZE, app, camera, plain, read_back, run, run_until, settle};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Keeps the resolution that is rendered at, if it is not the target's.
#[derive(Clone, Default)]
struct Observed(Arc<Mutex<Option<UVec2>>>, FrameGenSettings);

impl Observed {
    /// With every technique of the build asked for. DLSS is there only for an application that
    /// names itself to NVIDIA, which the plugin's defaults do not: a test that leaves it at them
    /// never runs DLSS, whatever the build and the GPU (the test machines' RTX 3050 Ti, 12 December).
    fn with_everything() -> Self {
        #[cfg(feature = "dlss")]
        let settings = FrameGenSettings::with_dlss(PROJECT);
        #[cfg(not(feature = "dlss"))]
        let settings = FrameGenSettings::default();
        Self(default(), settings)
    }
}

/// What these tests are to NVIDIA: an identifier of this crate's own, as an application has one.
#[cfg(feature = "dlss")]
const PROJECT: &str = "0d2c8f4a-9e0b-4f39-8a53-6c1b7b1d5e27";

impl Plugin for Observed {
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameGenPlugin::new(self.1.clone()));
    }

    fn cleanup(&self, app: &mut App) {
        let resolution = self.0.clone();
        app.sub_app_mut(RenderApp).add_systems(
            Render,
            (move |views: Query<Option<&MainPassResolutionOverride>, With<ExtractedCamera>>| {
                *resolution.lock().unwrap() = views.iter().flatten().next().map(|r| r.0);
            })
            .after(RenderSystems::Render)
            .before(RenderSystems::Cleanup),
        );
    }
}

#[test]
fn an_upscaled_camera_shows_the_same_picture() {
    let Some(_) = gpu() else { return };
    // Plain, first; then every step that has to leave the picture as it was.
    let observed = Observed::default();
    let resolution = || *observed.0.lock().unwrap();
    let mut app = app(observed.clone(), true);
    let support = *app.world().resource::<FrameGenSupport>();
    assert!(support.fsr, "the device has what FSR needs");
    assert!(!support.dlss && support.dlss_generated_frames == 0);
    let plain = plain(&mut app);
    assert_eq!(plain.len(), (SIZE.x * SIZE.y * 3) as usize);
    assert_eq!(resolution(), None);

    for quality in [
        UpscalingQuality::NativeAa,
        UpscalingQuality::Quality,
        UpscalingQuality::Performance,
    ] {
        camera(&mut app).insert(Upscaling {
            technique: Technique::Fsr,
            quality,
            ..default()
        });
        // Let the history settle, whatever was built first.
        run(&mut app, 120);
        // Edges differ, they are anti-aliased now; nothing else does.
        let rendered_at = quality.render_size(SIZE);
        let expected = (rendered_at != SIZE).then_some(rendered_at);
        run_until(&mut app, "the same picture, upscaled", |picture| {
            resolution() == expected && !identical(picture, &plain) && same(picture, &plain)
        });
    }

    // `reset` goes back by itself.
    camera(&mut app).get_mut::<Upscaling>().unwrap().reset = true;
    run(&mut app, 5);
    assert!(!camera(&mut app).get::<Upscaling>().unwrap().reset);

    // Without it the camera renders as before.
    camera(&mut app).remove_with_requires::<Upscaling>();
    run_until(&mut app, "the plain picture again", |picture| {
        resolution().is_none() && identical(picture, &plain)
    });
}

/// NVIDIA's library is there, and there is nothing it runs on.
#[cfg(feature = "dlss")]
#[test]
fn dlss_steps_aside() {
    let Some(gpu) = gpu() else { return };
    if gpu.info.vendor == 0x10de {
        return;
    }
    let settings = FrameGenSettings::with_dlss(PROJECT);
    let mut app = app(FrameGenPlugin::new(settings), true);
    let support = *app.world().resource::<FrameGenSupport>();
    assert!(support.fsr && !support.dlss && support.dlss_generated_frames == 0);
    let plain = plain(&mut app);
    // `Auto` makes do with FSR.
    camera(&mut app).insert(Upscaling::default());
    run(&mut app, 60);
    run_until(&mut app, "upscaling", |picture| {
        !identical(picture, &plain) && same(picture, &plain)
    });
}

#[test]
fn what_cannot_run_changes_nothing() {
    let Some(_) = gpu() else { return };
    // After DefaultPlugins works as well, but for DLSS on Vulkan.
    let mut app = app(FrameGenPlugin::default(), false);
    assert!(app.world().resource::<FrameGenSupport>().fsr);
    let plain = plain(&mut app);
    camera(&mut app).insert((
        // Not there without NVIDIA's GPU, and not compiled in either.
        Upscaling {
            technique: Technique::Dlss,
            ..default()
        },
        // The camera renders to an image: there is no window to present more frames to.
        FrameGeneration::default(),
    ));
    let with = run(&mut app, 300);
    assert!(psnr(with, plain) > 45.0);
    let stats = app.world().resource::<FrameGenerationStats>();
    assert_eq!((stats.rendered(), stats.generated()), (0, 0));
}

/// [`bevy_upscalers::render_creation`] has to create what Bevy can draw with.
#[cfg(all(windows, feature = "dlss"))]
#[test]
fn directx_12_shows_the_same_picture() {
    use bevy::render::RenderPlugin;
    use bevy::render::settings::{Backends, WgpuSettings};

    let Some(_) = gpu() else { return };
    let picture_on = |backend| {
        let render = RenderPlugin {
            render_creation: bevy_upscalers::render_creation(WgpuSettings {
                backends: Some(backend),
                ..default()
            }),
            ..default()
        };
        plain(&mut scene::app_on(render, FrameGenPlugin::default(), true))
    };
    let difference = psnr(picture_on(Backends::DX12), picture_on(Backends::VULKAN));
    assert!(difference > 30.0, "{difference}");
}

#[test]
fn no_renderer_no_problem() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, FrameGenPlugin::default()));
    app.finish();
    app.cleanup();
    app.update();
    assert_eq!(
        *app.world().resource::<FrameGenSupport>(),
        FrameGenSupport::default()
    );
}

fn fsr(quality: UpscalingQuality) -> Upscaling {
    Upscaling {
        technique: Technique::Fsr,
        quality,
        ..default()
    }
}

/// What edges look like aside, the picture is the same: at 320 pixels they are most of it.
fn same(picture: &[f32], as_: &[f32]) -> bool {
    psnr(picture.iter().copied(), as_.iter().copied()) > 24.0
}

fn identical(picture: &[f32], to: &[f32]) -> bool {
    psnr(picture.iter().copied(), to.iter().copied()) > 45.0
}

#[test]
fn a_multisampled_camera_renders_as_before() {
    let Some(_) = gpu() else { return };
    let mut app = app(FrameGenPlugin::default(), true);
    let single = plain(&mut app);
    camera(&mut app).insert(Msaa::Sample4);
    run_until(&mut app, "multisampling", |picture| {
        !identical(picture, &single) && same(picture, &single)
    });
    let plain = run(&mut app, 60);
    // Nothing is drawn while there are new pipelines to compile.
    camera(&mut app).insert(FrameGeneration::default());
    run(&mut app, 60);
    run_until(&mut app, "no frame generation", |picture| {
        identical(picture, &plain)
    });
    camera(&mut app).insert(fsr(UpscalingQuality::Performance));
    run(&mut app, 120);
    run_until(&mut app, "no upscaling", |picture| {
        identical(picture, &plain)
    });
    // Not for good.
    camera(&mut app).insert(Msaa::Off);
    run(&mut app, 60);
    run_until(&mut app, "upscaling", |picture| {
        !identical(picture, &plain) && same(picture, &plain)
    });
}

#[test]
fn upscaling_survives_another_device() {
    use bevy::render::RenderStartup;
    use bevy::render::error_handler::{RenderErrorHandler, RenderErrorPolicy};
    use bevy::render::renderer::RenderDevice;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// Makes an error when told to. Not by losing the device: parts of Bevy panic then.
    struct Fail(Arc<AtomicBool>);

    static STARTED: AtomicU32 = AtomicU32::new(0);

    impl Plugin for Fail {
        fn build(&self, app: &mut App) {
            app.add_plugins(FrameGenPlugin::default());
        }

        fn cleanup(&self, app: &mut App) {
            let now = self.0.clone();
            let render_app = app.sub_app_mut(RenderApp);
            render_app.add_systems(RenderStartup, || {
                STARTED.fetch_add(1, Ordering::Relaxed);
            });
            render_app.add_systems(
                Render,
                (move |device: Res<RenderDevice>| {
                    if now.swap(false, Ordering::Relaxed) {
                        // There are no buffers for that.
                        device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("on purpose"),
                            size: 16,
                            usage: wgpu::BufferUsages::empty(),
                            mapped_at_creation: false,
                        });
                    }
                })
                .in_set(RenderSystems::Cleanup),
            );
        }
    }

    let Some(_) = gpu() else { return };
    let fail = Arc::new(AtomicBool::new(false));
    let mut app = app(Fail(fail.clone()), true);
    app.insert_resource(RenderErrorHandler(|_, _, _| {
        RenderErrorPolicy::Recover(default())
    }));
    let plain = plain(&mut app);
    camera(&mut app).insert(fsr(UpscalingQuality::Performance));
    run(&mut app, 60);
    let upscaled = |picture: &[f32]| !identical(picture, &plain) && same(picture, &plain);
    run_until(&mut app, "upscaling", upscaled);

    // Bevy's panics if the device is lost meanwhile.
    let world = app.world_mut();
    let mut readbacks = world.query_filtered::<Entity, With<Readback>>();
    for entity in readbacks.iter(world).collect::<Vec<_>>() {
        world.despawn(entity);
    }
    run(&mut app, 20);
    fail.store(true, Ordering::Relaxed);
    // Until it was noticed, and there is another.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while STARTED.load(Ordering::Relaxed) < 2 {
        run(&mut app, 10);
        assert!(std::time::Instant::now() < end, "no other device");
    }
    let Some(RenderTarget::Image(target)) = camera(&mut app).get::<RenderTarget>().cloned() else {
        unreachable!();
    };
    let picture = app.world().resource::<Picture>().clone();
    read_back(&mut app.world_mut().commands(), target.handle, &picture);
    app.insert_resource(ClearColor(Color::WHITE));
    run(&mut app, 60);
    run_until(&mut app, "another picture", |picture| {
        picture.first() > Some(&0.9)
    });
    app.insert_resource(ClearColor::default());
    run(&mut app, 60);
    run_until(&mut app, "upscaling again", upscaled);
    assert!(app.world().resource::<FrameGenSupport>().fsr);
}

/// Upscales, takes `C` away from the camera: it has to render as if there was no upscaling.
fn without<C: Component>() {
    if gpu().is_none() {
        return;
    }
    let what = std::any::type_name::<C>();
    let mut app = app(FrameGenPlugin::default(), true);
    let plain = plain(&mut app);
    camera(&mut app).insert(fsr(UpscalingQuality::Performance));
    run(&mut app, 60);
    run_until(&mut app, "upscaling", |picture| {
        !identical(picture, &plain) && same(picture, &plain)
    });
    camera(&mut app).remove::<C>();
    run(&mut app, 30);
    run_until(&mut app, what, |picture| identical(picture, &plain));
    // That was not the last picture there was.
    app.insert_resource(ClearColor(Color::WHITE));
    run_until(&mut app, what, |picture| picture[0] > 0.9);
    // And back.
    app.insert_resource(ClearColor::default());
    camera(&mut app).insert(fsr(UpscalingQuality::Performance));
    camera(&mut app).insert((
        TemporalJitter::default(),
        Hdr,
        DepthPrepass,
        MotionVectorPrepass,
    ));
    run(&mut app, 60);
    run_until(&mut app, "upscaling again", |picture| {
        !identical(picture, &plain) && same(picture, &plain)
    });
}

#[test]
fn no_hdr_no_upscaling() {
    without::<Hdr>();
}

#[test]
fn no_jitter_no_upscaling() {
    without::<TemporalJitter>();
}

#[test]
fn no_depth_no_upscaling() {
    without::<DepthPrepass>();
}

#[test]
fn no_motion_vectors_no_upscaling() {
    without::<MotionVectorPrepass>();
}

#[test]
fn the_mip_bias_is_optional() {
    let Some(_) = gpu() else { return };
    let mut app = app(FrameGenPlugin::default(), true);
    let plain = plain(&mut app);
    // Nothing upscales, so nothing may be biased.
    camera(&mut app).insert(Upscaling {
        technique: Technique::Dlss,
        ..default()
    });
    assert_eq!(camera(&mut app).get::<MipBias>().unwrap().0, 0.0);
    camera(&mut app).insert(fsr(UpscalingQuality::Performance));
    run(&mut app, 60);
    camera(&mut app).remove::<MipBias>();
    run(&mut app, 30);
    camera(&mut app).insert(fsr(UpscalingQuality::Quality));
    run(&mut app, 60);
    run_until(&mut app, "upscaling", |picture| {
        !identical(picture, &plain) && same(picture, &plain)
    });
}

#[test]
fn an_overlay_camera_keeps_drawing_over_the_picture() {
    #[derive(Component)]
    struct Overlay;

    let Some(_) = gpu() else { return };
    let mut app = app(FrameGenPlugin::default(), true);
    plain(&mut app);
    // The same main texture as the camera below, as long as everything about it is the same.
    let target = camera(&mut app).get::<RenderTarget>().unwrap().clone();
    camera(&mut app).insert(Hdr);
    let mesh = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::from_length(0.5));
    let material = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            unlit: true,
            ..Color::WHITE.into()
        });
    app.world_mut().spawn((
        Camera3d::default(),
        Camera {
            order: 1,
            clear_color: ClearColorConfig::None,
            ..default()
        },
        target,
        Hdr,
        Msaa::Off,
        Tonemapping::None,
        RenderLayers::layer(1),
        Transform::from_xyz(0.0, 0.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let overlay = app
        .world_mut()
        .spawn((
            Overlay,
            Mesh3d(mesh),
            MeshMaterial3d(material),
            RenderLayers::layer(1),
            Transform::from_xyz(-3.0, 0.7, 0.0),
        ))
        .id();
    let white = |picture: &[f32]| {
        let white = |texel: &&[f32]| texel.iter().all(|v| *v > 0.95);
        picture.chunks(3).filter(white).count()
    };
    let moved = |app: &mut App| {
        for step in 0..60 {
            let mut overlay = app.world_mut().entity_mut(overlay);
            overlay.get_mut::<Transform>().unwrap().translation.x = -3.0 + step as f32 * 0.1;
            run(app, 1);
        }
        run(app, 60)
    };
    run_until(&mut app, "the overlay", |picture| white(picture) > 100);
    let plain = moved(&mut app);

    camera(&mut app).insert(fsr(UpscalingQuality::Quality));
    run(&mut app, 60);
    run_until(&mut app, "upscaling", |picture| {
        !identical(picture, &plain) && same(picture, &plain)
    });
    let upscaled = moved(&mut app);
    assert!(same(&upscaled, &plain), "the picture below is there");
    let (with, without) = (white(&upscaled), white(&plain));
    assert!(
        with.abs_diff(without) < without / 10,
        "trails: {with} {without}"
    );
}

/// The test scene in an app whose renderer is made as an application makes it, with every
/// technique of the build asked for: the ones that need a say in the renderer get theirs.
fn app_with_everything() -> (Observed, App) {
    use bevy::render::RenderPlugin;
    use bevy::render::settings::WgpuSettings;

    let observed = Observed::with_everything();
    #[cfg(any(feature = "dlss", feature = "xess"))]
    let render = RenderPlugin {
        render_creation: bevy_upscalers::render_creation(WgpuSettings::default()),
        ..default()
    };
    #[cfg(not(any(feature = "dlss", feature = "xess")))]
    let render = RenderPlugin {
        render_creation: WgpuSettings::default().into(),
        ..default()
    };
    let app = scene::app_on(render, observed.clone(), true);
    (observed, app)
}

/// The techniques `app` runs on its GPU, with their names: FSR 3.1 where its features are; XeSS,
/// DLSS, FSR 4 and MetalFX where the build has them and the GPU runs them. For an app that has
/// drawn a frame. `what` is the test, for saying which ones it goes without.
fn techniques(app: &App, what: &str) -> Vec<(Technique, &'static str)> {
    let support = *app.world().resource::<FrameGenSupport>();
    [
        (Technique::Fsr, support.fsr, "FSR 3.1"),
        (Technique::Xess, support.xess, "XeSS"),
        (Technique::Dlss, support.dlss, "DLSS"),
        (Technique::Fsr4, support.fsr4, "FSR 4"),
        (Technique::MetalFx, support.metalfx, "MetalFX"),
    ]
    .into_iter()
    .filter_map(|(technique, runs, name)| {
        if !runs {
            eprintln!("{what}, {name}: not in this build or not on this GPU");
        }
        runs.then_some((technique, name))
    })
    .collect()
}

/// Upscales what `scene` adds to the picture with every technique the machine runs, at
/// Performance, and compares each with the same at full resolution.
/// The scenes are mostly smooth, so few edges can look different. `least_db` (30) is far below what
/// it measures (lights 45 dB, transmission 40 dB) and far above what it did before it was fixed (11
/// and 14 dB).
fn upscaled_as_plain(least_db: f32, scene: impl Fn(&mut World, Handle<Mesh>)) {
    // Not `gpu()`: that is a GPU FSR 3.1 runs on, and the others are tried where it does not.
    if any_gpu().is_none() {
        return;
    }
    let (observed, mut app) = app_with_everything();
    let empty = plain(&mut app);
    camera(&mut app).insert(Hdr);
    let wall = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(20.0, 12.0));
    scene(app.world_mut(), wall);
    run_until(&mut app, "the scene", |picture| !same(picture, &empty));
    settle(&mut app);
    let plain = run(&mut app, 60);
    dump("scene-plain", &plain);
    let mut failed = Vec::new();
    for (technique, name) in techniques(&app, "upscaled as plain") {
        *observed.0.lock().unwrap() = None;
        camera(&mut app).insert(Upscaling {
            technique,
            quality: UpscalingQuality::Performance,
            ..default()
        });
        run_until(&mut app, "it is upscaled", |_| {
            observed.0.lock().unwrap().is_some()
        });
        settle(&mut app);
        let upscaled = run(&mut app, 120);
        dump(&format!("scene-{name}"), &upscaled);
        let difference = psnr(upscaled.iter().copied(), plain.iter().copied());
        eprintln!("upscaled as plain, {name}: {difference:.1} dB (at least {least_db})");
        if difference <= least_db {
            failed.push(format!("{name}: {difference:.1} dB, {least_db} asked"));
        }
        camera(&mut app).remove::<Upscaling>();
        run(&mut app, 30);
    }
    assert!(failed.is_empty(), "{}", failed.join("; "));
}

/// How far the panel of [`what_moves_leaves_nothing_behind`] goes in a frame, in metres: six and a
/// half pixels of the picture, a fiftieth of its width. At 1600 pixels that is 32 a frame, more than
/// the fastest cart of the Proving Ground's range.
const STEP: f32 = 0.15;
/// How many frames it goes for: across most of the picture.
const STEPS: u32 = 30;

/// Where the dark panel is in `picture` and what is beside it, from the rows through its middle:
/// its first and last column, how bright the wall is where the panel has just been (the four steps
/// behind it) and where it has not been yet (the four steps ahead), and the darkest column of the
/// wall behind it, all as shares of white.
struct Moving {
    left: usize,
    right: usize,
    behind: f32,
    ahead: f32,
    darkest_behind: f32,
    /// How much its bars stand out from it: the spread of its columns' levels.
    detail: f32,
    /// Its columns' levels, from its first column.
    profile: Vec<f32>,
}

impl Moving {
    /// How far its bars are from `other`'s, column by column, as a share of how much `other`'s
    /// stand out: 0 where they are the same bars, about 1.4 where they are bars that have nothing
    /// to do with each other. The panel's edge is found to a column or two, so the two are laid
    /// on each other where they fit best within that.
    fn bars_off(&self, other: &Moving) -> f32 {
        let columns = self.profile.len().min(other.profile.len()) - 4;
        (0..=4)
            .flat_map(|shift| [(shift, 2), (2, shift)])
            .map(|(mine, theirs)| {
                let off = self.profile[mine..mine + columns]
                    .iter()
                    .zip(&other.profile[theirs..theirs + columns])
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f32>()
                    / columns as f32;
                off.sqrt() / other.detail
            })
            .fold(f32::MAX, f32::min)
    }
}

fn moving(picture: &[f32]) -> Moving {
    let (wide, high) = (SIZE.x as usize, SIZE.y as usize);
    let rows = high / 3..high * 2 / 3;
    let column = |x: usize| {
        rows.clone()
            .map(|y| picture[(y * wide + x) * 3..][..3].iter().sum::<f32>() / 3.0)
            .sum::<f32>()
            / rows.len() as f32
    };
    let columns: Vec<f32> = (0..wide).map(column).collect();
    let mut sorted = columns.clone();
    sorted.sort_by(f32::total_cmp);
    let wall = sorted[wide / 2];
    let dark = |x: &usize| columns[*x] < wall * 0.5;
    let left = (0..wide).find(dark).expect("the panel is in the picture");
    let right = (0..wide).rev().find(dark).unwrap();
    // A step in pixels: the wall is 5 m from a camera with Bevy's 45 degrees.
    let step = STEP / 5.0 * (high as f32 / 2.0) / (45f32.to_radians() / 2.0).tan();
    let reach = (step * 4.0) as usize;
    let mean = |range: std::ops::Range<usize>| {
        columns[range.clone()].iter().sum::<f32>() / range.len() as f32
    };
    let behind = left.saturating_sub(reach + 3)..left.saturating_sub(3);
    let inside = &columns[left + 2..right - 1];
    let level = inside.iter().sum::<f32>() / inside.len() as f32;
    let detail =
        (inside.iter().map(|v| (v - level).powi(2)).sum::<f32>() / inside.len() as f32).sqrt();
    Moving {
        profile: inside.to_vec(),
        detail,
        left,
        right,
        ahead: mean(right + 3..(right + reach + 3).min(wide)),
        darkest_behind: columns[behind.clone()]
            .iter()
            .copied()
            .fold(f32::MAX, f32::min),
        behind: mean(behind),
    }
}

/// How high the marker of [`mark`] is over the middle of the picture, in metres: above the panel,
/// inside the picture.
const MARKER_AT: f32 = 1.55;
/// The marker's first column in the picture that is taken of a crossing: where it is at step
/// [`STEPS`], 1 m right of the middle and 4.5 m from the camera.
const SHOWN: usize = 208;

/// The first column of the marker of [`mark`] in `picture`, if it is in it.
fn marked(picture: &[f32]) -> Option<usize> {
    let (wide, high) = (SIZE.x as usize, SIZE.y as usize);
    // The marker is 4.5 m from a camera with Bevy's 45 degrees, and a quarter of a metre high.
    let middle = high as f32 / 2.0 * (1.0 - MARKER_AT / (4.5 * (45f32.to_radians() / 2.0).tan()));
    let rows = middle as usize - 2..middle as usize + 3;
    let columns: Vec<f32> = (0..wide)
        .map(|x| {
            rows.clone()
                .map(|y| picture[(y * wide + x) * 3..][..3].iter().sum::<f32>() / 3.0)
                .sum::<f32>()
                / rows.len() as f32
        })
        .collect();
    let mut sorted = columns.clone();
    sorted.sort_by(f32::total_cmp);
    let wall = sorted[wide / 2];
    (0..wide).find(|x| columns[*x] < wall * 0.5)
}

/// What tells which frame a picture is of: see [`mark`].
struct Marker {
    marker: Entity,
    /// The camera that draws it.
    over: Entity,
    /// The first picture read back since it was emptied that has the marker at [`SHOWN`].
    taken: Arc<Mutex<Option<Vec<f32>>>>,
}

/// Puts a dark marker over the scene's wall, as wide as the panel that crosses it and as far away,
/// drawn on top of the picture by a second camera that nothing upscales, and keeps the picture
/// that shows it at [`SHOWN`].
///
/// A picture is read back some frames after it is drawn, and how many is the machine's business:
/// two on a quiet one, fifteen and then more than thirty on an RTX 4090 with a game running beside
/// the tests. "The picture after thirty steps" is then a picture of any step, or of none; the
/// tests that took it found the panel 100 columns from where it was, no blur on a blurred panel,
/// and bars that were off only because they were another step's. The marker is in the picture,
/// so the picture says itself which step it is of, and where the panel has to be in it.
///
/// For a camera with [`Hdr`], after it has it: the two share a main texture only as long as
/// everything about them is the same.
fn mark(app: &mut App) -> Marker {
    let target = camera(app).get::<RenderTarget>().unwrap().clone();
    let image = target.as_image().unwrap().clone();
    let taken = Arc::new(Mutex::new(None));
    let world = app.world_mut();
    let keep = taken.clone();
    world
        .spawn(Readback::texture(image))
        .observe(move |readback: On<ReadbackComplete>| {
            let mut taken = keep.lock().unwrap();
            if taken.is_some() {
                return;
            }
            let picture: Vec<f32> = readback
                .data
                .chunks(4)
                .flat_map(|t| [t[0], t[1], t[2]])
                .map(|v| f32::from(v) / 255.0)
                .collect();
            if marked(&picture) == Some(SHOWN) {
                *taken = Some(picture);
            }
        });
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(1.0, 0.25));
    let dark = material(
        world,
        StandardMaterial {
            unlit: true,
            ..Color::linear_rgb(0.001, 0.001, 0.001).into()
        },
    );
    let marker = world
        .spawn((
            Mesh3d(mesh),
            dark,
            RenderLayers::layer(1),
            // Out of the picture until something is crossing.
            Transform::from_xyz(-9.0, MARKER_AT, 1.5),
        ))
        .id();
    let over = world
        .spawn((
            Camera3d::default(),
            Camera {
                order: 1,
                clear_color: ClearColorConfig::None,
                ..default()
            },
            target,
            Hdr,
            Msaa::Off,
            Tonemapping::None,
            RenderLayers::layer(1),
            Transform::from_xyz(0.0, 0.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
        ))
        .id();
    Marker {
        marker,
        over,
        taken,
    }
}

impl Marker {
    /// A crossing, and the picture of its step [`STEPS`]: the marker goes from 3 m left of the
    /// middle, [`STEP`] a frame, and `go` takes the panel to where it is told (the step, and how
    /// far right of the middle that is). With `view` it is the two cameras that go the other way,
    /// past a marker and a panel that stay in the middle, and `go` is not asked.
    ///
    /// It goes on for as many steps again, out of the picture, and waits there for the picture
    /// to be read back: whatever is read back later is not at [`SHOWN`].
    fn cross(&self, app: &mut App, view: bool, mut go: impl FnMut(&mut App, u32, f32)) -> Vec<f32> {
        let at = |app: &mut App, entity: Entity, x: f32| {
            let mut entity = app.world_mut().entity_mut(entity);
            entity.get_mut::<Transform>().unwrap().translation.x = x;
        };
        *self.taken.lock().unwrap() = None;
        let end = Instant::now() + Duration::from_secs(60);
        for step in 0.. {
            let step = step.min(STEPS * 2);
            let x = -3.0 + step as f32 * STEP;
            if view {
                let camera = camera(app).id();
                at(app, camera, -x);
                at(app, self.over, -x);
                at(app, self.marker, 0.0);
            } else {
                at(app, self.marker, x);
                go(app, step, x);
            }
            run(app, 1);
            if step == STEPS * 2
                && let Some(picture) = self.taken.lock().unwrap().take()
            {
                return picture;
            }
            assert!(
                Instant::now() < end,
                "the picture of a crossing's step {STEPS} was never read back"
            );
        }
        unreachable!()
    }
}

/// What moves in [`what_moves`], and so whose motion vectors are tried: a thing's, the view's past
/// a thing that stands still, a skin's (the thing stays and its joint goes), a morph target's (the
/// thing stays and its vertices go).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mover {
    Panel,
    View,
    Skin,
    Morph,
}

/// The panel of [`what_moves`] and how to put it somewhere.
enum Moved {
    /// The entity that is moved: the panel, or the joint its meshes are skinned to.
    Entity(Entity),
    /// The meshes whose one morph target takes them from where they begin to where they end.
    Morphed(Vec<Entity>),
}

/// A dark panel crosses a white wall, a fixed step a frame, and the picture is taken while it is on
/// its way. Behind it the wall must be the wall again: what an upscaler gathers over frames is
/// brought along with what moves, by the motion vectors it is given, and let go of where the wall
/// is uncovered. The scenes of the other tests stand still, and so did everything this crate was
/// tried on until December 2026; an upscaler given the wrong motion, depth or exposure is right on
/// all of them and leaves a second outline here.
///
/// Three things are asked of the picture, each against the same crossing with no upscaler:
///
/// - The wall behind the panel is the wall ahead of it (nothing left behind).
/// - The panel is where it is and as wide as it is. Where it is, is told by a marker over it that
///   goes as it goes and that no upscaler touches ([`mark`]). A panel that is shown a frame late
///   is a step behind its marker, seven columns.
/// - Its bars are its bars. They are three pixels wide, one and a half of what is rendered at
///   Performance, so they are right only where the frames before were brought along rightly.
///
/// Every technique the machine runs is put to it (FSR 3.1 where its features are; XeSS, DLSS,
/// FSR 4 and MetalFX where the build has them and the GPU runs them), and with each, the four
/// ways Bevy has of making a motion vector: the panel moving ([`Mover::Panel`]), the view moving
/// past it ([`Mover::View`]), the joint it is skinned to ([`Mover::Skin`]) and a morph target
/// ([`Mover::Morph`]).
///
/// FSR 3.1 on an RTX 4090 (Vulkan and DirectX 12), Quality and Performance: nothing behind
/// (0.0%), the bars 0.45 to 0.57 off. XeSS: 0.5 to 1.7% in the darkest column at Quality, 2.6 to
/// 7.6% at Performance, and not the same in two runs. With `UPSCALER_TEST_NO_MOTION` set the
/// panel is a new entity every frame and has no motion vectors of its own, which is how to see
/// that the test can fail: the bars are 0.82 to 1.23 off, and in one run of three a column
/// behind the panel was 36% darker than the wall.
///
/// The morph target found its first fault the day it was added: on DirectX 12 the panel did not
/// morph at all (CHALLENGES.md, P18).
fn what_moves(mover: Mover) {
    // Not `gpu()`: that is a GPU FSR 3.1 runs on, and the others are tried where it does not.
    if any_gpu().is_none() {
        return;
    }
    let (observed, mut app) = app_with_everything();
    let empty = plain(&mut app);
    camera(&mut app).insert(Hdr);
    let marker = mark(&mut app);
    let world = app.world_mut();
    let wall = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(20.0, 12.0));
    // The panel and its bars, each at `offset` from the panel's middle. A skinned mesh and a
    // morphed one are drawn where their vertices are taken to, so the offset is in the vertices.
    let part = |world: &mut World, wide: f32, offset: Vec3| {
        use bevy::mesh::VertexAttributeValues;
        use bevy::mesh::morph::MorphAttributes;

        let mut mesh = Rectangle::new(wide, 2.4).mesh().build();
        let vertices = mesh.count_vertices();
        match mover {
            Mover::Panel | Mover::View => {}
            Mover::Skin => {
                mesh = mesh.translated_by(offset);
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_JOINT_INDEX,
                    VertexAttributeValues::Uint16x4(vec![[0; 4]; vertices]),
                );
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_JOINT_WEIGHT,
                    vec![[1.0_f32, 0.0, 0.0, 0.0]; vertices],
                );
            }
            Mover::Morph => {
                mesh = mesh.translated_by(offset);
                let across = Vec3::X * STEP * STEPS as f32;
                mesh.set_morph_targets(vec![
                    MorphAttributes::new(across, Vec3::ZERO, Vec3::ZERO);
                    vertices
                ]);
            }
        }
        world.resource_mut::<Assets<Mesh>>().add(mesh)
    };
    const BARS: [f32; 6] = [-0.35, -0.21, -0.07, 0.07, 0.21, 0.35];
    let panel = part(world, 1.0, Vec3::ZERO);
    let bars = BARS.map(|x| part(world, 0.07, Vec3::new(x, 0.0, 0.01)));
    let bind = world
        .resource_mut::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>()
        .add(vec![Mat4::IDENTITY]);
    // Nothing here is lit: the test is of where things are, and a lit wall is not one level.
    // With Bevy's `dfg_lut`, which every application has and this crate's tests had not until
    // 12 December, ambient light falls off from the middle of a flat wall, and "the wall behind
    // the panel is the wall ahead of it" was 0.0106 out against a bound of 0.01 with no upscaler
    // at all: the test failed in every build of the whole workspace and passed in this crate's
    // own. The levels are those the lit scene had: the wall at 0.73 of white as it is shown.
    let flat = |world: &mut World, level: f32| {
        material(
            world,
            StandardMaterial {
                unlit: true,
                ..Color::linear_rgb(level, level, level).into()
            },
        )
    };
    let white = flat(world, 0.49);
    let dark = flat(world, 0.001);
    let start = if mover == Mover::View { 0.0 } else { -3.0 };
    // Grey, so that a bar is still "the panel" to what looks for it, and three pixels wide: one
    // and a half of the pixels that are rendered at Performance, which only the frames before
    // can make three of.
    let grey = flat(world, 0.025);
    world.spawn((Mesh3d(wall), white, Transform::from_xyz(0.0, 0.0, 1.0)));
    // The panel and its bars. In the test it is one entity that is moved. For trying the test
    // itself (`UPSCALER_TEST_NO_MOTION`) it is a new one every frame: it has no frame before, so
    // no motion of its own, which is what wrong motion vectors come to.
    let build = move |world: &mut World, x: f32| {
        use bevy::camera::visibility::NoFrustumCulling;
        use bevy::mesh::morph::MeshMorphWeights;
        use bevy::mesh::skinning::SkinnedMesh;

        let at = Transform::from_xyz(x, 0.0, 1.5);
        let parts = std::iter::once((&panel, &dark)).chain(bars.iter().map(|bar| (bar, &grey)));
        match mover {
            Mover::Panel | Mover::View => Moved::Entity(
                world
                    .spawn((Mesh3d(panel.clone()), dark.clone(), at))
                    .with_children(|panel| {
                        for (bar, x) in bars.iter().zip(BARS) {
                            panel.spawn((
                                Mesh3d(bar.clone()),
                                grey.clone(),
                                Transform::from_xyz(x, 0.0, 0.01),
                            ));
                        }
                    })
                    .id(),
            ),
            Mover::Skin => {
                let joint = world.spawn(at).id();
                for (mesh, material) in parts {
                    world.spawn((
                        Mesh3d(mesh.clone()),
                        material.clone(),
                        SkinnedMesh {
                            inverse_bindposes: bind.clone(),
                            joints: vec![joint],
                        },
                        // Its bounds are those of the mesh, which is not where the joint has it.
                        NoFrustumCulling,
                    ));
                }
                Moved::Entity(joint)
            }
            Mover::Morph => Moved::Morphed(
                parts
                    .map(|(mesh, material)| {
                        world
                            .spawn((
                                Mesh3d(mesh.clone()),
                                material.clone(),
                                at,
                                MeshMorphWeights::Value { weights: vec![0.0] },
                                NoFrustumCulling,
                            ))
                            .id()
                    })
                    .collect(),
            ),
        }
    };
    let current = std::cell::RefCell::new(build(app.world_mut(), start));
    run_until(&mut app, "the scene", |picture| !same(picture, &empty));
    settle(&mut app);
    let still = std::env::var_os("UPSCALER_TEST_NO_MOTION").is_some();
    let crossing = |app: &mut App| {
        use bevy::mesh::morph::MeshMorphWeights;

        marker.cross(app, mover == Mover::View, |app, step, x| {
            if still && mover == Mover::Panel {
                if let Moved::Entity(panel) = *current.borrow() {
                    app.world_mut().entity_mut(panel).despawn();
                }
                *current.borrow_mut() = build(app.world_mut(), x);
                return;
            }
            match &*current.borrow() {
                Moved::Entity(moved) => {
                    let mut moved = app.world_mut().entity_mut(*moved);
                    moved.get_mut::<Transform>().unwrap().translation.x = x;
                }
                Moved::Morphed(meshes) => {
                    for mesh in meshes {
                        app.world_mut()
                            .entity_mut(*mesh)
                            .insert(MeshMorphWeights::Value {
                                weights: vec![step as f32 / STEPS as f32],
                            });
                    }
                }
            }
        })
    };
    let picture = crossing(&mut app);
    dump(&format!("moving-{mover:?}-plain"), &picture);
    let plain = moving(&picture);
    assert!(
        plain.left.abs_diff(SHOWN) <= 1,
        "without an upscaler the panel is at its marker: column {} and {SHOWN}",
        plain.left
    );
    // Without an upscaler the wall behind is the wall ahead, and the panel is as wide as it is.
    let wide = (plain.right - plain.left + 1) as f32;
    assert!(
        (plain.behind - plain.ahead).abs() < 0.01,
        "the wall is even without an upscaler: {} {}",
        plain.behind,
        plain.ahead
    );

    let mut failed = Vec::new();
    for (technique, name) in techniques(&app, &format!("what moves ({mover:?})")) {
        for quality in [UpscalingQuality::Quality, UpscalingQuality::Performance] {
            *observed.0.lock().unwrap() = None;
            camera(&mut app).insert(Upscaling {
                technique,
                quality,
                ..default()
            });
            run_until(&mut app, "it is upscaled", |_| {
                observed.0.lock().unwrap().is_some()
            });
            settle(&mut app);
            run(&mut app, 60);
            let picture = crossing(&mut app);
            dump(&format!("moving-{mover:?}-{name}-{quality:?}"), &picture);
            let upscaled = moving(&picture);
            let now_wide = (upscaled.right - upscaled.left + 1) as f32;
            let left_behind = (upscaled.ahead - upscaled.behind) / upscaled.ahead;
            let worst = (upscaled.ahead - upscaled.darkest_behind) / upscaled.ahead;
            let bars_off = upscaled.bars_off(&plain);
            eprintln!(
                "what moves ({mover:?}), {name} {quality:?}: left behind {:.1}% of the wall's level \
                 (darkest column {:.1}%), the panel {now_wide} columns wide against {wide}, at column \
                 {} with its marker at {SHOWN}; {:.0}% of its bars' contrast, the bars {bars_off:.2} off; the wall \
                 at {:.2} of white",
                left_behind * 100.0,
                worst * 100.0,
                upscaled.left,
                upscaled.detail / plain.detail * 100.0,
                upscaled.ahead,
            );
            for (holds, what) in [
                (
                    left_behind.abs() < 0.03,
                    format!(
                        "the wall behind the panel is {:.1}% off the wall ahead of it",
                        left_behind * 100.0
                    ),
                ),
                (
                    worst < 0.10,
                    format!(
                        "a column behind the panel is {:.1}% darker than the wall",
                        worst * 100.0
                    ),
                ),
                (
                    (now_wide - wide).abs() <= wide * 0.25,
                    format!("the panel is {now_wide} columns wide, {wide} without an upscaler"),
                ),
                (
                    bars_off < 0.7,
                    format!("the panel's bars are {bars_off:.2} off those without an upscaler"),
                ),
                // Half a step: a panel shown a frame late is a whole one behind.
                (
                    upscaled.left.abs_diff(SHOWN) <= 3,
                    format!(
                        "the panel is at column {}, its marker at {SHOWN}",
                        upscaled.left
                    ),
                ),
            ] {
                if !holds {
                    failed.push(format!("{name} {quality:?} ({mover:?}): {what}"));
                }
            }
            camera(&mut app).remove::<Upscaling>();
            run(&mut app, 30);
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("; "));
}

#[test]
fn what_moves_leaves_nothing_behind() {
    what_moves(Mover::Panel);
}

/// The same with the view going past a panel that stands still: every pixel of the picture moves,
/// by the camera's motion and not a thing's.
#[test]
fn a_view_that_moves_leaves_nothing_behind() {
    what_moves(Mover::View);
}

/// The same with a panel that is skinned to a joint, and the joint going across: the panel's own
/// place never changes, so its motion is only in what the skin makes of its vertices, this frame
/// and the one before. A character is this, and the flag of the Proving Ground's range.
#[test]
fn a_skin_that_moves_leaves_nothing_behind() {
    what_moves(Mover::Skin);
}

/// The same with a panel taken across by a morph target: its motion is in the weights, this
/// frame's and the one before's. A figure animated by morph targets is this.
#[test]
fn a_morph_that_moves_leaves_nothing_behind() {
    what_moves(Mover::Morph);
}

/// Bevy's motion blur under an upscaler: it smears each pixel along its motion vector, which it
/// reads, with the depth, from the prepass of a view drawn below its textures' size, in a pass
/// that runs on the upscaled picture. A dark panel crosses a wall; with motion blur its edges are
/// ramps as long as its step, and they have to be there, and at the panel, upscaled or not.
#[test]
fn what_moves_is_blurred_where_it_is() {
    use bevy::post_process::motion_blur::MotionBlur;

    if any_gpu().is_none() {
        return;
    }
    let (observed, mut app) = app_with_everything();
    let empty = plain(&mut app);
    camera(&mut app).insert((Hdr, DepthPrepass, MotionVectorPrepass));
    let marker = mark(&mut app);
    let world = app.world_mut();
    let wall = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(20.0, 12.0));
    let panel = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(1.0, 2.4));
    let flat = |world: &mut World, level: f32| {
        material(
            world,
            StandardMaterial {
                unlit: true,
                ..Color::linear_rgb(level, level, level).into()
            },
        )
    };
    let white = flat(world, 0.49);
    let dark = flat(world, 0.001);
    world.spawn((Mesh3d(wall), white, Transform::from_xyz(0.0, 0.0, 1.0)));
    let panel = world
        .spawn((Mesh3d(panel), dark, Transform::from_xyz(-3.0, 0.0, 1.5)))
        .id();
    run_until(&mut app, "the scene", |picture| !same(picture, &empty));
    settle(&mut app);
    // How many columns of the picture's middle rows are neither the panel nor the wall: its
    // edges, as wide as they are drawn.
    let ramp = |app: &mut App| {
        let picture = marker.cross(app, false, |app, _, x| {
            let mut panel = app.world_mut().entity_mut(panel);
            panel.get_mut::<Transform>().unwrap().translation.x = x;
        });
        let (wide, high) = (SIZE.x as usize, SIZE.y as usize);
        let rows = high / 3..high * 2 / 3;
        let columns: Vec<f32> = (0..wide)
            .map(|x| {
                rows.clone()
                    .map(|y| picture[(y * wide + x) * 3..][..3].iter().sum::<f32>() / 3.0)
                    .sum::<f32>()
                    / rows.len() as f32
            })
            .collect();
        let mut sorted = columns.clone();
        sorted.sort_by(f32::total_cmp);
        let (panel, wall) = (sorted[0], sorted[wide / 2]);
        let between =
            |v: &&f32| **v > panel + (wall - panel) * 0.2 && **v < panel + (wall - panel) * 0.8;
        columns.iter().filter(between).count()
    };
    let sharp = ramp(&mut app);
    camera(&mut app).insert(MotionBlur {
        shutter_angle: 1.0,
        samples: 4,
    });
    settle(&mut app);
    run(&mut app, 30);
    let blurred = ramp(&mut app);
    eprintln!("motion blur: the panel's edges are {sharp} columns without it, {blurred} with it");
    assert!(
        blurred >= sharp + 3,
        "there is motion blur: {sharp} {blurred}"
    );
    let mut failed = Vec::new();
    for (technique, name) in techniques(&app, "motion blur") {
        *observed.0.lock().unwrap() = None;
        camera(&mut app).insert(Upscaling {
            technique,
            quality: UpscalingQuality::Performance,
            ..default()
        });
        run_until(&mut app, "it is upscaled", |_| {
            observed.0.lock().unwrap().is_some()
        });
        settle(&mut app);
        run(&mut app, 60);
        let upscaled = ramp(&mut app);
        eprintln!("motion blur, {name} at Performance: the panel's edges are {upscaled} columns");
        if upscaled * 2 < sharp + blurred || upscaled > blurred * 2 {
            failed.push(format!(
                "{name}: upscaled, the edges are {upscaled} columns; {blurred} at full \
                 resolution, {sharp} unblurred"
            ));
        }
        camera(&mut app).remove::<Upscaling>();
        run(&mut app, 30);
    }
    assert!(failed.is_empty(), "{}", failed.join("; "));
}

/// Brushed metal: a material with anisotropy has a highlight drawn out across its brushing, and
/// is not white wherever a lamp reaches it. In Bevy 0.20.1 it was, without the
/// `pbr_anisotropy_texture` feature and, with it or without, on a camera with a normal prepass:
/// the brushing's direction was not worked out, and the lighting divided by it (CHALLENGES.md,
/// P22). Nothing of this crate is in the picture; it is here because this is
/// where a picture can be taken, and a game's metals are part of what an upscaler is given.
#[test]
fn brushed_metal_is_not_white() {
    if gpu().is_none() {
        return;
    }
    let mut app = app(Observed::default(), true);
    let empty = plain(&mut app);
    camera(&mut app).insert(Hdr);
    let world = app.world_mut();
    let wall = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(20.0, 12.0));
    let grey = material(world, Color::srgb(0.3, 0.3, 0.3).into());
    world.spawn((Mesh3d(wall), grey, Transform::from_xyz(0.0, 0.0, 1.0)));
    let mut ball = Sphere::new(0.6).mesh().uv(48, 24);
    ball.generate_tangents().unwrap();
    let ball = world.resource_mut::<Assets<Mesh>>().add(ball);
    for (x, strength) in [(-2.1, 0.0), (-0.7, 0.5), (0.7, 1.0), (2.1, 1.0)] {
        let metal = material(
            world,
            StandardMaterial {
                metallic: 1.0,
                perceptual_roughness: 0.35,
                anisotropy_strength: strength,
                anisotropy_rotation: if x > 2.0 { 1.5708 } else { 0.0 },
                ..Color::srgb(0.8, 0.8, 0.85).into()
            },
        );
        world.spawn((
            Mesh3d(ball.clone()),
            metal,
            Transform::from_xyz(x, 0.0, 2.0),
        ));
    }
    world.spawn((
        PointLight {
            intensity: 400_000.0,
            range: 30.0,
            ..default()
        },
        Transform::from_xyz(0.0, 3.0, 5.0),
    ));
    run_until(&mut app, "the scene", |picture| !same(picture, &empty));
    settle(&mut app);
    // Four balls cover a quarter of the picture, and the lamp reaches the half of each that
    // faces it: an eighth of the picture was white. A highlight is a hundredth.
    let white = |picture: &[f32]| {
        picture
            .chunks(3)
            .filter(|pixel| pixel.iter().all(|v| *v > 0.98))
            .count() as f32
            / (picture.len() / 3) as f32
    };
    let picture = run(&mut app, 60);
    dump("brushed", &picture);
    let plain = white(&picture);
    // And with a normal prepass, which every camera with ambient occlusion has: Bevy then
    // left the brushing's direction out a second way.
    camera(&mut app).insert((DepthPrepass, bevy::core_pipeline::prepass::NormalPrepass));
    settle(&mut app);
    let picture = run(&mut app, 60);
    dump("brushed-prepass", &picture);
    let with_prepass = white(&picture);
    eprintln!(
        "brushed metal: {:.1}% of the picture is white, {:.1}% with a normal prepass",
        plain * 100.0,
        with_prepass * 100.0
    );
    for white in [plain, with_prepass] {
        assert!(white > 0.0005, "there are highlights: {white}");
        assert!(
            white < 0.03,
            "{:.1}% of the picture is white",
            white * 100.0
        );
    }
}

fn material(world: &mut World, material: StandardMaterial) -> MeshMaterial3d<StandardMaterial> {
    MeshMaterial3d(
        world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(material),
    )
}

#[test]
fn lights_stay_where_they_are() {
    upscaled_as_plain(30.0, |world, wall| {
        let white = material(world, Color::WHITE.into());
        world.spawn((Mesh3d(wall), white, Transform::from_xyz(0.0, 0.0, 1.0)));
        // Each reaches no farther than its part of the picture.
        for (x, y, color) in [
            (-2.8, 1.3, Color::srgb(1.0, 0.2, 0.2)),
            (2.8, 1.3, Color::srgb(0.2, 1.0, 0.2)),
            (-2.8, -1.3, Color::srgb(0.2, 0.2, 1.0)),
            (2.8, -1.3, Color::WHITE),
        ] {
            world.spawn((
                PointLight {
                    intensity: 300_000.0,
                    range: 1.6,
                    color,
                    ..default()
                },
                Transform::from_xyz(x, y, 2.0),
            ));
        }
    });
}

#[test]
fn what_is_transmissive_stays_where_it_is() {
    use bevy::pbr::ScreenSpaceTransmission;

    upscaled_as_plain(30.0, |world, wall| {
        let camera = world.resource::<scene::Camera3dEntity>().0;
        world
            .entity_mut(camera)
            .insert(ScreenSpaceTransmission::default());
        let behind = material(
            world,
            StandardMaterial {
                unlit: true,
                ..Color::srgb(0.9, 0.8, 0.2).into()
            },
        );
        world.spawn((
            Mesh3d(wall.clone()),
            behind,
            Transform::from_xyz(0.0, 0.0, 1.0),
        ));
        let glass = material(
            world,
            StandardMaterial {
                base_color: Color::srgb(0.2, 0.9, 0.4),
                specular_transmission: 1.0,
                perceptual_roughness: 0.0,
                reflectance: 0.0,
                ior: 1.0,
                ..default()
            },
        );
        // To the right and below: outside of the corner that is drawn.
        world.spawn((
            Mesh3d(wall),
            glass,
            Transform::from_xyz(2.0, -0.8, 2.0).with_scale(Vec3::new(0.15, 0.15, 1.0)),
        ));
    });
}

/// Bevy's depth of field under an upscaler: it blurs by how far a thing is from what is in focus,
/// so it reads the depth of a view that is drawn below its textures' size, and its blur is so many
/// pixels wide.
#[test]
fn what_is_out_of_focus_stays_where_it_is() {
    use bevy::post_process::dof::{DepthOfField, DepthOfFieldMode};

    // 38 dB on an RTX 4090 (Vulkan). 31.5 while the blur was somewhere else (CHALLENGES.md,
    // P19): out of focus is a small part of this picture, and the bar is between the two.
    upscaled_as_plain(35.0, |world, wall| {
        let camera = world.resource::<scene::Camera3dEntity>().0;
        // In focus at the wall, five metres off; the cubes a metre and a half from the view are
        // not.
        world.entity_mut(camera).insert(DepthOfField {
            mode: DepthOfFieldMode::Gaussian,
            focal_distance: 5.0,
            aperture_f_stops: 0.1,
            ..default()
        });
        let flat = |world: &mut World, color: Color| {
            material(
                world,
                StandardMaterial {
                    unlit: true,
                    ..color.into()
                },
            )
        };
        let behind = flat(world, Color::srgb(0.5, 0.5, 0.55));
        world.spawn((Mesh3d(wall), behind, Transform::from_xyz(0.0, 0.0, 1.0)));
        let cube = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::from_length(0.25));
        for (x, y, color) in [
            (-0.7, 0.3, Color::srgb(0.9, 0.3, 0.2)),
            (0.6, -0.3, Color::srgb(0.2, 0.8, 0.3)),
            (0.9, 0.35, Color::srgb(0.9, 0.8, 0.2)),
        ] {
            let near = flat(world, color);
            world.spawn((Mesh3d(cube.clone()), near, Transform::from_xyz(x, y, 4.5)));
        }
    });
}

/// Bevy's fog with depth under an upscaler: it marches from the view to the depth of each pixel,
/// through the sun's shadow map, a few steps that are jittered from frame to frame.
#[test]
fn fog_with_depth_stays_where_it_is() {
    use bevy::light::{FogVolume, VolumetricFog, VolumetricLight};

    upscaled_as_plain(30.0, |world, wall| {
        let camera = world.resource::<scene::Camera3dEntity>().0;
        world.entity_mut(camera).insert(VolumetricFog {
            ambient_intensity: 0.0,
            ..default()
        });
        let white = material(world, Color::srgb(0.6, 0.6, 0.6).into());
        world.spawn((
            Mesh3d(wall),
            white.clone(),
            Transform::from_xyz(0.0, 0.0, 1.0),
        ));
        // The sun from the upper left, through a row of slats: shafts in the fog and their
        // shadow on the wall.
        world.spawn((
            DirectionalLight {
                illuminance: 1_500.0,
                shadow_maps_enabled: true,
                ..default()
            },
            VolumetricLight,
            Transform::from_xyz(-4.0, 3.0, 6.0).looking_at(Vec3::new(0.0, 0.0, 1.0), Vec3::Y),
        ));
        let slat = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::new(0.3, 4.0, 0.05));
        for x in -3..3 {
            world.spawn((
                Mesh3d(slat.clone()),
                white.clone(),
                Transform::from_xyz(x as f32 * 0.8 - 1.0, 0.5, 3.0),
            ));
        }
        world.spawn((
            FogVolume {
                density_factor: 0.1,
                ..default()
            },
            Transform::from_xyz(0.0, 0.0, 3.0).with_scale(Vec3::new(12.0, 8.0, 5.0)),
        ));
    });
}

/// Bevy's decals under an upscaler: a forward decal finds the surface it lies on from the depth
/// of the pixel it covers.
#[test]
fn a_decal_stays_where_it_is() {
    use bevy::pbr::decal::{ForwardDecal, ForwardDecalMaterial, ForwardDecalMaterialExt};

    upscaled_as_plain(30.0, |world, wall| {
        let camera = world.resource::<scene::Camera3dEntity>().0;
        world.entity_mut(camera).insert(DepthPrepass);
        let behind = material(
            world,
            StandardMaterial {
                unlit: true,
                ..Color::srgb(0.5, 0.5, 0.55).into()
            },
        );
        world.spawn((Mesh3d(wall), behind, Transform::from_xyz(0.0, 0.0, 1.0)));
        let mark = world
            .resource_mut::<Assets<ForwardDecalMaterial<StandardMaterial>>>()
            .add(ForwardDecalMaterial {
                base: StandardMaterial {
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    ..Color::srgb(0.9, 0.2, 0.1).into()
                },
                extension: ForwardDecalMaterialExt {
                    depth_fade_factor: 1.0,
                },
            });
        // To the right and below, as the glass is: outside of the corner that is drawn. The
        // decal's square lies in its own ground; stood up, it faces the view.
        world.spawn((
            ForwardDecal,
            MeshMaterial3d(mark),
            Transform::from_xyz(1.6, -0.8, 1.1)
                .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2))
                .with_scale(Vec3::splat(1.2)),
        ));
    });
}

/// How far across a side of the folded screen of [`ambient_occlusion_stays_where_it_is`] is, in
/// metres: ten pixels of the picture, five of what is rendered at Performance.
const FOLD: f32 = 0.25;

/// Ambient occlusion is a small part of the picture, so it is compared alone: the picture with it
/// minus the picture without, at full resolution and upscaled.
#[test]
fn ambient_occlusion_stays_where_it_is() {
    use bevy::pbr::ScreenSpaceAmbientOcclusion;

    if gpu().is_none() {
        return;
    }
    let observed = Observed::default();
    let mut app = app(observed.clone(), true);
    let empty = plain(&mut app);
    camera(&mut app).insert((
        Hdr,
        AmbientLight {
            brightness: 4_000.0,
            ..default()
        },
    ));
    let world = app.world_mut();
    let wall = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(20.0, 12.0));
    let side = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(FOLD * std::f32::consts::SQRT_2, 2.4));
    // Grey. On white, Bevy gives most of the occlusion back for the light that goes to and fro
    // in a crease (half occluded comes out a tenth darker), which left this test two or three
    // steps of the eight bits the picture is read back in until 12 December: the rounding of the
    // picture, and no measure of anything.
    let grey = material(world, Color::linear_rgb(0.2, 0.2, 0.2).into());
    world.spawn((
        Mesh3d(wall),
        grey.clone(),
        Transform::from_xyz(0.0, 0.0, 1.0),
    ));
    // A folded screen in front of the wall: sides a quarter of a metre across, turned an eighth
    // to the left and to the right in turn, so that they meet in ridges and in creases. Every
    // side faces the view, so what is in a crease is there in the depth buffer and dark by any
    // reckoning. Open wall beside it, above and below, and the dark it casts on that.
    for fold in -6..10 {
        let turn = if fold % 2 == 0 { 1.0 } else { -1.0 };
        world.spawn((
            Mesh3d(side.clone()),
            grey.clone(),
            Transform::from_xyz(fold as f32 * FOLD, 0.0, 1.0 + FOLD)
                .with_rotation(Quat::from_rotation_y(turn * std::f32::consts::FRAC_PI_4)),
        ));
    }
    run_until(&mut app, "the scene", |picture| !same(picture, &empty));
    settle(&mut app);
    let occlusion = |app: &mut App| {
        camera(app).remove::<ScreenSpaceAmbientOcclusion>();
        settle(app);
        let without = run(app, 60);
        camera(app).insert(ScreenSpaceAmbientOcclusion::default());
        settle(app);
        let with = run(app, 60);
        with.iter()
            .zip(&without)
            .map(|(a, b)| b - a)
            .collect::<Vec<_>>()
    };
    // What is occlusion in such a picture: more than two steps of the eight bits it is read
    // back in. Below that it is the rounding of a picture that differs by less than a step all
    // over (with ambient occlusion the surface's direction comes from the prepass, a little
    // coarser), which shows as rings of one step where a lit wall's level crosses from one to
    // the next. Counted in, that was most of the sum while the scene was white.
    let dark = |picture: Vec<f32>| -> Vec<f32> {
        picture
            .into_iter()
            .map(|v| if v.abs() > 2.5 / 255.0 { v } else { 0.0 })
            .collect()
    };
    let raw = occlusion(&mut app);
    dump("ao-plain", &raw);
    let plain = dark(raw);
    let strength = plain.iter().sum::<f32>() / plain.len() as f32;
    // Over the whole picture, a third of which is the screen: 0.024 on an RTX 4090 (Vulkan).
    assert!(strength > 0.01, "there is occlusion: {strength}");
    camera(&mut app).insert(fsr(UpscalingQuality::Performance));
    run_until(&mut app, "it is upscaled", |_| {
        observed.0.lock().unwrap().is_some()
    });
    settle(&mut app);
    run(&mut app, 60);
    let raw = occlusion(&mut app);
    dump("ao-upscaled", &raw);
    let upscaled = dark(raw);
    // How much of it is somewhere else, or not there at all, and how much there is of it.
    let wrong = upscaled
        .iter()
        .zip(&plain)
        .map(|(a, b)| (a - b).abs())
        .sum::<f32>()
        / plain.iter().map(|v| v.abs()).sum::<f32>();
    let amount = upscaled.iter().sum::<f32>() / plain.iter().sum::<f32>();
    eprintln!(
        "ambient occlusion: {wrong:.2} of it wrong, {amount:.2} of the amount, strength {strength:.4}"
    );
    // 0.17 and 0.89 on an RTX 4090 (Vulkan, DirectX 12): the creases are five pixels of what is rendered.
    assert!(
        (0.7..1.3).contains(&amount),
        "{amount} of the occlusion is there"
    );
    assert!(wrong < 0.5, "{wrong} of the occlusion is wrong");
}

/// Writes `picture` (RGB, may be negative; brightness is relative to its largest value) as a PPM
/// into the directory `$UPSCALER_TEST_DUMP`, if that is set, to look at what a test compared.
fn dump(name: &str, picture: &[f32]) {
    let Some(dir) = std::env::var_os("UPSCALER_TEST_DUMP") else {
        return;
    };
    let max = picture.iter().fold(1e-6_f32, |m, v| m.max(v.abs()));
    let mut bytes = format!("P6 {} {} 255\n", SIZE.x, SIZE.y).into_bytes();
    bytes.extend(
        picture
            .iter()
            .map(|v| ((v.abs() / max).sqrt() * 255.0) as u8),
    );
    let path = std::path::Path::new(&dir).join(format!("{name}.ppm"));
    std::fs::write(&path, bytes).unwrap();
    eprintln!("wrote {}", path.display());
}
