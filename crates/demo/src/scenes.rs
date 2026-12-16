//! The demo's scenes: the packs it finds, and the one path that puts a pack
//! into the world, at start and on a change.
//!
//! A scene is a pack (`bevy_render_packs`): a folder with a manifest naming
//! its files, its cameras, its sun and its view. The camera with its render
//! features, the atmosphere, the sky light and the sun are the demo's one
//! shared pipeline (`spawn_demo_pipeline`). Nothing here names a scene: the
//! demo shows what is in `assets/packs` (bundled) and `packs` (installed).
//! A pack whose manifest asks for a `profile` (behaviour beyond what the
//! manifest says) is refused: this demo knows none.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use bevy::{
    ecs::system::SystemParam,
    light::{Atmosphere, DirectionalLight, SpotLight, atmosphere::ScatteringMedium},
    prelude::*,
    world_serialization::WorldAssetRoot,
};
use bevy_render_packs::install::{self, Progress, Stage};
use bevy_render_packs::{Origin, Pack, State};
use bevy_render_targets::{CameraEffects, RenderReadiness};

use crate::settings::{LightingState, ShownCamera};

/// The pack a scripted run opens on when it names none (the dev API, a plan):
/// the Proving Ground, our internal test zoo, made by the demo's own scripts.
/// It is in `assets/packs` of the source tree only; the package leaves it out
/// (`cargo xtask dist`), and nothing a player starts opens it: the main menu
/// lists it only in a debug run ([`DEBUG_PACKS`]), and a player's
/// `--benchmark` measures [`first_ready_demo`].
pub const DEFAULT_PACK: &str = "proving-ground";
/// Packs that are test grounds, not demos: the main menu lists them only in a
/// debug run (`--debug` or `BRT_DEBUG=1`). They still open by name
/// (`--scene`, `BRT_SCENE`, the dev API, capture plans).
pub const DEBUG_PACKS: &[&str] = &[DEFAULT_PACK];
static DEBUG: AtomicBool = AtomicBool::new(false);

/// Sets whether this is a debug run (the main menu lists [`DEBUG_PACKS`]).
pub fn set_debug(on: bool) {
    DEBUG.store(on, Ordering::Relaxed);
}

/// Whether this is a debug run.
pub fn debug() -> bool {
    DEBUG.load(Ordering::Relaxed)
}
/// The main menu's own scene: nothing. A person's run opens on it, under the
/// main menu, and comes back to it when a demo is left. It is in the registry
/// like a pack and is not one: it has no tile or card and is in no list.
pub const MENU: &str = "menu";

/// A scene the demo can show: a pack in the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SceneId(u16);

/// A pack as the demo keeps it. The names are leaked once when the pack is
/// registered: there are a handful of packs in a run, and the menus and the
/// dev API hold on to plain `&'static str`.
struct Entry {
    pack: Pack,
    id: &'static str,
    label: &'static str,
    cameras: Vec<SceneCamera>,
    state: PackState,
}

/// Whether a pack can be shown, and if not, how far it is from it.
#[derive(Clone, Debug, PartialEq)]
pub enum PackState {
    /// Its files are here.
    Ready,
    /// The demo has its manifest; its files are to be downloaded.
    Available { bytes: u64 },
    /// Being downloaded and laid out: 0 to 1, and what is being done.
    Installing { fraction: f32, stage: &'static str },
    /// The install failed, with why. Asking for the pack again tries again.
    Failed(String),
}

impl PackState {
    fn of(pack: &Pack) -> Self {
        match pack.state {
            State::Ready => Self::Ready,
            State::Fetch { bytes } => Self::Available { bytes },
        }
    }

    /// As the dev API names it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Available { .. } => "available",
            Self::Installing { .. } => "installing",
            Self::Failed(_) => "failed",
        }
    }
}

/// The GPU memory the driver lets this process use, in MiB; 0 until it is
/// known, and where the backend does not say.
static GPU_BUDGET_MIB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The GPU shares the system's memory (an integrated GPU): what its driver
/// reports as its budget is memory the rest of the machine is using too.
static GPU_SHARES_MEMORY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Keeps what the packs are measured against up to date: the driver's budget
/// for this process, or, where a driver gives none (wgpu does not ask Mesa's
/// RADV for one), the size of the GPU's memory. The size is the more
/// generous of the two, since other programs use some of it; a pack's need
/// is taken with a margin either way ([`FIT_MARGIN_PERCENT`]).
pub fn follow_gpu_budget(
    budget: Option<Res<bevy_render_targets::GpuMemoryBudget>>,
    local: Option<Res<bevy_render_targets::GpuLocalMemory>>,
    profile: Option<Res<crate::ScaleProfile>>,
) {
    if let Some(budget) = budget {
        GPU_BUDGET_MIB.store(budget.budget >> 20, Ordering::Relaxed);
    } else if let Some(local) = local {
        GPU_BUDGET_MIB.store(local.total >> 20, Ordering::Relaxed);
    }
    if let Some(profile) = profile {
        GPU_SHARES_MEMORY.store(*profile == crate::ScaleProfile::Igpu, Ordering::Relaxed);
    }
}

/// The shown scene's sunlight colour, before the atmosphere and the clouds.
pub fn sun_color() -> Color {
    let [red, green, blue] = current()
        .with(|entry| entry.pack.manifest.sun.color)
        .unwrap_or([1.0, 1.0, 1.0]);
    Color::srgb(red, green, blue)
}

/// What the packs are measured against, in MiB: `None` until the renderer
/// has said (and for good where it never does).
pub fn gpu_budget_mib() -> Option<u64> {
    Some(GPU_BUDGET_MIB.load(Ordering::Relaxed)).filter(|budget| *budget > 0)
}

/// What a GPU has to allow over a pack's measured need for the pack to count
/// as fitting, in percent of that need.
const FIT_MARGIN_PERCENT: u64 = 115;

/// Whether this machine's GPU can hold a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// As published.
    Full,
    /// As its low-end variant, with its textures reduced.
    LowEnd,
    /// Neither way: it needs more GPU memory than there is.
    TooSmall,
    /// The pack does not say what it needs, or the GPU's memory is not known.
    Unknown,
}

impl Fit {
    /// As the dev API names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::LowEnd => "low_end",
            Self::TooSmall => "too_small",
            Self::Unknown => "unknown",
        }
    }
}

/// The folder that holds `assets/` and `packs/`: where packs are installed.
static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// An install under way on its own thread.
struct Install {
    scene: SceneId,
    /// Show the pack once it is in.
    show: bool,
    shared: Arc<Mutex<InstallShared>>,
}

#[derive(Default)]
struct InstallShared {
    progress: Option<Progress>,
    result: Option<Result<PathBuf, String>>,
}

static INSTALLS: Mutex<Vec<Install>> = Mutex::new(Vec::new());

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Downloading => "downloading",
        Stage::Verifying => "checking",
        Stage::Extracting => "unpacking",
        Stage::Optimizing => "reducing textures",
    }
}

/// Starts downloading `scene`'s pack, on a thread of its own; `show` changes to
/// it once it is in. `low_end` installs its reduced variant; left open, the
/// variant this machine's GPU can hold is taken ([`SceneId::fit`]). Nothing
/// happens for a pack that is ready or already being installed.
pub fn start_install(scene: SceneId, show: bool, low_end: Option<bool>) {
    let mut installs = INSTALLS.lock().unwrap();
    if let Some(running) = installs.iter_mut().find(|install| install.scene == scene) {
        running.show |= show;
        return;
    }
    let Some(pack) = scene.pack() else {
        return;
    };
    // A pack that is here as published can still be reduced, in place.
    let reduce =
        low_end == Some(true) && pack.manifest.low_end.is_some() && pack.reduced_to.is_none();
    if scene.state() == PackState::Ready && !reduce {
        return;
    }
    let Some(root) = ROOT.get().cloned() else {
        return;
    };
    info!("pack `{}`: installing", pack.manifest.id);
    scene.set_state(PackState::Installing {
        fraction: 0.0,
        stage: stage_name(Stage::Downloading),
    });
    let shared = Arc::new(Mutex::new(InstallShared::default()));
    let thread_shared = shared.clone();
    let options = install::Options {
        low_end: low_end.unwrap_or(scene.fit() == Fit::LowEnd),
        ..install::Options::from_env()
    };
    std::thread::spawn(move || {
        let result = install::install(&pack, &root, &options, &mut |progress| {
            thread_shared.lock().unwrap().progress = Some(progress)
        });
        thread_shared.lock().unwrap().result = Some(result);
    });
    installs.push(Install {
        scene,
        show,
        shared,
    });
}

