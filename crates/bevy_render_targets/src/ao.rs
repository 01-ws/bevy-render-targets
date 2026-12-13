//! Ambient-only AO bridge.
//!
//! Bevy's PBR shader reads AO from a view-level texture when a
//! `ScreenSpaceAmbientOcclusion` component is present. This module keeps that
//! binding alive but replaces the texture with CORTAO's filtered occlusion,
//! unpacked from `R32Uint` into the float format Bevy's SSAO slot expects.
//! CACAO and HBAO write a float texture themselves, which is put in the slot
//! as it is.
//!
//! This is intentionally isolated in `bevy_render_targets`; `bevy_cortao` stays
//! focused on the CORTAO algorithm.

use bevy::asset::load_embedded_asset;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::schedule::SystemSet;
use bevy::pbr::{ScreenSpaceAmbientOcclusionResources, SsaoPipelineId};
use bevy::prelude::*;
use bevy::render::render_resource::{
    binding_types::{texture_2d, texture_storage_2d},
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor, Extent3d,
    PipelineCache, ShaderStages, StorageTextureAccess, TextureDescriptor, TextureDimension,
    TextureFormat, TextureSampleType, TextureUsages,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::TextureCache;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy_cortao::{CortaoSystems, CortaoViewResources};

use crate::{AoTechnique, RenderFeatures, RendererCapabilities};

use crate::cacao::CacaoViewResources;
use crate::hbao::HbaoViewResources;

/// Render-graph set for the ambient-only unpack pass.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct AmbientBridgeSet;

/// Marker extracted for cameras using CORTAO's ambient-only path.
#[derive(Component)]
pub struct CortaoAmbientBridge;

/// Marker extracted for cameras using CACAO's ambient-only path.
#[derive(Component)]
pub struct CacaoAmbientBridge;

/// Marker extracted for cameras using HBAO's ambient-only path.
#[derive(Component)]
pub struct HbaoAmbientBridge;

#[derive(Resource)]
pub(crate) struct AmbientBridgePipelines {
    r16_layout: BindGroupLayoutDescriptor,
    r32_layout: BindGroupLayoutDescriptor,
    r16_pipeline: CachedComputePipelineId,
    r32_pipeline: CachedComputePipelineId,
}

impl FromWorld for AmbientBridgePipelines {
    fn from_world(world: &mut World) -> Self {
        let r16_shader = load_embedded_asset!(world, "shaders/ao_unpack_r16.wgsl");
        let r32_shader = load_embedded_asset!(world, "shaders/ao_unpack_r32.wgsl");

        let r16_layout = BindGroupLayoutDescriptor::new(
            "cortao_ambient_bridge_r16_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_2d(TextureSampleType::Uint),
                    texture_storage_2d(TextureFormat::R16Float, StorageTextureAccess::WriteOnly),
                ),
            ),
        );
        let r32_layout = BindGroupLayoutDescriptor::new(
            "cortao_ambient_bridge_r32_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_2d(TextureSampleType::Uint),
                    texture_storage_2d(TextureFormat::R32Float, StorageTextureAccess::WriteOnly),
                ),
            ),
        );

        let pipeline_cache = world.resource::<PipelineCache>();
        let r16_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cortao_ambient_bridge_r16".into()),
            layout: vec![r16_layout.clone()],
            shader: r16_shader,
            ..default()
        });
        let r32_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cortao_ambient_bridge_r32".into()),
            layout: vec![r32_layout.clone()],
            shader: r32_shader,
            ..default()
        });

        Self {
            r16_layout,
            r32_layout,
            r16_pipeline,
            r32_pipeline,
        }
    }
}

#[derive(Component)]
pub(crate) struct AmbientBridgeResources {
    bind_group: BindGroup,
    size: UVec2,
    pipeline: CachedComputePipelineId,
}

pub(crate) fn extract_ao_technique(
    mut commands: Commands,
    capabilities: Extract<Option<Res<RendererCapabilities>>>,
    cameras: Extract<Query<(RenderEntity, &RenderFeatures)>>,
    mut previous: Local<Vec<Entity>>,
) {
    let capabilities = capabilities.as_deref().copied().unwrap_or_default();
    let mut current = Vec::new();

    for (render_entity, features) in &cameras {
        let entity = render_entity;
        // The technique that runs, not the one selected: under Solari none
        // does, and a bridge left in place would keep CORTAO's textures
        // alive and dispatch every frame.
        let ao = crate::running_ao(features.ao, features.lighting, &capabilities);
        if ao == AoTechnique::Cortao {
            current.push(entity);
            commands.entity(entity).insert(CortaoAmbientBridge);
        } else {
            commands.entity(entity).remove::<CortaoAmbientBridge>();
        }

        if ao == AoTechnique::Cacao {
            commands.entity(entity).insert(CacaoAmbientBridge);
        } else {
            commands.entity(entity).remove::<CacaoAmbientBridge>();
        }

        if ao == AoTechnique::Hbao {
            commands.entity(entity).insert(HbaoAmbientBridge);
        } else {
            commands.entity(entity).remove::<HbaoAmbientBridge>();
        }
    }

    for entity in previous.drain(..) {
        // A camera that was despawned (a scene change makes a new one) took
        // its render entity with it: there is nothing left to take off.
        if current.contains(&entity) {
            continue;
        }
        if let Ok(mut entity) = commands.get_entity(entity) {
            entity.try_remove::<(CortaoAmbientBridge, AmbientBridgeResources)>();
        }
    }

    *previous = current;
}

