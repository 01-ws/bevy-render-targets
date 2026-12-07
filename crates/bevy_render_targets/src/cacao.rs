//! CACAO-style adaptive horizon ambient occlusion.
//!
//! This is a WGSL port of the *technique* used by AMD FidelityFX CACAO:
//! horizon-based sampling from a small number of screen-space slices, with
//! distance-adaptive step placement, a depth/normal-aware spatial denoise, and
//! an optional half-resolution path with a joint bilateral upsample.
//!
//! The port deliberately uses the same inputs as the rest of the AO selector
//! (Bevy's reverse-Z depth prepass and normal prepass) and the same ambient
//! bridge as CORTAO, so it can be selected at runtime without changing the PBR
//! path. It is not a line-for-line port of AMD's shader; the adaptive schedule
//! and quality presets follow the reference design, while the exact integration
//! is kept small and readable.

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::camera::Camera;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass, ViewPrepassTextures};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::schedule::SystemSet;
use bevy::math::{Mat4, UVec2};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::{
    binding_types::{texture_2d, texture_depth_2d, texture_storage_2d, uniform_buffer},
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer,
    BufferInitDescriptor, BufferUsages, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, Extent3d, PipelineCache, ShaderStages, ShaderType,
    StorageTextureAccess, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, Msaa};
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderSystems};

/// CACAO quality preset. Higher levels increase the number of slices and
/// samples; the adaptive schedule always spends more samples close to the
/// centre pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum CacaoQuality {
    Low,
    Medium,
    #[default]
    High,
    Ultra,
}

impl CacaoQuality {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
        }
    }

    #[cfg(test)]
    fn slice_count(self) -> u32 {
        match self {
            Self::Low => 2,
            Self::Medium => 3,
            Self::High => 4,
            Self::Ultra => 6,
        }
    }

    #[cfg(test)]
    fn step_count(self) -> u32 {
        match self {
            Self::Low => 4,
            Self::Medium => 6,
            Self::High => 8,
            Self::Ultra => 13,
        }
    }
}

/// CACAO settings attached to a camera.
///
/// Insert this component directly, or select [`crate::AoTechnique::Cacao`] and
/// let [`RenderFeatures`] drive it. The selector updates these fields from the
/// matching `RenderFeatures` values.
#[derive(Component, Clone, Debug, Reflect)]
#[reflect(Component, Default, Clone)]
#[require(DepthPrepass, NormalPrepass, Msaa = Msaa::Off)]
pub struct Cacao {
    /// World-space sampling radius.
    pub radius: f32,
    /// Occlusion strength in `[0, 1]`.
    pub strength: f32,
    /// Quality preset.
    pub quality: CacaoQuality,
    /// Compute AO at half resolution and upsample it to the viewport.
    pub half_resolution: bool,
    /// Whether this camera should run CACAO.
    pub enabled: bool,
}

impl Default for Cacao {
    fn default() -> Self {
        Self {
            radius: 0.75,
            strength: 1.0,
            quality: CacaoQuality::High,
            half_resolution: true,
            enabled: true,
        }
    }
}

/// Render-graph set for the CACAO dispatches.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CacaoSet;

#[derive(Component, Clone)]
pub(crate) struct CacaoRenderSettings {
    radius: f32,
    strength: f32,
    quality: CacaoQuality,
    half_resolution: bool,
}

#[derive(ShaderType, Clone, Copy)]
struct CacaoUniform {
    inv_projection: Mat4,
    view_from_world: Mat4,
    full_resolution: UVec2,
    ao_resolution: UVec2,
    radius: f32,
    strength: f32,
    proj_scale: f32,
    bias: f32,
    denoise_depth_scale: f32,
    quality: u32,
    half_res: u32,
    is_perspective: u32,
    frame: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[derive(Resource)]
struct CacaoPipelines {
    layout: BindGroupLayoutDescriptor,
    ao_pipeline: CachedComputePipelineId,
    denoise_pipeline: CachedComputePipelineId,
    upsample_pipeline: CachedComputePipelineId,
    dummy: TextureView,
}

impl FromWorld for CacaoPipelines {
    fn from_world(world: &mut World) -> Self {
        let shader = load_embedded_asset!(world, "shaders/cacao.wgsl");
        let render_device = world.resource::<RenderDevice>();
        let render_queue = world.resource::<bevy::render::renderer::RenderQueue>();
        let pipeline_cache = world.resource::<PipelineCache>();

        let layout = BindGroupLayoutDescriptor::new(
            "cacao_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_depth_2d(),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_storage_2d(TextureFormat::R16Float, StorageTextureAccess::WriteOnly),
                    uniform_buffer::<CacaoUniform>(false),
                ),
            ),
        );

