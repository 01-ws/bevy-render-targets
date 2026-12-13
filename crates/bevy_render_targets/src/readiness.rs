//! Render readiness: whether a scene would look right if it were shown now.
//!
//! A scene that has "loaded" is not ready to be looked at: its textures and
//! meshes are still being uploaded (Bevy spreads uploads over frames and
//! retries a material whose textures are not on the GPU yet), its shaders are
//! compiled in the background the first time a mesh is drawn with them (a
//! mesh whose pipeline is not compiled is not drawn at all: pop-in), and
//! whatever is built over several frames (an app's reflection probes) is not
//! built yet. [`RenderReadiness`] gathers those conditions in one resource of
//! the main world, so that a loading screen, a benchmark or a scripted capture
//! can wait for all of them and know what each one took.
//!
//! What [`RenderReadinessPlugin`] checks itself:
//!
//! - [`ASSETS`]: the root assets given to [`RenderReadiness::track_asset`]
//!   and everything they depend on are loaded
//!   ([`AssetServer::get_recursive_dependency_load_state`]). An asset that
//!   fails is reported ([`RenderReadiness::failures`]) and not waited for.
//! - [`UPLOADS`]: every texture, mesh and material that was extracted to the
//!   render world has its GPU version (`RenderAssets` / `ErasedRenderAssets`).
//!   An asset that `prepare_assets` deferred (the per-frame upload budget,
//!   `PrepareAssetError::RetryNextUpdate`) is pending until it is in.
//!   [`RenderReadinessAppExt`] adds other render asset types.
//! - [`PIPELINES`]: Bevy's `PipelineCache` has no pipeline queued or being
//!   compiled. A pipeline that failed to compile is counted, not waited for.
//! - `raytraced_scene` (with the `solari` feature, while a camera uses
//!   Solari): no mesh is still being converted for ray tracing.
//!
//! An app adds its own with [`RenderReadiness::require`] and sets them every
//! frame with [`RenderReadiness::set`] (before [`ReadinessSystems`], in `Last`).
//!
//! The scene is ready when every condition holds for
//! [`RenderReadinessPlugin::stable_frames`] frames in a row with no asset
//! uploaded for the first time and no pipeline added meanwhile (an asset that
//! changes and is prepared again, such as a material an app animates, does
//! not count: it replaces its old version in the same frame). Shadow maps
//! have no condition of their own: they are drawn every frame once their
//! pipelines exist, so "pipelines compiled, then a few frames" covers them.
//! If that has not happened after [`RenderReadinessPlugin::timeout`], the outcome is
//! [`ReadinessOutcome::TimedOut`] with what was still pending: nothing waits
//! forever. The outcome is final either way; it is logged in one line.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::RenderFeatures;
use bevy::asset::{RecursiveDependencyLoadState, UntypedAssetId};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::render::{
    erased_render_asset::{
        prepare_erased_assets, ErasedRenderAsset, ErasedRenderAssets,
        ExtractedAssets as ErasedExtractedAssets,
    },
    mesh::RenderMesh,
    render_asset::{prepare_assets, ExtractedAssets, RenderAsset, RenderAssets},
    render_resource::{CachedPipelineState, PipelineCache},
    texture::GpuImage,
    Render, RenderApp, RenderSystems,
};

mod alloc_report;

/// The root assets and their dependencies are loaded.
pub const ASSETS: &str = "assets";
/// Everything extracted to the render world has its GPU version.
pub const UPLOADS: &str = "uploads";
/// No pipeline is queued or being compiled.
pub const PIPELINES: &str = "pipelines";
/// No mesh is still being converted for Solari.
#[cfg(feature = "solari")]
pub const RAYTRACED_SCENE: &str = "raytraced_scene";

/// Adds [`RenderReadiness`] and the systems that keep it.
pub struct RenderReadinessPlugin {
    /// How long to wait for readiness before giving up with
    /// [`ReadinessOutcome::TimedOut`].
    pub timeout: Duration,
    /// Frames every condition must hold, with nothing uploaded and no
    /// pipeline added, before the scene counts as ready.
    pub stable_frames: u32,
}

impl Default for RenderReadinessPlugin {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            stable_frames: 10,
        }
    }
}

/// Where [`RenderReadiness`] is evaluated, in `Last`. Set conditions before it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReadinessSystems;

