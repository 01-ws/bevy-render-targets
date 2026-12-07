//! Horizon-based ambient occlusion (HBAO).
//!
//! An independent WGSL implementation of the algorithm published by Bavoil,
//! Sainz and Dimitrov ("Image-space horizon-based ambient occlusion",
//! SIGGRAPH 2008 Talks): for a number of screen directions around a pixel the
//! depth buffer is marched inside the projected radius, the highest elevation
//! found above the surface's tangent plane is the horizon, and the part of
//! the hemisphere below it is occluded, attenuated with distance. The
//! directions are rotated and the steps offset per pixel, and a depth-aware
//! blur in two separable passes removes that pattern.
//!
//! The only scene input is Bevy's reverse-Z depth prepass; the normal is
//! rebuilt from depth, as in the paper. The output goes through the same
//! ambient bridge as CORTAO and CACAO, so the technique can be selected at
//! run time without changing the PBR path.

use bevy::asset::{embedded_asset, load_embedded_asset};
use bevy::camera::Camera;
use bevy::core_pipeline::prepass::{DepthPrepass, ViewPrepassTextures};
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
    TextureUsages,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, Msaa};
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderSystems};

/// Largest screen radius, as a fraction of the viewport height: the same
/// limit as CACAO's. Close to the camera the world radius shrinks to it.
const MAX_SCREEN_RADIUS: f32 = 0.25;

/// The blur stops at depth steps of about `1 / BLUR_SHARPNESS` world units
/// (the value of the public reference sample, read in metres).
const BLUR_SHARPNESS: f32 = 40.0;

/// HBAO quality preset: how many directions are marched around a pixel and
/// how many steps are taken along each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum HbaoQuality {
    Low,
    Medium,
    /// 8 directions of 4 steps, the published reference setting.
    #[default]
    High,
    Ultra,
}

impl HbaoQuality {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
        }
    }

    /// Directions marched around a pixel.
    pub fn direction_count(self) -> u32 {
        match self {
            Self::Low => 4,
            Self::Medium => 6,
            Self::High | Self::Ultra => 8,
        }
    }

    /// Steps along each direction.
    pub fn step_count(self) -> u32 {
        match self {
            Self::Low | Self::Medium | Self::High => 4,
            Self::Ultra => 8,
        }
    }
}

/// HBAO settings attached to a camera.
///
/// Insert this component directly, or select [`crate::AoTechnique::Hbao`] and
/// let [`crate::RenderFeatures`] drive it. The selector updates `radius`,
/// `intensity`, `quality` and `half_resolution` from the matching
/// `RenderFeatures` values and leaves `bias` alone.
#[derive(Component, Clone, Debug, Reflect)]
#[reflect(Component, Default, Clone)]
#[require(DepthPrepass, Msaa = Msaa::Off)]
pub struct Hbao {
    /// World-space radius of the occlusion.
    pub radius: f32,
    /// Exponent on the visibility: `0.0` is no occlusion, `1.0` is the
    /// occlusion as computed, above it is darker. The public reference
    /// sample's default is `1.5`.
    pub intensity: f32,
    /// Sine of the elevation above the tangent plane below which nothing
    /// occludes, in `[0, 1)`. It hides the facets of coarsely tessellated
    /// curves at the cost of contact detail. `0.1` is about 6 degrees.
    pub bias: f32,
    /// Quality preset.
    pub quality: HbaoQuality,
    /// Compute the occlusion at half resolution and upsample it to the
    /// viewport.
    pub half_resolution: bool,
    /// Whether this camera should run HBAO.
    pub enabled: bool,
}

impl Default for Hbao {
    fn default() -> Self {
        Self {
            radius: 0.75,
            intensity: 1.5,
            bias: 0.1,
            quality: HbaoQuality::High,
            half_resolution: true,
            enabled: true,
        }
    }
}

/// Render-graph set for the HBAO dispatches.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HbaoSet;

