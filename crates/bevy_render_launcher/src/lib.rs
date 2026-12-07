//! A pre-launch menu for Bevy games: which GPU, which graphics API.
//!
//! The launcher lists the GPUs and graphics APIs that wgpu finds on the
//! player's machine right now, lets the player pick one, and starts the game
//! with `WGPU_BACKEND` and `WGPU_ADAPTER_NAME` set. Bevy reads both when it
//! creates its renderer, so the game needs no code for this.
//!
//! - [`detect`] lists the GPUs per backend, merged by PCI vendor and device
//!   id (the same GPU has different names on DX12 and Vulkan).
//! - [`LauncherConfig`] is `launcher.toml` next to the launcher: the game's
//!   executable, its title, and which APIs it supports.
//! - [`Choice`] is the player's last pick, kept in their config directory.
//! - [`launch`] starts the game on a pick, with what it prints going to
//!   [`log_path`]; [`launch_in_place`] does it without leaving a launcher
//!   process behind.
//!
//! Nothing is hard-coded per machine: a GPU that comes and goes (an external
//! GPU, a laptop's MUX switch) is listed when it is there and not otherwise.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use serde::{Deserialize, Serialize};

/// A graphics API the game can run on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Vulkan,
    Dx12,
    Metal,
    Gl,
}

impl Backend {
    /// The value for `WGPU_BACKEND`.
    pub fn env_value(self) -> &'static str {
        match self {
            Backend::Vulkan => "vulkan",
            Backend::Dx12 => "dx12",
            Backend::Metal => "metal",
            Backend::Gl => "gl",
        }
    }

    /// What players know it as.
    pub fn label(self) -> &'static str {
        match self {
            Backend::Vulkan => "Vulkan",
            Backend::Dx12 => "DirectX 12",
            Backend::Metal => "Metal",
            Backend::Gl => "OpenGL",
        }
    }

    fn wgpu(self) -> wgpu::Backends {
        match self {
            Backend::Vulkan => wgpu::Backends::VULKAN,
            Backend::Dx12 => wgpu::Backends::DX12,
            Backend::Metal => wgpu::Backends::METAL,
            Backend::Gl => wgpu::Backends::GL,
        }
    }

    /// Whether this platform can have it at all. Vulkan on Apple needs
    /// MoltenVK, which games do not usually ship.
    pub fn on_this_platform(self) -> bool {
        match self {
            Backend::Vulkan => !cfg!(target_vendor = "apple"),
            Backend::Dx12 => cfg!(windows),
            Backend::Metal => cfg!(target_vendor = "apple"),
            Backend::Gl => true,
        }
    }

    /// The APIs a game usually ships on this platform.
    pub fn platform_defaults() -> Vec<Backend> {
        if cfg!(windows) {
            vec![Backend::Vulkan, Backend::Dx12]
        } else if cfg!(target_vendor = "apple") {
            vec![Backend::Metal]
        } else {
            vec![Backend::Vulkan]
        }
    }
}

/// What kind of GPU it is, as the driver reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuKind {
    Discrete,
    Integrated,
    Virtual,
    Other,
}

impl GpuKind {
    pub fn label(self) -> &'static str {
        match self {
            GpuKind::Discrete => "dedicated",
            GpuKind::Integrated => "integrated",
            GpuKind::Virtual => "virtual",
            GpuKind::Other => "other",
        }
    }

    fn order(self) -> u8 {
        match self {
            GpuKind::Discrete => 0,
            GpuKind::Integrated => 1,
            GpuKind::Virtual => 2,
            GpuKind::Other => 3,
        }
    }
}

/// One physical GPU and the APIs it was found on.
#[derive(Clone, Debug)]
pub struct Gpu {
    /// The name from the first API it was found on, in config order.
    pub name: String,
    /// PCI vendor id (0 where the API does not report it).
    pub vendor: u32,
    /// PCI device id (0 where the API does not report it).
    pub device: u32,
    pub kind: GpuKind,
    pub apis: Vec<Api>,
}

