//! The Esc menu: Resume, Run benchmark, Main menu or Quit to desktop.
//!
//! It is the one way out of a scene: the demos are chosen in the main menu
//! (`main_menu.rs`), and a scene's own menus are about that scene.
//!
//! The player's benchmark (`bench.rs`) shows its result here when it is done.
//!
//! Esc opens it over a dimmed scene: the mouse is released and free movement
//! stops. Esc again or Resume closes it and returns to the camera mode it was
//! opened from. Built from Bevy's UI widgets, like the menu bar.

use bevy::{
    camera_controller::free_camera::FreeCameraState,
    ecs::system::SystemParam,
    picking::hover::Hovered,
    prelude::*,
    ui::Pressed,
    ui_widgets::{Activate, Button as UiButton},
    window::{CursorGrabMode, CursorOptions},
};

use crate::CameraMode;
use crate::bench::{Bench, BenchResult};

// UI blends in linear light, so this reads as about half brightness.
const OVERLAY: Color = Color::srgba(0.0, 0.0, 0.0, 0.75);
const PANEL_BG: Color = Color::srgba(0.025, 0.035, 0.055, 0.96);
const PANEL_BORDER: Color = Color::srgba(0.28, 0.34, 0.44, 0.8);
const IDLE: Color = Color::srgb(0.1, 0.12, 0.16);
const HOVER: Color = Color::srgb(0.2, 0.24, 0.31);
const QUIT_HOVER: Color = Color::srgb(0.45, 0.16, 0.14);
const BORDER: Color = Color::srgb(0.28, 0.33, 0.4);
const HINT: Color = Color::srgb(0.52, 0.58, 0.7);

pub(crate) struct PausePlugin;

impl Plugin for PausePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Paused>()
            .add_systems(Startup, spawn_menu)
            .add_systems(Update, (toggle_on_escape, style_buttons, show_result))
            .add_observer(on_menu_button);
    }
}

/// Whether the Esc menu is open, and the camera mode to go back to.
#[derive(Resource, Default)]
pub(crate) struct Paused {
    open: bool,
    resume: CameraMode,
}

impl Paused {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
}

#[derive(Component)]
struct PauseRoot;

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum MenuButton {
    Resume,
    Benchmark,
    /// Back to the main menu.
    MainMenu,
    Quit,
}

/// The last benchmark result, above the buttons.
#[derive(Component)]
struct ResultText;

#[derive(SystemParam)]
struct PauseControl<'w, 's> {
    paused: ResMut<'w, Paused>,
    mode: ResMut<'w, CameraMode>,
    free_cameras: Query<'w, 's, &'static mut FreeCameraState, crate::MainView>,
    cursors: Query<'w, 's, &'static mut CursorOptions>,
    roots: Query<'w, 's, &'static mut Visibility, With<PauseRoot>>,
}

impl PauseControl<'_, '_> {
    fn open(&mut self) {
        self.paused.open = true;
        self.paused.resume = *self.mode;
        *self.mode = CameraMode::Static;
        if let Ok(mut free_camera) = self.free_cameras.single_mut() {
            free_camera.enabled = false;
            free_camera.velocity = Vec3::ZERO;
        }
        for mut cursor in &mut self.cursors {
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        }
        self.show(true);
    }

    fn close(&mut self) {
        self.paused.open = false;
        *self.mode = self.paused.resume;
        if let Ok(mut free_camera) = self.free_cameras.single_mut() {
            free_camera.enabled = *self.mode != CameraMode::Static;
            free_camera.velocity = Vec3::ZERO;
        }
        self.show(false);
    }