#[derive(Component, Clone)]
pub(crate) struct HbaoRenderSettings {
    radius: f32,
    intensity: f32,
    bias: f32,
    quality: HbaoQuality,
    half_resolution: bool,
}

#[derive(ShaderType, Clone, Copy)]
struct HbaoUniform {
    inv_projection: Mat4,
    full_resolution: UVec2,
    ao_resolution: UVec2,
    radius: f32,
    intensity: f32,
    proj_scale: f32,
    max_radius_px: f32,
    sin_bias: f32,
    blur_sharpness: f32,
    directions: u32,
    steps: u32,
    scale: u32,
    is_perspective: u32,
}

#[derive(Resource)]
struct HbaoPipelines {
    layout: BindGroupLayoutDescriptor,
    ao_pipeline: CachedComputePipelineId,
    blur_x_pipeline: CachedComputePipelineId,
    blur_y_pipeline: CachedComputePipelineId,
    upsample_pipeline: CachedComputePipelineId,
}

impl FromWorld for HbaoPipelines {
    fn from_world(world: &mut World) -> Self {
        let shader = load_embedded_asset!(world, "shaders/hbao.wgsl");
        let pipeline_cache = world.resource::<PipelineCache>();

        let layout = BindGroupLayoutDescriptor::new(
            "hbao_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_depth_2d(),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_storage_2d(TextureFormat::R16Float, StorageTextureAccess::WriteOnly),
                    uniform_buffer::<HbaoUniform>(false),
                ),
            ),
        );

        let queue = |label: &'static str, entry_point: &'static str| {
            pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some(label.into()),
                layout: vec![layout.clone()],
                shader: shader.clone(),
                entry_point: Some(entry_point.into()),
                ..default()
            })
        };

        Self {
            ao_pipeline: queue("hbao_ao_pipeline", "hbao_ao"),
            blur_x_pipeline: queue("hbao_blur_x_pipeline", "hbao_blur_x"),
            blur_y_pipeline: queue("hbao_blur_y_pipeline", "hbao_blur_y"),
            upsample_pipeline: queue("hbao_upsample_pipeline", "hbao_upsample"),
            layout,
        }
    }
}

#[derive(Component)]
pub(crate) struct HbaoViewResources {
    full_size: UVec2,
    ao_size: UVec2,
    half_resolution: bool,
    /// Viewport-sized visibility, what the ambient bridge hands to PBR.
    pub(crate) final_output: CachedTexture,
    /// The raw occlusion, and after the second blur pass the visibility.
    occlusion: CachedTexture,
    /// The occlusion after the first blur pass.
    blurred_x: CachedTexture,
    uniform: Buffer,
}

#[derive(Component)]
struct HbaoBindGroups {
    ao: BindGroup,
    blur_x: BindGroup,
    blur_y: BindGroup,
    upsample: Option<BindGroup>,
}

fn create_uniform(render_device: &RenderDevice, value: &HbaoUniform) -> Buffer {
    let mut buffer = bevy::render::render_resource::encase::UniformBuffer::new(Vec::new());
    buffer.write(value).expect("HBAO uniform must be valid");
    render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("hbao_uniform"),
        contents: buffer.as_ref(),
        usage: BufferUsages::UNIFORM,
    })
}

#[allow(clippy::type_complexity)]
fn extract_hbao(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, &Camera, &Hbao, &Msaa), With<bevy::camera::Camera3d>>>,
    mut previous: Local<Vec<Entity>>,
) {
    let mut current = Vec::new();

    for (render_entity, camera, hbao, msaa) in &cameras {
        if !camera.is_active || *msaa != Msaa::Off || !hbao.enabled {
            continue;
        }

        current.push(render_entity);
        commands.entity(render_entity).insert(HbaoRenderSettings {
            radius: hbao.radius.max(0.01),
            intensity: hbao.intensity.max(0.0),
            bias: hbao.bias.clamp(0.0, 0.95),
            quality: hbao.quality,
            half_resolution: hbao.half_resolution,
        });
    }

    for entity in previous.drain(..) {
        if !current.contains(&entity) {
            commands
                .entity(entity)
                .remove::<(HbaoRenderSettings, HbaoViewResources, HbaoBindGroups)>();
        }
    }

    *previous = current;
}

