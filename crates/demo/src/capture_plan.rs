//! Capture plans: the file `BRT_PLAN` names, read and checked before the
//! window opens. `capture.rs` runs the plan; the format is in
//! `docs/capture-plan.md`.
//!
//! A plan is a list of steps, each one of:
//!
//! - `set`: settings to change (camera, AO, upscaler, quality, lighting,
//!   Solari's denoiser and ReSTIR, present mode, auto exposure, time of day),
//! - `settle`: frames (and seconds) to wait for temporal history to converge,
//! - `capture`: measure frames, save a screenshot, write a line,
//! - `matrix`: every combination of lists of settings, each expanded into a
//!   `set`, a `settle` and a `capture`.
//!
//! Everything here is plain data, so it is tested without a GPU or a window.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use bevy_render_targets::{
    AoTechnique, LightingTechnique, SolariDenoiser, UpscalerQuality, UpscalerTechnique,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::cli::{ao_from_name, lighting_from_name, quality_from_name, upscaler_from_name};
use crate::display::present_from_name;

/// The most combinations one matrix may expand to: a typo in a list should
/// not start a run of days.
const MAX_COMBINATIONS: usize = 10_000;

/// A plan as its file has it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanFile {
    #[serde(default)]
    deterministic: bool,
    output: Option<[u32; 2]>,
    #[serde(default = "yes")]
    fullscreen: bool,
    #[serde(default)]
    exclusive: bool,
    #[serde(default = "yes")]
    hide_ui: bool,
    #[serde(default)]
    strict: bool,
    out: Option<PathBuf>,
    screenshots: Option<PathBuf>,
    warmup_seconds: Option<f32>,
    #[serde(default)]
    exposure: ExposureMode,
    metering: Option<MeteringFile>,
    /// A run's lines to take metered exposures from, by camera and hour.
    exposure_from: Option<PathBuf>,
    /// `"pathtraced"`: the path-traced Solari reference draws every capture.
    reference: Option<ReferenceKind>,
    reference_samples: Option<u32>,
    reference_max_seconds: Option<f32>,
    #[serde(default)]
    defaults: Defaults,
    #[serde(default, rename = "step")]
    steps: Vec<StepFile>,
}

fn yes() -> bool {
    true
}

/// What a `settle`, a `capture` or a matrix leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Defaults {
    pub settle_frames: u32,
    pub settle_seconds: f32,
    pub settle_max_seconds: f32,
    /// Settles also wait for the picture to stop changing.
    pub settle_until_stable: bool,
    /// The largest change that counts as still, in 8-bit luma levels.
    pub settle_stable_threshold: f32,
    pub capture_frames: u32,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            settle_frames: 60,
            settle_seconds: 1.0,
            settle_max_seconds: 30.0,
            settle_until_stable: false,
            settle_stable_threshold: DEFAULT_STABLE_THRESHOLD,
            capture_frames: 240,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StepFile {
    set: Option<SetFile>,
    settle: Option<SettleFile>,
    capture: Option<CaptureFile>,
    matrix: Option<MatrixFile>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFile {
    camera: Option<i64>,
    ao: Option<String>,
    upscaler: Option<String>,
    quality: Option<String>,
    lighting: Option<String>,
    #[serde(alias = "denoiser")]
    solari_denoiser: Option<String>,
    #[serde(alias = "restir")]
    solari_restir: Option<bool>,
    present: Option<String>,
    auto_exposure: Option<bool>,
    time_hours: Option<f32>,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettleFile {
    frames: Option<u32>,
    seconds: Option<f32>,
    max_seconds: Option<f32>,
    until_stable: Option<bool>,
    stable_threshold: Option<f32>,
    /// Samples per pixel the path-traced reference waits for.
    samples: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureFile {
    name: String,
    frames: Option<u32>,
}

/// Lists of values; every combination is a capture. A single value is a
/// list of one.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MatrixFile {
    camera: Option<Vec<i64>>,
    lighting: Option<Vec<String>>,
    #[serde(alias = "denoiser")]
    solari_denoiser: Option<Vec<String>>,
    #[serde(alias = "restir")]
    solari_restir: Option<Vec<bool>>,
    ao: Option<Vec<String>>,
    upscaler: Option<Vec<String>>,
    quality: Option<Vec<String>>,
    auto_exposure: Option<Vec<bool>>,
    present: Option<Vec<String>>,
    time_hours: Option<Vec<f32>>,
    /// Capture names: `{camera}`, `{upscaler}`... stand for the values.
    name: Option<String>,
    settle: Option<SettleFile>,
    capture_frames: Option<u32>,
}

/// Settings a step changes; `None` leaves one as it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Set {
    pub camera: Option<usize>,
    pub ao: Option<AoTechnique>,
    pub upscaler: Option<UpscalerTechnique>,
    pub quality: Option<UpscalerQuality>,
    pub lighting: Option<LightingTechnique>,
    pub solari_denoiser: Option<SolariDenoiser>,
    pub solari_restir: Option<bool>,
    /// A `BRT_PRESENT` name: `vsync`, `relaxed`, `mailbox`, `immediate`.
    pub present: Option<String>,
    pub auto_exposure: Option<bool>,
    pub time_hours: Option<f32>,
}

impl Set {
    /// This set with what `newer` changes on top.
    pub(crate) fn merge(&mut self, newer: &Set) {
        macro_rules! take {
            ($($field:ident),*) => {
                $(if newer.$field.is_some() {
                    self.$field = newer.$field.clone();
                })*
            };
        }
        take!(
            camera,
            ao,
            upscaler,
            quality,
            lighting,
            solari_denoiser,
            solari_restir,
            present,
            auto_exposure,
            time_hours
        );
    }

    /// The settings as a JSON object, in the plan's own names.
    pub(crate) fn to_json(&self) -> Value {
        let mut object = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                object.insert(key.to_string(), value);
            }
        };
        put("camera", self.camera.map(Value::from));
        put("ao", self.ao.map(|v| ao_name(v).into()));
        put("upscaler", self.upscaler.map(|v| upscaler_name(v).into()));
        put("quality", self.quality.map(|v| quality_name(v).into()));
        put("lighting", self.lighting.map(|v| lighting_name(v).into()));
        put(
            "solari_denoiser",
            self.solari_denoiser.map(|v| v.name().into()),
        );
        put("solari_restir", self.solari_restir.map(Value::from));
        put("present", self.present.clone().map(Value::from));
        put("auto_exposure", self.auto_exposure.map(Value::from));
        put("time_hours", self.time_hours.map(Value::from));
        Value::Object(object)
    }
}

