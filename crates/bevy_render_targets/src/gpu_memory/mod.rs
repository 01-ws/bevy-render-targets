//! GPU memory: what the device has free, and a gate that refuses a heavy
//! feature that would not fit.
//!
//! A settings change must never crash the application or the player's GPU.
//! Switching on Solari, a Solari denoiser, an upscaler, frame generation or a
//! quality that renders more pixels allocates hundreds of MB to GBs at once;
//! where that is more than is free, wgpu reports `OutOfMemory` (Bevy quits),
//! a vendor SDK fails to create its context, or the driver hangs the GPU.
//!
//! 1. The render world reads the device's local memory twice a second
//!    ([`query`]) and publishes it to the main world as
//!    [`GpuMemoryBudget`]. A backend that does not say (GL, WebGPU) publishes
//!    nothing, and the gate does nothing there.
//! 2. Each heavy feature has an estimated cost at the camera's output size
//!    ([`costs`], one table).
//! 3. Every frame, [`GpuMemoryGate`] prices what each camera asks for and
//!    every choice a menu could make, against what is free less a margin
//!    (`max(256 MiB, 10% of the budget)`), crediting what a change replaces.
//!    What does not fit is locked like a [`RenderTargetPolicy`] lock, with
//!    its reason ("needs about 1.6 GB of GPU memory; 0.4 GB free"): a menu
//!    does not offer it, a camera that asks for it runs without it, and the
//!    reasons resources say why. A refused quality holds the camera at the
//!    quality it runs at. When memory frees up, the lock goes.
//! 4. On a discrete GPU with less than
//!    [`GpuMemoryGateSettings::solari_min_local_memory`] (5 GiB), Solari is
//!    not offered at all: its working set and the scene do not fit beside
//!    each other there (docs/gpu-memory.md).
//!
//! `BEVY_RENDER_TARGETS_MEMORY_GATE=off` switches the gate and the Solari
//! rule off, to reproduce a failure.
//!
//! `BEVY_RENDER_TARGETS_GPU_MEMORY=4G` (or `4096`, in MiB) holds the device
//! to that much memory, whatever it has: its size and its budget are read as
//! no more than that, so the gate, Solari's rule and a texture limit chosen
//! from the memory ([`texture_limit_for`]) act as they would on such a GPU.
//! For checking, on any machine, that a scene fits a 4 GB or 8 GB GPU.
//!
//! [`GpuMemoryUse`] says what the memory goes to: images, meshes, the rest
//! ([`usage`]).

pub mod costs;
pub mod gate;
pub mod query;
pub mod usage;

pub use usage::GpuMemoryUse;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use bevy::platform::collections::HashMap;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::renderer::{RenderAdapter, RenderAdapterInfo, RenderDevice};
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderSystems};

use crate::{
    LightingReasons, RenderFeatures, RenderTarget, RenderTargetPolicy, RendererCapabilities,
    SolariDenoiser, SolariDenoiserReasons, UpscalerQuality, UpscalerReasons, UpscalerTechnique,
};
use costs::{Setup, MIB};
use gate::{Change, PriceRefusal, Room, Runnable};

/// How often the render world reads the budget.
const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// A change of the budget or the use smaller than this is not logged.
const LOG_STEP: u64 = 64 * MIB;

/// Holds the device to this much memory: `4G`, `8GB`, `512M` or a number of
/// MiB.
pub const GPU_MEMORY_ENV: &str = "BEVY_RENDER_TARGETS_GPU_MEMORY";

/// The memory [`GPU_MEMORY_ENV`] holds the device to, in bytes; read once.
pub fn held_memory() -> Option<u64> {
    static HELD: OnceLock<Option<u64>> = OnceLock::new();
    *HELD.get_or_init(|| {
        let value = std::env::var(GPU_MEMORY_ENV).ok()?;
        let held = parse_memory(&value);
        match held {
            Some(bytes) => warn!(
                "{GPU_MEMORY_ENV}={value}: the GPU is held to {} of memory",
                gate::gigabytes(bytes, false)
            ),
            None => warn!("{GPU_MEMORY_ENV}={value}: not a size (4G, 8GB, 512M or MiB); ignored"),
        }
        held
    })
}

fn parse_memory(value: &str) -> Option<u64> {
    let value = value.trim().to_ascii_lowercase();
    let value = value.strip_suffix('b').unwrap_or(&value);
    let (number, unit) = match value.char_indices().last()? {
        (at, 'g') => (&value[..at], 1u64 << 30),
        (at, 'm') => (&value[..at], 1u64 << 20),
        _ => (value, 1u64 << 20),
    };
    let number: f64 = number.trim().parse().ok()?;
    (number > 0.0).then(|| (number * unit as f64) as u64)
}

