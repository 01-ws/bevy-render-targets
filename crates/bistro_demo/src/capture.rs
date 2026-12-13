//! Capture plans and determinism mode.
//!
//! `BISTRO_PLAN=<plan.toml>` runs a list of steps in one launch: change
//! settings live, let temporal history settle, measure frames, save a
//! screenshot and write a JSON line per capture, then exit (code 0; 2 for a
//! plan that does not read, before the window opens; 3 for a step that
//! cannot be carried out). The format is in `docs/capture-plan.md` and
//! `capture_plan.rs`.
//!
//! A plan's settings take the same paths as the keyboard and the menus: the
//! camera's [`RenderFeatures`] for AO, upscaler, quality, lighting, denoiser
//! and ReSTIR (as `O`, `U`, `Y`, `L` and the Graphics menu write them);
//! [`go_to_camera`] for the static cameras (the Static camera row);
//! [`PerfKnobs::auto_exposure`] (the Auto exposure row);
//! [`Presentation`] for the present mode (the VSync row; the window follows
//! it in `bench::bench_present_mode`); [`DayNight::hold_at`] for the hour (as
//! the tour holds it). The line is `bench.rs`'s, made by the same function.
//!
//! Determinism mode (`deterministic = true` in a plan, or
//! `BISTRO_DETERMINISTIC=1` for any run) keeps every run's picture the same:
//! the day clock and the tour stopped, the clouds still (at the same place in
//! every run), auto exposure off unless asked for, the camera static.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bevy::{
    camera::Exposure,
    camera_controller::free_camera::FreeCameraState,
    diagnostic::DiagnosticsStore,
    ecs::system::SystemParam,
    post_process::auto_exposure::{
        AutoExposure, AutoExposureCompensationCurve, AutoExposureReadings,
    },
    prelude::*,
    render::{
        error_handler::{RenderError, RenderErrorHandler, RenderErrorPolicy},
        renderer::RenderAdapterInfo,
        view::screenshot::{ScreenshotCaptured, save_to_disk},
    },
    window::{
        Monitor, MonitorSelection, PrimaryMonitor, PrimaryWindow, VideoMode, VideoModeSelection,
        WindowMode,
    },
};
use bevy_render_targets::{
    GpuMemoryBudget, GpuMemoryGate, LightingReasons, LightingTechnique, ReadinessOutcome,
    RenderFeatures, RenderReadiness, RendererCapabilities, SolariDenoiserReasons, UpscalerReasons,
};
use serde_json::{Value, json};

use crate::bench::{self, FramePhases, Upscaling};
use crate::capture_plan::{self, Action, Capture, ExposureMode, Plan, Set, Settle};
use crate::clouds::Clouds;
use crate::display::{DebugView, Presentation};
use crate::loading::LoadingScreen;
use crate::settings::{CAMERA_NAMES, SettingsRoot, ShownCamera, go_to_camera, select_denoiser};
use crate::solari_reference::ReferenceAccumulation;
use crate::tour::Tour;
use crate::{
    CameraMode, DayNight, DisplayState, ExposureHold, MainView, MeteringExposure, PerfKnobs,
    street_probe,
};

pub(crate) struct CapturePlugin;

impl Plugin for CapturePlugin {
    fn build(&self, app: &mut App) {
        let plan = std::env::var_os("BISTRO_PLAN").map(|path| {
            let path = PathBuf::from(path);
            let out = std::env::var_os("BISTRO_PLAN_OUT").map(PathBuf::from);
            match capture_plan::load(&path, out).and_then(prepare) {
                Ok(plan) => plan,
                Err(error) => {
                    eprintln!("error: BISTRO_PLAN={}:\n{error}", path.display());
                    std::process::exit(2);
                }
            }
        });
        let deterministic = env_flag("BISTRO_DETERMINISTIC")
            || plan.as_ref().is_some_and(|plan| plan.deterministic);
        if deterministic {
            app.insert_resource(Determinism::default());
        }
        app.add_systems(
            Update,
            (
                hold_still.run_if(resource_exists::<Determinism>),
                run_plan.run_if(resource_exists::<PlanRun>),
            )
                .chain()
                .before(crate::controls),
        );
        if let Some(plan) = plan {
            info!(
                "plan: {} ({} steps, {} captures), lines to {}, screenshots to {}",
                plan.path.display(),
                plan.actions.len(),
                plan.captures(),
                plan.out.display(),
                plan.screenshots.display()
            );
            for warning in &plan.warnings {
                warn!("plan: {warning}");
            }
            let mut run = PlanRun::new(plan, deterministic);
            if let Err(error) = take_exposures(&mut run) {
                eprintln!(
                    "error: BISTRO_PLAN={}:
{error}",
                    run.plan.path.display()
                );
                std::process::exit(2);
            }
            app.insert_resource(run);
            guard_the_plan(app);
        }
    }
}

/// The plan being run asks for the path-traced Solari reference
/// (`reference = "pathtraced"`): `main` adds its plugin.
#[allow(dead_code)]
pub(crate) fn plan_wants_reference(app: &App) -> bool {
    app.world()
        .get_resource::<PlanRun>()
        .is_some_and(|run| run.plan.reference.is_some())
}

/// A plan stops with exit code 3 and a message on whatever goes wrong, and
/// never hangs: a rendering error (an exclusive fullscreen mode the swapchain
/// refuses, a surface lost on the mode change), a panic, or no frame for
/// [`HANG_WAIT`].
fn guard_the_plan(app: &mut App) {
    app.insert_resource(RenderErrorHandler(plan_render_error));
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        eprintln!("error: BISTRO_PLAN: the demo panicked; the plan stops (exit 3)");
        std::process::exit(3);
    }));
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let last = LAST_FRAME_MS.load(Ordering::Relaxed);
            if last != 0 && unix_ms().saturating_sub(last) > HANG_WAIT.as_millis() as u64 {
                eprintln!(
                    "error: BISTRO_PLAN: no frame for {HANG_WAIT:?}; the plan stops (exit 3)"
                );
                std::process::exit(3);
            }
        }
    });
}

/// When the plan last ran, in Unix milliseconds: the hang watchdog's clock.
static LAST_FRAME_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The longest a plan may go without a frame.
const HANG_WAIT: Duration = Duration::from_secs(60);

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

/// Bevy's render error handler, for a plan: exit 3 with what the window was.
fn plan_render_error(
    error: &RenderError,
    main_world: &mut World,
    _render_world: &mut World,
) -> RenderErrorPolicy {
    let window = main_world
        .get_resource::<PlanRun>()
        .map_or(String::new(), |run| run.window_mode.clone());
    error!(
        "plan: rendering failed ({:?}), window {window}; the plan stops (exit 3)",
        error.ty
    );
    eprintln!(
        "error: BISTRO_PLAN: rendering failed ({:?}) with the window {window}; exit 3",
        error.ty
    );
    main_world.write_message(AppExit::from_code(3));
    quit_soon(true, 3);
    RenderErrorPolicy::StopRendering
}

/// Refuses what cannot run alongside a plan, and makes its output: the
/// screenshot folder, and the lines' file, emptied (a run is one file).
fn prepare(plan: Plan) -> Result<Plan, String> {
    if std::env::var_os("BISTRO_BENCH_SECONDS").is_some()
        || std::env::var("BISTRO_BENCH_MOTION").is_ok_and(|motion| motion == "tour")
        || std::env::args().any(|arg| arg == "--benchmark")
    {
        return Err("a plan measures its own frames: unset BISTRO_BENCH_SECONDS, BISTRO_BENCH_MOTION=tour and --benchmark".into());
    }
    std::fs::create_dir_all(&plan.screenshots)
        .map_err(|error| format!("cannot make {}: {error}", plan.screenshots.display()))?;
    if let Some(folder) = plan
        .out
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("cannot make {}: {error}", folder.display()))?;
    }
    std::fs::File::create(&plan.out)
        .map_err(|error| format!("cannot write {}: {error}", plan.out.display()))?;
    Ok(plan)
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|value| {
        value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
    })
}

/// Determinism mode is on; `applied` once the scene's switches exist.
#[derive(Resource, Default)]
pub(crate) struct Determinism {
    applied: bool,
}

/// Stops everything that moves by itself, once, as the demo starts.
#[allow(clippy::too_many_arguments)]
fn hold_still(
    mut determinism: ResMut<Determinism>,
    knobs: Option<ResMut<PerfKnobs>>,
    mut day_night: ResMut<DayNight>,
    mut tour: ResMut<Tour>,
    mut clouds: ResMut<Clouds>,
    mut mode: ResMut<CameraMode>,
    mut free_cameras: Query<&mut FreeCameraState, MainView>,
) {
    // `PerfKnobs` is inserted by the scene's setup.
    let Some(mut knobs) = knobs else {
        return;
    };
    let Ok(mut free_camera) = free_cameras.single_mut() else {
        return;
    };
    if determinism.applied {
        return;
    }
    determinism.applied = true;
    // The time of day where it starts (`BISTRO_TIME_HOURS` with
    // `BISTRO_DAY_NIGHT=1`, else the sun's sliders), the clock stopped.
    day_night.running = false;
    tour.time = None;
    tour.playing = false;
    clouds.freeze();
    // Auto exposure follows what the camera saw in the frames before: off,
    // unless `BISTRO_AUTO_EXPOSURE=1` or a plan's `auto_exposure` asks for it.
    if !env_flag("BISTRO_AUTO_EXPOSURE") {
        knobs.auto_exposure = false;
    }
    *mode = CameraMode::Static;
    free_camera.enabled = false;
    free_camera.velocity = Vec3::ZERO;
    info!(
        "determinism: day clock stopped at {:.2}h (cycle {}), tour off, clouds frozen, auto exposure {}, camera static",
        day_night.time_hours,
        if day_night.enabled { "on" } else { "off" },
        if knobs.auto_exposure { "on" } else { "off" }
    );
}

/// The plan being run.
#[derive(Resource)]
pub(crate) struct PlanRun {
    plan: Plan,
    deterministic: bool,
    /// The next action.
    next: usize,
    phase: RunPhase,
    /// Every setting the plan has asked for so far.
    requested: Set,
    captures_done: usize,
    started_unix_ms: u128,
    /// How the window was asked to show, for the lines.
    window_mode: String,
    /// What the window was asked to be, to ask again if it changes.
    window_choice: Option<WindowChoice>,
    /// The mode it was given then.
    window_expected: Option<WindowMode>,
    /// The window was set again before the next capture, and how that went.
    window_note: Option<Value>,
    /// The last settle: what was waited for, and whether it converged.
    settled: Option<Settled>,
    /// How long a screenshot may take to be written.
    screenshot_timeout: Duration,
    /// The camera's exposure as the plan started: where metering starts
    /// from while the day clock is off.
    base_ev100: Option<f32>,
    /// Metered exposures, by camera and hour.
    metered: std::collections::HashMap<MeterKey, f32>,
    /// What the exposure is metered for now.
    metered_key: Option<MeterKey>,
    /// How the last metering went, for the next line.
    metering_note: Option<Value>,
    /// Exposures taken from another run's lines (`exposure_from`).
    exposures_from: std::collections::HashSet<MeterKey>,
    curve: Option<Handle<AutoExposureCompensationCurve>>,
    /// Ends the process if the app has not quit [`QUIT_WAIT`] after the plan
    /// asked it to (off in tests, which share the process).
    watchdog: bool,
}

/// A camera and the hour the plan holds the sky at, if it does.
type MeterKey = (usize, Option<u32>);

impl PlanRun {
    fn new(plan: Plan, deterministic: bool) -> Self {
        Self {
            plan,
            deterministic,
            next: 0,
            phase: RunPhase::Loading {
                since: None,
                window: false,
            },
            requested: Set::default(),
            captures_done: 0,
            started_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_millis()),
            window_mode: String::new(),
            window_choice: None,
            window_expected: None,
            window_note: None,
            settled: None,
            screenshot_timeout: Duration::from_secs(10),
            base_ev100: None,
            metered: Default::default(),
            metered_key: None,
            metering_note: None,
            exposures_from: Default::default(),
            curve: None,
            watchdog: true,
        }
    }
}

enum RunPhase {
    /// Waiting for the monitors (to set the window) and the scene.
    Loading {
        since: Option<Instant>,
        window: bool,
    },
    /// Waiting for the window to have the plan's size.
    Sizing {
        until: Instant,
    },
    Warming {
        until: Instant,
    },
    /// Carry out the next action.
    Next,
    Settling {
        wait: SettleWait,
        /// The reference's samples last logged (a power of two).
        logged: u32,
    },
    Measuring {
        capture: Capture,
        frames: Vec<f32>,
        /// The first frame's time is the one before measuring started.
        started: bool,
    },
    /// The window was not what the plan set up before a capture: it was
    /// asked for again, and the capture waits for it.
    Rewindowing {
        capture: Capture,
        problem: String,
        until: Instant,
        /// Since when the window has been right again.
        fine_since: Option<(Instant, u32)>,
    },
    /// Auto exposure runs on the camera until it settles: see
    /// [`ExposureMode::Metered`].
    Metering {
        key: MeterKey,
        started: Instant,
        frames: u32,
        /// The GPU frame of the last reading taken.
        last_frame: Option<u32>,
        /// Auto exposure's target, one per frame read back: seconds since
        /// metering started, stops. Cleared while the street's cubemap is
        /// not the one for this light.
        targets: Vec<(f32, f32)>,
        /// All the targets read, for the line.
        readings_taken: u32,
        /// Where the adaptation had got to in the last reading, in stops.
        adapted: Option<f32>,
    },
    Saving {
        line: String,
        path: PathBuf,
        saved: Arc<AtomicBool>,

        luma: LumaSlot,
        until: Instant,
    },
    Done,
}

