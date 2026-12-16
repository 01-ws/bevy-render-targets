//! Scripted benchmark mode.
//!
//! `BRT_BENCH_SECONDS=<n>` measures `n` seconds of frames once the scene is
//! ready, appends one JSON line to `BRT_BENCH_OUT` (default
//! `demo_bench.jsonl`), and exits. The matrix scripts use this instead of
//! reading the FPS counter off a screenshot.
//!
//! - Nothing is timed before the scene is ready to render and the loading
//!   screen is gone (`loading.rs`: files loaded, scenes placed, textures and
//!   meshes uploaded, pipelines compiled, a pack probe's cubemap taken, then
//!   10 calm frames). `BRT_BENCH_WARMUP` (default 12 s) more seconds let
//!   the upscaler history and auto exposure settle. If the scene is not ready
//!   by `BRT_READY_TIMEOUT` (120 s) the benchmark exits with code 3 and
//!   what was still pending, and writes no line.
//! - `BRT_GPU_TIMINGS=1` adds Bevy's per-pass GPU timestamps
//!   (`RenderDiagnosticsPlugin`) to the output, when the adapter supports
//!   timestamp queries. Timestamps cost a little, so they are opt-in.
//! - `BRT_BENCH_LABEL` is copied into the line to identify the cell, and
//!   `scene` says which scene the line measured.
//! - `BRT_BENCH_THEN=<id>,<id>,...`: after the first scene, switch to each of
//!   these in turn and measure it the same way, a line each, then exit. A
//!   scene measured again after others shows in `gpu_memory_mib` what they
//!   left behind (images and meshes are ours; the rest is the driver's).
//! - `BRT_BENCH_FRAMES=1` adds every measured frame time (`frame_ms`), to
//!   see stutter that the percentiles average away.
//! - After measuring, the demo saves a screenshot of its own frame (read back
//!   from the GPU, so no OS screen-capture permission is involved) next to
//!   the output as `<label>.png`, and records its path in the line.
//!   `BRT_BENCH_SCREENSHOT=<path>` picks another path, `=0` turns it off.
//! - The line also records the machine: OS, CPU, cores, memory.
//! - `BRT_BENCH_MOTION` moves the camera, to see temporal techniques work:
//!   `pan` sways it ±8° around its spot (5 s period) from warm-up to the
//!   screenshot, which shows how motion vectors are used. `cut` jumps to the
//!   next static camera after measuring, marks it a [`CameraCut`], and takes
//!   the screenshot 2 frames later; `cut-noreset` jumps without the marker,
//!   to compare. `tour` flies the camera tour through the scene's static
//!   cameras (see `tour.rs`) with its fast day/night cycle: the warm-up holds
//!   still at its start, in daylight, and one loop is measured
//!   (`BRT_BENCH_SECONDS` is then optional and ignored; a scene without a
//!   tour is measured for it, or 20 s, from where it opens).
//!   `BRT_TOUR_SHOTS=<n>` also saves `n` screenshots evenly along the loop
//!   as `<label>-tour-NN.png`, to check the path and the lighting; they cost
//!   frames, so leave it off for timing.
//!
//! The player's benchmark (`--benchmark`, or "Run benchmark" in the Esc menu)
//! is the same measurement with the settings as they are: twenty seconds from
//! where the scene is looked at, the view swaying about its spot, after a
//! short warm-up. It does not exit: the result is shown in the
//! Esc menu, and the line and screenshot go to the screenshot folder as
//! `benchmark.jsonl` and `benchmark-<time>.png`. Esc cancels it.
//!
//! A benchmark presents without vsync, whatever the API: with vsync the number
//! measures the display too, and not the same way everywhere (Vulkan's lets a
//! late frame through, Direct3D 12's holds it for the next refresh, which cost
//! the RX 6850M XT 17% of its average and a third of its 1% low on a 120 Hz
//! panel). `BRT_PRESENT=vsync|immediate|mailbox` fixes the mode instead.
//! The Display menu's FPS limit is lifted while a benchmark runs too.
//!
//! F12 saves a screenshot at any time, bench or not: to
//! `BRT_SCREENSHOT_DIR`, else `screenshots/` in the working directory
//! (`~/Pictures/brt-demo` from a macOS application bundle), else
//! the temp directory. The path is logged.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bevy::{
    diagnostic::{DiagnosticsStore, SystemInfo},
    ecs::system::SystemParam,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        renderer::{RenderAdapterInfo, RenderGraph, RenderGraphSystems},
        view::{
            prepare_windows,
            screenshot::{ScreenshotCaptured, save_to_disk},
        },
    },
    window::{PresentMode, PrimaryWindow},
    world_serialization::WorldInstanceReady,
};
#[cfg(feature = "upscaling")]
pub(crate) use bevy_render_targets::bevy_upscalers::prelude::Upscaling;
use bevy_render_targets::{
    CameraCut, LightingReasons, LightingTechnique, RenderFeatures, RenderReadiness, SolariDenoiser,
    SolariDenoiserReasons, UpscalerReasons, UpscalerTechnique,
};
/// Stand-in so the query type is the same without the upscaling feature.
#[cfg(not(feature = "upscaling"))]
#[derive(Component, Debug)]
pub(crate) struct Upscaling {
    technique: (),
}

use crate::loading::LoadingScreen;
use crate::tour::Tour;
use crate::{DayNight, SceneLightsPending};

pub struct BenchPlugin {
    /// Start the player's benchmark once the scene is loaded (`--benchmark`).
    pub player: bool,
}

impl Plugin for BenchPlugin {
    fn build(&self, app: &mut App) {
        if std::env::var_os("BRT_GPU_TIMINGS").is_some() {
            app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
        }
        // Always there, so the Esc menu can start a benchmark at any time.
        let phases = FramePhases::default();
        app.insert_resource(phases.clone())
            .init_resource::<SceneReady>()
            .add_observer(mark_instanced)
            .add_systems(First, main_start)
            .add_systems(
                Update,
                (
                    bench_present_mode,
                    screenshot_key,
                    track_scene,
                    pan_camera.run_if(resource_exists::<Bench>),
                ),
            )
            .add_systems(
                Last,
                (
                    run_bench.run_if(resource_exists::<Bench>),
                    show_status,
                    hide_menu_bar,
                    main_end,
                )
                    .chain(),
            );
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .insert_resource(phases)
                .add_systems(
                    Render,
                    (
                        render_start.in_set(RenderSystems::ExtractCommands),
                        acquire_start
                            .in_set(RenderSystems::PrepareViews)
                            .before(prepare_windows),
                        acquire_end
                            .in_set(RenderSystems::PrepareViews)
                            .after(prepare_windows),
                        submit_start
                            .in_set(RenderSystems::PrepareBindGroups)
                            .after(acquire_end),
                        render_end.in_set(RenderSystems::PostCleanup),
                    ),
                )
                .add_systems(
                    RenderGraph,
                    (
                        graph_recorded
                            .after(RenderGraphSystems::Render)
                            .before(RenderGraphSystems::Submit),
                        graph_submitted.in_set(RenderGraphSystems::Finish),
                    ),
                );
        }
        let motion = Motion::from_env();
        let seconds = match (env_f32("BRT_BENCH_SECONDS"), motion) {
            // One loop of the tour; this only where the scene has none.
            (seconds, Motion::Tour) => Some(seconds.unwrap_or(20.0)),
            (seconds, _) => seconds,
        };
        if let Some(seconds) = seconds {
            app.insert_resource(Bench {
                measure: Duration::from_secs_f32(seconds.max(1.0)),
                warmup: Duration::from_secs_f32(env_f32("BRT_BENCH_WARMUP").unwrap_or(12.0)),
                phase: Phase::Loading,
                frames: Vec::new(),
                motion,
                shots: env_f32("BRT_TOUR_SHOTS").map_or(0, |n| n.max(0.0) as u32),
                shots_taken: 0,
                presented_at_start: (0, 0),
                player: false,
                out: std::env::var("BRT_BENCH_OUT")
                    .unwrap_or_else(|_| "demo_bench.jsonl".to_string()),
                summary: String::new(),
                then: then_scenes(),
                awaiting: None,
            });
        } else if self.player {
            app.insert_resource(Bench::for_player());
        }
    }
}

