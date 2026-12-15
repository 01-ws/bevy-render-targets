//! The graphics API and the GPU the demo runs on, chosen in the main menu.
//!
//! The rows are on the main menu's System screen (`main_menu.rs`) only:
//! Graphics API, GPU and At start. Never in a scene's settings: the API and
//! GPU do not change while a demo runs. Each is
//! there only when it has more than one value: on a Mac with one GPU and
//! Metal none is; a PC with one GPU that has Vulkan and DirectX 12 shows the
//! Graphics API row only. The GPUs and their APIs are what
//! `bevy_render_launcher::detect` finds now, on the backends this build's
//! wgpu has.
//!
//! A renderer cannot change its API or GPU while it runs. A choice that is
//! not what runs is shown pending, and "Restart on it" saves it and starts
//! the demo again on it, with the same arguments and `--scene` of the pack
//! that is up (the player is back where they were), then quits this run.
//!
//! The choice is the one setting the demo keeps from one run to the next:
//! `device.toml` in the player's folder (`%APPDATA%\brt-demo`,
//! `~/Library/Application Support/brt-demo`, `~/.config/brt-demo`, where
//! `game.log` is), with the API, the GPU (PCI vendor and device id, and its
//! name) and whether to ask at start. At start ([`at_start`], before Bevy
//! makes its renderer):
//!
//! - `WGPU_BACKEND` or `WGPU_ADAPTER_NAME` already set (a script, the
//!   launcher, `--backend`): they win, and nothing saved is used.
//! - Otherwise the saved choice is set as those two for this process. A saved
//!   GPU that is not here now (an external GPU unplugged) is left out: Bevy
//!   picks, and the log says so.
//! - "Ask each time": a person's run opens the main menu on its System
//!   screen, the rows at its top; nothing runs until a demo is run from it.

use std::ffi::OsString;
use std::path::PathBuf;

use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;
use bevy_render_launcher::{Backend, Gpu};
use serde::{Deserialize, Serialize};

use crate::scenes::SelectedScene;

/// The player's folder is named after this (`bevy_render_launcher::user_dir`).
pub(crate) const TITLE: &str = "brt-demo";
/// The saved choice, in the player's folder.
const FILE: &str = "device.toml";
/// Set on a run the demo started on the player's choice. Its
/// `WGPU_BACKEND` and `WGPU_ADAPTER_NAME` are the demo's own, not a script's.
const RELAUNCHED: &str = "BRT_DEVICE_RELAUNCH";
/// Frames between asking for a restart and making it: the menu shows the
/// press first.
pub(crate) const RESTART_FRAMES: u32 = 10;

/// The choice as `device.toml` keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Saved {
    /// The graphics API; none: Bevy picks.
    pub backend: Option<Backend>,
    /// The GPU's name, as the first API it was found on names it.
    pub gpu: String,
    /// Its PCI vendor and device id, which name it on every API (0 where
    /// the API does not report them: the name is used).
    pub vendor: u32,
    pub device: u32,
    /// Ask at start, instead of starting on it.
    pub ask: bool,
}

impl Saved {
    fn path() -> Option<PathBuf> {
        bevy_render_launcher::user_dir(TITLE).map(|dir| dir.join(FILE))
    }

    fn read(text: &str) -> Option<Self> {
        toml::from_str(text.trim_start_matches('\u{feff}')).ok()
    }

    fn load() -> Option<Self> {
        Self::read(&std::fs::read_to_string(Self::path()?).ok()?)
    }

    fn text(&self) -> String {
        format!(
            "# The graphics API and GPU the demo starts on, as chosen in its main menu\n\
             # (the main menu's System screen). WGPU_BACKEND and WGPU_ADAPTER_NAME,\n\
             # where set, win over it. Delete the file to let the demo pick again.\n{}",
            toml::to_string(self).unwrap_or_default()
        )
    }

    fn save(&self) -> Result<PathBuf, String> {
        let path = Self::path().ok_or("no folder for the player's settings")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        }
        std::fs::write(&path, self.text())
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(path)
    }

    /// The saved GPU among `gpus`.
    fn find(&self, gpus: &[Gpu]) -> Option<usize> {
        gpus.iter()
            .position(|gpu| gpu.is(self.vendor, self.device, &self.gpu))
    }
}

