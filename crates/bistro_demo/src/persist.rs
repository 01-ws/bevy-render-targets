//! Settings that last from one run to the next, and the safe mode after a
//! run that did not end cleanly.
//!
//! **The settings file.** What is applied (never what is only staged, nor a
//! display change still waiting to be kept) is written to `settings.toml` in
//! the platform's config directory: `%APPDATA%\Bistro` on Windows,
//! `~/Library/Application Support/Bistro` on macOS, `$XDG_CONFIG_HOME/bistro`
//! (or `~/.config/bistro`) elsewhere; `BISTRO_SETTINGS_FILE=<path>` puts it
//! elsewhere and `BISTRO_SETTINGS_FILE=off` reads and writes none. The file
//! is TOML with a `version` ([`VERSION`]); an entry this build does not know,
//! or a value it cannot read, is ignored with a warning, and the rest is
//! used. It is written half a second after the last change, and on a clean
//! exit.
//!
//! **What wins at start.** A setting the command line or a `BISTRO_*`
//! variable gives wins over the file, and the file over the defaults. An
//! entry the environment sets for this run is not written back either: the
//! file keeps what it had for it.
//!
//! **Plans, benchmarks, the menu fuzz and the dev API** (`BISTRO_PLAN`, a
//! scripted benchmark, `--benchmark`, `BISTRO_MENU_FUZZ`, `BISTRO_DEV_API`,
//! `BISTRO_DETERMINISTIC`) set what they need themselves: they neither read
//! nor write the file, and never start in safe mode ([`automation`]).
//! Nothing is written while the player's benchmark (Esc > Run benchmark)
//! runs either.
//!
//! **Safe mode.** A marker file (`session.running`, beside the settings) is
//! written as the demo starts and removed on a clean exit (Quit, closing the
//! window). Found at the next start, it means the last run crashed, hung or
//! was killed: that run starts with the safe defaults (raster lighting, TAA,
//! no frame generation, CORTAO, a window at the size asked for) instead of
//! the file, and says so under the menu bar: "The last session did not end
//! cleanly; started with safe settings. Your saved settings are kept:
//! Restore". The file is not written until Restore or an Apply.
//! `BISTRO_NO_SAFE_MODE=1` skips it (and the marker) for automation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy::{
    pbr::ScreenSpaceAmbientOcclusionQualityLevel,
    picking::{Pickable, hover::Hovered},
    prelude::*,
    ui::Pressed,
    ui_widgets::{Activate, Button as UiButton},
    window::PrimaryWindow,
};
use bevy_cortao::Cortao;
use bevy_render_targets::{
    AoTechnique, CacaoQuality, HbaoQuality, LightingTechnique, RenderFeatures, SolariDenoiser,
    UpscalerQuality, UpscalerTechnique,
};

use crate::{
    ContactShadowLights, MainView, PerfKnobs, SceneDetail,
    apply::{Applied, Heavy, HeavyRead, Staged},
    bench::Bench,
    cli::{ao_from_name, lighting_from_name, quality_from_name, upscaler_from_name},
    clouds::Clouds,
    display::{DebugView, Presentation},
    is_fullscreen,
    settings::{PANEL_BG, PANEL_BORDER, PASS_BORDER, PASS_IDLE, WARN_COLOR, style_button},
    street_probe::ReflectionResolution,
};

/// The settings file's format. A file with a newer version is read for
/// what this build knows.
pub(crate) const VERSION: i64 = 1;
const FILE_NAME: &str = "settings.toml";
const MARKER_NAME: &str = "session.running";
/// How long the settings stay unchanged before they are written.
const SAVE_DELAY: f64 = 0.5;

/// The line under the menu bar in safe mode.
pub(crate) const SAFE_MODE_NOTICE: &str = "The last session did not end cleanly; started with safe settings. Your saved settings are kept:";

// --- What the file holds ------------------------------------------------

/// One entry's value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Value {
    Bool(bool),
    Name(&'static str),
    Number(f64),
    /// An FPS limit; 0 in the file is none.
    Limit(Option<u32>),
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Bool,
    Names(&'static [&'static str]),
    Number { min: f64, max: f64 },
    Limit,
}

impl Kind {
    fn read(self, value: &toml::Value) -> Option<Value> {
        match self {
            Self::Bool => value.as_bool().map(Value::Bool),
            Self::Names(names) => {
                let name = value.as_str()?;
                names
                    .iter()
                    .copied()
                    .find(|known| *known == name)
                    .map(Value::Name)
            }
            Self::Number { min, max } => value
                .as_float()
                .or_else(|| value.as_integer().map(|number| number as f64))
                .filter(|number| (min..=max).contains(number))
                .map(Value::Number),
            Self::Limit => {
                let limit = value.as_integer()?;
                match limit {
                    0 => Some(Value::Limit(None)),
                    1..=1000 => Some(Value::Limit(Some(limit as u32))),
                    _ => None,
                }
            }
        }
    }

    fn expected(self) -> String {
        match self {
            Self::Bool => "true or false".into(),
            Self::Names(names) => names
                .iter()
                .map(|name| format!("\"{name}\""))
                .collect::<Vec<_>>()
                .join(", "),
            Self::Number { min, max } => format!("a number from {min} to {max}"),
            Self::Limit => "0 (none) or frames a second up to 1000".into(),
        }
    }
}

/// An entry of the file: `section.key`, what it holds, and the variables
/// that set it for a run (and then win over it).
pub(crate) struct Entry {
    pub key: &'static str,
    kind: Kind,
    env: &'static [&'static str],
}

const UPSCALERS: &[&str] = &["off", "fsr1", "fsr31", "fsr4", "dlss", "xess", "metalfx"];
const QUALITIES: &[&str] = &["native", "quality", "balanced", "performance", "ultra"];
const AOS: &[&str] = &["cortao", "vbao", "cacao", "hbao", "off"];
const LIGHTINGS: &[&str] = &["raster", "solari"];
const DENOISERS: &[&str] = &["none", "svgf", "dlss-rr", "metalfx-denoiser"];
const LEVELS: &[&str] = &["low", "medium", "high", "ultra"];
const HIGH_LOW: &[&str] = &["high", "low"];
const FULL_HALF: &[&str] = &["full", "half"];
const CONTACT: &[&str] = &["off", "sun", "sun-and-lamps"];