fn prepare_hbao_resources(
    mut commands: Commands,
    mut texture_cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    views: Query<(
        Entity,
        &HbaoRenderSettings,
        &ExtractedCamera,
        &ExtractedView,
    )>,
) {
    for (entity, settings, camera, view) in &views {
        let Some(size) = camera.physical_viewport_size else {
            continue;
        };
        if size.x == 0 || size.y == 0 {
            continue;
        }

        let scale = if settings.half_resolution { 2 } else { 1 };
        let ao_size = UVec2::new((size.x / scale).max(1), (size.y / scale).max(1));

        let mut texture = |label: &'static str, size: UVec2| {
            texture_cache.get(
                &render_device,
                TextureDescriptor {
                    label: Some(label),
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
        };
        let occlusion = texture("hbao_occlusion", ao_size);
        let blurred_x = texture("hbao_blurred_x", ao_size);
        let final_output = if settings.half_resolution {
            texture("hbao_full_ao", size)
        } else {
            occlusion.clone()
        };

        let clip = view.clip_from_view;
        let uniform = create_uniform(
            &render_device,
            &HbaoUniform {
                inv_projection: clip.inverse(),
                full_resolution: size,
                ao_resolution: ao_size,
                radius: settings.radius,
                intensity: settings.intensity,
                proj_scale: clip.y_axis.y * size.y as f32 * 0.5,
                max_radius_px: size.y as f32 * MAX_SCREEN_RADIUS,
                sin_bias: settings.bias,
                blur_sharpness: BLUR_SHARPNESS,
                directions: settings.quality.direction_count(),
                steps: settings.quality.step_count(),
                scale,
                is_perspective: u32::from(clip.w_axis.w == 0.0),
            },
        );

        commands.entity(entity).insert(HbaoViewResources {
            full_size: size,
            ao_size,
            half_resolution: settings.half_resolution,
            final_output,
            occlusion,
            blurred_x,
            uniform,
        });
    }
}

fn prepare_hbao_bind_groups(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipelines: Res<HbaoPipelines>,
    pipeline_cache: Res<PipelineCache>,
    views: Query<(Entity, &HbaoViewResources, &ViewPrepassTextures)>,
) {
    for (entity, resources, prepass) in &views {
        let Some(depth_view) = prepass.depth_only_view() else {
            continue;
        };

        let layout = pipeline_cache.get_bind_group_layout(&pipelines.layout);
        let bind_group = |label: &'static str, input: &CachedTexture, output: &CachedTexture| {
            render_device.create_bind_group(
                label,
                &layout,
                &BindGroupEntries::sequential((
                    depth_view,
                    &input.default_view,
                    &output.default_view,
                    resources.uniform.as_entire_binding(),
                )),
            )
        };

        // The first pass reads no occlusion; the texture it does not write
        // fills the slot.
        let ao = bind_group(
            "hbao_ao_bind_group",
            &resources.blurred_x,
            &resources.occlusion,
        );
        let blur_x = bind_group(
            "hbao_blur_x_bind_group",
            &resources.occlusion,
            &resources.blurred_x,
        );
        let blur_y = bind_group(
            "hbao_blur_y_bind_group",
            &resources.blurred_x,
            &resources.occlusion,
        );
        let upsample = resources.half_resolution.then(|| {
            bind_group(
                "hbao_upsample_bind_group",
                &resources.occlusion,
                &resources.final_output,
            )
        });

        commands.entity(entity).insert(HbaoBindGroups {
            ao,
            blur_x,
            blur_y,
            upsample,
        });
    }
}

