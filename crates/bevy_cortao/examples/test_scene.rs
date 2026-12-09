//! CORTAO test scene with an orbiting camera, live parameter sliders, and a
//! pass selector.
//!
//! Run with:
//!
//! ```text
//! cargo run --example test_scene
//! ```
//!
//! Controls:
//! - Drag the sliders to tune CORTAO live.
//! - Click the Final / AO / Bent / Scene buttons (or press V) to switch views.
//! - Space pauses/resumes the camera orbit.
//! - Escape exits.

use bevy::{
    app::AppExit,
    picking::hover::Hovered,
    prelude::*,
    ui::Pressed,
    ui_widgets::{
        observe, slider_self_update, Activate, Button as UiButton, Slider, SliderPrecision,
        SliderRange, SliderStep, SliderThumb, SliderValue, TrackClick, ValueChange,
    },
};
use bevy_cortao::{Cortao, CortaoDisplay, CortaoPlugin};

#[derive(Component)]
struct Rotating;

#[derive(Component)]
struct OrbitCamera {
    center: Vec3,
    radius: f32,
    height: f32,
}

#[derive(Resource)]
struct OrbitState {
    angle: f32,
    speed: f32,
    paused: bool,
}

impl Default for OrbitState {
    fn default() -> Self {
        Self {
            angle: 0.6,
            speed: 0.15,
            paused: false,
        }
    }
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum ParamKind {
    Radius,
    Strength,
    ScreenRatio,
    Slope,
    OrbitSpeed,
}

#[derive(Clone, Copy)]
struct ParamSpec {
    kind: ParamKind,
    label: &'static str,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    precision: i32,
}

const PARAMS: [ParamSpec; 5] = [
    ParamSpec {
        kind: ParamKind::Radius,
        label: "AO radius",
        value: 1.4,
        min: 0.2,
        max: 3.0,
        step: 0.05,
        precision: 2,
    },
    ParamSpec {
        kind: ParamKind::Strength,
        label: "AO strength",
        value: 1.0,
        min: 0.0,
        max: 1.0,
        step: 0.01,
        precision: 2,
    },
    ParamSpec {
        kind: ParamKind::ScreenRatio,
        label: "Max screen radius",
        value: 0.24,
        min: 0.05,
        max: 0.5,
        step: 0.01,
        precision: 2,
    },
    ParamSpec {
        kind: ParamKind::Slope,
        label: "Slope compensation",
        value: 4.0,
        min: 1.0,
        max: 8.0,
        step: 0.1,
        precision: 1,
    },
    ParamSpec {
        kind: ParamKind::OrbitSpeed,
        label: "Orbit speed",
        value: 0.15,
        min: 0.0,
        max: 0.6,
        step: 0.01,
        precision: 2,
    },
];

#[derive(Component)]
struct ParamSlider(ParamKind);

#[derive(Component)]
struct ParamThumb;

#[derive(Component)]
struct ParamValueText;

#[derive(Component)]
struct PassButton(CortaoDisplay);

const PANEL_BG: Color = Color::srgba(0.025, 0.035, 0.055, 0.92);
const LABEL_COLOR: Color = Color::srgb(0.72, 0.78, 0.9);
const VALUE_COLOR: Color = Color::srgb(0.95, 0.82, 0.4);
const HINT_COLOR: Color = Color::srgb(0.52, 0.58, 0.7);
const SLIDER_TRACK: Color = Color::srgb(0.22, 0.25, 0.31);
const SLIDER_THUMB: Color = Color::srgb(0.35, 0.85, 0.95);
const PASS_IDLE: Color = Color::srgb(0.1, 0.12, 0.16);
const PASS_HOVER: Color = Color::srgb(0.2, 0.24, 0.31);
const PASS_SELECTED: Color = Color::srgb(0.12, 0.4, 0.5);
const PASS_BORDER: Color = Color::srgb(0.28, 0.33, 0.4);
const PASS_SELECTED_BORDER: Color = Color::srgb(0.35, 0.85, 1.0);
const THUMB_SIZE: f32 = 10.0;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "bevy_cortao: CORTAO test scene".into(),
                resolution: (1280, 720).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(CortaoPlugin)
        .init_resource::<OrbitState>()
        .add_systems(Startup, (setup, spawn_ui))
        .add_systems(Update, (advance_orbit, update_orbit_camera).chain())
        .add_systems(
            Update,
            (
                rotate_objects,
                cycle_display,
                toggle_orbit,
                update_pass_buttons,
                update_slider_visuals,
                close_on_escape,
            ),
        )
        .add_observer(on_pass_activate)
        .add_observer(on_param_change)
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let stone = materials.add(StandardMaterial {
        base_color: Color::srgb(0.46, 0.48, 0.53),
        perceptual_roughness: 0.9,
        ..default()
    });
    let warm = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.37, 0.15),
        perceptual_roughness: 0.8,
        ..default()
    });
    let cool = materials.add(StandardMaterial {
        base_color: Color::srgb(0.20, 0.39, 0.68),
        perceptual_roughness: 0.8,
        ..default()
    });
    let pale = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.70, 0.66),
        perceptual_roughness: 0.75,
        ..default()
    });

    // Floor and two walls form a corner with long contact edges.
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(18.0, 18.0))),
        MeshMaterial3d(stone.clone()),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(18.0, 7.0, 0.4))),
        MeshMaterial3d(pale.clone()),
        Transform::from_xyz(0.0, 3.5, -5.5),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(0.4, 7.0, 18.0))),
        MeshMaterial3d(pale.clone()),
        Transform::from_xyz(-5.5, 3.5, 0.0),
    ));

    // Object cluster.
    let sphere = meshes.add(Sphere::new(0.55).mesh().uv(40, 24));
    let small_sphere = meshes.add(Sphere::new(0.32).mesh().uv(32, 20));
    let cube = meshes.add(Cuboid::new(0.9, 0.9, 0.9));
    let tall_cube = meshes.add(Cuboid::new(0.65, 1.8, 0.65));
    let torus = meshes.add(Torus::new(0.22, 0.48));

    commands.spawn((
        Mesh3d(sphere.clone()),
        MeshMaterial3d(warm.clone()),
        Transform::from_xyz(-2.8, 0.55, -2.4),
        Rotating,
    ));
    commands.spawn((
        Mesh3d(sphere.clone()),
        MeshMaterial3d(cool.clone()),
        Transform::from_xyz(-0.9, 0.55, -3.6),
    ));
    commands.spawn((
        Mesh3d(small_sphere.clone()),
        MeshMaterial3d(pale.clone()),
        Transform::from_xyz(-3.6, 0.32, -0.6),
    ));
    commands.spawn((
        Mesh3d(small_sphere.clone()),
        MeshMaterial3d(warm.clone()),
        Transform::from_xyz(-1.7, 0.32, -0.9),
    ));
    commands.spawn((
        Mesh3d(cube.clone()),
        MeshMaterial3d(cool.clone()),
        Transform::from_xyz(0.4, 0.45, -2.2),
    ));
    commands.spawn((
        Mesh3d(tall_cube.clone()),
        MeshMaterial3d(warm.clone()),
        Transform::from_xyz(1.5, 0.9, -3.4),
    ));
    commands.spawn((
        Mesh3d(cube.clone()),
        MeshMaterial3d(pale.clone()),
        Transform::from_xyz(2.4, 0.45, -1.1),
    ));
    commands.spawn((
        Mesh3d(torus.clone()),
        MeshMaterial3d(cool.clone()),
        Transform::from_xyz(0.8, 0.6, -0.2),
        Rotating,
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(2.2, 0.18, 2.2))),
        MeshMaterial3d(stone),
        Transform::from_xyz(3.4, 0.09, -0.8),
    ));

    // Lights.
    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb(0.72, 0.82, 1.0),
        brightness: 240.0,
        ..default()
    });
    commands.spawn((
        DirectionalLight {
            illuminance: 1_800.0,
            shadow_maps_enabled: true,
            color: Color::srgb(1.0, 0.94, 0.86),
            ..default()
        },
        Transform::from_xyz(6.0, 9.0, 7.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        PointLight {
            intensity: 90_000.0,
            range: 18.0,
            color: Color::srgb(0.7, 0.82, 1.0),
            ..default()
        },
        Transform::from_xyz(3.0, 4.5, 4.0),
    ));

    let orbit_center = Vec3::new(-0.7, 0.9, -1.3);

    // CORTAO camera. `IsDefaultUiCamera` makes this camera render the UI too.
    commands.spawn((
        Camera3d::default(),
        IsDefaultUiCamera,
        Transform::from_xyz(2.3, 2.4, 0.7).looking_at(orbit_center, Vec3::Y),
        OrbitCamera {
            center: orbit_center,
            radius: 3.6,
            height: 1.5,
        },
        AmbientLight {
            color: Color::srgb(0.62, 0.74, 1.0),
            brightness: 400.0,
            ..default()
        },
        Cortao {
            max_radius: 1.4,
            max_screenspace_radius_height_ratio: 0.24,
            max_slope_compensation: 4.0,
            ..default()
        },
        Msaa::Off,
    ));

    info!("CORTAO test scene. Drag UI sliders, click pass buttons or press V, Space pauses orbit.");
}

