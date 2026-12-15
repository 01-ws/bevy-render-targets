//! The live development control surface: one long-running demo that a
//! developer or a script drives (settings, state, settle, screenshots,
//! measurements) without relaunching it for each test. `docs/dev-api.md`
//! has the methods; `scripts/dev-api.py` is a client.
//!
//! `BRT_DEV_API=<port>` (or `1` for 15702, Bevy's own) serves the Bevy
//! Remote Protocol (`bevy_remote`: JSON-RPC 2.0 over HTTP) on 127.0.0.1 only;
//! off by default, and only in a build with the `dev-api` feature. Its
//! methods, `demo.set`, `demo.state`, `demo.settle`, `demo.scene`,
//! `demo.scenes`, `demo.layer`, `demo.effects`, `demo.camera`,
//! `demo.sun`, `demo.water`, `demo.screenshot`, `demo.measure` and
//! `demo.quit`, are
//! answered here; Bevy's own (`world.query`, ...) as Bevy answers them.
//!
//! A BRP method is a system that answers in the frame it is asked, and a
//! settle, a screenshot or a measurement takes many frames. So the requests
//! for `demo.*` are taken from BRP's mailbox before Bevy's dispatcher reads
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
//! confirmation.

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
use crate::scenes::{SceneChangeRequest, SceneId, SelectedScene};
use crate::settings::{MenuRows, RowChoice, SettingsRoot, ShownCamera};
use crate::street_probe::{self, ReflectionResolution};
use crate::{DisplayState, MainView, PerfKnobs, camera_presets, is_fullscreen};

/// The switch: a port, or `1` for [`DEFAULT_PORT`].
pub(crate) const ENV: &str = "BRT_DEV_API";
/// Bevy Remote Protocol's own port.
pub(crate) const DEFAULT_PORT: u16 = 15702;
/// The methods answered here.
const METHOD_PREFIX: &str = "demo.";
const METHODS: &str = "demo.set, demo.state, demo.settle, demo.screenshot, demo.measure, \
     demo.scene, demo.scenes, demo.layer, demo.effects, demo.camera, demo.sun, \
     demo.water, demo.fire, demo.quit";

/// A camera's effects, in the words of a manifest's `[effects]`.
fn effects_json(effects: &bevy_render_targets::CameraEffects) -> Value {
    let color = |color: Color| {
        let linear = color.to_linear();
        json!([
            round3(linear.red),
            round3(linear.green),
            round3(linear.blue)
        ])
    };
    json!({
        "focus": effects.depth_of_field.map(|focus| json!({
            "distance": focus.distance, "f_stops": focus.f_stops, "bokeh": focus.bokeh,
        })),
        "shutter": effects.motion_blur.map(|shutter| json!({
            "angle": shutter.angle, "samples": shutter.samples,
        })),
        "air": effects.air.map(|air| json!({
            "density": air.density, "color": color(air.color), "reach": air.reach,
            "shafts": air.shafts,
        })),
        "vignette": effects.vignette,
        "chromatic_aberration": effects.chromatic_aberration,
        "grade": {
            "temperature": effects.grade.temperature, "tint": effects.grade.tint,
            "saturation": effects.grade.saturation,
        },
    })
}

/// Frame times kept for `demo.state`.
const FRAME_HISTORY: usize = 1000;
/// What `demo.state` reports over unless asked.
const STATE_FRAMES: usize = 120;
/// What `demo.measure` measures unless asked (a plan capture's default).
const MEASURE_FRAMES: u32 = 240;
const MEASURE_MAX_FRAMES: u32 = 100_000;
/// Frames a `demo.set` waits before it reports what runs: the gate
/// decides the frame after, and the renderer's choices follow.
const SET_FRAMES: u32 = 3;
/// How long a screenshot may take to be written.
const SCREENSHOT_WAIT: Duration = Duration::from_secs(10);
/// Frames between answering `demo.quit` and quitting, for the answer to
/// leave.
const QUIT_FRAMES: u32 = 10;

/// The port `BRT_DEV_API` asks for; `None` when it is unset or off.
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

/// Serves the dev API if `value` (`BRT_DEV_API`) asks for it; a value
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
    // The process's memory, for `demo.state`.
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

/// What comes before a picture of a scene that moves, so that two runs have
/// the same moment in it: the scene's animation is put at `clip_seconds`,
/// and `frames` frames go by, each `step_ms` long whatever the machine
/// took over it, before the picture is taken. Everything that moved in
/// those frames moved the same way in both runs, so what an upscaler has
/// gathered over them can be compared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Replay {
    pub clip_seconds: f32,
    pub frames: u32,
    pub step_ms: f32,
}

/// A request, read and checked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Request {
    Set(DevSet),
    State {
        frames: usize,
    },
    Settle(Settle),
    /// `replay`: of a scene that moves, a picture of a known moment.
    Screenshot {
        path: PathBuf,
        replay: Option<Replay>,
    },
    Measure {
        frames: u32,
    },
    /// Change the scene; `wait` answers once it is ready to render.
    Scene {
        scene: SceneId,
        wait: bool,
    },
    /// The scenes and their static cameras.
    Scenes,
    /// The shown scene's layers: read them, or switch one.
    Layer(Option<(String, bool)>),
    /// The scene's effects as they are, or these in their place.
    Effects(Option<bevy_render_packs::Effects>),
    /// The view's pose: read it, or put it somewhere.
    Camera(Option<CameraAsk>),
    /// The sun: read it, place it, or move it along the scene's arc.
    Sun(Option<SunAsk>),
    /// The shown scene's water: read it, or change it.
    Water(Option<WaterAsk>),
    /// The shown scene's fires: list them, light one, or put them all out.
    Fire(Option<FireAsk>),
    Quit,
}

/// What a `demo.fire` does: with `clear`, puts out every fire of the shown scene; with a
/// `kind` and a `position`, lights one, in the words of a manifest's `[[fire]]`
/// (`bevy_render_packs::FireSpec`). Both: the one lit is the only fire left.
#[derive(serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FireAsk {
    #[serde(default)]
    clear: bool,
    name: Option<String>,
    kind: Option<String>,
    position: Option<[f32; 3]>,
    scale: Option<f32>,
    brightness: Option<f32>,
    light: Option<bool>,
    smoke: Option<bool>,
    fuel: Option<bool>,
    wind: Option<[f32; 3]>,
}

impl FireAsk {
    /// The fire it lights, if it lights one, checked as a manifest's are.
    fn fire(&self) -> Result<Option<bevy_render_packs::FireSpec>, String> {
        let (Some(kind), Some(position)) = (&self.kind, self.position) else {
            if self.kind.is_some() || self.position.is_some() {
                return Err("a fire needs both `kind` and `position`".into());
            }
            return Ok(None);
        };
        let fire = bevy_render_packs::FireSpec {
            name: self.name.clone().unwrap_or_default(),
            kind: kind.clone(),
            layer: None,
            position,
            scale: self.scale.unwrap_or(1.0),
            brightness: self.brightness.unwrap_or(1.0),
            light: self.light.unwrap_or(true),
            smoke: self.smoke.unwrap_or(true),
            fuel: self.fuel.unwrap_or(false),
            wind: self.wind.unwrap_or([0.0; 3]),
            // A fire lit by hand burns whatever the hour.
            night: false,
        };
        if !bevy_render_packs::FireSpec::KINDS.contains(&fire.kind.as_str()) {
            return Err(format!(
                "kind is one of {}",
                bevy_render_packs::FireSpec::KINDS.join(", ")
            ));
        }
        if !fire.position.iter().chain(&fire.wind).all(|value| value.is_finite()) {
            return Err("a position and a wind of numbers".into());
        }
        if !(0.05..=20.0).contains(&fire.scale) {
            return Err("scale: from 0.05 to 20".into());
        }
        if !(0.0..=100.0).contains(&fire.brightness) {
            return Err("brightness: from 0 to 100".into());
        }
        Ok(Some(fire))
    }
}

/// Where a `demo.sun` puts the sun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SunAsk {
    /// By hand, in degrees, as the menu's Sun azimuth and Sun elevation
    /// sliders do: the clock stops, and its arc is put through the sun.
    Place { azimuth: f32, elevation: f32 },
    /// Along the scene's arc ([`crate::DayNight`]), as the Time of day, Sun
    /// orbit and Noon elevation sliders do. With an hour the clock is held
    /// there; an orbit swings the sun round the scene at its hour.
    Arc {
        time_hours: Option<f32>,
        orbit_deg: Option<f32>,
        noon_elevation_deg: Option<f32>,
    },
    /// Day to the scene's night or back, as N does (`[sun.night]`).
    Swap,
}

/// What a `demo.water` changes of every sheet of the shown scene that
/// does not fill, in the words of a manifest's `[[water]]`
/// (`bevy_render_packs::WaterSheet`); what is not given stays.
#[derive(serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct WaterAsk {
    /// A liquid, poured first: every look of it, then what else is asked.
    liquid: Option<String>,
    foam: Option<f32>,
    reflect: Option<bool>,
    reflection: Option<f32>,
    edge_foam: Option<f32>,
    edge_foam_depth: Option<f32>,
    shore_foam: Option<f32>,
    waves: Option<f32>,
    wave_length: Option<f32>,
    swell: Option<f32>,
    swell_length: Option<f32>,
    swell_towards: Option<[f32; 2]>,
    chop: Option<f32>,
    clarity: Option<f32>,
    pace: Option<f32>,
    color: Option<[f32; 3]>,
    flow: Option<[f32; 2]>,
    shore: Option<bool>,
    endless: Option<bool>,
    roughness: Option<f32>,
    ior: Option<f32>,
    viscosity: Option<f32>,
    foam_color: Option<[f32; 3]>,
    glow: Option<f32>,
    glow_color: Option<[f32; 3]>,
    temperature: Option<f32>,
    crust: Option<f32>,
    crust_size: Option<f32>,
    crust_color: Option<[f32; 3]>,
    bubbles: Option<f32>,
    bubble_size: Option<f32>,
    shimmer: Option<f32>,
    shallow_color: Option<[f32; 3]>,
    silt: Option<f32>,
    sheen: Option<f32>,
    metallic: Option<f32>,
    rim: Option<f32>,
    rim_color: Option<[f32; 3]>,
    slag: Option<f32>,
    slag_size: Option<f32>,
    slag_color: Option<[f32; 3]>,
    form: Option<String>,
    relief: Option<f32>,
    relief_size: Option<f32>,
    relief_speed: Option<f32>,
    trail: Option<f32>,
}

