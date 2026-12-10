//! The live development control surface: one long-running demo that a
//! developer or an agent drives (settings, state, settle, screenshots,
//! measurements) without relaunching it for each test. `docs/dev-api.md`
//! has the methods; `scripts/dev-api.py` is a client.
//!
//! `BISTRO_DEV_API=<port>` (or `1` for 15702, Bevy's own) serves the Bevy
//! Remote Protocol (`bevy_remote`: JSON-RPC 2.0 over HTTP) on 127.0.0.1 only;
//! off by default, and only in a build with the `dev-api` feature. Its
//! methods, `bistro.set`, `bistro.state`, `bistro.settle`,
//! `bistro.screenshot`, `bistro.measure` and `bistro.quit`, are answered here;
//! Bevy's own (`world.query`, ...) as Bevy answers them.
//!
//! A BRP method is a system that answers in the frame it is asked, and a
//! settle, a screenshot or a measurement takes many frames. So the requests
//! for `bistro.*` are taken from BRP's mailbox before Bevy's dispatcher reads
//! it (in `RemoteLast`), queued, and answered when done: one at a time, in
//! the order they came, in the main world between frames (`First`), while
//! the demo renders as usual.
//!
//! The settings go through the paths the menus and capture plans use: a
//! plan's keys as `capture.rs` applies them (`wanted_features`), the menu's
//! rows as their arrows set them (`settings::MenuRows`), the heavy ones
//! priced whole by the GPU memory gate (`GpuMemoryGate::price`, as the
//! menu's Apply) and written in `apply.rs`'s order. Unlike the menu, a `set`
//! is made at once: nothing is staged, and a window change needs no
//! confirmation. Like a plan, the dev API neither reads nor writes the
//! settings file (`persist::automation`).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bevy::{
    camera::Exposure,
    diagnostic::{DiagnosticsStore, FrameCount, SystemInformationDiagnosticsPlugin},
    ecs::system::{SystemParam, SystemState},
    prelude::*,
    render::renderer::RenderAdapterInfo,
    window::{Monitor, PrimaryMonitor, PrimaryWindow},
};
use bevy_render_targets::{
    GpuMemoryBudget, GpuMemoryGate, LightingReasons, ReadinessOutcome, RenderFeatures,
    RenderReadiness, RenderSide, RendererCapabilities, SolariDenoiserReasons, UpscalerReasons,
};
use serde_json::{Map, Value, json};

use crate::apply::{Field, Heavy, HeavyWorld, apply_order, output_pixels};
use crate::bench::{FramePhases, Upscaling};
use crate::capture::{
    CanRun, LumaSlot, SettleWait, blank_frame, mean, reflections_are_current, round3, running_line,
    take_screenshot, wanted_features,
};
use crate::capture_plan::{
    self, Defaults, SET_KEYS, Set, Settle, ao_name, lighting_name, quality_name, upscaler_name,
};
use crate::loading::LoadingScreen;
use crate::settings::{CAMERA_NAMES, MenuRows, RowChoice, SettingsRoot, ShownCamera};
use crate::street_probe::{self, ReflectionResolution};
use crate::{DisplayState, MainView, PerfKnobs, camera_presets, is_fullscreen};

/// The switch: a port, or `1` for [`DEFAULT_PORT`].
pub(crate) const ENV: &str = "BISTRO_DEV_API";
/// Bevy Remote Protocol's own port.
pub(crate) const DEFAULT_PORT: u16 = 15702;
/// The methods answered here.
const METHOD_PREFIX: &str = "bistro.";
const METHODS: &str =
    "bistro.set, bistro.state, bistro.settle, bistro.screenshot, bistro.measure, bistro.quit";

/// Frame times kept for `bistro.state`.
const FRAME_HISTORY: usize = 1000;
/// What `bistro.state` reports over unless asked.
const STATE_FRAMES: usize = 120;
/// What `bistro.measure` measures unless asked (a plan capture's default).
const MEASURE_FRAMES: u32 = 240;
const MEASURE_MAX_FRAMES: u32 = 100_000;
/// Frames a `bistro.set` waits before it reports what runs: the gate
/// decides the frame after, and the renderer's choices follow.
const SET_FRAMES: u32 = 3;
/// How long a screenshot may take to be written.
const SCREENSHOT_WAIT: Duration = Duration::from_secs(10);
/// Frames between answering `bistro.quit` and quitting, for the answer to
/// leave.
const QUIT_FRAMES: u32 = 10;

/// The port `BISTRO_DEV_API` asks for; `None` when it is unset or off.
pub(crate) fn port_from(value: Option<&str>) -> Result<Option<u16>, String> {
    let Some(value) = value.map(str::trim) else {
        return Ok(None);
    };
    match value.to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => Ok(None),
        "1" | "on" | "true" | "yes" => Ok(Some(DEFAULT_PORT)),
        other => match other.parse::<u16>() {
            Ok(port) if port >= 1024 => Ok(Some(port)),
            _ => Err(format!(
                "{ENV}={value}: a port from 1024 to 65535, or 1 for {DEFAULT_PORT}"
            )),
        },
    }
}

pub(crate) struct DevApiPlugin;

impl Plugin for DevApiPlugin {
    fn build(&self, app: &mut App) {
        install(app, std::env::var(ENV).ok().as_deref());
    }
}

/// Serves the dev API if `value` (`BISTRO_DEV_API`) asks for it; a value
/// that is not a port, or a build without the API, stops the demo (exit 2).
fn install(app: &mut App, value: Option<&str>) {
    let port = match port_from(value) {
        Ok(Some(port)) => port,
        Ok(None) => return,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(2);
        }
    };
    if !cfg!(feature = "dev-api") {
        eprintln!(
            "error: {ENV} is set, but this build has no dev API: build with `--features dev-api` (docs/dev-api.md)"
        );
        std::process::exit(2);
    }
    #[cfg(feature = "dev-api")]
    brp::serve(app, port);
    // The process's memory, for `bistro.state`.
    app.add_plugins(SystemInformationDiagnosticsPlugin);
    add_driver(app);
    info!("dev API: Bevy Remote Protocol on http://127.0.0.1:{port} ({METHODS})");
}

/// The queue and the system that answers it.
fn add_driver(app: &mut App) {
    app.init_resource::<DevApi>()
        .add_systems(First, drive.after(bevy::time::TimeSystems));
}

// --- Requests -----------------------------------------------------------

/// An error as JSON-RPC has it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ApiError {
    pub code: i16,
    pub message: String,
}

impl ApiError {
    const METHOD_NOT_FOUND: i16 = -32601;
    const INVALID_PARAMS: i16 = -32602;
    /// The request is right, but cannot be carried out now (JSON-RPC's
    /// range for server errors).
    const CANNOT: i16 = -32000;

    fn params(message: impl Into<String>) -> Self {
        Self {
            code: Self::INVALID_PARAMS,
            message: message.into(),
        }
    }

