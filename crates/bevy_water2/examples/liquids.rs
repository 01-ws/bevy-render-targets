//! A row of pools under a sun, one of each [`Liquid`]: water, ocean,
//! emerald, diamond, swamp, poison and lava, each with a rock standing in it.
//!
//! `cargo run -p bevy_water2 --example liquids` opens it to look about
//! (left and right arrows go from pool to pool, Up shows them all, Down
//! looks from low over the pool).
//!
//! `-- --shot <folder>` takes a picture of the whole row and one of
//! each pool into that folder, and closes when they are written. `--ev 11`
//! exposes it as at dusk (the sun lower, the glow of lava telling more);
//! `--wait 4` waits that many seconds before the first picture.

use std::path::PathBuf;

use bevy::{
    camera::Exposure,
    core_pipeline::prepass::DepthPrepass,
    light::light_consts::lux,
    pbr::ScreenSpaceTransmission,
    post_process::bloom::Bloom,
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
};
use bevy_water2::{Liquid, Stirs, Wanders, Water, WaterPlugin, WaterViewer};

/// How far apart the pools' middles are, and how wide one is.
const APART: f32 = 8.0;
const POOL: f32 = 6.0;
/// The water's level, and the pools' floors.
const LEVEL: f32 = -0.15;
const FLOOR: f32 = -1.0;

#[derive(Resource)]
struct Options {
    shots: Option<PathBuf>,
    ev100: f32,
    wait: f32,
}

/// Where the camera is: the whole row, or one pool.
#[derive(Resource, Default)]
struct View {
    /// `None`: the whole row.
    pool: Option<usize>,
    /// Low over the pool (Down switches).
    low: bool,
}

/// The pictures still to take, and how many are written.
#[derive(Resource, Default)]
struct Shots {
    next: usize,
    /// Seconds until the next is taken.
    wait: f32,
    written: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

fn main() {
    let mut options = Options {
        shots: None,
        ev100: 14.5,
        wait: 3.0,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--shot" => options.shots = args.next().map(PathBuf::from),
            "--ev" => options.ev100 = args.next().and_then(|ev| ev.parse().ok()).unwrap_or(14.5),
            "--wait" => options.wait = args.next().and_then(|s| s.parse().ok()).unwrap_or(3.0),
            other => eprintln!("liquids: `{other}` is not an option"),
        }
    }
    let wait = options.wait;
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Liquids".into(),
                resolution: (1600, 900).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(WaterPlugin)
        .insert_resource(ClearColor(Color::srgb(0.45, 0.62, 0.85)))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.75, 0.85, 1.0),
            brightness: 6000.0,
            ..default()
        })
        .insert_resource(options)
        .insert_resource(View::default())
        .insert_resource(Shots { wait, ..default() })
        .add_systems(Startup, build)
        .add_systems(Update, (keys, place_camera, shoot).chain())
        .run();
}

/// How many pools to a row, and how far apart the rows are.
const PER_ROW: usize = 8;
const ROWS_APART: f32 = 11.0;

/// The middle of pool `index` (x, z): rows of eight, the first in front.
fn pool_at(index: usize) -> Vec2 {
    let column = (index % PER_ROW) as f32 - (PER_ROW as f32 - 1.0) * 0.5;
    Vec2::new(column * APART, -((index / PER_ROW) as f32) * ROWS_APART)
}

fn rows() -> usize {
    Liquid::ALL.len().div_ceil(PER_ROW)
}