/// Sets the largest side of a scene's texture: the side
/// [`TEXTURE_LIMIT_ENV`] names, or [`texture_limit_for`] the GPU's memory
/// (none where its memory is not known).
#[cfg(feature = "packs")]
fn set_texture_limit(app: &mut App, memory: Option<GpuLocalMemory>) {
    let Some(limit) = app.world().get_resource::<bevy_textures::TextureLimit>() else {
        return;
    };
    let (side, from) = match std::env::var(TEXTURE_LIMIT_ENV) {
        Ok(value) => match parse_texture_limit(&value) {
            Some(side) => (side, TEXTURE_LIMIT_ENV),
            None => {
                warn!("{TEXTURE_LIMIT_ENV}={value}: not a side (2048) or `off`; ignored");
                (memory.and_then(texture_limit_for), "the GPU's memory")
            }
        },
        Err(_) => (memory.and_then(texture_limit_for), "the GPU's memory"),
    };
    limit.set(side);
    match side {
        Some(side) => info!("Scene textures: at most {side}x{side} (from {from})"),
        None => info!("Scene textures: as authored (from {from})"),
    }
}

/// Without the `packs` feature there are no scene textures to limit.
#[cfg(not(feature = "packs"))]
fn set_texture_limit(_app: &mut App, _memory: Option<GpuLocalMemory>) {}

/// The largest side of a scene's texture, whatever the GPU's memory: a
/// number of texels, or `off` for none.
pub const TEXTURE_LIMIT_ENV: &str = "BEVY_RENDER_TARGETS_TEXTURE_LIMIT";

/// `Some(None)`: no limit.
#[cfg_attr(not(feature = "packs"), allow(dead_code))]
fn parse_texture_limit(value: &str) -> Option<Option<u32>> {
    match value.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "full" | "0" => Some(None),
        other => other.parse::<u32>().ok().filter(|side| *side >= 1).map(Some),
    }
}

/// The largest side a scene's texture is given on a GPU with `memory`;
/// `None` for no limit. A scene's textures are most of its memory
/// (docs/gpu-memory.md), and the full size of a texture only shows within a
/// few metres of it, so a smaller GPU is given smaller textures:
///
/// | memory     | largest side |
/// |------------|--------------|
/// | 16 GB on   | as authored  |
/// | 8–16 GB    | 2048         |
/// | 4–8 GB     | 1024         |
/// | under 4 GB | 512          |
///
/// The memory is the GPU's own, or what a GPU that shares the system's is
/// given of it: Metal's recommended working set on Apple silicon, the
/// shared system memory DirectX gives an integrated GPU (half the RAM), the
/// device-local heap Vulkan reports. Each already leaves the system its share.
pub fn texture_limit_for(memory: GpuLocalMemory) -> Option<u32> {
    let own = memory.total;
    // A little under each size: a "16 GB" card reports a few hundred MB less.
    let gb = |n: u64| (n << 30) - (n << 30) / 16;
    if own >= gb(16) {
        None
    } else if own >= gb(8) {
        Some(2048)
    } else if own >= gb(4) {
        Some(1024)
    } else {
        Some(512)
    }
}

/// The device's local memory as the driver last reported it, in bytes. In
/// the main world, where the backend reports it (Vulkan with
/// `VK_EXT_memory_budget`, DirectX 12, Metal); absent elsewhere.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuMemoryBudget {
    /// What this process has allocated.
    pub used: u64,
    /// What the driver lets this process use (the total less what the
    /// system and other processes hold).
    pub budget: u64,
    /// `budget - used`.
    pub available: u64,
    /// The query the figures come from.
    pub source: &'static str,
}

impl GpuMemoryBudget {
    fn new(reading: query::Reading, source: &'static str) -> Self {
        Self {
            used: reading.used,
            budget: reading.budget,
            available: reading.budget.saturating_sub(reading.used),
            source,
        }
    }
}

/// The size of the device's local memory, read once when the renderer is up;
/// absent where the backend does not say.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuLocalMemory {
    pub total: u64,
    /// Shared with the system (Apple silicon, an integrated GPU).
    pub unified: bool,
}