impl Plugin for RenderReadinessPlugin {
    fn build(&self, app: &mut App) {
        let mut readiness = RenderReadiness::new(self.timeout, self.stable_frames);
        app.add_systems(
            Last,
            (
                evaluate.in_set(ReadinessSystems),
                log_pipeline_count.after(ReadinessSystems),
            ),
        );
        if app.get_sub_app(RenderApp).is_some() {
            readiness.require(UPLOADS, "Textures and meshes on the GPU");
            readiness.require(PIPELINES, "Shaders compiled");
            let alloc_report = alloc_report::enabled();
            let shared = RenderSide(Arc::new(RenderStatus {
                alloc_report,
                ..default()
            }));
            app.insert_resource(shared.clone());
            let render_app = app.sub_app_mut(RenderApp);
            render_app
                .insert_resource(shared)
                .add_systems(Render, note_pipelines.in_set(RenderSystems::Cleanup));
            if alloc_report {
                render_app.add_systems(
                    Render,
                    alloc_report::report_allocations
                        .in_set(RenderSystems::Cleanup)
                        .after(note_pipelines),
                );
            }
        }
        app.insert_resource(readiness);
    }

    fn finish(&self, app: &mut App) {
        // The render asset plugins are all built by now.
        app.track_render_asset_uploads::<GpuImage>("textures")
            .track_render_asset_uploads::<RenderMesh>("meshes")
            .track_erased_render_asset_uploads::<MeshMaterial3d<StandardMaterial>>("materials");
        #[cfg(feature = "solari")]
        if app
            .world()
            .contains_resource::<crate::SolariSceneProgress>()
        {
            app.world_mut()
                .resource_mut::<RenderReadiness>()
                .require(RAYTRACED_SCENE, "Ray-traced scene built");
        }
    }
}

/// Tracks the uploads of more render asset types (the plugin tracks images,
/// meshes and `StandardMaterial`). Call it after [`RenderReadinessPlugin`]
/// and the type's render asset plugin are added; it does nothing without a
/// render world.
pub trait RenderReadinessAppExt {
    fn track_render_asset_uploads<A: RenderAsset>(&mut self, name: &'static str) -> &mut Self;
    fn track_erased_render_asset_uploads<A: ErasedRenderAsset>(
        &mut self,
        name: &'static str,
    ) -> &mut Self;
}

impl RenderReadinessAppExt for App {
    fn track_render_asset_uploads<A: RenderAsset>(&mut self, name: &'static str) -> &mut Self {
        let Some(slot) = upload_slot(self, name) else {
            return self;
        };
        self.sub_app_mut(RenderApp)
            .insert_resource(PendingUploads::<A>(UploadTracker::new(slot)))
            .add_systems(
                Render,
                (
                    note_extracted::<A>
                        .in_set(RenderSystems::PrepareAssets)
                        .before(prepare_assets::<A>),
                    note_prepared::<A>
                        .in_set(RenderSystems::PrepareAssets)
                        .after(prepare_assets::<A>),
                ),
            );
        self
    }

    fn track_erased_render_asset_uploads<A: ErasedRenderAsset>(
        &mut self,
        name: &'static str,
    ) -> &mut Self {
        let Some(slot) = upload_slot(self, name) else {
            return self;
        };
        self.sub_app_mut(RenderApp)
            .insert_resource(PendingErasedUploads::<A>(UploadTracker::new(slot)))
            .add_systems(
                Render,
                (
                    note_erased_extracted::<A>
                        .in_set(RenderSystems::PrepareAssets)
                        .before(prepare_erased_assets::<A>),
                    note_erased_prepared::<A>
                        .in_set(RenderSystems::PrepareAssets)
                        .after(prepare_erased_assets::<A>),
                ),
            );
        self
    }
}

/// A slot in the render world's report for one more asset type, if there is
/// a render world.
fn upload_slot(app: &App, name: &'static str) -> Option<usize> {
    let side = app.world().get_resource::<RenderSide>()?;
    let mut uploads = side
        .0
        .uploads
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    uploads.push(UploadSlot {
        name,
        pending: 0,
        uploaded: 0,
    });
    Some(uploads.len() - 1)
}

/// One condition of [`RenderReadiness`].
#[derive(Clone, Debug, PartialEq)]
pub struct ReadinessCondition {
    /// What it is called in code: [`ASSETS`], or an app's own key.
    pub key: &'static str,
    /// What it is called on screen.
    pub label: Cow<'static, str>,
    pub met: bool,
    /// How far it is, in a few words ("3 of 4 files", "18 compiling").
    pub detail: String,
    /// When it last became met, from the start.
    pub met_at: Option<Duration>,
}

/// How the wait ended.
#[derive(Clone, Debug, PartialEq)]
pub enum ReadinessOutcome {
    /// Every condition held for the stable frames; `at` is from the start.
    Ready { at: Duration },
    /// The timeout came first. `pending` names what was still missing.
    TimedOut { at: Duration, pending: String },
}

/// A root asset whose loading [`ASSETS`] waits for.
struct TrackedAsset {
    label: String,
    id: UntypedAssetId,
    /// Kept until the outcome, so the asset is not dropped while waited for.
    handle: Option<UntypedHandle>,
    state: TrackedState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrackedState {
    Loading,
    Loaded,
    Failed,
}

/// Whether the scene is ready to be shown: see the module documentation.
#[derive(Resource)]
pub struct RenderReadiness {
    conditions: Vec<ReadinessCondition>,
    tracked: Vec<TrackedAsset>,
    failures: Vec<String>,
    stable_wanted: u32,
    stable: u32,
    /// Something changed this frame that changes the picture.
    activity: bool,
    elapsed: Duration,
    timeout: Duration,
    outcome: Option<ReadinessOutcome>,
}

impl RenderReadiness {
    /// Waits for [`ASSETS`] only; [`RenderReadinessPlugin`] adds the render
    /// world's conditions.
    pub fn new(timeout: Duration, stable_frames: u32) -> Self {
        let mut readiness = Self {
            conditions: Vec::new(),
            tracked: Vec::new(),
            failures: Vec::new(),
            stable_wanted: stable_frames,
            stable: 0,
            activity: false,
            elapsed: Duration::ZERO,
            timeout,
            outcome: None,
        };
        readiness.require(ASSETS, "Scene files loaded");
        readiness
    }