    fn cannot(message: impl Into<String>) -> Self {
        Self {
            code: Self::CANNOT,
            message: message.into(),
        }
    }
}

/// Where the answer to a request goes.
pub(crate) type Reply = Box<dyn FnOnce(Result<Value, ApiError>) + Send + Sync>;

/// A request as it came.
struct Incoming {
    method: String,
    params: Option<Value>,
    reply: Reply,
}

/// A request, read and checked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Request {
    Set(DevSet),
    State { frames: usize },
    Settle(Settle),
    Screenshot { path: PathBuf },
    Measure { frames: u32 },
    Quit,
}

/// What a `bistro.set` changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DevSet {
    /// A capture plan's keys.
    plan: Set,
    /// The menu's rows that plans do not set.
    rows: Vec<RowChoice>,
    /// The Reflection resolution slider, in percent.
    reflection_percent: Option<f32>,
    /// The menu bar (`H`).
    menu_bar: Option<bool>,
    /// The request's own params, for the answer.
    asked: Value,
}

/// Reads and checks a request for `method`.
pub(crate) fn parse_request(method: &str, params: Option<&Value>) -> Result<Request, ApiError> {
    let params = match params {
        None | Some(Value::Null) => None,
        Some(Value::Object(object)) => Some(object),
        Some(_) => return Err(ApiError::params("params: an object of named values")),
    };
    let empty = Map::new();
    let named = params.unwrap_or(&empty);
    let unknown = |known: &[&str]| -> Result<(), ApiError> {
        match named.keys().find(|key| !known.contains(&key.as_str())) {
            Some(key) => Err(ApiError::params(format!(
                "{method} takes no `{key}`{}",
                if known.is_empty() {
                    String::new()
                } else {
                    format!(" (it takes {})", known.join(", "))
                }
            ))),
            None => Ok(()),
        }
    };
    let count = |key: &str, default: u64, max: u64| -> Result<u64, ApiError> {
        match named.get(key) {
            None => Ok(default),
            Some(value) => value
                .as_u64()
                .filter(|n| (1..=max).contains(n))
                .ok_or_else(|| ApiError::params(format!("{key}: a whole number from 1 to {max}"))),
        }
    };
    match method.strip_prefix(METHOD_PREFIX) {
        Some("set") => parse_set(params).map(Request::Set),
        Some("state") => {
            unknown(&["frames"])?;
            let frames = count("frames", STATE_FRAMES as u64, FRAME_HISTORY as u64)?;
            Ok(Request::State {
                frames: frames as usize,
            })
        }
        Some("settle") => {
            let params = params.map(|params| Value::Object(params.clone()));
            let settle = capture_plan::settle_from_json(params.as_ref(), &settle_defaults())
                .map_err(|error| ApiError::params(format!("settle: {error}")))?;
            Ok(Request::Settle(settle))
        }
        Some("screenshot") => {
            unknown(&["path"])?;
            match named.get("path").and_then(Value::as_str) {
                Some(path) if !path.trim().is_empty() => Ok(Request::Screenshot {
                    path: PathBuf::from(path),
                }),
                _ => Err(ApiError::params(
                    "screenshot: `path`, the PNG file to write",
                )),
            }
        }
        Some("measure") => {
            unknown(&["frames"])?;
            let frames = count("frames", MEASURE_FRAMES.into(), MEASURE_MAX_FRAMES.into())?;
            Ok(Request::Measure {
                frames: frames as u32,
            })
        }
        Some("quit") => {
            unknown(&[])?;
            Ok(Request::Quit)
        }
        _ => Err(ApiError {
            code: ApiError::METHOD_NOT_FOUND,
            message: format!("unknown method `{method}` (known: {METHODS})"),
        }),
    }
}

/// A settle's defaults: a plan's, but waiting for a still picture.
fn settle_defaults() -> Defaults {
    Defaults {
        settle_until_stable: true,
        ..Defaults::default()
    }
}

/// The keys `bistro.set` takes besides a plan's and the menu rows'.
const OWN_KEYS: [&str; 2] = ["reflection_resolution", "menu_bar"];

/// Reads a `bistro.set`: a plan's keys and values (`docs/capture-plan.md`),
/// the menu's rows (`settings::parse_row`), the reflection resolution and the
/// menu bar.
fn parse_set(params: Option<&Map<String, Value>>) -> Result<DevSet, ApiError> {
    let Some(params) = params.filter(|params| !params.is_empty()) else {
        return Err(ApiError::params("set: changes nothing (give key = value)"));
    };
    let mut set = DevSet {
        asked: Value::Object(params.clone()),
        ..DevSet::default()
    };
    let mut plan = Map::new();
    for (key, value) in params {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Bool(on) => if *on { "on" } else { "off" }.to_string(),
            Value::Number(number) => number.to_string(),
            _ => {
                return Err(ApiError::params(format!(
                    "{key}: a string, a number or true/false"
                )));
            }
        };
        if SET_KEYS.contains(&key.as_str()) {
            plan.insert(key.clone(), plan_value(key, value));
        } else if key == "reflection_resolution" {
            let percent = text
                .parse::<f32>()
                .ok()
                .filter(|percent| (25.0..=100.0).contains(percent))
                .ok_or_else(|| {
                    ApiError::params(format!(
                        "reflection_resolution `{text}`: a percent from 25 to 100"
                    ))
                })?;
            set.reflection_percent = Some(percent);
        } else if key == "menu_bar" {
            set.menu_bar = Some(flag(&text).ok_or_else(|| {
                ApiError::params(format!("unknown menu_bar `{text}` (known: on, off)"))
            })?);
        } else {
            match crate::settings::parse_row(key, &text).map_err(ApiError::params)? {
                Some(row) => set.rows.push(row),
                None => {
                    let known: Vec<&str> = SET_KEYS
                        .iter()
                        .copied()
                        .chain(crate::settings::row_keys())
                        .chain(OWN_KEYS)
                        .collect();
                    return Err(ApiError::params(format!(
                        "unknown key `{key}` (known: {})",
                        known.join(", ")
                    )));
                }
            }
        }
    }
    if !plan.is_empty() {
        set.plan = capture_plan::set_from_json(plan).map_err(ApiError::params)?;
    }
    Ok(set)
}