/// How the gate decides. Insert it before [`crate::RenderExtrasPlugin`] is
/// built to change it.
#[derive(Resource, Clone, Debug)]
pub struct GpuMemoryGateSettings {
    /// The gate and the Solari rule run. `BEVY_RENDER_TARGETS_MEMORY_GATE=off`
    /// turns this off.
    pub enabled: bool,
    /// The margin kept free is the larger of this and
    /// [`Self::margin_fraction`] of the budget.
    pub margin_min: u64,
    pub margin_fraction: f32,
    /// A discrete GPU with less local memory than this is not offered Solari.
    pub solari_min_local_memory: u64,
    /// How long what was just switched on is counted as spoken for, besides
    /// what the driver reports: its allocations (Solari's scene, an SDK's
    /// context) take a few frames to a few seconds to show.
    pub settle: Duration,
    /// Extra room a refused change needs before it is offered again.
    pub hysteresis: u64,
}

impl GpuMemoryGateSettings {
    /// `off`, `0` or `false` turns the gate off.
    pub const ENV: &'static str = "BEVY_RENDER_TARGETS_MEMORY_GATE";

    /// The margin kept free under `budget`.
    pub fn margin(&self, budget: u64) -> u64 {
        gate::margin(budget, self.margin_min, self.margin_fraction)
    }
}

impl Default for GpuMemoryGateSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            margin_min: 256 * MIB,
            margin_fraction: 0.1,
            solari_min_local_memory: 5 << 30,
            settle: Duration::from_secs(8),
            hysteresis: 64 * MIB,
        }
    }
}

/// A change the gate refuses, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub change: Change,
    /// "needs about 1.6 GB of GPU memory; 0.4 GB free".
    pub reason: String,
    /// A camera asks for it (otherwise a menu is not offered it).
    pub requested: bool,
}

/// What the gate refuses now. Read by the capability systems (a refused
/// target is unavailable with its reason) and by settings menus (a refused
/// quality is not offered).
#[derive(Resource, Debug, Default)]
pub struct GpuMemoryGate {
    refusals: Vec<Refusal>,
    held: HashMap<Entity, UpscalerQuality>,
    /// What each camera ran at the last decision, and at which output size.
    running: HashMap<Entity, (Setup, u64)>,
    /// Bytes switched on recently, and until when (seconds of real time)
    /// they count besides the driver's figures.
    reservations: Vec<(f64, u64)>,
    margin: u64,
    /// What the last decision had free (less what was just switched on),
    /// its hysteresis, and what could run apart from memory: for
    /// [`Self::price`].
    free: u64,
    hysteresis: u64,
    could_run: Option<Runnable>,
}

impl GpuMemoryGate {
    /// Everything refused, in the order it was decided.
    pub fn refusals(&self) -> &[Refusal] {
        &self.refusals
    }

    /// Why `target` is refused; `None` when it fits (or nothing is known).
    pub fn reason(&self, target: impl Into<RenderTarget>) -> Option<&str> {
        let change = Change::Target(target.into());
        self.refusals
            .iter()
            .find(|refusal| refusal.change == change)
            .map(|refusal| refusal.reason.as_str())
    }

    /// Why `quality` is not offered: it renders more pixels than fit.
    pub fn quality_reason(&self, quality: UpscalerQuality) -> Option<&str> {
        let change = Change::Quality(quality);
        self.refusals
            .iter()
            .find(|refusal| refusal.change == change)
            .map(|refusal| refusal.reason.as_str())
    }

    /// The quality `camera` is held at, when the one it asks for does not fit.
    pub fn held_quality(&self, camera: Entity) -> Option<UpscalerQuality> {
        self.held.get(&camera).copied()
    }

    /// The margin the last decision kept free.
    pub fn margin(&self) -> u64 {
        self.margin
    }

    /// Bytes switched on recently and counted as spoken for.
    pub fn reserved(&self) -> u64 {
        self.reservations.iter().map(|(_, bytes)| bytes).sum()
    }

    /// Prices switching `camera` to `to` in one go, every part at once, as
    /// a settings menu's Apply does: the walk the gate makes the frame after,
    /// against the memory free at the last decision. `output_pixels` is the
    /// output the camera will have (a window going fullscreen), `None` for
    /// the one it has.
    ///
    /// `Ok` is the bytes the set takes; `Ok(0)` too where the gate knows
    /// nothing to price against (no budget on this backend, the gate off, a
    /// camera it has not seen yet). `Err` names the first part that does not
    /// fit, and why.
    pub fn price(
        &self,
        camera: Entity,
        to: &RenderFeatures,
        output_pixels: Option<u64>,
    ) -> Result<u64, PriceRefusal> {
        let (Some(runnable), Some(&(running, output))) =
            (self.could_run, self.running.get(&camera))
        else {
            return Ok(0);
        };
        let was_refused =
            |change: Change| self.refusals.iter().any(|refusal| refusal.change == change);
        gate::price(
            to,
            running,
            output,
            &runnable,
            output_pixels.unwrap_or(output),
            Room {
                free: self.free,
                margin: self.margin,
                hysteresis: self.hysteresis,
            },
            &was_refused,
        )
    }