    /// Ready from the start: for an app (or a test) with nothing to wait for.
    pub fn already_ready() -> Self {
        let mut readiness = Self::new(Duration::MAX, 0);
        readiness.conditions.clear();
        readiness.outcome = Some(ReadinessOutcome::Ready { at: Duration::ZERO });
        readiness
    }

    /// Adds a condition, unmet until [`set`](Self::set). Does nothing if
    /// `key` is already there.
    pub fn require(&mut self, key: &'static str, label: impl Into<Cow<'static, str>>) {
        if self.condition(key).is_none() {
            self.conditions.push(ReadinessCondition {
                key,
                label: label.into(),
                met: false,
                detail: String::new(),
                met_at: None,
            });
        }
    }

    /// Sets a condition, adding it (labelled with its key) if it was not
    /// required. Set it every frame: it can become unmet again.
    pub fn set(&mut self, key: &'static str, met: bool, detail: impl Into<String>) {
        if self.condition(key).is_none() {
            self.require(key, key);
        }
        let elapsed = self.elapsed;
        let condition = self
            .conditions
            .iter_mut()
            .find(|condition| condition.key == key)
            .expect("added above");
        if met && !condition.met {
            condition.met_at = Some(elapsed);
        } else if !met {
            condition.met_at = None;
        }
        condition.met = met;
        let detail = detail.into();
        if condition.detail != detail {
            condition.detail = detail;
        }
    }

    /// Something that changes the picture happened this frame (a pipeline
    /// was added, an asset uploaded): the stable frames start over.
    pub fn note_activity(&mut self) {
        self.activity = true;
    }

    /// Waits for `handle` and everything it depends on to load. For a glTF
    /// file, track the file itself (`Handle<Gltf>`): a `#Scene0` sub-asset
    /// does not list the textures its materials use.
    /// An asset tracked already is not added twice.
    pub fn track_asset(&mut self, label: impl Into<String>, handle: UntypedHandle) {
        if self.tracked.iter().any(|tracked| tracked.id == handle.id()) {
            return;
        }
        self.tracked.push(TrackedAsset {
            label: label.into(),
            id: handle.id(),
            handle: Some(handle),
            state: TrackedState::Loading,
        });
    }

    /// Updates [`ASSETS`] from each tracked asset's recursive load state.
    pub fn update_assets(
        &mut self,
        state_of: impl Fn(UntypedAssetId) -> Option<RecursiveDependencyLoadState>,
    ) {
        for tracked in &mut self.tracked {
            if tracked.state != TrackedState::Loading {
                continue;
            }
            match state_of(tracked.id) {
                Some(RecursiveDependencyLoadState::Loaded) => tracked.state = TrackedState::Loaded,
                Some(RecursiveDependencyLoadState::Failed(error)) => {
                    tracked.state = TrackedState::Failed;
                    let failure = format!("{}: {error}", tracked.label);
                    error!("render readiness: {failure}");
                    self.failures.push(failure);
                }
                _ => {}
            }
        }
        let total = self.tracked.len();
        let loaded = self.count(TrackedState::Loaded);
        let failed = self.count(TrackedState::Failed);
        let mut detail = if total == 0 {
            "nothing to load".to_string()
        } else {
            format!("{loaded} of {total} files")
        };
        if failed > 0 {
            detail.push_str(&format!(", {failed} failed"));
        }
        self.set(ASSETS, loaded + failed == total, detail);
    }

