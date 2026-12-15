//! The loading screen, and what the demo adds to the render readiness.
//!
//! [`RenderReadiness`] (bevy_render_targets) waits for the scene files, the
//! GPU uploads and the shader pipelines; the demo adds that the glTF scenes
//! are placed with their lamps' lights ([`SceneReady`]) and that a pack's probe
//! cubemap (`[probe]`) has been taken and filtered twice
//! ([`street_probe::Capture::settled`]).
//!
//! Until all of that holds, an opaque overlay covers the window and lists
//! what is still pending. The scene is drawn underneath all along, which is
//! what compiles its pipelines, draws its shadow maps and takes the
//! cubemaps. At the handoff the overlay fades out in [`FADE`] seconds.
//! After `BRT_READY_TIMEOUT` seconds (120 by default) without readiness
//! it says what was still pending for [`TIMEOUT_HOLD`] seconds and shows the
//! scene anyway; a capture plan or a scripted benchmark stops there with
//! exit code 3 instead (`capture.rs`, `bench.rs`).
//!
//! Capture plans and benchmarks start only once [`LoadingScreen::gone`]:
//! the overlay is never in their screenshots or measured frames.

use std::time::Duration;

use bevy::prelude::*;
use bevy_render_targets::{
    LightingTechnique, ReadinessSystems, RenderFeatures, RenderReadiness, RenderReadinessPlugin,
    RendererCapabilities,
};

use crate::bench::SceneReady;
use crate::{MainView, env_parse, street_probe};

/// The glTF scenes are instanced and their lamps' lights placed.
pub(crate) const SCENE: &str = "scene";
/// The street's reflection cubemap is taken and filtered.
pub(crate) const REFLECTIONS: &str = "reflections";

/// Seconds the overlay takes to fade out at the handoff.
const FADE: f32 = 0.4;
/// Seconds the timeout message stays before the scene is shown anyway.
const TIMEOUT_HOLD: f32 = 5.0;
/// Frames everything must hold before the handoff.
const STABLE_FRAMES: u32 = 10;

const BACKGROUND: Color = Color::srgb(0.02, 0.025, 0.04);
const MUTED: Color = Color::srgb(0.55, 0.6, 0.68);
const TEXT: Color = Color::srgb(0.85, 0.88, 0.92);
const ACCENT: Color = Color::srgb(0.95, 0.68, 0.32);
const WARNING: Color = Color::srgb(1.0, 0.55, 0.35);

pub(crate) struct LoadingPlugin;

impl Plugin for LoadingPlugin {
    fn build(&self, app: &mut App) {
        let timeout = env_parse::<f32>("BRT_READY_TIMEOUT")
            .filter(|seconds| *seconds > 0.0)
            .unwrap_or(120.0);
        app.add_plugins(RenderReadinessPlugin {
            timeout: Duration::from_secs_f32(timeout),
            stable_frames: STABLE_FRAMES,
        });
        let mut readiness = app.world_mut().resource_mut::<RenderReadiness>();
        readiness.require(SCENE, "Scene placed");
        if street_probe::enabled() {
            readiness.require(REFLECTIONS, "Street reflections");
        }
        app.insert_resource(LoadingScreen::Showing)
            .add_systems(Startup, spawn_overlay)
            .add_systems(
                Last,
                (
                    feed_readiness.before(ReadinessSystems),
                    show.after(ReadinessSystems),
                ),
            );
    }
}

/// Where the loading screen is.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) enum LoadingScreen {
    Showing,
    /// Timed out: the message stays this many seconds more.
    Holding {
        left: f32,
    },
    Fading {
        left: f32,
    },
    Gone,
}

impl LoadingScreen {
    /// The overlay is off the screen.
    pub(crate) fn gone(&self) -> bool {
        *self == Self::Gone
    }
}

/// The demo's own conditions, every frame until the outcome.
fn feed_readiness(
    scene: Res<SceneReady>,
    probe: Option<Res<street_probe::Capture>>,
    capabilities: Option<Res<RendererCapabilities>>,
    cameras: Query<&RenderFeatures, MainView>,
    selected: Res<crate::scenes::SelectedScene>,
    mut readiness: ResMut<RenderReadiness>,
) {
    if readiness.finished() {
        return;
    }
    readiness.set(SCENE, scene.ready(), scene.detail());
    if readiness.condition(REFLECTIONS).is_some() {
        // The probe's cubemap is a pack's `[probe]`; the other scenes bring
        // their own reflections (atmosphere, IBL), so the condition is met.
        let (met, detail) = if selected.0.probe().is_none() {
            (true, "scene's own reflections".to_string())
        } else {
            // Solari traces its reflections and has no use for the cubemap.
            let solari = cameras.iter().any(|features| {
                features.lighting == LightingTechnique::Solari
                    && capabilities
                        .as_ref()
                        .is_some_and(|c| c.supports_lighting(LightingTechnique::Solari))
            });
            match probe {
                _ if solari => (true, "traced by Solari".to_string()),
                Some(probe) => (probe.settled(), probe.progress()),
                None => (true, String::new()),
            }
        };
        readiness.set(REFLECTIONS, met, detail);
    }
}

