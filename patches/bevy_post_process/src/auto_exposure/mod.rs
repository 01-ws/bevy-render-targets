use bevy_app::prelude::*;
use bevy_asset::{embedded_asset, AssetApp, Assets, Handle};
use bevy_ecs::prelude::*;
use bevy_render::{
    diagnostic::RecordDiagnostics,
    extract_component::ExtractComponentPlugin,
    globals::GlobalsBuffer,
    render_asset::{RenderAssetPlugin, RenderAssets},
    render_resource::{
        BindGroupEntries, Buffer, BufferBinding, BufferDescriptor, BufferUsages,
        ComputePassDescriptor, MapMode, PipelineCache, ShaderType, SpecializedComputePipelines,
    },
    renderer::{RenderContext, RenderDevice, ViewQuery},
    texture::{FallbackImage, GpuImage},
    view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms},
    ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderStartup, RenderSystems,
};

mod buffers;
mod compensation_curve;
mod pipeline;
mod settings;

use buffers::{extract_buffers, prepare_buffers, AutoExposureBuffers};
pub use compensation_curve::{AutoExposureCompensationCurve, AutoExposureCompensationCurveError};
use pipeline::{AutoExposurePass, AutoExposurePipeline, ViewAutoExposurePipeline};
pub use settings::AutoExposure;

use crate::auto_exposure::{
    compensation_curve::GpuAutoExposureCompensationCurve, pipeline::init_auto_exposure_pipeline,
};
use bevy_core_pipeline::{
    schedule::{Core3d, Core3dSystems},
    tonemapping::tonemapping,
};

/// Plugin for the auto exposure feature.
///
/// See [`AutoExposure`] for more details.
pub struct AutoExposurePlugin;

#[derive(Resource)]
struct AutoExposureResources {
    histogram: Buffer,
}

impl Plugin for AutoExposurePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "auto_exposure.wesl");

        app.add_plugins(RenderAssetPlugin::<GpuAutoExposureCompensationCurve>::default())
            .init_asset::<AutoExposureCompensationCurve>()
            .register_asset_reflect::<AutoExposureCompensationCurve>();
        app.world_mut()
            .resource_mut::<Assets<AutoExposureCompensationCurve>>()
            .insert(&Handle::default(), AutoExposureCompensationCurve::default())
            .unwrap();

        app.add_plugins(ExtractComponentPlugin::<AutoExposure>::default());
        // bevy-render-targets patch: what auto exposure reached, for the main world.
        let readings = AutoExposureReadings::default();
        app.insert_resource(readings.clone());

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        render_app
            .init_gpu_resource::<SpecializedComputePipelines<AutoExposurePipeline>>()
            .init_resource::<AutoExposureBuffers>()
            .insert_resource(readings)
            .add_systems(
                RenderStartup,
                (init_auto_exposure_pipeline, init_auto_exposure_resources),
            )
            .add_systems(ExtractSchedule, extract_buffers)
            .add_systems(
                Render,
                (
                    prepare_buffers.in_set(RenderSystems::Prepare),
                    queue_view_auto_exposure_pipelines.in_set(RenderSystems::Queue),
                    map_readbacks.in_set(RenderSystems::Cleanup),
                ),
            )
            .add_systems(
                Core3d,
                auto_exposure
                    .before(tonemapping)
                    .in_set(Core3dSystems::PostProcess),
            );
    }
}

/// bevy-render-targets patch: the exposure auto exposure has reached for each camera
/// (main-world entity), in stops added to the camera's exposure: the camera
/// shows the same picture with `Exposure::ev100` lowered by it and auto
/// exposure off. Read back from the GPU a frame or two late; kept after
/// auto exposure is taken off, until [`forget`](Self::forget).
#[derive(Resource, Clone, Default, Debug)]
pub struct AutoExposureReadings(
    std::sync::Arc<std::sync::Mutex<std::collections::HashMap<Entity, AutoExposureReading>>>,
);

/// bevy-render-targets patch: one read-back of a camera's auto exposure, all of it
/// from the same frame. Exposures are in stops added to the camera's exposure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoExposureReading {
    /// Where the exposure is: the smoothed state, which moves towards
    /// `target_stops` at the configured speed.
    pub stops: f32,
    /// Where the exposure is heading: the target the shader computed from
    /// this frame's histogram (filter, range and compensation curve applied).
    /// It depends on the picture only, not on how far the adaptation got.
    pub target_stops: f32,
    /// The picture's mean log2 luminance between the filter's percentiles,
    /// before the compensation curve (the range's low end if `count` is 0).
    pub mean_log_luminance: f32,
    /// The weight of the histogram samples that went into the mean (pixels
    /// times the metering mask's 0-16); 0 when there was nothing to meter.
    pub count: u32,
    /// The frame it was computed on (`FrameCount`, as the shader's globals
    /// have it): a reading with a new frame is a new reading.
    pub frame: u32,
}