/// What a step changes, through the same resources and components as the
/// keyboard and the menus.
#[derive(SystemParam)]
#[allow(clippy::type_complexity)]
struct Controls<'w, 's> {
    cameras: Query<
        'w,
        's,
        (
            Entity,
            &'static mut RenderFeatures,
            &'static mut Transform,
            &'static mut FreeCameraState,
            Option<&'static Upscaling>,
            &'static Camera,
            &'static mut Exposure,
        ),
        MainView,
    >,
    capabilities: Res<'w, RendererCapabilities>,
    denoisers: Res<'w, SolariDenoiserReasons>,
    lighting_reasons: Res<'w, LightingReasons>,
    upscaler_reasons: Res<'w, UpscalerReasons>,
    /// What does not fit in the GPU's memory (`GpuMemoryGate`), and the memory.
    memory: Option<Res<'w, GpuMemoryGate>>,
    gpu_memory: Option<Res<'w, GpuMemoryBudget>>,
    mode: ResMut<'w, CameraMode>,
    shown_camera: ResMut<'w, ShownCamera>,
    knobs: Option<ResMut<'w, PerfKnobs>>,
    presentation: ResMut<'w, Presentation>,
    day_night: ResMut<'w, DayNight>,
    debug: ResMut<'w, DebugView>,
    settings_ui: Query<'w, 's, &'static mut Visibility, With<SettingsRoot>>,
    commands: Commands<'w, 's>,
    hold: ResMut<'w, ExposureHold>,
    readings: Res<'w, AutoExposureReadings>,
    curves: ResMut<'w, Assets<AutoExposureCompensationCurve>>,
}

/// The window and the monitor it is shown on.
#[derive(SystemParam)]
struct WindowControl<'w, 's> {
    windows: Query<'w, 's, &'static mut Window, With<PrimaryWindow>>,
    monitors: Query<'w, 's, &'static Monitor, With<PrimaryMonitor>>,
    display: ResMut<'w, DisplayState>,
}

/// What a line reports besides the settings.
#[derive(SystemParam)]
struct Readings<'w> {
    time: Res<'w, Time<Real>>,
    phases: Res<'w, FramePhases>,
    readiness: Res<'w, RenderReadiness>,
    loading: Option<Res<'w, LoadingScreen>>,
    diagnostics: Res<'w, DiagnosticsStore>,
    adapter: Option<Res<'w, RenderAdapterInfo>>,
    probe: Option<Res<'w, street_probe::Capture>>,
    clouds: Res<'w, Clouds>,
    reference: Option<Res<'w, ReferenceAccumulation>>,
}

fn run_plan(
    mut run: ResMut<PlanRun>,
    mut controls: Controls,
    mut window: WindowControl,
    readings: Readings,
    mut exit: MessageWriter<AppExit>,
) {
    let now = Instant::now();
    LAST_FRAME_MS.store(unix_ms(), Ordering::Relaxed);
    let phase = std::mem::replace(&mut run.phase, RunPhase::Done);
    let result = step(&mut run, phase, now, &mut controls, &mut window, &readings);
    match result {
        Ok(Some(phase)) => run.phase = phase,
        Ok(None) => {
            info!(
                "plan: done, {} captures in {}",
                run.captures_done,
                run.plan.out.display()
            );
            println!(
                "PLAN done {} captures {}",
                run.captures_done,
                run.plan.out.display()
            );
            run.phase = RunPhase::Done;
            exit.write(AppExit::Success);
            quit_soon(run.watchdog, 0);
        }
        Err(error) => {
            error!("plan: {error}");
            eprintln!("error: BISTRO_PLAN step {}: {error}", run.next + 1);
            run.phase = RunPhase::Done;
            exit.write(AppExit::from_code(3));
            quit_soon(run.watchdog, 3);
        }
    }
}

/// One frame of the plan: the phase to be in next frame, `None` when the
/// plan is done.
fn step(
    run: &mut PlanRun,
    phase: RunPhase,
    now: Instant,
    controls: &mut Controls,
    window: &mut WindowControl,
    readings: &Readings,
) -> Result<Option<RunPhase>, String> {
    Ok(Some(match phase {
        RunPhase::Loading {
            since,
            window: mut window_set,
        } => {
            if since.is_none() {
                start(run, controls);
                run.base_ev100 = camera_ev100(controls);
                // A reference plan holds the demo in Solari's state from the
                // start, its scene staged during the warm-up.
                if run.plan.reference.is_some() {
                    let state = capture_plan::reference_state();
                    apply(&state, false, controls)?;
                    run.requested.merge(&state);
                }
            }
            let since = since.unwrap_or(now);
            if !window_set
                && let Some(choice) = choose_window(
                    run.plan.output,
                    run.plan.fullscreen,
                    window.monitors.iter().next(),
                    now - since > MONITOR_WAIT,
                    run.plan.exclusive,
                )?
            {
                run.window_mode = apply_window(&choice, window);
                run.window_expected = window.windows.single().ok().map(|w| w.mode);
                run.window_choice = Some(choice);
                info!("plan: window {}", run.window_mode);
                window_set = true;
            }
            // The plan never starts on a picture that is still loading, and
            // never waits for it forever: past the readiness timeout
            // (`BISTRO_READY_TIMEOUT`) it stops with what was still pending.
            if let Some(ReadinessOutcome::TimedOut { at, pending }) = readings.readiness.outcome() {
                return Err(format!(
                    "the scene was not ready to render after {:.0} s, still pending: {pending}",
                    at.as_secs_f32()
                ));
            }
            let handed_off = readings.readiness.ready()
                && readings.loading.as_ref().is_none_or(|screen| screen.gone());
            if window_set && handed_off {
                info!("plan: scene ready to render");
                RunPhase::Sizing {
                    until: now + Duration::from_secs(10),
                }
            } else {
                RunPhase::Loading {
                    since: Some(since),
                    window: window_set,
                }
            }
        }
        RunPhase::Sizing { until } => {
            let size = window_size(window);
            match run.plan.output {
                Some(output) if size != Some(output) && now < until => RunPhase::Sizing { until },
                Some(output) if size != Some(output) => {
                    return Err(size_error(run, size, output));
                }
                _ => {
                    info!("plan: warming up for {:.0} s", run.plan.warmup_seconds);
                    RunPhase::Warming {
                        until: now + Duration::from_secs_f32(run.plan.warmup_seconds),
                    }
                }
            }
        }
        RunPhase::Warming { until } if now < until => RunPhase::Warming { until },
        RunPhase::Warming { .. } | RunPhase::Next => {
            if run.plan.reference.is_some()
                && !controls
                    .capabilities
                    .supports_lighting(LightingTechnique::Solari)
            {
                return Err(format!(
                    "the path-traced reference needs Solari, which cannot run here: {}",
                    controls
                        .lighting_reasons
                        .reason(LightingTechnique::Solari)
                        .unwrap_or("not supported")
                ));
            }
            if run.plan.reference.is_some() && readings.reference.is_none() {
                return Err("the path-traced reference is not in this build".into());
            }
            // Sets take effect at once; run on to the next wait.
            loop {
                let Some(action) = run.plan.actions.get(run.next).cloned() else {
                    return Ok(None);
                };
                match action {
                    Action::Set(set) => {
                        apply(&set, run.plan.strict, controls)?;
                        info!("plan: step {}: set {}", run.next + 1, set.to_json());
                        run.requested.merge(&set);
                        run.settled = None;
                        run.next += 1;
                        if let Some(phase) = meter_if_new(run, &set, now, controls)? {
                            break phase;
                        }
                    }
                    Action::Settle(settle) => {
                        break RunPhase::Settling {
                            wait: SettleWait::new(settle, now),
                            logged: 0,
                        };
                    }
                    Action::Capture(capture) => {
                        // The window must still be what the plan set up.
                        if let Some(problem) = window_problem(run, window) {
                            warn!(
                                "plan: before `{}`: {problem}; setting the window again",
                                capture.name
                            );
                            if let Some(choice) = run.window_choice.clone() {
                                apply_window(&choice, window);
                            }
                            break RunPhase::Rewindowing {
                                capture,
                                problem,
                                until: now + REWINDOW_WAIT,
                                fine_since: None,
                            };
                        }
                        break begin_capture(run, capture, readings);
                    }
                }
            }
        }
        RunPhase::Settling {
            mut wait,
            mut logged,
        } => {
            // Current, not only settled: a new exposure can make a cubemap due that is
            // still waiting out its rest, and a capture taken before it lands would
            // differ from run to run (the metering fix, the same cause).
            let reflections = reflections_current(controls, readings);
            let waited = wait.tick(now, &mut controls.commands);
            let settle = wait.settle;
            // A path-traced reference: its average has the samples asked for,
            // or `reference_max_seconds` is up.
            let reference = settle.samples.map(|wanted| {
                let traced = reference_now(readings, now);
                if traced.samples >= 64 && traced.samples.ilog2() > logged {
                    logged = traced.samples.ilog2();
                    info!(
                        "plan: reference at {} samples per pixel in {:.1} s",
                        traced.samples, traced.seconds
                    );
                }
                let cap = run.plan.reference.map_or(0.0, |plan| plan.max_seconds);
                ReferenceSettled {
                    wanted,
                    reached: traced.samples >= wanted,
                    timed_out: waited >= cap,
                    traced,
                }
            });
            let traced = reference
                .as_ref()
                .is_none_or(|reference| reference.reached || reference.timed_out);
            if wait.done(waited, reflections) && traced {
                if let Some(reference) = reference.as_ref().filter(|r| !r.reached) {
                    warn!(
                        "plan: the reference had {} of {} samples per pixel after {:.0} s",
                        reference.traced.samples, reference.wanted, waited
                    );
                }
                if !reflections {
                    warn!(
                        "plan: the street's reflections were still being taken after {:.0} s",
                        settle.max_seconds
                    );
                }
                let settled = wait.finish(waited, reflections, reference);
                if !settled.still {
                    warn!(
                        "plan: the picture was still changing after {:.0} s (last change {:.3} luma levels)",
                        settle.max_seconds,
                        settled
                            .stability
                            .changes
                            .last()
                            .copied()
                            .unwrap_or(f32::NAN)
                    );
                }
                info!("plan: {}", settled.summary());
                run.settled = Some(settled);
                run.next += 1;
                RunPhase::Next
            } else {
                RunPhase::Settling { wait, logged }
            }
        }
        RunPhase::Measuring {
            capture,
            mut frames,
            started,
        } => {
            if started {
                frames.push(readings.time.delta_secs() * 1000.0);
            }
            if (frames.len() as u32) < capture.frames {
                RunPhase::Measuring {
                    capture,
                    frames,
                    started: true,
                }
            } else {
                let cpu_phases = readings.phases.stop_recording();
                let mut line = capture_line(
                    run,
                    &capture,
                    &cpu_phases,
                    &frames,
                    controls,
                    window,
                    readings,
                )?;
                // How the exposure was metered, on the first line after it.
                if let Some(note) = run.metering_note.take() {
                    line = bench::with_field(&line, "metering", note.to_string());
                }
                // The window had to be set again before this capture.
                if let Some(note) = run.window_note.take() {
                    line = bench::with_field(&line, "window_reasserted", note.to_string());
                }
                let path = run.plan.screenshots.join(format!("{}.png", capture.name));
                let path = std::path::absolute(&path).unwrap_or(path);
                let _ = std::fs::remove_file(&path);
                let (saved, luma) = take_screenshot(&mut controls.commands, path.clone());
                RunPhase::Saving {
                    line,
                    path,
                    saved,
                    luma,
                    until: now + run.screenshot_timeout,
                }
            }
        }
        RunPhase::Saving {
            line,
            path,
            saved,
            luma,
            until,
        } => {
            let written = saved.load(Ordering::Acquire) && path.is_file();
            if !written && now < until {
                return Ok(Some(RunPhase::Saving {
                    line,
                    path,
                    saved,
                    luma,
                    until,
                }));
            }
            let mut line = if written {
                bench::with_field(
                    &line,
                    "screenshot",
                    bench::json_str(&path.to_string_lossy()),
                )
            } else {
                warn!(
                    "plan: screenshot {} not saved within {:?}",
                    path.display(),
                    run.screenshot_timeout
                );
                bench::with_field(&line, "screenshot", "null".into())
            };
            let mut blank_error = None;
            if let Some(grid) = luma.lock().unwrap().take() {
                line =
                    bench::with_field(&line, "luma_mean", json!(round3(mean(&grid))).to_string());
                // A black (or flat) picture with everything else in order:
                // seen with MetalFX on an A18 Pro.
                let blank = blank_frame(&grid);
                line = bench::with_field(&line, "blank_frame", blank.to_string());
                if blank {
                    let capture = path.file_stem().unwrap_or_default().to_string_lossy();
                    warn!(
                        "plan: `{capture}` is a blank frame (block luma mean {:.2})",
                        mean(&grid)
                    );
                    if run.plan.strict {
                        blank_error = Some(format!("strict plan: `{capture}` is a blank frame"));
                    }
                }
            }
            println!("CAPTURE {line}");
            append(&run.plan.out, &line)?;
            if let Some(error) = blank_error {
                return Err(error);
            }
            run.captures_done += 1;
            run.next += 1;
            RunPhase::Next
        }
        RunPhase::Metering {
            key,
            started,
            frames,
            mut last_frame,
            mut targets,
            mut readings_taken,
            mut adapted,
        } => {
            let frames = frames + 1;
            let waited = (now - started).as_secs_f32();
            let reading =
                camera_entity(controls).and_then(|camera| controls.readings.reading(camera));
            if let Some(reading) = reading.filter(|reading| Some(reading.frame) != last_frame) {
                last_frame = Some(reading.frame);
                adapted = Some(reading.stops);
                readings_taken += 1;
                // A new cubemap changes the picture: what was read before it
                // does not count.
                if !reflections_current(controls, readings) {
                    targets.clear();
                }
                targets.push((waited, reading.target_stops));
            }
            let window = meter_window(&targets);
            let still = window.is_some_and(|window| {
                window.still(run.plan.metering.stable_threshold)
                    && reflections_current(controls, readings)
            });
            if still || waited >= run.plan.metering.max_seconds {
                let metered = Metered {
                    seconds: waited,
                    frames,
                    readings: readings_taken,
                    targets: &targets,
                    window,
                    adapted,
                    still,
                };
                finish_metering(run, key, &metered, controls)?;
                RunPhase::Next
            } else {
                RunPhase::Metering {
                    key,
                    started,
                    frames,
                    last_frame,
                    targets,
                    readings_taken,
                    adapted,
                }
            }
        }
        RunPhase::Rewindowing {
            capture,
            problem,
            until,
            fine_since,
        } => match (window_problem(run, window), fine_since) {
            // Right again: a second and 30 frames for the new surface's
            // history, then the capture.
            (None, Some((since, frames))) if now - since >= REWINDOW_SETTLE && frames >= 30 => {
                info!("plan: the window is right again before `{}`", capture.name);
                run.window_note = Some(json!({ "was": problem, "fixed": true }));
                begin_capture(run, capture, readings)
            }
            (None, fine_since) => RunPhase::Rewindowing {
                capture,
                problem,
                until,
                fine_since: Some(
                    fine_since.map_or((now, 0), |(since, frames)| (since, frames + 1)),
                ),
            },
            (Some(now_problem), _) if now >= until => {
                if run.plan.strict {
                    return Err(format!(
                        "before `{}`: {now_problem}, after setting the window again for {:.0} s",
                        capture.name,
                        REWINDOW_WAIT.as_secs_f32()
                    ));
                }
                warn!(
                    "plan: before `{}`: {now_problem}; captured anyway (marked output_mismatch)",
                    capture.name
                );
                run.window_note =
                    Some(json!({ "was": problem, "fixed": false, "still": now_problem }));
                begin_capture(run, capture, readings)
            }
            (Some(_), _) => RunPhase::Rewindowing {
                capture,
                problem,
                until,
                fine_since: None,
            },
        },
        RunPhase::Done => RunPhase::Done,
    }))
}

