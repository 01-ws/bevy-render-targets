//! Ambient occlusion against an answer that is known.
//!
//! Every other check of the four techniques is a picture someone looked at, or a comparison with
//! a ray-traced picture of the Bistro. Here the scene is one whose occlusion can be written down:
//! a folded screen, sides at right angles to each other. A point on a side, `e` from the crease,
//! has the other side of that crease in a share `(1 - e / sqrt(e² + L²)) / 2` of the light it
//! would have in the open (cosine-weighted; `L` is how far across a side is), and nothing else in
//! the way: a half at the crease, 0.146 at the ridge, 0.293 over the whole of a side.
//!
//! What each technique shows of it on an RTX 4090 (Vulkan), as the share of its light a place
//! keeps, with the answer as Bevy would show it (it gives some occlusion back for the light that
//! goes to and fro between the sides):
//!
//! | | Open wall | A side | A crease | A ridge |
//! | --- | --- | --- | --- | --- |
//! | The answer | 1.000 | 0.746 | 0.551 | 0.876 |
//! | CORTAO | 1.000 | 0.704 | 0.527 | 0.839 |
//! | HBAO | 1.000 | 0.773 | 0.653 | 0.882 |
//! | Bevy VBAO | 0.992 | 0.845 | 0.711 | 0.934 |
//! | CACAO | 1.000 | 0.88 to 0.89 | 0.75 to 0.78 | 0.95 |
//!
//! The same under DirectX 12. CACAO is the only one that is not the same in two runs.

#[path = "../../bevy_upscalers/tests/common/scene.rs"]
mod scene;

use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy_render_targets::{AoTechnique, RenderExtrasPlugin, RenderExtrasPrePlugin, RenderFeatures};
use scene::{camera, plain, run, run_until, settle, SIZE};

/// How far across a side of the screen is, seen from the front, in metres: ten pixels.
const FOLD: f32 = 0.25;
/// The colour of everything, as a share of the light that falls on it.
const GREY: f32 = 0.2;

/// Whether there is a GPU to draw on. `bevy_upscalers_REQUIRE_GPU=1` makes none a failure.
fn gpu() -> bool {
    let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = backends;
    let instance = wgpu::Instance::new(descriptor);
    let found = pollster::block_on(instance.enumerate_adapters(backends));
    if found.is_empty() {
        assert!(
            std::env::var_os("bevy_upscalers_REQUIRE_GPU").is_none(),
            "no GPU to test on"
        );
        eprintln!("skipped, no GPU to test on");
    }
    !found.is_empty()
}

/// What Bevy shows of a visibility on a surface of colour `albedo`: it gives some of the
/// occlusion back for the light that goes to and fro (`ssao_multibounce` in `bevy_pbr`).
fn shown(visibility: f32, albedo: f32) -> f32 {
    let a = 2.0404 * albedo - 0.3324;
    let b = -4.7951 * albedo + 0.6417;
    let c = 2.7552 * albedo + 0.6903;
    let x = visibility;
    x.max(((x * a + b) * x + c) * x)
}

/// The picture's middle rows, column by column, in linear light.
fn columns(picture: &[f32]) -> Vec<f32> {
    let (wide, high) = (SIZE.x as usize, SIZE.y as usize);
    let rows = high * 2 / 5..high * 3 / 5;
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    (0..wide)
        .map(|x| {
            rows.clone()
                .map(|y| {
                    picture[(y * wide + x) * 3..][..3]
                        .iter()
                        .map(|v| linear(*v))
                        .sum::<f32>()
                        / 3.0
                })
                .sum::<f32>()
                / rows.len() as f32
        })
        .collect()
}

/// The column a point of the scene is drawn in: the view is at 6 m, 45 degrees high.
fn column(x: f32, z: f32) -> f32 {
    let focal = SIZE.y as f32 / 2.0 / (45f32.to_radians() / 2.0).tan();
    SIZE.x as f32 / 2.0 + focal * x / (6.0 - z)
}

