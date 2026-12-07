//! The guide buffers a denoiser of Solari's lighting reads.
//!
//! DLSS Ray Reconstruction and the MetalFX denoised scaler want to know the
//! surface behind every pixel:
//! diffuse albedo, specular albedo, normal and roughness. `bevy_solari` can
//! write them, but only compiles that with Bevy's own `dlss` feature
//! (`dlss_wgpu`); this crate binds NGX itself (`bevy_upscalers`), so it fills
//! [`RayReconstructionGuides`] from the deferred G-buffer with a compute pass
//! of its own, `shaders/solari_guides.wgsl`.
//!
//! What that pass cannot know is what a mirror shows: Solari's version also
//! follows mirror reflections and describes the reflected surface instead
//! (primary surface replacement). Here a mirror is described as the mirror,
//! and its reflection moves with the mirror's own motion vectors.

use bevy::{
    camera::MainPassResolutionOverride,
    core_pipeline::{prepass::ViewPrepassTextures, Core3d, Core3dSystems},
    prelude::*,
    render::{
        extract_component::ExtractComponentPlugin,
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        view::ExtractedView,
        Render, RenderApp, RenderSystems,
    },
    solari::prelude::SolariLighting,
};
use bevy_upscalers::{wgpu, FrameGenSystems, RayReconstruction, RayReconstructionGuides};

/// The pipeline of `shaders/solari_guides.wgsl`.
#[derive(Resource)]
struct GuidePipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

/// `Guides` of the shader, as WGSL lays it out: the matrix, the position at
/// byte 64, the size at byte 80.
const GUIDE_UNIFORM_SIZE: usize = 96;

#[allow(clippy::chunks_exact_to_as_chunks)]
fn guide_uniform(world_from_clip: Mat4, camera_position: Vec3, size: Vec2) -> [u8; 96] {
    let mut floats = [0.0_f32; GUIDE_UNIFORM_SIZE / 4];
    floats[..16].copy_from_slice(&world_from_clip.to_cols_array());
    floats[16..19].copy_from_slice(&camera_position.to_array());
    floats[20..22].copy_from_slice(&size.to_array());
    let mut bytes = [0; GUIDE_UNIFORM_SIZE];
    for (chunk, float) in bytes.chunks_exact_mut(4).zip(floats) {
        chunk.copy_from_slice(&float.to_le_bytes());
    }
    bytes
}

/// What a view's guide pass reads besides the G-buffer.
#[derive(Component)]
struct GuideUniformBuffer(wgpu::Buffer);

const SHADER: &str = include_str!("shaders/solari_guides.wgsl");