#[derive(Resource)]
pub(crate) struct Bench {
    measure: Duration,
    warmup: Duration,
    phase: Phase,
    frames: Vec<f32>,
    motion: Motion,
    /// Screenshots along the tour, and how many are taken.
    shots: u32,
    shots_taken: u32,
    /// Frames rendered and generated before measuring, with frame generation.
    presented_at_start: (u64, u64),
    /// Started by the player: the result is shown, and the demo goes on.
    player: bool,
    /// The file the line is appended to; empty for none.
    out: String,
    /// The player's result, as text.
    summary: String,
    /// `BRT_BENCH_THEN`: the scenes measured after the first, in turn, each
    /// with a line of its own, in the one run. A scene measured again after
    /// others shows what they left behind in `gpu_memory_mib`.
    then: std::collections::VecDeque<String>,
    /// The scene switched to, until it is the one shown.
    awaiting: Option<crate::scenes::SceneId>,
}

/// `BRT_BENCH_THEN=megastructure-scifi,dragon-graveyard`: pack ids.
fn then_scenes() -> std::collections::VecDeque<String> {
    std::env::var("BRT_BENCH_THEN")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

impl Bench {
    /// The player's benchmark of the shown scene: twenty seconds from where
    /// the scene is looked at, the view swaying about its spot. Not the tour:
    /// its flights go straight from one camera to the next, through whatever
    /// is between them.
    pub(crate) fn for_player() -> Self {
        Self {
            measure: Duration::from_secs(20),
            warmup: Duration::from_secs(5),
            phase: Phase::Loading,
            frames: Vec::new(),
            motion: Motion::Pan,
            shots: 0,
            shots_taken: 0,
            presented_at_start: (0, 0),
            player: true,
            out: user_dir().map_or(String::new(), |dir| {
                dir.join("benchmark.jsonl").to_string_lossy().into_owned()
            }),
            summary: String::new(),
            then: Default::default(),
            awaiting: None,
        }
    }

    pub(crate) fn running(&self) -> bool {
        !matches!(self.phase, Phase::Done)
    }

    /// Where the screenshot after measuring goes, if anywhere.
    fn screenshot_path(&self) -> Option<PathBuf> {
        if !self.player {
            return bench_screenshot_path(&self.out);
        }
        let dir = Path::new(&self.out).parent()?;
        Some(dir.join(format!("benchmark-{}.png", unix_millis())))
    }
}

/// Vsync off while a benchmark runs (unless `BRT_PRESENT` fixes the mode),
/// the Display menu's setting the rest of the time: see the module
/// documentation.
fn bench_present_mode(
    bench: Option<Res<Bench>>,
    presentation: Res<crate::display::Presentation>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let wanted = if bench.is_some_and(|bench| bench.running())
        && std::env::var_os("BRT_PRESENT").is_none()
    {
        PresentMode::AutoNoVsync
    } else {
        presentation.mode()
    };
    for mut window in &mut windows {
        if window.present_mode != wanted {
            window.present_mode = wanted;
        }
    }
}

/// The player's last benchmark result, for the Esc menu to show.
#[derive(Resource)]
pub(crate) struct BenchResult(pub String);

/// Whether every glTF scene is instanced and its practical lights placed.
///
/// A scene counts once Bevy has instanced it ([`WorldInstanceReady`], which
/// marks its root [`SceneInstanced`]), not when its lights are queued: with
/// `BRT_NO_PRACTICAL_LIGHTS=1` the lights' marker is put on and taken off
/// again before `Update` sees it, and a readiness that counted those markers
/// never came (a capture plan waited before its first step forever).
#[derive(Resource, Default)]
pub(crate) struct SceneReady {
    roots: usize,
    instanced: usize,
    lights_pending: usize,
    ready: bool,
}

impl SceneReady {
    pub(crate) fn ready(&self) -> bool {
        self.ready
    }

    /// Re-arm for a scene change: the next [`track_scene`] recount sees the
    /// new scene's roots.
    pub(crate) fn rearm(&mut self) {
        *self = Self::default();
    }

    /// What is still missing, for the loading screen.
    pub(crate) fn detail(&self) -> String {
        if self.ready && self.roots == 0 {
            "nothing to place".into()
        } else if self.roots == 0 {
            "no scene yet".into()
        } else if self.instanced < self.roots {
            format!("{} of {} scenes placed", self.instanced, self.roots)
        } else if self.lights_pending > 0 {
            "placing the lamps' lights".into()
        } else {
            format!("{} scenes placed", self.roots)
        }
    }
}

/// On a scene root that Bevy has instanced.
#[derive(Component)]
pub(crate) struct SceneInstanced;

fn mark_instanced(
    ready: On<WorldInstanceReady>,
    roots: Query<(), With<WorldAssetRoot>>,
    mut commands: Commands,
) {
    if roots.contains(ready.entity) {
        commands.entity(ready.entity).try_insert(SceneInstanced);
    }
}

fn track_scene(
    mut scene: ResMut<SceneReady>,
    pending: Query<(), With<SceneLightsPending>>,
    roots: Query<Has<SceneInstanced>, With<WorldAssetRoot>>,
    landscapes: Query<
        Has<bevy_render_targets::landscape::Planted>,
        With<bevy_render_targets::landscape::Landscape>,
    >,
    selected: Option<Res<crate::scenes::SelectedScene>>,
) {
    if scene.ready {
        return;
    }
    // The main menu's scene is nothing, and nothing is there at once.
    if selected.is_some_and(|selected| selected.0.is_menu()) {
        scene.ready = true;
        return;
    }
    // Ground the engine makes is placed once what grows on it is.
    scene.roots = roots.iter().count() + landscapes.iter().count();
    scene.instanced = roots.iter().filter(|instanced| *instanced).count()
        + landscapes.iter().filter(|planted| *planted).count();
    scene.lights_pending = pending.iter().count();
    scene.ready = scene.roots > 0 && scene.instanced == scene.roots && scene.lights_pending == 0;
}

/// The tour and the clock it drives.
#[derive(SystemParam)]
struct TourControl<'w> {
    tour: ResMut<'w, Tour>,
    day_night: ResMut<'w, DayNight>,
}