/// Where this run's API and GPU come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// Nothing saved: Bevy's own pick.
    Default,
    /// The saved choice.
    Saved,
    /// The saved GPU, or its API, is not here now: Bevy's pick.
    Missing(String),
    /// `WGPU_BACKEND` or `WGPU_ADAPTER_NAME` (a script, the launcher, `--backend`).
    Environment,
    /// The demo started itself again on a choice from its settings.
    Relaunched,
}

/// A row of the device settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DeviceRow {
    Api,
    Gpu,
    AtStart,
}

impl DeviceRow {
    pub(crate) const ALL: [Self; 3] = [Self::Api, Self::Gpu, Self::AtStart];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Api => "Graphics API",
            Self::Gpu => "GPU",
            Self::AtStart => "At start",
        }
    }
}

/// The GPUs, what runs, what is chosen, and what is saved.
#[derive(Resource, Clone, Debug)]
pub(crate) struct Devices {
    gpus: Vec<Gpu>,
    saved: Saved,
    origin: Origin,
    /// What runs, as an index into `gpus` and an API, once the renderer
    /// says; `None` before that, or on a GPU `detect` does not list.
    running: Option<(usize, Backend)>,
    /// What the rows show where it is not what runs: the demo restarts on it.
    pending: Option<(usize, Backend)>,
    /// Restart on `pending` in this many frames.
    restart_in: Option<u32>,
    /// The last thing that went wrong (saving, starting), for the rows.
    error: Option<String>,
}