    fn show(&mut self, visible: bool) {
        for mut visibility in &mut self.roots {
            *visibility = if visible {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
        }
    }
}

fn toggle_on_escape(
    keys: Res<ButtonInput<KeyCode>>,
    main_menu: Option<Res<crate::main_menu::MainMenu>>,
    mut control: PauseControl,
) {
    // Over the main menu Esc is the main menu's own (`main_menu::keys`).
    if main_menu.is_some_and(|main_menu| main_menu.is_open()) {
        return;
    }
    if keys.just_pressed(KeyCode::Escape) {
        if control.paused.open {
            control.close();
        } else {
            control.open();
        }
    }
}

fn on_menu_button(
    activate: On<Activate>,
    buttons: Query<&MenuButton>,
    mut control: PauseControl,
    bench: Option<Res<Bench>>,
    selected: Res<crate::scenes::SelectedScene>,
    mut main_menu: ResMut<crate::main_menu::MainMenu>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    match buttons.get(activate.entity) {
        Ok(MenuButton::Resume) => control.close(),
        Ok(MenuButton::Benchmark) => {
            // Not on top of a scripted bench that is still running.
            if bench.is_none_or(|bench| !bench.running()) {
                control.close();
                commands.insert_resource(Bench::for_player(selected.0));
            }
        }
        Ok(MenuButton::MainMenu) => {
            control.close();
            main_menu.show();
        }
        Ok(MenuButton::Quit) => {
            exit.write(AppExit::Success);
        }
        Err(_) => {}
    }
}

/// A benchmark finished: open the menu with its result.
fn show_result(
    result: Option<Res<BenchResult>>,
    mut texts: Query<(&mut Text, &mut Node), With<ResultText>>,
    mut control: PauseControl,
) {
    let Some(result) = result.filter(|result| result.is_changed()) else {
        return;
    };
    if let Ok((mut text, mut node)) = texts.single_mut() {
        text.0 = format!("Benchmark result\n{}", result.0);
        node.display = Display::Flex;
    }
    if !control.paused.open {
        control.open();
    }
}

fn style_buttons(mut buttons: Query<(&MenuButton, &Hovered, Has<Pressed>, &mut BackgroundColor)>) {
    for (button, hovered, pressed, mut background) in &mut buttons {
        let wanted = match (button, hovered.get() || pressed) {
            (_, false) => IDLE,
            (MenuButton::Resume | MenuButton::Benchmark | MenuButton::MainMenu, true) => HOVER,
            (MenuButton::Quit, true) => QUIT_HOVER,
        };
        if background.0 != wanted {
            background.0 = wanted;
        }
    }
}

fn spawn_menu(mut commands: Commands) {
    commands.spawn((
        PauseRoot,
        Node {
            position_type: PositionType::Absolute,
            left: px(0.0),
            top: px(0.0),
            width: percent(100.0),
            height: percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(OVERLAY),
        GlobalZIndex(100),
        Visibility::Hidden,
        children![(
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::axes(px(28.0), px(22.0)),
                row_gap: px(10.0),
                border: UiRect::all(px(1.0)),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            },
            BackgroundColor(PANEL_BG),
            BorderColor::all(PANEL_BORDER),
            children![
                (
                    Text::new("PAUSED"),
                    TextFont::from_font_size(22.0),
                    TextColor(Color::WHITE),
                    Node {
                        margin: UiRect::bottom(px(6.0)),
                        ..default()
                    },
                ),
                (
                    ResultText,
                    Text::new(""),
                    TextFont::from_font_size(13.0),
                    TextColor(Color::WHITE),
                    TextLayout::justify(Justify::Center),
                    Node {
                        display: Display::None,
                        max_width: px(420.0),
                        margin: UiRect::bottom(px(8.0)),
                        ..default()
                    },
                ),
                menu_button(MenuButton::Resume, "Resume"),
                menu_button(MenuButton::Benchmark, "Run benchmark"),
                menu_button(MenuButton::MainMenu, "Main menu"),
                menu_button(MenuButton::Quit, "Quit to desktop"),
                (
                    Text::new("Esc to resume"),
                    TextFont::from_font_size(10.0),
                    TextColor(HINT),
                    Node {
                        margin: UiRect::top(px(4.0)),
                        ..default()
                    },
                ),
            ],
        )],
    ));
}

fn menu_button(kind: MenuButton, label: &'static str) -> impl Bundle {
    (
        kind,
        UiButton,
        Hovered::default(),
        Node {
            width: px(210.0),
            height: px(36.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border: UiRect::all(px(1.0)),
            border_radius: BorderRadius::all(px(6.0)),
            ..default()
        },
        BackgroundColor(IDLE),
        BorderColor::all(BORDER),
        children![(
            Text::new(label),
            TextFont::from_font_size(15.0),
            TextColor(Color::WHITE),
        )],
    )
}