    /// Takes the refused targets out of `capabilities` and gives them their
    /// reason, where nothing else stands in their way already (a GPU that
    /// cannot run it keeps its own reason).
    pub(crate) fn apply(
        &self,
        capabilities: &mut RendererCapabilities,
        reasons: &mut UpscalerReasons,
        solari: &mut Option<String>,
    ) {
        for refusal in &self.refusals {
            let Change::Target(target) = refusal.change else {
                continue;
            };
            let reason = || Some(refusal.reason.clone());
            match target {
                RenderTarget::Upscaler(technique) => {
                    if !capabilities.supports_upscaler(technique) {
                        continue;
                    }
                    let (available, slot) = match technique {
                        UpscalerTechnique::Off => continue,
                        UpscalerTechnique::Fsr31 => {
                            capabilities.frame_generation_fsr = false;
                            (&mut capabilities.upscaler_fsr31, &mut reasons.fsr31)
                        }
                        UpscalerTechnique::Fsr4 => {
                            (&mut capabilities.upscaler_fsr4, &mut reasons.fsr4)
                        }
                        UpscalerTechnique::Dlss => {
                            capabilities.frame_generation_dlss = false;
                            (&mut capabilities.upscaler_dlss, &mut reasons.dlss)
                        }
                        UpscalerTechnique::Xess => {
                            (&mut capabilities.upscaler_xess, &mut reasons.xess)
                        }
                        UpscalerTechnique::Fsr1 => {
                            (&mut capabilities.upscaler_fsr1, &mut reasons.fsr1)
                        }
                        UpscalerTechnique::MetalFx => {
                            (&mut capabilities.upscaler_metalfx, &mut reasons.metalfx)
                        }
                    };
                    *available = false;
                    *slot = reason();
                }
                RenderTarget::Lighting(crate::LightingTechnique::Solari) => {
                    if capabilities.lighting_solari && solari.is_none() {
                        capabilities.lighting_solari = false;
                        *solari = reason();
                    }
                }
                RenderTarget::FrameGeneration => {
                    capabilities.frame_generation_fsr = false;
                    capabilities.frame_generation_dlss = false;
                }
                // Denoisers: `sync_denoiser_reasons` (denoiser.rs).
                RenderTarget::Denoiser(_) | RenderTarget::Ao(_) | RenderTarget::Lighting(_) => {}
            }
        }
    }

    /// Gives a refused denoiser its reason, where it could run otherwise.
    pub(crate) fn apply_denoisers(&self, reasons: &mut SolariDenoiserReasons) {
        for denoiser in [
            SolariDenoiser::DlssRayReconstruction,
            SolariDenoiser::MetalFxDenoiser,
            SolariDenoiser::Svgf,
        ] {
            let Some(reason) = self.reason(denoiser) else {
                continue;
            };
            let slot = match denoiser {
                SolariDenoiser::DlssRayReconstruction => &mut reasons.dlss_ray_reconstruction,
                SolariDenoiser::MetalFxDenoiser => &mut reasons.metalfx_denoiser,
                _ => &mut reasons.svgf,
            };
            if slot.is_none() {
                *slot = Some(reason.to_string());
            }
        }
    }
}

/// What could run apart from the gate: the capabilities and the denoisers
/// before its locks, kept by the capability systems for the next decision.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub(crate) struct BeforeGate {
    pub capabilities: Option<RendererCapabilities>,
    pub denoisers: Option<[bool; 3]>,
}

impl BeforeGate {
    pub(crate) fn set_denoisers(&mut self, reasons: &SolariDenoiserReasons) {
        let next = Some([
            reasons.supports(SolariDenoiser::DlssRayReconstruction),
            reasons.supports(SolariDenoiser::MetalFxDenoiser),
            reasons.supports(SolariDenoiser::Svgf),
        ]);
        if self.denoisers != next {
            self.denoisers = next;
        }
    }
}

/// The render world's last reading, for the main world.
#[derive(Resource, Clone, Default)]
struct Shared(Arc<Mutex<Polled>>);