impl TourControl<'_> {
    /// Held at the start of the loop, in daylight.
    fn hold_at_start(&mut self) {
        self.tour.time = Some(0.0);
        self.tour.playing = false;
    }

    /// Off, as T does.
    fn stop(&mut self) {
        self.tour.time = None;
        self.tour.playing = false;
        self.day_night.enabled = false;
        self.day_night.running = true;
    }
}

/// The line at the top of the screen during the player's benchmark.
#[derive(Component)]
struct BenchStatus;

/// The menu bar is not up while the player's benchmark runs: nothing is over
/// the scene that is measured but the line that says so, and the picture
/// taken at its end has no menu in it. The bar comes back as it was when the
/// benchmark is done or cancelled.
fn hide_menu_bar(
    bench: Option<Res<Bench>>,
    mut bars: Query<&mut Visibility, With<crate::settings::SettingsRoot>>,
    mut before: Local<Option<Visibility>>,
) {
    let running = bench.is_some_and(|bench| bench.player && bench.running());
    let Ok(mut bar) = bars.single_mut() else {
        return;
    };
    if running {
        if before.is_none() {
            *before = Some(*bar);
        }
        if *bar != Visibility::Hidden {
            *bar = Visibility::Hidden;
        }
    } else if let Some(before) = before.take() {
        *bar = before;
    }
}

fn show_status(
    bench: Option<Res<Bench>>,
    mut texts: Query<(Entity, &mut Text), With<BenchStatus>>,
    mut commands: Commands,
) {
    let status = bench
        .as_ref()
        .filter(|bench| bench.player)
        .and_then(|bench| {
            Some(match &bench.phase {
                Phase::Loading => "Benchmark: loading the scene".to_string(),
                Phase::Warming { .. } => "Benchmark: warming up (Esc cancels)".to_string(),
                Phase::Measuring { until } => format!(
                    "Benchmark: {:.0} s left (Esc cancels)",
                    until
                        .saturating_duration_since(Instant::now())
                        .as_secs_f32()
                        .ceil()
                ),
                // Not in the screenshot.
                _ => return None,
            })
        });
    match (status, texts.single_mut()) {
        (Some(status), Ok((_, mut text))) => {
            if text.0 != status {
                text.0 = status;
            }
        }
        (Some(status), Err(_)) => {
            commands.spawn((
                BenchStatus,
                Text::new(status),
                TextFont::from_font_size(15.0),
                TextColor(Color::WHITE),
                TextShadow::default(),
                TextLayout::justify(Justify::Center),
                Node {
                    position_type: PositionType::Absolute,
                    top: px(14.0),
                    width: percent(100.0),
                    ..default()
                },
                GlobalZIndex(90),
            ));
        }
        (None, Ok((entity, _))) => commands.entity(entity).despawn(),
        (None, Err(_)) => {}
    }
}

/// Rendered and generated frames so far.
#[cfg(feature = "upscaling")]
fn presented(world_stats: Option<&FrameGenStats>) -> (u64, u64) {
    world_stats.map_or((0, 0), |stats| (stats.rendered(), stats.generated()))
}
#[cfg(feature = "upscaling")]
type FrameGenStats = bevy_render_targets::bevy_upscalers::FrameGenerationStats;
#[cfg(not(feature = "upscaling"))]
#[derive(Resource)]
struct FrameGenStats;
#[cfg(not(feature = "upscaling"))]
fn presented(_: Option<&FrameGenStats>) -> (u64, u64) {
    (0, 0)
}

/// What the camera does during the bench (`BRT_BENCH_MOTION`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Still,
    Pan,
    Cut { reset: bool },
    Tour,
}

impl Motion {
    fn from_env() -> Self {
        match std::env::var("BRT_BENCH_MOTION").as_deref() {
            Ok("pan") => Self::Pan,
            Ok("cut") => Self::Cut { reset: true },
            Ok("cut-noreset") => Self::Cut { reset: false },
            Ok("tour") => Self::Tour,
            _ => Self::Still,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Still => "still",
            Self::Pan => "pan",
            Self::Cut { reset: true } => "cut",
            Self::Cut { reset: false } => "cut-noreset",
            Self::Tour => "tour",
        }
    }
}

/// `BRT_BENCH_MOTION=pan`: sways the camera around its spot.
fn pan_camera(
    bench: Res<Bench>,
    time: Res<Time<Real>>,
    mut cameras: Query<&mut Transform, crate::MainView>,
    mut start: Local<Option<(Transform, f32)>>,
) {
    if bench.motion != Motion::Pan || matches!(bench.phase, Phase::Loading | Phase::Done) {
        return;
    }
    let Ok(mut transform) = cameras.single_mut() else {
        return;
    };
    let now = time.elapsed_secs();
    let (base, since) = *start.get_or_insert((*transform, now));
    let angle = 8f32.to_radians() * ((now - since) * std::f32::consts::TAU / 5.0).sin();
    *transform = base;
    transform.rotate_y(angle);
}

enum Phase {
    /// Waiting for the glTF scenes and their lights.
    Loading,
    Warming {
        until: Instant,
    },
    Measuring {
        until: Instant,
    },
    /// Measured; cut to another camera, waiting `frames` before the screenshot.
    Cutting {
        line: String,
        frames: u32,
    },
    /// Measured; waiting for the screenshot before writing the line.
    Capturing {
        line: String,
        path: PathBuf,
        saved: Arc<AtomicBool>,
        until: Instant,
    },
    /// The line is complete.
    Written {
        line: String,
    },
    Done,
}

/// Spawn a screenshot of the primary window that is saved to `path`; the flag
/// is set once the file is written.
pub(crate) fn take_screenshot(commands: &mut Commands, path: PathBuf) -> Arc<AtomicBool> {
    let saved = Arc::new(AtomicBool::new(false));
    let flag = saved.clone();
    let mut save = save_to_disk(path);
    commands.spawn(crate::offscreen::screenshot()).observe(
        move |captured: On<ScreenshotCaptured>| {
            save(captured);
            flag.store(true, Ordering::Release);
        },
    );
    saved
}

/// F12: save a screenshot and log where it went.
fn screenshot_key(keys: Res<ButtonInput<KeyCode>>, mut commands: Commands) {
    if !keys.just_pressed(KeyCode::F12) {
        return;
    }
    let Some(dir) = user_dir() else {
        error!("screenshot: no writable folder");
        return;
    };
    let path = dir.join(format!("demo-{}.png", unix_millis()));
    info!("screenshot: saving {}", path.display());
    take_screenshot(&mut commands, path);
}