#[test]
fn occlusion_in_a_crease_is_what_it_is() {
    if !gpu() {
        return;
    }
    let mut app = scene::app_with(
        RenderPlugin::default(),
        RenderExtrasPrePlugin,
        RenderExtrasPlugin,
    );
    let empty = plain(&mut app);
    let off = RenderFeatures {
        ao: AoTechnique::Off,
        ..default()
    };
    camera(&mut app).insert((
        off.clone(),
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
        .add(Rectangle::new(FOLD * std::f32::consts::SQRT_2, 6.0));
    // No specular light: what is shown is the diffuse light and what occludes it.
    let grey = MeshMaterial3d(world.resource_mut::<Assets<StandardMaterial>>().add(
        StandardMaterial {
            reflectance: 0.0,
            perceptual_roughness: 1.0,
            ..Color::linear_rgb(GREY, GREY, GREY).into()
        },
    ));
    world.spawn((
        Mesh3d(wall),
        grey.clone(),
        Transform::from_xyz(0.0, 0.0, 1.0),
    ));
    // Sides turned an eighth to the left and to the right in turn, from top to bottom of the
    // picture: creases at the even folds' right edges, ridges at their left. Open wall to the
    // left of the screen.
    for fold in -4..14 {
        let turn = if fold % 2 == 0 { 1.0 } else { -1.0 };
        world.spawn((
            Mesh3d(side.clone()),
            grey.clone(),
            Transform::from_xyz(fold as f32 * FOLD, 0.0, 1.0 + FOLD)
                .with_rotation(Quat::from_rotation_y(turn * std::f32::consts::FRAC_PI_4)),
        ));
    }
    run_until(&mut app, "the scene", |picture| {
        scene::psnr_of(picture, &empty) < 24.0
    });
    settle(&mut app);
    let without = columns(&run(&mut app, 60));

    // The folds in the middle of the picture, away from the screen's ends.
    let folds = [-2, 0, 2];
    let crease = |fold: i32| column((fold as f32 + 0.5) * FOLD, 1.0 + FOLD / 2.0);
    let ridge = |fold: i32| column((fold as f32 - 0.5) * FOLD, 1.0 + FOLD * 1.5);
    let mut failed = Vec::new();
    for technique in [
        AoTechnique::BevyVbao,
        AoTechnique::Cortao,
        AoTechnique::Cacao,
        AoTechnique::Hbao,
    ] {
        camera(&mut app).insert(RenderFeatures {
            ao: technique,
            ..default()
        });
        settle(&mut app);
        let with = columns(&run(&mut app, 120));
        let visible: Vec<f32> = with.iter().zip(&without).map(|(a, b)| a / b).collect();
        let at = |x: f32| visible[x.round() as usize];
        let mean = |from: f32, to: f32| {
            let range = from.round() as usize..to.round() as usize;
            visible[range.clone()].iter().sum::<f32>() / range.len() as f32
        };
        // Where the wall is open: left of the screen, and a metre from it.
        let open = mean(column(-3.4, 1.0), column(-2.4, 1.0));
        let in_crease = folds.iter().map(|f| at(crease(*f))).sum::<f32>() / folds.len() as f32;
        let on_ridge = folds.iter().map(|f| at(ridge(*f))).sum::<f32>() / folds.len() as f32;
        let whole = mean(ridge(-2), ridge(4));
        eprintln!(
            "{}: open wall {open:.3}, a side {whole:.3} (the answer {:.3}), a crease \
             {in_crease:.3} ({:.3}), a ridge {on_ridge:.3} ({:.3})",
            technique.label(),
            shown(1.0 - 0.293, GREY),
            shown(0.5, GREY),
            shown(1.0 - 0.146, GREY),
        );
        camera(&mut app).insert(off.clone());
        settle(&mut app);
        run(&mut app, 30);
        let answer = shown(1.0 - 0.293, GREY);
        for (holds, what) in [
            // Nothing is in the way of it. (Bevy's VBAO took a thirty-second off every open
            // surface until 12 December 2026: 0.973 here. CHALLENGES.md, P14.)
            (
                open > 0.985,
                format!("open wall is at {open:.3} of its light"),
            ),
            (
                in_crease < on_ridge,
                format!("a crease ({in_crease:.3}) is no darker than a ridge ({on_ridge:.3})"),
            ),
            // Wide: the techniques differ by this much and each is what it is. It is there
            // for the one that stops occluding, or occludes everything.
            (
                (whole - answer).abs() < 0.2,
                format!("a side is at {whole:.3} of its light, the answer is {answer:.3}"),
            ),
        ] {
            if !holds {
                failed.push(format!("{}: {what}", technique.label()));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("; "));
}