const fn entry(key: &'static str, kind: Kind, env: &'static [&'static str]) -> Entry {
    Entry { key, kind, env }
}

/// Everything the file holds, in the order it is written. The Graphics and
/// Display menus' rows, the Level menu's switches, the performance overlay,
/// and the reflection resolution slider; the other sliders tune the scene
/// and are not kept.
pub(crate) const ENTRIES: &[Entry] = &[
    entry(
        "graphics.upscaler",
        Kind::Names(UPSCALERS),
        &["BISTRO_UPSCALER"],
    ),
    entry(
        "graphics.upscaler_quality",
        Kind::Names(QUALITIES),
        &["BISTRO_QUALITY"],
    ),
    entry(
        "graphics.frame_generation",
        Kind::Bool,
        &["BISTRO_FRAMEGEN"],
    ),
    entry(
        "graphics.ambient_occlusion",
        Kind::Names(AOS),
        &["BISTRO_AO"],
    ),
    entry("graphics.vbao_quality", Kind::Names(LEVELS), &[]),
    entry("graphics.cacao_quality", Kind::Names(LEVELS), &[]),
    entry(
        "graphics.cacao_half_resolution",
        Kind::Bool,
        &["BISTRO_CACAO_HALF"],
    ),
    entry("graphics.hbao_quality", Kind::Names(LEVELS), &[]),
    entry("graphics.hbao_half_resolution", Kind::Bool, &[]),
    entry(
        "graphics.cortao_half_resolution",
        Kind::Bool,
        &["BISTRO_CORTAO_HALF"],
    ),
    entry(
        "graphics.lighting",
        Kind::Names(LIGHTINGS),
        &["BISTRO_LIGHTING"],
    ),
    entry(
        "graphics.solari_denoiser",
        Kind::Names(DENOISERS),
        &["BISTRO_SOLARI_DENOISER"],
    ),
    // A denoiser from the environment brings its own ReSTIR setting.
    entry(
        "graphics.solari_restir",
        Kind::Bool,
        &["BISTRO_SOLARI_RESTIR", "BISTRO_SOLARI_DENOISER"],
    ),
    entry("graphics.sun_shadows", Kind::Bool, &["BISTRO_SUN_SHADOWS"]),
    entry(
        "graphics.shadow_quality",
        Kind::Names(HIGH_LOW),
        &["BISTRO_PROFILE"],
    ),
    entry(
        "graphics.contact_shadows",
        Kind::Names(CONTACT),
        &["BISTRO_CONTACT_SHADOWS"],
    ),
    entry(
        "graphics.lamp_range",
        Kind::Names(FULL_HALF),
        &["BISTRO_PROFILE", "BISTRO_LIGHT_RANGE_SCALE"],
    ),
    entry(
        "graphics.cloud_quality",
        Kind::Names(HIGH_LOW),
        &["BISTRO_PROFILE", "BISTRO_CLOUD_STEPS"],
    ),
    entry(
        "graphics.translucency",
        Kind::Bool,
        &["BISTRO_TRANSLUCENCY", "BISTRO_NO_TRANSMISSION"],
    ),
    entry(
        "graphics.reflection_resolution",
        Kind::Number {
            min: 25.0,
            max: 100.0,
        },
        &["BISTRO_REFLECTION_RES"],
    ),
    entry("display.fullscreen", Kind::Bool, &["BISTRO_FULLSCREEN"]),
    entry("display.vsync", Kind::Bool, &["BISTRO_PRESENT"]),
    entry("display.fps_limit", Kind::Limit, &["BISTRO_FPS_LIMIT"]),
    entry("level.lamps", Kind::Bool, &["BISTRO_NO_PRACTICAL_LIGHTS"]),
    entry("level.clouds", Kind::Bool, &["BISTRO_CLOUDS"]),
    entry("level.cloud_shade", Kind::Bool, &["BISTRO_CLOUD_SHADE"]),
    entry("level.auto_exposure", Kind::Bool, &["BISTRO_AUTO_EXPOSURE"]),
    entry("debug.performance_overlay", Kind::Bool, &[]),
];

const SECTIONS: [&str; 4] = ["graphics", "display", "level", "debug"];

/// Settings as the file holds them: `None` for an entry it does not have.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Saved(BTreeMap<&'static str, Value>);

impl Saved {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn get(&self, key: &str) -> Option<Value> {
        self.0.get(key).copied()
    }

    fn set(&mut self, key: &'static str, value: Value) {
        self.0.insert(key, value);
    }

    fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(on) => Some(on),
            _ => None,
        }
    }

    fn name(&self, key: &str) -> Option<&'static str> {
        match self.get(key)? {
            Value::Name(name) => Some(name),
            _ => None,
        }
    }

    pub(crate) fn fullscreen(&self) -> Option<bool> {
        self.bool("display.fullscreen")
    }

    pub(crate) fn vsync(&self) -> Option<bool> {
        self.bool("display.vsync")
    }

    /// Without the entries a variable in `env` sets for this run: what the
    /// file still decides.
    pub(crate) fn without_env(&self, env: &dyn Fn(&str) -> bool) -> Self {
        Self(
            self.0
                .iter()
                .filter(|(key, _)| {
                    ENTRIES
                        .iter()
                        .find(|entry| entry.key == **key)
                        .is_none_or(|entry| !entry.env.iter().any(|name| env(name)))
                })
                .map(|(key, value)| (*key, *value))
                .collect(),
        )
    }

    /// What is written: `current`, except that an entry a variable sets
    /// for this run keeps what the file had (or stays out of it).
    pub(crate) fn for_saving(current: &Self, file: &Self, env: &dyn Fn(&str) -> bool) -> Self {
        let mut saved = Self::default();
        for entry in ENTRIES {
            let from = if entry.env.iter().any(|name| env(name)) {
                file
            } else {
                current
            };
            if let Some(value) = from.get(entry.key) {
                saved.set(entry.key, value);
            }
        }
        saved
    }

    /// The heavy settings with the file's values over `running`'s.
    pub(crate) fn heavy_over(&self, running: &Heavy) -> Heavy {
        let mut heavy = *running;
        if let Some(upscaler) = self.name("graphics.upscaler").and_then(upscaler_from_name) {
            heavy.upscaler = upscaler;
        }
        if let Some(quality) = self
            .name("graphics.upscaler_quality")
            .and_then(quality_from_name)
        {
            heavy.upscaler_quality = quality;
        }
        if let Some(on) = self.bool("graphics.frame_generation") {
            heavy.frame_generation = on;
        }
        if let Some(ao) = self
            .name("graphics.ambient_occlusion")
            .and_then(ao_from_name)
        {
            heavy.ao = ao;
        }
        if let Some(half) = self.bool("graphics.cacao_half_resolution") {
            heavy.cacao_half = half;
        }
        if let Some(half) = self.bool("graphics.hbao_half_resolution") {
            heavy.hbao_half = half;
        }
        if let Some(half) = self.bool("graphics.cortao_half_resolution") {
            heavy.cortao_half = half;
        }
        if let Some(lighting) = self.name("graphics.lighting").and_then(lighting_from_name) {
            heavy.lighting = lighting;
        }
        if let Some(denoiser) = self
            .name("graphics.solari_denoiser")
            .and_then(SolariDenoiser::from_name)
        {
            heavy.denoiser = denoiser;
        }
        if let Some(on) = self.bool("graphics.solari_restir") {
            heavy.restir = on;
        }
        if let Some(Value::Number(percent)) = self.get("graphics.reflection_resolution") {
            heavy.reflection_percent = percent as f32;
        }
        if let Some(on) = self.fullscreen() {
            heavy.fullscreen = on;
        }
        if let Some(on) = self.bool("display.vsync") {
            heavy.vsync = on;
        }
        heavy
    }

    /// Writes the light settings the file has.
    pub(crate) fn write_light(&self, light: &mut Light) {
        if let Some(quality) = self.name("graphics.vbao_quality").and_then(vbao_from_name) {
            light.features.gtao_quality = quality;
        }
        if let Some(quality) = self
            .name("graphics.cacao_quality")
            .and_then(cacao_from_name)
        {
            light.features.cacao_quality = quality;
        }
        if let Some(quality) = self.name("graphics.hbao_quality").and_then(hbao_from_name) {
            light.features.hbao_quality = quality;
        }
        if let Some(detail) = light.detail.as_deref_mut() {
            if let Some(high) = self.name("graphics.shadow_quality") {
                detail.shadows_high = high == "high";
            }
            if let Some(contact) = self
                .name("graphics.contact_shadows")
                .and_then(contact_from_name)
            {
                detail.contact_shadows = contact;
            }
            if let Some(full) = self.name("graphics.lamp_range") {
                detail.lamp_range_full = full == "full";
            }
            if let Some(high) = self.name("graphics.cloud_quality") {
                detail.clouds_high = high == "high";
            }
        }
        if let Some(knobs) = light.knobs.as_deref_mut() {
            if let Some(on) = self.bool("graphics.sun_shadows") {
                knobs.sun_shadows = on;
            }
            if let Some(on) = self.bool("graphics.translucency") {
                knobs.translucency = on;
            }
            if let Some(on) = self.bool("level.lamps") {
                knobs.practical_lights = on;
            }
            if let Some(on) = self.bool("level.auto_exposure") {
                knobs.auto_exposure = on;
            }
        }
        if let Some(on) = self.bool("level.clouds") {
            light.clouds.enabled = on;
        }
        if let Some(on) = self.bool("level.cloud_shade") {
            light.clouds.shade = on;
        }
        if let Some(Value::Limit(limit)) = self.get("display.fps_limit") {
            light.fps_limit = limit;
        }
        if let Some(on) = self.bool("debug.performance_overlay") {
            light.performance_overlay = on;
        }
    }

    /// The settings as they are, to write.
    pub(crate) fn capture(heavy: &Heavy, light: &LightValues) -> Self {
        let mut saved = Self::default();
        let mut name = |key: &'static str, names: &'static [&'static str], wanted: &str| {
            if let Some(known) = names.iter().copied().find(|known| *known == wanted) {
                saved.set(key, Value::Name(known));
            }
        };
        name(
            "graphics.upscaler",
            UPSCALERS,
            upscaler_name(heavy.upscaler),
        );
        name(
            "graphics.upscaler_quality",
            QUALITIES,
            quality_name(heavy.upscaler_quality),
        );
        name("graphics.ambient_occlusion", AOS, ao_name(heavy.ao));
        name(
            "graphics.vbao_quality",
            LEVELS,
            vbao_name(light.vbao_quality),
        );
        name(
            "graphics.cacao_quality",
            LEVELS,
            cacao_name(light.cacao_quality),
        );
        name(
            "graphics.hbao_quality",
            LEVELS,
            hbao_name(light.hbao_quality),
        );
        name(
            "graphics.lighting",
            LIGHTINGS,
            lighting_name(heavy.lighting),
        );
        name("graphics.solari_denoiser", DENOISERS, heavy.denoiser.name());
        if let Some(detail) = &light.detail {
            name(
                "graphics.shadow_quality",
                HIGH_LOW,
                if detail.shadows_high { "high" } else { "low" },
            );
            name(
                "graphics.contact_shadows",
                CONTACT,
                contact_name(detail.contact_shadows),
            );
            name(
                "graphics.lamp_range",
                FULL_HALF,
                if detail.lamp_range_full {
                    "full"
                } else {
                    "half"
                },
            );
            name(
                "graphics.cloud_quality",
                HIGH_LOW,
                if detail.clouds_high { "high" } else { "low" },
            );
        }
        let mut flag = |key: &'static str, on: bool| saved.set(key, Value::Bool(on));
        flag("graphics.frame_generation", heavy.frame_generation);
        flag("graphics.cacao_half_resolution", heavy.cacao_half);
        flag("graphics.hbao_half_resolution", heavy.hbao_half);
        flag("graphics.cortao_half_resolution", heavy.cortao_half);
        flag("graphics.solari_restir", heavy.restir);
        flag("display.fullscreen", heavy.fullscreen);
        flag("display.vsync", heavy.vsync);
        flag("level.clouds", light.clouds);
        flag("level.cloud_shade", light.cloud_shade);
        flag("debug.performance_overlay", light.performance_overlay);
        if let Some(knobs) = &light.knobs {
            flag("graphics.sun_shadows", knobs.sun_shadows);
            flag("graphics.translucency", knobs.translucency);
            flag("level.lamps", knobs.practical_lights);
            flag("level.auto_exposure", knobs.auto_exposure);
        }
        saved.set(
            "graphics.reflection_resolution",
            Value::Number(f64::from(heavy.reflection_percent.round())),
        );
        saved.set("display.fps_limit", Value::Limit(light.fps_limit));
        saved
    }

    /// The file's text.
    pub(crate) fn to_toml(&self) -> String {
        let mut text = format!(
            "# Bistro demo settings, written when a setting is applied.\n\
             # BISTRO_* variables win over what is here; see docs/bistro.md,\n\
             # \"Applying settings\".\n\
             version = {VERSION}\n"
        );
        for section in SECTIONS {
            let entries: Vec<String> = ENTRIES
                .iter()
                .filter_map(|entry| {
                    let (of, key) = entry.key.split_once('.')?;
                    let value = self.get(entry.key)?;
                    (of == section).then(|| format!("{key} = {}", value_text(value)))
                })
                .collect();
            if !entries.is_empty() {
                text.push_str(&format!("\n[{section}]\n{}\n", entries.join("\n")));
            }
        }
        text
    }
}