/// The folder for what the player saves: screenshots and benchmark results.
fn user_dir() -> Option<PathBuf> {
    // Nothing is written into a macOS application bundle: it is signed, and
    // may be on a read-only volume.
    let in_bundle = std::env::current_exe().is_ok_and(|exe| {
        exe.parent()
            .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
    });
    let dirs = [
        std::env::var_os("BRT_SCREENSHOT_DIR").map(PathBuf::from),
        if in_bundle {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Pictures/brt-demo"))
        } else {
            std::env::current_dir()
                .ok()
                .map(|dir| dir.join("screenshots"))
        },
        Some(std::env::temp_dir().join("demo-screenshots")),
    ];
    dirs.into_iter()
        .flatten()
        .find(|dir| std::fs::create_dir_all(dir).is_ok() && writable(dir))
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(".write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis())
}

/// Where the bench screenshot goes, if anywhere.
fn bench_screenshot_path(out: &str) -> Option<PathBuf> {
    match std::env::var("BRT_BENCH_SCREENSHOT") {
        Ok(value) if value == "0" => None,
        Ok(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => {
            let label = std::env::var("BRT_BENCH_LABEL").unwrap_or_default();
            let name: String = label
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let name = if name.is_empty() {
                format!("bench-{}", unix_millis())
            } else {
                name
            };
            let dir = Path::new(out).parent().unwrap_or(Path::new(""));
            Some(dir.join(format!("{name}.png")))
        }
    }
}

/// Append the bench line to `out` and print it.
fn write_line(out: &str, line: &str) {
    println!("BENCH {line}");
    if out.is_empty() {
        return;
    }
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)
        .and_then(|mut file| writeln!(file, "{line}"))
    {
        Ok(()) => info!("bench: wrote {out}"),
        Err(error) => error!("bench: could not write {out}: {error}"),
    }
}

/// `line` with one more field.
pub(crate) fn with_field(line: &str, key: &str, value: String) -> String {
    let body = line.strip_suffix('}').unwrap_or(line);
    format!("{body},{}:{value}}}", json_str(key))
}

/// CPU-side frame phases, shared between the main and the render world.
///
/// - `main`: one main-world update (First..Last).
/// - `render`: the render world's `Render` schedule.
/// - `acquire`: blocked in `prepare_windows` getting the swapchain image
///   (waiting for the GPU/display to free one).
/// - `submit`: render graph + queue submit + present (`Render`..`PostCleanup`),
///   split into `record` (render graph systems), `queue_submit` (the graph's
///   submission) and `present` (final submit, present, cleanup).
#[derive(Resource, Clone, Default)]
pub(crate) struct FramePhases(Arc<Mutex<PhaseLog>>);

impl FramePhases {
    /// Starts collecting the phases of each frame, from none.
    pub(crate) fn start_recording(&self) {
        *self.0.lock().unwrap() = PhaseLog {
            recording: true,
            ..default()
        };
    }

    /// Stops collecting; the mean of each phase, as the `cpu_phases` object.
    pub(crate) fn stop_recording(&self) -> String {
        let mut log = self.0.lock().unwrap();
        log.recording = false;
        // The mean of each phase, then the longest single frame of the four
        // a stall can hide in: a mean of 11 ms can be 300 frames of 11 or
        // 290 of 6 and ten of 150, and only the second is a fault.
        format!(
            "{{\"main_ms\":{:.3},\"render_ms\":{:.3},\"acquire_ms\":{:.3},\"submit_present_ms\":{:.3},\"record_ms\":{:.3},\"queue_submit_ms\":{:.3},\"present_ms\":{:.3},\"main_max_ms\":{:.3},\"acquire_max_ms\":{:.3},\"record_max_ms\":{:.3},\"queue_submit_max_ms\":{:.3},\"present_max_ms\":{:.3}}}",
            mean(&log.main),
            mean(&log.render),
            mean(&log.acquire),
            mean(&log.submit),
            mean(&log.record),
            mean(&log.queue_submit),
            mean(&log.present),
            longest(&log.main),
            longest(&log.acquire),
            longest(&log.record),
            longest(&log.queue_submit),
            longest(&log.present)
        )
    }
}

#[derive(Default)]
struct PhaseLog {
    recording: bool,
    main_started: Option<Instant>,
    render_started: Option<Instant>,
    acquire_started: Option<Instant>,
    acquire_ms: f32,
    submit_started: Option<Instant>,
    recorded_at: Option<Instant>,
    submitted_at: Option<Instant>,
    main: Vec<f32>,
    record: Vec<f32>,
    queue_submit: Vec<f32>,
    present: Vec<f32>,
    render: Vec<f32>,
    acquire: Vec<f32>,
    submit: Vec<f32>,
}

fn ms_since(start: Option<Instant>) -> Option<f32> {
    start.map(|start| start.elapsed().as_secs_f32() * 1000.0)
}

fn main_start(phases: Res<FramePhases>) {
    phases.0.lock().unwrap().main_started = Some(Instant::now());
}

fn main_end(phases: Res<FramePhases>) {
    let mut log = phases.0.lock().unwrap();
    if let Some(ms) = ms_since(log.main_started.take())
        && log.recording
    {
        log.main.push(ms);
    }
}

fn render_start(phases: Res<FramePhases>) {
    let mut log = phases.0.lock().unwrap();
    log.render_started = Some(Instant::now());
    log.acquire_ms = 0.0;
}

fn acquire_start(phases: Res<FramePhases>) {
    phases.0.lock().unwrap().acquire_started = Some(Instant::now());
}

fn acquire_end(phases: Res<FramePhases>) {
    let mut log = phases.0.lock().unwrap();
    log.acquire_ms = ms_since(log.acquire_started.take()).unwrap_or(0.0);
}

fn submit_start(phases: Res<FramePhases>) {
    phases.0.lock().unwrap().submit_started = Some(Instant::now());
}

fn graph_recorded(phases: Res<FramePhases>) {
    phases.0.lock().unwrap().recorded_at = Some(Instant::now());
}

fn graph_submitted(phases: Res<FramePhases>) {
    phases.0.lock().unwrap().submitted_at = Some(Instant::now());
}

fn render_end(phases: Res<FramePhases>) {
    let mut log = phases.0.lock().unwrap();
    let (submit_started, recorded, submitted) = (
        log.submit_started,
        log.recorded_at.take(),
        log.submitted_at.take(),
    );
    if !log.recording {
        return;
    }
    if let (Some(start), Some(recorded), Some(submitted)) = (submit_started, recorded, submitted) {
        log.record.push((recorded - start).as_secs_f32() * 1000.0);
        log.queue_submit
            .push((submitted - recorded).as_secs_f32() * 1000.0);
        log.present.push(submitted.elapsed().as_secs_f32() * 1000.0);
    }
    if let Some(ms) = ms_since(log.render_started.take()) {
        log.render.push(ms);
        let acquire = log.acquire_ms;
        log.acquire.push(acquire);
    }
    if let Some(ms) = ms_since(log.submit_started.take()) {
        log.submit.push(ms);
    }
}

fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / values.len().max(1) as f32
}