/// As the plan starts: no UI in the screenshots, frames presented without
/// vsync and without a limit unless asked for (as a benchmark presents).
fn start(run: &PlanRun, controls: &mut Controls) {
    if run.plan.hide_ui {
        // F1 and H.
        controls.debug.stats = false;
        for mut visibility in &mut controls.settings_ui {
            *visibility = Visibility::Hidden;
        }
    }
    if std::env::var_os("BISTRO_PRESENT").is_none() {
        // The VSync row.
        controls.presentation.vsync = false;
    }
    // The FPS limit row.
    controls.presentation.fps_limit = None;
}

/// The exposure the camera has as the plan starts.
fn camera_ev100(controls: &Controls) -> Option<f32> {
    controls
        .cameras
        .single()
        .ok()
        .map(|(.., exposure)| exposure.ev100)
}

/// The plan's camera.
fn camera_entity(controls: &Controls) -> Option<Entity> {
    controls.cameras.single().ok().map(|(camera, ..)| camera)
}

/// Freezes the camera's exposure at `ev100`: auto exposure off, the day
/// clock no longer moving it.
fn freeze_exposure(controls: &mut Controls, ev100: f32) {
    controls.hold.0 = Some(ev100);
    if let Ok((.., mut exposure)) = controls.cameras.single_mut() {
        exposure.ev100 = ev100;
    }
}

/// `exposure_from`: the exposures another run metered, by camera and hour,
/// from its lines, so this run's captures there are at exactly the same
/// EV100 (a path-traced reference and the Solari run it is the reference
/// for). Cameras the lines do not have are metered as usual.
fn take_exposures(run: &mut PlanRun) -> Result<(), String> {
    let Some(from) = run.plan.exposure_from.clone() else {
        return Ok(());
    };
    let text = std::fs::read_to_string(&from)
        .map_err(|error| format!("exposure_from: cannot read {}: {error}", from.display()))?;
    let exposures = metered_exposures(&text)
        .map_err(|error| format!("exposure_from {}: {error}", from.display()))?;
    if exposures.is_empty() {
        return Err(format!(
            "exposure_from {}: no line has a metered exposure",
            from.display()
        ));
    }
    for (key, ev100) in exposures {
        info!(
            "plan: camera {}: exposure EV100 {ev100:.3} from {}",
            key.0,
            from.display()
        );
        run.metered.insert(key, ev100);
        run.exposures_from.insert(key);
    }
    Ok(())
}

/// The metered exposures in a run's lines, by camera and hour.
fn metered_exposures(text: &str) -> Result<std::collections::HashMap<MeterKey, f32>, String> {
    let mut exposures = std::collections::HashMap::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line: Value =
            serde_json::from_str(line).map_err(|error| format!("line {}: {error}", number + 1))?;
        let (Some(camera), Some(ev100), "metered") = (
            line["camera"].as_u64(),
            line["exposure_ev100"].as_f64(),
            line["exposure_mode"].as_str().unwrap_or(""),
        ) else {
            continue;
        };
        let hour = line["requested"]["time_hours"]
            .as_f64()
            .map(|hours| (hours as f32).to_bits());
        let key = (camera as usize, hour);
        let ev100 = ev100 as f32;
        match exposures.insert(key, ev100) {
            Some(other) if other != ev100 => {
                return Err(format!(
                    "line {}: camera {camera} has two metered exposures, {other} and {ev100}",
                    number + 1
                ));
            }
            _ => {}
        }
    }
    Ok(exposures)
}

/// With `exposure = "metered"`, after a `set` that moved the camera (or the
/// hour) somewhere not metered yet: starts metering it, or takes the
/// exposure metered there before.
fn meter_if_new(
    run: &mut PlanRun,
    set: &Set,
    now: Instant,
    controls: &mut Controls,
) -> Result<Option<RunPhase>, String> {
    if run.plan.exposure != ExposureMode::Metered
        || (set.camera.is_none() && set.time_hours.is_none())
    {
        return Ok(None);
    }
    let Some(camera) = run.requested.camera else {
        return Ok(None);
    };
    let key = (camera, run.requested.time_hours.map(f32::to_bits));
    if run.metered_key == Some(key) {
        return Ok(None);
    }
    if let Some(&ev100) = run.metered.get(&key) {
        freeze_exposure(controls, ev100);
        run.metered_key = Some(key);
        let mut note = json!({ "camera": camera, "ev100": round3(ev100), "cached": true });
        if run.exposures_from.contains(&key)
            && let Some(from) = &run.plan.exposure_from
        {
            note["from_run"] = from.to_string_lossy().into_owned().into();
        }
        run.metering_note = Some(note);
        info!("plan: camera {camera}: exposure EV100 {ev100:.3}, metered before");
        return Ok(None);
    }
    let entity = camera_entity(controls).ok_or("there is no camera to meter")?;
    // The state metered in.
    let reference = run.plan.metering.set.clone();
    apply(&reference, false, controls)?;
    // From the same exposure every time: the day clock's (it writes it while
    // nothing is held), or the camera's as the plan started.
    controls.hold.0 = None;
    if !controls.day_night.enabled
        && let Some(base) = run.base_ev100
        && let Ok((.., mut exposure)) = controls.cameras.single_mut()
    {
        exposure.ev100 = base;
    }
    let curve = run
        .curve
        .get_or_insert_with(|| crate::auto_exposure_curve(&mut controls.curves))
        .clone();
    controls.readings.forget(entity);
    controls.commands.entity(entity).insert((
        crate::metering_auto_exposure(curve, run.plan.metering.speed),
        MeteringExposure,
    ));
    info!(
        "plan: camera {camera}: metering the exposure in {}",
        reference.to_json()
    );
    Ok(Some(RunPhase::Metering {
        key,
        started: now,
        frames: 0,
        last_frame: None,
        targets: Vec::new(),
        readings_taken: 0,
        adapted: None,
    }))
}

/// Auto exposure has settled (or `max_seconds` is up): its result goes into
/// the camera's exposure, auto exposure goes off, and the camera is put back
/// in the state the plan asked for.
fn finish_metering(
    run: &mut PlanRun,
    key: MeterKey,
    metered: &Metered,
    controls: &mut Controls,
) -> Result<(), String> {
    let seconds = metered.seconds;
    // The target over the window; after `max_seconds` without one that
    // held still, over the newest window there is (or what was read).
    let Some(stops) = metered.stops() else {
        return Err(format!(
            "camera {}: auto exposure gave no reading in {:.0} s",
            key.0, seconds
        ));
    };
    let entity = camera_entity(controls).ok_or("there is no camera to meter")?;
    let from = camera_ev100(controls).unwrap_or_default();
    // Auto exposure adds `stops` to the picture's exposure: the same picture
    // with a camera exposure that many stops lower.
    let ev100 = from - stops;
    controls
        .commands
        .entity(entity)
        .remove::<(AutoExposure, MeteringExposure)>();
    freeze_exposure(controls, ev100);
    run.metered.insert(key, ev100);
    run.metered_key = Some(key);
    let last: Vec<f64> = metered
        .targets
        .iter()
        .rev()
        .take(5)
        .rev()
        .map(|&(_, target)| round3(target))
        .collect();
    if !metered.still {
        warn!(
            "plan: camera {}: auto exposure's target still moving after {seconds:.1} s (drift {:?} stops, last targets {last:?})",
            key.0,
            metered.window.map(|window| window.drift),
        );
    }
    info!(
        "plan: camera {}: metered EV100 {ev100:.3} ({from:.3} {:+.3} stops, target over {} readings) in {seconds:.2} s",
        key.0,
        -stops,
        metered.window.map_or(0, |window| window.readings),
    );
    run.metering_note = Some(json!({
        "camera": key.0,
        "ev100": round3(ev100),
        "from_ev100": round3(from),
        "auto_exposure_stops": round3(stops),
        "target_stops": round3(stops),
        "target_drift": metered.window.map(|window| round4(window.drift)),
        "window_readings": metered.window.map(|window| window.readings),
        "window_seconds": metered.window.map(|window| round3(window.seconds)),
        "adapted_stops": metered.adapted.map(round3),
        "seconds": round3(seconds),
        "frames": metered.frames,
        "samples": metered.readings,
        "last_samples": last,
        "converged": metered.still,
        "cached": false,
    }));
    // Back to what the plan asked for, from a cut.
    let requested = run.requested.clone();
    apply(&requested, run.plan.strict, controls)
}

/// Carries out a `set`. A setting this machine cannot run is set all the
/// same (the line says what runs instead, and why), unless the plan is
/// strict.
fn apply(set: &Set, strict: bool, controls: &mut Controls) -> Result<(), String> {
    let Ok((camera, mut features, mut transform, mut free_camera, ..)) =
        controls.cameras.single_mut()
    else {
        return Err("there is no camera to set".into());
    };
    let mut unavailable = Vec::new();
    if let Some(index) = set.camera
        && !go_to_camera(
            index,
            camera,
            &mut transform,
            &mut free_camera,
            &mut controls.mode,
            &mut controls.shown_camera,
            &mut controls.commands,
        )
    {
        return Err(format!(
            "camera {index} is not in this scene (5 and 6 are inside the bistro, which BISTRO_NO_INTERIOR leaves out)"
        ));
    }

    let can_run = CanRun {
        capabilities: &controls.capabilities,
        upscaler_reasons: &controls.upscaler_reasons,
        lighting_reasons: &controls.lighting_reasons,
        denoisers: &controls.denoisers,
        memory: controls.memory.as_deref(),
    };
    let (wanted, more) = wanted_features(set, &features, &can_run);
    unavailable.extend(more);
    if strict && !unavailable.is_empty() {
        return Err(format!("strict plan: {}", unavailable.join("; ")));
    }
    for reason in &unavailable {
        warn!("plan: {reason}; set anyway, the line records what runs");
    }
    features.set_if_neq(wanted);

    if let Some(present) = &set.present
        && !controls.presentation.set_present(present)
    {
        return Err(format!("unknown present mode `{present}`"));
    }
    if let Some(on) = set.auto_exposure {
        let Some(knobs) = controls.knobs.as_mut() else {
            return Err("the scene's switches are not there yet".into());
        };
        knobs.auto_exposure = on;
    }
    if let Some(hours) = set.time_hours {
        controls.day_night.hold_at(hours);
    }
    Ok(())
}

