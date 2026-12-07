//! Renderer lab: CORTAO vs Bevy VBAO, ambient-only AO, and optional FSR 3.1 /
//! DLSS temporal upscaling.
//!
//! Run the base lab:
//! ```text
//! cargo run -p bevy_render_targets --example renderer_lab
//! ```
//!
//! Run with FSR 3.1 (no vendor SDK):
//! ```text
//! cargo run -p bevy_render_targets --features upscaling --example renderer_lab
//! ```
//!
//! Run with FSR + DLSS (downloads NVIDIA's SDK if `auto-install` is enabled):
//! ```text
//! cargo run -p bevy_render_targets --features dlss --example renderer_lab
//! ```

use bevy::{
    app::AppExit,
    camera::Hdr,
    ecs::relationship::RelatedSpawnerCommands,
    pbr::ScreenSpaceAmbientOcclusionQualityLevel,
    picking::hover::Hovered,
    prelude::*,
    ui::Pressed,
    ui_widgets::{
        observe, slider_self_update, Activate, Button as UiButton, Slider, SliderPrecision,
        SliderRange, SliderStep, SliderThumb, SliderValue, TrackClick, ValueChange,
    },
};
use bevy_cortao::{Cortao, CortaoDisplay};
use bevy_render_targets::{
    AoTechnique, Cacao, CacaoQuality, Hbao, HbaoQuality, RenderExtrasPlugin, RenderExtrasPrePlugin,
    RenderFeatures, UpscalerQuality, UpscalerTechnique,
};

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
    CortaoRadius,
    CortaoStrength,
    CortaoScreenRatio,
    CortaoSlope,
    GtaoRadius,
    GtaoThickness,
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

const PARAMS: [ParamSpec; 7] = [
    ParamSpec {
        kind: ParamKind::CortaoRadius,
        label: "CORTAO radius",
        value: 1.4,
        min: 0.2,
        max: 3.0,
        step: 0.05,
        precision: 2,
    },
    ParamSpec {
        kind: ParamKind::CortaoStrength,
        label: "CORTAO strength",
        value: 1.0,
        min: 0.0,
        max: 1.0,
        step: 0.01,
        precision: 2,
    },
    ParamSpec {
        kind: ParamKind::CortaoScreenRatio,
        label: "CORTAO max screen radius",
        value: 0.24,
        min: 0.05,
        max: 0.5,
        step: 0.01,
        precision: 2,
    },
    ParamSpec {
        kind: ParamKind::CortaoSlope,
        label: "CORTAO slope compensation",
        value: 4.0,
        min: 1.0,
        max: 8.0,
        step: 0.1,
        precision: 1,
    },
    ParamSpec {
        kind: ParamKind::GtaoRadius,
        label: "VBAO radius",
        value: 0.7285,
        min: 0.1,
        max: 2.0,
        step: 0.05,
        precision: 2,
    },
    ParamSpec {
        kind: ParamKind::GtaoThickness,
        label: "VBAO thickness",
        value: 0.25,
        min: 0.01,
        max: 1.0,
        step: 0.01,
        precision: 2,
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

#[derive(Component, Clone, Copy, PartialEq)]
struct WidgetButton(ButtonKind);

#[derive(Clone, Copy, PartialEq)]
enum ButtonKind {
    Ao(AoTechnique),
    GtaoQuality(ScreenSpaceAmbientOcclusionQualityLevel),
    CacaoQuality(CacaoQuality),
    HbaoQuality(HbaoQuality),
    Upscaler(UpscalerTechnique),
    UpscalerQuality(UpscalerQuality),
    FrameGen,
}

const PANEL_BG: Color = Color::srgba(0.025, 0.035, 0.055, 0.94);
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
    let mut app = App::new();
    app.add_plugins(RenderExtrasPrePlugin);

    let default_plugins = DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "bevy_render_targets - renderer lab".into(),
            resolution: (1280, 720).into(),
            ..default()
        }),
        ..default()
    });

    // DLSS participates in device creation on DX12, so the render plugin needs
    // to know about it before the device is created.
    #[cfg(feature = "dlss")]
    let default_plugins = default_plugins.set(bevy::render::RenderPlugin {
        render_creation: bevy_upscalers::render_creation(default()),
        ..default()
    });

    app.add_plugins(default_plugins)
        .add_plugins(RenderExtrasPlugin)
        .init_resource::<OrbitState>()
        .add_systems(Startup, (setup, spawn_ui))
        .add_systems(Update, (advance_orbit, update_orbit_camera).chain())
        .add_systems(
            Update,
            (
                rotate_objects,
                toggle_orbit,
                update_slider_visuals,
                update_button_visuals,
                close_on_escape,
            ),
        )
        .add_observer(on_widget_button)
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

    commands.spawn((
        Camera3d::default(),
        Hdr,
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
            display: CortaoDisplay::SceneOnly,
            ..default()
        },
        Cacao::default(),
        Hbao::default(),
        RenderFeatures::default(),
        Msaa::Off,
    ));

    info!("Renderer lab. Use the right-hand panel to switch AO and upscaling techniques.");
}