fn spawn_ui(mut commands: Commands) {
    let panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: px(16.0),
                top: px(16.0),
                width: px(320.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(12.0)),
                row_gap: px(8.0),
                border_radius: BorderRadius::all(px(8.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            children![
                (
                    Text::new("CORTAO"),
                    TextFont::from_font_size(20.0),
                    TextColor(Color::WHITE),
                ),
                (
                    Text::new("Circular Occluder Ray-Traced Ambient Occlusion"),
                    TextFont::from_font_size(10.0),
                    TextColor(LABEL_COLOR),
                ),
                (
                    Node {
                        margin: UiRect::top(px(2.0)),
                        ..default()
                    },
                    children![(
                        Text::new("PASS"),
                        TextFont::from_font_size(10.0),
                        TextColor(LABEL_COLOR),
                    )],
                ),
                (
                    Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: px(4.0),
                        ..default()
                    },
                    children![
                        pass_button(CortaoDisplay::Composite, "Final"),
                        pass_button(CortaoDisplay::VisualizeOcclusion, "AO"),
                        pass_button(CortaoDisplay::VisualizeBentNormal, "Bent"),
                        pass_button(CortaoDisplay::SceneOnly, "Scene"),
                    ],
                ),
                (
                    Text::new("V cycles passes · Space pauses orbit"),
                    TextFont::from_font_size(9.0),
                    TextColor(HINT_COLOR),
                ),
            ],
        ))
        .id();

    commands.entity(panel).with_children(|panel| {
        for spec in PARAMS {
            panel.spawn(param_slider_bundle(spec));
        }
    });
}