/// Lists the GPUs, and puts the saved choice into `WGPU_BACKEND` and
/// `WGPU_ADAPTER_NAME` unless something else set them. Call it before Bevy
/// makes its renderer, while the process has one thread.
pub(crate) fn at_start() -> Devices {
    let relaunched = std::env::var_os(RELAUNCHED).is_some();
    if relaunched {
        // SAFETY: single-threaded startup, before `App::new()`.
        unsafe { std::env::remove_var(RELAUNCHED) };
    }
    let environment = ["WGPU_BACKEND", "WGPU_ADAPTER_NAME"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    let gpus = bevy_render_launcher::detect(&Backend::built());
    let saved = Saved::load();
    let origin = if relaunched {
        Origin::Relaunched
    } else if environment {
        Origin::Environment
    } else if let Some(saved) = saved.as_ref().filter(|saved| saved.backend.is_some()) {
        let backend = saved.backend.unwrap_or(Backend::Vulkan);
        let api = saved
            .find(&gpus)
            .and_then(|index| gpus[index].api(backend));
        match api {
            Some(api) => {
                // SAFETY: single-threaded startup, before `App::new()`.
                unsafe {
                    std::env::set_var("WGPU_BACKEND", backend.env_value());
                    std::env::set_var("WGPU_ADAPTER_NAME", &api.adapter_name);
                }
                println!(
                    "device: starting on the saved choice, {} on {}",
                    backend.label(),
                    saved.gpu
                );
                Origin::Saved
            }
            None => {
                let what = format!("{} on {}", backend.label(), saved.gpu);
                eprintln!(
                    "warning: device: the saved choice ({what}) is not on this machine now; \
                     the renderer picks the GPU and API"
                );
                Origin::Missing(what)
            }
        }
    } else {
        Origin::Default
    };
    Devices {
        gpus,
        saved: saved.unwrap_or_default(),
        origin,
        running: None,
        pending: None,
        restart_in: None,
        error: None,
    }
}

impl Devices {
    /// Whether the player has anything to choose: two GPUs, or two APIs on one.
    pub(crate) fn has_choice(&self) -> bool {
        self.gpus.len() > 1 || self.gpus.iter().any(|gpu| gpu.apis.len() > 1)
    }

    /// Whether a person's run asks before it shows a demo: "Ask each time"
    /// is saved, there is a choice, and nothing else named the device.
    pub(crate) fn ask_at_start(&self) -> bool {
        self.saved.ask
            && self.has_choice()
            && matches!(
                self.origin,
                Origin::Default | Origin::Saved | Origin::Missing(_)
            )
    }

    /// The APIs of GPU `gpu`, in the order the row steps through them.
    fn apis(&self, gpu: usize) -> Vec<Backend> {
        let mut apis: Vec<Backend> = self
            .gpus
            .get(gpu)
            .map(|gpu| gpu.apis.iter().map(|api| api.backend).collect())
            .unwrap_or_default();
        apis.sort();
        apis
    }

    /// What the rows show: the pending choice, or what runs.
    fn shown(&self) -> Option<(usize, Backend)> {
        self.pending.or(self.running).or_else(|| {
            // The renderer runs on something `detect` does not list (or has
            // not said yet): the rows start from the first GPU.
            let api = *self.apis(0).first()?;
            Some((0, api))
        })
    }

    /// Whether `row` is shown: it has more than one value.
    pub(crate) fn row_shown(&self, row: DeviceRow) -> bool {
        match row {
            DeviceRow::Api => self
                .shown()
                .is_some_and(|(gpu, _)| self.apis(gpu).len() > 1),
            DeviceRow::Gpu => self.gpus.len() > 1,
            DeviceRow::AtStart => self.has_choice(),
        }
    }

    /// Whether any row is shown.
    pub(crate) fn any_row(&self) -> bool {
        DeviceRow::ALL.into_iter().any(|row| self.row_shown(row))
    }

    /// `row`'s value as it reads: "Vulkan -> DirectX 12" while one is
    /// pending. The second is whether it is pending.
    pub(crate) fn text(&self, row: DeviceRow) -> (String, bool) {
        let api = |choice: Option<(usize, Backend)>| {
            choice.map_or("?".to_string(), |(_, backend)| backend.label().to_string())
        };
        let gpu = |choice: Option<(usize, Backend)>| {
            choice
                .and_then(|(gpu, _)| self.gpus.get(gpu))
                .map_or("?".to_string(), |gpu| short_name(&gpu.name))
        };
        let shown = self.shown();
        let running = self.running.or(shown);
        match row {
            DeviceRow::Api if self.pending.is_some_and(|p| Some(p.1) != running.map(|r| r.1)) => {
                (format!("{} -> {}", api(running), api(shown)), true)
            }
            DeviceRow::Api => (api(shown), false),
            DeviceRow::Gpu if self.pending.is_some_and(|p| Some(p.0) != running.map(|r| r.0)) => {
                (format!("{} -> {}", gpu(running), gpu(shown)), true)
            }
            DeviceRow::Gpu => (gpu(shown), false),
            DeviceRow::AtStart => (
                if self.saved.ask {
                    "Ask each time"
                } else {
                    "Use this choice"
                }
                .to_string(),
                false,
            ),
        }
    }

    /// The line under the rows.
    pub(crate) fn note(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        if self.restart_in.is_some() {
            return "Restarting...".into();
        }
        if self.pending.is_some() {
            return "The demo restarts on it, on the demo that is up.".into();
        }
        match &self.origin {
            Origin::Environment => {
                "This run's API and GPU were named by WGPU_BACKEND or WGPU_ADAPTER_NAME.".into()
            }
            Origin::Missing(what) => {
                format!("The saved choice ({what}) is not on this machine now.")
            }
            _ => "A change restarts the demo; it is kept for the next start.".into(),
        }
    }

    /// Whether a choice waits for a restart.
    pub(crate) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    /// An arrow of `row`: the next value round, `delta` along. The API and
    /// GPU are only chosen (the demo restarts on them when asked); At start
    /// is saved at once.
    pub(crate) fn step(&mut self, row: DeviceRow, delta: i32) {
        self.error = None;
        if row == DeviceRow::AtStart {
            self.set_ask(!self.saved.ask);
            return;
        }
        let Some((gpu, backend)) = self.shown() else {
            return;
        };
        let next = match row {
            DeviceRow::Gpu => {
                let count = self.gpus.len();
                if count < 2 {
                    return;
                }
                let gpu = (gpu as i32 + delta).rem_euclid(count as i32) as usize;
                // The API stays where the GPU has it.
                let apis = self.apis(gpu);
                let backend = if apis.contains(&backend) {
                    backend
                } else {
                    preferred(&apis).unwrap_or(backend)
                };
                (gpu, backend)
            }
            _ => {
                let apis = self.apis(gpu);
                if apis.len() < 2 {
                    return;
                }
                let at = apis.iter().position(|api| *api == backend).unwrap_or(0) as i32;
                (gpu, apis[(at + delta).rem_euclid(apis.len() as i32) as usize])
            }
        };
        self.choose_pair(next);
    }

    fn choose_pair(&mut self, choice: (usize, Backend)) {
        self.pending = (Some(choice) != self.running).then_some(choice);
    }


    /// At start: ask, or use the choice. Saved at once, with what runs as
    /// the choice where none is saved yet.
    pub(crate) fn set_ask(&mut self, ask: bool) {
        self.saved.ask = ask;
        if self.saved.backend.is_none()
            && let Some((gpu, backend)) = self.running
        {
            self.saved = self.saved_for(gpu, backend);
        }
        if let Err(error) = self.saved.save() {
            self.error = Some(format!("Not saved: {error}"));
        }
    }

    fn saved_for(&self, gpu: usize, backend: Backend) -> Saved {
        let found = &self.gpus[gpu];
        Saved {
            backend: Some(backend),
            gpu: found.name.clone(),
            vendor: found.vendor,
            device: found.device,
            ask: self.saved.ask,
        }
    }

    /// "Restart on it": in a few frames, if a choice is pending.
    pub(crate) fn request_restart(&mut self) {
        if self.pending.is_some() && self.restart_in.is_none() {
            self.restart_in = Some(RESTART_FRAMES);
        }
    }

    /// Saves the pending choice and starts the demo again on it; `scene` is
    /// the pack that is up. `Ok` when the new run started: this one quits.
    fn relaunch(&mut self, scene: Option<&str>) -> Result<(), String> {
        let (gpu, backend) = self.pending.ok_or("nothing chosen")?;
        let api = self.gpus[gpu]
            .api(backend)
            .ok_or("that GPU does not have that API")?
            .clone();
        self.saved = self.saved_for(gpu, backend);
        match self.saved.save() {
            Ok(path) => info!("device: saved {} on {} in {}", backend.label(), self.saved.gpu, path.display()),
            // Started on it all the same; only the next start does not know.
            Err(error) => warn!("device: the choice is not saved: {error}"),
        }
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let args = relaunch_args(std::env::args_os().skip(1), scene);
        info!(
            "device: starting the demo again on {} on {} ({:?})",
            backend.label(),
            api.adapter_name,
            args
        );
        // What it prints goes where this run's does (a terminal, a file a
        // script redirected to, game.log): it takes this run's handles.
        std::process::Command::new(&exe)
            .args(&args)
            .env("WGPU_BACKEND", backend.env_value())
            .env("WGPU_ADAPTER_NAME", &api.adapter_name)
            .env(RELAUNCHED, "1")
            .spawn()
            .map(drop)
            .map_err(|error| format!("Cannot start {}: {error}", exe.display()))
    }
}

/// The API a GPU opens on where the one shown is not there: Vulkan where it
/// has it (the demo's own default), else its first.
fn preferred(apis: &[Backend]) -> Option<Backend> {
    apis.iter()
        .copied()
        .find(|api| *api == Backend::Vulkan)
        .or_else(|| apis.first().copied())
}

/// A GPU's name for a row: without the trademark signs.
fn short_name(name: &str) -> String {
    let mut name = name.to_string();
    for mark in ["(R)", "(TM)", "(tm)", "\u{2122}", "\u{ae}"] {
        name = name.replace(mark, "");
    }
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// This run's arguments for the next: the same, without the pack and API it
/// was told (`--scene`, `--backend`), and with `--scene <scene>` where a pack
/// is up.
fn relaunch_args(args: impl Iterator<Item = OsString>, scene: Option<&str>) -> Vec<OsString> {
    let mut kept = Vec::new();
    let mut args = args;
    while let Some(arg) = args.next() {
        if arg == "--scene" || arg == "--backend" {
            args.next();
            continue;
        }
        kept.push(arg);
    }
    if let Some(scene) = scene {
        kept.push("--scene".into());
        kept.push(scene.into());
    }
    kept
}

pub(crate) struct DevicePlugin {
    pub devices: Devices,
}

impl Plugin for DevicePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.devices.clone())
            .add_systems(Update, (follow_adapter, follow_restart).chain());
    }
}