#[derive(Default)]
struct Polled {
    /// The render world has asked at least once.
    asked: bool,
    reading: Option<(query::Reading, &'static str)>,
    usage: Option<GpuMemoryUse>,
}

pub(crate) fn build(app: &mut App) {
    let mut settings = app
        .world()
        .get_resource::<GpuMemoryGateSettings>()
        .cloned()
        .unwrap_or_default();
    if let Ok(value) = std::env::var(GpuMemoryGateSettings::ENV) {
        if matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no"
        ) {
            settings.enabled = false;
            warn!(
                "{}={value}: the GPU memory gate is off; a feature that does not fit is not refused",
                GpuMemoryGateSettings::ENV
            );
        }
    }
    app.insert_resource(settings)
        .init_resource::<GpuMemoryGate>()
        .init_resource::<BeforeGate>()
        .add_systems(PreUpdate, publish)
        .add_systems(Update, decide.before(crate::sync_capabilities));
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        let shared = Shared::default();
        render_app
            .insert_resource(shared.clone())
            .insert_resource(mesh_allocator_settings())
            .add_systems(Render, poll.in_set(RenderSystems::Cleanup));
        app.insert_resource(shared);
    }
}

/// The largest buffer Bevy's mesh allocator holds meshes in (a slab).
///
/// A slab grows as meshes go into it and never shrinks; it is let go only
/// when nothing is left in it. Bevy's default lets one grow to 512 MiB. A mesh
/// that outlives the scenes (the sky's, the clouds', the menu's) then sits in
/// a slab the biggest scene grew, and holds all of it after that scene is
/// left: on Dragon Graveyard then Megastructure, 566 MiB of slabs for 9 MiB
/// of Megastructure's meshes, on Vulkan and Metal alike. With slabs of at most
/// 32 MiB, a scene's meshes fill slabs of their own that are let go with the
/// scene, and what such a mesh can hold is one slab. A mesh larger than that
/// gets a buffer of its own, let go with it. Drawing is batched per slab, so
/// a scene of a gigabyte of meshes is some 30 batches instead of a few.
pub const MESH_SLAB_LARGEST: u64 = 32 << 20;

fn mesh_allocator_settings() -> bevy::render::mesh::allocator::MeshAllocatorSettings {
    let mut settings = bevy::render::mesh::allocator::MeshAllocatorSettings::default();
    settings.slab_allocator_settings.max_slab_size = MESH_SLAB_LARGEST;
    settings.slab_allocator_settings.large_threshold = MESH_SLAB_LARGEST;
    settings
}

/// Reads the device's local memory once, and on a small discrete GPU takes
/// Solari out of what the device can do. Runs in the plugin's `finish`,
/// before what the device can do is decided for good.
pub(crate) fn finish(app: &mut App) {
    let Some(render_app) = app.get_sub_app(RenderApp) else {
        return;
    };
    let world = render_app.world();
    let (Some(device), Some(adapter), Some(info)) = (
        world.get_resource::<RenderDevice>(),
        world.get_resource::<RenderAdapter>(),
        world.get_resource::<RenderAdapterInfo>(),
    ) else {
        return;
    };
    let adapter: &wgpu::Adapter = adapter;
    let integrated = info.device_type == wgpu::DeviceType::IntegratedGpu;
    let Some(mut local) = query::local_memory(device.wgpu_device(), adapter, integrated) else {
        info!("GPU memory: the size of the device's memory is not reported on this backend");
        set_texture_limit(app, None);
        return;
    };
    if let Some(held) = held_memory() {
        local.total = local.total.min(held);
    }
    let discrete = info.device_type == wgpu::DeviceType::DiscreteGpu;
    info!(
        "GPU memory: {} of {} memory",
        gate::gigabytes(local.total, false),
        if local.unified { "shared" } else { "local" }
    );
    let local = GpuLocalMemory {
        total: local.total,
        unified: local.unified,
    };
    app.insert_resource(local);
    set_texture_limit(app, Some(local));

    let settings = app.world().resource::<GpuMemoryGateSettings>().clone();
    if let Some(reason) = solari_too_small(&settings, local.total, discrete) {
        let mut capabilities = *app.world().resource::<RendererCapabilities>();
        if capabilities.lighting_solari {
            capabilities.lighting_solari = false;
            app.insert_resource(capabilities);
            info!("GPU memory: Solari is not offered: {reason}");
            app.world_mut().resource_mut::<LightingReasons>().solari = Some(reason);
        }
    }
}

/// Why Solari is not offered on a discrete GPU with `total` bytes of local
/// memory; `None` where it may be (the budget gate still decides).
///
/// Solari needs its working set (about 1 GB at 1920x1200, 1.8 GB at 4K), its
/// scene's acceleration structures (a few hundred MB) and the rasterised
/// scene beside it (a large street scene: about 2.4 GB on the RTX 3050 Ti), and the
/// driver keeps some of the memory for itself: about 4 GB at the least. A
/// 4 GB GPU cannot hold it; a 6 GB one can, at moderate sizes. The line is
/// between the two.
pub fn solari_too_small(
    settings: &GpuMemoryGateSettings,
    total: u64,
    discrete: bool,
) -> Option<String> {
    (settings.enabled && discrete && total < settings.solari_min_local_memory).then(|| {
        format!(
            "needs a GPU with at least {} of memory; this one has {}",
            gate::gigabytes(settings.solari_min_local_memory, false),
            gate::gigabytes(total, false),
        )
    })
}