    fn count(&self, state: TrackedState) -> usize {
        self.tracked.iter().filter(|t| t.state == state).count()
    }

    /// Ends the frame: `delta` is the time it took. Returns the outcome when
    /// it is reached, once.
    pub fn advance(&mut self, delta: Duration) -> Option<&ReadinessOutcome> {
        if self.outcome.is_some() {
            return None;
        }
        self.elapsed += delta;
        let activity = std::mem::take(&mut self.activity);
        let all = self.conditions.iter().all(|condition| condition.met);
        self.stable = if all && !activity { self.stable + 1 } else { 0 };
        if all && self.stable >= self.stable_wanted {
            self.outcome = Some(ReadinessOutcome::Ready { at: self.elapsed });
        } else if self.elapsed >= self.timeout {
            let pending = if all {
                format!(
                    "the picture kept changing ({} of {} calm frames)",
                    self.stable, self.stable_wanted
                )
            } else {
                self.pending_text()
            };
            self.outcome = Some(ReadinessOutcome::TimedOut {
                at: self.elapsed,
                pending,
            });
        }
        if self.outcome.is_some() {
            // The tracked assets are kept by whatever uses them from now on.
            for tracked in &mut self.tracked {
                tracked.handle = None;
            }
        }
        self.outcome.as_ref()
    }

    pub fn ready(&self) -> bool {
        matches!(self.outcome, Some(ReadinessOutcome::Ready { .. }))
    }

    pub fn timed_out(&self) -> bool {
        matches!(self.outcome, Some(ReadinessOutcome::TimedOut { .. }))
    }

    /// Ready or timed out: there is nothing more to wait for.
    pub fn finished(&self) -> bool {
        self.outcome.is_some()
    }

    /// Re-arm the readiness for a scene change: the outcome clears and every
    /// condition returns to unmet, so the loading screen shows for the new
    /// scene. Tracked assets stay loaded; the scene condition is the gate.
    pub fn rearm(&mut self) {
        // The tracked list holds strong handles: kept, it would keep the last
        // scene's files in memory for as long as the application runs. The
        // new scene tracks its own after this call.
        self.tracked.clear();
        self.failures.clear();
        self.outcome = None;
        self.elapsed = Duration::ZERO;
        self.stable = 0;
        self.activity = false;
        for condition in &mut self.conditions {
            condition.met = false;
            condition.met_at = None;
            condition.detail.clear();
        }
    }

    pub fn outcome(&self) -> Option<&ReadinessOutcome> {
        self.outcome.as_ref()
    }

    pub fn conditions(&self) -> &[ReadinessCondition] {
        &self.conditions
    }

    pub fn condition(&self, key: &str) -> Option<&ReadinessCondition> {
        self.conditions
            .iter()
            .find(|condition| condition.key == key)
    }

    /// Assets that failed to load, with the error.
    pub fn failures(&self) -> &[String] {
        &self.failures
    }

    /// Time since the start of the wait.
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Frames every condition has held so far, and the frames wanted.
    pub fn stable_frames(&self) -> (u32, u32) {
        (self.stable, self.stable_wanted)
    }

    /// The conditions not met, with how far each is.
    pub fn pending_text(&self) -> String {
        let pending: Vec<String> = self
            .conditions
            .iter()
            .filter(|condition| !condition.met)
            .map(|condition| {
                if condition.detail.is_empty() {
                    condition.key.to_string()
                } else {
                    format!("{} ({})", condition.key, condition.detail)
                }
            })
            .collect();
        if pending.is_empty() {
            "nothing".into()
        } else {
            pending.join(", ")
        }
    }