/// `on`, `off` and the like.
fn flag(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// A plan key's value as a plan's file has it: `on`/`off` for its switches,
/// numbers for the camera and the hour, as a client may send them as text.
fn plan_value(key: &str, value: &Value) -> Value {
    let Value::String(text) = value else {
        return value.clone();
    };
    match key {
        "solari_restir" | "restir" | "auto_exposure" => {
            flag(text).map_or_else(|| value.clone(), Value::Bool)
        }
        "camera" => text
            .parse::<i64>()
            .map_or_else(|_| value.clone(), Value::from),
        "time_hours" => text
            .parse::<f64>()
            .map_or_else(|_| value.clone(), Value::from),
        _ => value.clone(),
    }
}

// --- The queue ----------------------------------------------------------

/// The dev API's requests and the one being carried out.
#[derive(Resource, Default)]
pub(crate) struct DevApi {
    /// Requests not started yet, oldest first.
    queue: VecDeque<Incoming>,
    job: Option<Job>,
    /// The newest frame times, in ms.
    frame_times: VecDeque<f32>,
    /// Frames left before the demo quits.
    quit_in: Option<u32>,
}

impl DevApi {
    /// Queues a request for `method`; `reply` gets the answer.
    #[cfg_attr(not(feature = "dev-api"), allow(dead_code))]
    pub(crate) fn push(&mut self, method: String, params: Option<Value>, reply: Reply) {
        self.queue.push_back(Incoming {
            method,
            params,
            reply,
        });
    }
}

struct Job {
    method: String,
    reply: Reply,
    work: Work,
}

/// What a request still waits for.
enum Work {
    /// What runs is reported once the renderer has followed the change.
    Set {
        frames_left: u32,
        answer: Map<String, Value>,
    },
    Settle {
        asked: Instant,
        settle: Settle,
        /// Started once the scene is ready to render.
        wait: Option<(Instant, SettleWait)>,
    },
    Screenshot {
        path: PathBuf,
        saved: Arc<AtomicBool>,
        luma: LumaSlot,
        until: Instant,
    },
    Measure {
        wanted: u32,
        frames: Vec<f32>,
        /// The first frame's time is the one before measuring started.
        started: bool,
    },
}

/// What a request reads.
#[derive(SystemParam)]
#[allow(clippy::type_complexity)]
struct Look<'w, 's> {
    cameras: Query<
        'w,
        's,
        (
            Entity,
            &'static RenderFeatures,
            Option<&'static Upscaling>,
            &'static Camera,
            Option<&'static Exposure>,
        ),
        MainView,
    >,
    capabilities: Res<'w, RendererCapabilities>,
    upscaler_reasons: Res<'w, UpscalerReasons>,
    lighting_reasons: Res<'w, LightingReasons>,
    denoisers: Res<'w, SolariDenoiserReasons>,
    memory: Option<Res<'w, GpuMemoryGate>>,
    gpu_memory: Option<Res<'w, GpuMemoryBudget>>,
    diagnostics: Res<'w, DiagnosticsStore>,
    adapter: Option<Res<'w, RenderAdapterInfo>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    monitors: Query<'w, 's, &'static Monitor, With<PrimaryMonitor>>,
    display: Res<'w, DisplayState>,
    readiness: Res<'w, RenderReadiness>,
    loading: Option<Res<'w, LoadingScreen>>,
    render_side: Option<Res<'w, RenderSide>>,
    probe: Option<Res<'w, street_probe::Capture>>,
    shown_camera: Res<'w, ShownCamera>,
    day_night: Res<'w, crate::DayNight>,
    knobs: Option<Res<'w, PerfKnobs>>,
    reflection: Option<Res<'w, ReflectionResolution>>,
    menu_bar: Query<'w, 's, &'static Visibility, With<SettingsRoot>>,
    frame: Option<Res<'w, FrameCount>>,
}

impl Look<'_, '_> {
    fn can_run(&self) -> CanRun<'_> {
        CanRun {
            capabilities: &self.capabilities,
            upscaler_reasons: &self.upscaler_reasons,
            lighting_reasons: &self.lighting_reasons,
            denoisers: &self.denoisers,
            memory: self.memory.as_deref(),
        }
    }

    /// Why the scene cannot be set, shot or measured yet, if it cannot: as
    /// a plan, nothing starts on a picture still loading.
    fn not_ready(&self) -> Option<String> {
        if let Some(ReadinessOutcome::TimedOut { at, pending }) = self.readiness.outcome() {
            return Some(format!(
                "the scene was not ready to render after {:.0} s, still pending: {pending}",
                at.as_secs_f32()
            ));
        }
        let ready =
            self.readiness.ready() && self.loading.as_ref().is_none_or(|screen| screen.gone());
        (!ready).then(|| {
            format!(
                "the scene is not ready to render yet (waiting for {}); bistro.settle waits for it",
                self.readiness.pending_text()
            )
        })
    }

    fn timed_out(&self) -> bool {
        self.readiness.timed_out()
    }

    /// What the demo runs, as a capture line has it, with the frame-time
    /// statistics over `frames`, and the dev API's own fields: the settings
    /// by `bistro.set`'s keys, the process's memory, the pipelines, the
    /// readiness.
    fn report(
        &self,
        label: &str,
        frames: &[f32],
        cpu_phases: &str,
        rows: Vec<(&'static str, String)>,
    ) -> Value {
        let camera = self.cameras.single().ok();
        let view = camera.map(|(_, features, upscaling, camera, _)| (features, upscaling, camera));
        let line = running_line(
            label,
            cpu_phases,
            frames,
            &self.diagnostics,
            self.adapter.as_deref(),
            view,
            &self.can_run(),
            self.gpu_memory.as_deref(),
            self.windows.single().ok(),
        );
        let mut report = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Object(report)) => report,
            _ => Map::new(),
        };
        let shown = self.shown_camera.0;
        report.insert("camera".into(), shown.into());
        report.insert(
            "camera_name".into(),
            CAMERA_NAMES.get(shown).copied().unwrap_or("").into(),
        );
        if let Some((entity, features, ..)) = camera {
            report.insert("settings".into(), self.settings(features, rows));
            if let Some(held) = self
                .memory
                .as_deref()
                .and_then(|memory| memory.held_quality(entity))
            {
                report.insert("quality_held".into(), quality_name(held).into());
            }
        }
        if let Some(ev100) = camera.and_then(|(.., exposure)| exposure).map(|e| e.ev100) {
            report.insert("exposure_ev100".into(), round3(ev100).into());
        }
        if let Ok(window) = self.windows.single() {
            let mode = if is_fullscreen(window) {
                "fullscreen"
            } else {
                "windowed"
            };
            report.insert("window".into(), mode.into());
        }
        if let Some(gib) = self
            .diagnostics
            .get(&SystemInformationDiagnosticsPlugin::PROCESS_MEM_USAGE)
            .and_then(|diagnostic| diagnostic.value())
        {
            report.insert(
                "process_memory_mib".into(),
                ((gib * 1024.0).round() as u64).into(),
            );
        }
        if let Some(side) = self.render_side.as_deref() {
            let pipelines = side.pipelines();
            report.insert(
                "pipelines".into(),
                json!({
                    "total": pipelines.total,
                    "compiling": pipelines.waiting,
                    "failed": pipelines.failed,
                }),
            );
        }
        let not_ready = self.not_ready();
        report.insert("ready".into(), not_ready.is_none().into());
        if let Some(why) = not_ready {
            report.insert("not_ready".into(), why.into());
        }
        if let Some(frame) = self.frame.as_deref() {
            report.insert("frame".into(), frame.0.into());
        }
        Value::Object(report)
    }

    /// The settings, by `bistro.set`'s keys: what is asked for, which the
    /// rest of the report says runs or not.
    fn settings(&self, features: &RenderFeatures, rows: Vec<(&'static str, String)>) -> Value {
        let mut settings = Map::new();
        let mut put = |key: &str, value: Value| {
            settings.insert(key.to_string(), value);
        };
        put("camera", self.shown_camera.0.into());
        put("ao", ao_name(features.ao).into());
        put("upscaler", upscaler_name(features.upscaler).into());
        put("quality", quality_name(features.upscaler_quality).into());
        put("lighting", lighting_name(features.lighting).into());
        put("solari_denoiser", features.solari_denoiser.name().into());
        put("solari_restir", features.solari_restir.into());
        if let Some(knobs) = self.knobs.as_deref() {
            put("auto_exposure", knobs.auto_exposure.into());
        }
        put("time_hours", self.day_night.time_hours.into());
        put(
            "reflection_resolution",
            self.reflection
                .as_deref()
                .map_or(100.0, |reflection| reflection.percent)
                .into(),
        );
        let menu_bar = self
            .menu_bar
            .iter()
            .next()
            .is_none_or(|visibility| *visibility != Visibility::Hidden);
        put("menu_bar", if menu_bar { "on" } else { "off" }.into());
        for (key, value) in rows {
            put(key, value.into());
        }
        Value::Object(settings)
    }
}