/// Render world: reads the budget, and adds up the images and meshes, every
/// [`POLL_INTERVAL`].
fn poll(
    device: Res<RenderDevice>,
    adapter: Res<RenderAdapter>,
    shared: Res<Shared>,
    images: Option<Res<RenderAssets<GpuImage>>>,
    meshes: Option<Res<RenderAssets<RenderMesh>>>,
    allocator: Option<Res<bevy::render::mesh::allocator::MeshAllocator>>,
    mut last: Local<Option<Instant>>,
) {
    let now = Instant::now();
    if last.is_some_and(|last| now.duration_since(last) < POLL_INTERVAL) {
        return;
    }
    *last = Some(now);
    let adapter: &wgpu::Adapter = &adapter;
    let mut reading = query::budget(device.wgpu_device(), adapter);
    if let (Some((reading, _)), Some(held)) = (reading.as_mut(), held_memory()) {
        reading.budget = reading.budget.min(held);
    }
    let usage = match (images, meshes) {
        (Some(images), Some(meshes)) => Some(GpuMemoryUse::of(&images, &meshes, allocator.as_deref())),
        _ => None,
    };
    let mut polled = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
    polled.asked = true;
    polled.reading = reading;
    polled.usage = usage;
}

/// Main world: publishes the render world's reading as [`GpuMemoryBudget`].
fn publish(
    mut commands: Commands,
    shared: Option<Res<Shared>>,
    budget: Option<ResMut<GpuMemoryBudget>>,
    mut told: Local<bool>,
) {
    let Some(shared) = shared else {
        return;
    };
    let (asked, reading, usage) = {
        let polled = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        (polled.asked, polled.reading, polled.usage)
    };
    if !asked {
        return;
    }
    if let Some(usage) = usage {
        commands.insert_resource(usage);
    }
    let Some((reading, source)) = reading else {
        if !*told {
            *told = true;
            info!("GPU memory: this backend does not report a budget; the memory gate is off");
        }
        if budget.is_some() {
            commands.remove_resource::<GpuMemoryBudget>();
        }
        return;
    };
    let next = GpuMemoryBudget::new(reading, source);
    let gb = |bytes: u64| gate::gigabytes(bytes, false);
    match budget {
        None => {
            info!(
                "GPU memory ({source}): {} used of a {} budget, {} available",
                gb(next.used),
                gb(next.budget),
                gb(next.available)
            );
            commands.insert_resource(next);
        }
        Some(mut budget) => {
            let moved = |a: u64, b: u64| a.abs_diff(b) > LOG_STEP;
            if moved(budget.used, next.used) || moved(budget.budget, next.budget) {
                debug!(
                    "GPU memory: {} MiB used of {} MiB, {} MiB available",
                    next.used / MIB,
                    next.budget / MIB,
                    next.available / MIB
                );
                *budget = next;
            } else {
                // Kept up to date, logged only in steps.
                budget.bypass_change_detection().clone_from(&next);
            }
        }
    }
}