impl AutoExposureReading {
    /// A reading from the bytes the read-back holds: the state, then the
    /// shader's `Metered` (little-endian 4-byte fields).
    fn from_bytes(data: &[u8]) -> Option<Self> {
        let word = |i: usize| -> Option<[u8; 4]> { data.get(i * 4..i * 4 + 4)?.try_into().ok() };
        Some(Self {
            stops: f32::from_le_bytes(word(0)?),
            target_stops: f32::from_le_bytes(word(1)?),
            mean_log_luminance: f32::from_le_bytes(word(2)?),
            count: u32::from_le_bytes(word(3)?),
            frame: u32::from_le_bytes(word(4)?),
        })
    }
}

impl AutoExposureReadings {
    /// The last exposure read back for `camera`, in stops (the smoothed
    /// state: see [`AutoExposureReading::stops`]).
    pub fn get(&self, camera: Entity) -> Option<f32> {
        self.reading(camera).map(|reading| reading.stops)
    }

    /// The last read-back for `camera`, with the target it was heading for.
    pub fn reading(&self, camera: Entity) -> Option<AutoExposureReading> {
        self.0.lock().unwrap().get(&camera).copied()
    }

    /// Drops what was read for `camera`, to wait for a fresh reading.
    pub fn forget(&self, camera: Entity) {
        self.0.lock().unwrap().remove(&camera);
    }

    /// Records that auto exposure on `camera` is at `stops` and stays there
    /// (its target is the same), as a reading of the frame after the last
    /// one: tests stand in for the GPU with it.
    pub fn insert(&self, camera: Entity, stops: f32) {
        let mut readings = self.0.lock().unwrap();
        let frame = readings
            .get(&camera)
            .map_or(0, |last| last.frame.wrapping_add(1));
        readings.insert(
            camera,
            AutoExposureReading {
                stops,
                target_stops: stops,
                mean_log_luminance: f32::NAN,
                count: 0,
                frame,
            },
        );
    }

    /// Records a reading for `camera` (the read-back does; tests may).
    pub fn insert_reading(&self, camera: Entity, reading: AutoExposureReading) {
        self.0.lock().unwrap().insert(camera, reading);
    }
}

/// bevy-render-targets patch: maps the copies the node made this frame, after they are
/// submitted (as `gpu_readback` does).
fn map_readbacks(buffers: Res<AutoExposureBuffers>, readings: Res<AutoExposureReadings>) {
    use std::sync::atomic::Ordering;
    for buffer in buffers.buffers.values() {
        if buffer
            .readback_state
            .compare_exchange(
                buffers::READBACK_COPIED,
                buffers::READBACK_MAPPING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            continue;
        }
        let readback = buffer.readback.clone();
        let state = buffer.readback_state.clone();
        let readings = readings.clone();
        let camera = buffer.camera;
        buffer
            .readback
            .slice(..)
            .map_async(MapMode::Read, move |result| {
                if result.is_ok() {
                    // bevy-render-targets patch: the state and the shader's `Metered`.
                    let reading = readback
                        .slice(..)
                        .get_mapped_range()
                        .ok()
                        .and_then(|data| AutoExposureReading::from_bytes(&data));
                    readback.unmap();
                    if let Some(reading) = reading {
                        readings.insert_reading(camera, reading);
                    }
                }
                state.store(buffers::READBACK_IDLE, Ordering::Release);
            });
    }
}

pub fn init_auto_exposure_resources(mut commands: Commands, render_device: Res<RenderDevice>) {
    commands.insert_resource(AutoExposureResources {
        histogram: render_device.create_buffer(&BufferDescriptor {
            label: Some("histogram buffer"),
            size: pipeline::HISTOGRAM_BIN_COUNT * 4,
            usage: BufferUsages::STORAGE,
            mapped_at_creation: false,
        }),
    });
}

fn queue_view_auto_exposure_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut compute_pipelines: ResMut<SpecializedComputePipelines<AutoExposurePipeline>>,
    pipeline: Res<AutoExposurePipeline>,
    view_targets: Query<(Entity, &AutoExposure)>,
    stale: Query<Entity, (With<ViewAutoExposurePipeline>, Without<AutoExposure>)>,
) {
    // bevy-render-targets patch: a view whose `AutoExposure` was removed keeps its render
    // entity, and with it this component; the node ran on for it.
    for entity in &stale {
        commands.entity(entity).remove::<ViewAutoExposurePipeline>();
    }
    for (entity, auto_exposure) in view_targets.iter() {
        let histogram_pipeline =
            compute_pipelines.specialize(&pipeline_cache, &pipeline, AutoExposurePass::Histogram);
        let average_pipeline =
            compute_pipelines.specialize(&pipeline_cache, &pipeline, AutoExposurePass::Average);

        commands.entity(entity).insert(ViewAutoExposurePipeline {
            histogram_pipeline,
            mean_luminance_pipeline: average_pipeline,
            compensation_curve: auto_exposure.compensation_curve.clone(),
            metering_mask: auto_exposure.metering_mask.clone(),
        });
    }
}