/// What runs, once the renderer says.
fn follow_adapter(adapter: Option<Res<RenderAdapterInfo>>, mut devices: ResMut<Devices>) {
    if devices.running.is_some() {
        return;
    }
    let Some(info) = adapter else {
        return;
    };
    // `wgpu::Backend` is not re-exported by Bevy; its Debug name is stable.
    let Some(backend) = Backend::from_env_value(&format!("{:?}", info.backend)) else {
        return;
    };
    let Some(gpu) = devices
        .gpus
        .iter()
        .position(|gpu| gpu.is(info.vendor, info.device, &info.name))
    else {
        return;
    };
    devices.running = Some((gpu, backend));
    if devices.pending == devices.running {
        devices.pending = None;
    }
}

/// Makes a restart that was asked for, once its frames are up.
fn follow_restart(
    mut devices: ResMut<Devices>,
    selected: Res<SelectedScene>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(frames) = devices.restart_in else {
        return;
    };
    if frames > 0 {
        devices.restart_in = Some(frames - 1);
        return;
    }
    devices.restart_in = None;
    let scene = (!selected.0.is_menu()).then(|| selected.0.name());
    match devices.relaunch(scene) {
        Ok(()) => {
            exit.write(AppExit::Success);
        }
        Err(error) => {
            warn!("device: {error}");
            devices.error = Some(error);
        }
    }
}