fn longest(values: &[f32]) -> f32 {
    values.iter().copied().fold(0.0, f32::max)
}

/// The frames that stalled: how many took more than three times the median,
/// and the time they took beyond it.
fn stalls(sorted: &[f32]) -> (usize, f32) {
    let median = percentile(sorted, 0.5);
    let stalled = sorted.iter().filter(|ms| **ms > median * 3.0);
    (
        stalled.clone().count(),
        // An empty sum of floats is -0.0, which would print as "-0.0".
        stalled.map(|ms| ms - median).sum::<f32>() + 0.0,
    )
}

fn env_f32(name: &str) -> Option<f32> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
}

#[allow(clippy::too_many_arguments)]
fn run_bench(
    mut bench: ResMut<Bench>,
    time: Res<Time<Real>>,
    phases: Res<FramePhases>,
    ready: (Res<RenderReadiness>, Option<Res<LoadingScreen>>),
    paused: Res<crate::pause::Paused>,
    diagnostics: Res<DiagnosticsStore>,
    adapter: Option<Res<RenderAdapterInfo>>,
    cameras: Query<(&RenderFeatures, Option<&Upscaling>, &Camera), crate::MainView>,
    reasons: Res<UpscalerReasons>,
    (lighting_reasons, denoiser_reasons): (Res<LightingReasons>, Res<SolariDenoiserReasons>),
    windows: Query<&Window>,
    mut transforms: Query<(Entity, &mut Transform), crate::MainView>,
    mut tour: TourControl,
    (frame_gen, memory): (Option<Res<FrameGenStats>>, MemoryReading),
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    let now = Instant::now();
    if bench.player && bench.running() && paused.is_open() {
        // Esc: the menu is open, so the frame times mean nothing.
        info!("bench: cancelled");
        phases.0.lock().unwrap().recording = false;
        tour.stop();
        commands.remove_resource::<Bench>();
        return;
    }
    let warmup = bench.warmup;
    // A scene without a tour is measured where it opens.
    let touring = bench.motion == Motion::Tour && tour.tour.exists();
    let measure = if touring {
        Duration::from_secs_f32(tour.tour.length)
    } else {
        bench.measure
    };
    match &mut bench.phase {
        Phase::Loading => {
            let (readiness, loading) = ready;
            // After a switch, the last scene's readiness is not the new one's:
            // wait until the new scene is the one shown (its readiness rearmed).
            if let Some(next) = bench.awaiting {
                if crate::scenes::current() != next {
                    return;
                }
                bench.awaiting = None;
                return;
            }
            if readiness.timed_out() && !bench.player {
                // A measurement of a scene still loading would mean nothing.
                error!("bench: {}", readiness.summary());
                eprintln!(
                    "error: the scene was not ready to render, no benchmark: {}",
                    readiness.pending_text()
                );
                exit.write(AppExit::from_code(3));
                bench.phase = Phase::Done;
            } else if readiness.finished() && loading.is_none_or(|screen| screen.gone()) {
                info!(
                    "bench: scene ready to render, warming up for {:.0}s",
                    warmup.as_secs_f32()
                );
                if touring {
                    // Held at its start, in daylight, until measuring.
                    tour.hold_at_start();
                } else if bench.motion == Motion::Tour {
                    warn!(
                        "bench: this scene has no two cameras to tour between; measuring {:.0}s where it opens",
                        measure.as_secs_f32()
                    );
                }
                bench.phase = Phase::Warming {
                    until: now + warmup,
                };
            }
        }
        Phase::Warming { until } => {
            if now >= *until {
                info!("bench: measuring for {:.0}s", measure.as_secs_f32());
                phases.start_recording();
                bench.presented_at_start = presented(frame_gen.as_deref());
                if touring {
                    tour.tour.time = Some(0.0);
                    tour.tour.playing = true;
                }
                bench.phase = Phase::Measuring {
                    until: now + measure,
                };
            }
        }
        Phase::Measuring { until } => {
            let until = *until;
            let delta = time.delta_secs() * 1000.0;
            bench.frames.push(delta);
            if bench.shots > 0
                && let Some(at) = tour.tour.time
                && bench.shots_taken < bench.shots
                && at >= tour.tour.length * bench.shots_taken as f32 / bench.shots as f32
                && let Some(path) = bench_screenshot_path(&bench.out)
            {
                let stem = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let shot = path.with_file_name(format!("{stem}-tour-{:02}.png", bench.shots_taken));
                info!("bench: tour shot at {at:.1}s, {}", shot.display());
                take_screenshot(&mut commands, shot);
                bench.shots_taken += 1;
            }
            if now >= until {
                let cpu_phases = phases.stop_recording();
                let line = report(
                    &std::env::var("BRT_BENCH_LABEL").unwrap_or_default(),
                    &cpu_phases,
                    &bench.frames,
                    &diagnostics,
                    adapter.as_deref(),
                    cameras.single().ok(),
                    &reasons,
                    windows.iter().next(),
                );
                let line = with_lighting_running(
                    &line,
                    cameras.single().ok().map(|(features, ..)| features),
                    &lighting_reasons,
                    &denoiser_reasons,
                );
                let mut line = with_field(&line, "motion", json_str(bench.motion.name()));
                line = with_field(&line, "scene", json_str(crate::scenes::current().name()));
                if let Some(memory) = memory.field() {
                    line = with_field(&line, "gpu_memory_mib", memory);
                }
                let (rendered, generated) = presented(frame_gen.as_deref());
                let (rendered_0, generated_0) = bench.presented_at_start;
                if bench.player {
                    line = with_field(&line, "started_by", json_str("player"));
                    bench.summary = summary(
                        &bench.frames,
                        (rendered - rendered_0) + (generated - generated_0),
                        adapter.as_deref(),
                        cameras.single().ok(),
                        &reasons,
                        windows.iter().next(),
                    );
                }
                if generated > 0 {
                    // Presented by frame generation while measuring.
                    line = with_field(
                        &line,
                        "framegen_rendered",
                        (rendered - rendered_0).to_string(),
                    );
                    line = with_field(
                        &line,
                        "framegen_generated",
                        (generated - generated_0).to_string(),
                    );
                }
                if touring {
                    line = with_field(&line, "tour_seconds", format!("{:.2}", tour.tour.length));
                    // Stop at the start again, in daylight, for the screenshot.
                    tour.hold_at_start();
                }
                if let Motion::Cut { reset } = bench.motion
                    && let Ok((camera, mut transform)) = transforms.single_mut()
                {
                    // To the scene's next static camera after the one it
                    // opened on (`BRT_CAMERA`), as the 1/2/3 keys do.
                    let presets = crate::camera_presets();
                    let current = std::env::var("BRT_CAMERA")
                        .ok()
                        .and_then(|n| n.parse::<usize>().ok())
                        .unwrap_or(0)
                        .min(presets.len().saturating_sub(1));
                    if let Some(next) = presets.get((current + 1) % presets.len().max(1)) {
                        *transform = *next;
                    }
                    if reset {
                        commands.entity(camera).insert(CameraCut);
                    }
                    info!("bench: cut to the next camera (reset: {reset})");
                    bench.phase = Phase::Cutting { line, frames: 2 };
                } else {
                    bench.phase = capture(&bench, line, now, &mut commands);
                }
            }
        }
        Phase::Cutting { line, frames } => {
            if *frames == 0 {
                let line = std::mem::take(line);
                bench.phase = capture(&bench, line, now, &mut commands);
            } else {
                *frames -= 1;
            }
        }
        Phase::Capturing {
            line,
            path,
            saved,
            until,
        } => {
            let saved = saved.load(Ordering::Acquire) && path.is_file();
            if saved || now >= *until {
                let line = if saved {
                    with_field(line, "screenshot", json_str(&path.to_string_lossy()))
                } else {
                    warn!("bench: screenshot not saved within 10 s");
                    with_field(line, "screenshot", "null".into())
                };
                bench.phase = Phase::Written { line };
            }
        }
        Phase::Written { line } => {
            let line = std::mem::take(line);
            write_line(&bench.out, &line);
            if bench.player {
                let mut text = std::mem::take(&mut bench.summary);
                if !bench.out.is_empty() {
                    text.push_str(&format!("\nSaved to {}", bench.out));
                }
                tour.stop();
                commands.insert_resource(BenchResult(text));
            } else if let Some(next) = bench.then.pop_front() {
                // The next scene of `BRT_BENCH_THEN`, measured the same way.
                match crate::scenes::SceneId::from_name(&next) {
                    Some(scene) => {
                        info!("bench: switching to {next}");
                        commands.insert_resource(crate::scenes::SceneChangeRequest(Some(scene)));
                        bench.frames.clear();
                        bench.shots_taken = 0;
                        bench.awaiting = Some(scene);
                        bench.phase = Phase::Loading;
                        return;
                    }
                    None => {
                        error!("bench: BRT_BENCH_THEN names no scene `{next}`");
                        eprintln!("error: BRT_BENCH_THEN names no scene `{next}`");
                        exit.write(AppExit::from_code(3));
                    }
                }
            } else {
                exit.write(AppExit::Success);
            }
            bench.phase = Phase::Done;
        }
        Phase::Done => {}
    }
}