fn spawn_ui(mut commands: Commands) {
    let panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: px(16.0),
                top: px(16.0),
                width: px(360.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(12.0)),
                row_gap: px(7.0),
                border_radius: BorderRadius::all(px(8.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            children![
                (
                    Text::new("RENDERER LAB"),
                    TextFont::from_font_size(19.0),
                    TextColor(Color::WHITE),
                ),
                (
                    Text::new("Ambient-only AO + temporal upscaling"),
                    TextFont::from_font_size(10.0),
                    TextColor(LABEL_COLOR),
                ),
                (
                    Text::new("V cycles AO · Space pauses orbit"),
                    TextFont::from_font_size(9.0),
                    TextColor(HINT_COLOR),
                ),
            ],
        ))
        .id();

    commands.entity(panel).with_children(|panel| {
        section_label(panel, "AMBIENT OCCLUSION");
        panel.spawn(button_row()).with_children(|row| {
            // Five buttons of 60 fit the panel; four of 72 did.
            row.spawn(widget_button(
                ButtonKind::Ao(AoTechnique::Cortao),
                60.0,
                "CORTAO",
            ));
            row.spawn(widget_button(
                ButtonKind::Ao(AoTechnique::BevyVbao),
                60.0,
                "VBAO",
            ));
            row.spawn(widget_button(
                ButtonKind::Ao(AoTechnique::Cacao),
                60.0,
                "CACAO",
            ));
            row.spawn(widget_button(
                ButtonKind::Ao(AoTechnique::Hbao),
                60.0,
                "HBAO",
            ));
            row.spawn(widget_button(ButtonKind::Ao(AoTechnique::Off), 60.0, "OFF"));
        });

        section_label(panel, "CACAO QUALITY");
        panel.spawn(button_row()).with_children(|row| {
            for quality in CacaoQuality::ALL {
                row.spawn(widget_button(
                    ButtonKind::CacaoQuality(quality),
                    72.0,
                    cacao_quality_label(quality),
                ));
            }
        });

        section_label(panel, "HBAO QUALITY");
        panel.spawn(button_row()).with_children(|row| {
            for quality in HbaoQuality::ALL {
                row.spawn(widget_button(
                    ButtonKind::HbaoQuality(quality),
                    72.0,
                    quality.label(),
                ));
            }
        });

        section_label(panel, "VBAO QUALITY");
        panel.spawn(button_row()).with_children(|row| {
            row.spawn(widget_button(
                ButtonKind::GtaoQuality(ScreenSpaceAmbientOcclusionQualityLevel::Low),
                72.0,
                "Low",
            ));
            row.spawn(widget_button(
                ButtonKind::GtaoQuality(ScreenSpaceAmbientOcclusionQualityLevel::Medium),
                72.0,
                "Med",
            ));
            row.spawn(widget_button(
                ButtonKind::GtaoQuality(ScreenSpaceAmbientOcclusionQualityLevel::High),
                72.0,
                "High",
            ));
            row.spawn(widget_button(
                ButtonKind::GtaoQuality(ScreenSpaceAmbientOcclusionQualityLevel::Ultra),
                72.0,
                "Ultra",
            ));
        });

        if cfg!(feature = "upscaling") {
            section_label(panel, "UPSCALER");
            panel.spawn(button_row()).with_children(|row| {
                row.spawn(widget_button(
                    ButtonKind::Upscaler(UpscalerTechnique::Off),
                    100.0,
                    "Off",
                ));
                row.spawn(widget_button(
                    ButtonKind::Upscaler(UpscalerTechnique::Fsr31),
                    100.0,
                    "FSR 3.1",
                ));
                row.spawn(widget_button(
                    ButtonKind::Upscaler(UpscalerTechnique::Dlss),
                    100.0,
                    "DLSS",
                ));
            });

            section_label(panel, "UPSCALER QUALITY");
            panel.spawn(button_row()).with_children(|row| {
                for quality in UpscalerQuality::ALL {
                    row.spawn(widget_button(
                        ButtonKind::UpscalerQuality(quality),
                        60.0,
                        upscaler_quality_label(quality),
                    ));
                }
            });

            panel.spawn(widget_button(ButtonKind::FrameGen, 150.0, "Frame Gen: Off"));
        } else {
            section_label(panel, "UPSCALER");
            panel.spawn((
                Text::new("Rebuild with --features upscaling to enable FSR/DLSS."),
                TextFont::from_font_size(9.0),
                TextColor(HINT_COLOR),
            ));
        }

        for spec in PARAMS {
            panel.spawn(param_slider_bundle(spec));
        }
    });
}