#[allow(clippy::type_complexity)]
pub(crate) fn prepare_ambient_bridge(
    mut commands: Commands,
    mut texture_cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    pipelines: Res<AmbientBridgePipelines>,
    pipeline_cache: Res<PipelineCache>,
    mut views: Query<(
        Entity,
        &CortaoViewResources,
        &mut ScreenSpaceAmbientOcclusionResources,
        &CortaoAmbientBridge,
    )>,
) {
    for (entity, resources, mut ssao, _) in &mut views {
        let format = ssao.screen_space_ambient_occlusion_texture.texture.format();
        let (layout, pipeline) = match format {
            TextureFormat::R16Float => (&pipelines.r16_layout, pipelines.r16_pipeline),
            TextureFormat::R32Float => (&pipelines.r32_layout, pipelines.r32_pipeline),
            _ => continue,
        };

        let size = resources.size;
        let float_ao = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("cortao_ambient_ao"),
                size: Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );

        let bind_group = render_device.create_bind_group(
            "cortao_ambient_bridge_bind_group",
            &pipeline_cache.get_bind_group_layout(layout),
            &BindGroupEntries::sequential((
                &resources.filtered_output.default_view,
                &float_ao.default_view,
            )),
        );

        // PBR reads this field when the SSAO component is present.
        ssao.screen_space_ambient_occlusion_texture = float_ao;

        commands.entity(entity).insert(AmbientBridgeResources {
            bind_group,
            size,
            pipeline,
        });
    }
}

/// Takes the bridge off views where CORTAO no longer runs (the camera is
/// inactive, has MSAA, or CORTAO was switched off under it). Its bind group
/// holds CORTAO's filtered output and the float copy: left in place, they
/// stay allocated and the copy is dispatched every frame.
#[allow(clippy::type_complexity)]
pub(crate) fn drop_stale_ambient_bridge(
    mut commands: Commands,
    views: Query<
        Entity,
        (
            With<AmbientBridgeResources>,
            Or<(
                Without<CortaoAmbientBridge>,
                Without<CortaoViewResources>,
                Without<ScreenSpaceAmbientOcclusionResources>,
            )>,
        ),
    >,
) {
    for entity in &views {
        commands.entity(entity).remove::<AmbientBridgeResources>();
    }
}

/// The CACAO output is already a float AO texture, so the bridge only needs to
/// swap it into Bevy's SSAO slot.
#[allow(clippy::type_complexity)]
pub(crate) fn prepare_cacao_ambient_bridge(
    mut views: Query<(
        &CacaoViewResources,
        &mut ScreenSpaceAmbientOcclusionResources,
        &CacaoAmbientBridge,
    )>,
) {
    for (resources, mut ssao, _) in &mut views {
        ssao.screen_space_ambient_occlusion_texture = resources.final_output.clone();
    }
}

/// HBAO's output is a float AO texture as well.
#[allow(clippy::type_complexity)]
pub(crate) fn prepare_hbao_ambient_bridge(
    mut views: Query<(
        &HbaoViewResources,
        &mut ScreenSpaceAmbientOcclusionResources,
        &HbaoAmbientBridge,
    )>,
) {
    for (resources, mut ssao, _) in &mut views {
        ssao.screen_space_ambient_occlusion_texture = resources.final_output.clone();
    }
}

/// Removes Bevy's SSAO pipeline id for bridge views so its dispatch is skipped.
///
/// `Commands` are flushed at the end of the `Render` schedule, which is after
/// `Core3d`, so this has to be an exclusive system to take effect for the
/// current frame. `prepare_ssao_pipelines` re-adds the id every frame.
fn disable_builtin_ssao(world: &mut World) {
    let mut query = world.query_filtered::<Entity, (
        Or<(
            With<CortaoAmbientBridge>,
            With<CacaoAmbientBridge>,
            With<HbaoAmbientBridge>,
        )>,
        With<SsaoPipelineId>,
    )>();
    let entities: Vec<Entity> = query.iter(world).collect();
    for entity in entities {
        world.entity_mut(entity).remove::<SsaoPipelineId>();
    }
}

pub(crate) fn ambient_bridge_dispatch(
    view: ViewQuery<(&AmbientBridgeResources,)>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (resources,) = view.into_inner();
    let Some(pipeline) = pipeline_cache.get_compute_pipeline(resources.pipeline) else {
        return;
    };

    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("cortao_ambient_bridge"),
            timestamp_writes: None,
        });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &resources.bind_group, &[]);
    pass.dispatch_workgroups(
        resources.size.x.div_ceil(8),
        resources.size.y.div_ceil(8),
        1,
    );
}

pub(crate) fn register(app: &mut App) {
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app
            .add_systems(ExtractSchedule, extract_ao_technique)
            .add_systems(
                Render,
                (
                    prepare_ambient_bridge
                        .in_set(RenderSystems::PrepareBindGroups)
                        .before(bevy::pbr::prepare_mesh_view_bind_groups),
                    prepare_cacao_ambient_bridge
                        .in_set(RenderSystems::PrepareBindGroups)
                        .before(bevy::pbr::prepare_mesh_view_bind_groups),
                    prepare_hbao_ambient_bridge
                        .in_set(RenderSystems::PrepareBindGroups)
                        .before(bevy::pbr::prepare_mesh_view_bind_groups),
                    disable_builtin_ssao.in_set(RenderSystems::PrepareBindGroups),
                    drop_stale_ambient_bridge.in_set(RenderSystems::PrepareBindGroups),
                ),
            )
            .configure_sets(
                Core3d,
                AmbientBridgeSet
                    .after(CortaoSystems::Compute)
                    .before(bevy::core_pipeline::schedule::Core3dSystems::MainPass),
            )
            .add_systems(Core3d, ambient_bridge_dispatch.in_set(AmbientBridgeSet));
    }
}