/// A GPU as one API sees it.
#[derive(Clone, Debug)]
pub struct Api {
    pub backend: Backend,
    /// The adapter's name on this API, for `WGPU_ADAPTER_NAME`.
    pub adapter_name: String,
    /// Driver name and version, as far as the API reports them.
    pub driver: String,
}

impl Gpu {
    pub fn api(&self, backend: Backend) -> Option<&Api> {
        self.apis.iter().find(|api| api.backend == backend)
    }

    fn is(&self, vendor: u32, device: u32, name: &str) -> bool {
        if vendor != 0 && device != 0 && self.vendor != 0 && self.device != 0 {
            self.vendor == vendor && self.device == device
        } else {
            self.name == name
        }
    }
}

/// The GPUs wgpu finds on `backends` now, dedicated GPUs first.
///
/// Software renderers (WARP, llvmpipe, SwiftShader) are left out. Two
/// identical GPUs show up as one: `WGPU_ADAPTER_NAME` could not tell them
/// apart anyway.
pub fn detect(backends: &[Backend]) -> Vec<Gpu> {
    let mut gpus: Vec<Gpu> = Vec::new();
    for &backend in backends {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: backend.wgpu(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        for adapter in pollster::block_on(instance.enumerate_adapters(backend.wgpu())) {
            let info = adapter.get_info();
            let kind = match info.device_type {
                wgpu::DeviceType::Cpu => continue,
                wgpu::DeviceType::DiscreteGpu => GpuKind::Discrete,
                wgpu::DeviceType::IntegratedGpu => GpuKind::Integrated,
                wgpu::DeviceType::VirtualGpu => GpuKind::Virtual,
                wgpu::DeviceType::Other => GpuKind::Other,
            };
            let driver = driver_version(&info.driver, &info.driver_info);
            let api = Api {
                backend,
                adapter_name: info.name.clone(),
                driver,
            };
            match gpus
                .iter_mut()
                .find(|gpu| gpu.is(info.vendor, info.device, &info.name))
            {
                Some(gpu) if gpu.api(backend).is_none() => gpu.apis.push(api),
                Some(_) => {}
                None => gpus.push(Gpu {
                    name: info.name,
                    vendor: info.vendor,
                    device: info.device,
                    kind,
                    apis: vec![api],
                }),
            }
        }
    }
    gpus.sort_by_key(|gpu| gpu.kind.order());
    gpus
}

/// Whether the menu would offer the player nothing to choose: at most one
/// GPU, with at most one API. `Some` holds what to launch on (`None` inside:
/// no GPU found, the game picks).
pub fn only_option(gpus: &[Gpu]) -> Option<Option<&Api>> {
    match gpus {
        [] => Some(None),
        [gpu] if gpu.apis.len() <= 1 => Some(gpu.apis.first()),
        _ => None,
    }
}

/// The driver version, from what the API reports.
///
/// DX12 puts the version in `driver`; Vulkan puts the vendor's name there and
/// the version, sometimes with a remark in brackets, in `driver_info`.
fn driver_version(driver: &str, driver_info: &str) -> String {
    let info = driver_info.split(" (").next().unwrap_or_default().trim();
    if info.is_empty() { driver.trim() } else { info }.to_string()
}

/// `launcher.toml`, next to the launcher.
///
/// ```toml
/// title = "Bistro"
/// game = "bistro_demo"
/// backends = ["vulkan", "dx12", "metal"]
/// preferred_backend = "vulkan"
///
/// [notes]
/// dx12 = "Needed for XeSS and FSR 4."
///
/// [[modes]]
/// label = "Benchmark"
/// args = ["--benchmark"]
///
/// [env]
/// BEVY_RENDER_TARGETS_LOCK = "dlss,solari"
/// ```
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LauncherConfig {
    /// Window title, and the folder name the player's choice is kept under.
    pub title: String,
    /// The game's executable, relative to the launcher.
    pub game: PathBuf,
    /// Arguments always passed to the game, before the launcher's own.
    pub args: Vec<String>,
    /// The APIs the game supports, in the order they are listed.
    pub backends: Vec<Backend>,
    /// Selected by default where the GPU has it.
    pub preferred_backend: Option<Backend>,
    /// A line shown under an API.
    pub notes: BTreeMap<Backend, String>,
    /// Start a console-subsystem game without a console window (Windows).
    pub hide_console: bool,
    /// Write what the game prints to [`log_path`] instead of the launcher's
    /// own output.
    pub log: bool,
    /// Other ways to start the game: a button each, next to Play.
    pub modes: Vec<Mode>,
    /// Environment variables the game is started with: settings a shipped
    /// game reads at start, changed without rebuilding it. The launcher's own
    /// (`WGPU_BACKEND`, `WGPU_ADAPTER_NAME`) win over these.
    pub env: BTreeMap<String, String>,
}

/// Another way to start the game, such as a benchmark.
///
/// ```toml
/// [[modes]]
/// label = "Benchmark"
/// args = ["--benchmark"]
/// hint = "Measures the frame rate and shows the result."
/// ```
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    /// The button's text.
    pub label: String,
    /// Arguments for the game, after [`LauncherConfig::args`].
    #[serde(default)]
    pub args: Vec<String>,
    /// Shown when the pointer rests on the button.
    #[serde(default)]
    pub hint: String,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            title: "Game".into(),
            game: "game".into(),
            args: Vec::new(),
            backends: Backend::platform_defaults(),
            preferred_backend: None,
            notes: BTreeMap::new(),
            hide_console: true,
            log: true,
            modes: Vec::new(),
            env: BTreeMap::new(),
        }
    }
}