        let ao_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cacao_ao_pipeline".into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            entry_point: Some("cacao_ao".into()),
            ..default()
        });
        let denoise_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cacao_denoise_pipeline".into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            entry_point: Some("cacao_denoise".into()),
            ..default()
        });
        let upsample_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cacao_upsample_pipeline".into()),
            layout: vec![layout.clone()],
            shader,
            entry_point: Some("cacao_upsample".into()),
            ..default()
        });

        let dummy = render_device
            .create_texture_with_data(
                render_queue,
                &TextureDescriptor {
                    label: Some("cacao_dummy"),
                    size: Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: TextureFormat::R16Float,
                    usage: TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                bevy::render::render_resource::TextureDataOrder::LayerMajor,
                &[0u8; 2],
            )
            .create_view(&TextureViewDescriptor::default());

        Self {
            layout,
            ao_pipeline,
            denoise_pipeline,
            upsample_pipeline,
            dummy,
        }
    }
}

#[derive(Component)]
pub(crate) struct CacaoViewResources {
    pub(crate) full_size: UVec2,
    pub(crate) ao_size: UVec2,
    pub(crate) half_resolution: bool,
    pub(crate) final_output: CachedTexture,
    raw: CachedTexture,
    denoised: CachedTexture,
    uniform: Buffer,
}

#[derive(Component)]
struct CacaoBindGroups {
    ao: BindGroup,
    denoise: BindGroup,
    upsample: Option<BindGroup>,
}

fn create_uniform(render_device: &RenderDevice, value: &CacaoUniform) -> Buffer {
    let mut buffer = bevy::render::render_resource::encase::UniformBuffer::new(Vec::new());
    buffer.write(value).expect("CACAO uniform must be valid");
    render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("cacao_uniform"),
        contents: buffer.as_ref(),
        usage: BufferUsages::UNIFORM,
    })
}

#[allow(clippy::type_complexity)]
fn extract_cacao(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, &Camera, &Cacao, &Msaa), With<bevy::camera::Camera3d>>>,
    mut previous: Local<Vec<Entity>>,
) {
    let mut current = Vec::new();

    for (render_entity, camera, cacao, msaa) in &cameras {
        if !camera.is_active || *msaa != Msaa::Off || !cacao.enabled {
            continue;
        }

        current.push(render_entity);
        commands.entity(render_entity).insert(CacaoRenderSettings {
            radius: cacao.radius.max(0.01),
            strength: cacao.strength.clamp(0.0, 1.0),
            quality: cacao.quality,
            half_resolution: cacao.half_resolution,
        });
    }

    for entity in previous.drain(..) {
        if !current.contains(&entity) {
            commands
                .entity(entity)
                .remove::<(CacaoRenderSettings, CacaoViewResources, CacaoBindGroups)>();
        }
    }

    *previous = current;
}