fn hbao_dispatch(
    view: ViewQuery<(&HbaoViewResources, &HbaoBindGroups)>,
    pipelines: Res<HbaoPipelines>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (resources, bind_groups) = view.into_inner();

    let (Some(ao_pipeline), Some(blur_x_pipeline), Some(blur_y_pipeline)) = (
        pipeline_cache.get_compute_pipeline(pipelines.ao_pipeline),
        pipeline_cache.get_compute_pipeline(pipelines.blur_x_pipeline),
        pipeline_cache.get_compute_pipeline(pipelines.blur_y_pipeline),
    ) else {
        return;
    };
    // At half resolution the bridge hands PBR the upsampled texture, so
    // nothing runs until that pipeline is there as well.
    let upsample = match &bind_groups.upsample {
        Some(bind_group) => {
            let Some(pipeline) = pipeline_cache.get_compute_pipeline(pipelines.upsample_pipeline)
            else {
                return;
            };
            Some((bind_group, pipeline))
        }
        None => None,
    };

    let ao_size = resources.ao_size;
    let full_size = resources.full_size;

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let time_span = diagnostics.time_span(ctx.command_encoder(), "hbao");

    let passes = [
        ("hbao_ao", ao_pipeline, &bind_groups.ao, ao_size),
        ("hbao_blur_x", blur_x_pipeline, &bind_groups.blur_x, ao_size),
        ("hbao_blur_y", blur_y_pipeline, &bind_groups.blur_y, ao_size),
    ];
    let upsample_pass =
        upsample.map(|(bind_group, pipeline)| ("hbao_upsample", pipeline, bind_group, full_size));

    for (label, pipeline, bind_group, size) in passes.into_iter().chain(upsample_pass) {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some(label),
                timestamp_writes: None,
            });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.dispatch_workgroups(size.x.div_ceil(8), size.y.div_ceil(8), 1);
    }

    time_span.end(ctx.command_encoder());
}

pub(crate) fn register(app: &mut App) {
    embedded_asset!(app, "shaders/hbao.wgsl");

    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };

    render_app
        .init_gpu_resource::<HbaoPipelines>()
        .add_systems(ExtractSchedule, extract_hbao)
        .add_systems(
            Render,
            (
                prepare_hbao_resources.in_set(RenderSystems::PrepareResources),
                prepare_hbao_bind_groups.in_set(RenderSystems::PrepareBindGroups),
            ),
        )
        .configure_sets(
            Core3d,
            HbaoSet
                .after(Core3dSystems::Prepass)
                .before(Core3dSystems::MainPass),
        )
        .add_systems(Core3d, hbao_dispatch.in_set(HbaoSet));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hbao_shader_parses_and_validates() {
        let source = include_str!("shaders/hbao.wgsl");
        let module = naga::front::wgsl::parse_str(source).expect("HBAO WGSL must parse");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("HBAO WGSL must pass validation");
    }

    #[test]
    fn the_uniform_has_the_size_the_shader_declares() {
        let source = include_str!("shaders/hbao.wgsl");
        let module = naga::front::wgsl::parse_str(source).expect("HBAO WGSL must parse");
        let (_, params) = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Params"))
            .expect("the shader declares Params");
        let naga::TypeInner::Struct { span, .. } = params.inner else {
            panic!("Params is a struct");
        };
        assert_eq!(u64::from(span), HbaoUniform::min_size().get());
    }

    #[test]
    fn quality_tables_are_monotonic() {
        for pair in HbaoQuality::ALL.windows(2) {
            assert!(pair[0].direction_count() <= pair[1].direction_count());
            assert!(pair[0].step_count() <= pair[1].step_count());
        }
        // The default is the published reference setting.
        assert_eq!(HbaoQuality::default().direction_count(), 8);
        assert_eq!(HbaoQuality::default().step_count(), 4);
    }
}