impl LauncherConfig {
    /// Where `launcher.toml` is for a launcher in `base`: next to it, or in a
    /// macOS application bundle (`Contents/MacOS`) in `Contents/Resources`.
    pub fn path(base: &Path) -> PathBuf {
        let beside = base.join("launcher.toml");
        let bundled = base.join("../Resources/launcher.toml");
        if !beside.is_file() && bundled.is_file() {
            bundled
        } else {
            beside
        }
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
        // Windows editors and PowerShell 5 write a byte-order mark.
        let mut config: Self = toml::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|error| format!("{}: {error}", path.display()))?;
        // One file serves every platform: an API this OS cannot have is not shown.
        config.backends.retain(|backend| backend.on_this_platform());
        Ok(config)
    }

    /// The game's executable, resolved against `base` (the launcher's folder).
    /// A name without an extension gets this platform's (`.exe` on Windows).
    pub fn game_path(&self, base: &Path) -> PathBuf {
        let mut path = base.join(&self.game);
        if path.extension().is_none() && !std::env::consts::EXE_EXTENSION.is_empty() {
            path.set_extension(std::env::consts::EXE_EXTENSION);
        }
        path
    }

    /// The API selected by default on `gpu`.
    pub fn default_backend(&self, gpu: &Gpu) -> Option<Backend> {
        self.preferred_backend
            .filter(|backend| gpu.api(*backend).is_some())
            .or_else(|| {
                self.backends
                    .iter()
                    .copied()
                    .find(|backend| gpu.api(*backend).is_some())
            })
    }
}

/// The player's last pick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub gpu_name: String,
    pub gpu_vendor: u32,
    pub gpu_device: u32,
    pub backend: Backend,
    /// Start straight away next time, without the menu.
    #[serde(default)]
    pub skip_menu: bool,
}

impl Choice {
    pub fn new(gpu: &Gpu, backend: Backend, skip_menu: bool) -> Self {
        Self {
            gpu_name: gpu.name.clone(),
            gpu_vendor: gpu.vendor,
            gpu_device: gpu.device,
            backend,
            skip_menu,
        }
    }