fn value_text(value: Value) -> String {
    match value {
        Value::Bool(on) => on.to_string(),
        Value::Name(name) => format!("\"{name}\""),
        Value::Number(number) => format!("{number:?}"),
        Value::Limit(limit) => limit.unwrap_or(0).to_string(),
    }
}

/// Reads the file's text: what it holds, and a warning for each entry that
/// is ignored.
pub(crate) fn parse(text: &str) -> (Saved, Vec<String>) {
    let mut warnings = Vec::new();
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(error) => {
            let error = error.to_string();
            let first = error.lines().next().unwrap_or("not TOML");
            return (
                Saved::default(),
                vec![format!("not read ({first}); the defaults are used")],
            );
        }
    };
    match table.get("version") {
        Some(toml::Value::Integer(VERSION)) => {}
        Some(toml::Value::Integer(version)) if *version > VERSION => warnings.push(format!(
            "version {version} is newer than this build's {VERSION}: what this build knows is read"
        )),
        Some(other) => warnings.push(format!(
            "version {other} is not one this build reads; read as {VERSION}"
        )),
        None => warnings.push(format!("no version; read as {VERSION}")),
    }
    let mut saved = Saved::default();
    for (section, values) in &table {
        if section == "version" {
            continue;
        }
        let Some(values) = values.as_table() else {
            warnings.push(format!("`{section}` is not a section; ignored"));
            continue;
        };
        for (key, value) in values {
            let full = format!("{section}.{key}");
            let Some(entry) = ENTRIES.iter().find(|entry| entry.key == full) else {
                warnings.push(format!("`{full}` is not a setting; ignored"));
                continue;
            };
            match entry.kind.read(value) {
                Some(value) => saved.set(entry.key, value),
                None => warnings.push(format!(
                    "`{full} = {value}` is not valid ({}); ignored",
                    entry.kind.expected()
                )),
            }
        }
    }
    (saved, warnings)
}