fn auto_exposure(
    view: ViewQuery<(
        &ViewUniformOffset,
        &ViewTarget,
        &ViewAutoExposurePipeline,
        &ExtractedView,
    )>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<AutoExposurePipeline>,
    resources: Res<AutoExposureResources>,
    view_uniforms: Res<ViewUniforms>,
    globals_buffer: Res<GlobalsBuffer>,
    auto_exposure_buffers: Res<AutoExposureBuffers>,
    fallback: Res<FallbackImage>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    compensation_curves: Res<RenderAssets<GpuAutoExposureCompensationCurve>>,
    mut ctx: RenderContext,
) {
    let view_entity = view.entity();
    let (view_uniform_offset, view_target, auto_exposure_pipeline, extracted_view) =
        view.into_inner();

    let Some(auto_exposure_buffer) = auto_exposure_buffers.buffers.get(&view_entity) else {
        return;
    };

    let (Some(histogram_pipeline), Some(average_pipeline)) = (
        pipeline_cache.get_compute_pipeline(auto_exposure_pipeline.histogram_pipeline),
        pipeline_cache.get_compute_pipeline(auto_exposure_pipeline.mean_luminance_pipeline),
    ) else {
        return;
    };

    let view_uniforms_buffer = view_uniforms.uniforms.buffer().unwrap();
    let source = view_target.main_texture_view();

    let mask = gpu_images
        .get(&auto_exposure_pipeline.metering_mask)
        .map(|i| &i.texture_view)
        .unwrap_or(&fallback.d2.texture_view);

    let Some(compensation_curve) =
        compensation_curves.get(&auto_exposure_pipeline.compensation_curve)
    else {
        return;
    };

    let compute_bind_group = ctx.render_device().create_bind_group(
        None,
        &pipeline_cache.get_bind_group_layout(&pipeline.histogram_layout),
        &BindGroupEntries::sequential((
            &globals_buffer.buffer,
            &auto_exposure_buffer.settings,
            source,
            mask,
            &compensation_curve.texture_view,
            &compensation_curve.extents,
            resources.histogram.as_entire_buffer_binding(),
            &auto_exposure_buffer.state,
            BufferBinding {
                buffer: view_uniforms_buffer,
                size: Some(ViewUniform::min_size()),
                offset: 0,
            },
            // bevy-render-targets patch: the shader's `Metered`, for the read-back.
            auto_exposure_buffer.metered.as_entire_buffer_binding(),
        )),
    );

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let time_span = diagnostics.time_span(ctx.command_encoder(), "auto_exposure");

    {
        let mut compute_pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("auto_exposure"),
                timestamp_writes: None,
            });

        compute_pass.set_bind_group(0, &compute_bind_group, &[view_uniform_offset.offset]);
        compute_pass.set_pipeline(histogram_pipeline);
        compute_pass.dispatch_workgroups(
            extracted_view.viewport.z.div_ceil(16),
            extracted_view.viewport.w.div_ceil(16),
            1,
        );
        compute_pass.set_pipeline(average_pipeline);
        compute_pass.dispatch_workgroups(1, 1, 1);
    }

    // bevy-render-targets patch: copy the exposure and what was metered out for
    // `AutoExposureReadings`, unless the last copy is still being read.
    if let Some(state) = auto_exposure_buffer.state.buffer()
        && auto_exposure_buffer
            .readback_state
            .compare_exchange(
                buffers::READBACK_IDLE,
                buffers::READBACK_COPIED,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .is_ok()
    {
        let readback = &auto_exposure_buffer.readback;
        ctx.command_encoder()
            .copy_buffer_to_buffer(state, 0, readback, 0, 4);
        ctx.command_encoder().copy_buffer_to_buffer(
            &auto_exposure_buffer.metered,
            0,
            readback,
            4,
            buffers::METERED_SIZE,
        );
    }

    time_span.end(ctx.command_encoder());
}

// bevy-render-targets patch: the read-back's layout and the readings' frames.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_back_is_the_state_then_what_was_metered() {
        let mut data = Vec::new();
        data.extend_from_slice(&1.25f32.to_le_bytes());
        data.extend_from_slice(&(-0.5f32).to_le_bytes());
        data.extend_from_slice(&(-3.0f32).to_le_bytes());
        data.extend_from_slice(&4096u32.to_le_bytes());
        data.extend_from_slice(&77u32.to_le_bytes());
        assert_eq!(data.len() as u64, buffers::READBACK_SIZE);
        assert_eq!(
            AutoExposureReading::from_bytes(&data),
            Some(AutoExposureReading {
                stops: 1.25,
                target_stops: -0.5,
                mean_log_luminance: -3.0,
                count: 4096,
                frame: 77,
            })
        );
        assert_eq!(AutoExposureReading::from_bytes(&data[..16]), None);
    }

    #[test]
    fn each_insert_is_a_new_frame_at_its_target() {
        let readings = AutoExposureReadings::default();
        let camera = Entity::from_raw_u32(7).unwrap();
        assert_eq!(readings.get(camera), None);
        readings.insert(camera, 2.0);
        readings.insert(camera, 2.0);
        let reading = readings.reading(camera).unwrap();
        assert_eq!((reading.stops, reading.target_stops), (2.0, 2.0));
        assert_eq!(reading.frame, 1);
        assert_eq!(readings.get(camera), Some(2.0));
        readings.forget(camera);
        assert_eq!(readings.reading(camera), None);
    }
}
