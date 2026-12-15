//! The main menu: the screen the demo opens on.
//!
//! The chosen demo's picture fills the screen. Over its left side: the
//! demo's name, what it is, its features, and the buttons that run it,
//! benchmark it or download it. "What it shows" opens a panel at the right with
//! what the demo demonstrates and tests, as its manifest says (`[page]`).
//! Nothing here is written for one demo.
//!
//! Along the foot is the strip: the demos as tiles, seven at a time. A click
//! on a tile chooses that demo. With more than seven demos the strip is a
//! carousel: an arrow at each end steps it, the mouse wheel does the same,
//! and an "All demos" button over its right end opens every demo as a grid.
//! With seven or fewer there are no arrows and no button.
//!
//! "System", at the top right, chooses the graphics API and GPU the demo runs
//! on, where there is a choice (`device.rs`; a change starts the demo again
//! on it), and says what this machine can run of the engine's render
//! targets, with the reason for each one it cannot, as the engine already
//! knows them (`RendererCapabilities` and the reasons beside it).
//!
//! The screen is drawn for 1600 by 900 and scaled as a whole to the window
//! (`fit`): every length and letter here is in rem, and one rem is one pixel
//! of that drawing. Every margin, padding and gap is a multiple of four, every
//! letter is one of nine sizes (the type ramp), there is one typeface, and
//! no corner is rounded.
//!
//! No scene is up behind it. A person's run opens on the menu's own empty
//! scene (`scenes::MENU`); running a demo closes the menu, and the Esc menu's
//! "Main menu" leaves the demo and comes back here. There is no way from
//! the menu back into a demo but to run it. It is not up under `--scene`, a
//! benchmark, a capture plan or the dev API, which each want a scene and
//! nothing over it; `demo.set main_menu=on` shows it to a script,
//! `main_menu_demo=<id>` chooses a demo, `main_menu_view` names the screen and
//! `main_menu_details` opens the panel.

use bevy::{
    camera_controller::free_camera::FreeCameraState,
    input::mouse::{MouseScrollUnit, MouseWheel},
    picking::hover::Hovered,
    prelude::*,
    render::renderer::RenderAdapterInfo,
    text::{FontSize, FontSource, FontWeight, LetterSpacing, LineBreak, LineHeight, RemSize},
    ui::{BackgroundGradient, ColorStop, Gradient, LinearGradient, Pressed},
    ui_widgets::{Activate, Button as UiButton},
    window::{CursorGrabMode, CursorOptions},
};
use bevy_render_targets::{
    AoTechnique, GpuMemoryBudget, LightingReasons, LightingTechnique, RendererCapabilities,
    UpscalerReasons, UpscalerTechnique,
};

use crate::CameraMode;
use crate::bench::Bench;
use crate::device::{DeviceRow, Devices};
use crate::scenes::{self, Fit, PackState, SceneChangeRequest, SceneId, SelectedScene};

// The menu's own colours: near black, with one crimson. Everything is
// square-cornered.
const BG: Color = Color::srgb(0.043, 0.024, 0.027);
/// The crimson where it fills a button.
const ACCENT: Color = Color::srgb(0.784, 0.196, 0.290);
const ACCENT_HOVER: Color = Color::srgb(0.871, 0.275, 0.369);
/// The same crimson where it is a word or a line on black: lighter, to read.
const ACCENT_TEXT: Color = Color::srgb(0.941, 0.408, 0.486);
const INK: Color = Color::srgb(0.984, 0.953, 0.953);
const SOFT: Color = Color::srgb(0.804, 0.737, 0.745);
const MUTE: Color = Color::srgb(0.627, 0.553, 0.565);
const LINE: Color = Color::srgb(0.267, 0.192, 0.208);
/// The GPU memory warning, and what is written on it.
const WARN: Color = Color::srgb(0.941, 0.706, 0.161);
const ON_WARN: Color = Color::srgb(0.102, 0.078, 0.0);
const NO_PICTURE: Color = Color::srgb(0.12, 0.085, 0.092);
/// The darker square at the end of a filled button.
const CAP: Color = Color::srgba(0.0, 0.0, 0.0, 0.24);
/// A feature's tag, and an outlined button that is pointed at.
const TAG: Color = Color::srgba(1.0, 1.0, 1.0, 0.12);

/// The menu's one typeface: the system's own sans-serif, whichever is there.
const SANS: &str = "Segoe UI, Helvetica Neue, Noto Sans, DejaVu Sans, sans-serif";

/// The size the menu is drawn for. One rem is one pixel of it.
const DRAWN: Vec2 = Vec2::new(1600.0, 900.0);
/// The space at the screen's left and right.
const MARGIN: f32 = 64.0;
/// The type ramp: every size of letter in the menu is one of these.
const CAPTION: f32 = 11.0;
const SMALL: f32 = 12.0;
const LABEL: f32 = 14.0;
const BODY: f32 = 16.0;
const BUTTON: f32 = 18.0;
const LEAD: f32 = 22.0;
const LARGE: f32 = 28.0;
const TITLE: f32 = 52.0;
const DISPLAY: f32 = 76.0;
/// How many tiles the strip shows at once.
const SHOWN: usize = 7;
/// How many of a demo's features are tags under its name.
const TAGS: usize = 5;
/// How many lines each list of the panel can hold.
const LINES: usize = 8;

pub(crate) struct MainMenuPlugin {
    /// Open when the demo starts: a person started it and named no scene.
    pub open_at_start: bool,
    /// Open on the System screen, whose first rows choose the graphics API
    /// and GPU: the player asked to be asked at start (`device.rs`).
    pub ask_device: bool,
    /// The demo chosen at start, where not the first listed.
    pub chosen: Option<SceneId>,
}

impl Plugin for MainMenuPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(MainMenu {
            open: self.open_at_start,
            view: if self.ask_device {
                View::System
            } else {
                View::Home
            },
            selected: self
                .chosen
                .or_else(|| scenes::listed().first().copied())
                .unwrap_or_default(),
            first: 0,
            details: false,
            leave: false,
            close_when_shown: None,
            benchmark_when_shown: None,
            resume: CameraMode::default(),
            pictures: Vec::new(),
            page_pictures: Vec::new(),
        })
        // Nothing else in the demo measures in rem.
        .insert_resource(RemSize(1.0))
        .add_systems(Startup, spawn)
        .add_systems(
            Update,
            (follow_open, fit, scroll, keys, refresh, crop_pictures).chain(),
        )
        .add_observer(on_button);
    }
}

/// Which of the menu's screens is up.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    /// The chosen demo and the strip.
    Home,
    /// Every demo as a grid.
    All,
    /// What this machine runs.
    System,
}

/// The main menu's state.
#[derive(Resource)]
pub(crate) struct MainMenu {
    open: bool,
    view: View,
    /// The demo the screen is about.
    selected: SceneId,
    /// The first demo the strip shows.
    first: usize,
    /// The panel of what the demo shows is open.
    details: bool,
    /// The menu was asked for from a demo: the demo is left.
    leave: bool,
    /// A pack on its way to being shown: the menu closes when it is up.
    close_when_shown: Option<SceneId>,
    /// And is benchmarked once it is.
    benchmark_when_shown: Option<SceneId>,
    /// The camera mode to go back to when a script closes the menu over a
    /// scene (`set_open`). A demo that is run keeps the mode it opens in.
    resume: CameraMode,
    /// Each pack's title picture, where it has one.
    pictures: Vec<(SceneId, Handle<Image>)>,
    /// Each pack's second picture, for the screen behind, where it has one.
    page_pictures: Vec<(SceneId, Handle<Image>)>,
}

/// Where the strip starts so that the demo at `index` is in it, moved as
/// little as can be from `first`.
fn kept_in_strip(first: usize, index: usize, count: usize) -> usize {
    let last = count.saturating_sub(SHOWN);
    let first = if index < first {
        index
    } else if index >= first + SHOWN {
        index + 1 - SHOWN
    } else {
        first
    };
    first.min(last)
}

/// Where the strip starts so that the demo at `index` is in its middle.
fn middled_in_strip(index: usize, count: usize) -> usize {
    index
        .saturating_sub(SHOWN / 2)
        .min(count.saturating_sub(SHOWN))
}

/// The strip moved by `by` tiles, as far as its ends.
fn stepped(first: usize, by: isize, count: usize) -> usize {
    let last = count.saturating_sub(SHOWN) as isize;
    (first as isize + by).clamp(0, last) as usize
}

impl MainMenu {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Shows or hides the menu over whatever is up, as the dev API does.
    pub(crate) fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Leaves the demo for the main menu, as the Esc menu's "Main menu"
    /// does.
    pub(crate) fn show(&mut self) {
        self.open = true;
        self.view = View::Home;
        self.leave = true;
    }

    /// Chooses `scene`, as a click on it among all the demos: the strip is
    /// brought round to it.
    pub(crate) fn choose(&mut self, scene: SceneId) {
        let all = scenes::listed();
        self.view = View::Home;
        // A pack the menu does not list (a debug pack opened by name) leaves
        // the choice on the first demo.
        let index = all.iter().position(|one| *one == scene).unwrap_or(0);
        self.selected = all.get(index).copied().unwrap_or(scene);
        self.first = middled_in_strip(index, all.len());
    }