fn pass_button(display: CortaoDisplay, label: &'static str) -> impl Bundle {
    (
        UiButton,
        PassButton(display),
        Hovered::default(),
        Node {
            width: px(68.0),
            height: px(24.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border: UiRect::all(px(1.0)),
            border_radius: BorderRadius::all(px(4.0)),
            ..default()
        },
        BackgroundColor(PASS_IDLE),
        BorderColor::all(PASS_BORDER),
        children![(
            Text::new(label),
            TextFont::from_font_size(10.0),
            TextColor(Color::WHITE),
        )],
    )
}

fn param_slider_bundle(spec: ParamSpec) -> impl Bundle {
    let initial_thumb = (spec.value - spec.min) / (spec.max - spec.min);

    (
        Slider {
            track_click: TrackClick::Snap,
            ..default()
        },
        SliderValue(spec.value),
        SliderRange::new(spec.min, spec.max),
        SliderStep(spec.step),
        SliderPrecision(spec.precision),
        ParamSlider(spec.kind),
        observe(slider_self_update),
        Node {
            width: percent(100.0),
            height: px(34.0),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            ..default()
        },
        children![
            (
                Text::new(spec.label),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    top: px(0.0),
                    ..default()
                },
                TextFont::from_font_size(11.0),
                TextColor(LABEL_COLOR),
            ),
            (
                ParamValueText,
                Text::new(format!("{:.2}", spec.value)),
                Node {
                    position_type: PositionType::Absolute,
                    right: px(0.0),
                    top: px(0.0),
                    ..default()
                },
                TextFont::from_font_size(11.0),
                TextColor(VALUE_COLOR),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    right: px(0.0),
                    top: px(26.0),
                    height: px(6.0),
                    border_radius: BorderRadius::all(px(3.0)),
                    ..default()
                },
                BackgroundColor(SLIDER_TRACK),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    right: px(THUMB_SIZE),
                    top: px(24.0),
                    height: px(THUMB_SIZE),
                    ..default()
                },
                children![(
                    ParamThumb,
                    SliderThumb,
                    Node {
                        position_type: PositionType::Absolute,
                        left: percent(initial_thumb * 100.0),
                        width: px(THUMB_SIZE),
                        height: px(THUMB_SIZE),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(SLIDER_THUMB),
                )],
            ),
        ],
    )
}