// --- Names --------------------------------------------------------------

fn upscaler_name(technique: UpscalerTechnique) -> &'static str {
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

fn quality_name(quality: UpscalerQuality) -> &'static str {
    match quality {
        UpscalerQuality::NativeAa => "native",
        UpscalerQuality::Quality => "quality",
        UpscalerQuality::Balanced => "balanced",
        UpscalerQuality::Performance => "performance",
        UpscalerQuality::UltraPerformance => "ultra",
    }
}

fn ao_name(technique: AoTechnique) -> &'static str {
    match technique {
        AoTechnique::Cortao => "cortao",
        AoTechnique::BevyVbao => "vbao",
        AoTechnique::Cacao => "cacao",
        AoTechnique::Hbao => "hbao",
        AoTechnique::Off => "off",
    }
}

fn lighting_name(technique: LightingTechnique) -> &'static str {
    match technique {
        LightingTechnique::Raster => "raster",
        LightingTechnique::Solari => "solari",
    }
}

fn vbao_name(quality: ScreenSpaceAmbientOcclusionQualityLevel) -> &'static str {
    match quality {
        ScreenSpaceAmbientOcclusionQualityLevel::Low => "low",
        ScreenSpaceAmbientOcclusionQualityLevel::Medium => "medium",
        ScreenSpaceAmbientOcclusionQualityLevel::High => "high",
        ScreenSpaceAmbientOcclusionQualityLevel::Ultra => "ultra",
        // A custom level is not one the menu sets: not kept.
        _ => "",
    }
}

fn vbao_from_name(name: &str) -> Option<ScreenSpaceAmbientOcclusionQualityLevel> {
    Some(match name {
        "low" => ScreenSpaceAmbientOcclusionQualityLevel::Low,
        "medium" => ScreenSpaceAmbientOcclusionQualityLevel::Medium,
        "high" => ScreenSpaceAmbientOcclusionQualityLevel::High,
        "ultra" => ScreenSpaceAmbientOcclusionQualityLevel::Ultra,
        _ => return None,
    })
}

fn cacao_name(quality: CacaoQuality) -> &'static str {
    match quality {
        CacaoQuality::Low => "low",
        CacaoQuality::Medium => "medium",
        CacaoQuality::High => "high",
        CacaoQuality::Ultra => "ultra",
    }
}

fn cacao_from_name(name: &str) -> Option<CacaoQuality> {
    CacaoQuality::ALL
        .into_iter()
        .find(|quality| cacao_name(*quality) == name)
}

fn hbao_name(quality: HbaoQuality) -> &'static str {
    match quality {
        HbaoQuality::Low => "low",
        HbaoQuality::Medium => "medium",
        HbaoQuality::High => "high",
        HbaoQuality::Ultra => "ultra",
    }
}

fn hbao_from_name(name: &str) -> Option<HbaoQuality> {
    HbaoQuality::ALL
        .into_iter()
        .find(|quality| hbao_name(*quality) == name)
}

fn contact_name(contact: ContactShadowLights) -> &'static str {
    match contact {
        ContactShadowLights::Off => "off",
        ContactShadowLights::Sun => "sun",
        ContactShadowLights::SunAndLamps => "sun-and-lamps",
    }
}

fn contact_from_name(name: &str) -> Option<ContactShadowLights> {
    Some(match name {
        "off" => ContactShadowLights::Off,
        "sun" => ContactShadowLights::Sun,
        "sun-and-lamps" => ContactShadowLights::SunAndLamps,
        _ => return None,
    })
}

// --- The light settings' homes ------------------------------------------

/// Where the light settings are written.
pub(crate) struct Light<'a> {
    pub features: &'a mut RenderFeatures,
    pub detail: Option<Mut<'a, SceneDetail>>,
    pub knobs: Option<Mut<'a, PerfKnobs>>,
    pub clouds: &'a mut Clouds,
    pub fps_limit: Option<u32>,
    pub performance_overlay: bool,
}

/// The light settings as they are, to save.
pub(crate) struct LightValues {
    pub vbao_quality: ScreenSpaceAmbientOcclusionQualityLevel,
    pub cacao_quality: CacaoQuality,
    pub hbao_quality: HbaoQuality,
    pub detail: Option<SceneDetail>,
    pub knobs: Option<PerfKnobs>,
    pub clouds: bool,
    pub cloud_shade: bool,
    pub fps_limit: Option<u32>,
    pub performance_overlay: bool,
}

// --- Where the file is, and who reads it ----------------------------------

/// Why this run neither reads nor writes the settings file, if it does
/// not: a plan, a benchmark or the menu fuzz sets what it needs itself.
pub(crate) fn automation(var: &dyn Fn(&str) -> Option<String>, benchmark: bool) -> Option<String> {
    let flag = |name: &str| {
        var(name).is_some_and(|value| {
            value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
        })
    };
    if var("BISTRO_PLAN").is_some() {
        return Some("a capture plan runs (BISTRO_PLAN)".into());
    }
    if var("BISTRO_BENCH_SECONDS").is_some()
        || var("BISTRO_BENCH_MOTION").as_deref() == Some("tour")
    {
        return Some(
            "a scripted benchmark runs (BISTRO_BENCH_SECONDS, BISTRO_BENCH_MOTION=tour)".into(),
        );
    }
    if benchmark {
        return Some("the benchmark runs (--benchmark)".into());
    }
    if var("BISTRO_MENU_FUZZ").is_some() {
        return Some("the menu fuzz runs (BISTRO_MENU_FUZZ)".into());
    }
    if !matches!(
        crate::dev_api::port_from(var(crate::dev_api::ENV).as_deref()),
        Ok(None)
    ) {
        return Some("the dev API runs (BISTRO_DEV_API)".into());
    }
    if flag("BISTRO_DETERMINISTIC") {
        return Some("determinism mode (BISTRO_DETERMINISTIC)".into());
    }
    if var("BISTRO_SETTINGS_FILE").is_some_and(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no" | ""
        )
    }) {
        return Some("BISTRO_SETTINGS_FILE=off".into());
    }
    None
}

/// The settings file: `BISTRO_SETTINGS_FILE`, else `settings.toml` in the
/// platform's config directory.
pub(crate) fn settings_path(var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(path) = var("BISTRO_SETTINGS_FILE") {
        return Some(PathBuf::from(path));
    }
    config_dir(std::env::consts::OS, var).map(|dir| dir.join(FILE_NAME))
}