/// Follows the installs under way: their progress for the menu and the dev
/// API, and when one is in, the pack as it now is, shown if that was asked.
pub fn poll_installs(mut request: ResMut<SceneChangeRequest>) {
    let mut installs = INSTALLS.lock().unwrap();
    installs.retain(|install| {
        let (progress, result) = {
            let mut shared = install.shared.lock().unwrap();
            (shared.progress, shared.result.take())
        };
        match result {
            None => {
                if let Some(progress) = progress {
                    install.scene.set_state(PackState::Installing {
                        fraction: progress.fraction(),
                        stage: stage_name(progress.stage),
                    });
                }
                true
            }
            Some(installed) => {
                match installed.and_then(|dir| bevy_render_packs::read(&dir, Origin::Installed)) {
                    Ok(pack) if pack.state == State::Ready => {
                        info!("pack `{}`: installed", pack.manifest.id);
                        install.scene.replace_pack(pack);
                        if install.show {
                            request.0 = Some(install.scene);
                        }
                    }
                    Ok(pack) => {
                        let why = format!(
                            "pack `{}`: its sources were downloaded, and files its manifest names are still missing",
                            pack.manifest.id
                        );
                        error!("{why}");
                        install.scene.set_state(PackState::Failed(why));
                    }
                    Err(why) => {
                        error!("pack `{}`: {why}", install.scene.name());
                        install.scene.set_state(PackState::Failed(why));
                    }
                }
                false
            }
        }
    });
}

/// Downloads `scene`'s pack before the window opens, saying how far it is on
/// the console: the first run of a pack named on the command line.
pub fn install_now(scene: SceneId, low_end: bool) -> Result<(), String> {
    let (Some(pack), Some(root)) = (scene.pack(), ROOT.get()) else {
        return Err("there is no such pack".into());
    };
    // Here already, and as the variant asked for (a full pack can still be
    // reduced; a reduced one is not made full again here).
    let reduce = low_end && pack.manifest.low_end.is_some() && pack.reduced_to.is_none();
    if scene.state() == PackState::Ready && !reduce {
        return Ok(());
    }
    let bytes = match PackState::of(&pack) {
        PackState::Available { bytes } => bytes,
        _ => 0,
    };
    let size = if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    };
    println!(
        "{}: downloading {size} and preparing it (once)",
        pack.manifest.name
    );
    let mut said = (Stage::Downloading, u32::MAX);
    let options = install::Options {
        low_end,
        ..install::Options::from_env()
    };
    let dir = install::install(&pack, root, &options, &mut |progress| {
        let percent = if progress.total == 0 {
            0
        } else {
            (progress.done * 100 / progress.total) as u32
        };
        // A line every ten percent of each stage.
        if (progress.stage, percent / 10) != said {
            said = (progress.stage, percent / 10);
            println!(
                "  source {} of {}: {} {percent}%",
                progress.source,
                progress.sources,
                stage_name(progress.stage)
            );
        }
    })?;
    let pack = bevy_render_packs::read(&dir, Origin::Installed)?;
    if pack.state != State::Ready {
        return Err(
            "its sources were downloaded, and files its manifest names are still missing".into(),
        );
    }
    scene.replace_pack(pack);
    Ok(())
}

static REGISTRY: RwLock<Vec<Entry>> = RwLock::new(Vec::new());
/// The scene that is shown, for the places that list its cameras without the
/// world at hand (the menu rows' choices and their names). [`SelectedScene`]
/// is the resource the systems read; the two are set together.
static CURRENT: AtomicU16 = AtomicU16::new(0);

fn leak(text: &str) -> &'static str {
    Box::leak(text.to_string().into_boxed_str())
}

/// Registers `packs` as the demo's scenes, the pack to open on first. A pack
/// that asks for a profile is refused, with the reason: this build has none.
pub fn register(packs: Vec<Pack>) -> Vec<String> {
    let mut problems = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    for pack in packs {
        let profile = pack.manifest.profile.as_str();
        if !profile.is_empty() {
            problems.push(format!(
                "pack `{}` asks for the profile `{profile}`, which this build does not have",
                pack.manifest.id
            ));
            continue;
        }
        let cameras = pack_cameras(&pack);
        entries.push(Entry {
            id: leak(&pack.manifest.id),
            label: leak(&pack.manifest.name),
            cameras,
            state: PackState::of(&pack),
            pack,
        });
    }
    // The pack the demo ships with comes first: index 0 is the default. Then
    // the packs that are here, then the ones that are to be downloaded.
    entries.sort_by_key(|entry| (entry.id != DEFAULT_PACK, entry.state != PackState::Ready));
    // And last, where nothing counts it, the main menu's empty scene.
    let menu = Pack::in_memory(MENU, "Main menu", "");
    entries.push(Entry {
        id: MENU,
        label: "Main menu",
        cameras: pack_cameras(&menu),
        state: PackState::Ready,
        pack: menu,
    });
    *REGISTRY.write().unwrap() = entries;
    CURRENT.store(0, Ordering::Relaxed);
    problems
}

/// Finds the packs under `root` (the folder that holds `assets/`) and
/// registers them. The problems: manifests that do not read, profiles this
/// build does not have.
pub fn discover(root: &Path) -> Vec<String> {
    let _ = ROOT.set(root.to_path_buf());
    let (packs, mut problems) = bevy_render_packs::scan(root);
    problems.extend(register(packs));
    problems
}

/// The cameras a pack's manifest lists.
fn pack_cameras(pack: &Pack) -> Vec<SceneCamera> {
    let mut cameras: Vec<SceneCamera> = pack
        .manifest
        .cameras
        .iter()
        .map(|camera| {
            let name = leak(&camera.name);
            let placed = match (
                camera.orbit,
                camera.position,
                camera.look_at,
                camera.forward,
            ) {
                (Some(orbit), ..) => SceneCamera::orbit(
                    name,
                    Orbit {
                        centre: Vec3::from(orbit.centre),
                        radius: orbit.radius,
                        period: orbit.period,
                        tilt_deg: orbit.tilt_deg,
                        inwards: orbit.inwards,
                        swing_deg: orbit.swing_deg,
                    },
                ),
                (None, Some(position), Some(look_at), _) => {
                    SceneCamera::new(name, Vec3::from(position), Vec3::from(look_at))
                }
                (None, Some(position), None, Some(forward)) => SceneCamera::new(
                    name,
                    Vec3::from(position),
                    Vec3::from(position) + Vec3::from(forward),
                ),
                // `bevy_render_packs::parse` lets nothing else through.
                _ => SceneCamera::new(name, Vec3::new(0.0, 1.7, 5.0), Vec3::new(0.0, 1.0, 0.0)),
            };
            SceneCamera {
                fov_degrees: camera.fov_degrees,
                ..placed
            }
        })
        .collect();
    if cameras.is_empty() {
        // A pack without a camera is looked at from a standing height.
        cameras.push(SceneCamera::new(
            "Start",
            Vec3::new(0.0, 1.7, 5.0),
            Vec3::new(0.0, 1.0, 0.0),
        ));
    }
    cameras
}

/// Every scene the demo can show, the default first. The main menu's empty
/// scene is not one of them.
pub fn all() -> Vec<SceneId> {
    (0..(registry().len() as u16).saturating_sub(1))
        .map(SceneId)
        .collect()
}

/// The demos the main menu lists: [`all`], without [`DEBUG_PACKS`] unless this
/// is a debug run.
pub fn listed() -> Vec<SceneId> {
    let debug = debug();
    all()
        .into_iter()
        .filter(|scene| debug || !DEBUG_PACKS.contains(&scene.name()))
        .collect()
}

/// The demo a player's `--benchmark` measures when it names none: the first
/// the main menu lists that is installed, and never one of [`DEBUG_PACKS`]
/// (they are for our tests, not for players).
pub fn first_ready_demo() -> Option<SceneId> {
    all()
        .into_iter()
        .filter(|scene| !DEBUG_PACKS.contains(&scene.name()))
        .find(|scene| scene.state() == PackState::Ready)
}

/// The main menu's empty scene ([`MENU`]).
pub fn menu() -> SceneId {
    SceneId((registry().len() as u16).saturating_sub(1))
}

impl SceneId {
    fn with<T>(self, read: impl FnOnce(&Entry) -> T) -> Option<T> {
        registry().get(self.0 as usize).map(read)
    }

