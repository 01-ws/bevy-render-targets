//! Ray-traced ambient occlusion: the reference the screen-space techniques
//! are measured against.
//!
//! `BISTRO_AO_REFERENCE=1` replaces the ambient occlusion in the picture with
//! one traced against the scene's triangles (see `ao_reference.wesl`). It uses
//! the acceleration structure Solari builds, so it runs where Solari can
//! (ray queries), and it uses the texture CORTAO's occlusion goes through, so
//! the AO technique has to be CORTAO (the demo's default). The rays are as
//! long as CORTAO's radius.
//!
//! The result builds up while the camera stands still and the scene is
//! complete; a few hundred frames give a clean picture. This is a measuring
//! tool, not a technique to play with: it is not in the menus.

use bevy::{
    asset::{embedded_asset, load_embedded_asset},
    core_pipeline::{
        prepass::ViewPrepassTextures,
        schedule::{Core3d, Core3dSystems},
    },
    image::ToExtents,
    pbr::ScreenSpaceAmbientOcclusionResources,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        camera::ExtractedCamera,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_resource::{
            BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
            BufferInitDescriptor, BufferUsages, CachedComputePipelineId, ComputePassDescriptor,
            ComputePipelineDescriptor, PipelineCache, ShaderStages, ShaderType,
            StorageTextureAccess, TextureDescriptor, TextureDimension, TextureFormat,
            TextureSampleType, TextureUsages,
            binding_types::{texture_2d, texture_depth_2d, texture_storage_2d, uniform_buffer},
            encase::UniformBuffer,
        },
        renderer::{RenderContext, RenderDevice, ViewQuery},
        texture::{CachedTexture, TextureCache},
        view::{ExtractedView, ViewUniform, ViewUniformOffset, ViewUniforms},
    },
    solari::scene::{RaytracingMesh3d, RaytracingSceneBindings},
};
use bevy_cortao::Cortao;
use bevy_render_targets::{AmbientBridgeSet, SolariSceneRules};

/// Rays per pixel and frame.
const RAYS: u32 = 4;
/// Frames the scene has to stay as it is before the average starts: meshes
/// reach the acceleration structure some frames after they were handed over.
const SETTLE_FRAMES: u32 = 90;

/// On the camera: its ambient occlusion is traced.
#[derive(Component, Clone, Copy, ExtractComponent)]
#[extract_app(RenderApp)]
struct AoReference {
    /// Length of the rays, in metres.
    radius: f32,
}

pub(crate) struct AoReferencePlugin;

impl Plugin for AoReferencePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "ao_reference.wesl");
        app.add_plugins(ExtractComponentPlugin::<AoReference>::default())
            // The whole scene, cut-out foliage included (the shader tests the
            // alpha itself), with rasterised lighting.
            .insert_resource(SolariSceneRules {
                masked_block_rays: true,
                keep_without_camera: true,
            })
            .add_systems(Update, follow_cortao);
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<SceneSize>()
            .add_systems(ExtractSchedule, extract_scene_size)
            .add_systems(
                Render,
                prepare_accumulation.in_set(RenderSystems::PrepareResources),
            )
            .add_systems(
                Core3d,
                ao_reference
                    .after(AmbientBridgeSet)
                    .before(Core3dSystems::MainPass),
            );
    }
}

/// The rays are as long as CORTAO's radius, whatever its slider says.
fn follow_cortao(
    mut commands: Commands,
    mut cameras: Query<(Entity, &Cortao, Option<&mut AoReference>), crate::MainView>,
) {
    for (entity, cortao, reference) in &mut cameras {
        match reference {
            Some(mut reference) if reference.radius != cortao.max_radius => {
                reference.radius = cortao.max_radius;
            }
            Some(_) => {}
            None => {
                commands.entity(entity).insert(AoReference {
                    radius: cortao.max_radius,
                });
            }
        }
    }
}

/// How many meshes the raytraced scene has.
#[derive(Resource, Default)]
struct SceneSize(u32);

fn extract_scene_size(
    meshes: Extract<Query<(), With<RaytracingMesh3d>>>,
    mut size: ResMut<SceneSize>,
) {
    size.0 = meshes.iter().count() as u32;
}

/// The average so far.
#[derive(Component)]
struct Accumulation(CachedTexture);

fn prepare_accumulation(
    mut commands: Commands,
    mut texture_cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    views: Query<(Entity, &ExtractedCamera), With<AoReference>>,
) {
    for (entity, camera) in &views {
        let Some(size) = camera.physical_viewport_size else {
            continue;
        };
        let texture = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("ao_reference_accumulation"),
                size: size.to_extents(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::R32Float,
                usage: TextureUsages::STORAGE_BINDING,
                view_formats: &[],
            },
        );
        commands.entity(entity).insert(Accumulation(texture));
    }
}

#[derive(ShaderType)]
struct Params {
    radius: f32,
    frames: f32,
    seed: u32,
    rays: u32,
}