fn build(
    mut commands: Commands,
    options: Res<Options>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let dusk = options.ev100 < 13.0;
    commands.spawn((
        Camera3d::default(),
        Exposure {
            ev100: options.ev100,
        },
        DepthPrepass,
        // What is under the water is seen through it.
        ScreenSpaceTransmission::default(),
        WaterViewer,
        Bloom::NATURAL,
        Transform::from_xyz(0.0, 25.0, 37.0).looking_at(Vec3::new(0.0, -1.0, -6.5), Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: if dusk {
                lux::OVERCAST_DAY
            } else {
                lux::DIRECT_SUNLIGHT
            },
            shadow_maps_enabled: true,
            color: if dusk {
                Color::srgb(1.0, 0.7, 0.5)
            } else {
                Color::WHITE
            },
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, 0.0).looking_at(
            if dusk {
                Vec3::new(-0.6, -0.2, -0.8)
            } else {
                Vec3::new(-0.4, -0.75, -0.5)
            },
            Vec3::Y,
        ),
    ));

    let stone = materials.add(StandardMaterial {
        base_color: Color::srgb(0.55, 0.52, 0.47),
        perceptual_roughness: 0.9,
        ..default()
    });
    let sand = materials.add(StandardMaterial {
        base_color: Color::srgb(0.82, 0.78, 0.66),
        perceptual_roughness: 0.95,
        ..default()
    });
    let basalt = materials.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.11, 0.1),
        perceptual_roughness: 0.9,
        ..default()
    });
    let rock = materials.add(StandardMaterial {
        base_color: Color::srgb(0.35, 0.33, 0.3),
        perceptual_roughness: 0.85,
        ..default()
    });
    let colours = [
        Color::srgb(0.75, 0.2, 0.15),
        Color::srgb(0.9, 0.75, 0.2),
        Color::srgb(0.2, 0.4, 0.8),
    ];

    let half = POOL * 0.5;
    let left = pool_at(0).x - half - 6.0;
    let right = pool_at(PER_ROW - 1).x + half + 6.0;
    // The ground: in front of the rows, between them and behind them, and
    // between the pools of each row.
    let back = pool_at((rows() - 1) * PER_ROW).y;
    slab(
        &mut commands,
        &mut meshes,
        Vec3::new(left, -2.0, half),
        Vec3::new(right, 0.0, 40.0),
        &stone,
    );
    slab(
        &mut commands,
        &mut meshes,
        Vec3::new(left, -2.0, back - 40.0),
        Vec3::new(right, 0.0, back - half),
        &stone,
    );
    for row in 0..rows() {
        let z = pool_at(row * PER_ROW).y;
        if row > 0 {
            slab(
                &mut commands,
                &mut meshes,
                Vec3::new(left, -2.0, z + half),
                Vec3::new(right, 0.0, z + ROWS_APART - half),
                &stone,
            );
        }
        for column in 0..=PER_ROW {
            let from = if column == 0 {
                left
            } else {
                pool_at(column - 1).x + half
            };
            let to = if column == PER_ROW {
                right
            } else {
                pool_at(column).x - half
            };
            slab(
                &mut commands,
                &mut meshes,
                Vec3::new(from, -2.0, z - half),
                Vec3::new(to, 0.0, z + half),
                &stone,
            );
        }
    }

    for (index, liquid) in Liquid::ALL.into_iter().enumerate() {
        let Vec2 { x, y: z } = pool_at(index);
        let floor = if matches!(liquid, Liquid::Lava | Liquid::MoltenMetal) {
            &basalt
        } else {
            &sand
        };
        slab(
            &mut commands,
            &mut meshes,
            Vec3::new(x - half, FLOOR - 1.0, z - half),
            Vec3::new(x + half, FLOOR, z + half),
            floor,
        );
        // A ball that stirs it, wandering on a path of its own (the same on
        // every run), and a step down into it at the front.
        commands.spawn((
            Mesh3d(meshes.add(Sphere::new(0.35).mesh().ico(3).unwrap())),
            MeshMaterial3d(rock.clone()),
            Transform::from_xyz(x + 0.3, LEVEL, z - 0.6),
            Wanders {
                reach: Vec2::new(1.7, 1.5),
                seconds: 16.0,
                seed: index as u32 + 1,
            },
            Stirs {
                strength: 0.9,
                size: 0.7,
            },
        ));
        slab(
            &mut commands,
            &mut meshes,
            Vec3::new(x - half, FLOOR, z + half - 1.0),
            Vec3::new(x - half + 2.5, LEVEL - 0.3, z + half),
            &stone,
        );
        // Something to see in its mirror.
        commands.spawn((
            Mesh3d(meshes.add(Cuboid::new(0.8, 3.0, 0.8))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: colours[index % colours.len()],
                perceptual_roughness: 0.6,
                ..default()
            })),
            Transform::from_xyz(x - 1.5, 1.5, z - half - 1.2),
        ));
        let water = Water {
            size: Vec2::splat(POOL),
            // Lava and poison creep; the rest is still.
            flow: match liquid {
                Liquid::Lava | Liquid::MoltenMetal => Vec2::new(0.08, 0.03),
                Liquid::Oil | Liquid::Blood | Liquid::Tar => Vec2::new(0.02, 0.01),
                Liquid::Poison | Liquid::Swamp => Vec2::new(0.03, 0.0),
                _ => Vec2::ZERO,
            },
            ..liquid.water()
        };
        commands.spawn((water, Transform::from_xyz(x, LEVEL, z)));
    }
}