/// Wait for temporal history to converge: at least `frames` frames and
/// `seconds` seconds, a pack's probe cubemap finished, and with
/// `until_stable` the picture no longer changing (see `capture.rs`); none of
/// it waited for longer than `max_seconds`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Settle {
    pub frames: u32,
    pub seconds: f32,
    pub max_seconds: f32,
    pub until_stable: bool,
    /// The mean change of the picture's block luma between two samples
    /// (0.25 s apart) under which it counts as still, in 8-bit levels.
    pub stable_threshold: f32,
    /// In a plan with a path-traced reference: the samples per pixel its
    /// average must have (see [`Reference`]).
    pub samples: Option<u32>,
}

/// A quarter of a luma level per sample: the picture stops being sampled as
/// changing when what is left of an exponential approach is about a level.
pub(crate) const DEFAULT_STABLE_THRESHOLD: f32 = 0.05;

/// How a plan exposes the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ExposureMode {
    /// The camera's exposure as the scene opens (its pack's, or the
    /// day clock's), with auto exposure as the plan sets it.
    #[default]
    Fixed,
    /// On every camera (or hour) the plan goes to, auto exposure meters it
    /// in [`Metering::set`], and its result is frozen into the camera's
    /// exposure for every capture there.
    Metered,
}

impl ExposureMode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Metered => "metered",
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct MeteringFile {
    set: Option<SetFile>,
    stable_threshold: Option<f32>,
    max_seconds: Option<f32>,
    speed: Option<f32>,
}

/// What a plan's `reference` draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ReferenceKind {
    /// `bevy_solari`'s path tracer, under Solari's lighting inputs (see
    /// `solari_reference.rs`).
    Pathtraced,
}

/// A plan of path-traced reference captures: every settle waits for the
/// average to have `samples` samples per pixel, for at most `max_seconds`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Reference {
    pub samples: u32,
    pub max_seconds: f32,
}

/// Samples per pixel a reference settle waits for, unless the plan says.
pub(crate) const DEFAULT_REFERENCE_SAMPLES: u32 = 4096;
/// The longest a reference settle waits for them.
pub(crate) const DEFAULT_REFERENCE_MAX_SECONDS: f32 = 3600.0;

/// How `exposure = "metered"` meters a camera.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Metering {
    /// The state metered in, on top of what the plan has set: by default
    /// raster lighting, no upscaler, CORTAO.
    pub set: Set,
    /// Auto exposure's target holds still when, over the newest second of
    /// readings (at least eight), the mean of the newer half differs from
    /// that of the older half by less than this, in stops (`capture.rs`,
    /// `meter_window`).
    pub stable_threshold: f32,
    /// After this long the target is taken as it is (`converged: false`).
    pub max_seconds: f32,
    /// How fast auto exposure adapts while metering, in stops a second. The
    /// metered exposure does not depend on it (the target is read, not
    /// where the adaptation got to); it is what the picture shows meanwhile.
    pub speed: f32,
}

impl Default for Metering {
    fn default() -> Self {
        Self {
            set: Set {
                lighting: Some(LightingTechnique::Raster),
                upscaler: Some(UpscalerTechnique::Off),
                ao: Some(AoTechnique::Cortao),
                ..Set::default()
            },
            stable_threshold: 0.005,
            max_seconds: 20.0,
            speed: 6.0,
        }
    }
}

fn metering_from(file: Option<&MeteringFile>) -> Result<Metering, String> {
    let mut metering = Metering::default();
    let Some(file) = file else {
        return Ok(metering);
    };
    if let Some(set) = &file.set {
        let set = check_set(set).map_err(|error| format!("metering: {error}"))?;
        if set.camera.is_some()
            || set.present.is_some()
            || set.auto_exposure.is_some()
            || set.time_hours.is_some()
        {
            return Err(
                "metering: `set` takes the rendering settings only (not camera, present, auto_exposure, time_hours)"
                    .into(),
            );
        }
        metering.set.merge(&set);
    }
    metering.stable_threshold = file.stable_threshold.unwrap_or(metering.stable_threshold);
    metering.max_seconds = file.max_seconds.unwrap_or(metering.max_seconds);
    metering.speed = file.speed.unwrap_or(metering.speed);
    if !(metering.stable_threshold.is_finite() && metering.stable_threshold > 0.0) {
        return Err("metering: stable_threshold must be more than 0".into());
    }
    if !(metering.max_seconds.is_finite() && metering.max_seconds > 0.0) {
        return Err("metering: max_seconds must be more than 0".into());
    }
    if !(metering.speed.is_finite() && (0.1..=30.0).contains(&metering.speed)) {
        return Err("metering: speed must be 0.1 to 30 stops a second".into());
    }
    Ok(metering)
}

/// Measure `frames` frames, then save a screenshot and write a line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Capture {
    pub name: String,
    pub frames: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Set(Set),
    Settle(Settle),
    Capture(Capture),
}

/// A checked plan, its matrices expanded.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    pub path: PathBuf,
    pub deterministic: bool,
    /// The window's size in physical pixels, and so the screenshots'.
    pub output: Option<[u32; 2]>,
    pub fullscreen: bool,
    /// An `output` the monitor is not may switch the display mode
    /// (exclusive fullscreen). Off by default: only NVIDIA on Vulkan has been
    /// seen to survive it.
    pub exclusive: bool,
    /// Hide the menu bar and the performance overlay, which would be in the
    /// screenshots.
    pub hide_ui: bool,
    /// A setting this machine cannot run fails the plan instead of being
    /// recorded as not running.
    pub strict: bool,
    /// How the camera is exposed: see [`ExposureMode`].
    pub exposure: ExposureMode,
    pub metering: Metering,
    /// With metered exposure: another run's lines (`exposure_ev100` by camera
    /// and hour) whose exposures are taken instead of metering again.
    pub exposure_from: Option<PathBuf>,
    /// `reference = "pathtraced"`: the path tracer draws every capture.
    pub reference: Option<Reference>,
    /// Seconds after the scene is in before the first step.
    pub warmup_seconds: f32,
    /// The JSON lines.
    pub out: PathBuf,
    /// The folder the screenshots go to, as `<capture name>.png`.
    pub screenshots: PathBuf,
    pub actions: Vec<Action>,
    /// Allowed, but probably not meant.
    pub warnings: Vec<String>,
}

impl Plan {
    pub(crate) fn captures(&self) -> usize {
        self.actions
            .iter()
            .filter(|action| matches!(action, Action::Capture(_)))
            .count()
    }
}

/// Reads and checks the plan at `path`. `out` (`BRT_PLAN_OUT`) replaces
/// where its lines go.
pub(crate) fn load(path: &Path, out: Option<PathBuf>) -> Result<Plan, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse(&text, path, out)
}