struct ReferencePipeline {
    /// The format of the occlusion texture it writes.
    format: TextureFormat,
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

/// What the average was taken of.
#[derive(Default)]
struct History {
    view: Mat4,
    scene: u32,
    radius: f32,
    size: UVec2,
    /// Frames still to wait before the average starts.
    settle: u32,
    /// Frames in the average.
    frames: u32,
    tick: u32,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn ao_reference(
    view: ViewQuery<(
        &AoReference,
        &Accumulation,
        &ExtractedView,
        &ExtractedCamera,
        &ViewPrepassTextures,
        &ScreenSpaceAmbientOcclusionResources,
        &ViewUniformOffset,
    )>,
    scene: Option<Res<RaytracingSceneBindings>>,
    scene_size: Res<SceneSize>,
    view_uniforms: Res<ViewUniforms>,
    pipeline_cache: Res<PipelineCache>,
    asset_server: Res<AssetServer>,
    render_device: Res<RenderDevice>,
    mut pipelines: Local<Vec<ReferencePipeline>>,
    mut history: Local<History>,
    mut ctx: RenderContext,
) {
    let (reference, accumulation, extracted, camera, prepass, ssao, view_offset) =
        view.into_inner();
    let Some(scene) = scene else {
        return;
    };
    let (Some(scene_bind_group), Some(depth), Some(normal), Some(view_binding), Some(size)) = (
        &scene.bind_group,
        prepass.depth_only_view(),
        prepass.normal_view(),
        view_uniforms.uniforms.binding(),
        camera.physical_viewport_size,
    ) else {
        return;
    };

    // Where the lighting reads the occlusion. With CORTAO selected this is
    // the bridge's texture, which a compute pass may write.
    let occlusion = &ssao.screen_space_ambient_occlusion_texture;
    let format = occlusion.texture.format();
    if !occlusion
        .texture
        .usage()
        .contains(TextureUsages::STORAGE_BINDING)
        || !matches!(format, TextureFormat::R16Float | TextureFormat::R32Float)
    {
        return;
    }

    // One pipeline per occlusion format, kept: the pipeline cache never drops
    // one, so queueing a new one at each change of format (CACAO and HBAO
    // write R16Float, Bevy's slot is R32Float where R16Float cannot be a
    // storage texture) only added to it.
    if !pipelines.iter().any(|made| made.format == format) {
        let layout = BindGroupLayoutDescriptor::new(
            "ao_reference_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_depth_2d(),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_storage_2d(TextureFormat::R32Float, StorageTextureAccess::ReadWrite),
                    texture_storage_2d(format, StorageTextureAccess::WriteOnly),
                    uniform_buffer::<ViewUniform>(true),
                    uniform_buffer::<Params>(false),
                ),
            ),
        );
        let id = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("ao_reference_pipeline".into()),
            layout: vec![scene.bind_group_layout.clone(), layout.clone()],
            shader: load_embedded_asset!(asset_server.as_ref(), "ao_reference.wesl"),
            shader_defs: if format == TextureFormat::R32Float {
                vec!["AO_R32".into()]
            } else {
                Vec::new()
            },
            ..default()
        });
        pipelines.push(ReferencePipeline { format, layout, id });
    }
    let Some(made) = pipelines.iter().find(|made| made.format == format) else {
        return;
    };
    let Some(compute) = pipeline_cache.get_compute_pipeline(made.id) else {
        return;
    };

    // The average is of one view of one scene.
    let view_matrix = extracted.world_from_view.to_matrix();
    if !view_matrix.abs_diff_eq(history.view, 1e-6)
        || scene_size.0 != history.scene
        || reference.radius != history.radius
        || size != history.size
    {
        history.view = view_matrix;
        history.scene = scene_size.0;
        history.radius = reference.radius;
        history.size = size;
        history.settle = SETTLE_FRAMES;
        history.frames = 0;
    }
    let frames = history.frames;
    if history.settle > 0 {
        history.settle -= 1;
    } else {
        history.frames += 1;
    }
    history.tick = history.tick.wrapping_add(1);

    let mut params = UniformBuffer::new(Vec::new());
    params
        .write(&Params {
            radius: reference.radius,
            frames: frames as f32,
            seed: history.tick,
            rays: RAYS,
        })
        .expect("the parameters fit their buffer");
    let params = render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some("ao_reference_params"),
        contents: params.as_ref(),
        usage: BufferUsages::UNIFORM,
    });

    let bind_group = render_device.create_bind_group(
        "ao_reference_bind_group",
        &pipeline_cache.get_bind_group_layout(&made.layout),
        &BindGroupEntries::sequential((
            depth,
            normal,
            &accumulation.0.default_view,
            &occlusion.default_view,
            view_binding,
            params.as_entire_binding(),
        )),
    );

    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("ao_reference"),
            timestamp_writes: None,
        });
    pass.set_pipeline(compute);
    pass.set_bind_group(0, scene_bind_group, &[]);
    pass.set_bind_group(1, &bind_group, &[view_offset.offset]);
    pass.dispatch_workgroups(size.x.div_ceil(8), size.y.div_ceil(8), 1);
}