    pub(crate) fn chosen(&self) -> SceneId {
        self.selected
    }

    /// The screen that is up, as the dev API names it.
    pub(crate) fn view_name(&self) -> &'static str {
        match self.view {
            View::Home => "demos",
            View::All => "all",
            View::System => "system",
        }
    }

    /// Puts up the screen the dev API names. False for a name it has not.
    pub(crate) fn set_view(&mut self, name: &str) -> bool {
        self.view = match name {
            "demos" => View::Home,
            "all" => View::All,
            "system" => View::System,
            _ => return false,
        };
        true
    }

    pub(crate) fn details(&self) -> bool {
        self.details
    }

    /// Opens or shuts the panel of what the demo shows.
    pub(crate) fn set_details(&mut self, open: bool) {
        self.details = open;
    }

    /// The chosen demo's neighbour, `by` places along: the strip follows.
    fn move_choice(&mut self, by: isize) {
        let all = scenes::listed();
        let Some(index) = all.iter().position(|one| *one == self.selected) else {
            return;
        };
        let index = (index as isize + by).clamp(0, all.len() as isize - 1) as usize;
        self.selected = all[index];
        self.first = kept_in_strip(self.first, index, all.len());
    }

    fn picture(&self, scene: SceneId) -> Option<Handle<Image>> {
        self.pictures
            .iter()
            .find(|(of, _)| *of == scene)
            .map(|(_, picture)| picture.clone())
    }

    /// The picture behind a demo's screen: its own, or its tile's again.
    fn page_picture(&self, scene: SceneId) -> Option<Handle<Image>> {
        self.page_pictures
            .iter()
            .find(|(of, _)| *of == scene)
            .map(|(_, picture)| picture.clone())
            .or_else(|| self.picture(scene))
    }
}

#[derive(Component)]
struct MainMenuRoot;

/// What a button of the menu does.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum MainMenuButton {
    /// The top right: what this machine runs, and back.
    System,
    Quit,
    /// From all the demos, or from the system, back to the chosen demo.
    Back,
    /// Run the chosen demo, or download it if it is not here.
    Run,
    /// Run it and measure it.
    Benchmark,
    /// Open or shut the panel of what the demo shows.
    Details,
    /// Every demo as a grid.
    AllDemos,
    /// The strip, one tile along: -1 towards its start, 1 towards its end.
    Step(i8),
    /// A tile of the strip, counted from its left.
    Tile(u8),
    /// A demo among all of them.
    Card(SceneId),
    /// An arrow of a row of the graphics API and GPU: -1 or 1.
    DeviceStep(DeviceRow, i8),
    /// Start the demo again on the API and GPU chosen.
    DeviceRestart,
}

/// One of the panel's two lists.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Demonstrates,
    Tests,
}

/// A text of the menu that follows what it shows.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum MainMenuText {
    Adapter,
    /// "04 / 12" and the demo's version.
    Place,
    Name,
    Tagline,
    About,
    Tag(u8),
    Notice,
    Run,
    Benchmark,
    /// The arrow at the Benchmark button's end.
    BenchmarkArrow,
    Details,
    /// Which tiles the strip shows, "03-09", or how many demos there are
    /// where it holds them all.
    Showing,
    /// The words after it: "OF 12 DEMOS", or "DEMOS".
    Count,
    TileName(u8),
    TileStatus(u8),
    Arrow(i8),
    /// All the demos in a line: how many, ready, to download.
    Tally,
    CardName(SceneId),
    CardStatus(SceneId),
    Item(List, u8),
    Facts,
    System,
    Targets,
    /// A row's value of the graphics API and GPU.
    Device(DeviceRow),
    /// The line under those rows.
    DeviceNote,
}

/// A part of the menu that is shown, hidden or redrawn with what is chosen,
/// and is not a button.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The chosen demo's picture, behind everything.
    Backdrop,
    /// What darkens the picture behind all the demos and the system.
    Dim,
    Tag(u8),
    /// The GPU memory warning.
    Notice,
    /// What the demo demonstrates and tests.
    Panel,
    Heading(List),
    Item(List, u8),
    TilePicture(u8),
    TileBadge(u8),
    CardPicture(SceneId),
    CardBadge(SceneId),
    /// The square at the Benchmark button's end.
    BenchmarkCap,
    /// The sheet of the graphics API and GPU: there where it has a row.
    DeviceSheet,
    /// One of its rows: there where it has a choice.
    DeviceRow(DeviceRow),
}

/// A picture that fills its box and is cut to it, not squeezed into it.
#[derive(Component)]
struct Cropped;

/// What the mouse wheel moves up and down.
#[derive(Component)]
struct Scrolls;

/// A size on disk or to download, as a person reads it.
fn size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

fn mib_as_gb(mib: u64) -> String {
    format!("{:.1} GB", mib as f64 / 1024.0)
}

/// A length of the drawing.
fn u(length: f32) -> Val {
    Val::Rem(length)
}

fn font(size: f32, weight: FontWeight) -> TextFont {
    let mut font = TextFont::from_font_size(FontSize::Rem(size));
    font.font = FontSource::Families(SANS.into());
    font.weight = weight;
    font
}

/// Words that stay as they are, their letters `spaced` apart.
fn words(text: &str, font: TextFont, colour: Color, spaced: f32) -> impl Bundle {
    (
        Text::new(text),
        font,
        TextColor(colour),
        LetterSpacing::Rem(spaced),
    )
}

/// Words that `refresh` writes.
fn line(kind: MainMenuText, font: TextFont, colour: Color, spaced: f32) -> impl Bundle {
    (
        kind,
        Text::new(""),
        font,
        TextColor(colour),
        LetterSpacing::Rem(spaced),
    )
}

/// Words that stay on one line.
fn one_line() -> TextLayout {
    TextLayout {
        linebreak: LineBreak::NoWrap,
        ..default()
    }
}

fn column(gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        row_gap: u(gap),
        ..default()
    }
}

/// The whole screen.
fn whole() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(0.0),
        top: px(0.0),
        width: percent(100.0),
        height: percent(100.0),
        ..default()
    }
}

/// The menu's black at `alpha`.
fn veil(alpha: f32) -> Color {
    BG.with_alpha(alpha)
}

/// The menu's black fading along `angle`: each stop an alpha and where it
/// is, in percent.
fn fade(angle: f32, stops: &[(f32, f32)]) -> BackgroundGradient {
    BackgroundGradient(vec![Gradient::Linear(LinearGradient::new(
        angle,
        stops
            .iter()
            .map(|(alpha, at)| ColorStop::percent(veil(*alpha), *at))
            .collect(),
    ))])
}

