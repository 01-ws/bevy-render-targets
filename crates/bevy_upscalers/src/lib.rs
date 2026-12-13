#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![warn(missing_docs)]
// Without FSR a good part of what both techniques share is for DLSS alone, or for nothing.
#![cfg_attr(
    not(feature = "fsr"),
    allow(
        dead_code,
        unreachable_code,
        unused_imports,
        unused_mut,
        unused_variables
    )
)]

// The `xess` feature brings in `ash` for its Vulkan path, which is Windows
// only; elsewhere nothing else may use it.
#[cfg(all(feature = "xess", not(windows), not(dlss)))]
use ash as _;

mod building;
mod camera;
#[cfg(dlss)]
mod dlss;
pub mod error;
pub mod frame_generation;
mod fsr1;
#[cfg(all(windows, feature = "fsr4"))]
mod fsr4;
mod gpu_wait;
mod inputs;
mod main_pass;
#[cfg(target_vendor = "apple")]
mod metalfx;
#[cfg(all(windows, any(feature = "fsr4", feature = "xess")))]
mod native;
mod present;
mod ray_reconstruction;
#[cfg(any(feature = "dlss", feature = "xess"))]
mod render_creation;
#[cfg(all(windows, any(feature = "fsr4", feature = "xess")))]
mod runtime_dll;
// Also read by build.rs.
#[cfg(all(windows, any(feature = "fsr4", feature = "xess")))]
#[allow(dead_code)]
mod runtime_pins;
#[cfg(all(test, feature = "fsr"))]
#[path = "../tests/common/scene.rs"]
mod scene;
pub mod settings;
pub mod technique;
mod textures;
pub mod upscaling;
#[cfg(all(windows, feature = "xess"))]
mod xess;

#[cfg(feature = "fsr")]
#[cfg_attr(docsrs, doc(cfg(feature = "fsr")))]
pub mod fsr;

pub use camera::jitter;
pub use error::FrameGenError;
pub use frame_generation::{FrameGeneration, FrameGenerationDebug, FrameGenerationStats};
pub use ray_reconstruction::{RayReconstruction, RayReconstructionGuides};
#[cfg(any(feature = "dlss", feature = "xess"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "dlss", feature = "xess"))))]
pub use render_creation::render_creation;
pub use settings::{DlssSettings, FrameGenSettings};
pub use technique::{ActiveTechnique, FrameGenSupport, Technique, UpscalerStatus};
pub use upscaling::{Upscaling, UpscalingExposure, UpscalingQuality, last_upscaler_error};
/// The version this crate speaks: features, errors and [`fsr`] are in its terms.
pub use wgpu;

use bevy::camera::MainPassResolutionOverride;
use bevy::camera::{NormalizedRenderTarget, RenderTarget};
use bevy::core_pipeline::upscaling::upscaling as write_to_target;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::prelude::*;
use bevy::render::renderer::{RenderDevice, render_system};
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::{
    create_surfaces, prepare_view_attachments, prepare_view_targets, prepare_windows,
};
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::window::{ClosingWindow, PrimaryWindow, WindowClosing};

use camera::CameraFrame;
use frame_generation::{ExtractedFrameGeneration, HudlessFrame, WindowGenerator};
use inputs::{InputsPipelines, ViewInputs};
use present::{SharedCounters, WindowCloses};
use upscaling::{ExtractedUpscaling, UpscalerState, ViewUpscaler};

/// The common imports.
pub mod prelude {
    pub use crate::{
        ActiveTechnique, DlssSettings, FrameGenPlugin, FrameGenSettings, FrameGenSupport,
        FrameGeneration, FrameGenerationDebug, FrameGenerationStats, RayReconstruction,
        RayReconstructionGuides, Technique, UpscalerStatus, Upscaling, UpscalingExposure,
        UpscalingQuality,
    };
}