/// What says whether a setting can run here: the capability resources and
/// the GPU memory gate.
pub(crate) struct CanRun<'a> {
    pub capabilities: &'a RendererCapabilities,
    pub upscaler_reasons: &'a UpscalerReasons,
    pub lighting_reasons: &'a LightingReasons,
    pub denoisers: &'a SolariDenoiserReasons,
    pub memory: Option<&'a GpuMemoryGate>,
}

/// The camera's features with the rendering settings of `set` (AO,
/// upscaler, quality, lighting, denoiser, ReSTIR), as the keyboard and the
/// menus write them, and why each that cannot run here does not. A plan
/// (and the dev API) sets them all the same: what runs instead is what the
/// line (the state) records.
pub(crate) fn wanted_features(
    set: &Set,
    features: &RenderFeatures,
    can_run: &CanRun,
) -> (RenderFeatures, Vec<String>) {
    let capabilities = can_run.capabilities;
    let mut unavailable = Vec::new();
    let mut wanted = features.clone();
    if let Some(ao) = set.ao {
        if !capabilities.supports_ao(ao) {
            unavailable.push(format!("AO {} cannot run here", ao.label()));
        }
        wanted.ao = ao;
    }
    if let Some(upscaler) = set.upscaler {
        if !capabilities.supports_upscaler(upscaler) {
            unavailable.push(format!(
                "upscaler {}: {}",
                upscaler.label(),
                can_run
                    .upscaler_reasons
                    .reason(upscaler)
                    .unwrap_or("not built in or not supported here")
            ));
        }
        wanted.upscaler = upscaler;
    }
    if let Some(quality) = set.quality {
        // One that renders more pixels than fit in GPU memory is held at the
        // quality that runs; the line records that one.
        if let Some(reason) = can_run
            .memory
            .and_then(|memory| memory.quality_reason(quality))
        {
            unavailable.push(format!("quality {}: {reason}", quality.label()));
        }
        wanted.upscaler_quality = quality;
    }
    if let Some(lighting) = set.lighting {
        if !capabilities.supports_lighting(lighting) {
            unavailable.push(format!(
                "lighting {}: {}",
                lighting.label(),
                can_run
                    .lighting_reasons
                    .reason(lighting)
                    .unwrap_or("not supported here")
            ));
        }
        wanted.lighting = lighting;
    }
    if let Some(denoiser) = set.solari_denoiser {
        if let Some(reason) = can_run.denoisers.reason(denoiser) {
            unavailable.push(format!("denoiser {}: {reason}", denoiser.label()));
        }
        // The Denoiser row: ReSTIR follows, unless the plan sets it too.
        select_denoiser(&mut wanted, denoiser);
    }
    if let Some(restir) = set.solari_restir {
        wanted.solari_restir = restir;
    }
    (wanted, unavailable)
}

/// The street's reflection cubemap is finished (or there is none to wait for,
/// or Solari traces its reflections), and no new cubemap is due either: the light
/// (or the exposure) is the one the cubemap was taken under. Metering puts
/// the camera back to the exposure it starts from, and the street probe takes
/// a new cubemap for that only once [`street_probe`]'s rest is over: until it
/// is in, the picture is not the one to meter.
fn reflections_current(controls: &Controls, readings: &Readings) -> bool {
    let features = controls
        .cameras
        .single()
        .ok()
        .map(|(_, features, ..)| features);
    reflections_are_current(features, &controls.capabilities, readings.probe.as_deref())
}

/// [`reflections_current`] for a camera with `features`.
pub(crate) fn reflections_are_current(
    features: Option<&RenderFeatures>,
    capabilities: &RendererCapabilities,
    probe: Option<&street_probe::Capture>,
) -> bool {
    // Lit by Solari (which this machine can run): it traces its reflections.
    let solari_lit = features.is_some_and(|features| {
        features.lighting == LightingTechnique::Solari
            && capabilities.supports_lighting(LightingTechnique::Solari)
    });
    // The street's cubemap is the Bistro's: no other scene waits for it.
    let no_probe_here = !crate::scenes::current().is_bistro();
    solari_lit || no_probe_here || probe.is_none_or(|probe| probe.current())
}

fn window_size(window: &WindowControl) -> Option<[u32; 2]> {
    window.windows.single().ok().map(|window| {
        [
            window.resolution.physical_width(),
            window.resolution.physical_height(),
        ]
    })
}

/// The line of a capture: `bench.rs`'s, and what the plan asked for.
#[allow(clippy::too_many_arguments)]
fn capture_line(
    run: &PlanRun,
    capture: &Capture,
    cpu_phases: &str,
    frames: &[f32],
    controls: &Controls,
    window: &WindowControl,
    readings: &Readings,
) -> Result<String, String> {
    let view = controls
        .cameras
        .single()
        .ok()
        .map(|(_, features, _, _, upscaling, camera, _)| (features, upscaling, camera));
    let features = view.map(|(features, ..)| features);
    if run.plan.strict
        && let Some(features) = features
        && let Some(error) = controls.upscaler_reasons.failure(features.upscaler)
    {
        return Err(format!(
            "strict plan: upscaler {} failed: {error}",
            features.upscaler.label()
        ));
    }
    let can_run = CanRun {
        capabilities: &controls.capabilities,
        upscaler_reasons: &controls.upscaler_reasons,
        lighting_reasons: &controls.lighting_reasons,
        denoisers: &controls.denoisers,
        memory: controls.memory.as_deref(),
    };
    let mut line = running_line(
        &capture.name,
        cpu_phases,
        frames,
        &readings.diagnostics,
        readings.adapter.as_deref(),
        view,
        &can_run,
        controls.gpu_memory.as_deref(),
        window.windows.single().ok(),
    );

    let mut extra: Vec<(&str, Value)> = vec![
        ("step", capture.name.clone().into()),
        ("step_index", (run.next + 1).into()),
        ("capture_index", (run.captures_done + 1).into()),
        ("plan", run.plan.path.to_string_lossy().into_owned().into()),
        ("run_started_unix_ms", (run.started_unix_ms as u64).into()),
        ("requested", run.requested.to_json()),
        ("deterministic", run.deterministic.into()),
        (
            "output_requested",
            run.plan.output.map_or(Value::Null, |[w, h]| json!([w, h])),
        ),
        // What the window is as this line is written, and what the plan asked.
        ("window_mode", window_now(window).into()),
        ("window_mode_requested", run.window_mode.clone().into()),
    ];
    if let Some(index) = run.requested.camera {
        extra.push(("camera", index.into()));
        extra.push((
            "camera_name",
            CAMERA_NAMES.get(index).copied().unwrap_or("").into(),
        ));
    }
    if let Some(settled) = &run.settled {
        extra.push(("settled", settled.to_json()));
        extra.push(("converged", settled.converged().into()));
    }
    if let Some(knobs) = controls.knobs.as_deref() {
        extra.push(("auto_exposure", knobs.auto_exposure.into()));
    }
    extra.push(("time_hours", controls.day_night.time_hours.into()));
    extra.push(("day_cycle", controls.day_night.enabled.into()));
    extra.push(("clouds_frozen", readings.clouds.frozen().into()));
    if let Some(ev100) = camera_ev100(controls) {
        extra.push(("exposure_ev100", round3(ev100).into()));
    }
    let mode = if controls.hold.0.is_some() {
        "metered"
    } else if controls
        .knobs
        .as_deref()
        .is_some_and(|knobs| knobs.auto_exposure)
    {
        "auto"
    } else {
        "fixed"
    };
    extra.push(("exposure_mode", mode.into()));
    extra.push(("exposure_plan", run.plan.exposure.name().into()));
    // The path tracer's average as the screenshot is asked for (the frame it
    // reads back has a sample or two more).
    if run.plan.reference.is_some() {
        let traced = reference_now(readings, Instant::now());
        extra.push(("reference", "pathtraced".into()));
        extra.push(("reference_samples", traced.samples.into()));
        extra.push(("reference_seconds", round3(traced.seconds).into()));
        extra.push(("reference_resets", traced.resets.into()));
        if let Some(settled) = run.settled.as_ref().and_then(|settled| settled.reference) {
            extra.push(("reference_samples_wanted", settled.wanted.into()));
            extra.push(("reference_converged", settled.reached.into()));
        }
    }
    if let Some(output) = run.plan.output {
        let size = window_size(window);
        extra.push(("output_mismatch", (size != Some(output)).into()));
    }
    for (key, value) in extra {
        line = bench::with_field(&line, key, value.to_string());
    }
    Ok(line)
}

/// What a camera runs, as a capture line and the dev API's state
/// (`dev_api.rs`) report it: `bench.rs`'s line for `label` over the measured
/// `frames`, what lights and denoises the picture, its AO, and the GPU memory
/// and what does not fit in it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn running_line(
    label: &str,
    cpu_phases: &str,
    frames: &[f32],
    diagnostics: &DiagnosticsStore,
    adapter: Option<&RenderAdapterInfo>,
    view: Option<(&RenderFeatures, Option<&Upscaling>, &Camera)>,
    can_run: &CanRun,
    gpu_memory: Option<&GpuMemoryBudget>,
    window: Option<&Window>,
) -> String {
    let features = view.map(|(features, ..)| features);
    let line = bench::report(
        label,
        cpu_phases,
        frames,
        diagnostics,
        adapter,
        view,
        can_run.upscaler_reasons,
        window,
    );
    let mut line =
        bench::with_lighting_running(&line, features, can_run.lighting_reasons, can_run.denoisers);
    let mut extra: Vec<(&str, Value)> = Vec::new();
    if let Some(features) = features {
        let solari = features.lighting == LightingTechnique::Solari
            && can_run.lighting_reasons.solari.is_none();
        if solari {
            extra.push((
                "ao_running",
                "none (Solari traces its own occlusion)".into(),
            ));
        } else if !can_run.capabilities.supports_ao(features.ao) {
            extra.push(("ao_unavailable", "cannot run here".into()));
        } else {
            extra.push(("ao_running", capture_plan::ao_name(features.ao).into()));
        }
    }
    // The GPU memory as the line is written, and what does not fit in it.
    if let Some(budget) = gpu_memory {
        extra.push((
            "gpu_memory_mib",
            json!({
                "used": budget.used >> 20,
                "budget": budget.budget >> 20,
                "available": budget.available >> 20,
                "source": budget.source,
            }),
        ));
    }
    if let Some(memory) = can_run.memory
        && !memory.refusals().is_empty()
    {
        let refused: serde_json::Map<String, Value> = memory
            .refusals()
            .iter()
            .map(|refusal| (refusal.change.label(), refusal.reason.clone().into()))
            .collect();
        extra.push(("gpu_memory_refused", Value::Object(refused)));
    }
    for (key, value) in extra {
        line = bench::with_field(&line, key, value.to_string());
    }
    line
}

/// Metering reads auto exposure's target, not its exposure: the exposure
/// only moves towards the target (at `metering.speed`, exponentially near
/// it), so where it is when sampling stops depends on the frame rate and on
/// when the sampling started. The target is computed from each frame's
/// picture alone. It is averaged over the newest window of readings: at
/// least [`METER_SPAN`] seconds and [`METER_READINGS`] readings.
const METER_SPAN: f32 = 1.0;
const METER_READINGS: usize = 8;

/// Auto exposure's target over the newest window of readings.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MeterWindow {
    /// The mean target, in stops: what metering freezes.
    mean: f32,
    /// The mean of the window's newer half less that of its older half: how
    /// far the target moved across the window.
    drift: f32,
    readings: usize,
    /// From the window's first reading to its last.
    seconds: f32,
}

impl MeterWindow {
    /// The target holds still: it moved less than `threshold` stops across
    /// the window. Noise (TAA jitter, CORTAO's rotation, a mean that sits on
    /// a step of the compensation curve's 256-entry table) averages out in
    /// the halves; a picture still settling, or one that changed in the
    /// window, does not.
    fn still(&self, threshold: f32) -> bool {
        self.drift.abs() < threshold
    }
}

/// The window of `targets` (seconds since metering started, stops) that ends
/// at the newest one: back to the first reading at least [`METER_SPAN`]
/// before it, and at least [`METER_READINGS`] readings. `None` while there
/// are not that many.
fn meter_window(targets: &[(f32, f32)]) -> Option<MeterWindow> {
    let &(newest, _) = targets.last()?;
    if targets.len() < METER_READINGS {
        return None;
    }
    let start = targets
        .iter()
        .rposition(|&(seconds, _)| newest - seconds >= METER_SPAN)?
        .min(targets.len() - METER_READINGS);
    let window = &targets[start..];
    let mean = |part: &[(f32, f32)]| {
        part.iter().map(|&(_, stops)| f64::from(stops)).sum::<f64>() / part.len() as f64
    };
    let (older, newer) = window.split_at(window.len() / 2);
    Some(MeterWindow {
        mean: mean(window) as f32,
        drift: (mean(newer) - mean(older)) as f32,
        readings: window.len(),
        seconds: newest - window[0].0,
    })
}