/// Main world: decides what fits, every frame (see [`gate`]).
#[allow(clippy::too_many_arguments)]
fn decide(
    settings: Res<GpuMemoryGateSettings>,
    budget: Option<Res<GpuMemoryBudget>>,
    time: Res<Time<Real>>,
    capabilities: Res<RendererCapabilities>,
    denoisers: Option<Res<SolariDenoiserReasons>>,
    before: Res<BeforeGate>,
    cameras: Query<(Entity, &RenderFeatures, &Camera)>,
    mut state: ResMut<GpuMemoryGate>,
) {
    let (Some(budget), true) = (budget, settings.enabled) else {
        if !state.refusals.is_empty() || !state.held.is_empty() {
            for refusal in &state.refusals {
                info!(
                    "GPU memory: {} no longer refused: the memory gate is off",
                    refusal.change.label()
                );
            }
            *state = GpuMemoryGate::default();
        }
        return;
    };
    let now = time.elapsed_secs_f64();
    state.reservations.retain(|(until, _)| *until > now);
    let margin = settings.margin(budget.budget);

    let denoiser_support = |reasons: Option<&SolariDenoiserReasons>| {
        let supports = |denoiser| reasons.is_some_and(|reasons| reasons.supports(denoiser));
        [
            supports(SolariDenoiser::DlssRayReconstruction),
            supports(SolariDenoiser::MetalFxDenoiser),
            supports(SolariDenoiser::Svgf),
        ]
    };
    let runnable = |capabilities: RendererCapabilities, [rr, metalfx, svgf]: [bool; 3]| Runnable {
        capabilities,
        dlss_ray_reconstruction: rr,
        metalfx_denoiser: metalfx,
        svgf,
    };
    let now_support = denoiser_support(denoisers.as_deref());
    let runs = runnable(*capabilities, now_support);
    let could_run = runnable(
        before.capabilities.unwrap_or(*capabilities),
        before.denoisers.unwrap_or(now_support),
    );

    let previous: Vec<Change> = state
        .refusals
        .iter()
        .map(|refusal| refusal.change)
        .collect();
    // What each camera runs; what was switched on since the last decision
    // counts as spoken for until the driver's figures can show it.
    let mut running_now = HashMap::default();
    let mut switched_on = 0;
    for (entity, features, camera) in &cameras {
        let Some(size) = camera.physical_target_size() else {
            continue;
        };
        let output = u64::from(size.x) * u64::from(size.y);
        let running = Setup::of(features, &runs, state.held.get(&entity).copied());
        if let Some((before, before_output)) = state.running.get(&entity) {
            if running != *before {
                switched_on += running
                    .bytes(output)
                    .saturating_sub(before.bytes(*before_output));
            }
        }
        running_now.insert(entity, (running, output));
    }
    if switched_on > 0 {
        state
            .reservations
            .push((now + settings.settle.as_secs_f64(), switched_on));
    }
    let room = Room {
        free: budget.available.saturating_sub(state.reserved()),
        margin,
        hysteresis: settings.hysteresis,
    };

    let mut refusals: Vec<Refusal> = Vec::new();
    let mut in_use: Vec<Setup> = Vec::new();
    let mut held = HashMap::default();
    // Bytes the cameras decided on before take room from the next ones.
    let mut taken = 0;
    for (entity, features, _) in &cameras {
        let Some(&(running, output)) = running_now.get(&entity) else {
            continue;
        };
        let requested = Setup::of(features, &could_run, None);
        let decision = gate::decide(
            features,
            running,
            requested,
            &could_run,
            output,
            Room {
                free: room.free.saturating_sub(taken),
                ..room
            },
            &|change| previous.contains(&change),
        );
        taken += decision.taken;
        in_use.push(running);
        in_use.push(decision.planned);
        if let Some(quality) = decision.held_quality {
            held.insert(entity, quality);
        }
        for refused in decision.refused {
            if refusals
                .iter()
                .any(|refusal| refusal.change == refused.change)
            {
                continue;
            }
            refusals.push(Refusal {
                change: refused.change,
                reason: gate::reason(refused.need, decision.free),
                requested: refused.requested,
            });
        }
    }
    // A target one camera runs is not refused for another.
    refusals.retain(|refusal| match refusal.change {
        Change::Target(target) => !in_use.iter().any(|setup| setup.in_use(target)),
        Change::Quality(_) => true,
    });
    // Log what changed.
    let free = room.free.saturating_sub(margin);
    for refusal in &refusals {
        if previous.contains(&refusal.change) {
            continue;
        }
        if refusal.requested {
            warn!(
                "GPU memory: {} refused: {}",
                refusal.change.label(),
                refusal.reason
            );
        } else {
            info!(
                "GPU memory: {} not offered: {}",
                refusal.change.label(),
                refusal.reason
            );
        }
    }
    for change in &previous {
        if !refusals.iter().any(|refusal| refusal.change == *change) {
            info!(
                "GPU memory: {} fits again ({} free)",
                change.label(),
                gate::gigabytes(free, false)
            );
        }
    }

    let state = state.as_mut();
    state.margin = margin;
    state.free = room.free;
    state.hysteresis = room.hysteresis;
    state.could_run = Some(could_run);
    state.running = running_now;
    if state.held != held {
        state.held = held;
    }
    if state.refusals != refusals {
        state.refusals = refusals;
    }
}