fn section_label(panel: &mut RelatedSpawnerCommands<ChildOf>, text: &'static str) {
    panel.spawn((
        Text::new(text),
        TextFont::from_font_size(10.0),
        TextColor(LABEL_COLOR),
    ));
}

fn button_row() -> impl Bundle {
    Node {
        flex_direction: FlexDirection::Row,
        column_gap: px(4.0),
        ..default()
    }
}

fn base_button(width: f32, label: &'static str) -> impl Bundle {
    (
        UiButton,
        Hovered::default(),
        Node {
            width: px(width),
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

fn widget_button(kind: ButtonKind, width: f32, label: &'static str) -> impl Bundle {
    (base_button(width, label), WidgetButton(kind))
}

fn cacao_quality_label(quality: CacaoQuality) -> &'static str {
    match quality {
        CacaoQuality::Low => "Low",
        CacaoQuality::Medium => "Med",
        CacaoQuality::High => "High",
        CacaoQuality::Ultra => "Ultra",
    }
}

fn upscaler_quality_label(quality: UpscalerQuality) -> &'static str {
    match quality {
        UpscalerQuality::NativeAa => "Native",
        UpscalerQuality::Quality => "Quality",
        UpscalerQuality::Balanced => "Balanced",
        UpscalerQuality::Performance => "Perf",
        UpscalerQuality::UltraPerformance => "Ultra",
    }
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
            height: px(32.0),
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
                TextFont::from_font_size(10.0),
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
                TextFont::from_font_size(10.0),
                TextColor(VALUE_COLOR),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    right: px(0.0),
                    top: px(24.0),
                    height: px(5.0),
                    border_radius: BorderRadius::all(px(2.5)),
                    ..default()
                },
                BackgroundColor(SLIDER_TRACK),
            ),
            (
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    right: px(THUMB_SIZE),
                    top: px(22.0),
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

fn toggle_orbit(keys: Res<ButtonInput<KeyCode>>, mut orbit: ResMut<OrbitState>) {
    if keys.just_pressed(KeyCode::Space) {
        orbit.paused = !orbit.paused;
    }
}

fn on_widget_button(
    activate: On<Activate>,
    buttons: Query<&WidgetButton>,
    mut cameras: Query<&mut RenderFeatures>,
) {
    let Ok(button) = buttons.get(activate.entity) else {
        return;
    };
    for mut features in &mut cameras {
        match button.0 {
            ButtonKind::Ao(value) => features.ao = value,
            ButtonKind::GtaoQuality(value) => features.gtao_quality = value,
            ButtonKind::CacaoQuality(value) => features.cacao_quality = value,
            ButtonKind::HbaoQuality(value) => features.hbao_quality = value,
            ButtonKind::Upscaler(value) => features.upscaler = value,
            ButtonKind::UpscalerQuality(value) => features.upscaler_quality = value,
            ButtonKind::FrameGen => {
                features.frame_generation = !features.frame_generation;
            }
        }
    }
}

fn on_param_change(
    change: On<ValueChange<f32>>,
    sliders: Query<&ParamSlider>,
    mut cameras: Query<(&mut Cortao, &mut RenderFeatures)>,
    mut orbit: ResMut<OrbitState>,
) {
    let Ok(slider) = sliders.get(change.source) else {
        return;
    };

    for (mut cortao, mut features) in &mut cameras {
        match slider.0 {
            ParamKind::CortaoRadius => cortao.max_radius = change.value,
            ParamKind::CortaoStrength => cortao.strength = change.value,
            ParamKind::CortaoScreenRatio => {
                cortao.max_screenspace_radius_height_ratio = change.value;
            }
            ParamKind::CortaoSlope => cortao.max_slope_compensation = change.value,
            ParamKind::GtaoRadius => features.gtao_radius = change.value,
            ParamKind::GtaoThickness => features.gtao_thickness = change.value,
            ParamKind::OrbitSpeed => orbit.speed = change.value,
        }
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

#[allow(clippy::type_complexity)]
fn update_button_visuals(
    cameras: Query<&RenderFeatures, With<Camera3d>>,
    mut buttons: Query<(
        &WidgetButton,
        &Hovered,
        Has<Pressed>,
        &mut BackgroundColor,
        &mut BorderColor,
        &Children,
    )>,
    mut text_query: Query<&mut Text>,
) {
    let features = cameras.single().cloned().unwrap_or_default();

    for (button, hovered, pressed, mut background, mut border, children) in &mut buttons {
        let selected = match button.0 {
            ButtonKind::Ao(value) => value == features.ao,
            ButtonKind::GtaoQuality(value) => value == features.gtao_quality,
            ButtonKind::CacaoQuality(value) => value == features.cacao_quality,
            ButtonKind::HbaoQuality(value) => value == features.hbao_quality,
            ButtonKind::Upscaler(value) => value == features.upscaler,
            ButtonKind::UpscalerQuality(value) => value == features.upscaler_quality,
            ButtonKind::FrameGen => features.frame_generation,
        };

        style_button(
            &mut background,
            &mut border,
            selected,
            hovered.get(),
            pressed,
        );

        if matches!(button.0, ButtonKind::FrameGen) {
            if let Some(&child) = children.first() {
                if let Ok(mut text) = text_query.get_mut(child) {
                    let label = format!(
                        "Frame Gen: {}",
                        if features.frame_generation {
                            "On"
                        } else {
                            "Off"
                        }
                    );
                    if text.0 != label {
                        text.0 = label;
                    }
                }
            }
        }
    }
}

fn style_button(
    background: &mut BackgroundColor,
    border: &mut BorderColor,
    selected: bool,
    hovered: bool,
    pressed: bool,
) {
    let color = if selected {
        PASS_SELECTED
    } else if pressed || hovered {
        PASS_HOVER
    } else {
        PASS_IDLE
    };
    *background = BackgroundColor(color);
    border.set_all(if selected {
        PASS_SELECTED_BORDER
    } else {
        PASS_BORDER
    });
}

fn close_on_escape(mut keys: ResMut<ButtonInput<KeyCode>>, mut exit: MessageWriter<AppExit>) {
    if keys.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
        keys.clear();
    }
}