/// `%APPDATA%\Bistro`, `~/Library/Application Support/Bistro`,
/// `$XDG_CONFIG_HOME/bistro` or `~/.config/bistro`.
pub(crate) fn config_dir(os: &str, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    match os {
        "windows" => set("APPDATA").map(|dir| dir.join("Bistro")),
        "macos" | "ios" => set("HOME").map(|home| home.join("Library/Application Support/Bistro")),
        _ => set("XDG_CONFIG_HOME")
            .or_else(|| set("HOME").map(|home| home.join(".config")))
            .map(|dir| dir.join("bistro")),
    }
}

/// How this run treats the settings file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Neither read nor written, and why.
    Off(String),
    /// Read at start, written on change.
    Normal,
    /// The last run did not end cleanly: safe defaults; the file is kept.
    Safe,
}

/// The safe mode's state.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SafeMode {
    /// The file's settings, for Restore.
    pub kept: Saved,
    /// Restore was pressed, or an Apply made: the notice goes, and the
    /// file is written again.
    pub resolved: bool,
}

/// The settings file for this run.
#[derive(Resource, Debug)]
pub(crate) struct Persistence {
    pub mode: Mode,
    path: Option<PathBuf>,
    marker: Option<PathBuf>,
    /// The file as read.
    file: Saved,
    /// What this run starts with from the file: without what the
    /// environment sets; nothing in safe mode.
    pub start: Saved,
    pub safe: Option<SafeMode>,
    /// What to log once the log is up.
    notes: Vec<String>,
    warnings: Vec<String>,
    last_written: Option<Saved>,
    changed_at: Option<f64>,
    /// Restore was pressed and its Apply is to come.
    restoring: bool,
}

impl Persistence {
    /// Reads the file and the marker as the demo starts (before the app is
    /// built: the window's mode and present mode come from it).
    pub(crate) fn begin(benchmark: bool) -> Self {
        let var = |name: &str| std::env::var(name).ok();
        Self::begin_with(&var, benchmark)
    }

    pub(crate) fn begin_with(var: &dyn Fn(&str) -> Option<String>, benchmark: bool) -> Self {
        let mut persistence = Self {
            mode: Mode::Normal,
            path: None,
            marker: None,
            file: Saved::default(),
            start: Saved::default(),
            safe: None,
            notes: Vec::new(),
            warnings: Vec::new(),
            last_written: None,
            changed_at: None,
            restoring: false,
        };
        if let Some(reason) = automation(var, benchmark) {
            persistence
                .notes
                .push(format!("settings: the settings file is not used: {reason}"));
            persistence.mode = Mode::Off(reason);
            return persistence;
        }
        let Some(path) = settings_path(var) else {
            let reason = "no config directory (APPDATA, HOME or XDG_CONFIG_HOME)".to_string();
            persistence
                .warnings
                .push(format!("settings: not kept between runs: {reason}"));
            persistence.mode = Mode::Off(reason);
            return persistence;
        };
        let (file, warnings) = match std::fs::read_to_string(&path) {
            Ok(text) => parse(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (Saved::default(), Vec::new())
            }
            Err(error) => (
                Saved::default(),
                vec![format!("not read ({error}); the defaults are used")],
            ),
        };
        persistence.warnings.extend(
            warnings
                .into_iter()
                .map(|warning| format!("settings: {}: {warning}", path.display())),
        );
        let env = |name: &str| var(name).is_some();
        let from_file = file.without_env(&env);
        persistence.notes.push(format!(
            "settings: {} ({} of {} entries read; the environment sets the rest)",
            path.display(),
            from_file.len(),
            file.len()
        ));

        let no_safe_mode = var("BISTRO_NO_SAFE_MODE").is_some_and(|value| value != "0");
        let marker = path.with_file_name(MARKER_NAME);
        let crashed = !no_safe_mode && marker.exists();
        if !no_safe_mode {
            match begin_session(&marker) {
                Ok(()) => persistence.marker = Some(marker),
                Err(error) => persistence.warnings.push(format!(
                    "settings: cannot write {} ({error}); a crash will not be noticed",
                    marker.display()
                )),
            }
        }
        if crashed {
            persistence.warnings.push(
                "settings: the last session did not end cleanly: started with safe settings; the saved ones are kept (Restore under the menu bar)".into(),
            );
            persistence.mode = Mode::Safe;
            persistence.safe = Some(SafeMode {
                kept: from_file,
                resolved: false,
            });
        } else {
            persistence.start = from_file;
        }
        persistence.last_written = Some(file.clone());
        persistence.file = file;
        persistence.path = Some(path);
        persistence
    }

    /// The settings are written: not in a run that does not use the file,
    /// not in safe mode before Restore or an Apply.
    fn saving(&self) -> bool {
        self.path.is_some()
            && !matches!(self.mode, Mode::Off(_))
            && self.safe.as_ref().is_none_or(|safe| safe.resolved)
    }

    /// A clean exit: the marker goes.
    pub(crate) fn end_session(&mut self) {
        if let Some(marker) = self.marker.take() {
            end_session(&marker);
        }
    }

    fn write(&mut self, saved: Saved) {
        let Some(path) = &self.path else {
            return;
        };
        match write_file(path, &saved.to_toml()) {
            Ok(()) => {
                debug!("settings: written to {}", path.display());
                self.file = saved.clone();
                self.last_written = Some(saved);
            }
            Err(error) => {
                warn!("settings: cannot write {}: {error}", path.display());
                // Not every frame.
                self.last_written = Some(saved);
            }
        }
    }
}

/// Writes the marker of a running session.
pub(crate) fn begin_session(marker: &Path) -> std::io::Result<()> {
    if let Some(dir) = marker.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        marker,
        format!(
            "pid {}\nThe Bistro demo is running, or did not end cleanly.\n",
            std::process::id()
        ),
    )
}

/// Removes it on a clean exit.
pub(crate) fn end_session(marker: &Path) {
    let _ = std::fs::remove_file(marker);
}

/// Writes `text` to `path` whole: to a file beside it, then renamed over it.
fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("toml.partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}

// --- In the app ------------------------------------------------------------

pub(crate) struct PersistPlugin;

impl Plugin for PersistPlugin {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<Persistence>() {
            app.insert_resource(Persistence::begin(false));
        }
        app.add_message::<RestoreMessage>()
            .add_systems(
                Startup,
                (log_persistence, apply_saved_at_start.after(crate::setup)),
            )
            .add_systems(PostStartup, spawn_notice)
            .add_systems(Update, (restore, update_notice))
            // After `bevy_window`'s `exit_on_all_closed` (Last, `ExitSystems`)
            // and Bevy's `OnAppExitSystems`: the AppExit of a window that was
            // closed is written there, in this same schedule, and without the
            // order `save_settings` reads the exit before it exists: the
            // session marker then stays behind, and the next run starts in
            // safe mode after a perfectly clean exit.
            .add_systems(
                Last,
                save_settings
                    .after(bevy::window::ExitSystems)
                    .after(bevy::app::OnAppExitSystems),
            )
            .add_observer(on_restore_button);
    }
}

fn log_persistence(persistence: Res<Persistence>) {
    for note in &persistence.notes {
        info!("{note}");
    }
    for warning in &persistence.warnings {
        warn!("{warning}");
    }
}