#[derive(Component)]
pub(crate) struct LoadingOverlay;

#[derive(Component)]
struct LoadingHeadline;

#[derive(Component)]
struct LoadingStatus;

#[derive(Component)]
struct LoadingBar;

/// The big scene name on the overlay, updated on every scene change.
#[derive(Component)]
struct SceneName;

fn spawn_overlay(mut commands: Commands) {
    respawn_overlay(&mut commands);
}

/// Spawn (or re-spawn) the overlay; used again when the scene changes.
pub(crate) fn respawn_overlay(commands: &mut Commands) {
    commands.spawn((
        LoadingOverlay,
        Node {
            position_type: PositionType::Absolute,
            left: px(0.0),
            top: px(0.0),
            width: percent(100.0),
            height: percent(100.0),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            row_gap: px(10.0),
            ..default()
        },
        BackgroundColor(BACKGROUND),
        // Over everything else, the Esc menu too.
        GlobalZIndex(1000),
        children![
            (
                Text::new("BEVY RENDER TARGETS"),
                TextFont::from_font_size(14.0),
                TextColor(MUTED),
            ),
            (
                SceneName,
                Text::new(""),
                TextFont::from_font_size(44.0),
                TextColor(Color::WHITE),
            ),
            (
                LoadingHeadline,
                Text::new("Loading"),
                TextFont::from_font_size(16.0),
                TextColor(MUTED),
                TextLayout::justify(Justify::Center),
                Node {
                    max_width: px(720.0),
                    ..default()
                },
            ),
            (
                Node {
                    width: px(480.0),
                    height: px(4.0),
                    margin: UiRect::vertical(px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.12, 0.14, 0.18)),
                children![(
                    LoadingBar,
                    Node {
                        width: percent(0.0),
                        height: percent(100.0),
                        ..default()
                    },
                    BackgroundColor(ACCENT),
                )],
            ),
            (
                LoadingStatus,
                Text::new(""),
                TextFont::from_font_size(13.0),
                TextColor(TEXT),
            ),
        ],
    ));
}

/// The lines under the bar: each condition and how far it is.
pub(crate) fn status_text(readiness: &RenderReadiness) -> String {
    let mut lines: Vec<String> = readiness
        .conditions()
        .iter()
        .map(|condition| {
            format!(
                "{}  {:<30} {}",
                if condition.met { " ok" } else { "..." },
                condition.label,
                condition.detail
            )
        })
        .collect();
    let (stable, wanted) = readiness.stable_frames();
    if readiness.conditions().iter().all(|condition| condition.met) {
        lines.push(format!(
            "...  {:<30} {stable} of {wanted} frames",
            "Settling"
        ));
    }
    for failure in readiness.failures() {
        lines.push(format!("Failed to load {failure}"));
    }
    lines.join("\n")
}