fn prepare_cacao_resources(
    mut commands: Commands,
    mut texture_cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    mut frame: Local<u32>,
    views: Query<(
        Entity,
        &CacaoRenderSettings,
        &ExtractedCamera,
        &ExtractedView,
    )>,
) {
    *frame = frame.wrapping_add(1);

    for (entity, settings, camera, view) in &views {
        let Some(size) = camera.physical_viewport_size else {
            continue;
        };
        if size.x == 0 || size.y == 0 {
            continue;
        }

        let scale = if settings.half_resolution { 2 } else { 1 };
        let ao_size = UVec2::new((size.x / scale).max(1), (size.y / scale).max(1));

        let raw = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("cacao_raw_ao"),
                size: Extent3d {
                    width: ao_size.x,
                    height: ao_size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::R16Float,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let denoised = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("cacao_denoised_ao"),
                size: Extent3d {
                    width: ao_size.x,
                    height: ao_size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::R16Float,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let final_output = if settings.half_resolution {
            texture_cache.get(
                &render_device,
                TextureDescriptor {
                    label: Some("cacao_full_ao"),
                    size: Extent3d {
                        width: size.x,
                        height: size.y,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format: TextureFormat::R16Float,
                    usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
        } else {
            denoised.clone()
        };

        let clip = view.clip_from_view;
        let inv_projection = clip.inverse();
        let view_from_world = view.world_from_view.to_matrix().inverse();
        let proj_scale = clip.y_axis.y * size.y as f32 * 0.5;
        let is_perspective = clip.w_axis.w == 0.0;

        let uniform = create_uniform(
            &render_device,
            &CacaoUniform {
                inv_projection,
                view_from_world,
                full_resolution: size,
                ao_resolution: ao_size,
                radius: settings.radius,
                strength: settings.strength,
                proj_scale,
                bias: 0.0,
                denoise_depth_scale: 1.0 / (settings.radius * 0.15).max(0.01),
                quality: match settings.quality {
                    CacaoQuality::Low => 0,
                    CacaoQuality::Medium => 1,
                    CacaoQuality::High => 2,
                    CacaoQuality::Ultra => 3,
                },
                half_res: u32::from(settings.half_resolution),
                is_perspective: u32::from(is_perspective),
                frame: *frame,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            },
        );

        commands.entity(entity).insert(CacaoViewResources {
            full_size: size,
            ao_size,
            half_resolution: settings.half_resolution,
            final_output,
            raw,
            denoised,
            uniform,
        });
    }
}

fn prepare_cacao_bind_groups(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipelines: Res<CacaoPipelines>,
    pipeline_cache: Res<PipelineCache>,
    views: Query<(Entity, &CacaoViewResources, &ViewPrepassTextures)>,
) {
    for (entity, resources, prepass) in &views {
        let Some(depth_view) = prepass.depth_only_view() else {
            continue;
        };
        let Some(normal_view) = prepass.normal_view() else {
            continue;
        };

        let layout = pipeline_cache.get_bind_group_layout(&pipelines.layout);
        let dummy = &pipelines.dummy;

        let ao = render_device.create_bind_group(
            "cacao_ao_bind_group",
            &layout,
            &BindGroupEntries::sequential((
                depth_view,
                normal_view,
                dummy,
                dummy,
                &resources.raw.default_view,
                resources.uniform.as_entire_binding(),
            )),
        );
        let denoise = render_device.create_bind_group(
            "cacao_denoise_bind_group",
            &layout,
            &BindGroupEntries::sequential((
                depth_view,
                normal_view,
                &resources.raw.default_view,
                dummy,
                &resources.denoised.default_view,
                resources.uniform.as_entire_binding(),
            )),
        );
        let upsample = resources.half_resolution.then(|| {
            render_device.create_bind_group(
                "cacao_upsample_bind_group",
                &layout,
                &BindGroupEntries::sequential((
                    depth_view,
                    normal_view,
                    dummy,
                    &resources.denoised.default_view,
                    &resources.final_output.default_view,
                    resources.uniform.as_entire_binding(),
                )),
            )
        });

        commands.entity(entity).insert(CacaoBindGroups {
            ao,
            denoise,
            upsample,
        });
    }
}

fn cacao_dispatch(
    view: ViewQuery<(&CacaoViewResources, &CacaoBindGroups)>,
    pipelines: Res<CacaoPipelines>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (resources, bind_groups) = view.into_inner();

    let Some(ao_pipeline) = pipeline_cache.get_compute_pipeline(pipelines.ao_pipeline) else {
        return;
    };
    let Some(denoise_pipeline) = pipeline_cache.get_compute_pipeline(pipelines.denoise_pipeline)
    else {
        return;
    };

    let ao_size = resources.ao_size;
    let full_size = resources.full_size;
    let upsample = bind_groups.upsample.as_ref().and_then(|bind_group| {
        pipeline_cache
            .get_compute_pipeline(pipelines.upsample_pipeline)
            .map(|pipeline| (bind_group, pipeline))
    });

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let time_span = diagnostics.time_span(ctx.command_encoder(), "cacao");

    {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("cacao_ao"),
                timestamp_writes: None,
            });
        pass.set_pipeline(ao_pipeline);
        pass.set_bind_group(0, &bind_groups.ao, &[]);
        pass.dispatch_workgroups(ao_size.x.div_ceil(8), ao_size.y.div_ceil(8), 1);
    }

    {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("cacao_denoise"),
                timestamp_writes: None,
            });
        pass.set_pipeline(denoise_pipeline);
        pass.set_bind_group(0, &bind_groups.denoise, &[]);
        pass.dispatch_workgroups(ao_size.x.div_ceil(8), ao_size.y.div_ceil(8), 1);
    }

    if let Some((upsample_bind_group, upsample_pipeline)) = upsample {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("cacao_upsample"),
                timestamp_writes: None,
            });
        pass.set_pipeline(upsample_pipeline);
        pass.set_bind_group(0, upsample_bind_group, &[]);
        pass.dispatch_workgroups(full_size.x.div_ceil(8), full_size.y.div_ceil(8), 1);
    }

    time_span.end(ctx.command_encoder());
}

pub(crate) fn register(app: &mut App) {
    embedded_asset!(app, "shaders/cacao.wgsl");

    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };

    render_app
        .init_gpu_resource::<CacaoPipelines>()
        .add_systems(ExtractSchedule, extract_cacao)
        .add_systems(
            Render,
            (
                prepare_cacao_resources.in_set(RenderSystems::PrepareResources),
                prepare_cacao_bind_groups.in_set(RenderSystems::PrepareBindGroups),
            ),
        )
        .configure_sets(
            Core3d,
            CacaoSet
                .after(Core3dSystems::Prepass)
                .before(Core3dSystems::MainPass),
        )
        .add_systems(Core3d, cacao_dispatch.in_set(CacaoSet));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cacao_shader_parses_and_validates() {
        let source = include_str!("shaders/cacao.wgsl");
        let module = naga::front::wgsl::parse_str(source).expect("CACAO WGSL must parse");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("CACAO WGSL must pass validation");
    }

    #[test]
    fn quality_tables_are_monotonic() {
        for pair in CacaoQuality::ALL.windows(2) {
            assert!(pair[0].slice_count() <= pair[1].slice_count());
            assert!(pair[0].step_count() <= pair[1].step_count());
        }
    }
}