/// How a metering went: what [`finish_metering`] freezes, and the line.
struct Metered<'a> {
    seconds: f32,
    frames: u32,
    /// Frames read back.
    readings: u32,
    /// The targets that count (since the street's cubemap was last current).
    targets: &'a [(f32, f32)],
    window: Option<MeterWindow>,
    /// Where the exposure had got to in the last reading.
    adapted: Option<f32>,
    still: bool,
}

impl Metered<'_> {
    /// The stops metered: the window's mean target, or the last target
    /// read if there was no window by `max_seconds`.
    fn stops(&self) -> Option<f32> {
        self.window
            .map(|window| window.mean)
            .or_else(|| self.targets.last().map(|&(_, stops)| stops))
    }
}

/// Where a frame read back from the GPU leaves its block luma.
pub(crate) type LumaSlot = Arc<Mutex<Option<Vec<f32>>>>;

/// How often a settle that waits for a still picture samples it.
const SAMPLE_EVERY: Duration = Duration::from_millis(250);
/// Changes under the threshold in a row that make the picture still: a
/// second of samples.
const STILL_SAMPLES: u32 = 4;
/// The picture is averaged into this many blocks across and down: noise
/// (TAA jitter, CORTAO's rotation) averages out in a block, a change of
/// light does not.
const GRID: (usize, usize) = (32, 18);

/// The picture sampled while settling, to tell when it has stopped
/// changing: a screenshot every [`SAMPLE_EVERY`], reduced to block luma.
#[derive(Default)]
pub(crate) struct Stability {
    /// A sample asked for and not yet read back.
    pending: Option<LumaSlot>,
    last: Option<Vec<f32>>,
    next_sample: Option<Instant>,
    /// Changes under the threshold in a row.
    calm: u32,
    /// The mean block change from each sample to the next, in luma levels.
    changes: Vec<f32>,
    first_mean: Option<f32>,
    last_mean: Option<f32>,
}

impl Stability {
    /// Reads a sample that has arrived, and asks for the next when it is due.
    fn poll(&mut self, now: Instant, threshold: f32, commands: &mut Commands) {
        let arrived = self
            .pending
            .as_ref()
            .and_then(|pending| pending.lock().unwrap().take());
        if let Some(grid) = arrived {
            self.pending = None;
            self.accept(grid, threshold);
        }
        if self.pending.is_none() && self.next_sample.is_none_or(|due| now >= due) {
            self.pending = Some(sample_luma(commands));
            self.next_sample = Some(now + SAMPLE_EVERY);
        }
    }

    fn accept(&mut self, grid: Vec<f32>, threshold: f32) {
        let mean = mean(&grid);
        self.first_mean.get_or_insert(mean);
        self.last_mean = Some(mean);
        if let Some(last) = &self.last {
            let change = grid_change(last, &grid);
            self.changes.push(change);
            if change < threshold {
                self.calm += 1;
            } else {
                self.calm = 0;
            }
        }
        self.last = Some(grid);
    }

    fn still(&self) -> bool {
        self.calm >= STILL_SAMPLES
    }
}

/// A settle under way: a plan's `settle` step, and the dev API's
/// `bistro.settle` (`dev_api.rs`).
pub(crate) struct SettleWait {
    pub settle: Settle,
    frames: u32,
    started: Instant,
    stability: Stability,
}

impl SettleWait {
    pub(crate) fn new(settle: Settle, now: Instant) -> Self {
        Self {
            settle,
            frames: 0,
            started: now,
            stability: Stability::default(),
        }
    }

    /// Counts a frame and, for a settle that waits for a still picture,
    /// samples it; the seconds waited so far.
    pub(crate) fn tick(&mut self, now: Instant, commands: &mut Commands) -> f32 {
        self.frames += 1;
        if self.settle.until_stable {
            self.stability
                .poll(now, self.settle.stable_threshold, commands);
        }
        (now - self.started).as_secs_f32()
    }

    /// The picture stopped changing, or the settle does not watch it.
    fn still(&self) -> bool {
        !self.settle.until_stable || self.stability.still()
    }

    /// The frames and seconds are in, and the street's reflections are
    /// current (`reflections`) and the picture still, or `max_seconds` is up.
    pub(crate) fn done(&self, waited: f32, reflections: bool) -> bool {
        let enough = self.frames >= self.settle.frames && waited >= self.settle.seconds;
        let timed_out = waited >= self.settle.max_seconds;
        enough && ((reflections && self.still()) || timed_out)
    }

    /// What was waited for, once [`Self::done`].
    pub(crate) fn finish(
        self,
        waited: f32,
        reflections: bool,
        reference: Option<ReferenceSettled>,
    ) -> Settled {
        Settled {
            frames: self.frames,
            seconds: waited,
            reflections,
            until_stable: self.settle.until_stable,
            still: self.still(),
            stability: self.stability,
            reference,
        }
    }
}

/// What the last settle waited for.
pub(crate) struct Settled {
    frames: u32,
    seconds: f32,
    reflections: bool,
    until_stable: bool,
    /// The picture stopped changing (or was not watched).
    still: bool,
    stability: Stability,
    /// The path-traced reference's average, in a reference plan.
    reference: Option<ReferenceSettled>,
}

/// The path-traced reference's average now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TracedNow {
    /// Samples per pixel in it.
    samples: u32,
    /// Seconds since it started (the last camera cut or other change).
    seconds: f32,
    /// Averages started so far in the run.
    resets: u32,
}

fn reference_now(readings: &Readings, now: Instant) -> TracedNow {
    readings
        .reference
        .as_deref()
        .map_or(TracedNow::default(), |reference| TracedNow {
            samples: reference.samples(),
            seconds: reference.seconds(now),
            resets: reference.resets,
        })
}

/// What a reference settle waited for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReferenceSettled {
    /// Samples per pixel asked for.
    wanted: u32,
    reached: bool,
    /// `reference_max_seconds` was up.
    timed_out: bool,
    traced: TracedNow,
}

impl Settled {
    /// Everything waited for came: no `max_seconds` cut it short.
    pub(crate) fn converged(&self) -> bool {
        self.reflections && self.still && self.reference.is_none_or(|r| r.reached)
    }

    /// "settled in 60 frames, 1.02 s, 5 samples, changes [...]", for the log.
    pub(crate) fn summary(&self) -> String {
        let mut line = format!("settled in {} frames, {:.2} s", self.frames, self.seconds);
        if self.until_stable {
            line.push_str(&format!(
                ", {} samples, changes {:?}",
                self.stability.changes.len() + 1,
                self.stability.changes
            ));
        }
        line
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut settled = json!({
            "frames": self.frames,
            "seconds": round3(self.seconds),
            "reflections": self.reflections,
            "converged": self.converged(),
        });
        if self.until_stable {
            let stability = &self.stability;
            settled["until_stable"] = json!({
                "still": self.still,
                "samples": stability.changes.len() + usize::from(stability.last.is_some()),
                // The last few changes, newest last, in luma levels.
                "changes": stability.changes.iter().rev().take(12).rev()
                    .map(|change| round3(*change)).collect::<Vec<_>>(),
                "luma_first": stability.first_mean.map(round3),
                "luma_last": stability.last_mean.map(round3),
            });
        }
        if let Some(reference) = &self.reference {
            settled["reference"] = json!({
                "samples_wanted": reference.wanted,
                "samples": reference.traced.samples,
                "seconds": round3(reference.traced.seconds),
                "reached": reference.reached,
                "timed_out": reference.timed_out,
            });
        }
        settled
    }
}

pub(crate) fn round3(value: f32) -> f64 {
    (f64::from(value) * 1000.0).round() / 1000.0
}

fn round4(value: f32) -> f64 {
    (f64::from(value) * 10000.0).round() / 10000.0
}

pub(crate) fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / values.len().max(1) as f32
}

/// Mean luma (Rec. 601 weights, 8-bit levels) of each of [`GRID`] blocks of
/// an RGB8 picture.
pub(crate) fn luma_grid(rgb: &[u8], width: usize, height: usize) -> Vec<f32> {
    let (across, down) = GRID;
    let mut sums = vec![0.0f64; across * down];
    let mut counts = vec![0u32; across * down];
    for y in 0..height {
        let block_y = y * down / height.max(1);
        for x in 0..width {
            let block = block_y * across + x * across / width.max(1);
            let p = &rgb[(y * width + x) * 3..][..3];
            sums[block] +=
                0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
            counts[block] += 1;
        }
    }
    sums.iter()
        .zip(&counts)
        .map(|(sum, count)| (*sum / f64::from((*count).max(1))) as f32)
        .collect()
}

/// A picture with nothing in it: black (mean block luma under 1 of 255), or
/// one flat colour (its blocks within half a level of each other).
pub(crate) fn blank_frame(grid: &[f32]) -> bool {
    let (low, high) = grid
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| {
            (low.min(*v), high.max(*v))
        });
    grid.is_empty() || mean(grid) < 1.0 || high - low < 0.5
}

/// The mean absolute difference of two block grids, in luma levels.
pub(crate) fn grid_change(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return f32::INFINITY;
    }
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len().max(1) as f32
}

/// The block luma of a frame read back from the GPU.
fn grid_of(captured: &ScreenshotCaptured) -> Option<Vec<f32>> {
    let picture = captured.image.clone().try_into_dynamic().ok()?.to_rgb8();
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    Some(luma_grid(picture.as_raw(), width, height))
}

/// Reads the primary window's next frame back and reduces it to block luma.
fn sample_luma(commands: &mut Commands) -> LumaSlot {
    let grid = Arc::new(Mutex::new(None));
    let slot = grid.clone();
    commands.spawn(crate::offscreen::screenshot()).observe(
        move |captured: On<ScreenshotCaptured>| {
            // An empty grid compares as a change: a failed read never
            // counts as still.
            *slot.lock().unwrap() = Some(grid_of(&captured).unwrap_or_default());
        },
    );
    grid
}

/// The capture's screenshot, as F12 and the bench save it (Bevy's
/// `save_to_disk`), and its block luma; the flag is set once it is written.
pub(crate) fn take_screenshot(
    commands: &mut Commands,
    path: PathBuf,
) -> (Arc<AtomicBool>, LumaSlot) {
    let saved = Arc::new(AtomicBool::new(false));
    let grid = Arc::new(Mutex::new(None));
    let (flag, slot) = (saved.clone(), grid.clone());
    let mut save = save_to_disk(path);
    commands.spawn(crate::offscreen::screenshot()).observe(
        move |captured: On<ScreenshotCaptured>| {
            *slot.lock().unwrap() = grid_of(&captured);
            save(captured);
            flag.store(true, Ordering::Release);
        },
    );
    (saved, grid)
}

/// Adds a line to the plan's output; a plan that cannot write fails.
fn append(out: &Path, line: &str) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out)
        .and_then(|mut file| writeln!(file, "{line}"))
        .map_err(|error| format!("cannot write {}: {error}", out.display()))
}

/// How long the app may take to quit once the plan has ended.
const QUIT_WAIT: Duration = Duration::from_secs(10);

/// The plan asked the app to quit with `code`: if it has not after
/// [`QUIT_WAIT`] (seen on macOS after a failed fullscreen request), the
/// process ends anyway, so that a script never waits on a plan that is over.
fn quit_soon(watchdog: bool, code: i32) {
    if !watchdog {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(QUIT_WAIT);
        eprintln!("plan: the app did not quit {QUIT_WAIT:?} after the plan ended; exiting {code}");
        std::process::exit(code);
    });
}

/// How long to wait for a monitor before taking the window as it comes
/// (Wayland reports none).
const MONITOR_WAIT: Duration = Duration::from_secs(3);
/// How long a capture waits for a window set again.
const REWINDOW_WAIT: Duration = Duration::from_secs(10);
/// How long the window must be right again before the capture.
const REWINDOW_SETTLE: Duration = Duration::from_secs(1);

/// Starts measuring `capture`.
fn begin_capture(run: &PlanRun, capture: Capture, readings: &Readings) -> RunPhase {
    info!(
        "plan: step {}: capture `{}` over {} frames",
        run.next + 1,
        capture.name,
        capture.frames
    );
    readings.phases.start_recording();
    RunPhase::Measuring {
        capture,
        frames: Vec::with_capacity(4096),
        started: false,
    }
}

/// How the window differs from what the plan set up: its size from
/// `output`, or its mode from the one it was given.
fn window_problem(run: &PlanRun, window: &WindowControl) -> Option<String> {
    let Ok(primary) = window.windows.single() else {
        return Some("there is no window".into());
    };
    let size = [
        primary.resolution.physical_width(),
        primary.resolution.physical_height(),
    ];
    if let Some(output) = run.plan.output
        && size != output
    {
        return Some(format!(
            "the window is {}x{}, not the output {}x{}",
            size[0], size[1], output[0], output[1]
        ));
    }
    if let Some(expected) = run.window_expected
        && primary.mode != expected
    {
        return Some(format!(
            "the window is {:?}, not {expected:?}",
            primary.mode
        ));
    }
    None
}

/// The window as it is: its mode as Bevy has it, and its size. (Where winit
/// fell back from exclusive to borderless fullscreen, Bevy still says
/// exclusive; the size is what the screenshots have.)
fn window_now(window: &WindowControl) -> String {
    let Ok(primary) = window.windows.single() else {
        return "no window".into();
    };
    let mode = match primary.mode {
        WindowMode::Windowed => "windowed".to_string(),
        WindowMode::BorderlessFullscreen(_) => "borderless fullscreen".to_string(),
        WindowMode::Fullscreen(_, VideoModeSelection::Specific(mode)) => format!(
            "exclusive fullscreen {}x{} at {:.3} Hz",
            mode.physical_size.x,
            mode.physical_size.y,
            mode.refresh_rate_millihertz as f32 / 1000.0
        ),
        WindowMode::Fullscreen(..) => "exclusive fullscreen".to_string(),
    };
    format!(
        "{mode}, {}x{}",
        primary.resolution.physical_width(),
        primary.resolution.physical_height()
    )
}