    /// The scene `name` stands for: a pack's id, as `--scene`, `BRT_SCENE`
    /// and the dev API write it.
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim().to_ascii_lowercase().replace('_', "-");
        registry()
            .iter()
            .position(|entry| entry.id == name)
            .map(|index| Self(index as u16))
    }

    /// Whether this is the main menu's empty scene and not a pack.
    pub fn is_menu(self) -> bool {
        self.name() == MENU
    }

    /// The pack's id.
    pub fn name(self) -> &'static str {
        self.with(|entry| entry.id).unwrap_or("none")
    }

    /// The name the menus show.
    pub fn label(self) -> &'static str {
        self.with(|entry| entry.label).unwrap_or("No scene")
    }

    /// The scene's static cameras, the first one where it opens.
    pub fn cameras(self) -> Vec<SceneCamera> {
        self.with(|entry| entry.cameras.clone()).unwrap_or_default()
    }

    /// The point the pack's scene is captured from to light it, if it has one (`[probe]`).
    pub fn probe(self) -> Option<bevy_render_packs::Probe> {
        self.with(|entry| entry.pack.manifest.probe).flatten()
    }

    /// The scene's own vertical field of view, in degrees.
    pub fn fov_degrees(self) -> f32 {
        self.with(|entry| entry.pack.manifest.view.fov_degrees)
            .unwrap_or(60.0)
    }

    /// The pack itself.
    pub fn pack(self) -> Option<Pack> {
        self.with(|entry| entry.pack.clone())
    }

    /// Whether the pack can be shown, or how far it is from it.
    pub fn state(self) -> PackState {
        self.with(|entry| entry.state.clone())
            .unwrap_or(PackState::Failed("no such pack".into()))
    }

    fn set_state(self, state: PackState) {
        if let Some(entry) = REGISTRY.write().unwrap().get_mut(self.0 as usize) {
            entry.state = state;
        }
    }

    /// The pack as it is after its install: its files in `packs/<id>`.
    fn replace_pack(self, pack: Pack) {
        let cameras = pack_cameras(&pack);
        if let Some(entry) = REGISTRY.write().unwrap().get_mut(self.0 as usize) {
            entry.state = PackState::of(&pack);
            entry.cameras = cameras;
            entry.pack = pack;
        }
    }

    /// Whether this machine's GPU can hold the pack, by what its manifest
    /// says it needs and what the driver says there is.
    pub fn fit(self) -> Fit {
        let Some((needs, low_end)) =
            self.with(|entry| (entry.pack.manifest.needs, entry.pack.manifest.low_end))
        else {
            return Fit::Unknown;
        };
        let budget = GPU_BUDGET_MIB.load(Ordering::Relaxed);
        // A pack's figure is what was in use on the machine it was measured
        // on. Another machine's window, its upscaler and its driver take
        // their own share, so a pack fits where there is a margin over it.
        let fits = |mib: u32| budget * 100 >= mib as u64 * FIT_MARGIN_PERCENT;
        // An integrated GPU's budget is the system's memory, shared with
        // everything else running: a pack that offers a reduced variant is
        // given as that variant there, however large the figure.
        let shared = GPU_SHARES_MEMORY.load(Ordering::Relaxed) && low_end.is_some();
        match (needs, budget) {
            (None, _) | (_, 0) => Fit::Unknown,
            (Some(needs), _) if fits(needs.gpu_memory_mib) && !shared => Fit::Full,
            _ if low_end.is_some_and(|low_end| fits(low_end.gpu_memory_mib)) => Fit::LowEnd,
            _ => Fit::TooSmall,
        }
    }

    /// The size the installed pack's textures were reduced to, if it is its
    /// low-end variant.
    pub fn reduced_to(self) -> Option<u32> {
        self.with(|entry| entry.pack.reduced_to).flatten()
    }

    /// Where the pack was found: `bundled` or `installed`.
    pub fn origin(self) -> &'static str {
        match self.with(|entry| entry.pack.origin) {
            Some(Origin::Bundled) => "bundled",
            Some(Origin::Installed) => "installed",
            None => "none",
        }
    }
}

/// A static camera of a scene: the General menu's Static camera row, the
/// 1/2/3 keys and the dev API put the view on it by index or by name.
#[derive(Clone, Copy, Debug)]
pub struct SceneCamera {
    pub name: &'static str,
    /// Where the view is put. For an orbit, where it starts.
    pub transform: Transform,
    /// The view moves by itself while it is on this camera.
    pub orbit: Option<Orbit>,
    /// The camera's own vertical field of view, in degrees; the scene's
    /// where it has none.
    pub fov_degrees: Option<f32>,
}

/// A camera that walks a circle around a point, looking outwards: the room
/// from its middle, all the way round. Or looking at the point (`inwards`),
/// and to and fro over an arc of the circle and not round it (`swing_deg`):
/// a scene that is all on one side, passed along its front.
#[derive(Clone, Copy, Debug)]
pub struct Orbit {
    pub centre: Vec3,
    pub radius: f32,
    /// Seconds for one turn.
    pub period: f32,
    /// Degrees the view looks down from level.
    pub tilt_deg: f32,
    /// Looks at the centre and not away from it.
    pub inwards: bool,
    /// The arc it swings over, about the side towards +Z, in degrees; 0
    /// goes all the way round.
    pub swing_deg: f32,
}

impl Orbit {
    /// The view `seconds` into the turn.
    pub fn at(&self, seconds: f32) -> Transform {
        let turn = seconds / self.period * std::f32::consts::TAU;
        let angle = if self.swing_deg > 0.0 {
            // Slowing into each end and out of it.
            std::f32::consts::FRAC_PI_2 + self.swing_deg.to_radians() / 2.0 * turn.sin()
        } else {
            turn
        };
        let outwards = Vec3::new(angle.cos(), 0.0, angle.sin());
        let position = self.centre + outwards * self.radius;
        let down = self.tilt_deg.to_radians();
        let level = if self.inwards { -outwards } else { outwards };
        Transform::from_translation(position)
            .looking_to(level * down.cos() - Vec3::Y * down.sin(), Vec3::Y)
    }
}

impl SceneCamera {
    pub fn new(name: &'static str, position: Vec3, look_at: Vec3) -> Self {
        Self {
            name,
            transform: Transform::from_translation(position).looking_at(look_at, Vec3::Y),
            orbit: None,
            fov_degrees: None,
        }
    }

    pub fn orbit(name: &'static str, orbit: Orbit) -> Self {
        Self {
            name,
            transform: orbit.at(0.0),
            orbit: Some(orbit),
            fov_degrees: None,
        }
    }
}

/// Moves the view along its orbit while it is on an orbiting camera. Free
/// movement (Walk or Fly) and any other static camera end it; coming back to
/// the camera starts the turn again.
pub fn orbit_camera(
    time: Res<Time>,
    mode: Res<crate::CameraMode>,
    shown: Res<ShownCamera>,
    selected: Res<SelectedScene>,
    mut views: Query<&mut Transform, crate::MainView>,
    mut turning: Local<Option<(SceneId, usize, f32)>>,
) {
    let orbit = (*mode == crate::CameraMode::Static)
        .then(|| {
            selected
                .0
                .cameras()
                .get(shown.0)
                .and_then(|camera| camera.orbit)
        })
        .flatten();
    let (Some(orbit), Ok(mut view)) = (orbit, views.single_mut()) else {
        *turning = None;
        return;
    };
    let seconds = match *turning {
        Some((scene, camera, seconds)) if scene == selected.0 && camera == shown.0 => {
            // Something else moved the view (a pose set by hand): let it be.
            if view.translation.distance(orbit.at(seconds).translation) > 1e-3 {
                *turning = None;
                return;
            }
            seconds + time.delta_secs()
        }
        // Only from the camera's own pose: the view was just put on it.
        _ if view.translation.distance(orbit.at(0.0).translation) < 1e-3 => 0.0,
        _ => return,
    };
    *turning = Some((selected.0, shown.0, seconds));
    *view = orbit.at(seconds);
}

/// A static camera has the field of view it was authored with. While the view
/// stands on one it has that camera's (or the scene's, where the camera has
/// none); when it leaves, the scene's comes back once, and a field of view
/// set by hand after that is left alone.
pub fn follow_camera_fov(
    mode: Res<crate::CameraMode>,
    shown: Res<ShownCamera>,
    selected: Res<SelectedScene>,
    mut views: Query<(&Transform, &mut Projection), crate::MainView>,
    mut was_on: Local<bool>,
) {
    let Ok((transform, mut projection)) = views.single_mut() else {
        return;
    };
    let camera = (*mode == crate::CameraMode::Static)
        .then(|| selected.0.cameras().get(shown.0).copied())
        .flatten()
        .filter(|camera| {
            camera.orbit.is_some()
                || camera.transform.translation.distance(transform.translation) < 1e-3
        });
    let wanted = match camera {
        Some(camera) => camera.fov_degrees.unwrap_or(selected.0.fov_degrees()),
        None if *was_on => selected.0.fov_degrees(),
        None => return,
    };
    *was_on = camera.is_some();
    if let Projection::Perspective(perspective) = projection.as_mut()
        && (perspective.fov.to_degrees() - wanted).abs() > 1e-3
    {
        perspective.fov = wanted.to_radians();
    }
}

pub fn current() -> SceneId {
    SceneId(CURRENT.load(Ordering::Relaxed))
}

pub(crate) fn set_current(scene: SceneId) {
    CURRENT.store(scene.0, Ordering::Relaxed);
}

/// The name of the shown scene's static camera `index`.
pub fn camera_name(index: usize) -> &'static str {
    current()
        .cameras()
        .get(index)
        .map_or("Camera", |camera| camera.name)
}

/// The registry, read. In the demo it is filled once, before the app is
/// built (`discover`).
///
/// In tests nothing fills it, and it then holds one pack, [`TEST_PACK`], as
/// when it is the only scene installed: its cameras and its tour are what the
/// tests of the menus, the dev API and the capture plans are written against.
fn registry() -> std::sync::RwLockReadGuard<'static, Vec<Entry>> {
    #[cfg(test)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let mut pack = Pack::in_memory("test-ground", "Test Ground", "");
            pack.manifest = bevy_render_packs::parse(TEST_PACK).expect("the test pack reads");
            register(vec![pack]);
        });
    }
    REGISTRY.read().unwrap()
}

/// The pack the tests' registry holds: seven static cameras on a square,
/// apart from each other, as a scene's stations are.
#[cfg(test)]
const TEST_PACK: &str = r#"format = 1
id = "test-ground"
name = "Test Ground"
version = "1"
license = "MIT"

[[file]]
path = "ground.glb"

[[camera]]
name = "North"
position = [0.0, 1.7, -20.0]
look_at = [0.0, 1.5, 0.0]