/// What a request writes besides the settings.
#[derive(SystemParam)]
struct Act<'w, 's> {
    commands: Commands<'w, 's>,
    menu_bar: Query<'w, 's, &'static mut Visibility, With<SettingsRoot>>,
}

/// Answers the dev API's requests, one at a time, between frames.
fn drive(
    world: &mut World,
    rows: &mut SystemState<MenuRows<'static, 'static>>,
    heavy: &mut SystemState<HeavyWorld<'static, 'static>>,
    look: &mut SystemState<Look<'static, 'static>>,
    act: &mut SystemState<Act<'static, 'static>>,
) {
    let delta = world.resource::<Time<Real>>().delta_secs() * 1000.0;
    let mut api = world.resource_mut::<DevApi>();
    if delta > 0.0 {
        if api.frame_times.len() == FRAME_HISTORY {
            api.frame_times.pop_front();
        }
        api.frame_times.push_back(delta);
    }
    let quit_in = api.quit_in;
    api.quit_in = quit_in.and_then(|frames| frames.checked_sub(1));
    if quit_in == Some(0) {
        world.write_message(AppExit::Success);
        return;
    }

    let mut access = Access {
        rows,
        heavy,
        look,
        act,
    };
    // A job under way goes on; then requests start until one takes frames.
    let job = world.resource_mut::<DevApi>().job.take();
    if let Some(job) = job {
        let job = step(world, &mut access, job, delta);
        world.resource_mut::<DevApi>().job = job;
    }
    while world.resource::<DevApi>().job.is_none() {
        let Some(incoming) = world.resource_mut::<DevApi>().queue.pop_front() else {
            break;
        };
        info!(
            "dev API: {} {}",
            incoming.method,
            incoming
                .params
                .as_ref()
                .map_or(String::new(), |params| params.to_string())
        );
        let job = match parse_request(&incoming.method, incoming.params.as_ref()) {
            Err(error) => {
                (incoming.reply)(Err(error));
                None
            }
            Ok(request) => start(world, &mut access, incoming, request),
        };
        world.resource_mut::<DevApi>().job = job;
    }
}

/// The newest `count` frame times, in ms.
fn recent_frames(world: &World, count: usize) -> Vec<f32> {
    let times = &world.resource::<DevApi>().frame_times;
    times
        .iter()
        .skip(times.len().saturating_sub(count))
        .copied()
        .collect()
}

/// The system states [`drive`] reads and writes the world through.
struct Access<'a> {
    rows: &'a mut SystemState<MenuRows<'static, 'static>>,
    heavy: &'a mut SystemState<HeavyWorld<'static, 'static>>,
    look: &'a mut SystemState<Look<'static, 'static>>,
    act: &'a mut SystemState<Act<'static, 'static>>,
}

impl Access<'_> {
    /// What runs, over `frames`.
    fn report(
        &mut self,
        world: &mut World,
        label: &str,
        frames: &[f32],
        cpu_phases: &str,
    ) -> Result<Value, ApiError> {
        let rows = self
            .rows
            .get_mut(world)
            .map(|rows| rows.row_values())
            .unwrap_or_default();
        let look = self
            .look
            .get(world)
            .map_err(|error| ApiError::cannot(format!("the demo is not set up yet: {error}")))?;
        Ok(look.report(label, frames, cpu_phases, rows))
    }

    fn not_ready(&mut self, world: &World) -> Option<String> {
        match self.look.get(world) {
            Ok(look) => look.not_ready(),
            Err(error) => Some(format!("the demo is not set up yet: {error}")),
        }
    }
}

/// Starts `request`: the job, if it takes frames, else `None` once
/// answered.
fn start(
    world: &mut World,
    access: &mut Access,
    incoming: Incoming,
    request: Request,
) -> Option<Job> {
    let Incoming { method, reply, .. } = incoming;
    let now = Instant::now();
    let answer_now = |reply: Reply, result: Result<Value, ApiError>| {
        reply(result);
        None
    };
    let needs_ready = matches!(
        request,
        Request::Set(_) | Request::Screenshot { .. } | Request::Measure { .. }
    );
    if needs_ready && let Some(why) = access.not_ready(world) {
        return answer_now(reply, Err(ApiError::cannot(why)));
    }
    let work = match request {
        Request::State { frames } => {
            let times = recent_frames(world, frames);
            let report = access.report(world, "state", &times, "null");
            return answer_now(reply, report);
        }
        Request::Quit => {
            world.resource_mut::<DevApi>().quit_in = Some(QUIT_FRAMES);
            info!("dev API: quitting");
            return answer_now(reply, Ok(json!({ "quitting": true })));
        }
        Request::Set(set) => match apply_set(world, access, &set) {
            Err(error) => return answer_now(reply, Err(error)),
            Ok(answer) if answer.get("applied") == Some(&Value::Bool(false)) => {
                let mut answer = answer;
                let frames = recent_frames(world, STATE_FRAMES);
                let state = access.report(world, "state", &frames, "null");
                answer.insert("state".into(), state.unwrap_or(Value::Null));
                return answer_now(reply, Ok(Value::Object(answer)));
            }
            Ok(answer) => Work::Set {
                frames_left: SET_FRAMES,
                answer,
            },
        },
        Request::Settle(settle) => Work::Settle {
            asked: now,
            settle,
            wait: None,
        },
        Request::Screenshot { path } => {
            let path = std::path::absolute(&path).unwrap_or(path);
            if let Some(folder) = path.parent()
                && let Err(error) = std::fs::create_dir_all(folder)
            {
                return answer_now(
                    reply,
                    Err(ApiError::cannot(format!(
                        "cannot make {}: {error}",
                        folder.display()
                    ))),
                );
            }
            // Written anew: the file is how the screenshot is known to be in.
            let _ = std::fs::remove_file(&path);
            let Ok(mut act) = access.act.get_mut(world) else {
                return answer_now(reply, Err(ApiError::cannot("there is no window")));
            };
            let (saved, luma) = take_screenshot(&mut act.commands, path.clone());
            access.act.apply(world);
            Work::Screenshot {
                path,
                saved,
                luma,
                until: now + SCREENSHOT_WAIT,
            }
        }
        Request::Measure { frames } => {
            world.resource::<FramePhases>().start_recording();
            Work::Measure {
                wanted: frames,
                frames: Vec::with_capacity(frames as usize),
                started: false,
            }
        }
    };
    Some(Job {
        method,
        reply,
        work,
    })
}