impl GuidePipeline {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("solari_guides"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let texture = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let storage = |format| wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("solari_guides"),
            entries: &[
                entry(0, texture(wgpu::TextureSampleType::Uint)),
                entry(1, texture(wgpu::TextureSampleType::Depth)),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(3, storage(RayReconstructionGuides::ALBEDO_FORMAT)),
                entry(4, storage(RayReconstructionGuides::ALBEDO_FORMAT)),
                entry(5, storage(RayReconstructionGuides::NORMAL_ROUGHNESS_FORMAT)),
                entry(6, storage(RayReconstructionGuides::ROUGHNESS_FORMAT)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("solari_guides"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("solari_guides"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("resolve_guides"),
            compilation_options: default(),
            cache: None,
        });
        Self { pipeline, layout }
    }
}

/// Keeps guide buffers of the right size on every view that Solari lights and
/// ray reconstruction denoises, and tells the pass where the camera is.
#[allow(clippy::type_complexity)]
fn prepare_guides(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline: Option<Res<GuidePipeline>>,
    wanted: Query<
        (
            Entity,
            &ExtractedView,
            Option<&MainPassResolutionOverride>,
            Option<&RayReconstructionGuides>,
            Option<&GuideUniformBuffer>,
        ),
        (With<RayReconstruction>, With<SolariLighting>),
    >,
    unwanted: Query<
        Entity,
        (
            With<RayReconstructionGuides>,
            Or<(Without<RayReconstruction>, Without<SolariLighting>)>,
        ),
    >,
) {
    for entity in &unwanted {
        commands
            .entity(entity)
            .remove::<(RayReconstructionGuides, GuideUniformBuffer)>();
    }
    if wanted.is_empty() {
        return;
    }
    let device = device.wgpu_device();
    if pipeline.is_none() {
        // The first camera that wants them pays for the pipeline.
        commands.insert_resource(GuidePipeline::new(device));
    }
    for (entity, view, resolution, guides, uniform) in &wanted {
        let size = resolution.map_or(view.viewport.zw(), |resolution| resolution.0);
        if size.min_element() == 0 {
            continue;
        }
        if guides.is_none_or(|guides| guides.size != size) {
            commands
                .entity(entity)
                .insert(RayReconstructionGuides::new(device, size));
        }
        let world_from_view = view.world_from_view.to_matrix();
        let data = guide_uniform(
            world_from_view * view.clip_from_view.inverse(),
            view.world_from_view.translation(),
            size.as_vec2(),
        );
        match uniform {
            Some(uniform) => queue.write_buffer(&uniform.0, 0, &data),
            None => {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("solari_guides"),
                    size: GUIDE_UNIFORM_SIZE as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&buffer, 0, &data);
                commands.entity(entity).insert(GuideUniformBuffer(buffer));
            }
        }
    }
}

/// Fills the guide buffers from this frame's G-buffer.
fn resolve_guides(
    view: ViewQuery<(
        &RayReconstructionGuides,
        &GuideUniformBuffer,
        &ViewPrepassTextures,
    )>,
    pipeline: Option<Res<GuidePipeline>>,
    mut ctx: RenderContext,
) {
    let (guides, uniform, prepass) = view.into_inner();
    let Some(pipeline) = pipeline else { return };
    let (Some(gbuffer), Some(depth)) = (prepass.deferred_view(), prepass.depth_only_view()) else {
        return;
    };
    if prepass.size.width < guides.size.x || prepass.size.height < guides.size.y {
        return;
    }
    let out = |texture: &wgpu::Texture| texture.create_view(&default());
    let (diffuse, specular, normal, roughness) = (
        out(&guides.diffuse_albedo),
        out(&guides.specular_albedo),
        out(&guides.normal_roughness),
        out(&guides.roughness),
    );
    let group = ctx
        .render_device()
        .wgpu_device()
        .create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("solari_guides"),
            layout: &pipeline.layout,
            entries: &[
                texture_entry(0, gbuffer),
                texture_entry(1, depth),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.0.as_entire_binding(),
                },
                texture_entry(3, &diffuse),
                texture_entry(4, &specular),
                texture_entry(5, &normal),
                texture_entry(6, &roughness),
            ],
        });
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("solari_guides"),
            timestamp_writes: None,
        });
    pass.set_pipeline(&pipeline.pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(guides.size.x.div_ceil(8), guides.size.y.div_ceil(8), 1);
}

fn texture_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

pub(crate) fn build(app: &mut App) {
    app.add_plugins(ExtractComponentPlugin::<RayReconstruction>::default());
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .add_systems(
            Render,
            prepare_guides.in_set(RenderSystems::PrepareResources),
        )
        .add_systems(
            Core3d,
            resolve_guides
                .after(Core3dSystems::Prepass)
                .before(FrameGenSystems::Upscale),
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_shader_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("the guide WGSL must parse");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("the guide WGSL must pass validation");
        let uniform = guide_uniform(
            Mat4::IDENTITY,
            Vec3::new(1.0, 2.0, 3.0),
            Vec2::new(4.0, 5.0),
        );
        let float = |at: usize| f32::from_le_bytes(uniform[at..at + 4].try_into().unwrap());
        assert_eq!([float(0), float(60)], [1.0, 1.0]);
        assert_eq!(
            [float(64), float(72), float(80), float(84)],
            [1.0, 3.0, 4.0, 5.0]
        );
    }
}