[[camera]]
name = "East"
position = [20.0, 1.7, 0.0]
look_at = [0.0, 1.5, 0.0]

[[camera]]
name = "South"
position = [0.0, 1.7, 20.0]
look_at = [0.0, 1.5, 0.0]

[[camera]]
name = "West"
position = [-20.0, 1.7, 0.0]
look_at = [0.0, 1.5, 0.0]

[[camera]]
name = "Tower"
position = [12.0, 9.0, 12.0]
look_at = [0.0, 0.0, 0.0]

[[camera]]
name = "Middle"
position = [2.0, 1.7, 2.0]
look_at = [-8.0, 1.2, -6.0]

[[camera]]
name = "Corner"
position = [-15.0, 2.5, -15.0]
look_at = [0.0, 1.0, 0.0]
"#;

/// The scene currently shown.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SelectedScene(pub SceneId);

/// A pending scene change, set by the main menu or the dev API.
#[derive(Resource, Default)]
pub struct SceneChangeRequest(pub Option<SceneId>);

/// Everything a scene spawned, cleared when the scene changes.
#[derive(Component)]
pub struct SceneRoot;

/// How far the point lights of a scene file reach, in metres
/// (`light_range` in the pack's manifest).
#[derive(Component)]
pub struct SceneLightRange(pub f32);

/// A root of a scene file that belongs to a layer of the scene: shown and
/// hidden with it ([`set_layer`]).
#[derive(Component)]
pub struct SceneLayer(pub usize);

/// A layer of the shown scene: loaded with it, shown or hidden on demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerState {
    pub id: &'static str,
    pub name: &'static str,
    pub on: bool,
    /// The manifest's `full_only`: see [`LayerState::offered`].
    pub full_only: bool,
    /// A file of the layer is not on this machine (a geometry cache that
    /// is put in by hand): the layer cannot be shown.
    pub missing: bool,
    /// Where that file belongs, for whoever is to put it there.
    pub missing_file: Option<&'static str>,
}

impl LayerState {
    /// Whether the menus offer this layer on this GPU. A `full_only` layer
    /// is for a GPU with memory of its own that runs the pack as published;
    /// where the fit is not known (the driver reports no budget) a GPU with
    /// its own memory is given the benefit of the doubt.
    pub fn offered(&self) -> bool {
        if self.missing {
            return false;
        }
        if !self.full_only {
            return true;
        }
        let shared = GPU_SHARES_MEMORY.load(Ordering::Relaxed);
        match current().fit() {
            Fit::Full => true,
            Fit::Unknown => !shared,
            Fit::LowEnd | Fit::TooSmall => false,
        }
    }

    /// Why it is not offered, for the menus and the dev API: in numbers
    /// where they are known.
    pub fn not_offered(&self) -> String {
        if self.missing {
            // What a person needs to act on it: where the file goes and
            // that nothing will download it.
            return match self.missing_file {
                Some(file) => format!(
                    "not installed: put its file at {file}. It is not hosted anywhere yet, so nothing downloads it; docs/geometry-cache.md says how it is made"
                ),
                None => "not installed: its file is not in the pack's folder, and nothing downloads it yet".into(),
            };
        }
        let needs = current()
            .pack()
            .and_then(|pack| pack.manifest.needs)
            .map(|needs| needs.gpu_memory_mib as f64 / 1024.0);
        let has = gpu_budget_mib().map(|budget| budget as f64 / 1024.0);
        match (needs, has) {
            (Some(needs), Some(has)) => format!(
                "needs the scene at full size, about {needs:.1} GB of GPU memory; this GPU has {has:.1} GB for the demo"
            ),
            (Some(needs), None) => {
                format!("needs the scene at full size, about {needs:.1} GB of GPU memory")
            }
            _ => "needs more GPU memory than this GPU has".into(),
        }
    }
}

/// The shown scene's layers, in the order its manifest has them.
static LAYERS: RwLock<Vec<LayerState>> = RwLock::new(Vec::new());

/// The shown scene's layers and whether each is on.
pub fn layers() -> Vec<LayerState> {
    LAYERS.read().unwrap().clone()
}

/// Shows or hides layer `index` of the shown scene; `None` flips it. What it
/// is now, or `None` when the scene has no such layer.
pub fn set_layer(index: usize, on: Option<bool>) -> Option<bool> {
    let mut layers = LAYERS.write().unwrap();
    let layer = layers.get_mut(index)?;
    layer.on = on.unwrap_or(!layer.on);
    Some(layer.on)
}

/// The index of the shown scene's layer with this id.
pub fn layer_index(id: &str) -> Option<usize> {
    LAYERS
        .read()
        .unwrap()
        .iter()
        .position(|layer| layer.id == id)
}

/// A scene file of a layer of the shown scene: what is put into the world
/// when its layer is switched on.
pub struct LayerFile {
    layer: usize,
    path: String,
    transform: Transform,
    lamps: bool,
    indoors: bool,
    animated: bool,
    light_range: Option<f32>,
    /// The file, loaded: held from the scene's start for a layer that is
    /// loaded with it, and from the first switch for one that is not, so
    /// every later switch finds it in memory.
    scene: Option<Handle<bevy::world_serialization::WorldAsset>>,
}

/// The shown scene's layer files.
#[derive(Resource, Default)]
pub struct LayerFiles(Vec<LayerFile>);

/// Nodes of the shown scene's files that its liquids stand in for (`[[water]] replaces`):
/// left out of the scene as it is placed.
#[derive(Resource, Default)]
pub struct ReplacedNodes(std::collections::HashSet<String>);

/// Takes out the nodes the scene's liquids replace, as the scene files are placed. Taken out,
/// not hidden: a hidden mesh would still be in Solari's raytraced scene, glowing and casting.
pub fn remove_replaced_nodes(
    mut commands: Commands,
    replaced: Res<ReplacedNodes>,
    named: Query<(Entity, &Name), Added<Name>>,
) {
    if replaced.0.is_empty() {
        return;
    }
    for (entity, name) in &named {
        if replaced.0.contains(name.as_str()) {
            commands.entity(entity).despawn();
        }
    }
}

/// The shown scene's sheets of water that belong to a layer, and the
/// springs that do, each with the place of its layer in the scene's list.
#[derive(Resource, Default)]
pub struct LayerWaters {
    sheets: Vec<(usize, bevy_render_packs::WaterSheet)>,
    springs: Vec<(usize, bevy_render_packs::Spring)>,
}

/// The file of layer `layer` that may be missing and is: a geometry cache,
/// or a scene file marked `optional`.
fn missing_file<'a>(pack: &'a Pack, layer: &str) -> Option<&'a str> {
    let there = |path: &str| pack.has_file(path);
    pack.manifest
        .sequences
        .iter()
        .filter(|sequence| sequence.layer.as_deref() == Some(layer))
        .map(|sequence| sequence.path.as_str())
        .chain(
            pack.manifest
                .files
                .iter()
                .filter(|file| file.optional && file.layer.as_deref() == Some(layer))
                .map(|file| file.path.as_str()),
        )
        .find(|path| !there(path))
}

/// On the root of a scene file that has an animation (`animated` in the
/// pack's manifest), with the file's asset path: [`play_scene_animations`]
/// starts it once the file is in the world.
#[derive(Component)]
pub struct SceneAnimated(pub String);

/// Starts a scene file's animation with Bevy's own animation player: the
/// file's first clip, repeating. The glTF loader has put an
/// `AnimationPlayer` where the animated nodes hang; it is given the clip.
pub fn play_scene_animations(
    scene_ready: On<bevy::world_serialization::WorldInstanceReady>,
    animated: Query<&SceneAnimated>,
    children: Query<&Children>,
    mut players: Query<&mut AnimationPlayer>,
    asset_server: Res<AssetServer>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut commands: Commands,
) {
    let Ok(SceneAnimated(path)) = animated.get(scene_ready.entity) else {
        return;
    };
    let clip = asset_server.load(bevy::gltf::GltfAssetLabel::Animation(0).from_asset(path.clone()));
    let (graph, index) = AnimationGraph::from_clip(clip);
    let graph = graphs.add(graph);
    let mut started = 0;
    for entity in children.iter_descendants(scene_ready.entity) {
        if let Ok(mut player) = players.get_mut(entity) {
            player.play(index).repeat();
            commands
                .entity(entity)
                .insert(AnimationGraphHandle(graph.clone()));
            started += 1;
        }
    }
    if started == 0 {
        warn!("{path}: marked animated, and nothing in it has an animation player");
    }
}

/// A geometry cache of the shown scene, as its pack describes it. On an
/// entity it is one that is to be played: [`play_sequences`] gives it its
/// player and its material.
#[derive(Component, Clone, Debug)]
pub struct SceneSequence {
    layer: Option<usize>,
    path: String,
    speed: f32,
    repeat: bool,
    hold: f32,
}

/// The shown scene's geometry caches.
#[derive(Resource, Default)]
pub struct LayerSequences(Vec<SceneSequence>);

/// A scatter of the shown scene: the asset paths of its table and of its
/// prototypes.
#[derive(Clone, Debug)]
pub struct SceneScatter {
    table: String,
    prototypes: String,
}