/// Puts the file's settings in place as the scene is set up, after
/// `setup` made the camera and the scene's settings (the window's mode and
/// present mode were set when it was made).
#[allow(clippy::too_many_arguments)]
fn apply_saved_at_start(
    persistence: Res<Persistence>,
    mut cameras: Query<(&mut RenderFeatures, &mut Cortao), MainView>,
    detail: Option<ResMut<SceneDetail>>,
    knobs: Option<ResMut<PerfKnobs>>,
    mut clouds: ResMut<Clouds>,
    mut presentation: ResMut<Presentation>,
    mut debug: ResMut<DebugView>,
    mut reflection: Option<ResMut<ReflectionResolution>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let start = &persistence.start;
    if start.is_empty() {
        return;
    }
    let Ok((mut features, mut cortao)) = cameras.single_mut() else {
        return;
    };
    let running = Heavy::of(
        &features,
        &cortao,
        reflection
            .as_deref()
            .map_or(100.0, |reflection| reflection.percent),
        windows.single().is_ok_and(is_fullscreen),
        presentation.vsync,
    );
    let heavy = start.heavy_over(&running);
    *features = heavy.features(&features);
    cortao.half_resolution = heavy.cortao_half;
    if let Some(reflection) = reflection.as_mut() {
        reflection.percent = heavy.reflection_percent;
    }
    presentation.vsync = heavy.vsync;
    let mut light = Light {
        features: &mut features,
        detail: detail.map(Into::into),
        knobs: knobs.map(Into::into),
        clouds: &mut clouds,
        fps_limit: presentation.fps_limit,
        performance_overlay: debug.stats,
    };
    start.write_light(&mut light);
    let (fps_limit, overlay) = (light.fps_limit, light.performance_overlay);
    presentation.fps_limit = fps_limit;
    debug.stats = overlay;
    info!("settings: started with {} saved settings", start.len());
}

/// What the safe mode's Restore asks for.
#[derive(Message, Clone, Copy, Debug)]
pub(crate) struct RestoreMessage;

/// Restore: the light settings at once, the heavy ones staged and applied
/// (priced by the GPU memory gate like any Apply; a display change is
/// confirmed like any other).
#[allow(clippy::too_many_arguments)]
fn restore(
    mut requests: MessageReader<RestoreMessage>,
    mut persistence: ResMut<Persistence>,
    mut staged: ResMut<Staged>,
    mut cameras: Query<(&mut RenderFeatures, &Cortao), MainView>,
    detail: Option<ResMut<SceneDetail>>,
    knobs: Option<ResMut<PerfKnobs>>,
    mut clouds: ResMut<Clouds>,
    mut presentation: ResMut<Presentation>,
    mut debug: ResMut<DebugView>,
    reflection: Option<Res<ReflectionResolution>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    if requests.read().count() == 0 {
        return;
    }
    let Some(kept) = persistence.safe.as_ref().map(|safe| safe.kept.clone()) else {
        return;
    };
    let Ok((mut features, cortao)) = cameras.single_mut() else {
        return;
    };
    let running = Heavy::of(
        &features,
        cortao,
        reflection
            .as_deref()
            .map_or(100.0, |reflection| reflection.percent),
        windows.single().is_ok_and(is_fullscreen),
        presentation.vsync,
    );
    let mut light = Light {
        features: &mut features,
        detail: detail.map(Into::into),
        knobs: knobs.map(Into::into),
        clouds: &mut clouds,
        fps_limit: presentation.fps_limit,
        performance_overlay: debug.stats,
    };
    kept.write_light(&mut light);
    let (fps_limit, overlay) = (light.fps_limit, light.performance_overlay);
    presentation.fps_limit = fps_limit;
    debug.stats = overlay;
    staged.stage(kept.heavy_over(&running), &running);
    info!(
        "settings: restoring the saved settings ({} to apply)",
        staged.fields().len()
    );
    if staged.is_empty() {
        if let Some(safe) = persistence.safe.as_mut() {
            safe.resolved = true;
        }
    } else {
        staged.request_apply();
        persistence.restoring = true;
    }
}

/// Writes the settings when they have been still for [`SAVE_DELAY`], and
/// on a clean exit (then the session's marker goes too).
#[allow(clippy::too_many_arguments)]
fn save_settings(
    mut persistence: ResMut<Persistence>,
    heavy: HeavyRead,
    cameras: Query<&RenderFeatures, MainView>,
    detail: Option<Res<SceneDetail>>,
    knobs: Option<Res<PerfKnobs>>,
    clouds: Res<Clouds>,
    presentation: Res<Presentation>,
    debug: Res<DebugView>,
    confirm: Res<crate::apply::DisplayConfirm>,
    bench: Option<Res<Bench>>,
    time: Res<Time<Real>>,
    mut applied: MessageReader<Applied>,
    mut exits: MessageReader<AppExit>,
) {
    if matches!(persistence.mode, Mode::Off(_)) {
        return;
    }
    if applied.read().count() > 0
        && let Some(safe) = persistence.safe.as_mut()
        && !safe.resolved
    {
        safe.resolved = true;
        info!("settings: settings applied; they are saved again");
    }
    if persistence.restoring && persistence.safe.as_ref().is_some_and(|safe| safe.resolved) {
        persistence.restoring = false;
    }
    let clean_exit = exits.read().any(|exit| *exit == AppExit::Success);
    let benchmark = bench.is_some_and(|bench| bench.running());
    // Only once the scene's settings are there to read.
    let current = (|| {
        let running = heavy.running()?;
        let features = cameras.single().ok()?;
        let (detail, knobs) = (detail.as_deref()?, knobs.as_deref()?);
        Some(Saved::capture(
            // A display change on trial is saved as it was before.
            &confirm.confirmed(running),
            &LightValues {
                vbao_quality: features.gtao_quality,
                cacao_quality: features.cacao_quality,
                hbao_quality: features.hbao_quality,
                detail: Some(*detail),
                knobs: Some(*knobs),
                clouds: clouds.enabled,
                cloud_shade: clouds.shade,
                fps_limit: presentation.fps_limit,
                performance_overlay: debug.stats,
            },
        ))
    })();
    if persistence.saving()
        && !benchmark
        && let Some(current) = current
    {
        let env = |name: &str| std::env::var_os(name).is_some();
        let saved = Saved::for_saving(&current, &persistence.file, &env);
        let now = time.elapsed_secs_f64();
        if persistence.last_written.as_ref() != Some(&saved) {
            let since = *persistence.changed_at.get_or_insert(now);
            if clean_exit || now - since >= SAVE_DELAY {
                persistence.write(saved);
                persistence.changed_at = None;
            }
        } else {
            persistence.changed_at = None;
        }
    }
    if clean_exit {
        persistence.end_session();
    }
}

// --- The notice -------------------------------------------------------------

#[derive(Component)]
struct SafeModeNotice;

#[derive(Component)]
struct RestoreButton;