    /// The handoff line: when each condition was met, in the order they were.
    pub fn summary(&self) -> String {
        let mut met: Vec<&ReadinessCondition> = self
            .conditions
            .iter()
            .filter(|condition| condition.met_at.is_some())
            .collect();
        met.sort_by_key(|condition| condition.met_at);
        let times: Vec<String> = met
            .iter()
            .map(|condition| {
                format!(
                    "{} {:.1} s",
                    condition.key,
                    condition.met_at.unwrap_or_default().as_secs_f32()
                )
            })
            .collect();
        let mut line = match &self.outcome {
            Some(ReadinessOutcome::Ready { at }) => format!(
                "render ready after {:.1} s ({}; then {} stable frames)",
                at.as_secs_f32(),
                times.join(", "),
                self.stable_wanted
            ),
            Some(ReadinessOutcome::TimedOut { at, pending }) => format!(
                "render not ready after {:.1} s, still pending: {pending} (met: {})",
                at.as_secs_f32(),
                if times.is_empty() {
                    "none".into()
                } else {
                    times.join(", ")
                }
            ),
            None => format!("render readiness: waiting for {}", self.pending_text()),
        };
        if !self.failures.is_empty() {
            line.push_str(&format!("; failed to load: {}", self.failures.join("; ")));
        }
        line
    }
}

/// What the render world reports to the main world, shared by both. In
/// the main world where there is a render world.
#[derive(Resource, Clone, Default)]
pub struct RenderSide(Arc<RenderStatus>);

/// The pipelines in Bevy's `PipelineCache` as of the render world's last
/// frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineCounts {
    /// Every pipeline asked for so far (the cache never drops one).
    pub total: usize,
    /// Queued or being compiled.
    pub waiting: usize,
    /// Failed, and not retried.
    pub failed: usize,
}

impl RenderSide {
    /// The pipeline cache's counts.
    pub fn pipelines(&self) -> PipelineCounts {
        let status = &self.0;
        PipelineCounts {
            total: status.pipelines_total.load(Ordering::Relaxed),
            waiting: status.pipelines_waiting.load(Ordering::Relaxed),
            failed: status.pipelines_failed.load(Ordering::Relaxed),
        }
    }
}

#[derive(Default)]
struct RenderStatus {
    /// Render frames reported so far.
    frames: AtomicU64,
    pipelines_total: AtomicUsize,
    pipelines_waiting: AtomicUsize,
    pipelines_failed: AtomicUsize,
    uploads: Mutex<Vec<UploadSlot>>,
    /// `BEVY_RENDER_TARGETS_ALLOC_REPORT` is set: see [`alloc_report`].
    alloc_report: bool,
    /// Allocator reports asked for by the main world so far, and the
    /// settings of the last one.
    alloc_requests: AtomicU64,
    alloc_settings: AtomicU64,
}

#[derive(Clone, Debug)]
struct UploadSlot {
    name: &'static str,
    /// Extracted and not on the GPU yet.
    pending: usize,
    /// Assets put on the GPU for the first time so far. A changed asset that
    /// is prepared again (a material whose emission the day cycle moves, a
    /// font atlas that gained glyphs) is not counted: it replaces its old
    /// version in the frame it is prepared, and nothing pops in.
    uploaded: u64,
}

/// The assets of one type that were extracted and are not on the GPU yet.
struct UploadTracker<I> {
    pending: HashSet<I>,
    /// Every asset that has had a GPU version, to tell first uploads apart.
    seen: HashSet<I>,
    slot: usize,
}

impl<I: Copy + Eq + std::hash::Hash> UploadTracker<I> {
    fn new(slot: usize) -> Self {
        Self {
            pending: HashSet::default(),
            seen: HashSet::default(),
            slot,
        }
    }

    /// Before `prepare_assets`: what was extracted or dropped this frame.
    fn extracted(&mut self, extracted: impl Iterator<Item = I>, removed: impl Iterator<Item = I>) {
        self.pending.extend(extracted);
        for id in removed {
            self.pending.remove(&id);
            self.seen.remove(&id);
        }
    }

    /// After `prepare_assets`: drops what has its GPU version now, and
    /// returns how many of those were first uploads.
    fn prepared(&mut self, on_gpu: impl Fn(I) -> bool) -> u64 {
        let mut first = 0;
        let seen = &mut self.seen;
        self.pending.retain(|id| {
            if !on_gpu(*id) {
                return true;
            }
            if seen.insert(*id) {
                first += 1;
            }
            false
        });
        first
    }