/// Checks the plan in `text`, read from `path` (relative paths in it are
/// relative to the plan's folder).
pub(crate) fn parse(text: &str, path: &Path, out: Option<PathBuf>) -> Result<Plan, String> {
    let file: PlanFile = toml::from_str(text).map_err(|error| error.to_string())?;
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    let side = 1..=16384;
    if let Some([width, height]) = file.output
        && !(side.contains(&width) && side.contains(&height))
    {
        errors.push(format!(
            "output = [{width}, {height}]: each side must be 1 to 16384 pixels"
        ));
    }
    let defaults = file.defaults;
    check_settle_values(
        "defaults",
        defaults.settle_seconds,
        defaults.settle_max_seconds,
        &mut errors,
    );
    if defaults.capture_frames == 0 {
        errors.push("defaults: capture_frames must be at least 1".into());
    }
    let warmup_seconds = file.warmup_seconds.unwrap_or(10.0);
    if !(warmup_seconds.is_finite() && warmup_seconds >= 0.0) {
        errors.push("warmup_seconds must be 0 or more".into());
    }
    let reference = match file.reference {
        Some(ReferenceKind::Pathtraced) => {
            let reference = Reference {
                samples: file.reference_samples.unwrap_or(DEFAULT_REFERENCE_SAMPLES),
                max_seconds: file
                    .reference_max_seconds
                    .unwrap_or(DEFAULT_REFERENCE_MAX_SECONDS),
            };
            if reference.samples == 0 {
                errors.push("reference_samples must be at least 1".into());
            }
            if !(reference.max_seconds.is_finite() && reference.max_seconds > 0.0) {
                errors.push("reference_max_seconds must be more than 0".into());
            }
            if !file.deterministic {
                errors.push(
                    "reference = \"pathtraced\" needs deterministic = true: whatever moves starts the average again"
                        .into(),
                );
            }
            Some(reference)
        }
        None => {
            if file.reference_samples.is_some() || file.reference_max_seconds.is_some() {
                errors.push(
                    "reference_samples and reference_max_seconds go with reference = \"pathtraced\""
                        .into(),
                );
            }
            None
        }
    };

    let mut actions = Vec::new();
    for (index, step) in file.steps.iter().enumerate() {
        let at = format!("step {}", index + 1);
        let kinds = [
            step.set.is_some(),
            step.settle.is_some(),
            step.capture.is_some(),
            step.matrix.is_some(),
        ]
        .into_iter()
        .filter(|kind| *kind)
        .count();
        if kinds != 1 {
            errors.push(format!(
                "{at}: a step is exactly one of `set`, `settle`, `capture` or `matrix` (found {kinds})"
            ));
            continue;
        }
        if let Some(set) = &step.set {
            match check_set(set) {
                Ok(set) if set == Set::default() => {
                    errors.push(format!("{at}: `set` changes nothing"));
                }
                Ok(set) => actions.push(Action::Set(set)),
                Err(error) => errors.push(format!("{at}: {error}")),
            }
        } else if let Some(settle) = &step.settle {
            match settle_from(settle, &defaults, reference.as_ref()) {
                Ok(settle) => actions.push(Action::Settle(settle)),
                Err(error) => errors.push(format!("{at}: {error}")),
            }
        } else if let Some(capture) = &step.capture {
            match capture.frames {
                Some(0) => errors.push(format!("{at}: capture frames must be at least 1")),
                frames => actions.push(Action::Capture(Capture {
                    name: capture.name.clone(),
                    frames: frames.unwrap_or(defaults.capture_frames),
                })),
            }
        } else if let Some(matrix) = &step.matrix {
            match expand_matrix(matrix, &defaults, reference.as_ref()) {
                Ok(expanded) => actions.extend(expanded),
                Err(error) => errors.push(format!("{at}: {error}")),
            }
        }
    }

    // The path tracer draws every capture: what would change how is not a
    // step's to set.
    if reference.is_some() {
        let mut refused = Vec::new();
        for action in &actions {
            if let Action::Set(set) = action {
                for key in reference_refuses(set) {
                    if !refused.contains(&key) {
                        refused.push(key);
                    }
                }
            }
        }
        if !refused.is_empty() {
            errors.push(format!(
                "reference = \"pathtraced\": the path tracer draws every capture, so a step cannot set {} (it sets camera, time_hours, present, auto_exposure = false)",
                refused
                    .iter()
                    .map(|key| format!("`{key}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }

    // Screenshots are paired by name: one name, one capture.
    let mut names = HashSet::new();
    for action in &actions {
        if let Action::Capture(capture) = action {
            if !valid_name(&capture.name) {
                errors.push(format!(
                    "capture name `{}`: use letters, digits, `-`, `_` and `.` (it is a file name)",
                    capture.name
                ));
            } else if !names.insert(capture.name.to_ascii_lowercase()) {
                errors.push(format!(
                    "capture name `{}` is used twice (names pair screenshots between runs)",
                    capture.name
                ));
            }
        }
    }
    if names.is_empty() && errors.is_empty() {
        errors.push("the plan captures nothing: add a `capture` or a `matrix` step".into());
    }
    for pair in actions.windows(2) {
        if let [Action::Set(_), Action::Capture(capture)] = pair {
            warnings.push(format!(
                "capture `{}` comes right after a `set` with no `settle`: temporal history has not converged",
                capture.name
            ));
        }
    }

    let metering = match metering_from(file.metering.as_ref()) {
        Ok(metering) => metering,
        Err(error) => {
            errors.push(error);
            Metering::default()
        }
    };
    if file.exposure == ExposureMode::Metered
        && actions
            .iter()
            .any(|action| matches!(action, Action::Set(set) if set.auto_exposure == Some(true)))
    {
        errors.push(
            "exposure = \"metered\" freezes the exposure: a step cannot turn auto exposure on"
                .into(),
        );
    }
    if file.exposure_from.is_some() && file.exposure != ExposureMode::Metered {
        errors.push("exposure_from goes with exposure = \"metered\"".into());
    }

    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }

    let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let stem = path.file_stem().map_or("plan".to_string(), |stem| {
        stem.to_string_lossy().into_owned()
    });
    let out = out
        .or(file.out.map(|out| folder.join(out)))
        .unwrap_or_else(|| folder.join(format!("{stem}.jsonl")));
    let screenshots = file
        .screenshots
        .map(|dir| folder.join(dir))
        .unwrap_or_else(|| {
            let stem = out
                .file_stem()
                .map_or(stem.clone(), |stem| stem.to_string_lossy().into_owned());
            out.parent().unwrap_or(Path::new("")).join(stem)
        });

    Ok(Plan {
        path: path.to_path_buf(),
        deterministic: file.deterministic,
        output: file.output,
        fullscreen: file.fullscreen,
        exclusive: file.exclusive,
        hide_ui: file.hide_ui,
        strict: file.strict,
        exposure: file.exposure,
        metering,
        exposure_from: file.exposure_from.map(|from| folder.join(from)),
        reference,
        warmup_seconds,
        out,
        screenshots,
        actions,
        warnings,
    })
}

/// The keys of a `set`, the short names of Solari's included.
pub(crate) const SET_KEYS: [&str; 12] = [
    "camera",
    "ao",
    "upscaler",
    "quality",
    "lighting",
    "solari_denoiser",
    "denoiser",
    "solari_restir",
    "restir",
    "present",
    "auto_exposure",
    "time_hours",
];

/// A `set` given as JSON (the dev API's `demo.set`, `dev_api.rs`), with
/// the keys, values and checks of a plan's.
pub(crate) fn set_from_json(object: Map<String, Value>) -> Result<Set, String> {
    let file: SetFile =
        serde_json::from_value(Value::Object(object)).map_err(|error| error.to_string())?;
    check_set(&file)
}

/// A `settle` given as JSON (the dev API's `demo.settle`): what it leaves
/// out is `defaults`'.
pub(crate) fn settle_from_json(
    params: Option<&Value>,
    defaults: &Defaults,
) -> Result<Settle, String> {
    let file = match params {
        None | Some(Value::Null) => SettleFile::default(),
        Some(params) => {
            serde_json::from_value(params.clone()).map_err(|error| error.to_string())?
        }
    };
    settle_from(&file, defaults, None)
}

fn check_settle_values(at: &str, seconds: f32, max_seconds: f32, errors: &mut Vec<String>) {
    if !(seconds.is_finite() && seconds >= 0.0) {
        errors.push(format!("{at}: settle seconds must be 0 or more"));
    }
    if !(max_seconds.is_finite() && max_seconds >= seconds) {
        errors.push(format!(
            "{at}: settle max_seconds must be at least its seconds"
        ));
    }
}

fn settle_from(
    file: &SettleFile,
    defaults: &Defaults,
    reference: Option<&Reference>,
) -> Result<Settle, String> {
    let settle = Settle {
        frames: file.frames.unwrap_or(defaults.settle_frames),
        seconds: file.seconds.unwrap_or(defaults.settle_seconds),
        max_seconds: file.max_seconds.unwrap_or(defaults.settle_max_seconds),
        until_stable: file.until_stable.unwrap_or(defaults.settle_until_stable),
        stable_threshold: file
            .stable_threshold
            .unwrap_or(defaults.settle_stable_threshold),
        samples: reference.map(|reference| file.samples.unwrap_or(reference.samples)),
    };
    let mut errors = Vec::new();
    match (reference, file.samples) {
        (None, Some(_)) => errors.push(
            "settle samples: a plan with reference = \"pathtraced\" waits for samples".into(),
        ),
        (Some(_), Some(0)) => errors.push("settle samples must be at least 1".into()),
        _ => {}
    }
    check_settle_values("settle", settle.seconds, settle.max_seconds, &mut errors);
    if !(settle.stable_threshold.is_finite() && settle.stable_threshold > 0.0) {
        errors.push("settle stable_threshold must be more than 0".into());
    }
    if errors.is_empty() {
        Ok(settle)
    } else {
        // Every mistake at once, as the top-level checks do: one run per
        // typo is what the file format promises to avoid.
        Err(errors.join("; "))
    }
}

/// A static camera of the scene the plan runs in (the scene the run opens on,
/// or the one the dev API shows), by its index.
fn check_camera(camera: i64) -> Result<usize, String> {
    let cameras = crate::scenes::current().cameras().len();
    usize::try_from(camera)
        .ok()
        .filter(|camera| *camera < cameras)
        .ok_or_else(|| match cameras {
            0 => format!("camera {camera}: the scene has no static camera"),
            _ => format!("camera {camera}: there are cameras 0 to {}", cameras - 1),
        })
}

fn named<T>(
    what: &str,
    name: &str,
    parse: impl Fn(&str) -> Option<T>,
    known: &str,
) -> Result<T, String> {
    parse(name).ok_or_else(|| format!("unknown {what} `{name}` (known: {known})"))
}

const AO_NAMES: &str = "cortao, vbao, cacao, hbao, off";
const UPSCALER_NAMES: &str = "off, fsr1, fsr31, fsr4, dlss, xess, metalfx";
const QUALITY_NAMES: &str = "native, quality, balanced, performance, ultra";
const LIGHTING_NAMES: &str = "raster, solari";
const DENOISER_NAMES: &str = "none, svgf, dlss-rr, metalfx-denoiser";
const PRESENT_NAMES: &str = "vsync, relaxed, mailbox, immediate";

fn check_time(hours: f32) -> Result<f32, String> {
    if (0.0..=24.0).contains(&hours) {
        Ok(hours)
    } else {
        Err(format!("time_hours {hours}: an hour from 0 to 24"))
    }
}

fn check_set(set: &SetFile) -> Result<Set, String> {
    Ok(Set {
        camera: set.camera.map(check_camera).transpose()?,
        ao: set
            .ao
            .as_deref()
            .map(|name| named("AO technique", name, ao_from_name, AO_NAMES))
            .transpose()?,
        upscaler: set
            .upscaler
            .as_deref()
            .map(|name| named("upscaler", name, upscaler_from_name, UPSCALER_NAMES))
            .transpose()?,
        quality: set
            .quality
            .as_deref()
            .map(|name| named("quality", name, quality_from_name, QUALITY_NAMES))
            .transpose()?,
        lighting: set
            .lighting
            .as_deref()
            .map(|name| named("lighting", name, lighting_from_name, LIGHTING_NAMES))
            .transpose()?,
        solari_denoiser: set
            .solari_denoiser
            .as_deref()
            .map(|name| named("denoiser", name, SolariDenoiser::from_name, DENOISER_NAMES))
            .transpose()?,
        solari_restir: set.solari_restir,
        present: set
            .present
            .as_deref()
            .map(|name| {
                named("present mode", name, present_from_name, PRESENT_NAMES)
                    .map(|_| name.to_string())
            })
            .transpose()?,
        auto_exposure: set.auto_exposure,
        time_hours: set.time_hours.map(check_time).transpose()?,
    })
}

/// One value of a matrix axis: the setting, and how a name shows it.
struct AxisValue {
    set: Set,
    /// For `{axis}` in a name template.
    text: String,
    /// For the name made up when there is no template.
    label: String,
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

/// Every combination of the matrix's lists, as a `set`, a `settle` and a
/// `capture` each. The first list changes slowest: camera, lighting,
/// denoiser, ReSTIR, AO, upscaler, quality, auto exposure, present mode,
/// time of day.
fn expand_matrix(
    matrix: &MatrixFile,
    defaults: &Defaults,
    reference: Option<&Reference>,
) -> Result<Vec<Action>, String> {
    fn axis<T: Clone>(
        key: &'static str,
        values: &Option<Vec<T>>,
        mut make: impl FnMut(&T) -> Result<AxisValue, String>,
    ) -> Result<Option<(&'static str, Vec<AxisValue>)>, String> {
        let Some(values) = values else {
            return Ok(None);
        };
        if values.is_empty() {
            return Err(format!("matrix `{key}` is an empty list"));
        }
        let made = values
            .iter()
            .map(&mut make)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some((key, made)))
    }
    let value = |set: Set, text: String, label: String| AxisValue { set, text, label };

    let axes: Vec<(&'static str, Vec<AxisValue>)> = [
        axis("camera", &matrix.camera, |camera| {
            let camera = check_camera(*camera)?;
            Ok(value(
                Set {
                    camera: Some(camera),
                    ..default_set()
                },
                camera.to_string(),
                format!("cam{camera}"),
            ))
        })?,
        axis("lighting", &matrix.lighting, |name| {
            let lighting = named("lighting", name, lighting_from_name, LIGHTING_NAMES)?;
            let text = lighting_name(lighting).to_string();
            Ok(value(
                Set {
                    lighting: Some(lighting),
                    ..default_set()
                },
                text.clone(),
                text,
            ))
        })?,
        axis("solari_denoiser", &matrix.solari_denoiser, |name| {
            let denoiser = named("denoiser", name, SolariDenoiser::from_name, DENOISER_NAMES)?;
            Ok(value(
                Set {
                    solari_denoiser: Some(denoiser),
                    ..default_set()
                },
                denoiser.name().to_string(),
                format!("dn-{}", denoiser.name()),
            ))
        })?,
        axis("solari_restir", &matrix.solari_restir, |on| {
            Ok(value(
                Set {
                    solari_restir: Some(*on),
                    ..default_set()
                },
                on_off(*on).to_string(),
                format!("restir-{}", on_off(*on)),
            ))
        })?,
        axis("ao", &matrix.ao, |name| {
            let ao = named("AO technique", name, ao_from_name, AO_NAMES)?;
            Ok(value(
                Set {
                    ao: Some(ao),
                    ..default_set()
                },
                ao_name(ao).to_string(),
                format!("ao-{}", ao_name(ao)),
            ))
        })?,
        axis("upscaler", &matrix.upscaler, |name| {
            let upscaler = named("upscaler", name, upscaler_from_name, UPSCALER_NAMES)?;
            let text = upscaler_name(upscaler).to_string();
            Ok(value(
                Set {
                    upscaler: Some(upscaler),
                    ..default_set()
                },
                text.clone(),
                text,
            ))
        })?,
        axis("quality", &matrix.quality, |name| {
            let quality = named("quality", name, quality_from_name, QUALITY_NAMES)?;
            let text = quality_name(quality).to_string();
            Ok(value(
                Set {
                    quality: Some(quality),
                    ..default_set()
                },
                text.clone(),
                text,
            ))
        })?,
        axis("auto_exposure", &matrix.auto_exposure, |on| {
            Ok(value(
                Set {
                    auto_exposure: Some(*on),
                    ..default_set()
                },
                on_off(*on).to_string(),
                format!("ae-{}", on_off(*on)),
            ))
        })?,
        axis("present", &matrix.present, |name| {
            named("present mode", name, present_from_name, PRESENT_NAMES)?;
            Ok(value(
                Set {
                    present: Some(name.clone()),
                    ..default_set()
                },
                name.clone(),
                name.clone(),
            ))
        })?,
        axis("time_hours", &matrix.time_hours, |hours| {
            let hours = check_time(*hours)?;
            Ok(value(
                Set {
                    time_hours: Some(hours),
                    ..default_set()
                },
                format!("{hours}"),
                format!("h{hours}"),
            ))
        })?,
    ]
    .into_iter()
    .flatten()
    .collect();

    if axes.is_empty() {
        return Err("a matrix needs at least one list of settings".into());
    }
    let combinations = axes
        .iter()
        .try_fold(1usize, |total, (_, values)| total.checked_mul(values.len()))
        .filter(|total| *total <= MAX_COMBINATIONS)
        .ok_or_else(|| format!("the matrix has more than {MAX_COMBINATIONS} combinations"))?;
    let settle = settle_from(&matrix.settle.unwrap_or_default(), defaults, reference)?;
    let frames = matrix.capture_frames.unwrap_or(defaults.capture_frames);
    if frames == 0 {
        return Err("matrix capture_frames must be at least 1".into());
    }
    // Made-up names show the axes that change, or all of them if none does.
    let varying: Vec<bool> = axes.iter().map(|(_, values)| values.len() > 1).collect();
    let any_varying = varying.iter().any(|v| *v);

    let mut actions = Vec::with_capacity(combinations * 3);
    let mut indices = vec![0usize; axes.len()];
    for _ in 0..combinations {
        let mut set = Set::default();
        let mut name = matrix.name.clone();
        let mut labels = Vec::new();
        for (axis, ((key, values), index)) in axes.iter().zip(&indices).enumerate() {
            let value = &values[*index];
            set.merge(&value.set);
            if let Some(template) = &mut name {
                *template = template.replace(&format!("{{{key}}}"), &value.text);
                // The short names of Solari's settings work too.
                let short = match *key {
                    "solari_denoiser" => Some("denoiser"),
                    "solari_restir" => Some("restir"),
                    _ => None,
                };
                if let Some(short) = short {
                    *template = template.replace(&format!("{{{short}}}"), &value.text);
                }
            }
            if varying[axis] || !any_varying {
                labels.push(value.label.clone());
            }
        }
        let name = match name {
            Some(name) if name.contains('{') || name.contains('}') => {
                return Err(format!(
                    "matrix name `{name}`: a `{{...}}` that is not one of the matrix's lists"
                ));
            }
            Some(name) => name,
            None => labels.join("-"),
        };
        actions.push(Action::Set(set));
        actions.push(Action::Settle(settle));
        actions.push(Action::Capture(Capture { name, frames }));

        // The last axis changes fastest.
        for (index, (_, values)) in indices.iter_mut().zip(&axes).rev() {
            *index += 1;
            if *index < values.len() {
                break;
            }
            *index = 0;
        }
    }
    Ok(actions)
}

fn default_set() -> Set {
    Set::default()
}

/// The state a path-traced reference plan holds the demo in: Solari's
/// lighting inputs, no denoiser, no upscaler. The path tracer then replaces
/// Solari's real-time pass (see `solari_reference.rs`).
pub(crate) fn reference_state() -> Set {
    Set {
        lighting: Some(LightingTechnique::Solari),
        solari_denoiser: Some(SolariDenoiser::None),
        upscaler: Some(UpscalerTechnique::Off),
        ..Set::default()
    }
}

/// What a step of a reference plan may not set.
fn reference_refuses(set: &Set) -> Vec<&'static str> {
    [
        (set.ao.is_some(), "ao"),
        (set.upscaler.is_some(), "upscaler"),
        (set.quality.is_some(), "quality"),
        (set.lighting.is_some(), "lighting"),
        (set.solari_denoiser.is_some(), "solari_denoiser"),
        (set.solari_restir.is_some(), "solari_restir"),
        (set.auto_exposure == Some(true), "auto_exposure = true"),
    ]
    .into_iter()
    .filter_map(|(refused, key)| refused.then_some(key))
    .collect()
}

/// A capture name is a file name on every OS.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.len() <= 120
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// The plan's names for the settings, which the parsers in `cli.rs` read back.
pub(crate) fn ao_name(technique: AoTechnique) -> &'static str {
    match technique {
        AoTechnique::Cortao => "cortao",
        AoTechnique::BevyVbao => "vbao",
        AoTechnique::Cacao => "cacao",
        AoTechnique::Hbao => "hbao",
        AoTechnique::Off => "off",
    }
}

pub(crate) fn upscaler_name(technique: UpscalerTechnique) -> &'static str {
    match technique {
        UpscalerTechnique::Off => "off",
        UpscalerTechnique::Fsr1 => "fsr1",
        UpscalerTechnique::Fsr31 => "fsr31",
        UpscalerTechnique::Fsr4 => "fsr4",
        UpscalerTechnique::Dlss => "dlss",
        UpscalerTechnique::Xess => "xess",
        UpscalerTechnique::MetalFx => "metalfx",
    }
}

pub(crate) fn quality_name(quality: UpscalerQuality) -> &'static str {
    match quality {
        UpscalerQuality::NativeAa => "native",
        UpscalerQuality::Quality => "quality",
        UpscalerQuality::Balanced => "balanced",
        UpscalerQuality::Performance => "performance",
        UpscalerQuality::UltraPerformance => "ultra",
    }
}

pub(crate) fn lighting_name(technique: LightingTechnique) -> &'static str {
    match technique {
        LightingTechnique::Raster => "raster",
        LightingTechnique::Solari => "solari",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(text: &str) -> Result<Plan, String> {
        parse(text, Path::new("plans/test.toml"), None)
    }

    fn captures(plan: &Plan) -> Vec<&str> {
        plan.actions
            .iter()
            .filter_map(|action| match action {
                Action::Capture(capture) => Some(capture.name.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_plan_reads_its_steps_in_order_with_defaults() {
        let plan = plan(
            r#"
            deterministic = true
            output = [1920, 1080]

            [defaults]
            settle_frames = 30
            capture_frames = 100

            [[step]]
            set = { camera = 2, ao = "hbao", upscaler = "fsr", quality = "perf", lighting = "raster", present = "immediate", auto_exposure = false }

            [[step]]
            settle = { seconds = 2.5 }

            [[step]]
            capture = { name = "cam2-fsr31" }

            [[step]]
            set = { lighting = "solari", denoiser = "svgf", restir = true, time_hours = 17.5 }

            [[step]]
            settle = {}

            [[step]]
            capture = { name = "solari", frames = 10 }
            "#,
        )
        .unwrap();
        assert!(plan.deterministic);
        assert!(plan.fullscreen && plan.hide_ui && !plan.strict);
        assert_eq!(plan.output, Some([1920, 1080]));
        assert_eq!(plan.warmup_seconds, 10.0);
        assert!(plan.warnings.is_empty());
        assert_eq!(
            plan.actions,
            vec![
                Action::Set(Set {
                    camera: Some(2),
                    ao: Some(AoTechnique::Hbao),
                    upscaler: Some(UpscalerTechnique::Fsr31),
                    quality: Some(UpscalerQuality::Performance),
                    lighting: Some(LightingTechnique::Raster),
                    present: Some("immediate".into()),
                    auto_exposure: Some(false),
                    ..default()
                }),
                Action::Settle(Settle {
                    frames: 30,
                    seconds: 2.5,
                    max_seconds: 30.0,
                    until_stable: false,
                    stable_threshold: DEFAULT_STABLE_THRESHOLD,
                    samples: None,
                }),
                Action::Capture(Capture {
                    name: "cam2-fsr31".into(),
                    frames: 100
                }),
                Action::Set(Set {
                    lighting: Some(LightingTechnique::Solari),
                    solari_denoiser: Some(SolariDenoiser::Svgf),
                    solari_restir: Some(true),
                    time_hours: Some(17.5),
                    ..default()
                }),
                Action::Settle(Settle {
                    frames: 30,
                    seconds: 1.0,
                    max_seconds: 30.0,
                    until_stable: false,
                    stable_threshold: DEFAULT_STABLE_THRESHOLD,
                    samples: None,
                }),
                Action::Capture(Capture {
                    name: "solari".into(),
                    frames: 10
                }),
            ]
        );
    }

    fn default() -> Set {
        Set::default()
    }

    #[test]
    fn output_goes_next_to_the_plan_unless_moved() {
        let plain = plan("[[step]]\ncapture = { name = \"a\" }").unwrap();
        assert_eq!(plain.out, Path::new("plans").join("test.jsonl"));
        assert_eq!(plain.screenshots, Path::new("plans").join("test"));

        let moved = parse(
            "[[step]]\ncapture = { name = \"a\" }",
            Path::new("plans/test.toml"),
            Some(PathBuf::from("runs/gpu-a.jsonl")),
        )
        .unwrap();
        assert_eq!(moved.out, PathBuf::from("runs/gpu-a.jsonl"));
        assert_eq!(moved.screenshots, Path::new("runs").join("gpu-a"));

        let named = plan(
            "out = \"results/x.jsonl\"\nscreenshots = \"shots\"\n[[step]]\ncapture = { name = \"a\" }",
        )
        .unwrap();
        assert_eq!(named.out, Path::new("plans").join("results/x.jsonl"));
        assert_eq!(named.screenshots, Path::new("plans").join("shots"));
    }

    #[test]
    fn a_matrix_is_every_combination_last_list_fastest() {
        let plan = plan(
            r#"
            [[step]]
            [step.matrix]
            camera = [0, 3]
            upscaler = ["fsr31", "xess"]
            quality = ["quality", "performance", "ultra"]
            ao = ["cortao"]
            settle = { frames = 90 }
            capture_frames = 50
            "#,
        )
        .unwrap();
        assert_eq!(plan.actions.len(), 2 * 2 * 3 * 3);
        assert_eq!(
            captures(&plan),
            [
                "cam0-fsr31-quality",
                "cam0-fsr31-performance",
                "cam0-fsr31-ultra",
                "cam0-xess-quality",
                "cam0-xess-performance",
                "cam0-xess-ultra",
                "cam3-fsr31-quality",
                "cam3-fsr31-performance",
                "cam3-fsr31-ultra",
                "cam3-xess-quality",
                "cam3-xess-performance",
                "cam3-xess-ultra",
            ]
        );
        // Each combination: every axis set, settled, captured.
        assert_eq!(
            plan.actions[..3],
            [
                Action::Set(Set {
                    camera: Some(0),
                    ao: Some(AoTechnique::Cortao),
                    upscaler: Some(UpscalerTechnique::Fsr31),
                    quality: Some(UpscalerQuality::Quality),
                    ..default()
                }),
                Action::Settle(Settle {
                    frames: 90,
                    seconds: 1.0,
                    max_seconds: 30.0,
                    until_stable: false,
                    stable_threshold: DEFAULT_STABLE_THRESHOLD,
                    samples: None,
                }),
                Action::Capture(Capture {
                    name: "cam0-fsr31-quality".into(),
                    frames: 50
                }),
            ]
        );
    }

    #[test]
    fn a_matrix_names_its_captures_from_a_template() {
        let plan = plan(
            r#"
            [[step]]
            matrix = { lighting = ["solari"], denoiser = ["none", "svgf"], restir = [true, false], name = "{lighting}-{denoiser}-restir-{restir}" }
            "#,
        )
        .unwrap();
        assert_eq!(
            captures(&plan),
            [
                "solari-none-restir-on",
                "solari-none-restir-off",
                "solari-svgf-restir-on",
                "solari-svgf-restir-off",
            ]
        );
        // A matrix of one combination is named after all its values.
        let one = super::parse(
            "[[step]]\nmatrix = { camera = [5], upscaler = [\"off\"] }",
            Path::new("p.toml"),
            None,
        )
        .unwrap();
        assert_eq!(captures(&one), ["cam5-off"]);
    }

    #[test]
    fn mistakes_are_reported_with_their_step() {
        let error = |text: &str| plan(text).unwrap_err();
        assert!(error("[[step]]\nset = { camera = 7 }").contains("step 1: camera 7"));
        assert!(error("[[step]]\nset = { camera = -1 }").contains("camera -1"));
        assert!(error("[[step]]\nset = { ao = \"ssgi\" }").contains("unknown AO technique `ssgi`"));
        assert!(error("[[step]]\nset = { upscaler = \"fsr5\" }").contains("unknown upscaler"));
        assert!(error("[[step]]\nset = { quality = \"max\" }").contains("unknown quality"));
        assert!(error("[[step]]\nset = { denoiser = \"oidn\" }").contains("unknown denoiser"));
        assert!(error("[[step]]\nset = { present = \"vrr\" }").contains("unknown present mode"));
        assert!(error("[[step]]\nset = { time_hours = 25.0 }").contains("time_hours 25"));
        assert!(error("[[step]]\nset = {}").contains("changes nothing"));
        assert!(error("[[step]]\nset = { fov = 90 }").contains("unknown field `fov`"));
        assert!(
            error("[[step]]\nset = { camera = 1 }\ncapture = { name = \"a\" }")
                .contains("exactly one of")
        );
        assert!(error("[[step]]\ncapture = { name = \"a b\" }").contains("file name"));
        assert!(
            error("[[step]]\ncapture = { name = \"a\" }\n[[step]]\ncapture = { name = \"A\" }")
                .contains("used twice")
        );
        assert!(error("[[step]]\ncapture = { name = \"a\", frames = 0 }").contains("at least 1"));
        assert!(error("[[step]]\nsettle = { seconds = -1.0 }").contains("0 or more"));
        // Both mistakes at once: a settle is not checked one error per run.
        let both = error("[[step]]\nsettle = { seconds = -1.0, stable_threshold = 0.0 }");
        assert!(both.contains("0 or more"), "{both}");
        assert!(both.contains("stable_threshold"), "{both}");
        assert!(
            error("[[step]]\nsettle = { seconds = 5.0, max_seconds = 2.0 }")
                .contains("max_seconds")
        );
        assert!(
            error("output = [0, 1080]\n[[step]]\ncapture = { name = \"a\" }").contains("output")
        );
        assert!(error("[[step]]\nsettle = {}").contains("captures nothing"));
        assert!(error("[[step]]\nmatrix = { camera = [] }").contains("empty list"));
        assert!(error("[[step]]\nmatrix = { name = \"x\" }").contains("at least one list"));
        assert!(
            error("[[step]]\nmatrix = { camera = [0, 1], name = \"{cam}\" }")
                .contains("not one of the matrix's lists")
        );
        // Two matrices whose names collide.
        assert!(
            error("[[step]]\nmatrix = { camera = [0] }\n[[step]]\nmatrix = { camera = [0] }")
                .contains("used twice")
        );
        // Every mistake at once, not just the first.
        let all = error("[[step]]\nset = { camera = 9 }\n[[step]]\nset = { ao = \"x\" }");
        assert!(all.contains("step 1") && all.contains("step 2"), "{all}");
    }

    #[test]
    fn a_settle_can_wait_for_a_still_picture() {
        let plan = plan(
            r#"
            [defaults]
            settle_until_stable = true
            settle_max_seconds = 12
            [[step]]
            settle = {}
            [[step]]
            settle = { until_stable = false }
            [[step]]
            settle = { stable_threshold = 0.2, max_seconds = 15 }
            [[step]]
            matrix = { camera = [1] }
            "#,
        )
        .unwrap();
        let settles: Vec<Settle> = plan
            .actions
            .iter()
            .filter_map(|action| match action {
                Action::Settle(settle) => Some(*settle),
                _ => None,
            })
            .collect();
        assert_eq!(
            settles
                .iter()
                .map(|s| (s.until_stable, s.stable_threshold, s.max_seconds))
                .collect::<Vec<_>>(),
            [
                (true, DEFAULT_STABLE_THRESHOLD, 12.0),
                (false, DEFAULT_STABLE_THRESHOLD, 12.0),
                (true, 0.2, 15.0),
                (true, DEFAULT_STABLE_THRESHOLD, 12.0),
            ]
        );
        assert!(
            super::parse(
                "[[step]]
settle = { stable_threshold = 0.0 }
[[step]]
capture = { name = \"a\" }",
                Path::new("p.toml"),
                None
            )
            .unwrap_err()
            .contains("stable_threshold")
        );
    }

    #[test]
    fn metered_exposure_reads_and_is_checked() {
        let plain = plan(
            "[[step]]
capture = { name = \"a\" }",
        )
        .unwrap();
        assert_eq!(plain.exposure, ExposureMode::Fixed);
        assert_eq!(plain.metering, Metering::default());
        let metered = plan(
            "exposure = \"metered\"
metering = { max_seconds = 9, speed = 4, set = { ao = \"hbao\" } }
[[step]]
capture = { name = \"a\" }",
        )
        .unwrap();
        assert_eq!(metered.exposure, ExposureMode::Metered);
        assert_eq!(metered.metering.max_seconds, 9.0);
        assert_eq!(metered.metering.speed, 4.0);
        // The reference state: the defaults, with what the plan changes.
        assert_eq!(metered.metering.set.ao, Some(AoTechnique::Hbao));
        assert_eq!(metered.metering.set.upscaler, Some(UpscalerTechnique::Off));
        assert_eq!(
            metered.metering.set.lighting,
            Some(LightingTechnique::Raster)
        );
        let error = |text: &str| plan(text).unwrap_err();
        assert!(
            error(
                "exposure = \"auto\"
[[step]]
capture = { name = \"a\" }"
            )
            .contains("unknown variant")
        );
        assert!(
            error(
                "exposure = \"metered\"
[[step]]
set = { auto_exposure = true }
[[step]]
capture = { name = \"a\" }"
            )
            .contains("cannot turn auto exposure on")
        );
        assert!(
            error(
                "metering = { set = { camera = 1 } }
[[step]]
capture = { name = \"a\" }"
            )
            .contains("rendering settings only")
        );
        assert!(
            error(
                "metering = { speed = 0 }
[[step]]
capture = { name = \"a\" }"
            )
            .contains("speed")
        );
    }

    #[test]
    fn a_capture_straight_after_a_set_is_a_warning() {
        let plan =
            plan("[[step]]\nset = { camera = 1 }\n[[step]]\ncapture = { name = \"a\" }").unwrap();
        assert_eq!(plan.warnings.len(), 1);
        assert!(plan.warnings[0].contains("`a`"));
    }

    #[test]
    fn too_large_a_matrix_is_refused() {
        let list = |n: usize| {
            format!(
                "[{}]",
                (0..n).map(|_| "\"cortao\"").collect::<Vec<_>>().join(",")
            )
        };
        let text = format!(
            "[[step]]\nmatrix = {{ ao = {}, upscaler = {} , quality = {} }}",
            list(30),
            list(30).replace("cortao", "off"),
            list(30).replace("cortao", "native")
        );
        assert!(plan(&text).unwrap_err().contains("combinations"));
    }

    #[test]
    fn the_plan_names_read_back_as_the_same_settings() {
        for ao in AoTechnique::ALL {
            assert_eq!(ao_from_name(ao_name(ao)), Some(ao));
        }
        for upscaler in UpscalerTechnique::ALL {
            assert_eq!(upscaler_from_name(upscaler_name(upscaler)), Some(upscaler));
        }
        for quality in UpscalerQuality::ALL {
            assert_eq!(quality_from_name(quality_name(quality)), Some(quality));
        }
        for lighting in LightingTechnique::ALL {
            assert_eq!(lighting_from_name(lighting_name(lighting)), Some(lighting));
        }
        for denoiser in SolariDenoiser::ALL {
            assert_eq!(SolariDenoiser::from_name(denoiser.name()), Some(denoiser));
        }
    }

    #[test]
    fn sets_merge_and_print_in_the_plan_names() {
        let mut state = Set {
            camera: Some(1),
            upscaler: Some(UpscalerTechnique::Xess),
            ..default()
        };
        state.merge(&Set {
            upscaler: Some(UpscalerTechnique::Off),
            solari_denoiser: Some(SolariDenoiser::DlssRayReconstruction),
            ..default()
        });
        assert_eq!(
            state.to_json(),
            serde_json::json!({ "camera": 1, "upscaler": "off", "solari_denoiser": "dlss-rr" })
        );
    }

    #[test]
    fn a_reference_plan_waits_for_samples_in_every_settle() {
        let plan = plan(
            r#"
            deterministic = true
            reference = "pathtraced"
            reference_samples = 2048
            [defaults]
            settle_frames = 10
            [[step]]
            set = { camera = 5, time_hours = 13, auto_exposure = false }
            [[step]]
            settle = {}
            [[step]]
            capture = { name = "n2048" }
            [[step]]
            settle = { samples = 4096 }
            [[step]]
            capture = { name = "n4096" }
            [[step]]
            matrix = { camera = [0, 2], name = "pathtraced-cam{camera}" }
            "#,
        )
        .unwrap();
        assert_eq!(
            plan.reference,
            Some(Reference {
                samples: 2048,
                max_seconds: DEFAULT_REFERENCE_MAX_SECONDS
            })
        );
        let samples: Vec<Option<u32>> = plan
            .actions
            .iter()
            .filter_map(|action| match action {
                Action::Settle(settle) => Some(settle.samples),
                _ => None,
            })
            .collect();
        assert_eq!(samples, [Some(2048), Some(4096), Some(2048), Some(2048)]);
        assert_eq!(
            captures(&plan),
            ["n2048", "n4096", "pathtraced-cam0", "pathtraced-cam2"]
        );

        // Without a reference there are no samples to wait for.
        assert!(plan_without_reference_samples_is_refused());
    }

    fn plan_without_reference_samples_is_refused() -> bool {
        let error = plan(
            r#"
            reference_samples = 64
            [[step]]
            settle = { samples = 64 }
            [[step]]
            capture = { name = "a" }
            "#,
        )
        .unwrap_err();
        error.contains("reference_samples and reference_max_seconds go with")
            && error.contains("settle samples")
    }

    #[test]
    fn a_reference_plan_is_deterministic_and_sets_only_where_to_look() {
        let error = plan(
            r#"
            reference = "pathtraced"
            reference_samples = 0
            [[step]]
            set = { camera = 0, upscaler = "dlss", denoiser = "svgf" }
            [[step]]
            matrix = { camera = [0], ao = ["hbao"], lighting = ["solari"], auto_exposure = [true] }
            "#,
        )
        .unwrap_err();
        assert!(error.contains("deterministic = true"), "{error}");
        assert!(
            error.contains("reference_samples must be at least 1"),
            "{error}"
        );
        assert!(
            error.contains(
                "`upscaler`, `solari_denoiser`, `ao`, `lighting`, `auto_exposure = true`"
            ),
            "{error}"
        );
        assert!(
            plan(
                r#"
                reference = "pathtrace"
                [[step]]
                capture = { name = "a" }
                "#
            )
            .is_err()
        );
        let state = reference_state();
        assert_eq!(state.lighting, Some(LightingTechnique::Solari));
        assert_eq!(state.solari_denoiser, Some(SolariDenoiser::None));
        assert_eq!(state.upscaler, Some(UpscalerTechnique::Off));
    }

    #[test]
    fn the_example_plans_are_valid() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/plans");
        let mut checked = 0;
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "toml") {
                let plan = load(&path, None).unwrap_or_else(|error| {
                    panic!("{}: {error}", path.display());
                });
                assert!(
                    plan.warnings.is_empty(),
                    "{}: {:?}",
                    path.display(),
                    plan.warnings
                );
                assert!(plan.captures() > 0);
                checked += 1;
            }
        }
        assert!(
            checked >= 2,
            "found {checked} plans in {}",
            folder.display()
        );
    }
}