fn advance_orbit(time: Res<Time>, mut orbit: ResMut<OrbitState>) {
    if !orbit.paused {
        orbit.angle += orbit.speed * time.delta_secs();
    }
}

fn update_orbit_camera(orbit: Res<OrbitState>, mut cameras: Query<(&OrbitCamera, &mut Transform)>) {
    for (camera, mut transform) in &mut cameras {
        transform.translation = camera.center
            + Vec3::new(
                orbit.angle.cos() * camera.radius,
                camera.height,
                orbit.angle.sin() * camera.radius,
            );
        transform.look_at(camera.center, Vec3::Y);
    }
}

fn rotate_objects(time: Res<Time>, mut query: Query<&mut Transform, With<Rotating>>) {
    for mut transform in &mut query {
        transform.rotate_y(time.delta_secs() * 0.35);
    }
}

fn cycle_display(keys: Res<ButtonInput<KeyCode>>, mut cameras: Query<&mut Cortao>) {
    if keys.just_pressed(KeyCode::KeyV) {
        for mut cortao in &mut cameras {
            cortao.display = cortao.display.next();
        }
    }
}

fn toggle_orbit(keys: Res<ButtonInput<KeyCode>>, mut orbit: ResMut<OrbitState>) {
    if keys.just_pressed(KeyCode::Space) {
        orbit.paused = !orbit.paused;
    }
}

fn on_pass_activate(
    activate: On<Activate>,
    buttons: Query<&PassButton>,
    mut cameras: Query<&mut Cortao>,
) {
    let Ok(button) = buttons.get(activate.entity) else {
        return;
    };
    for mut cortao in &mut cameras {
        cortao.display = button.0;
    }
}

fn on_param_change(
    change: On<ValueChange<f32>>,
    sliders: Query<&ParamSlider>,
    mut cameras: Query<&mut Cortao>,
    mut orbit: ResMut<OrbitState>,
) {
    let Ok(slider) = sliders.get(change.source) else {
        return;
    };

    match slider.0 {
        ParamKind::Radius => {
            for mut cortao in &mut cameras {
                cortao.max_radius = change.value;
            }
        }
        ParamKind::Strength => {
            for mut cortao in &mut cameras {
                cortao.strength = change.value;
            }
        }
        ParamKind::ScreenRatio => {
            for mut cortao in &mut cameras {
                cortao.max_screenspace_radius_height_ratio = change.value;
            }
        }
        ParamKind::Slope => {
            for mut cortao in &mut cameras {
                cortao.max_slope_compensation = change.value;
            }
        }
        ParamKind::OrbitSpeed => {
            orbit.speed = change.value;
        }
    }
}