impl WaterAsk {
    /// Its numbers, by their manifest names.
    fn numbers(&self) -> [(&'static str, Option<f32>); 32] {
        [
            ("foam", self.foam),
            ("reflection", self.reflection),
            ("edge_foam", self.edge_foam),
            ("edge_foam_depth", self.edge_foam_depth),
            ("shore_foam", self.shore_foam),
            ("waves", self.waves),
            ("wave_length", self.wave_length),
            ("swell", self.swell),
            ("swell_length", self.swell_length),
            ("chop", self.chop),
            ("clarity", self.clarity),
            ("pace", self.pace),
            ("roughness", self.roughness),
            ("ior", self.ior),
            ("viscosity", self.viscosity),
            ("glow", self.glow),
            ("temperature", self.temperature),
            ("crust", self.crust),
            ("crust_size", self.crust_size),
            ("bubbles", self.bubbles),
            ("bubble_size", self.bubble_size),
            ("shimmer", self.shimmer),
            ("silt", self.silt),
            ("sheen", self.sheen),
            ("metallic", self.metallic),
            ("rim", self.rim),
            ("slag", self.slag),
            ("slag_size", self.slag_size),
            ("relief", self.relief),
            ("relief_size", self.relief_size),
            ("relief_speed", self.relief_speed),
            ("trail", self.trail),
        ]
    }

    /// Its colours, by their manifest names.
    fn colors(&self) -> [(&'static str, Option<[f32; 3]>); 7] {
        [
            ("color", self.color),
            ("foam_color", self.foam_color),
            ("glow_color", self.glow_color),
            ("crust_color", self.crust_color),
            ("shallow_color", self.shallow_color),
            ("rim_color", self.rim_color),
            ("slag_color", self.slag_color),
        ]
    }

    /// The checks a manifest's sheet has.
    fn check(&self) -> Result<(), String> {
        for (key, value) in self.numbers() {
            if let Some(problem) =
                value.and_then(|value| bevy_render_packs::WaterSheet::number_problem(key, value))
            {
                return Err(problem.to_string());
            }
        }
        let finite = |values: &[f32]| values.iter().all(|value| value.is_finite());
        if self
            .swell_towards
            .is_some_and(|towards| towards == [0.0, 0.0] || !finite(&towards))
        {
            return Err("swell_towards must point somewhere".into());
        }
        if self.colors().iter().any(|(_, color)| color.is_some_and(|color| !finite(&color)))
            || self.flow.is_some_and(|flow| !finite(&flow))
        {
            return Err("a number that is not one".into());
        }
        for (key, color) in self.colors() {
            if let Some(problem) =
                color.and_then(|color| bevy_render_packs::WaterSheet::color_problem(key, color))
            {
                return Err(problem);
            }
        }
        if let Some(problem) = self
            .liquid
            .as_deref()
            .and_then(bevy_render_packs::WaterSheet::liquid_problem)
        {
            return Err(problem);
        }
        if let Some(problem) = self
            .form
            .as_deref()
            .and_then(bevy_render_packs::WaterSheet::form_problem)
        {
            return Err(problem);
        }
        Ok(())
    }

    /// Changes `water` as asked: the liquid first, then the rest.
    fn apply(&self, water: &mut bevy_water2::Water) {
        if let Some(liquid) = self.liquid.as_deref().and_then(bevy_water2::Liquid::from_name) {
            liquid.pour(water);
        }
        for (key, value) in self.numbers() {
            let Some(value) = value else {
                continue;
            };
            let field = match key {
                "foam" => &mut water.foam,
                "reflection" => &mut water.reflection,
                "edge_foam" => &mut water.edge_foam,
                "edge_foam_depth" => &mut water.edge_foam_depth,
                "shore_foam" => &mut water.shore_foam,
                "waves" => &mut water.waves,
                "wave_length" => &mut water.wave_length,
                "swell" => &mut water.swell,
                "swell_length" => &mut water.swell_length,
                "chop" => &mut water.chop,
                "clarity" => &mut water.clarity,
                "pace" => &mut water.pace,
                "roughness" => &mut water.roughness,
                "ior" => &mut water.ior,
                "viscosity" => &mut water.viscosity,
                "glow" => &mut water.glow,
                "temperature" => &mut water.temperature,
                "crust" => &mut water.crust,
                "crust_size" => &mut water.crust_size,
                "bubbles" => &mut water.bubbles,
                "bubble_size" => &mut water.bubble_size,
                "shimmer" => &mut water.shimmer,
                "silt" => &mut water.silt,
                "sheen" => &mut water.sheen,
                "metallic" => &mut water.metallic,
                "rim" => &mut water.rim,
                "slag" => &mut water.slag,
                "slag_size" => &mut water.slag_size,
                "relief" => &mut water.relief,
                "relief_size" => &mut water.relief_size,
                "relief_speed" => &mut water.relief_speed,
                "trail" => &mut water.trail,
                _ => continue,
            };
            *field = value;
        }
        for (key, color) in self.colors() {
            let Some([red, green, blue]) = color else {
                continue;
            };
            let color = Color::srgb(red, green, blue);
            match key {
                "color" => water.color = color,
                "foam_color" => water.foam_color = color,
                "glow_color" => water.glow_color = color,
                "crust_color" => water.crust_color = color,
                "shallow_color" => water.shallow_color = Some(color),
                "rim_color" => water.rim_color = color,
                "slag_color" => water.slag_color = color,
                _ => {}
            }
        }
        if let Some(form) = self.form.as_deref().and_then(bevy_water2::Form::from_name) {
            water.form = form;
        }
        // A glow colour asked for, and no temperature, is the colour of its light.
        if self.glow_color.is_some() && self.temperature.is_none() {
            water.temperature = 0.0;
        }
        if let Some(reflect) = self.reflect {
            water.reflect = reflect;
        }
        if let Some(shore) = self.shore {
            water.shore = shore;
        }
        if let Some(endless) = self.endless {
            water.endless = endless;
        }
        if let Some(towards) = self.swell_towards {
            water.swell_towards = Vec2::from(towards);
        }
        if let Some(flow) = self.flow {
            water.flow = Vec2::from(flow);
        }
    }
}

/// Where a `demo.camera` puts the view.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CameraAsk {
    place: CameraPlace,
    /// The vertical field of view, in degrees.
    fov_degrees: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CameraPlace {
    /// A static camera of the shown scene, by index or by name.
    Preset(PresetAsk),
    /// A position looking at a point.
    LookAt { position: Vec3, look_at: Vec3 },
    /// A position with a heading: yaw 0 looks along -Z and turns towards +X
    /// (the overlay's YAW), pitch is up from the horizon.
    Heading {
        position: Vec3,
        yaw_deg: f32,
        pitch_deg: f32,
    },
    /// Only the field of view changes.
    Stay,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PresetAsk {
    Index(usize),
    Name(String),
}

/// What a `demo.set` changes.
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
    /// The main menu: open or closed.
    main_menu: Option<bool>,
    /// The pack chosen in the main menu, by its id.
    main_menu_demo: Option<SceneId>,
    /// The main menu's screen: `demos`, `all` or `system`.
    main_menu_view: Option<String>,
    /// The main menu's panel of what the chosen demo shows.
    main_menu_details: Option<bool>,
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
            unknown(&["path", "clip_seconds", "frames", "step_ms"])?;
            let replay = match named.get("clip_seconds") {
                None if named.contains_key("frames") || named.contains_key("step_ms") => {
                    return Err(ApiError::params(
                        "screenshot: `frames` and `step_ms` go with `clip_seconds`",
                    ));
                }
                None => None,
                Some(seconds) => {
                    let clip_seconds = seconds
                        .as_f64()
                        .filter(|seconds| (0.0..=3600.0).contains(seconds))
                        .ok_or_else(|| {
                            ApiError::params(
                                "clip_seconds: seconds into the scene's animation, 0 to 3600",
                            )
                        })? as f32;
                    let step_ms = match named.get("step_ms") {
                        None => REPLAY_STEP_MS,
                        Some(step) => step
                            .as_f64()
                            .filter(|step| (1.0..=100.0).contains(step))
                            .ok_or_else(|| {
                                ApiError::params("step_ms: a frame's length, 1 to 100")
                            })? as f32,
                    };
                    Some(Replay {
                        clip_seconds,
                        frames: count("frames", REPLAY_FRAMES, REPLAY_MAX_FRAMES)? as u32,
                        step_ms,
                    })
                }
            };
            match named.get("path").and_then(Value::as_str) {
                Some(path) if !path.trim().is_empty() => Ok(Request::Screenshot {
                    path: PathBuf::from(path),
                    replay,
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
        Some("scene") => {
            unknown(&["scene", "wait"])?;
            let scene = named
                .get("scene")
                .and_then(Value::as_str)
                .and_then(SceneId::from_name)
                .ok_or_else(|| {
                    let known: Vec<&str> = crate::scenes::all()
                        .into_iter()
                        .map(SceneId::name)
                        .collect();
                    ApiError::params(format!(
                        "scene: a pack's id (installed: {})",
                        known.join(", ")
                    ))
                })?;
            let wait = match named.get("wait") {
                None => true,
                Some(Value::Bool(wait)) => *wait,
                Some(_) => return Err(ApiError::params("wait: true or false")),
            };
            Ok(Request::Scene { scene, wait })
        }
        Some("scenes") => {
            unknown(&[])?;
            Ok(Request::Scenes)
        }
        Some("effects") => {
            if named.is_empty() {
                return Ok(Request::Effects(None));
            }
            // As a manifest's `[effects]`: the same words, the same checks.
            serde_json::from_value::<bevy_render_packs::Effects>(Value::Object(named.clone()))
                .map(|effects| Request::Effects(Some(effects)))
                .map_err(|error| ApiError::params(format!("effects: {error}")))
        }
        Some("layer") => {
            unknown(&["layer", "on"])?;
            match (named.get("layer"), named.get("on")) {
                (None, None) => Ok(Request::Layer(None)),
                (Some(Value::String(layer)), Some(Value::Bool(on))) => {
                    Ok(Request::Layer(Some((layer.clone(), *on))))
                }
                _ => Err(ApiError::params(
                    "layer: `layer` (its id) and `on` (true or false), or nothing to list them",
                )),
            }
        }
        Some("camera") => {
            const KEYS: [&str; 6] = [
                "camera",
                "position",
                "look_at",
                "yaw_deg",
                "pitch_deg",
                "fov_degrees",
            ];
            unknown(&KEYS)?;
            if named.is_empty() {
                return Ok(Request::Camera(None));
            }
            let vec3 = |key: &str| -> Result<Option<Vec3>, ApiError> {
                let Some(value) = named.get(key) else {
                    return Ok(None);
                };
                let parts: Option<Vec<f32>> = value.as_array().map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part.as_f64().map(|n| n as f32))
                        .filter(|n| n.is_finite())
                        .collect()
                });
                match parts {
                    Some(parts) if parts.len() == 3 => {
                        Ok(Some(Vec3::new(parts[0], parts[1], parts[2])))
                    }
                    _ => Err(ApiError::params(format!("{key}: three numbers, [x, y, z]"))),
                }
            };
            let number = |key: &str| -> Result<Option<f32>, ApiError> {
                match named.get(key) {
                    None => Ok(None),
                    Some(value) => value
                        .as_f64()
                        .map(|n| n as f32)
                        .filter(|n| n.is_finite())
                        .map(Some)
                        .ok_or_else(|| ApiError::params(format!("{key}: a number"))),
                }
            };
            let fov_degrees = number("fov_degrees")?;
            if fov_degrees.is_some_and(|fov| !(5.0..=150.0).contains(&fov)) {
                return Err(ApiError::params("fov_degrees: from 5 to 150"));
            }
            let (position, look_at) = (vec3("position")?, vec3("look_at")?);
            let (yaw, pitch) = (number("yaw_deg")?, number("pitch_deg")?);
            let place = match (named.get("camera"), position) {
                (Some(_), Some(_)) => {
                    return Err(ApiError::params(
                        "camera: a static camera, or a position, not both",
                    ));
                }
                (Some(Value::String(name)), None) => {
                    CameraPlace::Preset(PresetAsk::Name(name.clone()))
                }
                (Some(value), None) => match value.as_u64() {
                    Some(index) => CameraPlace::Preset(PresetAsk::Index(index as usize)),
                    None => {
                        return Err(ApiError::params(
                            "camera: a static camera's index or name (demo.scenes lists them)",
                        ));
                    }
                },
                (None, Some(position)) => match (look_at, yaw, pitch) {
                    (Some(look_at), None, None) if look_at.distance(position) > 1e-4 => {
                        CameraPlace::LookAt { position, look_at }
                    }
                    (None, yaw, pitch) if yaw.is_some() || pitch.is_some() => {
                        CameraPlace::Heading {
                            position,
                            yaw_deg: yaw.unwrap_or(0.0),
                            pitch_deg: pitch.unwrap_or(0.0).clamp(-89.9, 89.9),
                        }
                    }
                    _ => {
                        return Err(ApiError::params(
                            "camera: with `position`, give `look_at` (another point) or `yaw_deg` and `pitch_deg`",
                        ));
                    }
                },
                (None, None) if fov_degrees.is_some() => CameraPlace::Stay,
                (None, None) => {
                    return Err(ApiError::params(
                        "camera: `camera` (index or name), or `position` with `look_at` or `yaw_deg`/`pitch_deg`",
                    ));
                }
            };
            Ok(Request::Camera(Some(CameraAsk { place, fov_degrees })))
        }
        Some("sun") => {
            const PLACE: [&str; 2] = ["azimuth_deg", "elevation_deg"];
            const ARC: [&str; 3] = ["time_hours", "orbit_deg", "noon_elevation_deg"];
            unknown(&[PLACE[0], PLACE[1], ARC[0], ARC[1], ARC[2], "swap"])?;
            if named.is_empty() {
                return Ok(Request::Sun(None));
            }
            if let Some(swap) = named.get("swap") {
                return match (swap.as_bool(), named.len()) {
                    (Some(true), 1) => Ok(Request::Sun(Some(SunAsk::Swap))),
                    _ => Err(ApiError::params(
                        "sun: `swap: true` alone changes day to night or back, as N does",
                    )),
                };
            }
            let number = |key: &str, range: std::ops::RangeInclusive<f32>, what: &str| match named
                .get(key)
            {
                None => Ok(None),
                Some(value) => value
                    .as_f64()
                    .map(|n| n as f32)
                    .filter(|n| n.is_finite() && range.contains(n))
                    .map(Some)
                    .ok_or_else(|| ApiError::params(format!("{key}: {what}"))),
            };
            let placed = PLACE.iter().any(|key| named.contains_key(*key));
            let on_arc = ARC.iter().any(|key| named.contains_key(*key));
            if placed && on_arc {
                return Err(ApiError::params(
                    "sun: `azimuth_deg` and `elevation_deg`, or the arc's `time_hours`, `orbit_deg` and `noon_elevation_deg`, not both",
                ));
            }
            if on_arc {
                return Ok(Request::Sun(Some(SunAsk::Arc {
                    time_hours: number("time_hours", 0.0..=24.0, "an hour, 0 to 24")?,
                    orbit_deg: number(
                        "orbit_deg",
                        -360.0..=360.0,
                        "the sun's orbit round the scene in degrees, -360 to 360",
                    )?,
                    noon_elevation_deg: number(
                        "noon_elevation_deg",
                        1.0..=90.0,
                        "the sun's height at noon in degrees, 1 to 90",
                    )?,
                })));
            }
            let degrees = |key: &str, range| number(key, range, "degrees");
            match (
                degrees("azimuth_deg", -3600.0..=3600.0),
                degrees("elevation_deg", -90.0..=90.0),
            ) {
                (Ok(Some(azimuth)), Ok(Some(elevation))) => {
                    Ok(Request::Sun(Some(SunAsk::Place { azimuth, elevation })))
                }
                _ => Err(ApiError::params(
                    "sun: `azimuth_deg` and `elevation_deg` (-90 to 90, above the horizon is positive)",
                )),
            }
        }
        Some("water") => {
            if named.is_empty() {
                return Ok(Request::Water(None));
            }
            // As a manifest's `[[water]]`: the same words, the same checks.
            serde_json::from_value::<WaterAsk>(Value::Object(named.clone()))
                .map_err(|error| error.to_string())
                .and_then(|ask| ask.check().map(|()| ask))
                .map(|ask| Request::Water(Some(ask)))
                .map_err(|error| ApiError::params(format!("water: {error}")))
        }
        Some("fire") => {
            if named.is_empty() {
                return Ok(Request::Fire(None));
            }
            serde_json::from_value::<FireAsk>(Value::Object(named.clone()))
                .map_err(|error| error.to_string())
                .and_then(|ask| ask.fire().map(|_| ask))
                .and_then(|ask| {
                    if ask.clear || ask.kind.is_some() {
                        Ok(ask)
                    } else {
                        Err("`clear: true`, or a `kind` and a `position` to light one".into())
                    }
                })
                .map(|ask| Request::Fire(Some(ask)))
                .map_err(|error| ApiError::params(format!("fire: {error}")))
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

/// The keys `demo.set` takes besides a plan's and the menu rows'.
const OWN_KEYS: [&str; 6] = [
    "reflection_resolution",
    "menu_bar",
    "main_menu",
    "main_menu_demo",
    "main_menu_view",
    "main_menu_details",
];

/// Reads a `demo.set`: a plan's keys and values (`docs/capture-plan.md`),
/// the menu's rows (`settings::parse_row`), the reflection resolution, the
/// menu bar and the main menu's keys.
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
        } else if key == "main_menu_demo" {
            set.main_menu_demo = Some(SceneId::from_name(&text).ok_or_else(|| {
                ApiError::params(format!("main_menu_demo: no pack `{text}` is known"))
            })?);
        } else if key == "main_menu_view" {
            if !["demos", "all", "system"].contains(&text.as_str()) {
                return Err(ApiError::params(format!(
                    "unknown main_menu_view `{text}` (known: demos, all, system)"
                )));
            }
            set.main_menu_view = Some(text);
        } else if key == "main_menu_details" {
            set.main_menu_details = Some(flag(&text).ok_or_else(|| {
                ApiError::params(format!(
                    "unknown main_menu_details `{text}` (known: on, off)"
                ))
            })?);
        } else if key == "main_menu" {
            set.main_menu = Some(flag(&text).ok_or_else(|| {
                ApiError::params(format!("unknown main_menu `{text}` (known: on, off)"))
            })?);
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
        /// The exposure as it was before a replayed picture, to be put
        /// back once the picture is in.
        exposure: HeldExposure,
    },
    /// The frames before a replayed picture; `clock` is what time went by
    /// before, to be put back. The exposure is held for them
    /// ([`hold_exposure`]).
    Replay {
        path: PathBuf,
        exposure: HeldExposure,
        /// Where the animation is put, in the first of the fixed frames:
        /// the frame the request came in had a length of its own.
        seek: Option<f32>,
        frames_left: u32,
        clock: bevy::time::TimeUpdateStrategy,
    },
    Measure {
        wanted: u32,
        frames: Vec<f32>,
        /// The first frame's time is the one before measuring started.
        started: bool,
    },
    /// The scene is being changed; answered when it is ready to render (or,
    /// without `wait`, once the change is made).
    Scene {
        scene: SceneId,
        wait: bool,
        asked: Instant,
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
    selected_scene: Res<'w, SelectedScene>,
    main_menu: Option<Res<'w, crate::main_menu::MainMenu>>,
    light: Light<'w, 's>,
    view: Query<'w, 's, (&'static Transform, &'static Projection), MainView>,
    camera_mode: Option<Res<'w, crate::CameraMode>>,
    #[cfg(feature = "upscaling")]
    upscaler_exposure:
        Query<'w, 's, &'static bevy_render_targets::bevy_upscalers::UpscalingExposure, MainView>,
}

/// What lights the picture and what exposes it: the `lighting` of a report.
#[derive(SystemParam)]
#[allow(clippy::type_complexity)]
struct Light<'w, 's> {
    suns: Query<'w, 's, &'static DirectionalLight, With<crate::SunLight>>,
    atmospheres: Query<'w, 's, (), With<bevy::light::Atmosphere>>,
    ambient: Query<
        'w,
        's,
        (
            Option<&'static bevy::light::AtmosphereEnvironmentMapLight>,
            Option<&'static EnvironmentMapLight>,
            Has<bevy::post_process::auto_exposure::AutoExposure>,
        ),
        MainView,
    >,
    readings: Option<Res<'w, bevy::post_process::auto_exposure::AutoExposureReadings>>,
    weather: Option<Res<'w, bevy_render_weather::Weather>>,
    cover: Query<'w, 's, &'static DirectionalLight, With<bevy_render_weather::RainCover>>,
    shelter: Query<'w, 's, &'static bevy_render_weather::Shelter, MainView>,
}

impl Light<'_, '_> {
    /// The sun, the sky's part in the light, and what auto exposure measured
    /// and did about it, for the camera `camera`.
    fn report(&self, camera: Option<Entity>) -> Value {
        let mut report = Map::new();
        if let Ok(sun) = self.suns.single() {
            let color = sun.color.to_linear();
            report.insert(
                "sun".into(),
                json!({
                    "illuminance_lux": round3(sun.illuminance),
                    "color": [round3(color.red), round3(color.green), round3(color.blue)],
                    "shadows": sun.shadow_maps_enabled,
                }),
            );
        }
        report.insert("atmospheres".into(), self.atmospheres.iter().count().into());
        if let Ok((sky, map, auto_exposure)) = self.ambient.single() {
            report.insert(
                "sky_light_intensity".into(),
                sky.map(|sky| round3(sky.intensity)).into(),
            );
            report.insert(
                "environment_map_intensity".into(),
                map.map(|map| round3(map.intensity)).into(),
            );
            let reading = camera
                .filter(|_| auto_exposure)
                .and_then(|camera| self.readings.as_deref()?.reading(camera));
            report.insert(
                "auto_exposure".into(),
                match reading {
                    // Stops added to the camera's exposure: where it is, where
                    // it is heading, and the brightness it measured.
                    Some(reading) => json!({
                        "on": true,
                        "stops": round3(reading.stops),
                        "target_stops": round3(reading.target_stops),
                        "measured_log2": round3(reading.mean_log_luminance),
                    }),
                    None => json!({ "on": auto_exposure }),
                },
            );
        }
        // The weather as it is this frame, in its own numbers: what a
        // picture of rain or of a flash is checked against.
        if let Some(weather) = self.weather.as_deref() {
            let now = weather.conditions();
            report.insert(
                "weather".into(),
                json!({
                    "kind": weather.kind().map(|kind| kind.name()),
                    "settled": weather.settled(),
                    "cloud_cover": round3(now.cloud_cover),
                    "rain": round3(now.rain),
                    "visibility_m": if now.visibility.is_finite() {
                        json!(round3(now.visibility))
                    } else {
                        Value::Null
                    },
                    "wind_m_s": round3(now.wind),
                    "lightning_per_minute": round3(now.lightning),
                    "wetness": round3(weather.wetness()),
                    // 0 to 1; a stroke is over in a tenth of a second, so
                    // the count is what says there was one.
                    "flash": round3(weather.flash()),
                    "flashes": weather.flashes(),
                    // The light that carries the flash and keeps rain out
                    // from under roofs: there while it rains.
                    "cover_light_lux": self.cover.single().ok().map(|light| round3(light.illuminance)),
                    "shelter": self.shelter.single().ok().map(|shelter| round3(shelter.sheltered())),
                }),
            );
        }
        Value::Object(report)
    }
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
        // A layer that is loaded when first switched on is not the scene's
        // readiness to wait for, but the picture is not whole without it.
        let layers = crate::scenes::layers_loading();
        if ready && layers > 0 {
            return Some(format!(
                "a layer of the scene is still loading ({layers} file{}); demo.settle waits for it",
                if layers == 1 { "" } else { "s" }
            ));
        }
        (!ready).then(|| {
            format!(
                "the scene is not ready to render yet (waiting for {}); demo.settle waits for it",
                self.readiness.pending_text()
            )
        })
    }

    fn timed_out(&self) -> bool {
        self.readiness.timed_out()
    }

    /// What the demo runs, as a capture line has it, with the frame-time
    /// statistics over `frames`, and the dev API's own fields: the settings
    /// by `demo.set`'s keys, the process's memory, the pipelines, the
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
        report.insert("scene".into(), self.selected_scene.0.label().into());
        report.insert(
            "camera_name".into(),
            crate::scenes::camera_name(shown).into(),
        );
        // Where the view is and through what lens: `camera_name` is the
        // static camera last gone to, and the view may have left it or have
        // another field of view, which changes what a scene draws.
        if let Ok((transform, projection)) = self.view.single() {
            let forward = transform.forward().as_vec3();
            let mut view = Map::new();
            view.insert("position".into(), vec3_json(transform.translation));
            view.insert(
                "yaw_deg".into(),
                round3(forward.x.atan2(-forward.z).to_degrees().rem_euclid(360.0)).into(),
            );
            view.insert(
                "pitch_deg".into(),
                round3(forward.y.clamp(-1.0, 1.0).asin().to_degrees()).into(),
            );
            if let Projection::Perspective(perspective) = projection {
                view.insert(
                    "fov_degrees".into(),
                    round3(perspective.fov.to_degrees()).into(),
                );
            }
            if let Some(mode) = self.camera_mode.as_deref() {
                view.insert(
                    "mode".into(),
                    format!("{mode:?}").to_ascii_lowercase().into(),
                );
            }
            report.insert("view".into(), Value::Object(view));
        }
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
        // What the upscaler is told the picture is multiplied by before it is
        // shown (auto exposure's part of it).
        #[cfg(feature = "upscaling")]
        if let Ok(exposure) = self.upscaler_exposure.single() {
            report.insert("upscaler_exposure".into(), round3(exposure.0).into());
        }
        report.insert(
            "lighting".into(),
            self.light.report(camera.map(|(entity, ..)| entity)),
        );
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

    /// The settings, by `demo.set`'s keys: what is asked for, which the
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
        if let Some(main_menu) = self.main_menu.as_deref() {
            put(
                "main_menu",
                if main_menu.is_open() { "on" } else { "off" }.into(),
            );
            put("main_menu_demo", main_menu.chosen().name().into());
            put("main_menu_view", main_menu.view_name().into());
            put(
                "main_menu_details",
                if main_menu.details() { "on" } else { "off" }.into(),
            );
        }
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
        let mut report = look.report(label, frames, cpu_phases, rows);
        // What is in the world: a scene or a layer that left entities behind
        // shows here before it shows in the frame time.
        if let Value::Object(report) = &mut report {
            let meshes = world.query::<&Mesh3d>().iter(world).count();
            let lights = world.query::<&PointLight>().iter(world).count();
            report.insert("meshes".into(), meshes.into());
            report.insert("point_lights".into(), lights.into());
            // The scatter, with the detail it is drawn at: two measurements
            // of a scene with scatter compare only at the same detail.
            let stats = world
                .get_resource::<bevy_render_scatter::ScatterStats>()
                .copied();
            let detail = world
                .get_resource::<bevy_render_scatter::ScatterDetail>()
                .copied();
            if let (Some(stats), Some(detail)) = (stats, detail)
                && stats.copies > 0
            {
                report.insert(
                    "scatter".into(),
                    json!({
                        "detail": bevy_render_scatter::DetailPreset::of(&detail)
                            .map_or("custom", |preset| preset.label())
                            .to_ascii_lowercase(),
                        "triangles_per_pixel": detail.triangles_per_pixel,
                        "copies": stats.copies,
                        "drawn": stats.drawn,
                        "entities": stats.entities,
                        "triangles": stats.triangles,
                        // Under 1: the rule came to more than the detail's
                        // most triangles or entities and was scaled to fit.
                        "scale": stats.scale,
                        "left_out": stats.beyond,
                        "waiting": stats.waiting,
                    }),
                );
            }
        }
        Ok(report)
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
        Request::Screenshot { path, replay } => {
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
            if let Some(replay) = replay {
                if seek_scene_animations(world, replay.clip_seconds) == 0 {
                    return answer_now(
                        reply,
                        Err(ApiError::cannot(
                            "clip_seconds: nothing in the shown scene is playing an animation",
                        )),
                    );
                }
                let step = Duration::from_secs_f32(replay.step_ms / 1000.0);
                let clock = std::mem::replace(
                    &mut *world.resource_mut::<bevy::time::TimeUpdateStrategy>(),
                    bevy::time::TimeUpdateStrategy::ManualDuration(step),
                );
                let exposure = hold_exposure(world);
                Work::Replay {
                    path,
                    exposure,
                    seek: Some(replay.clip_seconds),
                    frames_left: replay.frames,
                    clock,
                }
            } else {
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
                    exposure: HeldExposure::default(),
                }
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
        Request::Scene { scene, wait } => {
            world.resource_mut::<SceneChangeRequest>().0 = Some(scene);
            info!("dev API: switching to {}", scene.label());
            Work::Scene {
                scene,
                wait,
                asked: now,
            }
        }
        Request::Scenes => return answer_now(reply, Ok(scenes_json(world))),
        Request::Effects(ask) => {
            if let Some(effects) = ask {
                world.insert_resource(crate::scenes::SceneEffects(
                    bevy_render_targets::dress::camera_effects(&effects),
                ));
            }
            let now = world
                .get_resource::<crate::scenes::SceneEffects>()
                .cloned()
                .unwrap_or_default();
            return answer_now(reply, Ok(effects_json(&now.0)));
        }
        Request::Layer(ask) => {
            if let Some((id, on)) = ask {
                let Some(index) = crate::scenes::layer_index(&id) else {
                    let known: Vec<&str> = crate::scenes::layers()
                        .iter()
                        .map(|layer| layer.id)
                        .collect();
                    return answer_now(
                        reply,
                        Err(ApiError::cannot(format!(
                            "the shown scene has no layer `{id}` (it has: {})",
                            if known.is_empty() {
                                "none".to_string()
                            } else {
                                known.join(", ")
                            }
                        ))),
                    );
                };
                crate::scenes::set_layer(index, Some(on));
            }
            return answer_now(reply, Ok(layers_json()));
        }
        Request::Camera(ask) => {
            let result = match ask {
                None => camera_json(world),
                Some(ask) => place_camera(world, &ask).and_then(|()| camera_json(world)),
            };
            return answer_now(reply, result);
        }
        Request::Sun(ask) => {
            let placed = match ask {
                None => None,
                Some(SunAsk::Place { azimuth, elevation }) => {
                    place_sun(world, azimuth, elevation);
                    Some((azimuth, elevation))
                }
                Some(SunAsk::Arc {
                    time_hours,
                    orbit_deg,
                    noon_elevation_deg,
                }) => Some(sun_on_arc(
                    world,
                    time_hours,
                    orbit_deg,
                    noon_elevation_deg,
                )),
                Some(SunAsk::Swap) => {
                    world.resource_mut::<crate::DayNight>().request =
                        Some(crate::SkyRequest::Swap);
                    None
                }
            };
            return answer_now(reply, Ok(sun_json(world, placed)));
        }
        Request::Water(ask) => {
            let mut waters =
                world.query_filtered::<&mut bevy_water2::Water, Without<bevy_water2::Fills>>();
            if let Some(ask) = ask {
                if waters.iter(world).next().is_none() {
                    return answer_now(
                        reply,
                        Err(ApiError::cannot(
                            "the shown scene has no water (a sheet that does not fill)",
                        )),
                    );
                }
                for mut water in waters.iter_mut(world) {
                    ask.apply(&mut water);
                }
            }
            return answer_now(reply, Ok(water_json(world)));
        }
        Request::Fire(ask) => {
            if let Some(ask) = ask {
                if ask.clear {
                    let mut fires =
                        world.query_filtered::<Entity, With<bevy_render_fire::Fire>>();
                    let out: Vec<Entity> = fires.iter(world).collect();
                    for entity in out {
                        world.entity_mut(entity).despawn();
                    }
                }
                if let Ok(Some(fire)) = ask.fire() {
                    let mut commands = world.commands();
                    let entity = bevy_render_targets::dress::spawn_fire(&mut commands, &fire);
                    commands.entity(entity).insert(crate::scenes::SceneRoot);
                    world.flush();
                }
            }
            return answer_now(reply, Ok(fire_json(world)));
        }
    };
    Some(Job {
        method,
        reply,
        work,
    })
}

/// A replayed picture's frames, where the request names none: a second of
/// them, which is more than any upscaler here looks back over.
const REPLAY_FRAMES: u64 = 60;
const REPLAY_MAX_FRAMES: u64 = 3600;
/// And how long each is: a sixtieth of a second.
const REPLAY_STEP_MS: f32 = 1000.0 / 60.0;

/// What a replayed picture changed of the exposure, to be put back.
#[derive(Default)]
struct HeldExposure {
    auto_exposure: Option<bool>,
    /// The camera's exposure and the hold on it, as they were.
    camera: Option<(f32, Option<f32>)>,
}

/// Holds the picture at the exposure it is shown at, for a replayed picture.
///
/// Auto exposure goes off, and what it was heading for goes into the
/// camera's exposure: the same picture a player has once it has settled,
/// and the same in every run. Left running it is still on its way from
/// wherever the last view left it (the test machines' first pairs were a stop
/// apart); simply off, the picture is as many stops away from the one that
/// is shown as auto exposure adds, which is another picture to an upscaler
/// (1.2 stops brighter on the Proving Ground's carts, where XeSS then leaves
/// an outline it does not leave in play).
fn hold_exposure(world: &mut World) -> HeldExposure {
    let Some(mut knobs) = world.get_resource_mut::<PerfKnobs>() else {
        return HeldExposure::default();
    };
    let was_on = std::mem::replace(&mut knobs.auto_exposure, false);
    let mut held = HeldExposure {
        auto_exposure: Some(was_on),
        camera: None,
    };
    let mut cameras = world.query_filtered::<(Entity, &Exposure), MainView>();
    let Ok((camera, exposure)) = cameras.single(world) else {
        return held;
    };
    let ev100 = exposure.ev100;
    let stops = world
        .get_resource::<bevy::post_process::auto_exposure::AutoExposureReadings>()
        .filter(|_| was_on)
        .and_then(|readings| readings.reading(camera))
        .map(|reading| reading.target_stops)
        .filter(|stops| stops.is_finite());
    if let Some(stops) = stops {
        // Auto exposure adds `stops` to the picture: the same picture with a
        // camera exposure that many stops lower.
        let shown = ev100 - stops;
        let before = world
            .get_resource_mut::<crate::ExposureHold>()
            .map(|mut hold| hold.0.replace(shown));
        if let Some(before) = before
            && let Some(mut exposure) = world.get_mut::<Exposure>(camera)
        {
            exposure.ev100 = shown;
            held.camera = Some((ev100, before));
        }
    }
    held
}

/// Lets go of what [`hold_exposure`] held.
fn release_exposure(world: &mut World, held: HeldExposure) {
    if let Some((ev100, hold)) = held.camera {
        if let Some(mut held) = world.get_resource_mut::<crate::ExposureHold>() {
            held.0 = hold;
        }
        let mut cameras = world.query_filtered::<&mut Exposure, MainView>();
        if let Ok(mut exposure) = cameras.single_mut(world) {
            exposure.ev100 = ev100;
        }
    }
    if let (Some(was), Some(mut knobs)) =
        (held.auto_exposure, world.get_resource_mut::<PerfKnobs>())
    {
        knobs.auto_exposure = was;
    }
}

/// Puts every animation that is playing at `seconds` into its clip, and
/// every geometry cache at `seconds` into itself. How many players that
/// was.
fn seek_scene_animations(world: &mut World, seconds: f32) -> usize {
    let mut players = world.query::<&mut AnimationPlayer>();
    let mut sought = 0;
    for mut player in players.iter_mut(world) {
        let mut any = false;
        for (_, playing) in player.playing_animations_mut() {
            playing.seek_to(seconds);
            any = true;
        }
        sought += usize::from(any);
    }
    let mut caches = world.query::<&mut bevy_render_geometry_cache::GeometryCachePlayer>();
    for mut cache in caches.iter_mut(world) {
        cache.time = seconds;
        sought += 1;
    }
    sought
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
        Work::Scene { scene, wait, asked } => 'scene: {
            // A pack that is not here is downloaded first; that failing is the
            // answer. Without `wait`, that it has begun is.
            match scene.state() {
                crate::scenes::PackState::Failed(why) => {
                    break 'scene Err(ApiError::cannot(format!(
                        "{} could not be installed: {why}",
                        scene.label()
                    )));
                }
                crate::scenes::PackState::Installing { .. } if !*wait => {
                    break 'scene Ok(json!({
                        "scene": scene.name(),
                        "label": scene.label(),
                        "ready": false,
                        "pack": pack_state_json(*scene),
                    }));
                }
                _ => {}
            }
            // The change is made in `Update` of the frame it was asked in.
            let pending = world.resource::<SceneChangeRequest>().0.is_some()
                || world.resource::<SelectedScene>().0 != *scene;
            if pending {
                return Some(job);
            }
            let (timed_out, not_ready) = match access.look.get(world) {
                Ok(look) => (look.timed_out(), look.not_ready()),
                Err(error) => (false, Some(error.to_string())),
            };
            if timed_out {
                Err(ApiError::cannot(not_ready.unwrap_or_default()))
            } else if *wait && not_ready.is_some() {
                return Some(job);
            } else {
                let seconds = round3((now - *asked).as_secs_f32());
                let cameras: Vec<Value> = scene
                    .cameras()
                    .iter()
                    .map(|camera| camera.name.into())
                    .collect();
                Ok(json!({
                    "scene": scene.name(),
                    "label": scene.label(),
                    "ready": not_ready.is_none(),
                    "seconds": seconds,
                    "cameras": cameras,
                }))
            }
        }
        Work::Replay {
            path,
            exposure,
            seek,
            frames_left,
            clock,
        } => {
            if let Some(seconds) = seek.take() {
                seek_scene_animations(world, seconds);
                return Some(job);
            }
            *frames_left = frames_left.saturating_sub(1);
            if *frames_left > 0 {
                return Some(job);
            }
            // The picture is of this frame, the last of the fixed ones; time
            // goes as it did from the next.
            let path = std::mem::take(path);
            let exposure = std::mem::take(exposure);
            *world.resource_mut::<bevy::time::TimeUpdateStrategy>() = std::mem::take(clock);
            let Ok(mut act) = access.act.get_mut(world) else {
                release_exposure(world, exposure);
                (job.reply)(Err(ApiError::cannot("there is no window")));
                return None;
            };
            let (saved, luma) = take_screenshot(&mut act.commands, path.clone());
            access.act.apply(world);
            job.work = Work::Screenshot {
                path,
                saved,
                luma,
                until: now + SCREENSHOT_WAIT,
                exposure,
            };
            return Some(job);
        }
        Work::Screenshot {
            path,
            saved,
            luma,
            until,
            exposure,
        } => {
            let written = saved.load(Ordering::Acquire) && path.is_file();
            if !written && now < *until {
                return Some(job);
            }
            release_exposure(world, std::mem::take(exposure));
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

/// The shown scene's layers and whether each is on.
fn layers_json() -> Value {
    let layers: Vec<Value> = crate::scenes::layers()
        .iter()
        .map(|layer| {
            let mut entry = json!({
                "id": layer.id,
                "name": layer.name,
                "on": layer.on,
                "offered": layer.offered(),
            });
            // The dev API switches it on all the same: that is how it is
            // tested where the menus do not offer it.
            if !layer.offered() {
                entry["not_offered"] = layer.not_offered().into();
            }
            entry
        })
        .collect();
    json!({ "layers": layers })
}

/// A pack's state: `ready`, or how far it is from it.
fn pack_state_json(scene: SceneId) -> Value {
    use crate::scenes::PackState;
    let state = scene.state();
    match &state {
        PackState::Ready => json!({ "state": state.name() }),
        PackState::Available { bytes } => json!({ "state": state.name(), "download_bytes": bytes }),
        PackState::Installing { fraction, stage } => json!({
            "state": state.name(),
            "progress": round3(*fraction),
            "stage": stage,
        }),
        PackState::Failed(why) => json!({ "state": state.name(), "error": why }),
    }
}

fn vec3_json(v: Vec3) -> Value {
    json!([round3(v.x), round3(v.y), round3(v.z)])
}

/// The scenes, and each one's static cameras.
fn scenes_json(world: &World) -> Value {
    let shown = world.resource::<SelectedScene>().0;
    let scenes: Vec<Value> = crate::scenes::all()
        .iter()
        .map(|scene| {
            let cameras: Vec<Value> = scene
                .cameras()
                .iter()
                .enumerate()
                .map(|(index, camera)| {
                    json!({
                        "index": index,
                        "name": camera.name,
                        "position": vec3_json(camera.transform.translation),
                        "forward": vec3_json(camera.transform.forward().as_vec3()),
                    })
                })
                .collect();
            json!({
                "scene": scene.name(),
                "label": scene.label(),
                "origin": scene.origin(),
                "state": pack_state_json(*scene),
                "fit": scene.fit().name(),
                "textures": scene
                    .reduced_to()
                    .map_or("as published".to_string(), |size| format!("reduced to {size}")),
                "shown": *scene == shown,
                "cameras": cameras,
            })
        })
        .collect();
    json!({ "shown": shown.name(), "scenes": scenes })
}

/// The view's pose, as `demo.camera` takes it.
fn camera_json(world: &mut World) -> Result<Value, ApiError> {
    let shown = world.resource::<ShownCamera>().0;
    let mode = *world.resource::<crate::CameraMode>();
    let scene = world.resource::<SelectedScene>().0;
    let mut views = world.query_filtered::<(&Transform, &Projection), MainView>();
    let Ok((transform, projection)) = views.single(world) else {
        return Err(ApiError::cannot("there is no view yet"));
    };
    let forward = transform.forward().as_vec3();
    let on_preset = scene
        .cameras()
        .get(shown)
        .filter(|camera| camera.transform.translation.distance(transform.translation) < 1e-3)
        .map(|camera| camera.name);
    let (fov, near, far) = match projection {
        Projection::Perspective(perspective) => (
            Some(round3(perspective.fov.to_degrees())),
            Some(perspective.near),
            Some(perspective.far),
        ),
        _ => (None, None, None),
    };
    Ok(json!({
        "scene": scene.name(),
        "position": vec3_json(transform.translation),
        "forward": vec3_json(forward),
        "yaw_deg": round3(forward.x.atan2(-forward.z).to_degrees().rem_euclid(360.0)),
        "pitch_deg": round3(forward.y.clamp(-1.0, 1.0).asin().to_degrees()),
        "fov_degrees": fov,
        "near": near,
        "far": far,
        "mode": format!("{mode:?}").to_ascii_lowercase(),
        "camera": on_preset.map(|_| shown),
        "camera_name": on_preset,
    }))
}

/// Puts the view where `ask` says, as a static camera does: the view jumps,
/// temporal history is cut, and free movement stops.
fn place_camera(world: &mut World, ask: &CameraAsk) -> Result<(), ApiError> {
    let scene = world.resource::<SelectedScene>().0;
    let cameras = scene.cameras();
    let (wanted, preset) = match &ask.place {
        CameraPlace::Preset(preset) => {
            let index = match preset {
                PresetAsk::Index(index) => Some(*index).filter(|index| *index < cameras.len()),
                PresetAsk::Name(name) => cameras
                    .iter()
                    .position(|camera| camera.name.eq_ignore_ascii_case(name)),
            };
            let Some(index) = index else {
                let names: Vec<&str> = cameras.iter().map(|camera| camera.name).collect();
                return Err(ApiError::cannot(format!(
                    "{} has no such camera; it has {}",
                    scene.label(),
                    names.join(", ")
                )));
            };
            (Some(cameras[index].transform), Some(index))
        }
        CameraPlace::LookAt { position, look_at } => {
            // Straight up or down has no heading: take the world's Z as up.
            let direction = (*look_at - *position).normalize();
            let up = if direction.y.abs() > 0.999 {
                Vec3::Z
            } else {
                Vec3::Y
            };
            (
                Some(Transform::from_translation(*position).looking_at(*look_at, up)),
                None,
            )
        }
        CameraPlace::Heading {
            position,
            yaw_deg,
            pitch_deg,
        } => {
            let (yaw, pitch) = (yaw_deg.to_radians(), pitch_deg.to_radians());
            let direction = Vec3::new(
                pitch.cos() * yaw.sin(),
                pitch.sin(),
                -pitch.cos() * yaw.cos(),
            );
            (
                Some(Transform::from_translation(*position).looking_to(direction, Vec3::Y)),
                None,
            )
        }
        CameraPlace::Stay => (None, None),
    };
    let mut views = world.query_filtered::<(
        Entity,
        &mut Transform,
        &mut Projection,
        &mut bevy::camera_controller::free_camera::FreeCameraState,
    ), MainView>();
    let Ok((entity, mut transform, mut projection, mut free_camera)) = views.single_mut(world)
    else {
        return Err(ApiError::cannot("there is no view yet"));
    };
    if let Some(wanted) = wanted {
        *transform = wanted;
        free_camera.enabled = false;
        free_camera.velocity = Vec3::ZERO;
    }
    if let (Some(fov), Projection::Perspective(perspective)) =
        (ask.fov_degrees, projection.as_mut())
    {
        perspective.fov = fov.to_radians();
    }
    // A jump: the upscaler or TAA must not blend the old view in.
    world
        .entity_mut(entity)
        .insert(bevy_render_targets::CameraCut);
    if wanted.is_some() {
        *world.resource_mut::<crate::CameraMode>() = crate::CameraMode::Static;
    }
    if let Some(index) = preset {
        world.resource_mut::<ShownCamera>().0 = index;
    }
    Ok(())
}

/// Places the sun by hand, as the menu's two sliders do: the clock stops,
/// and its arc is put through the sun.
fn place_sun(world: &mut World, azimuth: f32, elevation: f32) {
    {
        let mut lighting = world.resource_mut::<crate::settings::LightingState>();
        lighting.azimuth_deg = azimuth;
        lighting.elevation_deg = elevation;
    }
    {
        let mut sky = world.resource_mut::<crate::DayNight>();
        sky.enabled = false;
        sky.adopt(azimuth, elevation);
    }
    turn_lights(world, azimuth, elevation);
}

/// Moves the sun along the scene's arc, as the Time of day, Sun orbit and
/// Noon elevation sliders do: an hour holds the clock there (the sun's
/// strength, the exposure and the lamps follow, as at that hour of the day
/// cycle); an orbit swings the sun round the scene at its hour, and a noon
/// height raises the arc. The answer is where the sun is now.
fn sun_on_arc(
    world: &mut World,
    time_hours: Option<f32>,
    orbit_deg: Option<f32>,
    noon_elevation_deg: Option<f32>,
) -> (f32, f32) {
    let ev = {
        let mut cameras = world.query_filtered::<&Exposure, MainView>();
        cameras.single(world).map(|exposure| exposure.ev100).ok()
    };
    let lit_high = world
        .resource::<crate::settings::LightingState>()
        .elevation_deg
        > 15.0;
    let (azimuth, elevation, held) = {
        let mut sky = world.resource_mut::<crate::DayNight>();
        if let Some(orbit) = orbit_deg {
            sky.set_orbit(orbit);
        }
        if let Some(noon) = noon_elevation_deg {
            sky.peak_elevation = noon;
        }
        if let Some(hours) = time_hours {
            // As the Day cycle row does when it takes over from the
            // sliders: the daylight keeps the exposure it had.
            if !sky.enabled
                && lit_high
                && let Some(ev) = ev
            {
                sky.day_ev = ev;
            }
            sky.enabled = true;
            sky.running = false;
            sky.swap = None;
            sky.time_hours = hours.rem_euclid(24.0);
        }
        let (azimuth, elevation) = sky.sun_at(sky.time_hours);
        (azimuth, elevation, sky.enabled)
    };
    {
        let mut lighting = world.resource_mut::<crate::settings::LightingState>();
        lighting.azimuth_deg = azimuth;
        lighting.elevation_deg = elevation;
    }
    turn_lights(world, azimuth, elevation);
    // The clock sets the sun's strength next frame; set now, the answer
    // says what it will be.
    if held {
        let lux = world
            .get_resource::<crate::cli::Cli>()
            .map_or(100_000.0, crate::cli::Cli::sun);
        let strength = crate::sun_strength(elevation.to_radians().sin());
        let mut suns = world.query_filtered::<&mut DirectionalLight, With<crate::SunLight>>();
        for mut light in suns.iter_mut(world) {
            light.illuminance = lux * strength;
        }
    }
    (azimuth, elevation)
}

/// Turns the sun's and the moon's lights to the sun at `azimuth` and
/// `elevation`.
fn turn_lights(world: &mut World, azimuth: f32, elevation: f32) {
    let mut suns = world.query_filtered::<&mut Transform, With<crate::SunLight>>();
    for mut transform in suns.iter_mut(world) {
        *transform = crate::settings::sun_transform(azimuth, elevation);
    }
    let mut moons = world.query_filtered::<&mut Transform, With<crate::MoonLight>>();
    for mut transform in moons.iter_mut(world) {
        *transform = crate::settings::sun_transform(azimuth + 180.0, -elevation);
    }
}

/// Where the sun is, in the menu's degrees, and whether the clock moves it.
/// `placed` is where this request just put it: the light's transform is the
/// new one, but what it has moved to is known to the world a frame later.
fn sun_json(world: &mut World, placed: Option<(f32, f32)>) -> Value {
    let day_night = *world.resource::<crate::DayNight>();
    let mut suns =
        world.query_filtered::<(&GlobalTransform, &DirectionalLight), With<crate::SunLight>>();
    let Ok((transform, light)) = suns.single(world) else {
        return json!({ "sun": Value::Null });
    };
    // A directional light shines along its forward axis: the sun is behind.
    let towards = transform.back().as_vec3();
    let (azimuth, elevation) = placed.unwrap_or((
        towards.x.atan2(towards.z).to_degrees(),
        towards.y.clamp(-1.0, 1.0).asin().to_degrees(),
    ));
    json!({
        "azimuth_deg": round3(azimuth.rem_euclid(360.0)),
        "elevation_deg": round3(elevation),
        "illuminance_lux": round3(light.illuminance),
        "clock": day_night.enabled && day_night.running,
        "held": day_night.enabled && !day_night.running,
        "time_hours": round3(day_night.time_hours),
        "orbit_deg": round3(day_night.orbit_deg),
        "noon_elevation_deg": round3(day_night.peak_elevation),
        "swap_progress": day_night.swap.map(|swap| round3(swap.progress())),
        "night": {
            "azimuth_deg": round3(day_night.night_sun().0),
            "elevation_deg": round3(day_night.night_sun().1),
            "seconds": round3(day_night.night.seconds),
            "clouds_faster": round3(day_night.night.clouds_faster),
        },
    })
}

/// The shown scene's water, in the words of a manifest's `[[water]]`: the
/// first sheet that does not fill, and how many there are.
/// The shown scene's fires, in the words of a manifest's `[[fire]]`.
fn fire_json(world: &mut World) -> Value {
    let mut fires = world.query::<(&bevy_render_fire::Fire, &Transform, Option<&Name>)>();
    let list: Vec<Value> = fires
        .iter(world)
        .map(|(fire, transform, name)| {
            json!({
                "name": name.map(|name| name.as_str().to_string()),
                "kind": fire.kind.name(),
                "position": transform.translation.to_array().map(round3),
                "scale": round3(fire.scale),
                "brightness": round3(fire.brightness),
                "light": fire.light,
                "smoke": fire.smoke,
                "fuel": fire.fuel,
                "wind": fire.wind.to_array().map(round3),
            })
        })
        .collect();
    json!({ "count": list.len(), "fires": list })
}

fn water_json(world: &mut World) -> Value {
    let mut waters = world.query_filtered::<&bevy_water2::Water, Without<bevy_water2::Fills>>();
    let sheets = waters.iter(world).count();
    let Some(water) = waters.iter(world).next() else {
        return json!({ "sheets": 0 });
    };
    let color = water.color.to_srgba();
    let srgb = |color: Color| {
        let color = color.to_srgba();
        [round3(color.red), round3(color.green), round3(color.blue)]
    };
    let mut answer = json!({
        "sheets": sheets,
        "size": [round3(water.size.x), round3(water.size.y)],
        "foam": round3(water.foam),
        "reflect": water.reflect,
        "reflection": round3(water.reflection),
        "edge_foam": round3(water.edge_foam),
        "edge_foam_depth": round3(water.edge_foam_depth),
        "shore_foam": round3(water.shore_foam),
        "waves": round3(water.waves),
        "wave_length": round3(water.wave_length),
        "swell": round3(water.swell),
        "swell_length": round3(water.swell_length),
        "swell_towards": [round3(water.swell_towards.x), round3(water.swell_towards.y)],
        "chop": round3(water.chop),
        "clarity": round3(water.clarity),
        "pace": round3(water.pace),
        "color": [round3(color.red), round3(color.green), round3(color.blue)],
        "flow": [round3(water.flow.x), round3(water.flow.y)],
        "shore": water.shore,
        "endless": water.endless,
        "rain": round3(water.rain),
    });
    // Its liquid (in a second object: one macro call for all of it is too deep).
    let liquid = json!({
        "roughness": round3(water.roughness),
        "ior": round3(water.ior),
        "viscosity": round3(water.viscosity),
        "foam_color": srgb(water.foam_color),
        "glow": round3(water.glow),
        "glow_color": srgb(water.glow_color),
        "temperature": round3(water.temperature),
        "crust": round3(water.crust),
        "crust_size": round3(water.crust_size),
        "crust_color": srgb(water.crust_color),
        "bubbles": round3(water.bubbles),
        "bubble_size": round3(water.bubble_size),
        "shimmer": round3(water.shimmer),
        "shallow_color": srgb(water.shallow_color.unwrap_or(water.color)),
        "silt": round3(water.silt),
        "sheen": round3(water.sheen),
        "metallic": round3(water.metallic),
        "rim": round3(water.rim),
        "rim_color": srgb(water.rim_color),
        "slag": round3(water.slag),
        "slag_size": round3(water.slag_size),
        "slag_color": srgb(water.slag_color),
        "form": water.form.name(),
        "relief": round3(water.relief),
        "relief_size": round3(water.relief_size),
        "relief_speed": round3(water.relief_speed),
        "trail": round3(water.trail),
    });
    if let (Value::Object(sheet), Value::Object(liquid)) = (&mut answer, liquid) {
        sheet.extend(liquid);
    }
    answer
}

/// Carries out a `demo.set` at once: the heavy settings priced whole by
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
            "camera {index} is not in this scene ({} has {})",
            crate::scenes::current().label(),
            camera_presets().len()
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
    if let Some(on) = set.main_menu
        && let Some(mut main_menu) = world.get_resource_mut::<crate::main_menu::MainMenu>()
    {
        main_menu.set_open(on);
    }
    if let Some(scene) = set.main_menu_demo
        && let Some(mut main_menu) = world.get_resource_mut::<crate::main_menu::MainMenu>()
    {
        main_menu.choose(scene);
    }
    if let Some(view) = set.main_menu_view.as_deref()
        && let Some(mut main_menu) = world.get_resource_mut::<crate::main_menu::MainMenu>()
    {
        main_menu.set_view(view);
    }
    if let Some(open) = set.main_menu_details
        && let Some(mut main_menu) = world.get_resource_mut::<crate::main_menu::MainMenu>()
    {
        main_menu.set_details(open);
    }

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
        // Bevy 0.20 serves the render world too, on a port of its own that `with_port` does not
        // move (15703 for every instance, which is the next instance's port). It is taken 100
        // above this instance's port instead, so that instances on 15702, 15703, ... coexist.
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.insert_resource(bevy::remote::http::HostPort(port.saturating_add(100)));
        }
    }

    /// Takes the `demo.*` requests out of BRP's mailbox, with where their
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
        match parse_request("demo.set", Some(&params))? {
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
            parse_request("demo.set", None)
                .unwrap_err()
                .message
                .contains("changes nothing")
        );
        assert!(
            parse_request("demo.set", Some(&json!([1, 2])))
                .unwrap_err()
                .message
                .contains("an object")
        );
    }

    #[test]
    fn the_sun_is_placed_or_moved_along_its_arc() {
        let sun = |params: Value| parse_request("demo.sun", Some(&params));
        assert_eq!(parse_request("demo.sun", None), Ok(Request::Sun(None)));
        assert_eq!(
            sun(json!({ "azimuth_deg": -137, "elevation_deg": 3.7 })),
            Ok(Request::Sun(Some(SunAsk::Place {
                azimuth: -137.0,
                elevation: 3.7
            })))
        );
        assert_eq!(
            sun(json!({ "time_hours": 15.5, "orbit_deg": 30 })),
            Ok(Request::Sun(Some(SunAsk::Arc {
                time_hours: Some(15.5),
                orbit_deg: Some(30.0),
                noon_elevation_deg: None,
            })))
        );
        assert!(sun(json!({ "azimuth_deg": 10 })).is_err());
        assert!(sun(json!({ "time_hours": 25 })).is_err());
        assert!(sun(json!({ "noon_elevation_deg": 0 })).is_err());
        assert!(sun(json!({ "behind_view": true })).is_err());
        assert!(sun(json!({ "heading_deg": 30 })).is_err());
        assert!(sun(json!({ "time_hours": 12, "elevation_deg": 30 })).is_err());
        assert!(sun(json!({ "hour": 12 })).is_err());
    }

    #[test]
    fn water_is_asked_for_in_a_manifests_words() {
        let water = |params: Value| parse_request("demo.water", Some(&params));
        assert_eq!(
            parse_request("demo.water", None),
            Ok(Request::Water(None))
        );
        let Ok(Request::Water(Some(ask))) = water(
            json!({ "foam": 0.2, "reflection": 0.5, "reflect": false, "edge_foam_depth": 0.05 }),
        ) else {
            panic!("a water request");
        };
        let mut sheet = bevy_water2::Water::default();
        ask.apply(&mut sheet);
        assert_eq!(
            (
                sheet.foam,
                sheet.reflection,
                sheet.reflect,
                sheet.edge_foam_depth
            ),
            (0.2, 0.5, false, 0.05)
        );
        // What was not asked for stays.
        assert_eq!(sheet.edge_foam, bevy_water2::Water::default().edge_foam);
        for wrong in [
            json!({ "foam": 2.0 }),
            json!({ "reflection": -1 }),
            json!({ "wave_length": 0 }),
            json!({ "swell_towards": [0, 0] }),
            json!({ "mirror": true }),
            json!({ "liquid": "magma" }),
            json!({ "crust": 2.0 }),
            json!({ "temperature": 100.0 }),
            json!({ "rim_color": [0, 0, 3] }),
            json!({ "slag_size": 0 }),
            json!({ "form": "waves" }),
            json!({ "relief": 5 }),
        ] {
            assert!(water(wrong.clone()).is_err(), "{wrong}");
        }

        // A liquid is poured first, then what else is asked; what it is not
        // (the size, the swell) stays.
        let Ok(Request::Water(Some(ask))) =
            water(json!({ "liquid": "lava", "temperature": 1500, "slag": 0.1, "shallow_color": [0.5, 0.5, 0.5] }))
        else {
            panic!("a liquid");
        };
        let mut sheet = bevy_water2::Water {
            swell: 0.4,
            ..default()
        };
        ask.apply(&mut sheet);
        assert_eq!((sheet.temperature, sheet.slag, sheet.swell), (1500.0, 0.1, 0.4));
        assert_eq!(sheet.crust, bevy_water2::Liquid::Lava.water().crust);
        assert!(sheet.shallow_color.is_some());
        assert_eq!(sheet.form, bevy_water2::Form::Ropes);
        for name in bevy_render_packs::WaterSheet::FORMS {
            assert!(bevy_water2::Form::from_name(name).is_some(), "{name}");
        }
        // Every liquid a manifest may name is one the engine has.
        for name in bevy_render_packs::WaterSheet::LIQUIDS {
            assert!(bevy_water2::Liquid::from_name(name).is_some(), "{name}");
        }
        assert_eq!(
            bevy_render_packs::WaterSheet::LIQUIDS.len(),
            bevy_water2::Liquid::ALL.len()
        );
    }

    #[test]
    fn the_other_methods_read_their_params() {
        assert_eq!(
            parse_request("demo.state", None),
            Ok(Request::State {
                frames: STATE_FRAMES
            })
        );
        assert_eq!(
            parse_request("demo.state", Some(&json!({ "frames": 30 }))),
            Ok(Request::State { frames: 30 })
        );
        assert_eq!(
            parse_request("demo.measure", Some(&json!({ "frames": 300 }))),
            Ok(Request::Measure { frames: 300 })
        );
        assert_eq!(
            parse_request("demo.measure", None),
            Ok(Request::Measure {
                frames: MEASURE_FRAMES
            })
        );
        assert!(parse_request("demo.measure", Some(&json!({ "frames": 0 }))).is_err());
        assert!(parse_request("demo.measure", Some(&json!({ "frame": 5 }))).is_err());
        assert_eq!(
            parse_request("demo.screenshot", Some(&json!({ "path": "out/a.png" }))),
            Ok(Request::Screenshot {
                path: PathBuf::from("out/a.png"),
                replay: None,
            })
        );
        // Of a scene that moves: a known moment, a second of fixed frames on.
        assert_eq!(
            parse_request(
                "demo.screenshot",
                Some(&json!({ "path": "out/a.png", "clip_seconds": 2.5 }))
            ),
            Ok(Request::Screenshot {
                path: PathBuf::from("out/a.png"),
                replay: Some(Replay {
                    clip_seconds: 2.5,
                    frames: 60,
                    step_ms: 1000.0 / 60.0,
                }),
            })
        );
        assert_eq!(
            parse_request(
                "demo.screenshot",
                Some(&json!({ "path": "a.png", "clip_seconds": 0, "frames": 120, "step_ms": 8 }))
            ),
            Ok(Request::Screenshot {
                path: PathBuf::from("a.png"),
                replay: Some(Replay {
                    clip_seconds: 0.0,
                    frames: 120,
                    step_ms: 8.0,
                }),
            })
        );
        // The frames are of a replay, and a frame is not a second long.
        assert!(
            parse_request(
                "demo.screenshot",
                Some(&json!({ "path": "a.png", "frames": 5 }))
            )
            .is_err()
        );
        assert!(
            parse_request(
                "demo.screenshot",
                Some(&json!({ "path": "a.png", "clip_seconds": 1, "step_ms": 1000 }))
            )
            .is_err()
        );
        assert!(parse_request("demo.screenshot", None).is_err());
        assert_eq!(parse_request("demo.quit", None), Ok(Request::Quit));
        assert!(parse_request("demo.quit", Some(&json!({ "now": true }))).is_err());

        // A settle as a plan's, waiting for a still picture unless told.
        let Ok(Request::Settle(settle)) = parse_request("demo.settle", None) else {
            panic!("a settle");
        };
        assert!(settle.until_stable);
        assert_eq!(settle.frames, Defaults::default().settle_frames);
        let Ok(Request::Settle(settle)) = parse_request(
            "demo.settle",
            Some(&json!({ "frames": 10, "seconds": 0.5, "until_stable": false })),
        ) else {
            panic!("a settle");
        };
        assert_eq!((settle.frames, settle.seconds), (10, 0.5));
        assert!(!settle.until_stable);
        assert!(
            parse_request(
                "demo.settle",
                Some(&json!({ "seconds": 5, "max_seconds": 1 }))
            )
            .unwrap_err()
            .message
            .contains("max_seconds")
        );
        assert!(parse_request("demo.settle", Some(&json!({ "wait": 1 }))).is_err());

        let unknown = parse_request("demo.fly", None).unwrap_err();
        assert_eq!(unknown.code, ApiError::METHOD_NOT_FOUND);
        assert!(unknown.message.contains("demo.settle"));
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
            .init_resource::<crate::scenes::SceneEffects>()
            .init_resource::<crate::scenes::SceneEffectsAuthored>()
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
            .init_resource::<crate::scenes::SelectedScene>()
            .init_resource::<crate::scenes::SceneChangeRequest>()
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
            .init_resource::<bevy_render_weather::Weather>()
            .init_resource::<bevy_render_scatter::ScatterDetail>()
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
        ask(&mut app, &answers, "demo.state", json!({ "frames": 5 }));
        ask(
            &mut app,
            &answers,
            "demo.set",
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
        ask(&mut app, &answers, "demo.fly", Value::Null);
        ask(&mut app, &answers, "demo.measure", json!({ "frames": 4 }));
        ask(
            &mut app,
            &answers,
            "demo.settle",
            json!({ "frames": 2, "seconds": 0, "until_stable": false }),
        );
        let answers = answered(&mut app, &answers, 5);
        let methods: Vec<&str> = answers.iter().map(|(method, _)| method.as_str()).collect();
        assert_eq!(
            methods,
            [
                "demo.state",
                "demo.set",
                "demo.fly",
                "demo.measure",
                "demo.settle"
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
        ask(&mut app, &answers, "demo.set", json!({ "ao": "hbao" }));
        ask(&mut app, &answers, "demo.measure", json!({ "frames": 2 }));
        ask(&mut app, &answers, "demo.state", Value::Null);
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
        ask(&mut app, &answers, "demo.quit", Value::Null);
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