/// The shown scene's scatters that belong to a layer, each with the place of
/// its layer in the scene's list.
#[derive(Resource, Default)]
pub struct LayerScatters(Vec<(usize, SceneScatter)>);

/// Gives a [`SceneSequence`] what plays and draws it. The scenes' caches
/// are water, so the material is the water crate's white water: clear, and
/// foam where its surface is broken and fast.
pub fn play_sequences(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut materials: ResMut<Assets<bevy_water2::WhiteWaterMaterial>>,
    sequences: Query<
        (Entity, &SceneSequence),
        Without<bevy_render_geometry_cache::GeometryCachePlayer>,
    >,
) {
    for (entity, sequence) in &sequences {
        let material = materials.add(bevy_water2::white_water(
            Color::srgb(0.88, 0.96, 0.94),
            0.25,
            0.75,
        ));
        let mut player =
            bevy_render_geometry_cache::GeometryCachePlayer::new(asset_server.load(&sequence.path));
        player.speed = sequence.speed;
        player.repeat = sequence.repeat;
        player.hold = sequence.hold;
        // The material makes the foam from the speed itself.
        player.slow = LinearRgba::WHITE;
        player.fast = LinearRgba::WHITE;
        commands
            .entity(entity)
            .insert((player, MeshMaterial3d(material)));
    }
}

/// Water that is coming up to its height (`rise_from`, `rise_seconds` in the
/// pack's manifest).
#[derive(Component)]
pub struct Rising {
    to: f32,
    /// Metres a second.
    speed: f32,
}