    /// The GPU and API this choice names, if they are here now.
    pub fn find<'a>(&self, gpus: &'a [Gpu]) -> Option<(usize, &'a Api)> {
        gpus.iter()
            .enumerate()
            .find(|(_, gpu)| gpu.is(self.gpu_vendor, self.gpu_device, &self.gpu_name))
            .and_then(|(index, gpu)| gpu.api(self.backend).map(|api| (index, api)))
    }

    /// `<config dir>/<title>/launcher-choice.toml`.
    pub fn path(title: &str) -> Option<PathBuf> {
        Some(user_dir(title)?.join("launcher-choice.toml"))
    }

    pub fn load(title: &str) -> Option<Self> {
        let text = std::fs::read_to_string(Self::path(title)?).ok()?;
        toml::from_str(&text).ok()
    }

    pub fn save(&self, title: &str) -> Result<(), String> {
        let path = Self::path(title).ok_or("No config directory for this user")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        }
        let text = toml::to_string(self).map_err(|error| error.to_string())?;
        std::fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))
    }
}

/// What the launcher keeps for this player of the game called `title`:
/// `<title>` in `%APPDATA%`, `~/Library/Application Support` or `~/.config`.
fn user_dir(title: &str) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_vendor = "apple") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    }?;
    let folder: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    Some(base.join(folder.trim()))
}

/// Where [`launch`] writes what the game prints: `game.log` next to the
/// player's choice. The run before it is kept as `game.previous.log`.
pub fn log_path(title: &str) -> Option<PathBuf> {
    Some(user_dir(title)?.join("game.log"))
}

/// A new, empty log file at `path`; what was there becomes the previous log.
fn start_log(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if path.is_file() {
        // Best effort: an old log that cannot be moved is overwritten.
        let _ = std::fs::rename(path, path.with_file_name("game.previous.log"));
    }
    std::fs::File::create(path)
}