/// Why the window did not get the plan's size, and what to do about it.
fn size_error(run: &PlanRun, size: Option<[u32; 2]>, output: [u32; 2]) -> String {
    let mut error = format!(
        "the window is {} after 10 s, not the plan's output {}x{} ({})",
        size.map_or("missing".to_string(), |[w, h]| format!("{w}x{h}")),
        output[0],
        output[1],
        run.window_mode
    );
    match run.window_choice {
        Some(WindowChoice::Windowed(_)) => error.push_str(
            ": a window cannot be larger than the desktop's work area (the screen less its \
             taskbars and panels); use `fullscreen = true` for the screen's size, or a smaller `output`",
        ),
        Some(WindowChoice::BorderlessUnknownMonitor) => error.push_str(
            ": no monitor is known (Wayland), so the window went borderless fullscreen at the \
             monitor's own size; set `output` to that size, or run under X11/Xwayland for other sizes",
        ),
        _ => {}
    }
    error
}

/// How the window is to be shown for the plan's output size.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WindowChoice {
    /// Leave it as it starts.
    AsItIs,
    /// A window of this many physical pixels.
    Windowed([u32; 2]),
    /// Borderless fullscreen on the primary monitor: its own size.
    Borderless,
    /// Borderless fullscreen on the monitor the window is on, when winit
    /// knows none (Wayland): its size is whatever the window gets.
    BorderlessUnknownMonitor,
    /// Exclusive fullscreen: the monitor switches to this video mode.
    Exclusive(VideoMode),
}

/// The window for `output` (none: the monitor's size), fullscreen or not.
/// `Ok(None)` while the primary monitor is not known yet.
///
/// Borderless fullscreen when the monitor already has the size: nothing
/// changes on the display. Otherwise exclusive fullscreen in a video mode of
/// exactly that size, the monitor's own refresh rate if it has one at that
/// size, else the highest: Bevy 0.20 has no other way to show a fullscreen
/// picture of a size the monitor is not.
pub(crate) fn choose_window(
    output: Option<[u32; 2]>,
    fullscreen: bool,
    monitor: Option<&Monitor>,
    monitor_wait_over: bool,
    exclusive: bool,
) -> Result<Option<WindowChoice>, String> {
    if fullscreen && monitor.is_none() {
        // Under Wayland winit knows no monitor: the window goes borderless
        // on whatever monitor it is on, and its size is checked after.
        return Ok(monitor_wait_over.then_some(WindowChoice::BorderlessUnknownMonitor));
    }
    let Some(output) = output else {
        return Ok(Some(if fullscreen {
            WindowChoice::Borderless
        } else {
            WindowChoice::AsItIs
        }));
    };
    if !fullscreen {
        return Ok(Some(WindowChoice::Windowed(output)));
    }
    let Some(monitor) = monitor else {
        return Ok(None);
    };
    let size = UVec2::from_array(output);
    if monitor.physical_size() == size {
        return Ok(Some(WindowChoice::Borderless));
    }
    if !exclusive {
        return Err(format!(
            "the primary monitor ({}) is {}x{}, and output = [{}, {}] would switch its display mode \
             (exclusive fullscreen), which only NVIDIA on Vulkan has been seen to survive (NVIDIA on \
             Direct3D 12: DXGI_ERROR_INVALID_CALL; AMD on Vulkan: the surface is lost). Set output to \
             [{}, {}], or `exclusive = true` to try the mode switch",
            monitor.name.as_deref().unwrap_or("unnamed"),
            monitor.physical_width,
            monitor.physical_height,
            output[0],
            output[1],
            monitor.physical_width,
            monitor.physical_height,
        ));
    }
    let current = monitor.refresh_rate_millihertz;
    monitor
        .video_modes
        .iter()
        .filter(|mode| mode.physical_size == size)
        .max_by_key(|mode| {
            (
                Some(mode.refresh_rate_millihertz) == current,
                mode.refresh_rate_millihertz,
                mode.bit_depth,
            )
        })
        .map(|mode| Some(WindowChoice::Exclusive(*mode)))
        .ok_or_else(|| {
            let mut sizes: Vec<UVec2> = monitor
                .video_modes
                .iter()
                .map(|mode| mode.physical_size)
                .collect();
            sizes.sort_by_key(|size| (size.x, size.y));
            sizes.dedup();
            let sizes: Vec<String> = sizes
                .iter()
                .map(|size| format!("{}x{}", size.x, size.y))
                .collect();
            format!(
                "the primary monitor ({}, {}x{}) has no {}x{} video mode for exclusive fullscreen; it has {}",
                monitor.name.as_deref().unwrap_or("unnamed"),
                monitor.physical_width,
                monitor.physical_height,
                output[0],
                output[1],
                if sizes.is_empty() {
                    "none listed".to_string()
                } else {
                    sizes.join(", ")
                }
            )
        })
}