fn spawn_notice(mut commands: Commands, persistence: Res<Persistence>) {
    if persistence.safe.is_none() {
        return;
    }
    // Under the menu bar, centred; the menus' dropdowns open over it.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: px(44.0),
                left: px(0.0),
                right: px(0.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
            // Above the menus (GlobalZIndex(10), settings.rs): with a menu
            // open, Restore must still be clickable.
            GlobalZIndex(20),
        ))
        .with_children(|root| {
            root.spawn((
                SafeModeNotice,
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(8.0),
                    padding: UiRect::axes(px(10.0), px(4.0)),
                    border: UiRect::all(px(1.0)),
                    border_radius: BorderRadius::all(px(6.0)),
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor::all(PANEL_BORDER),
            ))
            .with_children(|notice| {
                notice.spawn((
                    Text::new(SAFE_MODE_NOTICE),
                    TextFont::from_font_size(10.0),
                    TextColor(WARN_COLOR),
                ));
                notice.spawn((
                    UiButton,
                    Hovered::default(),
                    RestoreButton,
                    Node {
                        height: px(20.0),
                        padding: UiRect::horizontal(px(10.0)),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        border: UiRect::all(px(1.0)),
                        border_radius: BorderRadius::all(px(4.0)),
                        ..default()
                    },
                    BackgroundColor(PASS_IDLE),
                    BorderColor::all(PASS_BORDER),
                    children![(
                        Text::new("Restore"),
                        TextFont::from_font_size(10.0),
                        TextColor(Color::WHITE),
                    )],
                ));
            });
        });
}

fn on_restore_button(
    activate: On<Activate>,
    buttons: Query<(), With<RestoreButton>>,
    mut requests: MessageWriter<RestoreMessage>,
) {
    if buttons.contains(activate.entity) {
        requests.write(RestoreMessage);
    }
}