/// The policy of what the gate refuses, as [`RenderTargetPolicy`] locks with
/// their reasons, for code that reads policies.
impl From<&GpuMemoryGate> for RenderTargetPolicy {
    fn from(gate: &GpuMemoryGate) -> Self {
        gate.refusals
            .iter()
            .filter_map(|refusal| match refusal.change {
                Change::Target(target) => Some((target, refusal.reason.clone())),
                Change::Quality(_) => None,
            })
            .fold(RenderTargetPolicy::default(), |policy, (target, reason)| {
                policy.lock_because(target, reason)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_prices_its_whole_pending_set_against_the_last_decision() {
        let camera = Entity::from_raw_u32(7).expect("an entity");
        // Nothing decided yet (no budget on this backend, the gate off):
        // nothing to price against, and nothing is refused.
        let unknown = GpuMemoryGate::default();
        let solari = RenderFeatures {
            lighting: crate::LightingTechnique::Solari,
            upscaler: UpscalerTechnique::Fsr31,
            frame_generation: true,
            ..default()
        };
        assert_eq!(unknown.price(camera, &solari, None), Ok(0));

        let runnable = Runnable {
            capabilities: RendererCapabilities {
                upscaler_fsr31: true,
                frame_generation_fsr: true,
                lighting_solari: true,
                ..default()
            },
            dlss_ray_reconstruction: false,
            metalfx_denoiser: false,
            svgf: true,
        };
        let taa = RenderFeatures::default();
        let output = 1920 * 1200;
        let mut gate = GpuMemoryGate {
            margin: 256 * MIB,
            hysteresis: 64 * MIB,
            could_run: Some(runnable),
            ..default()
        };
        gate.running
            .insert(camera, (Setup::of(&taa, &runnable, None), output));
        // FSR 3.1 alone fits in 600 MiB less the margin; with Solari and
        // frame generation the set does not, and Solari is named first.
        gate.free = 600 * MIB;
        let fsr = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr31,
            ..default()
        };
        assert!(gate.price(camera, &fsr, None).is_ok_and(|bytes| bytes > 0));
        let refusal = gate.price(camera, &solari, None).expect_err("too much");
        assert_eq!(
            refusal.change,
            Change::Target(RenderTarget::Lighting(crate::LightingTechnique::Solari))
        );
        assert!(refusal.reason.starts_with("needs about"), "{refusal}");
        // A camera the gate has not seen is not priced.
        let other = Entity::from_raw_u32(8).expect("an entity");
        assert_eq!(gate.price(other, &solari, None), Ok(0));
    }

    #[test]
    fn solari_is_not_offered_on_a_small_discrete_gpu() {
        let settings = GpuMemoryGateSettings::default();
        // The RTX 3050 Ti laptop: 4 GB.
        let reason = solari_too_small(&settings, 4 << 30, true).expect("refused");
        assert_eq!(
            reason,
            "needs a GPU with at least 5.0 GB of memory; this one has 4.0 GB"
        );
        // 6 GB and up: the budget decides.
        assert_eq!(solari_too_small(&settings, 6 << 30, true), None);
        // Shared memory is not counted this way.
        assert_eq!(solari_too_small(&settings, 2 << 30, false), None);
        // Off is off.
        let off = GpuMemoryGateSettings {
            enabled: false,
            ..default()
        };
        assert_eq!(solari_too_small(&off, 4 << 30, true), None);
    }

    #[test]
    fn a_held_memory_reads_as_bytes() {
        assert_eq!(parse_memory("4G"), Some(4 << 30));
        assert_eq!(parse_memory(" 8gb "), Some(8 << 30));
        assert_eq!(parse_memory("512M"), Some(512 << 20));
        assert_eq!(parse_memory("6144"), Some(6 << 30));
        assert_eq!(parse_memory("1.5G"), Some(3 << 29));
        assert_eq!(parse_memory("lots"), None);
        assert_eq!(parse_memory("0"), None);
    }

    #[test]
    fn a_mesh_slab_holds_at_most_32_mib() {
        let settings = mesh_allocator_settings();
        assert_eq!(settings.slab_allocator_settings.max_slab_size, 32 << 20);
        // A mesh too big for a slab gets a buffer of its own, let go with it.
        assert_eq!(settings.slab_allocator_settings.large_threshold, 32 << 20);
    }

    #[test]
    fn a_smaller_gpu_is_given_smaller_textures() {
        let gpu = |gb: f64, unified: bool| GpuLocalMemory {
            total: (gb * (1u64 << 30) as f64) as u64,
            unified,
        };
        // As the drivers report them: a little under the size on the box.
        assert_eq!(texture_limit_for(gpu(23.5, false)), None);
        assert_eq!(texture_limit_for(gpu(15.6, false)), None);
        assert_eq!(texture_limit_for(gpu(11.8, false)), Some(2048));
        assert_eq!(texture_limit_for(gpu(7.8, false)), Some(2048));
        assert_eq!(texture_limit_for(gpu(5.8, false)), Some(1024));
        assert_eq!(texture_limit_for(gpu(3.8, false)), Some(1024));
        assert_eq!(texture_limit_for(gpu(1.9, false)), Some(512));
        // A shared-memory GPU by what it is given: an Iris Xe with 16 GB of RAM.
        assert_eq!(texture_limit_for(gpu(7.9, true)), Some(2048));
    }
}