/// One frame of `job`: the job, until it is answered.
fn step(world: &mut World, access: &mut Access, mut job: Job, delta_ms: f32) -> Option<Job> {
    let now = Instant::now();
    let result = match &mut job.work {
        Work::Set {
            frames_left,
            answer,
        } => {
            *frames_left = frames_left.saturating_sub(1);
            if *frames_left > 0 {
                return Some(job);
            }
            let mut answer = std::mem::take(answer);
            let frames = recent_frames(world, STATE_FRAMES);
            access.report(world, "state", &frames, "null").map(|state| {
                answer.insert("state".into(), state);
                Value::Object(answer)
            })
        }
        Work::Settle {
            asked,
            settle,
            wait,
        } => {
            // As a plan's settle, once the scene is ready to render.
            let (timed_out, ready, reflections) = match access.look.get(world) {
                Ok(look) => {
                    let features = look.cameras.single().ok().map(|(_, features, ..)| features);
                    (
                        look.timed_out(),
                        look.not_ready(),
                        reflections_are_current(
                            features,
                            &look.capabilities,
                            look.probe.as_deref(),
                        ),
                    )
                }
                Err(error) => (false, Some(error.to_string()), false),
            };
            if timed_out {
                Err(ApiError::cannot(ready.unwrap_or_default()))
            } else if ready.is_some() {
                return Some(job);
            } else {
                let (ready_at, waiting) =
                    wait.get_or_insert_with(|| (now, SettleWait::new(*settle, now)));
                let ready_at = *ready_at;
                let Ok(mut act) = access.act.get_mut(world) else {
                    return Some(job);
                };
                let waited = waiting.tick(now, &mut act.commands);
                access.act.apply(world);
                if !waiting.done(waited, reflections) {
                    return Some(job);
                }
                let Some((_, waiting)) = wait.take() else {
                    return Some(job);
                };
                let settled = waiting.finish(waited, reflections, None);
                info!("dev API: {}", settled.summary());
                Ok(json!({
                    "settled": settled.to_json(),
                    "converged": settled.converged(),
                    "seconds": round3((now - *asked).as_secs_f32()),
                    "waited_for_ready_seconds": round3((ready_at - *asked).as_secs_f32()),
                }))
            }
        }
        Work::Screenshot {
            path,
            saved,
            luma,
            until,
        } => {
            let written = saved.load(Ordering::Acquire) && path.is_file();
            if !written && now < *until {
                return Some(job);
            }
            if written {
                let grid = luma.lock().unwrap().take().unwrap_or_default();
                let size = access.look.get(world).ok().and_then(|look| {
                    look.windows.single().ok().map(|window| {
                        [
                            window.resolution.physical_width(),
                            window.resolution.physical_height(),
                        ]
                    })
                });
                Ok(json!({
                    "path": path.to_string_lossy(),
                    "width": size.map(|[width, _]| width),
                    "height": size.map(|[_, height]| height),
                    "bytes": std::fs::metadata(&*path).map_or(0, |file| file.len()),
                    "luma_mean": round3(mean(&grid)),
                    "blank_frame": blank_frame(&grid),
                }))
            } else {
                Err(ApiError::cannot(format!(
                    "{} was not written within {SCREENSHOT_WAIT:?}",
                    path.display()
                )))
            }
        }
        Work::Measure {
            wanted,
            frames,
            started,
        } => {
            if *started {
                frames.push(delta_ms);
            }
            *started = true;
            if (frames.len() as u32) < *wanted {
                return Some(job);
            }
            let cpu_phases = world.resource::<FramePhases>().stop_recording();
            let frames = std::mem::take(frames);
            access.report(world, "measure", &frames, &cpu_phases)
        }
    };
    if let Err(error) = &result {
        warn!("dev API: {}: {}", job.method, error.message);
    }
    (job.reply)(result);
    None
}