/// A sheet of water as its pack describes it, where it starts from: the
/// liquid it is made of (water, without one), and over that what the sheet
/// says of its look.
fn water_sheet(sheet: &bevy_render_packs::WaterSheet) -> impl Bundle {
    let [x, height, z] = sheet.centre;
    let rises = sheet.rise_from > 0.0 && sheet.rise_seconds > 0.0;
    let from = if rises {
        height - sheet.rise_from
    } else {
        height
    };
    let liquid = sheet
        .liquid
        .as_deref()
        .and_then(bevy_water2::Liquid::from_name)
        .unwrap_or_default();
    let mut water = bevy_water2::Water {
        size: Vec2::from(sheet.size),
        flow: Vec2::from(sheet.flow),
        edge_foam_depth: sheet.edge_foam_depth,
        shore_foam: sheet.shore_foam,
        swell: sheet.swell,
        swell_length: sheet.swell_length,
        swell_towards: Vec2::from(sheet.swell_towards),
        shore: sheet.shore,
        endless: sheet.endless,
        ..liquid.water()
    };
    for (key, value) in sheet.look_numbers() {
        let Some(value) = value else {
            continue;
        };
        let field = match key {
            "clarity" => &mut water.clarity,
            "waves" => &mut water.waves,
            "wave_length" => &mut water.wave_length,
            "foam" => &mut water.foam,
            "reflection" => &mut water.reflection,
            "edge_foam" => &mut water.edge_foam,
            "chop" => &mut water.chop,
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
    for (key, color) in sheet.look_colors() {
        let Some([red, green, blue]) = color else {
            continue;
        };
        let field = match key {
            "color" => &mut water.color,
            "foam_color" => &mut water.foam_color,
            "glow_color" => &mut water.glow_color,
            "crust_color" => &mut water.crust_color,
            "rim_color" => &mut water.rim_color,
            "slag_color" => &mut water.slag_color,
            "shallow_color" => {
                water.shallow_color = Some(Color::srgb(red, green, blue));
                continue;
            }
            _ => continue,
        };
        *field = Color::srgb(red, green, blue);
    }
    if let Some(form) = sheet.form.as_deref().and_then(bevy_water2::Form::from_name) {
        water.form = form;
    }
    // A glow colour said, and no temperature, is the colour of its light.
    if sheet.glow_color.is_some() && sheet.temperature.is_none() {
        water.temperature = 0.0;
    }
    // The mirror draws the scene a second time: for a GPU that runs the
    // pack as published, where neither the pack nor its liquid says no.
    water.reflect = sheet.reflect.unwrap_or(water.reflect)
        && !matches!(current().fit(), Fit::LowEnd | Fit::TooSmall);
    (
        water,
        Transform::from_xyz(x, from, z)
            .with_rotation(Quat::from_rotation_y(sheet.turn_deg.to_radians())),
        Rising {
            to: height,
            speed: if rises {
                sheet.rise_from / sheet.rise_seconds
            } else {
                0.0
            },
        },
        SceneRoot,
    )
}

/// What of the shown scene rides its water (`[[float]]` in the pack's
/// manifest).
#[derive(Resource, Default)]
pub struct SceneFloats(Vec<bevy_render_packs::Float>);

/// Sets a scene file's floating nodes on the water, once the file is in the
/// world. A node floats whole: what hangs under it goes with it.
pub fn float_scene_nodes(
    scene_ready: On<bevy::world_serialization::WorldInstanceReady>,
    floats: Res<SceneFloats>,
    children: Query<&Children>,
    named: Query<(&Name, &ChildOf)>,
    mut commands: Commands,
) {
    if floats.0.is_empty() {
        return;
    }
    // Parents come before their children, so a node under one that floats
    // is known to be carried already.
    let mut carried = bevy::platform::collections::HashSet::new();
    for entity in children.iter_descendants(scene_ready.entity) {
        let Ok((name, parent)) = named.get(entity) else {
            continue;
        };
        if carried.contains(&parent.parent()) {
            carried.insert(entity);
            continue;
        }
        let Some(float) = floats
            .0
            .iter()
            .find(|float| name.as_str().starts_with(float.node.as_str()))
        else {
            continue;
        };
        carried.insert(entity);
        commands.entity(entity).insert(bevy_water2::Floats {
            draught: float.draught,
            size: Vec2::from(float.size),
            lean: float.lean,
            lag: float.lag,
            keel: float.keel,
        });
        if float.stirs > 0.0 {
            commands.entity(entity).insert(bevy_water2::Stirs {
                strength: float.stirs,
                size: float.size[0].min(float.size[1]),
            });
        }
    }
}

/// What a sheet that fills has besides: it runs over the ground from the
/// scene's springs.
fn water_fills(sheet: &bevy_render_packs::WaterSheet) -> Option<bevy_water2::Fills> {
    sheet.fills.then_some(bevy_water2::Fills {
        cell: sheet.cell,
        from: sheet.filled_to,
    })
}

/// A spring as its pack describes it, shut until its turn comes.
fn scene_spring(spring: &bevy_render_packs::Spring) -> impl Bundle {
    (
        bevy_water2::Spring {
            rate: 0.0,
            radius: spring.radius,
        },
        SceneSpring(spring.clone()),
        SpringClock::default(),
        Transform::from_translation(Vec3::from(spring.position)),
        SceneRoot,
    )
}

/// A spring of the shown scene (`[[spring]]` in the pack's manifest), with
/// when it runs.
#[derive(Component)]
pub struct SceneSpring(bevy_render_packs::Spring);

/// The scene's clock for its springs: seconds since the scene opened.
#[derive(Component, Default)]
pub struct SpringClock(f32);

/// Opens and shuts the scene's springs by their turns.
pub fn turn_springs(
    time: Res<Time>,
    mut springs: Query<(&SceneSpring, &mut SpringClock, &mut bevy_water2::Spring)>,
) {
    for (scene_spring, mut clock, mut spring) in &mut springs {
        clock.0 += time.delta_secs();
        let rate = if scene_spring.0.runs(clock.0) {
            scene_spring.0.rate
        } else {
            0.0
        };
        if spring.rate != rate {
            spring.rate = rate;
        }
    }
}

/// Brings rising water up to its height.
pub fn rise_water(
    time: Res<Time>,
    mut waters: Query<(Entity, &Rising, &mut Transform)>,
    mut commands: Commands,
) {
    for (water, rising, mut transform) in &mut waters {
        let height = (transform.translation.y + rising.speed * time.delta_secs()).min(rising.to);
        transform.translation.y = if rising.speed > 0.0 {
            height
        } else {
            rising.to
        };
        if transform.translation.y >= rising.to {
            commands.entity(water).remove::<Rising>();
        }
    }
}

/// The plants sway in the weather's wind.
pub fn blow_with_the_weather(
    weather: Res<bevy_render_weather::Weather>,
    mut wind: ResMut<bevy_render_targets::landscape::Wind>,
) {
    let now = weather.wind();
    if wind.velocity.distance(now) > 0.01 {
        wind.velocity = now;
    }
}

/// It rains on the water as hard as the weather says.
pub fn rain_on_water(
    weather: Res<bevy_render_weather::Weather>,
    mut waters: Query<&mut bevy_water2::Water>,
) {
    let rain = weather.conditions().rain;
    for mut water in &mut waters {
        if (water.rain - rain).abs() > 0.01 {
            water.rain = rain;
        }
    }
}

/// Puts a layer's files into the world when it is switched on, and takes
/// them out when it is switched off. A layer that is off is not there at all
/// (ten thousand hidden lights still cost the frame what they cost to walk),
/// and its files stay in memory, so switching it on again is putting its
/// entities back, not loading it.
pub fn apply_layers(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut files: ResMut<LayerFiles>,
    waters: Option<Res<LayerWaters>>,
    sequences: Option<Res<LayerSequences>>,
    scatters: Option<Res<LayerScatters>>,
    roots: Query<(Entity, &SceneLayer)>,
) {
    let layers = LAYERS.read().unwrap().clone();
    for (index, layer) in layers.iter().enumerate() {
        let there = roots.iter().any(|(_, of)| of.0 == index);
        if layer.on && !there {
            for file in files.0.iter_mut().filter(|file| file.layer == index) {
                let scene = file
                    .scene
                    .get_or_insert_with(|| crate::load_scene_behind(&asset_server, &file.path))
                    .clone();
                let mut root = commands.spawn((
                    WorldAssetRoot(scene),
                    file.transform,
                    SceneRoot,
                    SceneLayer(index),
                ));
                if file.lamps {
                    root.insert(SceneLamps);
                }
                if file.indoors {
                    root.insert(SceneIndoors);
                }
                if file.animated {
                    root.insert(SceneAnimated(file.path.clone()));
                }
                if let Some(range) = file.light_range {
                    root.insert(SceneLightRange(range));
                }
            }
            for (_, spring) in waters
                .iter()
                .flat_map(|waters| &waters.springs)
                .filter(|(of, _)| *of == index)
            {
                commands.spawn((scene_spring(spring), SceneLayer(index)));
            }
            for (_, sheet) in waters
                .iter()
                .flat_map(|waters| &waters.sheets)
                .filter(|(of, _)| *of == index)
            {
                let water = commands.spawn((water_sheet(sheet), SceneLayer(index))).id();
                if let Some(fills) = water_fills(sheet) {
                    commands.entity(water).insert(fills);
                }
            }
            for sequence in sequences
                .iter()
                .flat_map(|sequences| &sequences.0)
                .filter(|sequence| sequence.layer == Some(index))
            {
                commands.spawn((sequence.clone(), SceneRoot, SceneLayer(index)));
            }
            for (_, scatter) in scatters
                .iter()
                .flat_map(|scatters| &scatters.0)
                .filter(|(of, _)| *of == index)
            {
                commands.spawn((
                    bevy_render_scatter::Scatter {
                        table: asset_server.load(&scatter.table),
                        prototypes: Some(
                            asset_server
                                .load_builder()
                                .with_settings(crate::gpu_only_textures)
                                .load(&scatter.prototypes),
                        ),
                    },
                    SceneRoot,
                    SceneLayer(index),
                ));
            }
        } else if !layer.on && there {
            for (root, of) in &roots {
                if of.0 == index {
                    commands.entity(root).despawn();
                }
            }
        }
    }
}

/// How many files of switched-on layers are still loading.
static LAYERS_LOADING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many files of switched-on layers are still on their way in. A layer
/// loaded with the scene is in before the scene is ready; one that is loaded
/// when first switched on (`preload = false`) can take as long as a scene
/// does, and what waits for the picture (`demo.settle`) waits for this.
pub fn layers_loading() -> usize {
    LAYERS_LOADING.load(Ordering::Relaxed)
}

/// Which layers those are, a bit for each place in the scene's list.
static LAYERS_LOADING_MASK: AtomicU64 = AtomicU64::new(0);

/// Whether the layer at `index` is switched on and still loading: its
/// button says so, so that a press does not look as if it did nothing.
pub fn layer_loading(index: usize) -> bool {
    index < 64 && LAYERS_LOADING_MASK.load(Ordering::Relaxed) & (1 << index) != 0
}

/// Keeps [`layers_loading`] current.
pub fn follow_layer_loads(
    asset_server: Res<AssetServer>,
    files: Option<Res<LayerFiles>>,
    unplaced: Query<
        (),
        (
            With<bevy_render_scatter::Scatter>,
            Without<bevy_render_scatter::Placed>,
        ),
    >,
    unread: Query<Option<&SceneLayer>, (With<SceneSequence>, Without<Mesh3d>)>,
) {
    let (loading, mask) = files.map_or((0, 0), |files| {
        let layers = LAYERS.read().unwrap();
        files
            .0
            .iter()
            .filter(|file| layers.get(file.layer).is_some_and(|layer| layer.on))
            .filter(|file| {
                file.scene
                    .as_ref()
                    .is_some_and(|scene| !asset_server.is_loaded_with_dependencies(scene))
            })
            .fold((0, 0u64), |(count, mask), file| {
                (
                    count + 1,
                    mask | 1u64.checked_shl(file.layer as u32).unwrap_or(0),
                )
            })
    });
    // A scatter whose copies are not in the world yet is part of the scene
    // that is still on its way in, and so is a geometry cache whose file is
    // still being read: its layer's button says "loading" meanwhile.
    let mut mask = mask;
    for layer in unread.iter().flatten() {
        mask |= 1u64.checked_shl(layer.0 as u32).unwrap_or(0);
    }
    LAYERS_LOADING.store(
        loading + unplaced.iter().count() + unread.iter().count(),
        Ordering::Relaxed,
    );
    LAYERS_LOADING_MASK.store(mask, Ordering::Relaxed);
}

/// A scene file whose lamps are found by their material names and lit with
/// the day (`add_pending_scene_lights`, `stage_lamps`).
#[derive(Component)]
pub struct SceneLamps;

/// On the root of a scene file whose contents are under a roof (`indoors`
/// in the pack's manifest): the weather does not wet them.
#[derive(Component)]
pub struct SceneIndoors;

/// Tells the weather which materials are indoors, once a file is in the
/// world.
pub fn keep_indoors_dry(
    scene_ready: On<bevy::world_serialization::WorldInstanceReady>,
    indoors: Query<(), With<SceneIndoors>>,
    children: Query<&Children>,
    materials: Query<&MeshMaterial3d<StandardMaterial>>,
    mut wet: ResMut<bevy_render_weather::WetSurfaces>,
) {
    if !indoors.contains(scene_ready.entity) {
        return;
    }
    for entity in children.iter_descendants(scene_ready.entity) {
        if let Ok(material) = materials.get(entity) {
            wet.keep_dry(material.id());
        }
    }
}

/// The asset collections a scene's geometry is built from, bundled so the swap
/// system stays under Bevy's system-parameter count.
#[derive(SystemParam)]
pub struct SceneAssets<'w> {
    pub mediums: ResMut<'w, Assets<ScatteringMedium>>,
}

/// What a scene contributes to the shared demo pipeline: where the camera
/// stands, how far it sees, where the sun is, and the exposure. Everything
/// else (the camera's render features, TAA, transmission, bloom, the sun's
/// shadow cascades, the sky light) is the demo's one shared setup.
#[derive(Clone)]
pub struct SceneDefinition {
    pub camera: Transform,
    /// The sky as a picture (`[sky]`), in place of the atmosphere.
    pub sky: Option<SkyPicture>,
    /// The camera's vertical field of view, in degrees.
    pub fov_degrees: f32,
    /// The camera's far plane, in metres: a room needs two hundred, a street
    /// one kilometre.
    pub far: f32,
    /// Degrees; 0 has the sun over +Z (`settings::sun_transform`).
    pub sun_azimuth_deg: f32,
    /// Degrees above the horizon.
    pub sun_elevation_deg: f32,
    /// Where the day/night change takes the sun (`[sun.night]`).
    pub night: bevy_render_packs::NightSun,
    /// Inside: no sky, sun, clouds or day and night (`[view] interior`).
    pub interior: bool,
    /// How far auto exposure may move, in stops (`[view] exposure_range`).
    pub exposure_range: Option<[f32; 2]>,
    /// How strongly the sky lights the scene, against the demo's own (`[view] sky_light`).
    pub sky_light: f32,
    pub exposure_ev100: f32,
}

/// A pack's `[sky]`, loaded: the picture that is seen and the one that lights the scene.
#[derive(Clone)]
pub struct SkyPicture {
    pub image: Handle<Image>,
    pub light: Handle<Image>,
    /// cd/m² of the picture's 1.
    pub brightness: f32,
    pub yaw_deg: f32,
    /// The engine's clouds over it.
    pub clouds: bool,
}

/// A `[sky]` cubemap, for the render world only (the generated light reads its size from
/// what stays in the main world), and waited for before the scene counts as ready.
fn load_sky_cubemap(build: &mut SceneBuild, path: String) -> Handle<Image> {
    let handle: Handle<Image> = build
        .asset_server
        .load_builder()
        .with_settings(|settings: &mut bevy::image::ImageLoaderSettings| {
            settings.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
        })
        .load(path.clone());
    build.readiness.track_asset(path, handle.clone().untyped());
    handle
}

/// What [`spawn_scene`] builds a scene with.
pub struct SceneBuild<'a, 'w, 's> {
    pub commands: &'a mut Commands<'w, 's>,
    pub asset_server: &'a AssetServer,
    pub readiness: &'a mut RenderReadiness,
    pub cli: &'a crate::cli::Cli,
}

/// What the shown scene's cameras do to the picture: the manifest's
/// `[effects]` when the scene opens, and whatever the dev API has set since.
/// The main view has it as its [`CameraEffects`].
#[derive(Resource, Default, Clone, PartialEq)]
pub struct SceneEffects(pub CameraEffects);