    fn report(&self, side: &RenderSide, first: u64) {
        let mut uploads = side
            .0
            .uploads
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = uploads.get_mut(self.slot) {
            slot.pending = self.pending.len();
            slot.uploaded += first;
        }
    }
}

#[derive(Resource)]
struct PendingUploads<A: RenderAsset>(UploadTracker<AssetId<A::SourceAsset>>);

#[derive(Resource)]
struct PendingErasedUploads<A: ErasedRenderAsset>(UploadTracker<AssetId<A::SourceAsset>>);

fn note_extracted<A: RenderAsset>(
    extracted: Option<Res<ExtractedAssets<A>>>,
    mut pending: ResMut<PendingUploads<A>>,
) {
    if let Some(extracted) = extracted {
        pending.0.extracted(
            extracted.extracted.iter().map(|(id, _)| *id),
            extracted.removed.iter().copied(),
        );
    }
}

fn note_prepared<A: RenderAsset>(
    assets: Option<Res<RenderAssets<A>>>,
    mut pending: ResMut<PendingUploads<A>>,
    side: Res<RenderSide>,
) {
    if let Some(assets) = assets {
        let first = pending.0.prepared(|id| assets.get(id).is_some());
        pending.0.report(&side, first);
    }
}

fn note_erased_extracted<A: ErasedRenderAsset>(
    extracted: Option<Res<ErasedExtractedAssets<A>>>,
    mut pending: ResMut<PendingErasedUploads<A>>,
) {
    if let Some(extracted) = extracted {
        pending.0.extracted(
            extracted.extracted.iter().map(|(id, _)| *id),
            extracted.removed.iter().copied(),
        );
    }
}

fn note_erased_prepared<A: ErasedRenderAsset>(
    assets: Option<Res<ErasedRenderAssets<A::ErasedAsset>>>,
    mut pending: ResMut<PendingErasedUploads<A>>,
    side: Res<RenderSide>,
) {
    if let Some(assets) = assets {
        let first = pending.0.prepared(|id| assets.get(id).is_some());
        pending.0.report(&side, first);
    }
}

/// After the pipeline queue has been processed this frame.
fn note_pipelines(cache: Res<PipelineCache>, side: Res<RenderSide>) {
    let waiting: HashSet<usize> = cache.waiting_pipelines().collect();
    let mut total = 0;
    let mut failed = 0;
    for (id, pipeline) in cache.pipelines().enumerate() {
        total += 1;
        // A failure Bevy retries (a shader not loaded yet) stays waiting.
        if matches!(pipeline.state, CachedPipelineState::Err(_)) && !waiting.contains(&id) {
            failed += 1;
        }
    }
    let status = &side.0;
    status.pipelines_total.store(total, Ordering::Relaxed);
    status
        .pipelines_waiting
        .store(waiting.len(), Ordering::Relaxed);
    status.pipelines_failed.store(failed, Ordering::Relaxed);
    status.frames.fetch_add(1, Ordering::Release);
}

/// Frames the pipeline count has to hold before [`log_pipeline_count`]
/// reports it.
const PIPELINES_SETTLE_FRAMES: u32 = 30;

/// What [`log_pipeline_count`] remembers between frames.
#[derive(Default)]
struct PipelineWatch {
    /// The count last reported; `None` until the scene is first ready.
    reported: Option<usize>,
    /// The count last frame, and how many frames it has held.
    last: usize,
    held: u32,
    /// A camera's [`RenderFeatures`] changed since the last report.
    changed: bool,
    features: HashMap<Entity, RenderFeatures>,
}

/// Logs (at debug level) how many pipelines Bevy's `PipelineCache` holds
/// once compiling has settled after a change of a camera's
/// [`RenderFeatures`], or after any growth, with the change since the last
/// report. The cache never drops a pipeline: each new combination of a view's
/// settings compiles another set, which stays in memory for the rest of the
/// run. Going back to a combination seen before compiles nothing, so a count
/// that keeps rising over toggles between the same settings is a leak.
fn log_pipeline_count(
    readiness: Res<RenderReadiness>,
    side: Option<Res<RenderSide>>,
    cameras: Query<(Entity, &RenderFeatures), Changed<RenderFeatures>>,
    mut watch: Local<PipelineWatch>,
) {
    let Some(side) = side else {
        return;
    };
    for (entity, features) in &cameras {
        if watch.features.get(&entity) != Some(features) {
            watch.features.insert(entity, features.clone());
            watch.changed = true;
            // Settings seen before compile nothing: wait the frames anyway,
            // for the views' textures to be replaced.
            watch.held = 0;
        }
    }
    if !readiness.finished() {
        return;
    }
    let status = &side.0;
    let total = status.pipelines_total.load(Ordering::Relaxed);
    let waiting = status.pipelines_waiting.load(Ordering::Relaxed);
    if let Some(report) = watch.observe(total, waiting) {
        debug!("{report}");
        if status.alloc_report {
            alloc_report::request(status, alloc_report::settings_key(watch.features.iter()));
        }
    }
}

impl PipelineWatch {
    /// One frame's count, once the scene is ready: what to report, if
    /// anything.
    fn observe(&mut self, total: usize, waiting: usize) -> Option<String> {
        if total == self.last && waiting == 0 {
            self.held = self.held.saturating_add(1);
        } else {
            self.last = total;
            self.held = 0;
        }
        let Some(reported) = self.reported else {
            self.reported = Some(total);
            self.changed = false;
            return Some(format!("pipelines: {total} once the scene was ready"));
        };
        if self.held < PIPELINES_SETTLE_FRAMES || !(self.changed || total != reported) {
            return None;
        }
        let cause = if self.changed {
            "after a settings change"
        } else {
            "with no settings change"
        };
        self.reported = Some(total);
        self.changed = false;
        Some(format!(
            "pipelines: {total} ({:+} {cause})",
            total as i64 - reported as i64
        ))
    }
}

/// What the main world saw of the render world last frame.
#[derive(Default)]
struct Seen {
    pipelines: usize,
    uploaded: u64,
}

#[allow(clippy::too_many_arguments)]
fn evaluate(
    mut readiness: ResMut<RenderReadiness>,
    server: Res<AssetServer>,
    time: Res<Time<Real>>,
    side: Option<Res<RenderSide>>,
    #[cfg(feature = "solari")] solari: Option<Res<crate::SolariSceneProgress>>,
    mut seen: Local<Seen>,
) {
    if readiness.finished() {
        return;
    }
    readiness.update_assets(|id| server.get_recursive_dependency_load_state(id));
    if let Some(side) = side {
        let status = &side.0;
        if status.frames.load(Ordering::Acquire) == 0 {
            readiness.set(UPLOADS, false, "waiting for the renderer");
            readiness.set(PIPELINES, false, "waiting for the renderer");
        } else {
            let uploads = status
                .uploads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let pending: usize = uploads.iter().map(|slot| slot.pending).sum();
            let uploaded: u64 = uploads.iter().map(|slot| slot.uploaded).sum();
            let detail = if pending == 0 {
                format!("{uploaded} uploaded")
            } else {
                let waiting: Vec<String> = uploads
                    .iter()
                    .filter(|slot| slot.pending > 0)
                    .map(|slot| format!("{} {}", slot.pending, slot.name))
                    .collect();
                format!("{uploaded} uploaded, waiting for {}", waiting.join(", "))
            };
            readiness.set(UPLOADS, pending == 0, detail);

            let total = status.pipelines_total.load(Ordering::Relaxed);
            let waiting = status.pipelines_waiting.load(Ordering::Relaxed);
            let failed = status.pipelines_failed.load(Ordering::Relaxed);
            let mut detail = format!("{} ready", total - waiting - failed);
            if waiting > 0 {
                detail.push_str(&format!(", {waiting} compiling"));
            }
            if failed > 0 {
                detail.push_str(&format!(", {failed} failed"));
            }
            readiness.set(PIPELINES, waiting == 0, detail);

            if total != seen.pipelines || uploaded != seen.uploaded {
                readiness.note_activity();
            }
            *seen = Seen {
                pipelines: total,
                uploaded,
            };
        }
    }
    #[cfg(feature = "solari")]
    if let Some(solari) = solari {
        let detail = if solari.pending == 0 {
            String::new()
        } else {
            format!("{} meshes to convert", solari.pending)
        };
        readiness.set(RAYTRACED_SCENE, solari.pending == 0, detail);
    }
    if let Some(outcome) = readiness.advance(time.delta()) {
        let ready = matches!(outcome, ReadinessOutcome::Ready { .. });
        let line = readiness.summary();
        if ready {
            info!("{line}");
        } else {
            warn!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(100);

    fn readiness() -> RenderReadiness {
        let mut readiness = RenderReadiness::new(Duration::from_secs(10), 3);
        readiness.require("scene", "Scene placed");
        readiness
    }

    /// Advances `frames` frames, setting `scene` and everything else met.
    fn run(readiness: &mut RenderReadiness, frames: u32, scene: bool) -> bool {
        for _ in 0..frames {
            readiness.update_assets(|_| Some(RecursiveDependencyLoadState::Loaded));
            readiness.set("scene", scene, "");
            readiness.advance(FRAME);
        }
        readiness.ready()
    }

    #[test]
    fn ready_once_every_condition_holds_for_the_stable_frames() {
        let mut readiness = readiness();
        assert!(
            !run(&mut readiness, 5, false),
            "ready with the scene missing"
        );
        assert!(
            !run(&mut readiness, 2, true),
            "ready before the stable frames"
        );
        assert!(
            run(&mut readiness, 1, true),
            "not ready after the stable frames"
        );
        assert_eq!(
            readiness.outcome(),
            Some(&ReadinessOutcome::Ready { at: FRAME * 8 })
        );
    }

    #[test]
    fn a_condition_that_goes_unmet_starts_the_stable_frames_over() {
        let mut readiness = readiness();
        run(&mut readiness, 2, true);
        run(&mut readiness, 1, false);
        assert!(!run(&mut readiness, 2, true));
        assert!(run(&mut readiness, 1, true));
    }

    #[test]
    fn activity_starts_the_stable_frames_over() {
        let mut readiness = readiness();
        run(&mut readiness, 2, true);
        readiness.note_activity();
        assert!(
            !run(&mut readiness, 1, true),
            "ready in a frame with activity"
        );
        assert!(!run(&mut readiness, 2, true));
        assert!(run(&mut readiness, 1, true));
    }

    #[test]
    fn the_timeout_names_what_is_pending_and_is_final() {
        let mut readiness = readiness();
        run(&mut readiness, 99, false);
        assert!(!readiness.finished());
        run(&mut readiness, 1, false);
        let Some(ReadinessOutcome::TimedOut { pending, .. }) = readiness.outcome() else {
            panic!("no timeout: {:?}", readiness.outcome());
        };
        assert_eq!(pending, "scene");
        assert!(!run(&mut readiness, 10, true), "ready after timing out");
        assert!(readiness.timed_out() && readiness.finished());
    }

    #[test]
    fn a_failed_asset_is_reported_and_not_waited_for() {
        let mut readiness = readiness();
        let handle: Handle<Image> = Handle::default();
        readiness.track_asset("texture", handle.untyped());
        readiness.update_assets(|_| Some(RecursiveDependencyLoadState::Loading));
        assert!(!readiness.condition(ASSETS).unwrap().met);
        let error = Arc::new(bevy::asset::AssetLoadError::AssetMetaReadError);
        readiness.update_assets(|_| Some(RecursiveDependencyLoadState::Failed(error.clone())));
        let assets = readiness.condition(ASSETS).unwrap();
        assert!(assets.met);
        assert_eq!(assets.detail, "0 of 1 files, 1 failed");
        assert_eq!(readiness.failures().len(), 1);
        assert!(readiness.failures()[0].starts_with("texture: "));
    }

    #[test]
    fn the_summary_lists_conditions_in_the_order_they_were_met() {
        let mut readiness = readiness();
        readiness.require("reflections", "Reflections");
        for frame in 0..10 {
            readiness.update_assets(|_| Some(RecursiveDependencyLoadState::Loaded));
            readiness.set("reflections", frame >= 5, "");
            readiness.set("scene", frame >= 2, "");
            readiness.advance(FRAME);
        }
        assert!(readiness.ready());
        assert_eq!(
            readiness.summary(),
            "render ready after 0.8 s (assets 0.0 s, scene 0.2 s, reflections 0.5 s; then 3 stable frames)"
        );
    }

    #[test]
    fn the_pipeline_count_is_reported_once_it_settles_after_a_change() {
        let mut watch = PipelineWatch::default();
        let settle = |watch: &mut PipelineWatch, total, waiting| {
            (0..=PIPELINES_SETTLE_FRAMES)
                .filter_map(|_| watch.observe(total, waiting))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            watch.observe(100, 0).as_deref(),
            Some("pipelines: 100 once the scene was ready")
        );
        // Nothing changed: nothing to say.
        assert!(settle(&mut watch, 100, 0).is_empty());
        // A settings change, compiling: nothing until it settles.
        watch.changed = true;
        assert!(settle(&mut watch, 120, 3).is_empty());
        assert_eq!(
            settle(&mut watch, 130, 0),
            ["pipelines: 130 (+30 after a settings change)"]
        );
        // Back to settings seen before: reported, with nothing added.
        watch.changed = true;
        assert_eq!(
            settle(&mut watch, 130, 0),
            ["pipelines: 130 (+0 after a settings change)"]
        );
        // Growth with no change of `RenderFeatures` is reported too.
        assert_eq!(
            settle(&mut watch, 131, 0),
            ["pipelines: 131 (+1 with no settings change)"]
        );
    }

    #[test]
    fn nothing_tracked_is_nothing_to_load() {
        let mut readiness = RenderReadiness::new(Duration::from_secs(1), 0);
        readiness.update_assets(|_| None);
        assert!(readiness.condition(ASSETS).unwrap().met);
        readiness.advance(FRAME);
        assert!(readiness.ready());
    }

    #[test]
    fn uploads_are_pending_until_on_the_gpu_and_only_first_ones_count() {
        let mut tracker = UploadTracker::<u32>::new(0);
        tracker.extracted([1, 2, 3].into_iter(), std::iter::empty());
        // 3 is deferred to a later frame.
        assert_eq!(tracker.prepared(|id| id != 3), 2);
        assert_eq!(tracker.pending.len(), 1);
        assert_eq!(tracker.prepared(|_| true), 1);
        assert!(tracker.pending.is_empty());
        // 1 changed and is prepared again: pending, but not a first upload.
        tracker.extracted([1].into_iter(), std::iter::empty());
        assert_eq!(tracker.prepared(|id| id != 1), 0);
        assert_eq!(tracker.pending.len(), 1);
        assert_eq!(tracker.prepared(|_| true), 0);
        // 2 dropped and loaded again is a new upload.
        tracker.extracted(std::iter::empty(), [2].into_iter());
        tracker.extracted([2].into_iter(), std::iter::empty());
        assert_eq!(tracker.prepared(|_| true), 1);
    }

    #[test]
    fn already_ready_is_ready() {
        assert!(RenderReadiness::already_ready().ready());
    }
}