/// The game's command line for `api` (or for Bevy's own pick with `None`).
///
/// The game's working directory is its own folder. `extra_args` come after
/// [`LauncherConfig::args`]. What the game prints (Bevy's log, a panic) goes
/// to [`log_path`], so a player has a file to send; if that file cannot be
/// made, the game starts without one.
fn command(
    config: &LauncherConfig,
    base: &Path,
    api: Option<&Api>,
    extra_args: &[OsString],
) -> Command {
    let game = config.game_path(base);
    let mut command = Command::new(&game);
    command.args(&config.args).args(extra_args);
    command.envs(&config.env);
    if let Some(dir) = game.parent() {
        command.current_dir(dir);
    }
    match api {
        Some(api) => {
            command
                .env("WGPU_BACKEND", api.backend.env_value())
                .env("WGPU_ADAPTER_NAME", &api.adapter_name);
        }
        None => {
            command
                .env_remove("WGPU_BACKEND")
                .env_remove("WGPU_ADAPTER_NAME");
        }
    }
    #[cfg(windows)]
    if config.hide_console {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    if config.log
        && let Some(log) = log_path(&config.title).and_then(|path| start_log(&path).ok())
        && let Ok(errors) = log.try_clone()
    {
        // Colour codes are for terminals.
        command.env("NO_COLOR", "1").stdout(log).stderr(errors);
        if std::env::var_os("RUST_BACKTRACE").is_none() {
            command.env("RUST_BACKTRACE", "1");
        }
    }
    command
}

/// Start the game on `api` (or on Bevy's own pick with `None`); see
/// [`LauncherConfig`] for what it is started with.
pub fn launch(
    config: &LauncherConfig,
    base: &Path,
    api: Option<&Api>,
    extra_args: &[OsString],
) -> Result<Child, String> {
    command(config, base, api, extra_args)
        .spawn()
        .map_err(|error| format!("Cannot start {}: {error}", config.game_path(base).display()))
}

/// Like [`launch`], but the game takes this process's place where the OS can
/// do that (Unix); it only returns on those if the game could not be started.
/// Elsewhere it is [`launch`].
///
/// For a launcher that has shown nothing yet: the OS then sees one program
/// from start to end. In a macOS application bundle that is what keeps the
/// app in the Dock, instead of one that quits as its game appears.
pub fn launch_in_place(
    config: &LauncherConfig,
    base: &Path,
    api: Option<&Api>,
    extra_args: &[OsString],
) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = command(config, base, api, extra_args).exec();
        Err(format!(
            "Cannot start {}: {error}",
            config.game_path(base).display()
        ))
    }
    #[cfg(not(unix))]
    launch(config, base, api, extra_args).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    adapter_name: format!("{name} on {}", backend.label()),
                    driver: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn driver_version_per_api() {
        let amd_vulkan = driver_version(
            "AMD proprietary driver",
            "26.11.2 (AMD proprietary shader compiler)",
        );
        assert_eq!(amd_vulkan, "26.11.2");
        assert_eq!(driver_version("Intel Corporation", "101.7095"), "101.7095");
        assert_eq!(driver_version("32.0.101.7095", ""), "32.0.101.7095");
    }

    #[test]
    fn config_reads_the_documented_example() {
        let config: LauncherConfig = toml::from_str(
            r#"
            title = "Bistro"
            game = "bistro_demo.exe"
            backends = ["vulkan", "dx12"]
            preferred_backend = "vulkan"
            [notes]
            dx12 = "Needed for XeSS and FSR 4."
            [[modes]]
            label = "Benchmark"
            args = ["--benchmark"]
            "#,
        )
        .unwrap();
        assert_eq!(config.modes.len(), 1);
        assert_eq!(config.modes[0].args, ["--benchmark"]);
        assert_eq!(config.modes[0].hint, "");
        assert_eq!(config.backends, [Backend::Vulkan, Backend::Dx12]);
        assert_eq!(config.notes[&Backend::Dx12], "Needed for XeSS and FSR 4.");
        assert!(config.hide_console);
    }

    #[test]
    fn no_menu_without_a_choice() {
        let one = [gpu("Apple A18 Pro", 0, 0, &[Backend::Metal])];
        assert_eq!(only_option(&one).unwrap().unwrap().backend, Backend::Metal);
        assert!(only_option(&[]).unwrap().is_none());
        // Two APIs, or two GPUs, are a choice.
        let apis = [gpu(
            "Iris Xe",
            0x8086,
            0x9a49,
            &[Backend::Vulkan, Backend::Dx12],
        )];
        assert!(only_option(&apis).is_none());
        let gpus = [
            gpu("A", 1, 1, &[Backend::Vulkan]),
            gpu("B", 2, 2, &[Backend::Vulkan]),
        ];
        assert!(only_option(&gpus).is_none());
    }

    #[test]
    fn one_config_for_every_platform() {
        let path = std::env::temp_dir().join(format!("launcher-any-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            "game = \"bistro_demo\"\nbackends = [\"vulkan\", \"dx12\", \"metal\"]\n",
        )
        .unwrap();
        let config = LauncherConfig::load(&path);
        std::fs::remove_file(&path).unwrap();
        let config = config.unwrap();
        assert!(
            config
                .backends
                .iter()
                .all(|backend| backend.on_this_platform())
        );
        assert!(!config.backends.is_empty());
        let game = config.game_path(Path::new("base"));
        assert_eq!(game.extension().is_some(), cfg!(windows));
        // A name with an extension is used as written.
        let config = LauncherConfig {
            game: "game.exe".into(),
            ..Default::default()
        };
        assert_eq!(
            config.game_path(Path::new("base")),
            Path::new("base").join("game.exe")
        );
    }

    #[test]
    fn config_with_a_byte_order_mark_loads() {
        let path = std::env::temp_dir().join(format!("launcher-bom-{}.toml", std::process::id()));
        std::fs::write(&path, "\u{feff}title = \"Bistro\"\n").unwrap();
        let config = LauncherConfig::load(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(config.unwrap().title, "Bistro");
    }

    #[test]
    fn preferred_backend_only_where_the_gpu_has_it() {
        let config = LauncherConfig {
            backends: vec![Backend::Vulkan, Backend::Dx12],
            preferred_backend: Some(Backend::Dx12),
            ..Default::default()
        };
        let both = gpu("A", 1, 1, &[Backend::Vulkan, Backend::Dx12]);
        let vulkan = gpu("B", 2, 2, &[Backend::Vulkan]);
        assert_eq!(config.default_backend(&both), Some(Backend::Dx12));
        assert_eq!(config.default_backend(&vulkan), Some(Backend::Vulkan));
    }

    #[test]
    fn a_choice_is_found_by_pci_id_not_name() {
        let gpus = [gpu(
            "AMD Radeon(TM) RX",
            0x1002,
            0x73df,
            &[Backend::Dx12, Backend::Vulkan],
        )];
        let choice = Choice {
            gpu_name: "AMD Radeon RX".into(),
            gpu_vendor: 0x1002,
            gpu_device: 0x73df,
            backend: Backend::Vulkan,
            skip_menu: true,
        };
        let (index, api) = choice.find(&gpus).unwrap();
        assert_eq!(index, 0);
        assert_eq!(api.backend, Backend::Vulkan);
        // A GPU that is gone (an unplugged external GPU) is not found.
        assert!(choice.find(&gpus[..0]).is_none());
    }

    #[test]
    fn a_new_log_keeps_the_one_before() {
        let dir = std::env::temp_dir().join(format!("launcher-log-{}", std::process::id()));
        let path = dir.join("game.log");
        std::fs::remove_dir_all(&dir).ok();
        // The folder does not exist before the first run.
        std::io::Write::write_all(&mut start_log(&path).unwrap(), b"first").unwrap();
        std::io::Write::write_all(&mut start_log(&path).unwrap(), b"second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        let previous = dir.join("game.previous.log");
        assert_eq!(std::fs::read_to_string(&previous).unwrap(), "first");
        // Only one run back is kept.
        drop(start_log(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&previous).unwrap(), "second");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The test binary stands in for the game: `--list` prints its tests.
    #[test]
    fn what_the_game_prints_is_logged() {
        let title = format!("launcher-test-{}", std::process::id());
        let Some(log) = log_path(&title) else {
            return;
        };
        let game = std::env::current_exe().unwrap();
        let config = LauncherConfig {
            title,
            game: game.file_name().unwrap().into(),
            args: vec!["--list".into()],
            ..Default::default()
        };
        let mut child = launch(&config, game.parent().unwrap(), None, &[]).unwrap();
        assert!(child.wait().unwrap().success());
        let printed = std::fs::read_to_string(&log).unwrap();
        std::fs::remove_dir_all(log.parent().unwrap()).ok();
        assert!(
            printed.contains("what_the_game_prints_is_logged"),
            "{printed}"
        );
    }

    #[test]
    fn the_game_gets_the_environment_of_the_config() {
        let config: LauncherConfig = toml::from_str(concat!(
            "game = \"game\"\n",
            "log = false\n",
            "[env]\n",
            "BEVY_RENDER_TARGETS_LOCK = \"dlss,solari\"\n",
            "WGPU_BACKEND = \"gl\"\n",
        ))
        .unwrap();
        let command = command(&config, Path::new("."), None, &[]);
        let variable = |name: &str| {
            command
                .get_envs()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
        };
        assert_eq!(
            variable("BEVY_RENDER_TARGETS_LOCK"),
            Some(Some("dlss,solari".to_string()))
        );
        // The player's own choice of API is not the config's to make.
        assert_eq!(variable("WGPU_BACKEND"), Some(None));
    }

    #[test]
    fn the_log_is_next_to_the_choice() {
        let (Some(log), Some(choice)) = (log_path("A Game"), Choice::path("A Game")) else {
            return;
        };
        assert_eq!(log.parent(), choice.parent());
        assert_eq!(log.file_name().unwrap(), "game.log");
    }

    #[test]
    fn choice_round_trips() {
        let choice = Choice::new(&gpu("G", 3, 4, &[Backend::Vulkan]), Backend::Vulkan, true);
        let text = toml::to_string(&choice).unwrap();
        assert_eq!(toml::from_str::<Choice>(&text).unwrap(), choice);
    }
}