/// Upscaling and frame generation for the app's cameras.
///
/// Does nothing by itself: cameras ask for it with [`Upscaling`] and [`FrameGeneration`].
///
/// Add it **before** `DefaultPlugins`: DLSS on Vulkan needs extensions that can only be asked for
/// while Bevy creates the device. Without a renderer (a dedicated server) it stays inert.
#[derive(Clone, Debug, Default)]
pub struct FrameGenPlugin {
    /// The setup; see [`FrameGenSettings`].
    pub settings: FrameGenSettings,
}

impl FrameGenPlugin {
    /// The plugin with `settings`.
    pub fn new(settings: FrameGenSettings) -> Self {
        Self { settings }
    }
}

/// The plugin's systems in Bevy's [`Core3d`] schedule, for ordering others around them.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameGenSystems {
    /// The view is upscaled, first thing of [`Core3dSystems::EarlyPostProcess`]. From here on the
    /// picture has the full resolution.
    Upscale,
    /// The finished picture is copied, for [`FrameGeneration::protect_ui`]. Whatever draws a user
    /// interface belongs after it.
    CaptureHudless,
}

impl Plugin for FrameGenPlugin {
    fn build(&self, app: &mut App) {
        let stats = FrameGenerationStats::default();
        app.insert_resource(self.settings.clone())
            .insert_resource(stats)
            .init_resource::<FrameGenSupport>()
            .init_resource::<UpscalerStatus>()
            .register_type::<Upscaling>()
            .register_type::<RayReconstruction>()
            .register_type::<FrameGeneration>();
        #[cfg(dlss)]
        if let Some(settings) = &self.settings.dlss {
            let mut vulkan = app
                .world_mut()
                .get_resource_or_init::<bevy::render::renderer::raw_vulkan_init::RawVulkanInitSettings>();
            match dlss::register_vulkan(settings, &mut vulkan) {
                Ok(extensions) => {
                    app.insert_resource(DlssVulkan(extensions));
                }
                Err(error) => error!("DLSS is off: {error}"),
            }
        }
        // XeSS on Vulkan needs device features; like DLSS, only while Bevy creates the device.
        #[cfg(all(windows, feature = "xess"))]
        {
            let mut vulkan = app
                .world_mut()
                .get_resource_or_init::<bevy::render::renderer::raw_vulkan_init::RawVulkanInitSettings>();
            if let Err(error) = xess::register_vulkan(&mut vulkan) {
                info!("XeSS is off on Vulkan: {error}");
            }
        }
    }

    fn finish(&self, app: &mut App) {
        // Added after `DefaultPlugins`, the renderer is up now.
        set_up(app);
    }

    fn cleanup(&self, app: &mut App) {
        // Added before, it has only come up since.
        set_up(app);
    }
}

#[derive(Resource)]
struct SetUp;

#[cfg(dlss)]
#[derive(Resource, Clone)]
struct DlssVulkan(dlss::VulkanExtensions);

/// NGX, where it runs.
#[cfg(dlss)]
#[derive(Resource)]
pub(crate) struct DlssContext(pub std::sync::Arc<dlss::Ngx>);

/// Sets up the render world, once there is a render device.
fn set_up(app: &mut App) {
    if app.world().contains_resource::<SetUp>() || !app.world().contains_resource::<RenderDevice>()
    {
        return;
    }
    let world = app.world();
    let counters: SharedCounters = world.resource::<FrameGenerationStats>().0.clone();
    let settings = world.resource::<FrameGenSettings>().clone();
    #[cfg(dlss)]
    let vulkan = world.get_resource::<DlssVulkan>().cloned();
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(counters)
        .init_resource::<WindowCloses>()
        .insert_resource(settings);
    #[cfg(dlss)]
    if let Some(vulkan) = vulkan {
        render_app.insert_resource(vulkan);
    }
    start(render_app.world_mut());
    add_systems(render_app);
    let support = *render_app.world().resource::<FrameGenSupport>();
    let status = render_app.world().resource::<UpscalerStatus>().clone();
    app.insert_resource(support)
        .insert_resource(status)
        .insert_resource(SetUp);
}