/// Where what the demo prints goes when nothing takes it: a build without a
/// console (`windowed`) started from Explorer, or the macOS application
/// bundle started from Finder. It then goes to `game.log` in the player's
/// folder, the run before kept as `game.previous.log`, as the launcher did.
/// Started from a terminal, or with its output redirected, nothing changes.
/// Call it first thing, while the process has one thread.
pub(crate) fn log_to_file() {
    #[cfg(all(windows, feature = "windowed"))]
    {
        use std::os::windows::io::IntoRawHandle;
        type Handle = *mut std::ffi::c_void;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetStdHandle(id: u32) -> Handle;
            fn SetStdHandle(id: u32, handle: Handle) -> i32;
        }
        const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
        const STD_ERROR_HANDLE: u32 = -12i32 as u32;
        let missing = |id: u32| {
            // SAFETY: reads the process's standard handle.
            let handle = unsafe { GetStdHandle(id) };
            handle.is_null() || handle as isize == -1
        };
        if missing(STD_ERROR_HANDLE) && missing(STD_OUTPUT_HANDLE) {
            let Some(file) = bevy_render_launcher::log_path(TITLE)
                .and_then(|path| bevy_render_launcher::start_log(&path).ok())
            else {
                return;
            };
            let Ok(errors) = file.try_clone() else {
                return;
            };
            // SAFETY: the handles are this process's own, open for its life.
            unsafe {
                SetStdHandle(STD_OUTPUT_HANDLE, file.into_raw_handle() as Handle);
                SetStdHandle(STD_ERROR_HANDLE, errors.into_raw_handle() as Handle);
                // Colour codes are for terminals.
                std::env::set_var("NO_COLOR", "1");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::io::IsTerminal;
        use std::os::fd::IntoRawFd;
        unsafe extern "C" {
            fn dup2(from: i32, to: i32) -> i32;
        }
        let bundled = std::env::current_exe()
            .is_ok_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/"));
        // A run the demo started again writes where this one did.
        if !bundled || std::io::stderr().is_terminal() || std::env::var_os(RELAUNCHED).is_some() {
            return;
        }
        let Some(file) = bevy_render_launcher::log_path(TITLE)
            .and_then(|path| bevy_render_launcher::start_log(&path).ok())
        else {
            return;
        };
        let fd = file.into_raw_fd();
        // SAFETY: points stdout and stderr at a file this process keeps open.
        unsafe {
            dup2(fd, 1);
            dup2(fd, 2);
            std::env::set_var("NO_COLOR", "1");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_render_launcher::{Api, GpuKind};

    fn gpu(name: &str, vendor: u32, device: u32, backends: &[Backend]) -> Gpu {
        Gpu {
            name: name.into(),
            vendor,
            device,
            kind: GpuKind::Discrete,
            apis: backends
                .iter()
                .map(|&backend| Api {
                    backend,
                    adapter_name: name.into(),
                    driver: String::new(),
                })
                .collect(),
        }
    }

    fn devices(gpus: Vec<Gpu>) -> Devices {
        Devices {
            gpus,
            saved: Saved::default(),
            origin: Origin::Default,
            running: None,
            pending: None,
            restart_in: None,
            error: None,
        }
    }

    #[test]
    fn a_row_only_with_a_choice() {
        // A Mac: one GPU, Metal only.
        let mac = devices(vec![gpu("Apple M3", 0, 0, &[Backend::Metal])]);
        assert!(!mac.any_row());
        assert!(!mac.has_choice());
        // One GPU with Vulkan and DirectX 12: the API row only.
        let mut pc = devices(vec![gpu(
            "RTX 4090",
            0x10de,
            0x2684,
            &[Backend::Vulkan, Backend::Dx12],
        )]);
        pc.running = Some((0, Backend::Vulkan));
        assert!(pc.row_shown(DeviceRow::Api));
        assert!(!pc.row_shown(DeviceRow::Gpu));
        assert!(pc.row_shown(DeviceRow::AtStart));
        // Two GPUs with one API each: the GPU row only.
        let mut two = devices(vec![
            gpu("A", 1, 1, &[Backend::Vulkan]),
            gpu("B", 2, 2, &[Backend::Vulkan]),
        ]);
        two.running = Some((0, Backend::Vulkan));
        assert!(!two.row_shown(DeviceRow::Api));
        assert!(two.row_shown(DeviceRow::Gpu));
    }

    #[test]
    fn a_choice_waits_until_it_is_not_what_runs() {
        let mut pc = devices(vec![
            gpu("dGPU", 1, 1, &[Backend::Vulkan, Backend::Dx12]),
            gpu("iGPU", 2, 2, &[Backend::Dx12]),
        ]);
        pc.running = Some((0, Backend::Vulkan));
        pc.step(DeviceRow::Api, 1);
        assert_eq!(pc.pending, Some((0, Backend::Dx12)));
        assert_eq!(pc.text(DeviceRow::Api), ("Vulkan -> DirectX 12".into(), true));
        // Back round to what runs: nothing waits.
        pc.step(DeviceRow::Api, 1);
        assert_eq!(pc.pending, None);
        // A GPU without the API shown opens on one it has.
        pc.step(DeviceRow::Gpu, 1);
        assert_eq!(pc.pending, Some((1, Backend::Dx12)));
    }

    #[test]
    fn the_saved_gpu_is_known_by_its_ids_first() {
        let gpus = vec![
            gpu("NVIDIA GeForce RTX 4090", 0x10de, 0x2684, &[Backend::Vulkan]),
            gpu("Intel(R) UHD Graphics 770", 0x8086, 0x4680, &[Backend::Dx12]),
        ];
        let saved = Saved {
            backend: Some(Backend::Dx12),
            // Another API names it otherwise.
            gpu: "Intel UHD 770".into(),
            vendor: 0x8086,
            device: 0x4680,
            ask: false,
        };
        assert_eq!(saved.find(&gpus), Some(1));
        let gone = Saved {
            vendor: 0x1002,
            device: 0x73df,
            ..saved.clone()
        };
        assert_eq!(gone.find(&gpus), None);
        // What is written is what is read.
        assert_eq!(Saved::read(&saved.text()), Some(saved));
    }

    #[test]
    fn the_next_run_is_on_the_pack_that_is_up() {
        let args = ["--scene", "proving-ground", "--width", "1280", "--backend", "dx12"]
            .map(OsString::from)
            .into_iter();
        assert_eq!(
            relaunch_args(args.clone(), Some("megastructure-scifi")),
            ["--width", "1280", "--scene", "megastructure-scifi"].map(OsString::from)
        );
        assert_eq!(relaunch_args(args, None), ["--width", "1280"].map(OsString::from));
    }
}