/// A button that is only its words, with a rule under them.
fn worded(
    parent: &mut ChildSpawnerCommands,
    kind: MainMenuButton,
    rule: Color,
    words: impl Bundle,
) {
    parent
        .spawn((
            kind,
            UiButton,
            Hovered::default(),
            Node {
                padding: UiRect::bottom(u(4.0)),
                border: UiRect::bottom(px(1.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(rule),
        ))
        .with_children(|button| {
            button.spawn(words);
        });
}

/// The shape of a button with a square at its end.
struct Capped {
    high: f32,
    /// The least it is wide.
    wide: f32,
    /// The space at each side of its words.
    pad: f32,
    /// The square's width.
    cap: f32,
    /// The square is at the left and its arrow points left: a way back.
    back: bool,
    /// Outlined, not filled.
    outlined: bool,
}

/// A button with a square at its end holding an arrow: filled with the
/// crimson, or outlined. `arrow` is the arrow's own bundle, for one that
/// changes.
fn capped(
    parent: &mut ChildSpawnerCommands,
    kind: MainMenuButton,
    shape: Capped,
    words: impl Bundle,
    cap: impl Bundle,
    arrow: impl Bundle,
) {
    parent
        .spawn((
            kind,
            UiButton,
            Hovered::default(),
            Node {
                height: u(shape.high),
                min_width: u(shape.wide),
                flex_shrink: 0.0,
                flex_direction: if shape.back {
                    FlexDirection::RowReverse
                } else {
                    FlexDirection::Row
                },
                border: UiRect::all(px(if shape.outlined { 1.0 } else { 0.0 })),
                ..default()
            },
            BackgroundColor(if shape.outlined { veil(0.6) } else { ACCENT }),
            BorderColor::all(if shape.outlined { INK } else { Color::NONE }),
        ))
        .with_children(|button| {
            button
                .spawn(Node {
                    flex_grow: 1.0,
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(u(shape.pad), px(0.0)),
                    ..default()
                })
                .with_children(|label| {
                    label.spawn(words);
                });
            let edge = if !shape.outlined {
                UiRect::all(px(0.0))
            } else if shape.back {
                UiRect::right(px(1.0))
            } else {
                UiRect::left(px(1.0))
            };
            button
                .spawn((
                    cap,
                    Node {
                        width: u(shape.cap),
                        flex_shrink: 0.0,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        // The arrow sits low in its line.
                        padding: UiRect::bottom(u(4.0)),
                        border: edge,
                        ..default()
                    },
                    BackgroundColor(if shape.outlined { Color::NONE } else { CAP }),
                    BorderColor::all(INK),
                ))
                .with_children(|cap| {
                    cap.spawn(arrow);
                });
        });
}

/// The System screen's sheet of the graphics API and GPU: a row each, its
/// name, its value between two arrows, then a line of what happens, and the
/// button that starts the demo again on a new choice (`device.rs`).
fn device_sheet(sheet: &mut ChildSpawnerCommands) {
    sheet.spawn(words(
        "CHOOSE GPU AND API",
        font(SMALL, FontWeight::NORMAL),
        ACCENT_TEXT,
        3.0,
    ));
    let arrow = |parent: &mut ChildSpawnerCommands, row: DeviceRow, by: i8| {
        parent
            .spawn((
                MainMenuButton::DeviceStep(row, by),
                UiButton,
                Hovered::default(),
                Node {
                    width: u(32.0),
                    height: u(32.0),
                    flex_shrink: 0.0,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    // The arrow sits low in its line.
                    padding: UiRect::bottom(u(4.0)),
                    border: UiRect::all(px(1.0)),
                    ..default()
                },
                BackgroundColor(veil(0.6)),
                BorderColor::all(INK),
            ))
            .with_children(|button| {
                button.spawn(words(
                    if by < 0 { "\u{2039}" } else { "\u{203A}" },
                    font(LEAD, FontWeight::NORMAL),
                    INK,
                    0.0,
                ));
            });
    };
    for row in DeviceRow::ALL {
        sheet
            .spawn((
                Part::DeviceRow(row),
                Node {
                    align_items: AlignItems::Center,
                    column_gap: u(12.0),
                    ..default()
                },
            ))
            .with_children(|shown| {
                shown.spawn((
                    words(row.label(), font(BODY, FontWeight::NORMAL), SOFT, 0.0),
                    Node {
                        width: u(160.0),
                        ..default()
                    },
                ));
                arrow(shown, row, -1);
                shown
                    .spawn(Node {
                        width: u(400.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    })
                    .with_children(|value| {
                        value.spawn((
                            line(
                                MainMenuText::Device(row),
                                font(BODY, FontWeight::BOLD),
                                INK,
                                0.0,
                            ),
                            one_line(),
                        ));
                    });
                arrow(shown, row, 1);
            });
    }
    sheet.spawn(line(
        MainMenuText::DeviceNote,
        font(SMALL, FontWeight::NORMAL),
        MUTE,
        0.0,
    ));
    sheet.spawn(Node::default()).with_children(|left| {
        capped(
            left,
            MainMenuButton::DeviceRestart,
            Capped {
                high: 40.0,
                wide: 0.0,
                pad: 20.0,
                cap: 40.0,
                back: false,
                outlined: false,
            },
            words(
                "RESTART ON IT",
                font(SMALL, FontWeight::BOLD),
                Color::WHITE,
                2.0,
            ),
            (),
            words(
                "\u{203A}",
                font(LEAD, FontWeight::NORMAL),
                Color::WHITE,
                0.0,
            ),
        );
    });
}

/// The mark on a picture whose demo uses more GPU memory than there is.
fn badge(parent: &mut ChildSpawnerCommands, part: Part) {
    parent
        .spawn((
            part,
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                right: px(0.0),
                top: px(0.0),
                width: u(24.0),
                height: u(24.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(WARN),
        ))
        .with_children(|badge| {
            badge.spawn(words("!", font(LABEL, FontWeight::BLACK), ON_WARN, 0.0));
        });
}

/// The head of a screen that is not the chosen demo's: what it is, a line
/// about it, and the way back.
fn head(parent: &mut ChildSpawnerCommands, title: &str, about: Option<MainMenuText>) {
    parent
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: u(MARGIN),
            right: u(MARGIN),
            top: u(100.0),
            align_items: AlignItems::FlexEnd,
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        })
        .with_children(|head| {
            head.spawn(Node {
                align_items: AlignItems::FlexEnd,
                column_gap: u(24.0),
                ..default()
            })
            .with_children(|title_row| {
                title_row.spawn(words(title, font(TITLE, FontWeight::BLACK), INK, -1.0));
                if let Some(about) = about {
                    title_row.spawn((
                        line(about, font(LABEL, FontWeight::NORMAL), MUTE, 0.0),
                        Node {
                            margin: UiRect::bottom(u(12.0)),
                            ..default()
                        },
                    ));
                }
            });
            head.spawn(Node {
                margin: UiRect::bottom(u(12.0)),
                ..default()
            })
            .with_children(|back| {
                capped(
                    back,
                    MainMenuButton::Back,
                    Capped {
                        high: 32.0,
                        wide: 0.0,
                        pad: 16.0,
                        cap: 32.0,
                        back: true,
                        outlined: false,
                    },
                    words("BACK", font(SMALL, FontWeight::BOLD), Color::WHITE, 2.0),
                    (),
                    words(
                        "\u{2039}",
                        font(LEAD, FontWeight::NORMAL),
                        Color::WHITE,
                        0.0,
                    ),
                );
            });
        });
}

/// The largest side a pack's card is kept at: it is shown a few hundred
/// pixels across, so its 1600 would be held for nothing.
const CARD_LARGEST: u32 = 800;

fn spawn(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut menu: ResMut<MainMenu>,
    roles: Option<Res<bevy_render_targets::bevy_textures::TextureRoles>>,
) {
    let all = scenes::listed();
    menu.selected = all.first().copied().unwrap_or_default();
    // On the GPU only: nothing reads a picture's texels on the CPU, and with
    // every pack's card and page picture both copies were about 200 MB each.
    let gpu_only = |path: String| -> Handle<Image> {
        asset_server
            .load_builder()
            .with_settings(|settings: &mut bevy::image::ImageLoaderSettings| {
                settings.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
            })
            .load(path)
    };
    for scene in &all {
        let Some(pack) = scene.pack() else {
            continue;
        };
        if let Some(card) = pack.manifest.card.as_deref()
            && pack.has_file(card)
        {
            let path = pack.asset(card);
            if let Some(roles) = roles.as_deref() {
                roles.show(path.clone(), CARD_LARGEST);
            }
            menu.pictures.push((*scene, gpu_only(path)));
        }
        if let Some(picture) = pack.manifest.page.picture.as_deref()
            && pack.has_file(picture)
        {
            menu.page_pictures
                .push((*scene, gpu_only(pack.asset(picture))));
        }
    }
    let tagline = |scene: SceneId| -> String {
        scene.pack().map_or(String::new(), |pack| {
            if pack.manifest.page.tagline.is_empty() {
                pack.manifest.summary
            } else {
                pack.manifest.page.tagline
            }
        })
    };

    commands
        .spawn((
            MainMenuRoot,
            whole(),
            BackgroundColor(BG),
            // Over the loading screen too: the menu is what a person sees
            // first.
            GlobalZIndex(1100),
            if menu.open {
                Visibility::Visible
            } else {
                Visibility::Hidden
            },
        ))
        .with_children(|root| {
            // The chosen demo's picture, and what makes it a ground to read
            // on: dark at the left under the words, at the foot under the
            // strip, and at the top under the bar.
            root.spawn((
                Part::Backdrop,
                Cropped,
                ImageNode::default().with_color(Color::NONE),
                whole(),
            ));
            root.spawn((
                whole(),
                fade(
                    LinearGradient::TO_RIGHT,
                    &[(0.94, 0.0), (0.86, 34.0), (0.25, 66.0), (0.1, 100.0)],
                ),
            ));
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    bottom: px(0.0),
                    width: percent(100.0),
                    height: u(300.0),
                    ..default()
                },
                fade(
                    LinearGradient::TO_TOP,
                    &[(0.97, 0.0), (0.8, 45.0), (0.0, 100.0)],
                ),
            ));
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0.0),
                    top: px(0.0),
                    width: percent(100.0),
                    height: u(128.0),
                    ..default()
                },
                fade(
                    LinearGradient::TO_BOTTOM,
                    &[(0.88, 0.0), (0.6, 50.0), (0.0, 100.0)],
                ),
            ));
            root.spawn((
                Part::Dim,
                Node {
                    display: Display::None,
                    ..whole()
                },
                BackgroundColor(veil(0.9)),
            ));

            // The chosen demo, and the strip.
            root.spawn((View::Home, whole())).with_children(|home| {
                home.spawn(Node {
                    position_type: PositionType::Absolute,
                    left: u(MARGIN),
                    top: u(104.0),
                    width: u(640.0),
                    align_items: AlignItems::FlexStart,
                    ..column(0.0)
                })
                .with_children(|main| {
                    main.spawn(line(
                        MainMenuText::Place,
                        font(LABEL, FontWeight::NORMAL),
                        ACCENT_TEXT,
                        2.0,
                    ));
                    main.spawn((
                        line(
                            MainMenuText::Name,
                            font(DISPLAY, FontWeight::BLACK),
                            INK,
                            -2.0,
                        ),
                        LineHeight::RelativeToFont(0.98),
                        Node {
                            margin: UiRect::top(u(8.0)),
                            ..default()
                        },
                    ));
                    main.spawn((
                        line(
                            MainMenuText::Tagline,
                            font(LEAD, FontWeight::NORMAL),
                            INK,
                            0.0,
                        ),
                        Node {
                            margin: UiRect::top(u(12.0)),
                            ..default()
                        },
                    ));
                    main.spawn((
                        line(
                            MainMenuText::About,
                            font(BODY, FontWeight::NORMAL),
                            SOFT,
                            0.0,
                        ),
                        LineHeight::RelativeToFont(1.5),
                        Node {
                            margin: UiRect::top(u(12.0)),
                            max_width: u(576.0),
                            ..default()
                        },
                    ));
                    main.spawn(Node {
                        flex_wrap: FlexWrap::Wrap,
                        column_gap: u(8.0),
                        row_gap: u(8.0),
                        margin: UiRect::top(u(16.0)),
                        ..default()
                    })
                    .with_children(|tags| {
                        for tag in 0..TAGS as u8 {
                            tags.spawn((
                                Part::Tag(tag),
                                Node {
                                    display: Display::None,
                                    padding: UiRect::axes(u(8.0), u(4.0)),
                                    ..default()
                                },
                                BackgroundColor(TAG),
                            ))
                            .with_children(|one| {
                                one.spawn(line(
                                    MainMenuText::Tag(tag),
                                    font(CAPTION, FontWeight::NORMAL),
                                    INK,
                                    1.0,
                                ));
                            });
                        }
                    });
                    main.spawn((
                        Part::Notice,
                        Node {
                            display: Display::None,
                            margin: UiRect::top(u(12.0)),
                            padding: UiRect::axes(u(12.0), u(8.0)),
                            ..default()
                        },
                        BackgroundColor(WARN),
                    ))
                    .with_children(|notice| {
                        notice.spawn(line(
                            MainMenuText::Notice,
                            font(LABEL, FontWeight::NORMAL),
                            ON_WARN,
                            0.0,
                        ));
                    });
                    main.spawn(Node {
                        margin: UiRect::top(u(16.0)),
                        column_gap: u(12.0),
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|acts| {
                        capped(
                            acts,
                            MainMenuButton::Run,
                            Capped {
                                high: 56.0,
                                wide: 248.0,
                                pad: 24.0,
                                cap: 56.0,
                                back: false,
                                outlined: false,
                            },
                            line(
                                MainMenuText::Run,
                                font(BUTTON, FontWeight::BLACK),
                                Color::WHITE,
                                2.0,
                            ),
                            (),
                            words(
                                "\u{203A}",
                                font(LARGE, FontWeight::NORMAL),
                                Color::WHITE,
                                0.0,
                            ),
                        );
                        capped(
                            acts,
                            MainMenuButton::Benchmark,
                            Capped {
                                high: 56.0,
                                wide: 0.0,
                                pad: 24.0,
                                cap: 56.0,
                                back: false,
                                outlined: true,
                            },
                            line(
                                MainMenuText::Benchmark,
                                font(LABEL, FontWeight::NORMAL),
                                INK,
                                2.0,
                            ),
                            Part::BenchmarkCap,
                            line(
                                MainMenuText::BenchmarkArrow,
                                font(LARGE, FontWeight::NORMAL),
                                INK,
                                0.0,
                            ),
                        );
                        acts.spawn(Node {
                            margin: UiRect::left(u(12.0)),
                            ..default()
                        })
                        .with_children(|more| {
                            worded(
                                more,
                                MainMenuButton::Details,
                                ACCENT_TEXT,
                                line(
                                    MainMenuText::Details,
                                    font(LABEL, FontWeight::NORMAL),
                                    ACCENT_TEXT,
                                    2.0,
                                ),
                            );
                        });
                    });
                });

                // What the demo demonstrates and tests.
                home.spawn((
                    Part::Panel,
                    Node {
                        display: Display::None,
                        position_type: PositionType::Absolute,
                        right: u(MARGIN),
                        top: u(104.0),
                        width: u(472.0),
                        padding: UiRect::axes(u(24.0), u(24.0)),
                        border: UiRect::all(px(1.0)),
                        ..column(0.0)
                    },
                    BackgroundColor(veil(0.9)),
                    BorderColor::all(LINE),
                ))
                .with_children(|panel| {
                    for (list, title) in [
                        (List::Demonstrates, "WHAT IT DEMONSTRATES"),
                        (List::Tests, "WHAT IT TESTS"),
                    ] {
                        panel.spawn((
                            Part::Heading(list),
                            words(title, font(SMALL, FontWeight::NORMAL), ACCENT_TEXT, 3.0),
                            Node {
                                margin: UiRect::bottom(u(8.0)),
                                ..default()
                            },
                        ));
                        for item in 0..LINES as u8 {
                            panel
                                .spawn((
                                    Part::Item(list, item),
                                    Node {
                                        display: Display::None,
                                        column_gap: u(12.0),
                                        margin: UiRect::bottom(u(4.0)),
                                        ..default()
                                    },
                                ))
                                .with_children(|row| {
                                    row.spawn((
                                        Node {
                                            width: u(8.0),
                                            height: u(8.0),
                                            margin: UiRect::top(u(4.0)),
                                            flex_shrink: 0.0,
                                            ..default()
                                        },
                                        BackgroundColor(ACCENT),
                                    ));
                                    row.spawn(line(
                                        MainMenuText::Item(list, item),
                                        font(LABEL, FontWeight::NORMAL),
                                        INK,
                                        0.0,
                                    ));
                                });
                        }
                        // The space under a list.
                        panel.spawn((
                            Part::Heading(list),
                            Node {
                                height: u(12.0),
                                ..default()
                            },
                        ));
                    }
                    panel.spawn((
                        line(
                            MainMenuText::Facts,
                            font(SMALL, FontWeight::NORMAL),
                            MUTE,
                            0.0,
                        ),
                        LineHeight::RelativeToFont(1.5),
                    ));
                });

                // The strip.
                home.spawn(Node {
                    position_type: PositionType::Absolute,
                    left: u(MARGIN),
                    // As wide as its seven tiles, however wide the window:
                    // the arrows and the button stay at the strip's ends.
                    width: u(DRAWN.x - 2.0 * MARGIN),
                    bottom: u(32.0),
                    ..column(0.0)
                })
                .with_children(|foot| {
                    foot.spawn(Node {
                        height: u(32.0),
                        margin: UiRect::bottom(u(12.0)),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    })
                    .with_children(|over| {
                        over.spawn(Node::default()).with_children(|count| {
                            count.spawn(line(
                                MainMenuText::Showing,
                                font(SMALL, FontWeight::NORMAL),
                                INK,
                                3.0,
                            ));
                            count.spawn(line(
                                MainMenuText::Count,
                                font(SMALL, FontWeight::NORMAL),
                                MUTE,
                                3.0,
                            ));
                        });
                        capped(
                            over,
                            MainMenuButton::AllDemos,
                            Capped {
                                high: 32.0,
                                wide: 0.0,
                                pad: 16.0,
                                cap: 32.0,
                                back: false,
                                outlined: false,
                            },
                            words(
                                "ALL DEMOS",
                                font(SMALL, FontWeight::BOLD),
                                Color::WHITE,
                                2.0,
                            ),
                            (),
                            words(
                                "\u{203A}",
                                font(LEAD, FontWeight::NORMAL),
                                Color::WHITE,
                                0.0,
                            ),
                        );
                    });
                    foot.spawn(Node {
                        height: u(156.0),
                        column_gap: u(12.0),
                        align_items: AlignItems::FlexEnd,
                        ..default()
                    })
                    .with_children(|strip| {
                        for tile in 0..SHOWN as u8 {
                            strip
                                .spawn((
                                    MainMenuButton::Tile(tile),
                                    UiButton,
                                    Hovered::default(),
                                    Node {
                                        display: Display::None,
                                        width: u(200.0),
                                        flex_shrink: 0.0,
                                        ..column(0.0)
                                    },
                                    BackgroundColor(Color::NONE),
                                    BorderColor::all(Color::NONE),
                                ))
                                .with_children(|one| {
                                    one.spawn((
                                        Part::TilePicture(tile),
                                        Cropped,
                                        ImageNode::default().with_color(Color::NONE),
                                        Node {
                                            width: percent(100.0),
                                            height: u(112.0),
                                            border: UiRect::all(px(2.0)),
                                            ..default()
                                        },
                                        BackgroundColor(NO_PICTURE),
                                        BorderColor::all(LINE),
                                    ))
                                    .with_children(
                                        |picture| {
                                            badge(picture, Part::TileBadge(tile));
                                        },
                                    );
                                    one.spawn(Node {
                                        height: u(20.0),
                                        margin: UiRect::top(u(8.0)),
                                        align_items: AlignItems::Center,
                                        justify_content: JustifyContent::SpaceBetween,
                                        ..default()
                                    })
                                    .with_children(|name| {
                                        name.spawn((
                                            line(
                                                MainMenuText::TileName(tile),
                                                font(LABEL, FontWeight::NORMAL),
                                                INK,
                                                1.0,
                                            ),
                                            one_line(),
                                        ));
                                        name.spawn((
                                            line(
                                                MainMenuText::TileStatus(tile),
                                                font(CAPTION, FontWeight::NORMAL),
                                                MUTE,
                                                1.0,
                                            ),
                                            one_line(),
                                        ));
                                    });
                                });
                        }
                    });
                    // The arrows stand in the screen's margins, so the tiles
                    // are where they were when the arrows come.
                    for step in [-1i8, 1] {
                        let aside = u(-(32.0 + 12.0));
                        foot.spawn((
                            MainMenuButton::Step(step),
                            UiButton,
                            Hovered::default(),
                            Node {
                                display: Display::None,
                                position_type: PositionType::Absolute,
                                left: if step < 0 { aside } else { Val::Auto },
                                right: if step > 0 { aside } else { Val::Auto },
                                bottom: u(28.0),
                                width: u(32.0),
                                height: u(112.0),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                padding: UiRect::bottom(u(4.0)),
                                ..default()
                            },
                            BackgroundColor(ACCENT),
                            BorderColor::all(Color::NONE),
                        ))
                        .with_children(|button| {
                            button.spawn(line(
                                MainMenuText::Arrow(step),
                                font(LARGE, FontWeight::NORMAL),
                                Color::WHITE,
                                0.0,
                            ));
                        });
                    }
                });
            });

            // Every demo.
            root.spawn((
                View::All,
                Node {
                    display: Display::None,
                    ..whole()
                },
            ))
            .with_children(|every| {
                head(every, "All demos", Some(MainMenuText::Tally));
                every
                    .spawn((
                        Scrolls,
                        ScrollPosition::default(),
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(MARGIN),
                            right: u(MARGIN),
                            top: u(184.0),
                            bottom: u(32.0),
                            flex_wrap: FlexWrap::Wrap,
                            align_content: AlignContent::FlexStart,
                            column_gap: u(8.0),
                            row_gap: u(24.0),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        },
                    ))
                    .with_children(|grid| {
                        for scene in &all {
                            grid.spawn((
                                MainMenuButton::Card(*scene),
                                UiButton,
                                Hovered::default(),
                                Node {
                                    // Five across.
                                    width: u(288.0),
                                    flex_shrink: 0.0,
                                    ..column(0.0)
                                },
                                BackgroundColor(Color::NONE),
                                BorderColor::all(Color::NONE),
                            ))
                            .with_children(|card| {
                                card.spawn((
                                    Part::CardPicture(*scene),
                                    Cropped,
                                    match menu.picture(*scene) {
                                        Some(picture) => ImageNode::new(picture),
                                        None => ImageNode::default().with_color(Color::NONE),
                                    },
                                    Node {
                                        width: percent(100.0),
                                        height: u(160.0),
                                        border: UiRect::all(px(2.0)),
                                        ..default()
                                    },
                                    BackgroundColor(NO_PICTURE),
                                    BorderColor::all(LINE),
                                ))
                                .with_children(|picture| {
                                    badge(picture, Part::CardBadge(*scene));
                                });
                                card.spawn(Node {
                                    height: u(20.0),
                                    margin: UiRect::top(u(8.0)),
                                    align_items: AlignItems::Center,
                                    justify_content: JustifyContent::SpaceBetween,
                                    ..default()
                                })
                                .with_children(|name| {
                                    name.spawn((
                                        line(
                                            MainMenuText::CardName(*scene),
                                            font(LABEL, FontWeight::NORMAL),
                                            INK,
                                            1.0,
                                        ),
                                        one_line(),
                                    ));
                                    name.spawn((
                                        line(
                                            MainMenuText::CardStatus(*scene),
                                            font(CAPTION, FontWeight::NORMAL),
                                            MUTE,
                                            1.0,
                                        ),
                                        one_line(),
                                    ));
                                });
                                card.spawn(Node {
                                    width: percent(100.0),
                                    overflow: Overflow::clip(),
                                    ..default()
                                })
                                .with_children(|about| {
                                    about.spawn((
                                        words(
                                            &tagline(*scene),
                                            font(SMALL, FontWeight::NORMAL),
                                            MUTE,
                                            0.0,
                                        ),
                                        one_line(),
                                    ));
                                });
                            });
                        }
                    });
            });

            // What this machine can run.
            root.spawn((
                View::System,
                Node {
                    display: Display::None,
                    ..whole()
                },
            ))
            .with_children(|system| {
                head(system, "This system", None);
                system
                    .spawn((
                        Scrolls,
                        ScrollPosition::default(),
                        Node {
                            position_type: PositionType::Absolute,
                            left: u(MARGIN),
                            right: u(MARGIN),
                            top: u(184.0),
                            bottom: u(32.0),
                            overflow: Overflow::scroll_y(),
                            ..column(0.0)
                        },
                    ))
                    .with_children(|body| {
                        // The graphics API and GPU, first: "Ask each time"
                        // opens the menu here (`device.rs`).
                        body.spawn((
                            Part::DeviceSheet,
                            Node {
                                flex_shrink: 0.0,
                                padding: UiRect::axes(u(28.0), u(24.0)),
                                border: UiRect::all(px(1.0)),
                                margin: UiRect::bottom(u(16.0)),
                                ..column(12.0)
                            },
                            BackgroundColor(veil(0.6)),
                            BorderColor::all(LINE),
                        ))
                        .with_children(device_sheet);
                        body.spawn((
                            Node {
                                flex_shrink: 0.0,
                                padding: UiRect::axes(u(28.0), u(24.0)),
                                border: UiRect::all(px(1.0)),
                                ..column(10.0)
                            },
                            BackgroundColor(veil(0.6)),
                            BorderColor::all(LINE),
                        ))
                        .with_children(|sheet| {
                            sheet.spawn((
                                line(
                                    MainMenuText::System,
                                    font(BODY, FontWeight::NORMAL),
                                    INK,
                                    0.0,
                                ),
                                LineHeight::RelativeToFont(1.5),
                            ));
                            sheet.spawn((
                                words(
                                    "RENDER TARGETS ON THIS SYSTEM",
                                    font(SMALL, FontWeight::NORMAL),
                                    ACCENT_TEXT,
                                    3.0,
                                ),
                                Node {
                                    margin: UiRect::top(u(12.0)),
                                    ..default()
                                },
                            ));
                            sheet.spawn((
                                line(
                                    MainMenuText::Targets,
                                    font(BODY, FontWeight::NORMAL),
                                    INK,
                                    0.0,
                                ),
                                LineHeight::RelativeToFont(1.5),
                            ));
                        });
                    });
            });

            // The bar, over every screen: what this is, the machine, and
            // the way to the system and out.
            root.spawn(Node {
                position_type: PositionType::Absolute,
                left: u(MARGIN),
                right: u(MARGIN),
                top: u(32.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|bar| {
                bar.spawn(words(
                    "BEVY RENDER TARGETS",
                    font(LABEL, FontWeight::BOLD),
                    ACCENT_TEXT,
                    4.0,
                ));
                bar.spawn(Node {
                    align_items: AlignItems::Center,
                    column_gap: u(32.0),
                    ..default()
                })
                .with_children(|right| {
                    right.spawn(line(
                        MainMenuText::Adapter,
                        font(SMALL, FontWeight::NORMAL),
                        MUTE,
                        0.0,
                    ));
                    for (kind, name) in [
                        (MainMenuButton::System, "SYSTEM"),
                        (MainMenuButton::Quit, "QUIT"),
                    ] {
                        worded(
                            right,
                            kind,
                            Color::NONE,
                            words(name, font(LABEL, FontWeight::NORMAL), INK, 3.0),
                        );
                    }
                });
            });
        });
}