/// Carries out a `bistro.set` at once: the heavy settings priced whole by
/// the GPU memory gate and written in the order Apply writes them, then the
/// light ones. The answer, without the state: `applied` false, with
/// `refused`, when the set does not fit.
fn apply_set(
    world: &mut World,
    access: &mut Access,
    set: &DevSet,
) -> Result<Map<String, Value>, ApiError> {
    if let Some(index) = set.plan.camera
        && index >= camera_presets().len()
    {
        return Err(ApiError::cannot(format!(
            "camera {index} is not in this scene (5 and 6 are inside the bistro, which BISTRO_NO_INTERIOR leaves out)"
        )));
    }
    let no_camera = || ApiError::cannot("there is no camera yet");
    let mut answer = Map::new();
    answer.insert("set".into(), set.asked.clone());

    // What the plan's keys ask of the camera, and why what cannot run here
    // does not.
    let (camera, features, wanted, mut unavailable) = {
        let look = access.look.get(world).map_err(|_| no_camera())?;
        let (camera, features, ..) = look.cameras.single().map_err(|_| no_camera())?;
        let (wanted, unavailable) = wanted_features(&set.plan, features, &look.can_run());
        (camera, features.clone(), wanted, unavailable)
    };
    // The heavy settings wanted: the plan's, then the rows'.
    let (running, target) = {
        let rows = access.rows.get_mut(world).map_err(|_| no_camera())?;
        let running = rows.running_heavy().ok_or_else(no_camera)?;
        let mut target = Heavy {
            upscaler: wanted.upscaler,
            upscaler_quality: wanted.upscaler_quality,
            ao: wanted.ao,
            lighting: wanted.lighting,
            denoiser: wanted.solari_denoiser,
            restir: wanted.solari_restir,
            ..running
        };
        unavailable.extend(rows.stage_rows(&set.rows, &mut target));
        if let Some(percent) = set.reflection_percent {
            target.reflection_percent = percent;
        }
        (running, target)
    };
    let fields: Vec<Field> = Field::ALL
        .into_iter()
        .filter(|field| target.differs(&running, *field))
        .collect();
    // Priced whole, as the menu's Apply: a set that does not fit is not made.
    if !fields.is_empty() {
        let look = access.look.get(world).map_err(|_| no_camera())?;
        let output = fields.contains(&Field::Fullscreen).then(|| {
            output_pixels(
                target.fullscreen,
                look.monitors.single().ok(),
                &look.display,
            )
        });
        if let Some(memory) = look.memory.as_deref()
            && let Err(refusal) =
                memory.price(camera, &target.features(&features), output.flatten())
        {
            let refused = refusal.to_string();
            warn!("dev API: set not made, it does not fit in GPU memory: {refused}");
            answer.insert("applied".into(), false.into());
            answer.insert("refused".into(), refused.into());
            return Ok(answer);
        }
    }
    if let Ok(mut heavy) = access.heavy.get_mut(world) {
        heavy.write(&apply_order(&fields, &running, &target), &target);
    }
    access.heavy.apply(world);

    // The light ones, at once.
    if let Ok(mut rows) = access.rows.get_mut(world) {
        if let Some(index) = set.plan.camera
            && !rows.go_to_camera(index)
        {
            unavailable.push(format!("camera {index} is not in this scene"));
        }
        rows.set_light_rows(&set.rows);
        if let Some(present) = &set.plan.present {
            rows.set_present(present);
        }
        if let Some(on) = set.plan.auto_exposure
            && !rows.set_auto_exposure(on)
        {
            unavailable.push("auto_exposure: the scene's switches are not there yet".into());
        }
        if let Some(hours) = set.plan.time_hours {
            rows.hold_time(hours);
        }
    }
    access.rows.apply(world);
    if let Some(on) = set.menu_bar
        && let Ok(mut act) = access.act.get_mut(world)
    {
        for mut visibility in &mut act.menu_bar {
            *visibility = if on {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
    }
    access.act.apply(world);

    for reason in &unavailable {
        warn!("dev API: {reason}; set anyway, the state says what runs");
    }
    answer.insert("applied".into(), true.into());
    answer.insert("unavailable".into(), unavailable.into());
    Ok(answer)
}

// --- The server ---------------------------------------------------------

#[cfg(feature = "dev-api")]
mod brp {
    use std::net::{IpAddr, Ipv4Addr};

    use bevy::prelude::*;
    use bevy::remote::{
        BrpError, BrpReceiver, BrpSender, RemoteLast, RemotePlugin, RemoteSystems,
        http::RemoteHttpPlugin,
    };

    use super::{DevApi, METHOD_PREFIX};

    /// Bevy Remote Protocol over HTTP on 127.0.0.1:`port`, Bevy's own
    /// methods and the dev API's.
    pub(super) fn serve(app: &mut App, port: u16) {
        app.add_plugins((
            RemotePlugin::default(),
            RemoteHttpPlugin::default()
                .with_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
                .with_port(port),
        ))
        .add_systems(
            RemoteLast,
            take_requests.before(RemoteSystems::ProcessRequests),
        );
    }

    /// Takes the `bistro.*` requests out of BRP's mailbox, with where their
    /// answers go, and puts the others back for Bevy's dispatcher (which
    /// answers a method in the frame it is asked; these take frames).
    fn take_requests(
        receiver: Option<Res<BrpReceiver>>,
        sender: Option<Res<BrpSender>>,
        api: Option<ResMut<DevApi>>,
    ) {
        let (Some(receiver), Some(sender), Some(mut api)) = (receiver, sender, api) else {
            return;
        };
        let mut others = Vec::new();
        while let Ok(message) = receiver.try_recv() {
            if !message.method.starts_with(METHOD_PREFIX) {
                others.push(message);
                continue;
            }
            let answer = message.sender;
            api.push(
                message.method,
                message.params,
                Box::new(move |result| {
                    let _ = answer.force_send(result.map_err(|error| BrpError {
                        code: error.code,
                        message: error.message,
                        data: None,
                    }));
                }),
            );
        }
        for message in others {
            if let Err(error) = sender.try_send(message) {
                let message = error.into_inner();
                let _ = message.sender.force_send(Err(BrpError::internal(
                    "the request mailbox is full; send it again",
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera_controller::free_camera::FreeCameraState;
    use bevy_cortao::Cortao;
    use bevy_render_targets::{UpscalerQuality, UpscalerTechnique};
    use std::sync::Mutex;

    fn set(params: Value) -> Result<DevSet, ApiError> {
        match parse_request("bistro.set", Some(&params))? {
            Request::Set(set) => Ok(set),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_switch_is_a_port_or_off() {
        assert_eq!(port_from(None), Ok(None));
        for off in ["", "0", "off", "false", "no", " 0 "] {
            assert_eq!(port_from(Some(off)), Ok(None), "{off:?}");
        }
        for on in ["1", "on", "true", "yes"] {
            assert_eq!(port_from(Some(on)), Ok(Some(DEFAULT_PORT)), "{on:?}");
        }
        assert_eq!(port_from(Some("16001")), Ok(Some(16001)));
        for wrong in ["80", "70000", "abc", "-5"] {
            assert!(port_from(Some(wrong)).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn without_the_switch_nothing_is_served() {
        for value in [None, Some("0"), Some("off")] {
            let mut app = App::new();
            install(&mut app, value);
            assert!(!app.world().contains_resource::<DevApi>(), "{value:?}");
            #[cfg(feature = "dev-api")]
            {
                assert!(
                    !app.world()
                        .contains_resource::<bevy::remote::RemoteMethods>()
                );
                assert!(
                    !app.world()
                        .contains_resource::<bevy::remote::http::HostPort>()
                );
            }
        }
    }

    #[test]
    fn a_set_takes_a_plans_keys_and_the_menus_rows() {
        let set = set(json!({
            "camera": 2,
            "upscaler": "dlss",
            "quality": "balanced",
            "denoiser": "svgf",
            "restir": "on",
            "time_hours": "17.5",
            "frame_generation": true,
            "shadow_quality": "low",
            "contact_shadows": "sun_and_lamps",
            "fps_limit": 60,
            "cacao_resolution": "half",
            "window": "windowed",
            "cortao_buffer": "bent_normals",
            "lamps": "off",
            "reflection_resolution": 50,
            "menu_bar": false,
        }))
        .unwrap();
        assert_eq!(set.plan.camera, Some(2));
        assert_eq!(set.plan.upscaler, Some(UpscalerTechnique::Dlss));
        assert_eq!(set.plan.quality, Some(UpscalerQuality::Balanced));
        assert_eq!(set.plan.solari_restir, Some(true));
        assert_eq!(set.plan.time_hours, Some(17.5));
        assert_eq!(set.rows.len(), 8);
        assert_eq!(
            set.rows.iter().filter(|row| row.heavy()).count(),
            3,
            "frame generation, CACAO resolution and the window are staged in the menu"
        );
        assert_eq!(set.reflection_percent, Some(50.0));
        assert_eq!(set.menu_bar, Some(false));
        // The same values as a plan's names read back.
        assert_eq!(
            set.plan,
            capture_plan::set_from_json(
                json!({ "camera": 2, "upscaler": "dlss", "quality": "balanced", "denoiser": "svgf", "restir": true, "time_hours": 17.5 })
                    .as_object()
                    .unwrap()
                    .clone()
            )
            .unwrap()
        );
    }

    #[test]
    fn unknown_keys_and_values_are_refused_with_what_is_known() {
        let error = |params: Value| set(params).unwrap_err();
        let unknown_key = error(json!({ "fov": 90 }));
        assert_eq!(unknown_key.code, ApiError::INVALID_PARAMS);
        assert!(unknown_key.message.contains("unknown key `fov`"));
        assert!(unknown_key.message.contains("frame_generation"));
        assert!(unknown_key.message.contains("upscaler"));
        assert!(
            error(json!({ "upscaler": "fsr5" }))
                .message
                .contains("unknown upscaler `fsr5`")
        );
        assert!(error(json!({ "camera": 9 })).message.contains("camera 9"));
        assert!(
            error(json!({ "time_hours": 25 }))
                .message
                .contains("time_hours 25")
        );
        let row = error(json!({ "shadow_quality": "ultra" }));
        assert!(row.message.contains("unknown shadow_quality `ultra`"));
        assert!(row.message.contains("high, low") || row.message.contains("low, high"));
        assert!(
            error(json!({ "fps_limit": 75 }))
                .message
                .contains("off, 30, 60")
        );
        assert!(
            error(json!({ "reflection_resolution": 10 }))
                .message
                .contains("25 to 100")
        );
        assert!(error(json!({ "lamps": [1] })).message.contains("lamps"));
        assert!(
            error(json!({ "restir": "maybe" }))
                .message
                .contains("expected a boolean")
        );
        assert!(error(json!({})).message.contains("changes nothing"));
        assert!(
            parse_request("bistro.set", None)
                .unwrap_err()
                .message
                .contains("changes nothing")
        );
        assert!(
            parse_request("bistro.set", Some(&json!([1, 2])))
                .unwrap_err()
                .message
                .contains("an object")
        );
    }

    #[test]
    fn the_other_methods_read_their_params() {
        assert_eq!(
            parse_request("bistro.state", None),
            Ok(Request::State {
                frames: STATE_FRAMES
            })
        );
        assert_eq!(
            parse_request("bistro.state", Some(&json!({ "frames": 30 }))),
            Ok(Request::State { frames: 30 })
        );
        assert_eq!(
            parse_request("bistro.measure", Some(&json!({ "frames": 300 }))),
            Ok(Request::Measure { frames: 300 })
        );
        assert_eq!(
            parse_request("bistro.measure", None),
            Ok(Request::Measure {
                frames: MEASURE_FRAMES
            })
        );
        assert!(parse_request("bistro.measure", Some(&json!({ "frames": 0 }))).is_err());
        assert!(parse_request("bistro.measure", Some(&json!({ "frame": 5 }))).is_err());
        assert_eq!(
            parse_request("bistro.screenshot", Some(&json!({ "path": "out/a.png" }))),
            Ok(Request::Screenshot {
                path: PathBuf::from("out/a.png")
            })
        );
        assert!(parse_request("bistro.screenshot", None).is_err());
        assert_eq!(parse_request("bistro.quit", None), Ok(Request::Quit));
        assert!(parse_request("bistro.quit", Some(&json!({ "now": true }))).is_err());

        // A settle as a plan's, waiting for a still picture unless told.
        let Ok(Request::Settle(settle)) = parse_request("bistro.settle", None) else {
            panic!("a settle");
        };
        assert!(settle.until_stable);
        assert_eq!(settle.frames, Defaults::default().settle_frames);
        let Ok(Request::Settle(settle)) = parse_request(
            "bistro.settle",
            Some(&json!({ "frames": 10, "seconds": 0.5, "until_stable": false })),
        ) else {
            panic!("a settle");
        };
        assert_eq!((settle.frames, settle.seconds), (10, 0.5));
        assert!(!settle.until_stable);
        assert!(
            parse_request(
                "bistro.settle",
                Some(&json!({ "seconds": 5, "max_seconds": 1 }))
            )
            .unwrap_err()
            .message
            .contains("max_seconds")
        );
        assert!(parse_request("bistro.settle", Some(&json!({ "wait": 1 }))).is_err());

        let unknown = parse_request("bistro.fly", None).unwrap_err();
        assert_eq!(unknown.code, ApiError::METHOD_NOT_FOUND);
        assert!(unknown.message.contains("bistro.settle"));
    }

    type Answers = Arc<Mutex<Vec<(String, Result<Value, ApiError>)>>>;

    /// Queues `method` as the server would; its answer goes to `answers`.
    fn ask(app: &mut App, answers: &Answers, method: &str, params: Value) {
        let answers = answers.clone();
        let name = method.to_string();
        app.world_mut().resource_mut::<DevApi>().push(
            method.into(),
            (!params.is_null()).then_some(params),
            Box::new(move |result| answers.lock().unwrap().push((name, result))),
        );
    }

    /// Updates until `count` answers are in.
    fn answered(
        app: &mut App,
        answers: &Answers,
        count: usize,
    ) -> Vec<(String, Result<Value, ApiError>)> {
        for _ in 0..600 {
            if answers.lock().unwrap().len() >= count {
                break;
            }
            app.update();
        }
        let answers = answers.lock().unwrap().clone();
        assert_eq!(answers.len(), count, "{answers:?}");
        answers
    }

    /// A world with what the requests read and write, and no GPU or window
    /// to draw in.
    fn api_app(ready: bool) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<DiagnosticsStore>()
            .init_resource::<FramePhases>()
            .insert_resource(if ready {
                RenderReadiness::already_ready()
            } else {
                RenderReadiness::new(Duration::from_secs(600), 10)
            })
            .insert_resource(RendererCapabilities::default())
            .init_resource::<SolariDenoiserReasons>()
            .init_resource::<LightingReasons>()
            .init_resource::<UpscalerReasons>()
            .init_resource::<crate::CameraMode>()
            .init_resource::<ShownCamera>()
            .insert_resource(PerfKnobs {
                sun_shadows: true,
                practical_lights: true,
                translucency: false,
                auto_exposure: true,
            })
            .init_resource::<crate::display::Presentation>()
            .init_resource::<crate::DayNight>()
            .init_resource::<crate::display::DebugView>()
            .init_resource::<DisplayState>()
            .init_resource::<crate::clouds::Clouds>()
            .init_resource::<ReflectionResolution>()
            .init_resource::<crate::apply::Staged>();
        add_driver(&mut app);
        app.world_mut().spawn((
            Camera3d::default(),
            RenderFeatures::default(),
            Cortao::default(),
            Transform::default(),
            FreeCameraState::default(),
        ));
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.world_mut().spawn((SettingsRoot, Visibility::Inherited));
        app.update();
        app
    }

    #[test]
    fn requests_are_answered_in_turn_while_frames_go_on() {
        let mut app = api_app(true);
        let answers = Answers::default();
        ask(&mut app, &answers, "bistro.state", json!({ "frames": 5 }));
        ask(
            &mut app,
            &answers,
            "bistro.set",
            json!({
                "upscaler": "fsr31",
                "quality": "performance",
                "denoiser": "svgf",
                "camera": 2,
                "fps_limit": 60,
                "performance_overlay": "on",
                "lamps": "off",
                "cortao_resolution": "half",
                "present": "immediate",
                "menu_bar": "off",
            }),
        );
        ask(&mut app, &answers, "bistro.fly", Value::Null);
        ask(&mut app, &answers, "bistro.measure", json!({ "frames": 4 }));
        ask(
            &mut app,
            &answers,
            "bistro.settle",
            json!({ "frames": 2, "seconds": 0, "until_stable": false }),
        );
        let answers = answered(&mut app, &answers, 5);
        let methods: Vec<&str> = answers.iter().map(|(method, _)| method.as_str()).collect();
        assert_eq!(
            methods,
            [
                "bistro.state",
                "bistro.set",
                "bistro.fly",
                "bistro.measure",
                "bistro.settle"
            ],
            "one at a time, in the order they came"
        );

        let state = answers[0].1.as_ref().unwrap();
        assert_eq!(state["ready"], true);
        assert_eq!(state["upscaler_requested"], "Off");
        assert_eq!(state["settings"]["upscaler"], "off");
        assert_eq!(state["settings"]["lamps"], "on");
        assert_eq!(state["settings"]["menu_bar"], "on");
        assert!(state["frames"].as_u64().unwrap() <= 5);

        let unknown = answers[2].1.as_ref().unwrap_err();
        assert_eq!(unknown.code, ApiError::METHOD_NOT_FOUND);

        let set = answers[1].1.as_ref().unwrap();
        assert_eq!(set["applied"], true, "{set}");
        assert_eq!(set["set"]["upscaler"], "fsr31");
        // No GPU here: SVGF cannot run, and the answer says so.
        assert!(
            set["unavailable"]
                .as_array()
                .unwrap()
                .iter()
                .any(|reason| reason.as_str().unwrap().contains("denoiser SVGF")),
            "{set}"
        );
        assert_eq!(set["state"]["solari_denoiser_running"], "none");
        let after = &set["state"];
        assert_eq!(after["settings"]["upscaler"], "fsr31");
        assert_eq!(after["settings"]["quality"], "performance");
        assert_eq!(after["settings"]["solari_denoiser"], "svgf");
        assert_eq!(after["settings"]["fps_limit"], "60");
        assert_eq!(after["settings"]["lamps"], "off");
        assert_eq!(after["settings"]["cortao_resolution"], "half");
        assert_eq!(after["settings"]["menu_bar"], "off");
        assert_eq!(after["camera"], 2);
        assert_eq!(after["upscaler_running"], "none");

        let measure = answers[3].1.as_ref().unwrap();
        assert_eq!(measure["label"], "measure");
        assert_eq!(measure["frames"], 4);
        for key in ["fps", "p50_ms", "p99_ms", "fps_1pct_low", "cpu_phases"] {
            assert!(!measure[key].is_null(), "{key}");
        }

        let settle = answers[4].1.as_ref().unwrap();
        assert!(settle["settled"]["frames"].as_u64().unwrap() >= 2);
        assert_eq!(settle["converged"], true);

        // The world: what the set asked for, the menu's way.
        let world = app.world_mut();
        let (features, cortao) = world
            .query::<(&RenderFeatures, &Cortao)>()
            .single(world)
            .unwrap();
        assert_eq!(features.upscaler, UpscalerTechnique::Fsr31);
        assert_eq!(features.upscaler_quality, UpscalerQuality::Performance);
        // The Denoiser row's ReSTIR for SVGF.
        assert!(!features.solari_restir);
        assert!(cortao.half_resolution);
        let presentation = world.resource::<crate::display::Presentation>();
        assert_eq!(presentation.fps_limit, Some(60));
        assert!(!presentation.vsync);
        assert!(world.resource::<crate::display::DebugView>().stats);
        assert!(!world.resource::<PerfKnobs>().practical_lights);
        assert_eq!(world.resource::<ShownCamera>().0, 2);
        assert_eq!(
            *world
                .query_filtered::<&Visibility, With<SettingsRoot>>()
                .single(world)
                .unwrap(),
            Visibility::Hidden
        );
        // Nothing staged in the menu by the way.
        assert!(world.resource::<crate::apply::Staged>().is_empty());
    }

    #[test]
    fn nothing_is_set_or_measured_before_the_scene_is_ready() {
        let mut app = api_app(false);
        let answers = Answers::default();
        ask(&mut app, &answers, "bistro.set", json!({ "ao": "hbao" }));
        ask(&mut app, &answers, "bistro.measure", json!({ "frames": 2 }));
        ask(&mut app, &answers, "bistro.state", Value::Null);
        let answers = answered(&mut app, &answers, 3);
        for (method, answer) in &answers[..2] {
            let error = answer.as_ref().unwrap_err();
            assert_eq!(error.code, ApiError::CANNOT, "{method}");
            assert!(error.message.contains("not ready"), "{method}: {error:?}");
        }
        assert_eq!(answers[2].1.as_ref().unwrap()["ready"], false);
        let world = app.world_mut();
        let features = world.query::<&RenderFeatures>().single(world).unwrap();
        assert_eq!(features.ao, RenderFeatures::default().ao);
    }

    #[test]
    fn quit_answers_then_exits() {
        let mut app = api_app(true);
        let answers = Answers::default();
        ask(&mut app, &answers, "bistro.quit", Value::Null);
        let answers = answered(&mut app, &answers, 1);
        assert_eq!(answers[0].1.as_ref().unwrap()["quitting"], true);
        assert!(app.should_exit().is_none(), "the answer leaves first");
        let mut frames = 0;
        while app.should_exit().is_none() && frames < 30 {
            app.update();
            frames += 1;
        }
        assert_eq!(app.should_exit(), Some(AppExit::Success));
        assert!(frames > QUIT_FRAMES, "quit after {frames} frames");
    }
}