#[allow(clippy::type_complexity)]
fn update_notice(
    persistence: Res<Persistence>,
    mut notices: Query<&mut Node, With<SafeModeNotice>>,
    mut buttons: Query<
        (
            &Hovered,
            Has<Pressed>,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        With<RestoreButton>,
    >,
) {
    let shown = persistence.safe.as_ref().is_some_and(|safe| !safe.resolved);
    let display = if shown { Display::Flex } else { Display::None };
    for mut node in &mut notices {
        if node.display != display {
            node.display = display;
        }
    }
    for (hovered, pressed, mut background, mut border) in &mut buttons {
        style_button(&mut background, &mut border, false, hovered.get(), pressed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heavy() -> Heavy {
        Heavy::of(
            &RenderFeatures::default(),
            &Cortao {
                half_resolution: false,
                ..default()
            },
            100.0,
            false,
            true,
        )
    }

    fn light() -> LightValues {
        LightValues {
            vbao_quality: ScreenSpaceAmbientOcclusionQualityLevel::High,
            cacao_quality: CacaoQuality::High,
            hbao_quality: HbaoQuality::Ultra,
            detail: Some(SceneDetail {
                shadows_high: false,
                contact_shadows: ContactShadowLights::Sun,
                lamp_range_full: true,
                clouds_high: true,
            }),
            knobs: Some(PerfKnobs {
                sun_shadows: true,
                practical_lights: false,
                translucency: false,
                auto_exposure: true,
            }),
            clouds: true,
            cloud_shade: false,
            fps_limit: Some(60),
            performance_overlay: false,
        }
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let mut running = heavy();
        running.upscaler = UpscalerTechnique::Fsr31;
        running.upscaler_quality = UpscalerQuality::Balanced;
        running.lighting = LightingTechnique::Solari;
        running.denoiser = SolariDenoiser::DlssRayReconstruction;
        running.reflection_percent = 75.0;
        running.fullscreen = true;
        let saved = Saved::capture(&running, &light());
        assert_eq!(saved.len(), ENTRIES.len());
        let text = saved.to_toml();
        assert!(text.contains("version = 1"), "{text}");
        assert!(text.contains("[graphics]\nupscaler = \"fsr31\""), "{text}");
        assert!(text.contains("fps_limit = 60"), "{text}");
        let (read, warnings) = parse(&text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(read, saved);
        // And it puts back what it was taken from.
        assert_eq!(read.heavy_over(&heavy()), running);
    }

    #[test]
    fn an_entry_that_is_not_known_or_not_valid_is_ignored_with_a_warning() {
        let (saved, warnings) = parse(
            r#"
            version = 1
            colour = "blue"
            [graphics]
            upscaler = "dlss"
            upscaler_quality = "extreme"
            frame_generation = "yes"
            reflection_resolution = 400
            sharpening = 0.5
            [display]
            fps_limit = 144
            [sound]
            volume = 3
            "#,
        );
        assert_eq!(saved.get("graphics.upscaler"), Some(Value::Name("dlss")));
        assert_eq!(
            saved.get("display.fps_limit"),
            Some(Value::Limit(Some(144)))
        );
        assert_eq!(saved.len(), 2);
        let all = warnings.join("\n");
        for ignored in [
            "`colour` is not a section",
            "`graphics.upscaler_quality = \"extreme\"` is not valid",
            "`graphics.frame_generation = \"yes\"` is not valid (true or false)",
            "`graphics.reflection_resolution = 400` is not valid",
            "`graphics.sharpening` is not a setting",
            "`sound.volume` is not a setting",
        ] {
            assert!(all.contains(ignored), "{ignored}: {all}");
        }
        // Not TOML at all: the defaults, and one warning.
        let (saved, warnings) = parse("upscaler = = dlss");
        assert!(saved.is_empty());
        assert_eq!(warnings.len(), 1);
        // A newer file is read for what this build knows.
        let (saved, warnings) = parse("version = 9\n[display]\nvsync = false\n");
        assert_eq!(saved.get("display.vsync"), Some(Value::Bool(false)));
        assert!(warnings[0].contains("newer"), "{warnings:?}");
        // No version: read, with a warning.
        let (_, warnings) = parse("[display]\nvsync = false\n");
        assert!(warnings[0].contains("no version"), "{warnings:?}");
    }

    #[test]
    fn no_transmission_keeps_the_files_translucency_out_of_the_run() {
        let (file, _) = parse("version = 1\n[graphics]\ntranslucency = true\n");
        // `PerfKnobs::from_env` turns translucency off when BISTRO_NO_TRANSMISSION
        // is set, so the file's entry belongs to the environment too.
        let env = |name: &str| name == "BISTRO_NO_TRANSMISSION";
        let start = file.without_env(&env);
        assert_eq!(start.get("graphics.translucency"), None);
    }

    #[test]
    fn the_environment_wins_over_the_file_and_the_file_over_the_defaults() {
        let (file, _) = parse(
            "version = 1\n[graphics]\nupscaler = \"xess\"\nlighting = \"solari\"\nsolari_restir = false\n[display]\nvsync = false\n",
        );
        // BISTRO_UPSCALER and BISTRO_SOLARI_DENOISER are set for this run.
        let env = |name: &str| matches!(name, "BISTRO_UPSCALER" | "BISTRO_SOLARI_DENOISER");
        let start = file.without_env(&env);
        assert_eq!(start.get("graphics.upscaler"), None);
        // A denoiser from the environment brings its ReSTIR setting.
        assert_eq!(start.get("graphics.solari_restir"), None);
        assert_eq!(start.get("graphics.lighting"), Some(Value::Name("solari")));
        let defaults = heavy();
        let heavy = start.heavy_over(&defaults);
        // What the file does not say stays as the defaults (and the
        // environment) made it.
        assert_eq!(heavy.upscaler, defaults.upscaler);
        assert_eq!(heavy.ao, defaults.ao);
        assert_eq!(heavy.lighting, LightingTechnique::Solari);
        assert!(!heavy.vsync);

        // Saving keeps the file's value for what the environment set.
        let mut running = defaults;
        running.upscaler = UpscalerTechnique::Dlss;
        let current = Saved::capture(&running, &light());
        let saved = Saved::for_saving(&current, &file, &env);
        assert_eq!(saved.get("graphics.upscaler"), Some(Value::Name("xess")));
        assert_eq!(
            saved.get("graphics.solari_restir"),
            Some(Value::Bool(false))
        );
        assert_eq!(saved.get("display.vsync"), current.get("display.vsync"));
    }

    #[test]
    fn the_config_directory_is_the_platforms() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_string())
            }
        };
        let windows = env(&[("APPDATA", "C:\\Users\\a\\AppData\\Roaming")]);
        assert_eq!(
            config_dir("windows", &windows),
            Some(PathBuf::from("C:\\Users\\a\\AppData\\Roaming").join("Bistro"))
        );
        let mac = env(&[("HOME", "/Users/a")]);
        assert_eq!(
            config_dir("macos", &mac),
            Some(PathBuf::from("/Users/a/Library/Application Support/Bistro"))
        );
        let xdg = env(&[("HOME", "/home/a"), ("XDG_CONFIG_HOME", "/home/a/cfg")]);
        assert_eq!(
            config_dir("linux", &xdg),
            Some(PathBuf::from("/home/a/cfg/bistro"))
        );
        assert_eq!(
            config_dir("linux", &env(&[("HOME", "/home/a")])),
            Some(PathBuf::from("/home/a/.config/bistro"))
        );
        assert_eq!(config_dir("windows", &env(&[])), None);
        // BISTRO_SETTINGS_FILE wins.
        let custom = env(&[("BISTRO_SETTINGS_FILE", "/tmp/s.toml")]);
        assert_eq!(settings_path(&custom), Some(PathBuf::from("/tmp/s.toml")));
    }

    /// A folder of its own for each test.
    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("bistro-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a temp folder");
        folder
    }

    fn env_with(pairs: Vec<(&'static str, String)>) -> impl Fn(&str) -> Option<String> {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.clone())
        }
    }

    #[test]
    fn a_session_that_did_not_end_starts_in_safe_mode_and_keeps_the_file() {
        let folder = folder("safe");
        let file = folder.join("settings.toml");
        std::fs::write(
            &file,
            "version = 1\n[graphics]\nupscaler = \"dlss\"\nframe_generation = true\n",
        )
        .unwrap();
        let env = env_with(vec![("BISTRO_SETTINGS_FILE", file.display().to_string())]);

        // A first run: the file is used, and the marker is written.
        let mut first = Persistence::begin_with(&env, false);
        assert_eq!(first.mode, Mode::Normal);
        assert_eq!(
            first.start.get("graphics.upscaler"),
            Some(Value::Name("dlss"))
        );
        let marker = folder.join(MARKER_NAME);
        assert!(marker.exists());
        // It ends cleanly: the marker goes, and the next run is normal.
        first.end_session();
        assert!(!marker.exists());
        let mut second = Persistence::begin_with(&env, false);
        assert_eq!(second.mode, Mode::Normal);

        // The second does not end (the marker stays): the third is safe.
        let third = Persistence::begin_with(&env, false);
        assert_eq!(third.mode, Mode::Safe);
        assert!(third.start.is_empty(), "safe defaults, not the file");
        let safe = third.safe.as_ref().expect("safe mode");
        assert_eq!(
            safe.kept.get("graphics.upscaler"),
            Some(Value::Name("dlss"))
        );
        assert!(!safe.resolved);
        assert!(!third.saving(), "the file is kept until Restore or Apply");
        // The file itself is untouched.
        assert!(std::fs::read_to_string(&file).unwrap().contains("dlss"));
        second.end_session();

        // BISTRO_NO_SAFE_MODE=1: no safe mode, and no marker of its own.
        std::fs::write(&marker, "pid 1").unwrap();
        let env_no_safe = env_with(vec![
            ("BISTRO_SETTINGS_FILE", file.display().to_string()),
            ("BISTRO_NO_SAFE_MODE", "1".into()),
        ]);
        let mut automated = Persistence::begin_with(&env_no_safe, false);
        assert_eq!(automated.mode, Mode::Normal);
        assert!(automated.marker.is_none());
        automated.end_session();
        assert!(marker.exists(), "not its marker to remove");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn plans_benchmarks_and_the_fuzz_neither_read_nor_write_the_file() {
        let folder = folder("automation");
        let file = folder.join("settings.toml");
        std::fs::write(&file, "version = 1\n[graphics]\nupscaler = \"dlss\"\n").unwrap();
        // A crash before: a user's run would start in safe mode.
        let marker = folder.join(MARKER_NAME);
        std::fs::write(&marker, "pid 1").unwrap();
        let path = file.display().to_string();
        for (name, value, benchmark) in [
            ("BISTRO_PLAN", "plan.toml", false),
            ("BISTRO_BENCH_SECONDS", "10", false),
            ("BISTRO_BENCH_MOTION", "tour", false),
            ("BISTRO_MENU_FUZZ", "30", false),
            ("BISTRO_DEV_API", "1", false),
            ("BISTRO_DETERMINISTIC", "1", false),
            ("BISTRO_LABEL_UNUSED", "", true),
        ] {
            let env = env_with(vec![
                ("BISTRO_SETTINGS_FILE", path.clone()),
                (name, value.to_string()),
            ]);
            let mut run = Persistence::begin_with(&env, benchmark);
            assert!(matches!(run.mode, Mode::Off(_)), "{name}");
            assert!(run.start.is_empty(), "{name}: the file is not read");
            assert!(run.safe.is_none(), "{name}: never safe mode");
            assert!(!run.saving(), "{name}: nothing is written");
            run.end_session();
            assert!(marker.exists(), "{name}: the marker is not theirs");
        }
        assert!(std::fs::read_to_string(&file).unwrap().contains("dlss"));
        // A plain run would have used it.
        assert_eq!(automation(&|_| None, false), None);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_file_is_written_whole() {
        let folder = folder("write");
        let path = folder.join("nested").join("settings.toml");
        write_file(&path, "version = 1\n").unwrap();
        write_file(&path, "version = 1\n[display]\nvsync = false\n").unwrap();
        let (saved, warnings) = parse(&std::fs::read_to_string(&path).unwrap());
        assert!(warnings.is_empty());
        assert_eq!(saved.get("display.vsync"), Some(Value::Bool(false)));
        assert!(!path.with_extension("toml.partial").exists());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