/// Makes what there is one of for a device.
fn start(world: &mut World) {
    let device = world.resource::<RenderDevice>().wgpu_device().clone();
    let mut support = FrameGenSupport::default();
    let mut status = UpscalerStatus::default();
    if device
        .features()
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    {
        (support, status) = detect(world, &device);
        world.insert_resource(InputsPipelines::new(&device));
    } else {
        let reason = "the device lacks TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES".to_string();
        status.fsr = Some(reason.clone());
        status.dlss = Some(reason.clone());
        status.dlss_ray_reconstruction = Some(reason.clone());
        status.fsr4 = Some(reason.clone());
        status.xess = Some(reason.clone());
        status.metalfx = Some(reason.clone());
        status.metalfx_denoiser = Some(reason.clone());
        status.fsr1 = Some(reason);
    }
    for (name, reason) in [
        ("FSR 3.1", &status.fsr),
        ("FSR 4", &status.fsr4),
        ("DLSS", &status.dlss),
        ("DLSS Ray Reconstruction", &status.dlss_ray_reconstruction),
        ("XeSS", &status.xess),
        ("FSR 1", &status.fsr1),
        ("MetalFX", &status.metalfx),
        ("MetalFX denoised scaler", &status.metalfx_denoiser),
    ] {
        if let Some(reason) = reason {
            info!("{name} unavailable: {reason}");
        }
    }
    world.insert_resource(support);
    world.insert_resource(status);
    info!(
        "FSR {} / FSR4 {} / DLSS {} / XeSS {} / FSR 1 {} / MetalFX {}; DLSS Frame Generation {}",
        if support.fsr {
            "available"
        } else {
            "unavailable"
        },
        if support.fsr4 {
            "available"
        } else {
            "unavailable"
        },
        if support.dlss {
            "available"
        } else {
            "unavailable"
        },
        if support.xess {
            "available"
        } else {
            "unavailable"
        },
        if support.fsr1 {
            "available"
        } else {
            "unavailable"
        },
        if support.metalfx {
            "available"
        } else {
            "unavailable"
        },
        match support.dlss_generated_frames {
            0 => "unavailable".into(),
            n => format!("up to x{}", n + 1),
        }
    );
}

/// Starts over where Bevy has recovered from an error with another device: the render world stays,
/// and everything made for the old device with it.
fn restart(world: &mut World, mut started: Local<bool>) {
    // The first time nothing has been lost. (Comparing devices would not tell: wgpu numbers them, and
    // starts over with every instance.)
    if !std::mem::replace(&mut *started, true) {
        return;
    }
    present::forget_surfaces(world);
    let of_the_device = world
        .query_filtered::<Entity, Or<(
            With<WindowGenerator>,
            With<HudlessFrame>,
            With<ViewInputs>,
            With<ViewUpscaler>,
            With<UpscalerState>,
        )>>()
        .iter(world)
        .collect::<Vec<_>>();
    for entity in of_the_device {
        let mut entity = world.entity_mut(entity);
        if entity.contains::<ViewUpscaler>() {
            entity.remove::<MainPassResolutionOverride>();
        }
        entity.remove::<(
            WindowGenerator,
            HudlessFrame,
            ViewInputs,
            ViewUpscaler,
            UpscalerState,
        )>();
    }
    world.remove_resource::<InputsPipelines>();
    #[cfg(dlss)]
    world.remove_resource::<DlssContext>();
    start(world);
}