/// Takes the screenshot, if there is to be one; the line is written after it.
fn capture(bench: &Bench, line: String, now: Instant, commands: &mut Commands) -> Phase {
    // Taken after measuring, so it does not cost a measured frame.
    match bench.screenshot_path() {
        Some(path) => {
            info!("bench: saving screenshot {}", path.display());
            let saved = take_screenshot(commands, path.clone());
            Phase::Capturing {
                line,
                path,
                saved,
                until: now + Duration::from_secs(10),
            }
        }
        None => Phase::Written { line },
    }
}

/// `line` with what lit the measured frames (`lighting_running`: Solari only
/// where it can run) and what denoised them (`solari_denoiser_running`: the
/// selected denoiser only where it can run, and why not).
pub(crate) fn with_lighting_running(
    line: &str,
    features: Option<&RenderFeatures>,
    lighting_reasons: &LightingReasons,
    denoiser_reasons: &SolariDenoiserReasons,
) -> String {
    let raytraced = features.is_some_and(|features| {
        features.lighting == LightingTechnique::Solari && lighting_reasons.solari.is_none()
    });
    let lighting = if raytraced { "Solari" } else { "Raster" };
    let mut line = with_field(line, "lighting_running", json_str(lighting));
    // Why the lighting asked for does not run, as for the denoiser.
    if let Some(reason) = features.and_then(|features| lighting_reasons.reason(features.lighting)) {
        line = with_field(&line, "lighting_unavailable", json_str(reason));
    }
    let denoiser = features.map_or(SolariDenoiser::None, |features| features.solari_denoiser);
    let running = if raytraced && denoiser_reasons.supports(denoiser) {
        denoiser
    } else {
        SolariDenoiser::None
    };
    let mut line = with_field(&line, "solari_denoiser_running", json_str(running.name()));
    if let Some(reason) = denoiser_reasons.reason(denoiser) {
        line = with_field(&line, "solari_denoiser_unavailable", json_str(reason));
    }
    line
}

/// Frames per second over the slowest 1% of `sorted` frame times (ms).
fn low_fps(sorted: &[f32]) -> f32 {
    let count = (sorted.len() / 100).max(1).min(sorted.len());
    let slowest = &sorted[sorted.len() - count..];
    1000.0 / mean(slowest).max(0.001)
}

/// The player's result, a line per fact.
fn summary(
    frames: &[f32],
    presented: u64,
    adapter: Option<&RenderAdapterInfo>,
    camera: Option<(&RenderFeatures, Option<&Upscaling>, &Camera)>,
    reasons: &UpscalerReasons,
    window: Option<&Window>,
) -> String {
    let mut sorted = frames.to_vec();
    sorted.sort_by(f32::total_cmp);
    let seconds = frames.iter().sum::<f32>() / 1000.0;
    let mut lines = vec![
        format!("Average: {:.1} FPS", 1000.0 / mean(frames).max(0.001)),
        format!("1% low: {:.1} FPS", low_fps(&sorted)),
        format!("{} frames in {seconds:.1} s", frames.len()),
    ];
    if presented > 0 && seconds > 0.0 {
        lines.push(format!(
            "Shown with frame generation: {:.1} FPS",
            presented as f32 / seconds
        ));
    }
    if let Some(adapter) = adapter {
        lines.push(format!("{} ({:?})", adapter.name, adapter.backend));
    }
    if let Some(window) = window {
        lines.push(format!(
            "{}x{}",
            window.resolution.physical_width(),
            window.resolution.physical_height()
        ));
    }
    if let Some((features, upscaling, _)) = camera {
        lines.push(format!("Ambient occlusion: {}", features.ao.label()));
        let mut upscaler = match upscaling {
            Some(_) => format!(
                "Upscaler: {} ({})",
                features.upscaler.label(),
                features.upscaler_quality.label()
            ),
            None => "Upscaler: off".to_string(),
        };
        if let Some(reason) = reasons
            .reason(features.upscaler)
            .or(reasons.failure(features.upscaler))
        {
            upscaler.push_str(&format!(" ({}: {reason})", features.upscaler.label()));
        }
        lines.push(upscaler);
    }
    lines.join("\n")
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f32 * p).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