/// The share of the bar: conditions met, and the stable frames as one more.
fn progress(readiness: &RenderReadiness) -> f32 {
    let conditions = readiness.conditions();
    let met = conditions.iter().filter(|condition| condition.met).count() as f32;
    let (stable, wanted) = readiness.stable_frames();
    let settling = if wanted == 0 {
        1.0
    } else {
        stable as f32 / wanted as f32
    };
    let settling = if met as usize == conditions.len() {
        settling.min(1.0)
    } else {
        0.0
    };
    (met + settling) / (conditions.len() as f32 + 1.0)
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn show(
    time: Res<Time<Real>>,
    readiness: Res<RenderReadiness>,
    selected: Res<crate::scenes::SelectedScene>,
    mut screen: ResMut<LoadingScreen>,
    mut overlays: Query<(Entity, &mut BackgroundColor, &Children), With<LoadingOverlay>>,
    mut headlines: Query<(&mut Text, &mut TextColor), With<LoadingHeadline>>,
    mut statuses: Query<&mut Text, (With<LoadingStatus>, Without<LoadingHeadline>)>,
    mut scene_names: Query<
        &mut Text,
        (
            With<SceneName>,
            Without<LoadingStatus>,
            Without<LoadingHeadline>,
        ),
    >,
    mut bars: Query<&mut Node, With<LoadingBar>>,
    mut visibility: Query<&mut Visibility>,
    mut commands: Commands,
) {
    let delta = time.delta_secs();
    let Ok((overlay, mut background, children)) = overlays.single_mut() else {
        // Not spawned yet, or gone.
        if !matches!(*screen, LoadingScreen::Showing) {
            *screen = LoadingScreen::Gone;
        }
        return;
    };
    match *screen {
        LoadingScreen::Showing => {
            for mut text in &mut statuses {
                let status = status_text(&readiness);
                if text.0 != status {
                    text.0 = status;
                }
            }
            for mut text in &mut scene_names {
                let name = selected.0.label();
                if text.0 != name {
                    text.0 = name.to_string();
                }
            }
            for mut bar in &mut bars {
                bar.width = percent(progress(&readiness) * 100.0);
            }
            if let Ok((mut text, mut color)) = headlines.single_mut() {
                let headline = if readiness.timed_out() {
                    color.0 = WARNING;
                    format!(
                        "Not ready after {:.0} s. Still waiting for: {}.\nShowing the scene anyway.",
                        readiness.timeout().as_secs_f32(),
                        readiness.pending_text()
                    )
                } else {
                    format!("Loading  {:.0} s", readiness.elapsed().as_secs_f32())
                };
                if text.0 != headline {
                    text.0 = headline;
                }
            }
            if readiness.ready() {
                hide(children, &mut visibility);
                *screen = LoadingScreen::Fading { left: FADE };
            } else if readiness.timed_out() {
                *screen = LoadingScreen::Holding { left: TIMEOUT_HOLD };
            }
        }
        LoadingScreen::Holding { left } => {
            *screen = if left > delta {
                LoadingScreen::Holding { left: left - delta }
            } else {
                hide(children, &mut visibility);
                LoadingScreen::Fading { left: FADE }
            };
        }
        LoadingScreen::Fading { left } => {
            let left = left - delta;
            if left > 0.0 {
                background.0 = BACKGROUND.with_alpha(left / FADE);
                *screen = LoadingScreen::Fading { left };
            } else {
                commands.entity(overlay).despawn();
                *screen = LoadingScreen::Gone;
            }
        }
        LoadingScreen::Gone => {}
    }
}

fn hide(children: &Children, visibility: &mut Query<&mut Visibility>) {
    for child in children {
        if let Ok(mut visibility) = visibility.get_mut(*child) {
            *visibility = Visibility::Hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_lists_every_condition_and_then_the_settling() {
        let mut readiness = RenderReadiness::new(Duration::from_secs(10), 4);
        readiness.require(SCENE, "Scene placed");
        readiness.update_assets(|_| None);
        readiness.set(SCENE, false, "1 of 2 scenes placed");
        let text = status_text(&readiness);
        assert!(text.contains(" ok  Scene files loaded"), "{text}");
        assert!(text.contains("...  Scene placed"), "{text}");
        assert!(text.contains("1 of 2 scenes placed"), "{text}");
        assert!(!text.contains("Settling"), "{text}");
        assert!((progress(&readiness) - 1.0 / 3.0).abs() < 1e-6);

        readiness.set(SCENE, true, "2 scenes placed");
        readiness.advance(Duration::from_millis(16));
        let text = status_text(&readiness);
        assert!(text.contains("Settling"), "{text}");
        assert!(text.contains("1 of 4 frames"), "{text}");
        assert!((progress(&readiness) - (2.0 + 0.25) / 3.0).abs() < 1e-6);
    }

    /// The overlay goes once the readiness is reached, and after the timeout
    /// message when it times out: the screen never stays up for good.
    fn screen_app(readiness: RenderReadiness) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(100),
            ))
            .insert_resource(readiness)
            .insert_resource(LoadingScreen::Showing)
            .init_resource::<crate::scenes::SelectedScene>()
            .add_systems(Startup, spawn_overlay)
            .add_systems(Last, show);
        app
    }

    fn gone_after(app: &mut App, updates: usize) -> bool {
        for _ in 0..updates {
            app.update();
        }
        app.world().resource::<LoadingScreen>().gone()
    }

    #[test]
    fn the_overlay_fades_out_once_ready() {
        let mut app = screen_app(RenderReadiness::new(Duration::from_secs(60), 2));
        assert!(!gone_after(&mut app, 3));
        app.world_mut()
            .resource_mut::<RenderReadiness>()
            .update_assets(|_| None);
        for _ in 0..2 {
            app.world_mut()
                .resource_mut::<RenderReadiness>()
                .advance(Duration::from_millis(100));
        }
        assert!(app.world().resource::<RenderReadiness>().ready());
        assert!(gone_after(&mut app, 8), "the overlay stayed");
        let mut overlays = app.world_mut().query_filtered::<(), With<LoadingOverlay>>();
        assert_eq!(overlays.iter(app.world()).count(), 0);
    }

    #[test]
    fn the_overlay_goes_after_the_timeout_message() {
        let mut readiness = RenderReadiness::new(Duration::from_secs(1), 2);
        readiness.require(SCENE, "Scene placed");
        let mut app = screen_app(readiness);
        assert!(!gone_after(&mut app, 2));
        for _ in 0..10 {
            app.world_mut()
                .resource_mut::<RenderReadiness>()
                .advance(Duration::from_millis(100));
        }
        assert!(app.world().resource::<RenderReadiness>().timed_out());
        assert!(!gone_after(&mut app, 2), "gone without the message");
        let mut headlines = app
            .world_mut()
            .query_filtered::<&Text, With<LoadingHeadline>>();
        let headline = headlines.single(app.world()).unwrap().0.clone();
        assert!(headline.contains("Not ready after 1 s"), "{headline}");
        assert!(headline.contains("scene"), "{headline}");
        assert!(
            gone_after(&mut app, (TIMEOUT_HOLD / 0.1) as usize + 8),
            "the overlay stayed after the timeout"
        );
    }
}