/// What runs here, and why the rest does not.
fn detect(world: &mut World, device: &wgpu::Device) -> (FrameGenSupport, UpscalerStatus) {
    // Plain WGSL compute, on every backend.
    let mut support = FrameGenSupport {
        fsr1: true,
        ..default()
    };
    let mut status = UpscalerStatus {
        fsr: Some("not compiled in (enable the `fsr` feature)".into()),
        dlss: Some("not compiled in (enable the `dlss` feature)".into()),
        dlss_ray_reconstruction: Some("not compiled in (enable the `dlss` feature)".into()),
        fsr4: Some(if cfg!(windows) {
            "not compiled in (enable the `fsr4` feature)".into()
        } else {
            "DirectX 12 only".into()
        }),
        xess: Some(if cfg!(windows) {
            "not compiled in (enable the `xess` feature)".into()
        } else {
            "Windows only (Intel ships no runtime for other systems)".into()
        }),
        metalfx: Some("Apple only (MetalFX on Metal)".into()),
        metalfx_denoiser: Some("Apple only (MetalFX on Metal)".into()),
        ..default()
    };
    #[cfg(target_vendor = "apple")]
    {
        match metalfx::available(device) {
            Ok(()) => {
                support.metalfx = true;
                status.metalfx = None;
            }
            Err(reason) => status.metalfx = Some(reason),
        }
        match metalfx::denoiser_available(device) {
            Ok(()) => {
                support.metalfx_denoiser = true;
                status.metalfx_denoiser = None;
            }
            Err(reason) => status.metalfx_denoiser = Some(reason),
        }
    }
    #[cfg(feature = "fsr")]
    {
        let missing = fsr::required_features() - device.features();
        support.fsr = missing.is_empty();
        status.fsr =
            (!missing.is_empty()).then(|| format!("the device lacks wgpu features {missing:?}"));
    }
    #[cfg(dlss)]
    {
        status.dlss = Some("DLSS is not enabled in FrameGenSettings".into());
        status.dlss_ray_reconstruction = status.dlss.clone();
        if let Some(settings) = world.resource::<FrameGenSettings>().dlss.clone() {
            status.dlss = match detect_dlss(world, &settings, device, &mut support, &mut status) {
                Ok(reason) => reason,
                Err(error) => {
                    // Without NGX there is no Ray Reconstruction either, for the same reason.
                    status.dlss_ray_reconstruction = Some(error.to_string());
                    Some(error.to_string())
                }
            };
        }
    }
    #[cfg(all(windows, feature = "fsr4"))]
    {
        match fsr4::available(device) {
            Ok(provider) => {
                support.fsr4 = true;
                status.fsr4 = None;
                status.fsr4_provider = Some(provider);
            }
            Err((unavailable, provider)) => {
                status.fsr4 = Some(unavailable.reason);
                status.fsr4_runtime_missing = unavailable.runtime_missing;
                status.fsr4_provider = provider;
            }
        }
    }
    #[cfg(all(windows, feature = "xess"))]
    {
        match xess::available(device) {
            Ok(version) => {
                support.xess = true;
                status.xess = None;
                status.xess_version = Some(version);
            }
            Err(unavailable) => {
                status.xess = Some(unavailable.reason);
                status.xess_runtime_missing = unavailable.runtime_missing;
            }
        }
    }
    let _ = (world, device);
    (support, status)
}

/// Sets up NGX; the reason DLSS Super Resolution does not run, if it does not.
#[cfg(dlss)]
fn detect_dlss(
    world: &mut World,
    settings: &DlssSettings,
    device: &wgpu::Device,
    support: &mut FrameGenSupport,
    status: &mut UpscalerStatus,
) -> Result<Option<String>, FrameGenError> {
    use bevy::render::renderer::{RenderAdapter, RenderQueue};
    // Not there if the project id was refused.
    let Some(vulkan) = world.get_resource::<DlssVulkan>() else {
        let reason = "the DLSS project id was refused at startup".to_string();
        status.dlss_ray_reconstruction = Some(reason.clone());
        return Ok(Some(reason));
    };
    let adapter = world.resource::<RenderAdapter>();
    let queue = world.resource::<RenderQueue>();
    let ngx = dlss::Ngx::new(settings, adapter, device, queue, vulkan.0.enabled())?;
    let reason = match ngx.super_resolution() {
        Ok(()) => {
            support.dlss = true;
            None
        }
        Err(error) => Some(error.to_string()),
    };
    match ngx.ray_reconstruction() {
        Ok(()) => {
            support.dlss_ray_reconstruction = true;
            status.dlss_ray_reconstruction = None;
        }
        Err(error) => status.dlss_ray_reconstruction = Some(error.to_string()),
    }
    match ngx.generated_frames() {
        Ok(frames) => support.dlss_generated_frames = frames,
        Err(error) => info!("no DLSS Frame Generation: {error}"),
    }
    world.insert_resource(DlssContext(ngx));
    Ok(reason)
}