/// The effects the shown scene's manifest gives its cameras: what a menu row
/// goes back to, and what "on" means for an effect the scene has a say on.
#[derive(Resource, Default, Clone, PartialEq)]
pub struct SceneEffectsAuthored(pub CameraEffects);

/// The main view's effects are the scene's.
pub fn follow_scene_effects(
    mut commands: Commands,
    effects: Res<SceneEffects>,
    cameras: Query<(Entity, Option<&CameraEffects>), crate::MainView>,
) {
    for (camera, has) in &cameras {
        if has != Some(&effects.0) {
            commands.entity(camera).insert(effects.0.clone());
        }
    }
}

/// What the pack's manifest says of the scene beyond its files: its lamps,
/// its decals, what its materials have that a scene file cannot say, and its
/// cameras' effects. `bevy_render_targets::dress` makes them; this says
/// which, and that they go with the scene.
fn dress(build: &mut SceneBuild, pack: &Pack) {
    use bevy_render_targets::dress;

    let manifest = &pack.manifest;
    for what in manifest
        .lights
        .iter()
        .filter_map(|light| light.layer.as_ref())
        .chain(
            manifest
                .decals
                .iter()
                .filter_map(|decal| decal.layer.as_ref()),
        )
    {
        // Not built: a lamp or a decal that comes and goes with a layer.
        warn!(
            "{}: a [[light]] or [[decal]] of the layer `{what}` is always shown",
            manifest.id
        );
    }
    for light in &manifest.lights {
        let lamp = dress::spawn_light(build.commands, light);
        build.commands.entity(lamp).insert(SceneRoot);
    }
    for fog in &manifest.fogs {
        let volume = dress::spawn_fog(build.commands, fog);
        build.commands.entity(volume).insert(SceneRoot);
    }
    for fire in &manifest.fires {
        if let Some(layer) = &fire.layer {
            warn!("{}: the [[fire]] of the layer `{layer}` is always shown", manifest.id);
        }
        let burning = dress::spawn_fire(build.commands, fire);
        build.commands.entity(burning).insert(SceneRoot);
    }
    let effects = dress::scene_effects(manifest);
    build
        .commands
        .insert_resource(SceneEffectsAuthored(effects.clone()));
    build.commands.insert_resource(SceneEffects(effects));
    let pack = pack.clone();
    build.commands.queue(move |world: &mut World| {
        let assets = world.resource::<AssetServer>().clone();
        world
            .resource_mut::<dress::MaterialExtras>()
            .set(&pack.manifest.materials, &assets, |file| pack.asset(file));
        world.resource_scope(|world, mut materials: Mut<Assets<dress::DecalMaterial>>| {
            let mut commands = world.commands();
            for decal in &pack.manifest.decals {
                // For the GPU alone, as the scene's own textures: with every
                // level and the scene's largest size (bevy_textures::loading).
                let image: Handle<Image> = assets
                    .load_builder()
                    .with_settings(|settings: &mut bevy::image::ImageLoaderSettings| {
                        settings.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
                    })
                    .load(pack.asset(&decal.image));
                let entity = dress::spawn_decal(&mut commands, &mut materials, decal, image);
                commands.entity(entity).insert(SceneRoot);
            }
        });
        // Effects as their authors made them (bevy_render_vfx).
        let mut commands = world.commands();
        for effect in &pack.manifest.effects_authored {
            if let Some(layer) = &effect.layer {
                warn!("{}: the [[effect]] of the layer `{layer}` is always shown", pack.manifest.id);
            }
            let entity = dress::spawn_effect(&mut commands, &assets, effect, |file| pack.asset(file));
            commands.entity(entity).insert(SceneRoot);
        }
        world.flush();
    });
}

/// Spawn the given scene's geometry and return its [`SceneDefinition`]; the
/// caller feeds that to the shared pipeline for the camera, sun and sky light.
/// The one path for every scene, at start and on a change.
pub fn spawn_scene(build: &mut SceneBuild, scene: SceneId) -> SceneDefinition {
    let Some(pack) = scene.pack() else {
        error!("no pack to show: nothing is in assets/packs or packs");
        return SceneDefinition {
            camera: Transform::from_xyz(0.0, 1.7, 5.0),
            sky: None,
            fov_degrees: 60.0,
            far: 1000.0,
            sun_azimuth_deg: 0.0,
            sun_elevation_deg: 35.0,
            night: default(),
            interior: false,
            exposure_range: None,
            sky_light: 1.0,
            exposure_ev100: 13.5,
        };
    };
    *LAYERS.write().unwrap() = pack
        .manifest
        .layers
        .iter()
        .map(|layer| LayerState {
            id: leak(&layer.id),
            name: leak(&layer.name),
            on: layer.on,
            full_only: layer.full_only,
            missing: missing_file(&pack, &layer.id).is_some(),
            missing_file: missing_file(&pack, &layer.id)
                .map(|file| leak(&pack.dir.join(file).display().to_string().replace('\\', "/"))),
        })
        .collect();
    // The pack's geometry caches, each with the place of its layer in the
    // scene's list (or none: it is part of the scene). One whose file is not
    // there is left out.
    let mut sequences = Vec::new();
    for sequence in &pack.manifest.sequences {
        if !pack.has_file(&sequence.path) {
            warn!(
                "{}: {} is not installed; what plays it is left out",
                pack.manifest.name, sequence.path
            );
            continue;
        }
        let layer = sequence.layer.as_ref().and_then(|id| {
            pack.manifest
                .layers
                .iter()
                .position(|layer| layer.id == *id)
        });
        let entry = SceneSequence {
            layer,
            path: pack.asset(&sequence.path),
            speed: sequence.speed,
            repeat: sequence.repeat,
            hold: sequence.hold,
        };
        if layer.is_none() {
            build.commands.spawn((entry.clone(), SceneRoot));
        }
        sequences.push(entry);
    }
    build.commands.insert_resource(LayerSequences(sequences));
    // The pack's scatter: its tables of copies, each placed by the scatter
    // crate as plain entities once its files are in. A layer's scatter waits
    // for its layer.
    let mut layer_scatters = Vec::new();
    for scatter in &pack.manifest.scatters {
        let entry = SceneScatter {
            table: pack.asset(&scatter.table),
            prototypes: pack.asset(&scatter.prototypes),
        };
        match scatter.layer.as_ref().and_then(|id| {
            pack.manifest
                .layers
                .iter()
                .position(|layer| layer.id == *id)
        }) {
            Some(index) => layer_scatters.push((index, entry)),
            None => {
                build.commands.spawn((
                    bevy_render_scatter::Scatter {
                        table: build.asset_server.load(&entry.table),
                        prototypes: Some(
                            build
                                .asset_server
                                .load_builder()
                                .with_settings(crate::gpu_only_textures)
                                .load(&entry.prototypes),
                        ),
                    },
                    SceneRoot,
                ));
            }
        }
    }
    build
        .commands
        .insert_resource(LayerScatters(layer_scatters));
    // The pack's water: what is in no layer is part of the scene, the rest
    // waits for its layer.
    let mut layer_waters = Vec::new();
    for sheet in &pack.manifest.water {
        match sheet.layer.as_ref().and_then(|id| {
            pack.manifest
                .layers
                .iter()
                .position(|layer| layer.id == *id)
        }) {
            Some(index) => layer_waters.push((index, sheet.clone())),
            None => {
                let water = build.commands.spawn(water_sheet(sheet)).id();
                if let Some(fills) = water_fills(sheet) {
                    build.commands.entity(water).insert(fills);
                }
                if let Some(over) = sheet.above_ground {
                    build
                        .commands
                        .entity(water)
                        .insert(bevy_render_targets::landscape::AboveGround(over));
                }
            }
        }
    }
    let mut layer_springs = Vec::new();
    for spring in &pack.manifest.springs {
        match spring.layer.as_ref().and_then(|id| {
            pack.manifest
                .layers
                .iter()
                .position(|layer| layer.id == *id)
        }) {
            Some(index) => layer_springs.push((index, spring.clone())),
            None => {
                build.commands.spawn(scene_spring(spring));
            }
        }
    }
    build.commands.insert_resource(LayerWaters {
        sheets: layer_waters,
        springs: layer_springs,
    });
    build
        .commands
        .insert_resource(SceneFloats(pack.manifest.floats.clone()));
    // Ground the engine makes, and what grows on it.
    if let Some(ground) =
        bevy_render_targets::landscape::spawn_landscape(build.commands, build.asset_server, &pack)
    {
        build.commands.entity(ground).insert(SceneRoot);
    }
    dress(build, &pack);
    build.commands.insert_resource(ReplacedNodes(
        pack.manifest
            .water
            .iter()
            .flat_map(|sheet| sheet.replaces.iter().cloned())
            .collect(),
    ));
    let mut layer_files = Vec::new();
    for file in &pack.manifest.files {
        let layer = file
            .layer
            .as_deref()
            .and_then(|id| pack.manifest.layers.iter().position(|layer| layer.id == id));
        // A layer's file goes into the world when its layer is switched on
        // (`apply_layers`); here it is only loaded, where its layer says so.
        // A file that may be missing, and is: left out, and its layer says
        // it is not installed.
        if file.optional && !pack.has_file(&file.path) {
            warn!(
                "{}: {} is not installed; its layer is left out",
                pack.manifest.name, file.path
            );
            continue;
        }
        if let Some(index) = layer {
            let path = pack.asset(&file.path);
            let scene = pack.manifest.layers[index]
                .preload
                .then(|| crate::load_scene_behind(build.asset_server, &path));
            layer_files.push(LayerFile {
                layer: index,
                path,
                transform: file.transform(),
                lamps: file.lamps,
                indoors: file.indoors,
                animated: file.animated,
                light_range: file.light_range,
                scene,
            });
            continue;
        }
        let mut root = build.commands.spawn((
            WorldAssetRoot(crate::load_scene(
                build.asset_server,
                build.readiness,
                pack.asset(&file.path),
            )),
            file.transform(),
            SceneRoot,
        ));
        if file.lamps {
            root.insert(SceneLamps);
        }
        if file.indoors {
            root.insert(SceneIndoors);
        }
        if file.animated {
            root.insert(SceneAnimated(pack.asset(&file.path)));
        }
        if let Some(range) = file.light_range {
            root.insert(SceneLightRange(range));
        }
    }
    build.commands.insert_resource(LayerFiles(layer_files));
    let view = pack.manifest.view;
    let sky = pack.manifest.sky.as_ref().map(|sky| {
        let image = load_sky_cubemap(build, pack.asset(&sky.hdri));
        let light = match &sky.light {
            Some(light) => load_sky_cubemap(build, pack.asset(light)),
            None => image.clone(),
        };
        SkyPicture {
            image,
            light,
            brightness: sky.brightness,
            yaw_deg: sky.yaw_deg,
            clouds: sky.clouds,
        }
    });
    SceneDefinition {
        camera: opening_view(scene, build.cli),
        sky,
        fov_degrees: view.fov_degrees,
        far: view.far,
        // `BRT_SUN_AZIMUTH` and `BRT_SUN_ELEVATION` place it by hand.
        sun_azimuth_deg: build
            .cli
            .sun_azimuth()
            .unwrap_or(pack.manifest.sun.azimuth_deg),
        sun_elevation_deg: build
            .cli
            .sun_elevation()
            .unwrap_or(pack.manifest.sun.elevation_deg),
        night: pack.manifest.sun.night,
        interior: view.interior,
        exposure_range: view.exposure_range,
        sky_light: view.sky_light,
        exposure_ev100: view.exposure_ev100,
    }
}