/// Shows and hides the menu, leaves a demo for it, and holds the view still
/// while it is up.
#[allow(clippy::too_many_arguments)]
fn follow_open(
    mut menu: ResMut<MainMenu>,
    selected: Res<SelectedScene>,
    bench: Option<Res<Bench>>,
    mut request: ResMut<SceneChangeRequest>,
    mut mode: ResMut<CameraMode>,
    mut free_cameras: Query<&mut FreeCameraState, crate::MainView>,
    mut cursors: Query<&mut CursorOptions>,
    mut roots: Query<&mut Visibility, With<MainMenuRoot>>,
    mut was_open: Local<bool>,
    mut commands: Commands,
) {
    // Asked for from a demo: the demo goes, and the menu has nothing behind
    // it. It comes back on the demo that was left.
    if std::mem::take(&mut menu.leave) && !selected.0.is_menu() {
        menu.choose(selected.0);
        request.0 = Some(scenes::menu());
    }
    // The pack that was asked for is the one being shown: out of its way.
    // The scene opens in its own camera mode, which stays.
    let mut started = false;
    if menu.close_when_shown == Some(selected.0) {
        menu.close_when_shown = None;
        menu.open = false;
        started = true;
        // The benchmark waits for the scene to be ready by itself.
        if menu.benchmark_when_shown.take() == Some(selected.0)
            && bench.is_none_or(|bench| !bench.running())
        {
            commands.insert_resource(Bench::for_player());
        }
    }
    if menu.open == *was_open {
        return;
    }
    *was_open = menu.open;
    for mut visibility in &mut roots {
        *visibility = if menu.open {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if menu.open {
        menu.resume = *mode;
        *mode = CameraMode::Static;
        for mut free_camera in &mut free_cameras {
            free_camera.enabled = false;
            free_camera.velocity = Vec3::ZERO;
        }
        for mut cursor in &mut cursors {
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        }
    } else {
        // Closed over a scene that was up all along (a script's
        // `main_menu=off`): back to the mode it was in.
        if !started {
            *mode = menu.resume;
        }
        for mut free_camera in &mut free_cameras {
            free_camera.enabled = *mode != CameraMode::Static;
            free_camera.velocity = Vec3::ZERO;
        }
    }
}

/// Scales the menu to the window: one rem is one pixel of the drawing, made
/// as large as lets the whole drawing in.
fn fit(roots: Query<&ComputedNode, With<MainMenuRoot>>, mut rem: ResMut<RemSize>) {
    let Ok(root) = roots.single() else {
        return;
    };
    let window = root.size() * root.inverse_scale_factor();
    if window.x < 1.0 || window.y < 1.0 {
        return;
    }
    let scale = (window.x / DRAWN.x).min(window.y / DRAWN.y).max(0.25);
    if (rem.0 - scale).abs() > 1e-4 {
        rem.0 = scale;
    }
}

/// The mouse wheel: the strip along by a tile on the chosen demo's screen,
/// and the page up and down on the others.
fn scroll(
    mut wheel: MessageReader<MouseWheel>,
    mut menu: ResMut<MainMenu>,
    mut areas: Query<&mut ScrollPosition, With<Scrolls>>,
    mut shown: Local<Option<View>>,
) {
    let (mut by, mut tiles) = (0.0, 0.0);
    for turn in wheel.read() {
        match turn.unit {
            MouseScrollUnit::Line => {
                by -= turn.y * 60.0;
                tiles -= turn.y;
            }
            MouseScrollUnit::Pixel => {
                by -= turn.y;
                tiles -= turn.y / 60.0;
            }
        }
    }
    if !menu.open {
        return;
    }
    // Another screen starts at its top.
    let changed = shown.replace(menu.view) != Some(menu.view);
    if menu.view == View::Home {
        let step = tiles.round() as isize;
        if step != 0 {
            let moved = stepped(menu.first, step, scenes::listed().len());
            if moved != menu.first {
                menu.first = moved;
            }
        }
        return;
    }
    for mut area in &mut areas {
        if changed {
            area.0.y = 0.0;
        } else if by != 0.0 {
            // The layout keeps it inside what there is to scroll.
            area.0.y = (area.0.y + by).max(0.0);
        }
    }
}

/// Left and Right choose the demo before and after, on the chosen demo's
/// screen. Esc is the way back: from another screen to the chosen demo's,
/// and there it shuts the panel.
fn keys(keyboard: Res<ButtonInput<KeyCode>>, mut menu: ResMut<MainMenu>) {
    if !menu.open {
        return;
    }
    if keyboard.just_pressed(KeyCode::Escape) {
        if menu.view != View::Home {
            menu.view = View::Home;
        } else if menu.details {
            menu.details = false;
        }
    }
    if menu.view != View::Home {
        return;
    }
    if keyboard.just_pressed(KeyCode::ArrowLeft) {
        menu.move_choice(-1);
    }
    if keyboard.just_pressed(KeyCode::ArrowRight) {
        menu.move_choice(1);
    }
}

/// Cuts each picture to the shape of its box, about its middle.
fn crop_pictures(
    menu: Res<MainMenu>,
    images: Res<Assets<Image>>,
    mut pictures: Query<(&mut ImageNode, &ComputedNode), With<Cropped>>,
) {
    if !menu.open {
        return;
    }
    for (mut picture, computed) in &mut pictures {
        let boxed = computed.size();
        let Some(image) = images.get(&picture.image) else {
            continue;
        };
        let source = image.size_f32();
        if boxed.x < 1.0 || boxed.y < 1.0 || source.x < 1.0 || source.y < 1.0 {
            continue;
        }
        let shape = boxed.x / boxed.y;
        let rect = if source.x / source.y > shape {
            let wide = source.y * shape;
            Rect::new(
                (source.x - wide) / 2.0,
                0.0,
                (source.x + wide) / 2.0,
                source.y,
            )
        } else {
            let high = source.x / shape;
            Rect::new(
                0.0,
                (source.y - high) / 2.0,
                source.x,
                (source.y + high) / 2.0,
            )
        };
        if picture.rect != Some(rect) {
            picture.rect = Some(rect);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn on_button(
    activate: On<Activate>,
    buttons: Query<&MainMenuButton>,
    mut menu: ResMut<MainMenu>,
    selected: Res<SelectedScene>,
    bench: Option<Res<Bench>>,
    mut request: ResMut<SceneChangeRequest>,
    mut devices: Option<ResMut<Devices>>,
    mut exit: MessageWriter<AppExit>,
) {
    let Ok(button) = buttons.get(activate.entity) else {
        return;
    };
    if !menu.open {
        return;
    }
    // Not over a scripted benchmark that is still running.
    let free = bench.is_none_or(|bench| !bench.running());
    let about = menu.selected;
    let ready = about.state() == PackState::Ready;
    let downloadable = matches!(
        about.state(),
        PackState::Available { .. } | PackState::Failed(_)
    );
    let mut run = |menu: &mut MainMenu, benchmark: bool| {
        request.0 = Some(about);
        menu.close_when_shown = Some(about);
        menu.benchmark_when_shown = benchmark.then_some(about);
    };
    match *button {
        MainMenuButton::System => {
            menu.view = if menu.view == View::System {
                View::Home
            } else {
                View::System
            };
        }
        MainMenuButton::Back => menu.view = View::Home,
        MainMenuButton::AllDemos => menu.view = View::All,
        MainMenuButton::Details => menu.details = !menu.details,
        MainMenuButton::Quit => {
            exit.write(AppExit::Success);
        }
        MainMenuButton::Step(by) => {
            menu.first = stepped(menu.first, by as isize, scenes::listed().len());
        }
        MainMenuButton::Tile(tile) => {
            if let Some(scene) = scenes::listed().get(menu.first + tile as usize) {
                menu.selected = *scene;
            }
        }
        MainMenuButton::Card(scene) => menu.choose(scene),
        MainMenuButton::Run if ready && about != selected.0 => {
            run(&mut menu, false);
        }
        MainMenuButton::Benchmark if ready && free && about != selected.0 => {
            run(&mut menu, true);
        }
        // As it is published: nothing is reduced for this machine. It is
        // downloaded and stays in the menu, to be run when the person says.
        MainMenuButton::Run if downloadable => {
            scenes::start_install(about, false, Some(false));
        }
        MainMenuButton::Run | MainMenuButton::Benchmark => {}
        MainMenuButton::DeviceStep(row, by) => {
            if let Some(devices) = devices.as_mut() {
                devices.step(row, by as i32);
            }
        }
        MainMenuButton::DeviceRestart => {
            if let Some(devices) = devices.as_mut() {
                devices.request_restart();
            }
        }
    }
}

/// A demo's state in a word, for its tile.
fn status_word(scene: SceneId) -> String {
    match scene.state() {
        PackState::Ready => "READY".into(),
        PackState::Available { bytes } => size(bytes).to_uppercase(),
        PackState::Installing { fraction, .. } => format!("{:.0}%", fraction * 100.0),
        PackState::Failed(_) => "FAILED".into(),
    }
}

/// Whether the pack uses more GPU memory than this machine has for it.
fn too_big(scene: SceneId) -> bool {
    matches!(scene.fit(), Fit::LowEnd | Fit::TooSmall)
}

/// The notice on a pack that is too big for this GPU: it can be run all the
/// same, as it is published.
fn notice(scene: SceneId, budget_mib: Option<u64>) -> String {
    if !too_big(scene) {
        return String::new();
    }
    let needs = scene
        .pack()
        .and_then(|pack| pack.manifest.needs)
        .map_or(0, |needs| needs.gpu_memory_mib as u64);
    match budget_mib {
        Some(budget) => format!(
            "It uses about {} of GPU memory and this GPU has {} for it. \
             It may run slowly, or not at all.",
            mib_as_gb(needs),
            mib_as_gb(budget)
        ),
        None => format!(
            "It uses about {} of GPU memory, more than this GPU has. \
             It may run slowly, or not at all.",
            mib_as_gb(needs)
        ),
    }
}

/// What a button that runs or downloads `scene` says.
fn run_label(scene: SceneId, run: &str) -> String {
    match scene.state() {
        PackState::Ready => run.into(),
        PackState::Available { bytes } => format!("DOWNLOAD {}", size(bytes).to_uppercase()),
        PackState::Installing { fraction, stage } => {
            format!("{} {:.0}%", stage.to_uppercase(), fraction * 100.0)
        }
        PackState::Failed(_) => "TRY THE DOWNLOAD AGAIN".into(),
    }
}

/// The chosen pack in facts: where it comes from, what it needs.
fn facts(scene: SceneId) -> String {
    let Some(pack) = scene.pack() else {
        return String::new();
    };
    let manifest = &pack.manifest;
    let mut lines = vec![format!(
        "Version {}. Licence: {}",
        manifest.version, manifest.license
    )];
    if !manifest.sources.is_empty() {
        let bytes: u64 = manifest.sources.iter().map(|source| source.size).sum();
        let host = manifest.sources[0]
            .url
            .split("//")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("its publisher");
        lines.push(if scene.state() == PackState::Ready {
            format!("Downloaded from {host}: {}", size(bytes))
        } else {
            format!(
                "Download: {} from {host}, held against the SHA-256 the pack pins",
                size(bytes)
            )
        });
    } else if scene.origin() == "bundled" {
        lines.push("Comes with the demo: nothing to download".into());
    } else {
        lines.push("Installed in the packs folder".into());
    }
    if let Some(needs) = manifest.needs {
        lines.push(format!(
            "GPU memory in use: {}",
            mib_as_gb(needs.gpu_memory_mib as u64)
        ));
    }
    let cameras = scene.cameras().len();
    lines.push(format!(
        "{cameras} camera{}, and free movement",
        if cameras == 1 { "" } else { "s" }
    ));
    if let PackState::Failed(why) = scene.state() {
        lines.push(format!("The download failed: {why}"));
    }
    lines.join("\n")
}

/// The adapter in one line, for the bar.
fn adapter_line(adapter: Option<&RenderAdapterInfo>, budget_mib: Option<u64>) -> String {
    let mut text = match adapter {
        Some(adapter) => format!("{}, {:?}", adapter.name, adapter.backend),
        None => String::new(),
    };
    if let Some(budget) = budget_mib {
        text.push_str(&format!(", {} of GPU memory", mib_as_gb(budget)));
    }
    text
}

/// The adapter and its memory, as the renderer reports them.
fn system_text(
    adapter: Option<&RenderAdapterInfo>,
    budget: Option<&GpuMemoryBudget>,
    size_mib: Option<u64>,
) -> String {
    let mut lines = Vec::new();
    if let Some(adapter) = adapter {
        lines.push(format!("{} on {:?}", adapter.name, adapter.backend));
    }
    match budget {
        Some(budget) => lines.push(format!(
            "GPU memory the demo may use: {:.1} GB ({:.1} GB in use)",
            budget.budget as f64 / (1u64 << 30) as f64,
            budget.used as f64 / (1u64 << 30) as f64
        )),
        // No budget from this driver: the packs are measured against the
        // size of its memory (`scenes::follow_gpu_budget`).
        None => lines.push(match size_mib {
            Some(size) => format!(
                "GPU memory: {:.1} GB (its size: this driver gives no budget)",
                size as f64 / 1024.0
            ),
            None => "GPU memory: not reported by this backend".into(),
        }),
    }
    lines.join("\n")
}

/// Each family of render targets: what runs here, and why the rest does not.
fn targets_text(
    capabilities: &RendererCapabilities,
    upscalers: &UpscalerReasons,
    lighting: &LightingReasons,
) -> String {
    fn family(name: &str, runs: Vec<&str>, not: Vec<String>) -> String {
        let mut text = format!("{name}: {}", runs.join(", "));
        for line in not {
            text.push_str(&format!("\n    {line}"));
        }
        text
    }
    let ao: Vec<&str> = AoTechnique::ALL
        .iter()
        .filter(|technique| **technique != AoTechnique::Off)
        .filter(|technique| capabilities.supports_ao(**technique))
        .map(|technique| technique.label())
        .collect();
    let ao_not: Vec<String> = AoTechnique::ALL
        .iter()
        .filter(|technique| !capabilities.supports_ao(**technique))
        .map(|technique| format!("{} is not here", technique.label()))
        .collect();
    let (mut up, mut up_not) = (Vec::new(), Vec::new());
    for technique in UpscalerTechnique::ALL {
        if technique == UpscalerTechnique::Off {
            continue;
        }
        if capabilities.supports_upscaler(technique) {
            up.push(technique.label());
        } else {
            up_not.push(match upscalers.reason(technique) {
                Some(reason) => format!("{} is not here: {reason}", technique.label()),
                None => format!("{} is not here", technique.label()),
            });
        }
    }
    let (mut lit, mut lit_not) = (Vec::new(), Vec::new());
    for technique in LightingTechnique::ALL {
        if capabilities.supports_lighting(technique) {
            lit.push(technique.label());
        } else {
            lit_not.push(match lighting.reason(technique) {
                Some(reason) => format!("{} is not here: {reason}", technique.label()),
                None => format!("{} is not here", technique.label()),
            });
        }
    }
    [
        family("Ambient occlusion", ao, ao_not),
        family("Upscaling", up, up_not),
        family("Lighting", lit, lit_not),
    ]
    .join("\n")
}

/// Puts `wanted` in a picture's box at `alpha`, or leaves the box's own
/// colour to show where there is no picture.
fn show_picture(picture: &mut ImageNode, wanted: Option<Handle<Image>>, alpha: f32) {
    let (image, tint) = match wanted {
        Some(image) => (image, Color::WHITE.with_alpha(alpha)),
        None => (Handle::default(), Color::NONE),
    };
    if picture.image != image {
        picture.image = image;
        // Cut again for the new picture (`crop_pictures`).
        picture.rect = None;
    }
    if picture.color != tint {
        picture.color = tint;
    }
}

/// Keeps what the menu shows true to the chosen demo and the packs' states,
/// while it is up.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn refresh(
    menu: Res<MainMenu>,
    adapter: Option<Res<RenderAdapterInfo>>,
    budget: Option<Res<GpuMemoryBudget>>,
    capabilities: Option<Res<RendererCapabilities>>,
    upscalers: Option<Res<UpscalerReasons>>,
    lighting: Option<Res<LightingReasons>>,
    devices: Option<Res<Devices>>,
    mut texts: Query<(&MainMenuText, &mut Text, &mut TextColor)>,
    mut buttons: Query<
        (
            &MainMenuButton,
            &Hovered,
            Has<Pressed>,
            &mut BackgroundColor,
            &mut BorderColor,
            &mut Node,
        ),
        (Without<View>, Without<Part>),
    >,
    mut views: Query<(&View, &mut Node), (Without<MainMenuButton>, Without<Part>)>,
    mut parts: Query<
        (
            &Part,
            &mut Node,
            Option<&mut BorderColor>,
            Option<&mut ImageNode>,
        ),
        (Without<MainMenuButton>, Without<View>),
    >,
) {
    if !menu.open {
        return;
    }
    let all = scenes::listed();
    let count = all.len();
    let many = count > SHOWN;
    let first = menu.first.min(count.saturating_sub(SHOWN));
    let chosen = menu.selected;
    let place = all.iter().position(|scene| *scene == chosen).unwrap_or(0);
    // The demo a tile of the strip shows.
    let tile = |tile: u8| all.get(first + tile as usize).copied();
    let ready = chosen.state() == PackState::Ready;
    let budget_mib = crate::scenes::gpu_budget_mib();
    let manifest = chosen.pack().map(|pack| pack.manifest);
    let page = manifest
        .as_ref()
        .map(|manifest| manifest.page.clone())
        .unwrap_or_default();
    let items = |list: List| match list {
        List::Demonstrates => &page.demonstrates,
        List::Tests => &page.tests,
    };
    let at_end = |step: i8| (step < 0 && first == 0) || (step > 0 && first + SHOWN >= count);

    for (kind, mut text, mut colour) in &mut texts {
        let (wanted, tint) = match *kind {
            MainMenuText::Adapter => (adapter_line(adapter.as_deref(), budget_mib), SOFT),
            MainMenuText::Place => (
                format!(
                    "{:02} / {count:02}     v{}",
                    place + 1,
                    manifest
                        .as_ref()
                        .map_or(String::new(), |manifest| manifest.version.clone())
                ),
                ACCENT_TEXT,
            ),
            MainMenuText::Name => (chosen.label().to_string(), INK),
            // A pack without a page still says what it is.
            MainMenuText::Tagline => (
                manifest.as_ref().map_or(String::new(), |manifest| {
                    if page.tagline.is_empty() {
                        manifest.summary.clone()
                    } else {
                        page.tagline.clone()
                    }
                }),
                INK,
            ),
            MainMenuText::About => (
                // A pack's summary is said once: as its tagline if it has
                // none, here if it has no more to say of itself.
                match (page.about.is_empty(), page.tagline.is_empty()) {
                    (false, _) => page.about.clone(),
                    (true, false) => manifest
                        .as_ref()
                        .map_or(String::new(), |manifest| manifest.summary.clone()),
                    (true, true) => String::new(),
                },
                SOFT,
            ),
            MainMenuText::Tag(tag) => (
                page.features
                    .get(tag as usize)
                    .map_or(String::new(), |feature| feature.to_uppercase()),
                INK,
            ),
            MainMenuText::Notice => (format!("!   {}", notice(chosen, budget_mib)), ON_WARN),
            MainMenuText::Run => (run_label(chosen, "RUN DEMO"), Color::WHITE),
            MainMenuText::Benchmark => ("BENCHMARK".into(), if ready { INK } else { MUTE }),
            MainMenuText::BenchmarkArrow => ("\u{203A}".into(), if ready { INK } else { MUTE }),
            MainMenuText::Details => (
                if menu.details {
                    "HIDE DETAILS".into()
                } else {
                    "WHAT IT SHOWS".into()
                },
                ACCENT_TEXT,
            ),
            // "03-09 OF 12 DEMOS" where the strip holds a part of them, and
            // "5 DEMOS" where it holds them all: the number in ink.
            MainMenuText::Showing => (
                if many {
                    format!("{:02}-{:02} ", first + 1, first + SHOWN)
                } else {
                    format!("{count} ")
                },
                INK,
            ),
            MainMenuText::Count => (
                match (many, count) {
                    (true, _) => format!("OF {count:02} DEMOS"),
                    (false, 1) => "DEMO".into(),
                    (false, _) => "DEMOS".into(),
                },
                MUTE,
            ),
            MainMenuText::TileName(slot) => match tile(slot) {
                Some(scene) => (
                    scene.label().to_uppercase(),
                    if scene == chosen { ACCENT_TEXT } else { INK },
                ),
                None => (String::new(), INK),
            },
            MainMenuText::TileStatus(slot) => (tile(slot).map_or(String::new(), status_word), MUTE),
            MainMenuText::Arrow(step) => (
                if step < 0 { "\u{2039}" } else { "\u{203A}" }.into(),
                if at_end(step) { MUTE } else { Color::WHITE },
            ),
            MainMenuText::Tally => {
                let here = all
                    .iter()
                    .filter(|scene| scene.state() == PackState::Ready)
                    .count();
                (
                    format!(
                        "{count} demo{}, {here} ready, {} to download",
                        if count == 1 { "" } else { "s" },
                        count - here
                    ),
                    MUTE,
                )
            }
            MainMenuText::CardName(scene) => (
                scene.label().to_uppercase(),
                if scene == chosen { ACCENT_TEXT } else { INK },
            ),
            MainMenuText::CardStatus(scene) => (status_word(scene), MUTE),
            MainMenuText::Item(list, item) => (
                items(list).get(item as usize).cloned().unwrap_or_default(),
                INK,
            ),
            MainMenuText::Facts => (facts(chosen), MUTE),
            MainMenuText::System => (
                system_text(adapter.as_deref(), budget.as_deref(), budget_mib),
                INK,
            ),
            MainMenuText::Targets => (
                match (&capabilities, &upscalers, &lighting) {
                    (Some(capabilities), Some(upscalers), Some(lighting)) => {
                        targets_text(capabilities, upscalers, lighting)
                    }
                    _ => "the renderer has not reported yet".into(),
                },
                INK,
            ),
            MainMenuText::Device(row) => match devices.as_deref() {
                Some(devices) => {
                    let (text, pending) = devices.text(row);
                    (text, if pending { WARN } else { INK })
                }
                None => (String::new(), INK),
            },
            MainMenuText::DeviceNote => (
                devices.as_deref().map_or(String::new(), Devices::note),
                MUTE,
            ),
        };
        if text.0 != wanted {
            text.0 = wanted;
        }
        if colour.0 != tint {
            colour.0 = tint;
        }
    }

    // What is pointed at, for the pictures that are inside buttons.
    let mut hot_tiles = [false; SHOWN];
    let mut hot_card = None;
    for (kind, hovered, pressed, mut background, mut border, mut node) in &mut buttons {
        let hot = hovered.get() || pressed;
        let accent = if hot { ACCENT_HOVER } else { ACCENT };
        let (fill, edge, there) = match *kind {
            // Words: a rule comes under them when they are pointed at.
            MainMenuButton::System | MainMenuButton::Quit => {
                (Color::NONE, if hot { INK } else { Color::NONE }, true)
            }
            MainMenuButton::Details => (Color::NONE, if hot { INK } else { ACCENT_TEXT }, true),
            MainMenuButton::Run | MainMenuButton::Back => (accent, Color::NONE, true),
            MainMenuButton::AllDemos => (accent, Color::NONE, many),
            MainMenuButton::Benchmark if ready => (if hot { TAG } else { veil(0.6) }, INK, true),
            MainMenuButton::Benchmark => (veil(0.6), LINE, true),
            MainMenuButton::Step(step) => {
                (if at_end(step) { LINE } else { accent }, Color::NONE, many)
            }
            MainMenuButton::Tile(slot) => {
                hot_tiles[slot as usize] = hot;
                (Color::NONE, Color::NONE, tile(slot).is_some())
            }
            MainMenuButton::Card(scene) => {
                if hot {
                    hot_card = Some(scene);
                }
                (Color::NONE, Color::NONE, true)
            }
            MainMenuButton::DeviceStep(..) => (if hot { TAG } else { veil(0.6) }, INK, true),
            MainMenuButton::DeviceRestart => (
                accent,
                Color::NONE,
                devices.as_deref().is_some_and(Devices::pending),
            ),
        };
        if background.0 != fill {
            background.0 = fill;
        }
        let edge = BorderColor::all(edge);
        if *border != edge {
            *border = edge;
        }
        let display = if there { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }

    for (view, mut node) in &mut views {
        let display = if *view == menu.view {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }

    for (part, mut node, border, picture) in &mut parts {
        // Whether it is there, the colour of its edge, and for a tile's
        // picture its height and its edge's width.
        let mut edge = None;
        let mut shape = None;
        let there = match *part {
            Part::Backdrop => {
                if let Some(mut picture) = picture {
                    show_picture(&mut picture, menu.page_picture(chosen), 1.0);
                }
                true
            }
            Part::Dim => menu.view != View::Home,
            Part::Tag(tag) => (tag as usize) < page.features.len(),
            Part::Notice => too_big(chosen),
            Part::Panel => menu.details,
            Part::Heading(list) => !items(list).is_empty(),
            Part::Item(list, item) => (item as usize) < items(list).len(),
            Part::TilePicture(slot) => {
                let scene = tile(slot);
                let on = scene == Some(chosen);
                if let Some(mut picture) = picture {
                    show_picture(
                        &mut picture,
                        scene.and_then(|scene| menu.picture(scene)),
                        if on || hot_tiles[slot as usize] {
                            1.0
                        } else {
                            0.8
                        },
                    );
                }
                edge = Some(if on { ACCENT_TEXT } else { LINE });
                shape = Some(if on { (128.0, 3.0) } else { (112.0, 2.0) });
                true
            }
            Part::TileBadge(slot) => tile(slot).is_some_and(too_big),
            Part::CardPicture(scene) => {
                edge = Some(if scene == chosen {
                    ACCENT_TEXT
                } else if hot_card == Some(scene) {
                    SOFT
                } else {
                    LINE
                });
                true
            }
            Part::CardBadge(scene) => too_big(scene),
            Part::BenchmarkCap => {
                edge = Some(if ready { INK } else { LINE });
                true
            }
            Part::DeviceSheet => devices.as_deref().is_some_and(Devices::any_row),
            Part::DeviceRow(row) => devices
                .as_deref()
                .is_some_and(|devices| devices.row_shown(row)),
        };
        let display = if there { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        if let Some((high, wide)) = shape {
            let (high, wide) = (u(high), UiRect::all(px(wide)));
            if node.height != high {
                node.height = high;
            }
            if node.border != wide {
                node.border = wide;
            }
        }
        if let (Some(edge), Some(mut border)) = (edge, border) {
            let edge = BorderColor::all(edge);
            if *border != edge {
                *border = edge;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_strip_does_not_move() {
        // Seven demos or fewer: the strip holds them all.
        for count in 0..=SHOWN {
            assert_eq!(stepped(0, 1, count), 0);
            assert_eq!(stepped(0, -1, count), 0);
            for index in 0..count {
                assert_eq!(kept_in_strip(0, index, count), 0);
                assert_eq!(middled_in_strip(index, count), 0);
            }
        }
    }

    #[test]
    fn a_long_strip_steps_to_its_ends_and_no_further() {
        // Twelve demos: the strip starts at the first six of them at most.
        assert_eq!(stepped(0, -1, 12), 0);
        assert_eq!(stepped(0, 1, 12), 1);
        assert_eq!(stepped(4, 1, 12), 5);
        assert_eq!(stepped(5, 1, 12), 5);
        assert_eq!(stepped(5, -9, 12), 0);
    }

    #[test]
    fn the_chosen_demo_is_kept_in_the_strip() {
        // Already in it: the strip stays.
        assert_eq!(kept_in_strip(2, 2, 12), 2);
        assert_eq!(kept_in_strip(2, 8, 12), 2);
        // Off its right end, off its left: it moves just far enough.
        assert_eq!(kept_in_strip(2, 9, 12), 3);
        assert_eq!(kept_in_strip(2, 11, 12), 5);
        assert_eq!(kept_in_strip(2, 0, 12), 0);
    }

    #[test]
    fn a_demo_chosen_from_all_of_them_is_in_the_strips_middle() {
        assert_eq!(middled_in_strip(0, 12), 0);
        assert_eq!(middled_in_strip(3, 12), 0);
        assert_eq!(middled_in_strip(6, 12), 3);
        // The last ones cannot be in the middle: the strip ends.
        assert_eq!(middled_in_strip(11, 12), 5);
    }
}