fn add_systems(render_app: &mut SubApp) {
    main_pass::add_systems(render_app);
    render_app
        .add_systems(RenderStartup, restart)
        .add_systems(ExtractSchedule, extract)
        .add_systems(
            Render,
            (
                // After what the cameras ask for has arrived, or the window is a frame behind it.
                (
                    present::take_over_windows,
                    present::make_surfaces.run_if(any_with_component::<present::NewSurface>),
                    present::finish_takeovers,
                )
                    .chain()
                    .after(RenderSystems::ExtractCommands)
                    .before(create_surfaces),
                present::acquire_frames
                    .in_set(RenderSystems::PrepareViews)
                    .after(prepare_windows)
                    .before(prepare_view_attachments),
                upscaling::prepare_upscalers
                    .in_set(RenderSystems::PrepareViews)
                    .before(prepare_view_targets),
                (inputs::prepare_inputs, frame_generation::prepare_hudless)
                    .in_set(RenderSystems::PrepareResources),
                present::wait_for_copies
                    .in_set(RenderSystems::Render)
                    .before(render_system),
                frame_generation::generate_and_present
                    .after(RenderSystems::Render)
                    .before(RenderSystems::Cleanup),
            ),
        )
        .configure_sets(
            Core3d,
            (
                FrameGenSystems::Upscale.in_set(Core3dSystems::EarlyPostProcess),
                FrameGenSystems::CaptureHudless
                    .after(Core3dSystems::PostProcess)
                    .before(write_to_target),
            ),
        )
        .add_systems(
            Core3d,
            (
                (
                    main_pass::restore_camera,
                    inputs::copy_inputs.run_if(resource_exists::<InputsPipelines>),
                    upscaling::upscale,
                )
                    .chain()
                    .in_set(FrameGenSystems::Upscale),
                frame_generation::capture_hudless.in_set(FrameGenSystems::CaptureHudless),
            ),
        );
    #[cfg(all(windows, any(dlss, feature = "fsr4", feature = "xess")))]
    render_app.add_systems(
        Core3d,
        // What was recorded up to here has to be pending before it can be submitted.
        (
            bevy::ecs::schedule::ApplyDeferred,
            upscaling::upscale_deferred,
        )
            .chain()
            .in_set(FrameGenSystems::Upscale)
            .after(upscaling::upscale),
    );
    #[cfg(feature = "ui")]
    render_app.configure_sets(
        Core3d,
        FrameGenSystems::CaptureHudless.before(bevy::ui_render::ui_pass),
    );
}