/// Shows the window as chosen; what was done, for the lines.
fn apply_window(choice: &WindowChoice, window: &mut WindowControl) -> String {
    let Ok(mut primary) = window.windows.single_mut() else {
        return "no window".into();
    };
    match choice {
        WindowChoice::AsItIs => format!("as started ({:?})", primary.mode),
        WindowChoice::Windowed([width, height]) => {
            crate::set_fullscreen(&mut primary, &mut window.display, false);
            // The window's scale factor is overridden to 1: these are pixels.
            primary.resolution.set(*width as f32, *height as f32);
            format!("windowed {width}x{height}")
        }
        WindowChoice::Borderless => {
            // Alt+Enter, on the primary monitor (whose size was compared).
            crate::set_fullscreen(&mut primary, &mut window.display, true);
            primary.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Primary);
            "borderless fullscreen".into()
        }
        WindowChoice::BorderlessUnknownMonitor => {
            crate::set_fullscreen(&mut primary, &mut window.display, true);
            primary.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);
            "borderless fullscreen (no monitor known)".into()
        }
        WindowChoice::Exclusive(mode) => {
            primary.mode = WindowMode::Fullscreen(
                MonitorSelection::Primary,
                VideoModeSelection::Specific(*mode),
            );
            format!(
                "exclusive fullscreen {}x{} at {:.3} Hz, {} bit",
                mode.physical_size.x,
                mode.physical_size.y,
                mode.refresh_rate_millihertz as f32 / 1000.0,
                mode.bit_depth
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(size: [u32; 2], refresh: u32, modes: &[([u32; 2], u32, u16)]) -> Monitor {
        Monitor {
            name: Some("test".into()),
            physical_width: size[0],
            physical_height: size[1],
            physical_position: IVec2::ZERO,
            refresh_rate_millihertz: Some(refresh),
            scale_factor: 1.0,
            video_modes: modes
                .iter()
                .map(|(size, refresh, bits)| VideoMode {
                    physical_size: UVec2::from_array(*size),
                    refresh_rate_millihertz: *refresh,
                    bit_depth: *bits,
                })
                .collect(),
        }
    }

    /// A world with what the plan reads and writes, and no GPU or window:
    /// nothing is drawn, so screenshots never arrive.
    fn plan_app(text: &str, folder: &Path) -> App {
        let _ = std::fs::remove_dir_all(folder);
        let plan = capture_plan::parse(text, &folder.join("plan.toml"), None).unwrap();
        let plan = prepare(plan).unwrap();
        let mut run = PlanRun::new(plan, true);
        run.screenshot_timeout = Duration::ZERO;
        run.watchdog = false;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<DiagnosticsStore>()
            .init_resource::<FramePhases>()
            .insert_resource(RenderReadiness::already_ready())
            .insert_resource(RendererCapabilities::default())
            .init_resource::<SolariDenoiserReasons>()
            .init_resource::<LightingReasons>()
            .init_resource::<UpscalerReasons>()
            .init_resource::<CameraMode>()
            .init_resource::<ShownCamera>()
            .insert_resource(PerfKnobs {
                sun_shadows: true,
                practical_lights: true,
                translucency: false,
                auto_exposure: true,
            })
            .init_resource::<Presentation>()
            .init_resource::<DayNight>()
            .init_resource::<DebugView>()
            .init_resource::<DisplayState>()
            .init_resource::<Clouds>()
            .init_resource::<bevy_render_weather::Weather>()
            .init_resource::<bevy_render_scatter::ScatterDetail>()
            .init_resource::<ExposureHold>()
            .init_resource::<AutoExposureReadings>()
            .init_resource::<Assets<AutoExposureCompensationCurve>>()
            .insert_resource(Tour::new())
            .insert_resource(Determinism::default())
            .insert_resource(run)
            .add_systems(
                Update,
                (
                    hold_still.run_if(resource_exists::<Determinism>),
                    run_plan.run_if(resource_exists::<PlanRun>),
                )
                    .chain(),
            );
        app.world_mut().spawn((
            Camera3d::default(),
            RenderFeatures::default(),
            Transform::default(),
            FreeCameraState::default(),
            Exposure { ev100: 13.5 },
        ));
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app
    }

    /// Runs until the plan exits. The test world has no monitor, so a
    /// fullscreen plan first waits [`MONITOR_WAIT`] for one.
    fn run_to_exit(app: &mut App) -> AppExit {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            app.update();
            if let Some(exit) = app.should_exit() {
                return exit;
            }
        }
        panic!("the plan did not finish");
    }

    fn test_folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("bistro-plan-test-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_plan_sets_what_it_asks_for_at_once_whatever_the_menu_has_staged() {
        use crate::apply::{ApplyCheck, ApplyMode, DisplayConfirm, Field, Heavy, Staged};
        let folder = test_folder("staged");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            [[step]]
            set = { upscaler = "fsr31", quality = "performance", lighting = "solari", present = "immediate" }
            [[step]]
            settle = { frames = 2, seconds = 0 }
            [[step]]
            capture = { name = "staged", frames = 2 }
            "#,
            &folder,
        );
        // The menu's staging, with a change staged that nobody applies.
        app.init_resource::<Staged>()
            .init_resource::<ApplyMode>()
            .init_resource::<ApplyCheck>()
            .init_resource::<DisplayConfirm>()
            .init_resource::<street_probe::ReflectionResolution>()
            .add_message::<crate::apply::Applied>()
            .add_systems(Update, crate::apply::apply_staged.after(run_plan));
        let camera = app
            .world_mut()
            .query_filtered::<Entity, With<RenderFeatures>>()
            .single(app.world())
            .unwrap();
        app.world_mut()
            .entity_mut(camera)
            .insert(bevy_cortao::Cortao::default());
        let running = Heavy::of(
            &RenderFeatures::default(),
            &bevy_cortao::Cortao::default(),
            100.0,
            false,
            true,
        );
        let mut target = running;
        target.ao = bevy_render_targets::AoTechnique::Hbao;
        app.world_mut()
            .resource_mut::<Staged>()
            .stage(target, &running);

        assert_eq!(run_to_exit(&mut app), AppExit::Success);
        let world = app.world_mut();
        let features = world
            .query::<&RenderFeatures>()
            .single(world)
            .unwrap()
            .clone();
        // What the plan set, set at once, without Apply.
        assert_eq!(
            features.upscaler,
            bevy_render_targets::UpscalerTechnique::Fsr31
        );
        assert_eq!(
            features.upscaler_quality,
            bevy_render_targets::UpscalerQuality::Performance
        );
        assert_eq!(features.lighting, LightingTechnique::Solari);
        assert!(!world.resource::<Presentation>().vsync);
        // Nothing asks to be confirmed; what the menu staged waits, unapplied.
        assert!(world.resource::<DisplayConfirm>().0.is_none());
        assert_eq!(features.ao, bevy_render_targets::AoTechnique::Cortao);
        assert_eq!(world.resource::<Staged>().fields(), [Field::Ao]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_plan_runs_its_steps_through_the_menus_paths_and_exits() {
        let folder = test_folder("run");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            deterministic = true
            [defaults]
            settle_frames = 3
            settle_seconds = 0
            capture_frames = 5

            [[step]]
            set = { camera = 2, ao = "hbao", upscaler = "fsr31", quality = "performance", lighting = "solari", denoiser = "svgf", present = "mailbox", auto_exposure = true, time_hours = 17 }
            [[step]]
            settle = {}
            [[step]]
            capture = { name = "first" }
            [[step]]
            matrix = { quality = ["quality", "ultra"], name = "q-{quality}" }
            "#,
            &folder,
        );
        assert_eq!(run_to_exit(&mut app), AppExit::Success);

        let world = app.world_mut();
        let (features, transform, free_camera) = world
            .query::<(&RenderFeatures, &Transform, &FreeCameraState)>()
            .single(world)
            .unwrap();
        assert_eq!(features.ao, bevy_render_targets::AoTechnique::Hbao);
        assert_eq!(
            features.upscaler,
            bevy_render_targets::UpscalerTechnique::Fsr31
        );
        assert_eq!(
            features.upscaler_quality,
            bevy_render_targets::UpscalerQuality::UltraPerformance
        );
        assert_eq!(features.lighting, LightingTechnique::Solari);
        assert_eq!(
            features.solari_denoiser,
            bevy_render_targets::SolariDenoiser::Svgf
        );
        // The Denoiser row's ReSTIR for SVGF.
        assert!(!features.solari_restir);
        assert_eq!(*transform, crate::camera_presets()[2]);
        assert!(!free_camera.enabled);
        assert_eq!(*world.resource::<CameraMode>(), CameraMode::Static);
        assert_eq!(world.resource::<ShownCamera>().0, 2);
        let presentation = world.resource::<Presentation>();
        assert!(presentation.vsync);
        assert_eq!(presentation.fps_limit, None);
        assert_eq!(presentation.mode(), bevy::window::PresentMode::Mailbox);
        // Determinism turned auto exposure off; the plan turned it on.
        assert!(world.resource::<PerfKnobs>().auto_exposure);
        let day = world.resource::<DayNight>();
        assert!(day.enabled && !day.running);
        assert_eq!(day.time_hours, 17.0);
        assert!(world.resource::<Clouds>().frozen());
        assert!(!world.resource::<DebugView>().stats);

        let text = std::fs::read_to_string(folder.join("plan.jsonl")).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        let first = &lines[0];
        assert_eq!(first["step"], "first");
        assert_eq!(first["label"], "first");
        assert_eq!(first["capture_index"], 1);
        assert_eq!(first["frames"], 5);
        assert_eq!(first["deterministic"], true);
        assert_eq!(first["camera"], 2);
        assert_eq!(first["camera_name"], "Le Paris Club");
        assert_eq!(first["requested"]["upscaler"], "fsr31");
        assert_eq!(first["requested"]["lighting"], "solari");
        assert_eq!(first["upscaler_requested"], "Fsr31");
        assert_eq!(first["upscaler_running"], "none");
        // No GPU here: Solari cannot run, and the line says so.
        assert_eq!(first["lighting_running"], "Raster");
        assert!(first["lighting_unavailable"].is_string());
        assert_eq!(first["solari_denoiser_running"], "none");
        assert!(first["solari_denoiser_unavailable"].is_string());
        assert_eq!(first["ao_running"], "hbao");
        assert!(first["settled"]["frames"].as_u64().unwrap() >= 3);
        assert!(first["screenshot"].is_null());
        for key in [
            "fps",
            "fps_1pct_low",
            "p50_ms",
            "p95_ms",
            "p99_ms",
            "mean_ms",
            "cpu_phases",
        ] {
            assert!(!first[key].is_null(), "{key}");
        }
        // The matrix's sets keep what earlier steps asked for.
        assert_eq!(lines[1]["step"], "q-quality");
        assert_eq!(lines[1]["requested"]["quality"], "quality");
        assert_eq!(lines[1]["requested"]["camera"], 2);
        assert_eq!(lines[2]["step"], "q-ultra");
        assert_eq!(lines[2]["quality"], "UltraPerformance");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_metered_plan_freezes_what_auto_exposure_reached_per_camera() {
        let folder = test_folder("metered");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            exposure = "metered"
            [defaults]
            settle_frames = 2
            settle_seconds = 0
            capture_frames = 3
            [[step]]
            set = { camera = 2, ao = "hbao" }
            [[step]]
            settle = {}
            [[step]]
            capture = { name = "a" }
            [[step]]
            set = { upscaler = "fsr31" }
            [[step]]
            settle = {}
            [[step]]
            capture = { name = "b" }
            [[step]]
            set = { camera = 3 }
            [[step]]
            settle = {}
            [[step]]
            capture = { name = "c" }
            [[step]]
            set = { camera = 2 }
            [[step]]
            settle = {}
            [[step]]
            capture = { name = "d" }
            "#,
            &folder,
        );
        // Stand in for the GPU: auto exposure reaches +2 stops at camera 2
        // and -1 at camera 3, while it runs.
        let started = std::time::Instant::now();
        let exit = loop {
            app.update();
            if let Some(exit) = app.should_exit() {
                break exit;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the plan did not finish"
            );
            let world = app.world_mut();
            let shown = world.resource::<ShownCamera>().0;
            let metering = world
                .query_filtered::<Entity, With<MeteringExposure>>()
                .iter(world)
                .next();
            if let Some(camera) = metering {
                let stops = if shown == 2 { 2.0 } else { -1.0 };
                world
                    .resource::<AutoExposureReadings>()
                    .insert(camera, stops);
            }
        };
        assert_eq!(exit, AppExit::Success);
        let world = app.world_mut();
        assert!(
            world
                .query_filtered::<(), Or<(With<AutoExposure>, With<MeteringExposure>)>>()
                .iter(world)
                .next()
                .is_none()
        );
        assert_eq!(world.resource::<ExposureHold>().0, Some(11.5));

        let text = std::fs::read_to_string(folder.join("plan.jsonl")).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let ev = |line: &Value| line["exposure_ev100"].as_f64().unwrap();
        assert_eq!(lines.len(), 4);
        assert!(lines.iter().all(|line| line["exposure_mode"] == "metered"));
        assert_eq!(ev(&lines[0]), 11.5);
        assert_eq!(lines[0]["metering"]["auto_exposure_stops"], 2.0);
        assert_eq!(lines[0]["metering"]["from_ev100"], 13.5);
        assert_eq!(lines[0]["metering"]["converged"], true);
        // From the target, over a second of readings.
        assert_eq!(lines[0]["metering"]["target_stops"], 2.0);
        assert_eq!(lines[0]["metering"]["target_drift"], 0.0);
        assert_eq!(lines[0]["metering"]["adapted_stops"], 2.0);
        assert!(lines[0]["metering"]["window_readings"].as_u64().unwrap() >= 8);
        assert!(lines[0]["metering"]["window_seconds"].as_f64().unwrap() >= 1.0);
        // Metered in the reference state, captured in the one asked for.
        assert_eq!(lines[0]["ao"], "Hbao");
        // The same camera: the same exposure, no metering.
        assert_eq!(ev(&lines[1]), 11.5);
        assert!(lines[1]["metering"].is_null());
        // Another camera, metered from the same starting exposure.
        assert_eq!(ev(&lines[2]), 14.5);
        assert_eq!(lines[2]["metering"]["from_ev100"], 13.5);
        // Back at camera 2: what was metered there.
        assert_eq!(ev(&lines[3]), 11.5);
        assert_eq!(lines[3]["metering"]["cached"], true);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Reads `target` (stops, by seconds) `rate` times a second from `phase`
    /// on, as the metering phase does, until the window holds still: when,
    /// and the window. `None` if not in 20 s.
    fn meter(rate: f32, phase: f32, target: impl Fn(f32) -> f32) -> Option<(f32, MeterWindow)> {
        let mut targets = Vec::new();
        for i in 0..(20.0 * rate) as usize {
            let seconds = phase + i as f32 / rate;
            targets.push((seconds, target(seconds)));
            if let Some(window) = meter_window(&targets).filter(|window| window.still(0.005)) {
                return Some((seconds, window));
            }
        }
        None
    }

    #[test]
    fn a_still_target_is_metered_after_a_second_of_readings() {
        // Not a second yet.
        let targets: Vec<_> = (0..12).map(|i| (i as f32 * 0.05, 1.25)).collect();
        assert_eq!(meter_window(&targets), None);
        // A second, but fewer than eight readings (a slow machine).
        let targets: Vec<_> = (0..6).map(|i| (i as f32 * 0.3, 1.25)).collect();
        assert_eq!(meter_window(&targets), None);
        let targets: Vec<_> = (0..30).map(|i| (i as f32 / 20.0, 1.25)).collect();
        let window = meter_window(&targets).unwrap();
        assert_eq!(window.mean, 1.25);
        assert_eq!(window.drift, 0.0);
        assert!(window.still(0.005));
        // The newest second only.
        assert_eq!(window.readings, 21);
        assert!((window.seconds - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_target_on_a_step_of_the_curve_is_metered_at_its_mean() {
        // The mean luminance sits on a step of the compensation table: the
        // target flips between two entries (0.02 stops apart) from frame to
        // frame. Readings never agree with one another to 0.005; their mean
        // holds still.
        let flip = |seconds: f32| {
            if ((seconds * 40.0).round() as u32).is_multiple_of(3) {
                0.52
            } else {
                0.5
            }
        };
        let (_, window) = meter(40.0, 0.0, flip).unwrap();
        assert!((window.mean - 0.5067).abs() < 0.003, "{window:?}");
    }

    #[test]
    fn metering_waits_out_a_picture_that_is_still_settling() {
        // The picture settling after the cut (temporal history): the target
        // goes to 0.8 stops exponentially, 0.6 s time constant.
        let settling = |seconds: f32| 0.8 - 0.6 * (-seconds / 0.6).exp();
        let mut metered = Vec::new();
        // About 45 and 150 frames a second (a reading every two or three
        // frames), sampled from different phases.
        for (rate, phase) in [(15.0, 0.0), (20.0, 0.013), (60.0, 0.004), (75.0, 0.009)] {
            let (seconds, window) = meter(rate, phase, settling).unwrap();
            assert!(seconds > 2.5, "{seconds} {window:?}");
            metered.push(window.mean);
        }
        for stops in &metered {
            assert!((stops - 0.8).abs() < 0.01, "{metered:?}");
        }
        // Runs at any frame rate agree to well within 0.02 stops.
        let spread = metered.iter().copied().fold(f32::NEG_INFINITY, f32::max)
            - metered.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(spread < 0.01, "{metered:?}");
    }

    #[test]
    fn a_change_of_picture_in_the_window_is_waited_out() {
        // Still at 0.5, then a new picture (a cubemap landing) at 0.9.
        let step = |seconds: f32| if seconds >= 2.0 { 0.9 } else { 0.5 };
        let targets: Vec<_> = (0..=40)
            .map(|i| (i as f32 / 20.0, step(i as f32 / 20.0)))
            .collect();
        let window = meter_window(&targets).unwrap();
        assert!(!window.still(0.005), "{window:?}");
        // Metered once the window is all the new picture.
        let (seconds, window) = meter(20.0, 1.05, step).unwrap();
        assert!(seconds > 2.95, "{seconds}");
        assert_eq!(window.mean, 0.9);
    }

    #[test]
    fn a_reference_plan_meters_in_raster_and_captures_converged_averages() {
        use crate::solari_reference::{Fingerprint, Traced, TracedShared};
        let folder = test_folder("reference");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            deterministic = true
            exposure = "metered"
            reference = "pathtraced"
            reference_samples = 20
            [defaults]
            settle_frames = 1
            settle_seconds = 0
            capture_frames = 2
            [[step]]
            matrix = { camera = [0, 2], name = "pathtraced-cam{camera}" }
            [[step]]
            settle = { samples = 40 }
            [[step]]
            capture = { name = "pathtraced-cam2-n40" }
            "#,
            &folder,
        );
        let shared = TracedShared::default();
        app.insert_resource(RendererCapabilities {
            lighting_solari: true,
            ..default()
        })
        .insert_resource(ReferenceAccumulation::new(shared.clone()));

        // Stand in for the GPU: auto exposure reaches +1 stop while it
        // meters; the path tracer draws under Solari, not while metering, and
        // adds a sample a frame to the average it was told.
        let mut traced_while_metering = false;
        let started = std::time::Instant::now();
        let exit = loop {
            app.update();
            if let Some(exit) = app.should_exit() {
                break exit;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the plan did not finish"
            );
            let world = app.world_mut();
            let (camera, features, transform, exposure, metering) = world
                .query_filtered::<(
                    Entity,
                    &RenderFeatures,
                    &Transform,
                    &Exposure,
                    Has<MeteringExposure>,
                ), MainView>()
                .single(world)
                .unwrap();
            let drawing = features.lighting == LightingTechnique::Solari && !metering;
            let fingerprint = drawing.then(|| Fingerprint {
                world_from_view: transform.to_matrix(),
                clip_from_view: Mat4::IDENTITY,
                viewport: UVec2::ONE,
                ev100: exposure.ev100,
                lights: Vec::new(),
                environment: None,
            });
            if metering {
                world.resource::<AutoExposureReadings>().insert(camera, 1.0);
            }
            let mut accumulation = world.resource_mut::<ReferenceAccumulation>();
            accumulation.observe(std::time::Instant::now(), fingerprint, false);
            if let Some(epoch) = accumulation.epoch() {
                traced_while_metering |= metering;
                let mut traced = shared.0.lock().unwrap();
                if traced.epoch != epoch {
                    *traced = Traced { epoch, samples: 0 };
                }
                traced.samples += 1;
            }
        };
        assert_eq!(exit, AppExit::Success);
        assert!(!traced_while_metering);

        let text = std::fs::read_to_string(folder.join("plan.jsonl")).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        for line in &lines {
            assert_eq!(line["reference"], "pathtraced");
            assert_eq!(line["requested"]["lighting"], "solari");
            assert_eq!(line["requested"]["upscaler"], "off");
            assert_eq!(line["requested"]["solari_denoiser"], "none");
            assert_eq!(line["converged"], true);
            assert_eq!(line["reference_converged"], true);
            // Metered in raster from 13.5, +1 stop: the same EV100 a Solari
            // plan metering the same camera freezes.
            assert_eq!(line["exposure_ev100"], 12.5);
            assert_eq!(line["exposure_mode"], "metered");
        }
        assert_eq!(lines[0]["camera"], 0);
        assert_eq!(lines[0]["settled"]["reference"]["samples_wanted"], 20);
        assert!(lines[0]["reference_samples"].as_u64().unwrap() >= 20);
        assert!(lines[0]["metering"]["converged"].as_bool().unwrap());
        assert_eq!(lines[1]["camera"], 2);
        // The cut to camera 2 (and its metering) started a new average.
        assert!(lines[1]["reference_resets"].as_u64() > lines[0]["reference_resets"].as_u64());
        // More samples at the same camera: the same average, grown.
        assert_eq!(lines[2]["step"], "pathtraced-cam2-n40");
        assert_eq!(lines[2]["reference_samples_wanted"], 40);
        assert!(lines[2]["reference_samples"].as_u64().unwrap() >= 40);
        assert_eq!(lines[2]["reference_resets"], lines[1]["reference_resets"]);
        assert!(
            lines[2]["reference_seconds"].as_f64().unwrap()
                >= lines[1]["reference_seconds"].as_f64().unwrap()
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn exposures_are_taken_from_another_runs_lines() {
        let lines = r#"{"step":"raster-native-cam0","camera":0,"exposure_ev100":12.377,"exposure_mode":"metered","requested":{"camera":0}}
{"step":"solari-cam0","camera":0,"exposure_ev100":12.377,"exposure_mode":"metered","requested":{"camera":0}}
{"step":"dusk-cam5","camera":5,"exposure_ev100":6.5,"exposure_mode":"metered","requested":{"camera":5,"time_hours":19.5}}
{"step":"fixed-cam2","camera":2,"exposure_ev100":9.0,"exposure_mode":"fixed","requested":{"camera":2}}
"#;
        let exposures = metered_exposures(lines).unwrap();
        assert_eq!(exposures.len(), 2);
        assert_eq!(exposures[&(0, None)], 12.377);
        assert_eq!(exposures[&(5, Some(19.5f32.to_bits()))], 6.5);
        let clash = format!(
            "{lines}{}",
            r#"{"camera":0,"exposure_ev100":12.0,"exposure_mode":"metered","requested":{}}"#
        );
        assert!(metered_exposures(&clash).is_err());

        // A plan that takes camera 0's from those lines does not meter it.
        let folder = test_folder("exposure-from");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            exposure = "metered"
            exposure_from = "solari.jsonl"
            [defaults]
            settle_frames = 1
            settle_seconds = 0
            capture_frames = 1
            [[step]]
            matrix = { camera = [0], name = "a" }
            "#,
            &folder,
        );
        std::fs::write(folder.join("solari.jsonl"), lines).unwrap();
        take_exposures(&mut app.world_mut().resource_mut::<PlanRun>()).unwrap();
        let mut metered = false;
        let exit = loop {
            app.update();
            if let Some(exit) = app.should_exit() {
                break exit;
            }
            let world = app.world_mut();
            metered |= world
                .query_filtered::<(), With<MeteringExposure>>()
                .iter(world)
                .next()
                .is_some();
        };
        assert_eq!(exit, AppExit::Success);
        assert!(!metered);
        let line: Value = serde_json::from_str(
            std::fs::read_to_string(folder.join("plan.jsonl"))
                .unwrap()
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(line["exposure_ev100"], 12.377);
        assert_eq!(line["metering"]["cached"], true);
        assert!(
            line["metering"]["from_run"]
                .as_str()
                .unwrap()
                .ends_with("solari.jsonl")
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_window_that_lost_its_size_is_set_again_before_a_capture() {
        let folder = test_folder("rewindow");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            fullscreen = false
            output = [1280, 720]
            [defaults]
            settle_frames = 2
            settle_seconds = 0
            capture_frames = 3
            [[step]]
            capture = { name = "a" }
            [[step]]
            settle = {}
            [[step]]
            capture = { name = "b" }
            "#,
            &folder,
        );
        let started = std::time::Instant::now();
        let mut shrunk = false;
        let exit = loop {
            app.update();
            if let Some(exit) = app.should_exit() {
                break exit;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the plan did not finish"
            );
            let world = app.world_mut();
            // After the first capture the desktop takes the window's size.
            if !shrunk && world.resource::<PlanRun>().captures_done == 1 {
                shrunk = true;
                let mut windows = world.query::<&mut Window>();
                windows
                    .single_mut(world)
                    .unwrap()
                    .resolution
                    .set(1000.0, 700.0);
            }
        };
        assert_eq!(exit, AppExit::Success);
        let text = std::fs::read_to_string(folder.join("plan.jsonl")).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0]["window_reasserted"].is_null());
        assert_eq!(lines[1]["window_reasserted"]["fixed"], true);
        assert!(
            lines[1]["window_reasserted"]["was"]
                .as_str()
                .unwrap()
                .contains("1000x700")
        );
        for line in &lines {
            assert_eq!(line["output"], json!([1280, 720]));
            assert_eq!(line["output_mismatch"], false);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn an_output_the_monitor_has_no_mode_for_exits_3_at_once() {
        let folder = test_folder("nomode");
        let mut app = plan_app(
            "output = [1920, 1080]
exclusive = true
[[step]]
capture = { name = \"a\" }",
            &folder,
        );
        // The A18 Pro's panel: no 1920x1080 mode.
        app.world_mut().spawn((
            monitor(
                [2816, 1762],
                120_000,
                &[
                    ([1920, 1200], 60_000, 32),
                    ([2048, 1280], 60_000, 32),
                    ([2408, 1506], 60_000, 32),
                ],
            ),
            PrimaryMonitor,
        ));
        let started = std::time::Instant::now();
        assert_eq!(run_to_exit(&mut app), AppExit::from_code(3));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_black_or_flat_picture_is_blank() {
        let (width, height) = (64, 36);
        let grid = |f: &dyn Fn(usize, usize) -> u8| {
            let mut rgb = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    rgb.extend_from_slice(&[f(x, y); 3]);
                }
            }
            luma_grid(&rgb, width, height)
        };
        assert!(blank_frame(&grid(&|_, _| 0)));
        assert!(blank_frame(&grid(&|_, _| 128)));
        assert!(blank_frame(&[]));
        // The bar at the street's exposure: dark, not blank.
        assert!(!blank_frame(&grid(&|x, _| 4 + (x / 8) as u8)));
        assert!(!blank_frame(&grid(&|x, y| ((x * 3 + y * 5) % 200) as u8)));
    }

    /// A plan waits for the render readiness before its first step, and a
    /// readiness that times out stops it with exit code 3: it never hangs.
    #[test]
    fn a_plan_waits_for_readiness_and_stops_when_it_times_out() {
        let folder = test_folder("not-ready");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            [[step]]
            capture = { name = "a", frames = 1 }
            "#,
            &folder,
        );
        let mut readiness = RenderReadiness::new(Duration::from_secs(1), 2);
        readiness.require(crate::loading::SCENE, "Scene placed");
        app.insert_resource(readiness);
        for _ in 0..20 {
            app.update();
        }
        assert!(app.should_exit().is_none(), "the plan did not wait");
        assert!(matches!(
            app.world().resource::<PlanRun>().phase,
            RunPhase::Loading { .. }
        ));
        app.world_mut()
            .resource_mut::<RenderReadiness>()
            .advance(Duration::from_secs(2));
        assert_eq!(run_to_exit(&mut app), AppExit::from_code(3));
        assert!(
            !folder.join("plan.jsonl").is_file() || {
                let text = std::fs::read_to_string(folder.join("plan.jsonl")).unwrap();
                text.is_empty()
            }
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_strict_plan_fails_on_what_cannot_run() {
        let folder = test_folder("strict");
        let mut app = plan_app(
            r#"
            warmup_seconds = 0
            strict = true
            [[step]]
            set = { lighting = "solari" }
            [[step]]
            capture = { name = "a", frames = 1 }
            "#,
            &folder,
        );
        assert_eq!(run_to_exit(&mut app), AppExit::from_code(3));
        let text = std::fs::read_to_string(folder.join("plan.jsonl")).unwrap();
        assert!(text.is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn block_luma_sees_light_not_noise() {
        // A 64x36 picture, grey 100 with single-pixel noise of +-40.
        let (width, height) = (64, 36);
        let picture = |level: u8, noise: bool| {
            let mut rgb = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let n: i16 = if noise && (x + y) % 2 == 0 {
                        40
                    } else if noise {
                        -40
                    } else {
                        0
                    };
                    rgb.extend_from_slice(&[(i16::from(level) + n) as u8; 3]);
                }
            }
            rgb
        };
        let flat = luma_grid(&picture(100, false), width, height);
        assert_eq!(flat.len(), GRID.0 * GRID.1);
        assert!(flat.iter().all(|v| (v - 100.0).abs() < 1e-3));
        // Noise that averages out in a block is no change.
        let noisy = luma_grid(&picture(100, true), width, height);
        assert!(grid_change(&flat, &noisy) < 1e-3);
        // Two levels brighter everywhere is a change of two levels.
        let brighter = luma_grid(&picture(102, false), width, height);
        assert!((grid_change(&flat, &brighter) - 2.0).abs() < 1e-3);
        assert_eq!(grid_change(&flat, &[]), f32::INFINITY);
    }

    #[test]
    fn a_picture_is_still_after_four_calm_samples_in_a_row() {
        let grid = |level: f32| vec![level; GRID.0 * GRID.1];
        let mut stability = Stability::default();
        // An exponential approach: 20 -> 80, a fifth of the way each sample.
        let mut level = 20.0;
        let mut samples = 0;
        while !stability.still() {
            stability.accept(grid(level), 0.05);
            level += (80.0 - level) * 0.2;
            samples += 1;
            assert!(samples < 100, "never still");
        }
        // Still once a step is under 0.05 levels four times: within a level
        // of the end.
        assert!(80.0 - level < 1.0, "{level}");
        assert_eq!(stability.first_mean, Some(20.0));
        // A jump starts the count again.
        stability.accept(grid(90.0), 0.05);
        assert!(!stability.still());
        // A failed read-back (empty grid) is never calm.
        stability.accept(Vec::new(), 0.05);
        assert_eq!(stability.calm, 0);
    }

    #[test]
    fn the_window_is_borderless_where_the_monitor_has_the_size() {
        let panel = monitor([1920, 1080], 144_000, &[([1920, 1080], 144_000, 32)]);
        assert_eq!(
            choose_window(Some([1920, 1080]), true, Some(&panel), false, false),
            Ok(Some(WindowChoice::Borderless))
        );
        assert_eq!(
            choose_window(None, true, Some(&panel), false, false),
            Ok(Some(WindowChoice::Borderless))
        );
        assert_eq!(
            choose_window(None, false, None, false, false),
            Ok(Some(WindowChoice::AsItIs))
        );
        assert_eq!(
            choose_window(Some([1280, 720]), false, None, false, false),
            Ok(Some(WindowChoice::Windowed([1280, 720])))
        );
        // Without a monitor (Wayland): wait for one a while, then borderless
        // on the monitor the window is on, its size checked after.
        assert_eq!(
            choose_window(Some([1920, 1080]), true, None, false, false),
            Ok(None)
        );
        assert_eq!(choose_window(None, true, None, false, false), Ok(None));
        // Another size than the monitor's needs `exclusive = true`.
        let error = choose_window(Some([1280, 720]), true, Some(&panel), false, false).unwrap_err();
        assert!(error.contains("exclusive = true"), "{error}");
        for output in [Some([2560, 1440]), None] {
            assert_eq!(
                choose_window(output, true, None, true, false),
                Ok(Some(WindowChoice::BorderlessUnknownMonitor))
            );
        }
    }

    #[test]
    fn another_size_is_an_exclusive_mode_at_the_monitors_refresh() {
        let panel = monitor(
            [3840, 2160],
            120_000,
            &[
                ([3840, 2160], 120_000, 32),
                ([1920, 1080], 60_000, 32),
                ([1920, 1080], 120_000, 24),
                ([1920, 1080], 120_000, 32),
                ([1920, 1080], 144_000, 32),
                ([2560, 1440], 120_000, 32),
            ],
        );
        let Ok(Some(WindowChoice::Exclusive(mode))) =
            choose_window(Some([1920, 1080]), true, Some(&panel), false, true)
        else {
            panic!("no exclusive mode");
        };
        assert_eq!(mode.physical_size, UVec2::new(1920, 1080));
        assert_eq!(mode.refresh_rate_millihertz, 120_000);
        assert_eq!(mode.bit_depth, 32);

        // Without the monitor's rate at that size, the fastest.
        let other = monitor(
            [2560, 1600],
            165_000,
            &[([1920, 1080], 60_000, 32), ([1920, 1080], 100_000, 32)],
        );
        let Ok(Some(WindowChoice::Exclusive(mode))) =
            choose_window(Some([1920, 1080]), true, Some(&other), false, true)
        else {
            panic!("no exclusive mode");
        };
        assert_eq!(mode.refresh_rate_millihertz, 100_000);

        let error = choose_window(Some([1000, 1000]), true, Some(&panel), false, true).unwrap_err();
        assert!(error.contains("no 1000x1000 video mode"), "{error}");
        assert!(error.contains("2560x1440"), "{error}");
    }
}