fn update_pass_buttons(
    cameras: Query<&Cortao, With<Camera3d>>,
    mut buttons: Query<(
        &PassButton,
        &Hovered,
        Has<Pressed>,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
) {
    let selected = cameras
        .single()
        .map(|cortao| cortao.display)
        .unwrap_or_default();

    for (pass, hovered, pressed, mut background, mut border) in &mut buttons {
        let is_selected = pass.0 == selected;
        let color = if is_selected {
            PASS_SELECTED
        } else if pressed || hovered.get() {
            PASS_HOVER
        } else {
            PASS_IDLE
        };

        *background = BackgroundColor(color);
        border.set_all(if is_selected {
            PASS_SELECTED_BORDER
        } else {
            PASS_BORDER
        });
    }
}

#[allow(clippy::type_complexity)]
fn update_slider_visuals(
    sliders: Query<(Entity, &SliderValue, &SliderRange), (Changed<SliderValue>, With<ParamSlider>)>,
    children: Query<&Children>,
    mut thumbs: Query<&mut Node, With<ParamThumb>>,
    mut texts: Query<&mut Text, With<ParamValueText>>,
) {
    for (entity, value, range) in &sliders {
        for child in children.iter_descendants(entity) {
            if let Ok(mut thumb) = thumbs.get_mut(child) {
                thumb.left = percent(range.thumb_position(value.0) * 100.0);
            }
            if let Ok(mut text) = texts.get_mut(child) {
                text.0 = format!("{:.2}", value.0);
            }
        }
    }
}

fn close_on_escape(mut keys: ResMut<ButtonInput<KeyCode>>, mut exit: MessageWriter<AppExit>) {
    if keys.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
        keys.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_selector_updates_camera() {
        let mut app = App::new();
        app.add_observer(on_pass_activate);

        let camera = app.world_mut().spawn(Cortao::default()).id();
        let button = app
            .world_mut()
            .spawn(PassButton(CortaoDisplay::VisualizeBentNormal))
            .id();

        app.world_mut().trigger(Activate { entity: button });

        let cortao = app.world().entity(camera).get::<Cortao>().unwrap();
        assert_eq!(cortao.display, CortaoDisplay::VisualizeBentNormal);
    }

    #[test]
    fn parameter_slider_updates_camera_and_orbit() {
        let mut app = App::new();
        app.init_resource::<OrbitState>();
        app.add_observer(on_param_change);

        let camera = app.world_mut().spawn(Cortao::default()).id();
        let radius = app.world_mut().spawn(ParamSlider(ParamKind::Radius)).id();
        let speed = app
            .world_mut()
            .spawn(ParamSlider(ParamKind::OrbitSpeed))
            .id();

        app.world_mut()
            .entity_mut(radius)
            .trigger(|entity| ValueChange {
                source: entity,
                value: 2.75_f32,
                is_final: true,
            });
        app.world_mut()
            .entity_mut(speed)
            .trigger(|entity| ValueChange {
                source: entity,
                value: 0.42_f32,
                is_final: true,
            });

        let cortao = app.world().entity(camera).get::<Cortao>().unwrap();
        assert_eq!(cortao.max_radius, 2.75);
        assert_eq!(app.world().resource::<OrbitState>().speed, 0.42);
    }

    #[test]
    fn v_key_cycles_the_camera_view() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_systems(Update, cycle_display);
        let camera = app.world_mut().spawn(Cortao::default()).id();

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyV);
        app.update();

        let cortao = app.world().entity(camera).get::<Cortao>().unwrap();
        assert_eq!(cortao.display, CortaoDisplay::VisualizeOcclusion);
    }

    #[test]
    fn display_cycles_through_all_views() {
        let mut display = CortaoDisplay::Composite;
        for expected in [
            CortaoDisplay::VisualizeOcclusion,
            CortaoDisplay::VisualizeBentNormal,
            CortaoDisplay::SceneOnly,
            CortaoDisplay::Composite,
        ] {
            display = display.next();
            assert_eq!(display, expected);
        }
    }
}