/// Copies what cameras ask for into the render world, with the technique decided.
fn extract(
    mut commands: Commands,
    mut main_world: ResMut<MainWorld>,
    support: Res<FrameGenSupport>,
    mut window_closes: ResMut<WindowCloses>,
    mut closing: Local<MessageCursor<WindowClosing>>,
    existing: Query<(Has<ExtractedUpscaling>, Has<CameraFrame>)>,
) {
    // Another device may be able to do something else.
    if main_world.get_resource::<FrameGenSupport>() != Some(&*support) {
        main_world.insert_resource(*support);
    }
    let primary_window = main_world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .iter(&main_world)
        .next();
    // Bevy drops the surface of a window that closes before any system of ours runs.
    window_closes.0 = main_world
        .query_filtered::<(), With<ClosingWindow>>()
        .iter(&main_world)
        .next()
        .is_some();
    // Bevy lets go of a closing window's handle now, also when the app exits, while the main world
    // still has the window; the presenter must too. Whoever drops the last handle drops the
    // window, which on macOS waits for the main thread, which may be waiting for this one.
    let closing: Vec<Entity> = main_world
        .get_resource::<Messages<WindowClosing>>()
        .map(|messages| {
            closing
                .read(messages)
                .map(|closing| closing.window)
                .collect()
        })
        .unwrap_or_default();
    for window in closing {
        if let Some(render) = main_world.get::<RenderEntity>(window) {
            commands
                .entity(render.entity())
                .try_remove::<(present::WindowPresenter, WindowGenerator)>();
        }
    }
    let delta = main_world
        .get_resource::<Time<Real>>()
        .map(Time::delta)
        .unwrap_or_default();
    let mut cameras = main_world.query::<(
        RenderEntity,
        &Camera,
        Has<Camera3d>,
        Option<&Projection>,
        &RenderTarget,
        Option<&mut Upscaling>,
        Option<&mut FrameGeneration>,
        Has<RayReconstruction>,
        Option<&UpscalingExposure>,
    )>();
    for (
        entity,
        camera,
        is_3d,
        projection,
        target,
        upscaling,
        generation,
        ray_reconstruction,
        exposure,
    ) in cameras.iter_mut(&mut main_world)
    {
        let frame = projection
            .filter(|_| is_3d && camera.is_active)
            .and_then(|projection| CameraFrame::new(projection, delta));
        let upscaling = upscaling.and_then(|mut upscaling| {
            let extracted = ExtractedUpscaling {
                technique: support.upscaling(upscaling.technique)?,
                quality: upscaling.quality,
                sharpness: upscaling.sharpness,
                reset: upscaling.reset,
                ray_reconstruction,
                // Something a picture can be multiplied by, or nothing.
                exposure: exposure
                    .map(|exposure| exposure.0)
                    .filter(|scale| scale.is_finite() && *scale > 0.0),
            };
            // Ray reconstruction is DLSS's or MetalFX's, and nothing stands in where it does
            // not run.
            let reconstructs = match extracted.technique {
                ActiveTechnique::Dlss => support.dlss_ray_reconstruction,
                ActiveTechnique::MetalFx => support.metalfx_denoiser,
                _ => false,
            };
            if ray_reconstruction && !reconstructs {
                return None;
            }
            if upscaling.reset {
                upscaling.reset = false;
            }
            Some(extracted)
        });
        let generation = generation.and_then(|mut generation| {
            let extracted = ExtractedFrameGeneration {
                window: match target.normalize(primary_window) {
                    Some(NormalizedRenderTarget::Window(window)) => Some(window.entity()),
                    _ => None,
                },
                technique: support.frame_generation(generation.technique)?,
                multiplier: generation
                    .multiplier
                    .clamp(1, support.max_multiplier(generation.technique)),
                protect_ui: generation.protect_ui,
                reset: generation.reset,
                debug: generation.debug,
            };
            if generation.reset {
                generation.reset = false;
            }
            Some(extracted)
        });
        let (had_upscaling, had_frame) = existing.get(entity).unwrap_or_default();
        let Ok(mut commands) = commands.get_entity(entity) else {
            continue;
        };
        match (frame, upscaling) {
            (Some(_), Some(upscaling)) => {
                commands.insert(upscaling);
            }
            _ if had_upscaling => {
                commands.remove::<(
                    ExtractedUpscaling,
                    ViewUpscaler,
                    UpscalerState,
                    MainPassResolutionOverride,
                )>();
            }
            _ => {}
        }
        match (frame, generation) {
            (Some(_), Some(generation)) => {
                commands.insert(generation);
            }
            _ if had_frame => {
                commands.remove::<(ExtractedFrameGeneration, HudlessFrame)>();
            }
            _ => {}
        }
        match frame {
            Some(frame) if upscaling.is_some() || generation.is_some() => {
                commands.insert(frame);
            }
            _ if had_frame => {
                commands.remove::<(CameraFrame, ViewInputs)>();
            }
            _ => {}
        }
    }
}

fn halton(mut index: u32, base: u32) -> f32 {
    let (mut fraction, mut result) = (1.0, 0.0);
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}