/// The static camera a scene opens on: its first, or the one `BRT_CAMERA`
/// names (the last where it names one past the end).
pub fn opening_camera(scene: SceneId, cli: &crate::cli::Cli) -> usize {
    cli.camera()
        .unwrap_or(0)
        .min(scene.cameras().len().saturating_sub(1))
}

/// Where the view is put when a scene opens: on its [`opening_camera`], or
/// exactly where `BRT_CAMERA_POS` and `BRT_CAMERA_LOOK_AT` say.
fn opening_view(scene: SceneId, cli: &crate::cli::Cli) -> Transform {
    cli.camera_place().unwrap_or_else(|| {
        scene
            .cameras()
            .get(opening_camera(scene, cli))
            .map_or(Transform::IDENTITY, |camera| camera.transform)
    })
}

/// The resources a scene change sets besides the scene itself.
#[derive(SystemParam)]
pub struct SceneSwapState<'w> {
    request: ResMut<'w, SceneChangeRequest>,
    selected: ResMut<'w, SelectedScene>,
    scene_ready: ResMut<'w, crate::bench::SceneReady>,
    screen: ResMut<'w, crate::loading::LoadingScreen>,
    lighting: ResMut<'w, LightingState>,
    shown_camera: ResMut<'w, ShownCamera>,
    mode: ResMut<'w, crate::CameraMode>,
    street_probe: Option<ResMut<'w, crate::street_probe::Capture>>,
    lamp_materials: ResMut<'w, crate::LampMaterials>,
    translucent: ResMut<'w, crate::TranslucentMaterials>,
    day_night: ResMut<'w, crate::DayNight>,
}

/// Clears the current scene and spawns the requested one through the shared
/// pipeline.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn scene_swap(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut assets: SceneAssets,
    mut readiness: ResMut<RenderReadiness>,
    cli: Res<crate::cli::Cli>,
    detail: Res<crate::SceneDetail>,
    adapter: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
    mut state: SceneSwapState,
    mut texture_fit: bevy_render_targets::gpu_memory::SceneTextureFit,
    overlays: Query<(), With<crate::loading::LoadingOverlay>>,
    scenes: Query<
        Entity,
        (
            Or<(
                With<SceneRoot>,
                With<WorldAssetRoot>,
                With<Camera3d>,
                With<DirectionalLight>,
                With<SpotLight>,
                With<Atmosphere>,
                With<crate::PracticalLight>,
            )>,
            // The street probe's own camera outlives the scenes, and so
            // does the weather's light.
            Without<crate::street_probe::CaptureCamera>,
            Without<bevy_render_weather::RainCover>,
        ),
    >,
) {
    let Some(scene) = state.request.0.take() else {
        return;
    };
    // A pack that is not here yet is downloaded first, and shown when it is in:
    // the scene that is up stays up meanwhile.
    if scene.state() != PackState::Ready {
        start_install(scene, true, None);
        return;
    }
    for entity in &scenes {
        commands.entity(entity).despawn();
    }
    // What the last scene's materials were to the lamps and the translucency
    // row; the new scene's are found as it is instanced.
    *state.lamp_materials = default();
    state.translucent.0.clear();

    // The readiness starts over before the scene's files are tracked.
    readiness.rearm();
    state.scene_ready.rearm();
    set_current(scene);
    state.selected.0 = scene;

    crate::fit_scene_textures(&mut texture_fit, scene);
    let definition = spawn_scene(
        &mut SceneBuild {
            commands: &mut commands,
            asset_server: &asset_server,
            readiness: &mut readiness,
            cli: &cli,
        },
        scene,
    );
    crate::spawn_demo_pipeline(
        &mut commands,
        &asset_server,
        &mut assets.mediums,
        &mut readiness,
        &cli,
        adapter.as_deref(),
        &detail,
        &definition,
    );

    // The menu's sun sliders and its camera row follow the new scene.
    state.lighting.azimuth_deg = definition.sun_azimuth_deg;
    state.lighting.elevation_deg = definition.sun_elevation_deg;
    // The scene's own daylight, with the clock off: N or the Scene menu's
    // Day cycle row start it again from this sun.
    state.day_night.enabled = false;
    state.day_night.swap = None;
    state.day_night.day_ev = definition.exposure_ev100;
    // The scene's arc passes through its sun: Time of day and N go along
    // it from there. The sliders follow (`settings::sync_sun_sliders`).
    state
        .day_night
        .adopt_scene_sun(definition.sun_azimuth_deg, definition.sun_elevation_deg);
    state.day_night.night = definition.night;
    commands.insert_resource(crate::Interior(definition.interior));
    commands.insert_resource(crate::OwnClouds::of(&definition));
    commands.insert_resource(crate::ExposureWindow(definition.exposure_range));
    state.shown_camera.0 = opening_camera(scene, &cli);
    // Every scene opens in Fly, from its opening camera: a person can always
    // go and look.
    *state.mode = crate::CameraMode::Fly;
    // A probe's cubemap is of the last scene; the new one's is taken anew.
    if let Some(capture) = state.street_probe.as_mut() {
        capture.restart();
    }

    // Show the loading screen until the new scene is placed and settled.
    if overlays.is_empty() {
        crate::loading::respawn_overlay(&mut commands);
    }
    *state.screen = crate::loading::LoadingScreen::Showing;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_orbit_goes_round_looking_out_or_swings_looking_in() {
        let round = Orbit {
            centre: Vec3::new(1.0, 2.0, 3.0),
            radius: 2.0,
            period: 8.0,
            tilt_deg: 0.0,
            inwards: false,
            swing_deg: 0.0,
        };
        // A quarter of the way round it is over +Z, looking on along +Z.
        let quarter = round.at(2.0);
        assert!(quarter.translation.distance(Vec3::new(1.0, 2.0, 5.0)) < 1e-4);
        assert!(quarter.forward().as_vec3().distance(Vec3::Z) < 1e-4);

        let swing = Orbit {
            inwards: true,
            swing_deg: 60.0,
            ..round
        };
        // It starts over +Z looking at the centre, and never leaves the arc:
        // thirty degrees to either side, so always in front.
        let start = swing.at(0.0);
        assert!(start.translation.distance(Vec3::new(1.0, 2.0, 5.0)) < 1e-4);
        assert!(start.forward().as_vec3().distance(Vec3::NEG_Z) < 1e-4);
        let mut widest: f32 = 0.0;
        for step in 0..=80 {
            let at = swing.at(step as f32 * 0.1);
            let from_centre = at.translation - swing.centre;
            assert!(from_centre.z >= 2.0 * 30f32.to_radians().cos() - 1e-4);
            assert!(at.forward().as_vec3().distance(-from_centre.normalize()) < 1e-4);
            widest = widest.max(from_centre.x.abs());
        }
        assert!((widest - 2.0 * 30f32.to_radians().sin()).abs() < 1e-3);
        // And is back where it began after its period.
        assert!(swing.at(8.0).translation.distance(start.translation) < 1e-4);
    }
}