/// The fields that say why the requested upscaler did not run.
///
/// `upscaler_unavailable`: this GPU, driver or platform cannot run it (not a
/// failure). `upscaler_failed`: it failed, or its runtime is not deployed on
/// this machine, which `upscaler_missing_runtime` then says: an installation
/// error, counted as a failure so a matrix without the runtime cannot pass.
fn upscaler_outcome(
    reasons: &UpscalerReasons,
    technique: UpscalerTechnique,
) -> Vec<(&'static str, String)> {
    let mut fields = Vec::new();
    let missing = reasons.runtime_missing(technique);
    if let Some(reason) = reasons.reason(technique) {
        if missing {
            fields.push(("upscaler_failed", json_str(reason)));
            fields.push(("upscaler_missing_runtime", "true".to_string()));
        } else {
            fields.push(("upscaler_unavailable", json_str(reason)));
        }
    }
    if let Some(error) = reasons.failure(technique).filter(|_| !missing) {
        fields.push(("upscaler_failed", json_str(error)));
    }
    fields
}

pub(crate) fn json_str(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The frame-time statistics of a line, over `frames` (ms), as JSON numbers.
pub(crate) fn frame_stats(frames: &[f32]) -> [(&'static str, String); 10] {
    let mut sorted = frames.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mean = frames.iter().sum::<f32>() / frames.len().max(1) as f32;
    let (stall_frames, stall_ms) = stalls(&sorted);
    [
        ("frames", frames.len().to_string()),
        ("mean_ms", format!("{mean:.3}")),
        ("fps", format!("{:.2}", 1000.0 / mean.max(0.001))),
        ("p50_ms", format!("{:.3}", percentile(&sorted, 0.5))),
        ("p95_ms", format!("{:.3}", percentile(&sorted, 0.95))),
        ("p99_ms", format!("{:.3}", percentile(&sorted, 0.99))),
        ("fps_1pct_low", format!("{:.2}", low_fps(&sorted))),
        (
            "max_ms",
            format!("{:.3}", sorted.last().copied().unwrap_or(0.0)),
        ),
        ("stall_frames", stall_frames.to_string()),
        ("stall_ms", format!("{stall_ms:.1}")),
    ]
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn report(
    label: &str,
    cpu_phases: &str,
    frames: &[f32],
    diagnostics: &DiagnosticsStore,
    adapter: Option<&RenderAdapterInfo>,
    camera: Option<(&RenderFeatures, Option<&Upscaling>, &Camera)>,
    reasons: &UpscalerReasons,
    window: Option<&Window>,
) -> String {
    let mut fields: Vec<String> = Vec::new();
    let mut push = |key: &str, value: String| fields.push(format!("{}:{value}", json_str(key)));

    push("label", json_str(label));
    push("demo_version", json_str(env!("CARGO_PKG_VERSION")));
    push("timestamp_unix", (unix_millis() / 1000).to_string());
    // The machine, for comparing submitted results. Read once, after measuring.
    let system = SystemInfo::default();
    push("os", json_str(&system.os));
    push("kernel", json_str(&system.kernel));
    push("cpu", json_str(&system.cpu));
    push("cpu_cores", json_str(&system.core_count));
    push("memory", json_str(&system.memory));
    if let Some(adapter) = adapter {
        push("adapter", json_str(&adapter.name));
        push("backend", json_str(&format!("{:?}", adapter.backend)));
        push("driver", json_str(&adapter.driver_info));
        push("driver_version", json_str(&adapter.driver));
    }
    if let Some(window) = window {
        push(
            "output",
            format!(
                "[{},{}]",
                window.resolution.physical_width(),
                window.resolution.physical_height()
            ),
        );
    }
    if let Some(window) = window {
        push("present", json_str(&format!("{:?}", window.present_mode)));
    }
    if let Some((features, upscaling, camera)) = camera {
        push("ao", json_str(&format!("{:?}", features.ao)));
        push("lighting", json_str(&format!("{:?}", features.lighting)));
        push("solari_restir", features.solari_restir.to_string());
        push("solari_denoiser", json_str(features.solari_denoiser.name()));
        push(
            "upscaler_requested",
            json_str(&format!("{:?}", features.upscaler)),
        );
        push(
            "quality",
            json_str(&format!("{:?}", features.upscaler_quality)),
        );
        push(
            "upscaler_running",
            json_str(&upscaling.map_or("none".to_string(), |u| format!("{:?}", u.technique))),
        );
        if let Some(size) = camera.physical_viewport_size() {
            push("viewport", format!("[{},{}]", size.x, size.y));
        }
        for (key, value) in upscaler_outcome(reasons, features.upscaler) {
            push(key, value);
        }
    }
    if let Some(version) = &reasons.xess_version {
        push("xess_version", json_str(version));
    }
    if let Some(provider) = &reasons.fsr4_provider {
        push("fsr_provider", json_str(provider));
    }
    for (key, value) in frame_stats(frames) {
        push(key, value);
    }
    if std::env::var("BRT_BENCH_FRAMES").is_ok_and(|v| v == "1") {
        let times: Vec<String> = frames.iter().map(|ms| format!("{ms:.2}")).collect();
        push("frame_ms", format!("[{}]", times.join(",")));
    }

    // Per-pass GPU and CPU (command encoding) time from RenderDiagnosticsPlugin,
    // when enabled. `gpu_total_ms` vs `mean_ms` shows whether the frame is GPU
    // bound: a large gap is time the GPU spends idle (CPU, sync, present).
    for (suffix, key, total_key) in [
        ("/elapsed_gpu", "gpu_ms", "gpu_total_ms"),
        ("/elapsed_cpu", "cpu_ms", "cpu_total_ms"),
    ] {
        let mut passes: Vec<(String, f64)> = diagnostics
            .iter()
            .filter_map(|diagnostic| {
                let path = diagnostic.path().as_str();
                let pass = path
                    .strip_prefix("render/")?
                    .strip_suffix(suffix)?
                    .to_string();
                Some((pass, diagnostic.average()?))
            })
            .collect();
        passes.sort_by(|a, b| b.1.total_cmp(&a.1));
        if passes.is_empty() {
            continue;
        }
        let total: f64 = passes.iter().map(|(_, ms)| ms).sum();
        push(total_key, format!("{total:.3}"));
        let body = passes
            .iter()
            .map(|(pass, ms)| format!("{}:{ms:.3}", json_str(pass)))
            .collect::<Vec<_>>()
            .join(",");
        push(key, format!("{{{body}}}"));
    }

    push("cpu_phases", cpu_phases.to_string());

    format!("{{{}}}", fields.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::uuid::Uuid;
    use bevy::reflect::{FromReflect, tuple_struct::DynamicTupleStruct};
    use bevy::world_serialization::InstanceId;

    /// Roots to instance in the next `PostUpdate`, where Bevy's scene spawner
    /// runs (after `Update`).
    #[derive(Resource, Default)]
    struct ToInstance(Vec<Entity>);

    fn instance(mut to_instance: ResMut<ToInstance>, mut commands: Commands) {
        let mut id = DynamicTupleStruct::default();
        id.insert(Uuid::nil());
        let instance_id = InstanceId::from_reflect(&id).expect("InstanceId is a Uuid");
        for entity in to_instance.0.drain(..) {
            commands.trigger(WorldInstanceReady {
                entity,
                instance_id,
            });
        }
    }

    /// `main`'s observer, which queues a scene's lights.
    fn queue_lights(ready: On<WorldInstanceReady>, mut commands: Commands) {
        commands
            .entity(ready.entity)
            .insert(SceneLightsPending { frames: 3 });
    }

    /// What `add_pending_scene_lights` does with `BRT_NO_PRACTICAL_LIGHTS=1`:
    /// the marker comes off in the frame it went on.
    fn no_lights(roots: Query<Entity, With<SceneLightsPending>>, mut commands: Commands) {
        for root in &roots {
            commands.entity(root).remove::<SceneLightsPending>();
        }
    }

    fn scene_app(lights: bool) -> (App, [Entity; 2]) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<SceneReady>()
            .init_resource::<ToInstance>()
            .add_observer(mark_instanced)
            .add_observer(queue_lights)
            .add_systems(Update, track_scene)
            .add_systems(PostUpdate, instance);
        if lights {
            app.add_systems(Last, crate::add_pending_scene_lights);
        } else {
            app.add_systems(Last, no_lights);
        }
        let roots = [
            app.world_mut().spawn(WorldAssetRoot::default()).id(),
            app.world_mut().spawn(WorldAssetRoot::default()).id(),
        ];
        (app, roots)
    }

    fn ready_after(app: &mut App, updates: usize) -> bool {
        for _ in 0..updates {
            app.update();
        }
        app.world().resource::<SceneReady>().ready()
    }

    #[test]
    fn the_scene_is_ready_once_every_root_is_instanced_and_lit() {
        let (mut app, [first, second]) = scene_app(true);
        assert!(!ready_after(&mut app, 3), "ready with nothing instanced");
        app.world_mut().resource_mut::<ToInstance>().0.push(first);
        assert!(!ready_after(&mut app, 8), "ready with one of two scenes");
        app.world_mut().resource_mut::<ToInstance>().0.push(second);
        assert!(!ready_after(&mut app, 2), "ready while lights are placed");
        assert!(ready_after(&mut app, 4), "never ready");
    }

    #[test]
    fn the_scene_is_ready_without_practical_lights() {
        let (mut app, roots) = scene_app(false);
        app.world_mut().resource_mut::<ToInstance>().0.extend(roots);
        assert!(
            ready_after(&mut app, 3),
            "with practical lights off the scene never became ready: {}",
            app.world().resource::<SceneReady>().detail()
        );
    }

    #[test]
    fn a_missing_runtime_is_a_failure_and_an_unsupported_gpu_is_not() {
        let reasons = UpscalerReasons {
            xess: Some("XeSS runtime not found: deploy libxess.dll next to the executable".into()),
            xess_runtime_missing: true,
            fsr4: Some("AMD's runtime only offers FSR 3.1.6 on this GPU".into()),
            ..default()
        };
        assert_eq!(
            upscaler_outcome(&reasons, UpscalerTechnique::Xess),
            [
                (
                    "upscaler_failed",
                    json_str("XeSS runtime not found: deploy libxess.dll next to the executable")
                ),
                ("upscaler_missing_runtime", "true".to_string()),
            ]
        );
        assert_eq!(
            upscaler_outcome(&reasons, UpscalerTechnique::Fsr4),
            [(
                "upscaler_unavailable",
                json_str("AMD's runtime only offers FSR 3.1.6 on this GPU")
            )]
        );
        assert!(upscaler_outcome(&reasons, UpscalerTechnique::Fsr1).is_empty());
    }
}

/// What the GPU memory goes to, for a benchmark line (`gpu_memory_mib`).
#[derive(SystemParam)]
pub(crate) struct MemoryReading<'w> {
    budget: Option<Res<'w, bevy_render_targets::GpuMemoryBudget>>,
    usage: Option<Res<'w, bevy_render_targets::GpuMemoryUse>>,
    limit: Option<Res<'w, bevy_render_targets::bevy_textures::TextureLimit>>,
    streaming: Option<Res<'w, bevy_render_targets::gpu_memory::TextureStreaming>>,
}

impl MemoryReading<'_> {
    /// The field's JSON; `None` where nothing is known.
    pub(crate) fn field(&self) -> Option<String> {
        memory_json(
            self.budget.as_deref(),
            self.usage.as_deref(),
            // Streamed: the largest side a texture holds; else the limit for all.
            match self.streaming.as_deref().and_then(|streaming| streaming.largest_side()) {
                Some(side) => Some(side),
                None => self.limit.as_deref().and_then(|limit| limit.get()),
            },
        )
    }
}

/// In MiB: what the driver says this process uses and may use, what of it
/// the images and the meshes take, and the rest (render targets, shadow
/// maps, the driver's own); how many images and meshes; and the largest side
/// a scene's texture was given (`null`: as authored).
pub(crate) fn memory_json(
    budget: Option<&bevy_render_targets::GpuMemoryBudget>,
    usage: Option<&bevy_render_targets::GpuMemoryUse>,
    texture_limit: Option<u32>,
) -> Option<String> {
    if budget.is_none() && usage.is_none() {
        return None;
    }
    let mib = |bytes: u64| bytes >> 20;
    let mut fields = Vec::new();
    if let Some(budget) = budget {
        fields.push(format!("\"used\":{}", mib(budget.used)));
        fields.push(format!("\"budget\":{}", mib(budget.budget)));
        fields.push(format!("\"available\":{}", mib(budget.available)));
        fields.push(format!("\"source\":{}", json_str(budget.source)));
    }
    if let Some(usage) = usage {
        fields.push(format!("\"images\":{}", mib(usage.images)));
        fields.push(format!("\"meshes\":{}", mib(usage.meshes)));
        fields.push(format!("\"mesh_buffers\":{}", mib(usage.mesh_buffers)));
        fields.push(format!("\"mesh_slabs\":{}", usage.mesh_slabs));
        if let Some(budget) = budget {
            // The rest: what is neither an image nor the meshes' buffers.
            let rest = budget.used.saturating_sub(usage.images + usage.mesh_buffers.max(usage.meshes));
            fields.push(format!("\"rest\":{}", mib(rest)));
        }
        fields.push(format!("\"image_count\":{}", usage.image_count));
        fields.push(format!("\"mesh_count\":{}", usage.mesh_count));
        fields.push(format!("\"mesh_vertices\":{}", usage.mesh_vertices));
    }
    fields.push(format!(
        "\"texture_limit\":{}",
        texture_limit.map_or("null".to_string(), |side| side.to_string())
    ));
    Some(format!("{{{}}}", fields.join(",")))
}