fn keys(keys: Res<ButtonInput<KeyCode>>, mut view: ResMut<View>) {
    let count = Liquid::ALL.len();
    if keys.just_pressed(KeyCode::ArrowRight) {
        view.pool = Some(view.pool.map_or(0, |pool| (pool + 1) % count));
    }
    if keys.just_pressed(KeyCode::ArrowLeft) {
        view.pool = Some(
            view.pool
                .map_or(count - 1, |pool| (pool + count - 1) % count),
        );
    }
    if keys.just_pressed(KeyCode::ArrowUp) {
        view.pool = None;
    }
    if keys.just_pressed(KeyCode::ArrowDown) {
        view.low = !view.low;
    }
}

fn place_camera(view: Res<View>, mut cameras: Query<&mut Transform, With<Camera3d>>) {
    if !view.is_changed() {
        return;
    }
    for mut camera in &mut cameras {
        *camera = match view.pool {
            None => {
                Transform::from_xyz(0.0, 25.0, 37.0).looking_at(Vec3::new(0.0, -1.0, -6.5), Vec3::Y)
            }
            // Low over the surface, for its form and its outline.
            Some(pool) if view.low => {
                let Vec2 { x, y: z } = pool_at(pool);
                Transform::from_xyz(x - 0.6, 0.55, z + 4.2)
                    .looking_at(Vec3::new(x + 0.2, -0.25, z - 1.0), Vec3::Y)
            }
            Some(pool) => {
                let Vec2 { x, y: z } = pool_at(pool);
                Transform::from_xyz(x - 0.4, 3.0, z + 6.2)
                    .looking_at(Vec3::new(x, -0.6, z - 0.4), Vec3::Y)
            }
        };
    }
}

/// What `--shot` takes, in order: the rows, each pool, then the liquids
/// with a form of their own from low down.
fn shot_list() -> Vec<(Option<usize>, bool)> {
    let mut list = vec![(None, false)];
    list.extend((0..Liquid::ALL.len()).map(|pool| (Some(pool), false)));
    // Low, twice a few seconds apart: the ball has gone through it.
    for (pool, liquid) in Liquid::ALL.iter().enumerate() {
        if liquid.water().has_relief() {
            list.extend([(Some(pool), true), (Some(pool), true)]);
        }
    }
    list
}

/// With `--shot`: every view of [`shot_list`], then closes.
fn shoot(
    mut commands: Commands,
    options: Res<Options>,
    time: Res<Time>,
    mut shots: ResMut<Shots>,
    mut view: ResMut<View>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(folder) = &options.shots else {
        return;
    };
    let list = shot_list();
    let written = shots.written.load(std::sync::atomic::Ordering::Acquire);
    if written >= list.len() {
        exit.write(AppExit::Success);
        return;
    }
    shots.wait -= time.delta_secs();
    if shots.wait > 0.0 || shots.next >= list.len() {
        return;
    }
    if shots.next == 0 && (view.pool, view.low) != list[0] {
        (view.pool, view.low) = list[0];
    }
    // The view was set a second ago; take it, then set the next.
    let name = match (view.pool, view.low) {
        (None, _) => "row".to_string(),
        (Some(pool), false) => format!("{}-{}", pool, Liquid::ALL[pool].name()),
        (Some(pool), true) => {
            let second = shots.next > 0 && shot_list()[shots.next - 1] == (Some(pool), true);
            format!(
                "low-{}-{}",
                Liquid::ALL[pool].name(),
                if second { "after" } else { "before" }
            )
        }
    };
    let _ = std::fs::create_dir_all(folder);
    let path = folder.join(format!("{name}.png"));
    let written = shots.written.clone();
    let mut save = save_to_disk(path);
    commands.spawn(Screenshot::primary_window()).observe(
        move |captured: On<ScreenshotCaptured>| {
            save(captured);
            written.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        },
    );
    shots.next += 1;
    // The second of a pair waits for the ball to have moved on.
    shots.wait = if list.get(shots.next) == Some(&(view.pool, view.low)) {
        3.0
    } else {
        1.0
    };
    if let Some(next) = list.get(shots.next) {
        (view.pool, view.low) = *next;
    }
}

/// A box from `min` to `max`.
fn slab(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    min: Vec3,
    max: Vec3,
    material: &Handle<StandardMaterial>,
) {
    let size = max - min;
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(size.x, size.y, size.z))),
        MeshMaterial3d(material.clone()),
        Transform::from_translation((min + max) * 0.5),
    ));
}
