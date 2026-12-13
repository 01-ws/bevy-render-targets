//! Bevy integration for CORTAO.

use bevy::{
    app::{App, Plugin, Update},
    asset::{embedded_asset, load_embedded_asset, AssetServer, Handle},
    core_pipeline::{
        prepass::{DepthPrepass, NormalPrepass, ViewPrepassTextures},
        schedule::{Core3d, Core3dSystems},
        tonemapping::tonemapping,
        FullscreenShader,
    },
    ecs::{
        component::Component,
        entity::Entity,
        query::With,
        reflect::ReflectComponent,
        schedule::{IntoScheduleConfigs, SystemSet},
        system::{Commands, Local, Query, Res, ResMut},
    },
    math::{Mat4, UVec2, Vec2, Vec4},
    prelude::*,
    reflect::{std_traits::ReflectDefault, Reflect},
    render::{
        camera::ExtractedCamera,
        diagnostic::RecordDiagnostics,
        render_resource::{
            binding_types::{
                sampler, storage_buffer_read_only, texture_2d, texture_3d, texture_depth_2d,
                texture_storage_2d, uniform_buffer,
            },
            encase::{internal::WriteInto, UniformBuffer},
            BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer,
            BufferInitDescriptor, BufferUsages, CachedComputePipelineId, CachedRenderPipelineId,
            ColorTargetState, ColorWrites, ComputePassDescriptor, ComputePipelineDescriptor,
            Extent3d, FilterMode, FragmentState, MipmapFilterMode, MultisampleState, Operations,
            PipelineCache, PrimitiveState, RenderPassColorAttachment, RenderPassDescriptor,
            RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
            ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines,
            StorageTextureAccess, TextureDataOrder, TextureDescriptor, TextureDimension,
            TextureFormat, TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
        },
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        sync_world::RenderEntity,
        texture::{CachedTexture, TextureCache},
        view::{ExtractedView, Msaa, ViewTarget},
        Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderStartup,
        RenderSystems,
    },
    shader::Shader,
};
use bytemuck::cast_slice;

use crate::lut::{
    generate_bent_normal_lut, generate_occluder_lut, OCCLUDER_DIRECTION_RESOLUTION,
    OCCLUDER_RADIUS_RESOLUTION,
};

const MAX_MIPS: usize = 8;
const MAIN_WORKGROUP: u32 = 16;
const PREPASS_WORKGROUP: u32 = 8;
const FILTER_WORKGROUP: u32 = 8;
const MIP_WORKGROUP: u32 = 8;

/// How the CORTAO result should be presented.
#[derive(Clone, Copy, Debug, Default, Reflect, PartialEq, Eq)]
pub enum CortaoDisplay {
    /// Multiply the camera's color by the occlusion factor.
    #[default]
    Composite,
    /// Show the filtered occlusion buffer as a grayscale image.
    VisualizeOcclusion,
    /// Show the filtered view-space bent normal as an RGB image.
    VisualizeBentNormal,
    /// Bypass the composite pass and show the unmodified scene. Useful for
    /// A/B comparisons.
    SceneOnly,
}

impl CortaoDisplay {
    /// Advances to the next debug view. Handy for a keyboard shortcut or a
    /// single-button pass cycler.
    pub fn next(self) -> Self {
        match self {
            Self::Composite => Self::VisualizeOcclusion,
            Self::VisualizeOcclusion => Self::VisualizeBentNormal,
            Self::VisualizeBentNormal => Self::SceneOnly,
            Self::SceneOnly => Self::Composite,
        }
    }
}

/// Adds physically based CORTAO screen-space ambient occlusion to a 3D camera.
///
/// The component automatically requires [`DepthPrepass`], [`NormalPrepass`] and
/// [`Msaa::Off`]. CORTAO needs single-sample depth and normal buffers, so the
/// plugin enforces `Msaa::Off` for cameras that use it.
///
/// All distances are in world units. `max_radius` should be chosen relative to
/// the scale of the scene; `max_screenspace_radius_height_ratio` prevents the
/// screen-space sampling area from becoming excessive at close range.
#[derive(Component, Clone, Debug, Reflect)]
#[reflect(Component, Default, Clone)]
#[require(DepthPrepass, NormalPrepass, Msaa = Msaa::Off)]
pub struct Cortao {
    /// Maximum world-space occlusion radius.
    pub max_radius: f32,

    /// Maximum screen-space radius as a fraction of the viewport height.
    ///
    /// The recommended range is `0.1..=0.25`.
    pub max_screenspace_radius_height_ratio: f32,

    /// Mip bias used when sampling the packed CORTAO buffer.
    ///
    /// `-4.0` is the reference default.
    pub mip_bias: f32,

    /// Maximum amount by which occluders are enlarged to compensate for view
    /// angle. Must be at least `1.0`.
    pub max_slope_compensation: f32,

    /// Threshold used to classify occluders as front- or back-facing.
    pub backface_threshold: f32,

    /// Extra slope compensation applied to back-facing occluders, in `[0, 1]`.
    pub backface_boost: f32,

    /// Depth sensitivity of the spatial prefilter.
    pub filter_depth_sensitivity: f32,

    /// Normal sensitivity of the spatial prefilter.
    pub filter_normal_sensitivity: f32,

    /// Seed for CORTAO's per-pixel rotation. Leave at `0` for a stable image
    /// when no temporal filter is used. With TAA, changing this each frame
    /// distributes the noise differently.
    pub random_seed: u32,

    /// Presentation mode.
    pub display: CortaoDisplay,

    /// Strength of the occlusion: `0.0` is none, `1.0` is as computed
    /// (physically correct). It is applied to the occlusion buffer, so it
    /// holds for the composite and for a bridge into the ambient light alike.
    pub strength: f32,

    /// Trace the occlusion for one pixel in four (every second pixel of every
    /// second row) and let the filter pass rebuild the full-resolution buffer
    /// from it, guided by the full-resolution depth and normals. `false` is
    /// the reference. The main pass is where nearly all of CORTAO's time goes,
    /// so this cuts its cost to roughly a third; the price is softer contact
    /// detail on geometry thinner than two pixels.
    pub half_resolution: bool,

    /// Whether this camera should run CORTAO.
    ///
    /// This is useful when a higher-level technique selector wants to keep the
    /// CORTAO settings around while temporarily switching to another AO
    /// technique.
    pub enabled: bool,
}

impl Default for Cortao {
    fn default() -> Self {
        Self {
            max_radius: 1.0,
            max_screenspace_radius_height_ratio: 0.2,
            mip_bias: -4.0,
            max_slope_compensation: 4.0,
            backface_threshold: 0.5,
            backface_boost: 0.0,
            filter_depth_sensitivity: 512.0,
            filter_normal_sensitivity: 128.0,
            random_seed: 0,
            display: CortaoDisplay::Composite,
            strength: 1.0,
            half_resolution: false,
            enabled: true,
        }
    }
}

/// Render-graph system sets used by CORTAO.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum CortaoSystems {
    /// The prepass, main pass, and filter dispatches.
    Compute,
}

/// Plugin that installs the CORTAO render passes.
#[derive(Default)]
pub struct CortaoPlugin;

impl Plugin for CortaoPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/cortao_prepass.wgsl");
        embedded_asset!(app, "shaders/cortao_mip.wgsl");
        embedded_asset!(app, "shaders/cortao_main.wgsl");
        embedded_asset!(app, "shaders/cortao_filter.wgsl");
        embedded_asset!(app, "shaders/cortao_composite.wgsl");

        app.register_type::<Cortao>()
            .register_type::<CortaoDisplay>()
            .add_systems(Update, force_msaa_off);
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        let limits = render_app.world().resource::<RenderDevice>().limits();
        if limits.max_storage_textures_per_shader_stage < 2 {
            bevy::log::error!(
                "CortaoPlugin was not loaded: the GPU supports fewer than 2 storage textures per shader stage."
            );
            return;
        }
        if limits.max_compute_workgroup_size_x < MAIN_WORKGROUP
            || limits.max_compute_workgroup_size_y < MAIN_WORKGROUP
        {
            bevy::log::error!(
                "CortaoPlugin was not loaded: the GPU does not support {MAIN_WORKGROUP}x{MAIN_WORKGROUP} compute workgroups."
            );
            return;
        }

        render_app
            .init_gpu_resource::<CortaoPipelines>()
            .init_gpu_resource::<SpecializedRenderPipelines<CortaoCompositePipeline>>()
            .add_systems(RenderStartup, init_cortao_composite_pipeline)
            .add_systems(ExtractSchedule, extract_cortao)
            .add_systems(
                Render,
                (
                    prepare_cortao_resources.in_set(RenderSystems::PrepareResources),
                    prepare_cortao_bind_groups.in_set(RenderSystems::PrepareBindGroups),
                    prepare_cortao_composite_pipelines.in_set(RenderSystems::Prepare),
                ),
            )
            .configure_sets(
                Core3d,
                CortaoSystems::Compute
                    .after(Core3dSystems::Prepass)
                    .before(Core3dSystems::MainPass),
            )
            .add_systems(Core3d, cortao.in_set(CortaoSystems::Compute))
            .add_systems(
                Core3d,
                cortao_composite
                    .before(tonemapping)
                    .in_set(Core3dSystems::PostProcess),
            );
    }
}

/// CORTAO requires single-sample prepass textures.
fn force_msaa_off(mut commands: Commands, cameras: Query<(Entity, &Cortao, Option<&Msaa>)>) {
    for (entity, _, msaa) in &cameras {
        if !matches!(msaa, Some(Msaa::Off)) {
            commands.entity(entity).insert(Msaa::Off);
        }
    }
}

#[derive(Component, Clone)]
struct CortaoRenderSettings {
    max_radius: f32,
    max_screenspace_radius_height_ratio: f32,
    mip_bias: f32,
    max_slope_compensation: f32,
    backface_threshold: f32,
    backface_boost: f32,
    filter_depth_sensitivity: f32,
    filter_normal_sensitivity: f32,
    random_seed: u32,
    display: CortaoDisplay,
    strength: f32,
    half_resolution: bool,
}

impl From<&Cortao> for CortaoRenderSettings {
    fn from(value: &Cortao) -> Self {
        Self {
            max_radius: value.max_radius,
            max_screenspace_radius_height_ratio: value.max_screenspace_radius_height_ratio,
            mip_bias: value.mip_bias,
            max_slope_compensation: value.max_slope_compensation,
            backface_threshold: value.backface_threshold,
            backface_boost: value.backface_boost,
            filter_depth_sensitivity: value.filter_depth_sensitivity,
            filter_normal_sensitivity: value.filter_normal_sensitivity,
            random_seed: value.random_seed,
            display: value.display,
            strength: value.strength,
            half_resolution: value.half_resolution,
        }
    }
}

#[allow(clippy::type_complexity)]
fn extract_cortao(
    mut commands: Commands,
    cameras: Extract<
        Query<(RenderEntity, &bevy::camera::Camera, &Cortao, &Msaa), With<bevy::camera::Camera3d>>,
    >,
    mut previous: Local<Vec<Entity>>,
) {
    let mut current = Vec::new();

    for (render_entity, camera, settings, msaa) in &cameras {
        if !camera.is_active || *msaa != Msaa::Off || !settings.enabled {
            continue;
        }

        let entity = render_entity;
        current.push(entity);
        commands
            .entity(entity)
            .insert(CortaoRenderSettings::from(settings));
    }

    for entity in previous.drain(..) {
        // A camera that was despawned took its render entity with it.
        if current.contains(&entity) {
            continue;
        }
        if let Ok(mut entity) = commands.get_entity(entity) {
            entity.try_remove::<(
                CortaoRenderSettings,
                CortaoViewResources,
                CortaoBindGroups,
                CortaoCompositePipelineId,
            )>();
        }
    }

    *previous = current;
}

// ---------------------------------------------------------------------------
// GPU resources
// ---------------------------------------------------------------------------

#[derive(ShaderType, Clone, Copy)]
struct PrepassUniform {
    view_from_world: Mat4,
    packed_resolution: UVec2,
    random_seed: u32,
    mip_count: u32,
    depth_scale: f32,
    depth_offset: f32,
    is_perspective: u32,
    _padding: u32,
}

#[derive(ShaderType, Clone, Copy)]
struct MainUniform {
    unproject_params: Vec4,
    projection_params: Vec4,
    view_from_world: Mat4,
    packed_resolution: UVec2,
    random_seed: u32,
    normal_bias: f32,
    radius: f32,
    max_apparent_circle_radius_coefficient: f32,
    mip_bias: f32,
    inverse_max_slope_compensation: f32,
    backface_threshold: f32,
    backface_boost: f32,
    mip_count: u32,
    is_perspective: u32,
    /// Packed-buffer pixels per output pixel, along each axis: 1 or 2.
    output_scale: u32,
}

#[derive(ShaderType, Clone, Copy)]
struct FilterUniform {
    packed_resolution: UVec2,
    depth_sensitivity: f32,
    normal_sensitivity: f32,
    strength: f32,
    /// Output pixels per main-pass pixel, along each axis: 1 or 2.
    input_scale: u32,
}

#[derive(ShaderType, Clone, Copy)]
struct CompositeUniform {
    viewport: Vec4,
    target_size: Vec2,
    strength: f32,
    mode: u32,
}

#[derive(ShaderType, Clone, Copy)]
struct MipUniform {
    source_resolution: UVec2,
    level: u32,
    random_seed: u32,
}

#[derive(Resource)]
struct CortaoPipelines {
    prepass_layout: BindGroupLayoutDescriptor,
    main_layout: BindGroupLayoutDescriptor,
    filter_layout: BindGroupLayoutDescriptor,
    mip_layout: BindGroupLayoutDescriptor,

    prepass_pipeline: CachedComputePipelineId,
    main_pipeline: CachedComputePipelineId,
    filter_pipeline: CachedComputePipelineId,
    mip_pipeline: CachedComputePipelineId,

    occluder_lut: TextureView,
    bent_normal_lut: Buffer,
}

impl bevy::ecs::world::FromWorld for CortaoPipelines {
    fn from_world(world: &mut bevy::ecs::world::World) -> Self {
        let prepass_shader = load_embedded_asset!(world, "shaders/cortao_prepass.wgsl");
        let mip_shader = load_embedded_asset!(world, "shaders/cortao_mip.wgsl");
        let main_shader = load_embedded_asset!(world, "shaders/cortao_main.wgsl");
        let filter_shader = load_embedded_asset!(world, "shaders/cortao_filter.wgsl");

        let render_device = world.resource::<RenderDevice>();
        let render_queue = world.resource::<RenderQueue>();
        let pipeline_cache = world.resource::<PipelineCache>();

        let prepass_layout = BindGroupLayoutDescriptor::new(
            "cortao_prepass_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_depth_2d(),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_storage_2d(TextureFormat::R32Uint, StorageTextureAccess::WriteOnly),
                    uniform_buffer::<PrepassUniform>(false),
                ),
            ),
        );

        let main_layout = BindGroupLayoutDescriptor::new(
            "cortao_main_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_2d(TextureSampleType::Uint),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_3d(TextureSampleType::Uint),
                    storage_buffer_read_only::<u32>(false),
                    uniform_buffer::<MainUniform>(false),
                    texture_storage_2d(TextureFormat::R32Uint, StorageTextureAccess::WriteOnly),
                ),
            ),
        );

        let filter_layout = BindGroupLayoutDescriptor::new(
            "cortao_filter_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_2d(TextureSampleType::Uint),
                    texture_2d(TextureSampleType::Uint),
                    texture_storage_2d(TextureFormat::R32Uint, StorageTextureAccess::WriteOnly),
                    uniform_buffer::<FilterUniform>(false),
                ),
            ),
        );

        let mip_layout = BindGroupLayoutDescriptor::new(
            "cortao_mip_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    texture_2d(TextureSampleType::Uint),
                    texture_storage_2d(TextureFormat::R32Uint, StorageTextureAccess::WriteOnly),
                    uniform_buffer::<MipUniform>(false),
                ),
            ),
        );

        let prepass_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cortao_prepass_pipeline".into()),
            layout: vec![prepass_layout.clone()],
            shader: prepass_shader,
            ..default()
        });

        let mip_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cortao_mip_pipeline".into()),
            layout: vec![mip_layout.clone()],
            shader: mip_shader,
            ..default()
        });

        let main_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cortao_main_pipeline".into()),
            layout: vec![main_layout.clone()],
            shader: main_shader,
            ..default()
        });

        let filter_pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some("cortao_filter_pipeline".into()),
            layout: vec![filter_layout.clone()],
            shader: filter_shader,
            ..default()
        });

        let occluder_data = generate_occluder_lut();
        let occluder_texture = render_device
            .create_texture_with_data(
                render_queue,
                &TextureDescriptor {
                    label: Some("cortao_occluder_lut"),
                    size: Extent3d {
                        width: OCCLUDER_DIRECTION_RESOLUTION,
                        height: OCCLUDER_DIRECTION_RESOLUTION,
                        depth_or_array_layers: OCCLUDER_RADIUS_RESOLUTION,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D3,
                    format: TextureFormat::R16Uint,
                    usage: TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                TextureDataOrder::LayerMajor,
                cast_slice(&occluder_data),
            )
            .create_view(&TextureViewDescriptor::default());

        let bent_normal_data = generate_bent_normal_lut();
        let bent_normal_lut = render_device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("cortao_bent_normal_lut"),
            contents: cast_slice(&bent_normal_data),
            usage: BufferUsages::STORAGE,
        });

        Self {
            prepass_layout,
            main_layout,
            filter_layout,
            mip_layout,
            prepass_pipeline,
            main_pipeline,
            filter_pipeline,
            mip_pipeline,
            occluder_lut: occluder_texture,
            bent_normal_lut,
        }
    }
}

#[derive(Resource)]
struct CortaoCompositePipeline {
    bind_group_layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    fullscreen_shader: FullscreenShader,
    fragment_shader: Handle<Shader>,
}

fn init_cortao_composite_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
    asset_server: Res<AssetServer>,
) {
    let fragment_shader =
        load_embedded_asset!(asset_server.as_ref(), "shaders/cortao_composite.wgsl");

    let bind_group_layout = BindGroupLayoutDescriptor::new(
        "cortao_composite_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Uint),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<CompositeUniform>(false),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("cortao_composite_sampler"),
        min_filter: FilterMode::Linear,
        mag_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Nearest,
        address_mode_u: bevy::render::render_resource::AddressMode::ClampToEdge,
        address_mode_v: bevy::render::render_resource::AddressMode::ClampToEdge,
        ..default()
    });

    commands.insert_resource(CortaoCompositePipeline {
        bind_group_layout,
        sampler,
        fullscreen_shader: fullscreen_shader.clone(),
        fragment_shader,
    });
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
struct CortaoCompositeKey {
    target_format: TextureFormat,
}

impl SpecializedRenderPipeline for CortaoCompositePipeline {
    type Key = CortaoCompositeKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("cortao_composite_pipeline".into()),
            layout: vec![self.bind_group_layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                shader: self.fragment_shader.clone(),
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

#[derive(Component, Clone)]
struct CortaoCompositePipelineId(CachedRenderPipelineId);

/// Per-view CORTAO textures and parameters.
///
/// This lives in the render world. The filtered output is exposed so that a
/// custom renderer can apply occlusion to ambient light only, instead of using
/// the built-in composite pass.
#[derive(Component)]
pub struct CortaoViewResources {
    /// Viewport size in physical pixels.
    pub size: UVec2,
    /// Size of the main pass output: the viewport's, or half of it (rounded
    /// up) with [`Cortao::half_resolution`].
    pub main_size: UVec2,
    /// Number of packed-data mip levels in use.
    pub mip_count: u32,
    /// Packed linear depth + low-precision normal, one texture with
    /// `mip_count` levels. Its default view has all of them.
    pub packed: CachedTexture,
    /// One view per level of `packed`.
    pub packed_mip_views: Vec<TextureView>,
    /// Main pass output, packed with `pack4x8snorm`.
    pub main_output: CachedTexture,
    /// Filtered AO + bent normal output, packed with `pack4x8snorm`.
    pub filtered_output: CachedTexture,

    prepass_uniform: Buffer,
    main_uniform: Buffer,
    filter_uniform: Buffer,
    composite_uniform: Buffer,
    mip_uniforms: Vec<Buffer>,
}

#[derive(Component)]
struct CortaoBindGroups {
    prepass: BindGroup,
    main: BindGroup,
    filter: BindGroup,
    mip: Vec<BindGroup>,
}

// ---------------------------------------------------------------------------
// Prepare
// ---------------------------------------------------------------------------

fn mip_count_for(size: UVec2) -> u32 {
    let max_dim = size.x.max(size.y).max(1);
    (32 - max_dim.leading_zeros()).min(MAX_MIPS as u32)
}

fn create_uniform<T: ShaderType + WriteInto>(
    render_device: &RenderDevice,
    label: &'static str,
    value: &T,
) -> Buffer {
    let mut buffer = UniformBuffer::new(Vec::new());
    buffer.write(value).expect("CORTAO uniform must be valid");
    render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some(label),
        contents: buffer.as_ref(),
        usage: BufferUsages::UNIFORM,
    })
}

fn projection_depth_params(view: &ExtractedView) -> (f32, f32, u32) {
    let clip = view.clip_from_view;

    // Bevy uses an infinite reverse-Z perspective projection: 1 at the near
    // plane, 0 at infinity. The reference CORTAO prepass expects the near/far
    // values in reverse order, which yields `linear_depth = near / depth`.
    if clip.w_axis.w == 0.0 {
        let near = clip.w_axis.z.max(1e-8);
        (1.0 / near, 0.0, 1)
    } else {
        // Bevy's orthographic projection is also reverse-Z. Recover the
        // view-space near/far distances from the matrix.
        let depth = 1.0 / clip.z_axis.z;
        let far = clip.w_axis.z * depth;
        let near = far - depth;
        (near - far, far, 0)
    }
}

fn prepare_cortao_resources(
    mut commands: Commands,
    mut texture_cache: ResMut<TextureCache>,
    render_device: Res<RenderDevice>,
    views: Query<(
        Entity,
        &CortaoRenderSettings,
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

        let mip_count = mip_count_for(size);
        let packed = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("cortao_packed"),
                size: Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: mip_count,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::R32Uint,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        // Each level is written through its own view, while the levels
        // before it are read.
        let packed_mip_views = (0..mip_count)
            .map(|level| {
                packed.texture.create_view(&TextureViewDescriptor {
                    label: Some("cortao_packed_mip"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..default()
                })
            })
            .collect();

        let main_scale = if settings.half_resolution { 2 } else { 1 };
        let main_size = size.map(|side| side.div_ceil(main_scale));

        let main_output = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("cortao_main_output"),
                size: Extent3d {
                    width: main_size.x,
                    height: main_size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::R32Uint,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );

        let filtered_output = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("cortao_filtered_output"),
                size: Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::R32Uint,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );

        let (depth_scale, depth_offset, is_perspective) = projection_depth_params(view);
        let view_from_world = view.world_from_view.to_matrix().inverse();

        let prepass_uniform = create_uniform(
            &render_device,
            "cortao_prepass_uniform",
            &PrepassUniform {
                view_from_world,
                packed_resolution: size,
                random_seed: settings.random_seed,
                mip_count,
                depth_scale,
                depth_offset,
                is_perspective,
                _padding: 0,
            },
        );

        let clip = view.clip_from_view;
        let inverse = clip.inverse();

        let inv_x = inverse.x_axis.x;
        let inv_y = inverse.y_axis.y;
        let inv_offset_x = inverse.w_axis.x;
        let inv_offset_y = inverse.w_axis.y;

        let proj_x = clip.x_axis.x;
        let proj_y = clip.y_axis.y;
        let proj_offset_x = clip.z_axis.x;
        let proj_offset_y = clip.z_axis.y;

        // Bevy's NDC is Y-up while texture space is Y-down.
        let flip_y = true;
        let (unproject_params, projection_params) = if flip_y {
            (
                Vec4::new(
                    2.0 * inv_x,
                    -2.0 * inv_y,
                    -inv_x + inv_offset_x,
                    inv_y + inv_offset_y,
                ),
                Vec4::new(
                    0.5 * proj_x,
                    -0.5 * proj_y,
                    -0.5 + 0.5 * proj_offset_x,
                    -0.5 - 0.5 * proj_offset_y,
                ),
            )
        } else {
            (
                Vec4::new(
                    2.0 * inv_x,
                    2.0 * inv_y,
                    -inv_x + inv_offset_x,
                    -inv_y + inv_offset_y,
                ),
                Vec4::new(
                    0.5 * proj_x,
                    0.5 * proj_y,
                    -0.5 + 0.5 * proj_offset_x,
                    -0.5 + 0.5 * proj_offset_y,
                ),
            )
        };

        let ratio = settings.max_screenspace_radius_height_ratio.max(0.0);
        let max_apparent_circle_radius = inv_y * ratio * 2.0;
        let max_apparent_circle_radius_coefficient = max_apparent_circle_radius
            / (max_apparent_circle_radius * max_apparent_circle_radius + 1.0).sqrt();

        let mip_bias = (proj_y * size.y as f32 * 0.5).log2() + settings.mip_bias;
        let normal_bias = inv_x / size.x as f32 * core::f32::consts::SQRT_2;

        let main_uniform = create_uniform(
            &render_device,
            "cortao_main_uniform",
            &MainUniform {
                unproject_params,
                projection_params,
                view_from_world,
                packed_resolution: size,
                random_seed: settings.random_seed,
                normal_bias,
                radius: settings.max_radius.max(1e-4),
                max_apparent_circle_radius_coefficient,
                mip_bias,
                inverse_max_slope_compensation: 1.0 / settings.max_slope_compensation.max(1.0),
                backface_threshold: settings.backface_threshold.clamp(0.0, 1.0),
                backface_boost: settings.backface_boost.clamp(0.0, 1.0),
                mip_count,
                is_perspective,
                output_scale: main_scale,
            },
        );

        let filter_uniform = create_uniform(
            &render_device,
            "cortao_filter_uniform",
            &FilterUniform {
                packed_resolution: size,
                depth_sensitivity: settings.filter_depth_sensitivity,
                normal_sensitivity: settings.filter_normal_sensitivity,
                strength: settings.strength.clamp(0.0, 1.0),
                input_scale: main_scale,
            },
        );

        let viewport = camera
            .viewport
            .as_ref()
            .map(|viewport| {
                Vec4::new(
                    viewport.physical_position.x as f32,
                    viewport.physical_position.y as f32,
                    viewport.physical_size.x as f32,
                    viewport.physical_size.y as f32,
                )
            })
            .unwrap_or_else(|| Vec4::new(0.0, 0.0, size.x as f32, size.y as f32));

        let target_size = camera
            .physical_target_size
            .map(|target| Vec2::new(target.x as f32, target.y as f32))
            .unwrap_or_else(|| Vec2::new(size.x as f32, size.y as f32));

        let composite_uniform = create_uniform(
            &render_device,
            "cortao_composite_uniform",
            &CompositeUniform {
                viewport,
                target_size,
                // Already in the buffer (see the filter pass).
                strength: 1.0,
                mode: match settings.display {
                    CortaoDisplay::Composite => 0,
                    CortaoDisplay::VisualizeOcclusion => 1,
                    CortaoDisplay::VisualizeBentNormal => 2,
                    CortaoDisplay::SceneOnly => 3,
                },
            },
        );

        let mut mip_uniforms = Vec::with_capacity(mip_count.saturating_sub(1) as usize);
        for level in 1..mip_count {
            mip_uniforms.push(create_uniform(
                &render_device,
                "cortao_mip_uniform",
                &MipUniform {
                    source_resolution: size,
                    level,
                    random_seed: settings.random_seed,
                },
            ));
        }

        commands.entity(entity).insert(CortaoViewResources {
            size,
            main_size,
            mip_count,
            packed,
            packed_mip_views,
            main_output,
            filtered_output,
            prepass_uniform,
            main_uniform,
            filter_uniform,
            composite_uniform,
            mip_uniforms,
        });
    }
}

fn prepare_cortao_bind_groups(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipelines: Res<CortaoPipelines>,
    pipeline_cache: Res<PipelineCache>,
    views: Query<(Entity, &CortaoViewResources, &ViewPrepassTextures)>,
) {
    for (entity, resources, prepass) in &views {
        let Some(depth_view) = prepass.depth_only_view() else {
            continue;
        };
        let Some(normal_view) = prepass.normal_view() else {
            continue;
        };

        let prepass_bind_group = render_device.create_bind_group(
            "cortao_prepass_bind_group",
            &pipeline_cache.get_bind_group_layout(&pipelines.prepass_layout),
            &BindGroupEntries::sequential((
                depth_view,
                normal_view,
                &resources.packed_mip_views[0],
                resources.prepass_uniform.as_entire_binding(),
            )),
        );

        let main_bind_group = render_device.create_bind_group(
            "cortao_main_bind_group",
            &pipeline_cache.get_bind_group_layout(&pipelines.main_layout),
            &BindGroupEntries::sequential((
                &resources.packed.default_view,
                normal_view,
                &pipelines.occluder_lut,
                pipelines.bent_normal_lut.as_entire_binding(),
                resources.main_uniform.as_entire_binding(),
                &resources.main_output.default_view,
            )),
        );

        let filter_bind_group = render_device.create_bind_group(
            "cortao_filter_bind_group",
            &pipeline_cache.get_bind_group_layout(&pipelines.filter_layout),
            &BindGroupEntries::sequential((
                &resources.packed_mip_views[0],
                &resources.main_output.default_view,
                &resources.filtered_output.default_view,
                resources.filter_uniform.as_entire_binding(),
            )),
        );

        let mut mip_bind_groups = Vec::with_capacity(resources.mip_uniforms.len());
        for (index, uniform) in resources.mip_uniforms.iter().enumerate() {
            let level = index + 1;
            mip_bind_groups.push(render_device.create_bind_group(
                "cortao_mip_bind_group",
                &pipeline_cache.get_bind_group_layout(&pipelines.mip_layout),
                &BindGroupEntries::sequential((
                    &resources.packed_mip_views[0],
                    &resources.packed_mip_views[level],
                    uniform.as_entire_binding(),
                )),
            ));
        }

        commands.entity(entity).insert(CortaoBindGroups {
            prepass: prepass_bind_group,
            main: main_bind_group,
            filter: filter_bind_group,
            mip: mip_bind_groups,
        });
    }
}

fn prepare_cortao_composite_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<CortaoCompositePipeline>>,
    pipeline: Res<CortaoCompositePipeline>,
    views: Query<(Entity, &ExtractedView, &CortaoRenderSettings)>,
) {
    for (entity, view, _) in &views {
        let pipeline_id = pipelines.specialize(
            &pipeline_cache,
            &pipeline,
            CortaoCompositeKey {
                target_format: view.target_format,
            },
        );
        commands
            .entity(entity)
            .insert(CortaoCompositePipelineId(pipeline_id));
    }
}

// ---------------------------------------------------------------------------
// Render graph systems
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn cortao(
    view: ViewQuery<(&CortaoViewResources, &CortaoBindGroups)>,
    pipelines: Res<CortaoPipelines>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (resources, bind_groups) = view.into_inner();

    let Some(prepass_pipeline) = pipeline_cache.get_compute_pipeline(pipelines.prepass_pipeline)
    else {
        return;
    };
    let Some(mip_pipeline) = pipeline_cache.get_compute_pipeline(pipelines.mip_pipeline) else {
        return;
    };
    let Some(main_pipeline) = pipeline_cache.get_compute_pipeline(pipelines.main_pipeline) else {
        return;
    };
    let Some(filter_pipeline) = pipeline_cache.get_compute_pipeline(pipelines.filter_pipeline)
    else {
        return;
    };

    let size = resources.size;

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let time_span = diagnostics.time_span(ctx.command_encoder(), "cortao");

    {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("cortao_prepass"),
                timestamp_writes: None,
            });
        pass.set_pipeline(prepass_pipeline);
        pass.set_bind_group(0, &bind_groups.prepass, &[]);
        pass.dispatch_workgroups(
            size.x.div_ceil(PREPASS_WORKGROUP),
            size.y.div_ceil(PREPASS_WORKGROUP),
            1,
        );
    }

    if !bind_groups.mip.is_empty() {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("cortao_mips"),
                timestamp_writes: None,
            });
        pass.set_pipeline(mip_pipeline);
        for (index, bind_group) in bind_groups.mip.iter().enumerate() {
            let level = index as u32 + 1;
            let width = (size.x >> level).max(1);
            let height = (size.y >> level).max(1);
            pass.set_bind_group(0, bind_group, &[]);
            pass.dispatch_workgroups(
                width.div_ceil(MIP_WORKGROUP),
                height.div_ceil(MIP_WORKGROUP),
                1,
            );
        }
    }

    {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("cortao_main"),
                timestamp_writes: None,
            });
        pass.set_pipeline(main_pipeline);
        pass.set_bind_group(0, &bind_groups.main, &[]);
        pass.dispatch_workgroups(
            resources.main_size.x.div_ceil(MAIN_WORKGROUP),
            resources.main_size.y.div_ceil(MAIN_WORKGROUP),
            1,
        );
    }

    {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("cortao_filter"),
                timestamp_writes: None,
            });
        pass.set_pipeline(filter_pipeline);
        pass.set_bind_group(0, &bind_groups.filter, &[]);
        pass.dispatch_workgroups(
            size.x.div_ceil(FILTER_WORKGROUP),
            size.y.div_ceil(FILTER_WORKGROUP),
            1,
        );
    }

    time_span.end(ctx.command_encoder());
}

fn cortao_composite(
    view: ViewQuery<(
        &ViewTarget,
        &CortaoCompositePipelineId,
        &CortaoViewResources,
        &CortaoRenderSettings,
    )>,
    pipeline_resource: Res<CortaoCompositePipeline>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (target, pipeline_id, resources, settings) = view.into_inner();

    if settings.display == CortaoDisplay::SceneOnly {
        return;
    }

    let Some(pipeline) = pipeline_cache.get_render_pipeline(pipeline_id.0) else {
        return;
    };

    let post_process = target.post_process_write();
    let source = post_process.source;
    let destination = post_process.destination;

    let bind_group = ctx.render_device().create_bind_group(
        "cortao_composite_bind_group",
        &pipeline_cache.get_bind_group_layout(&pipeline_resource.bind_group_layout),
        &BindGroupEntries::sequential((
            source,
            &resources.filtered_output.default_view,
            &pipeline_resource.sampler,
            resources.composite_uniform.as_entire_binding(),
        )),
    );

    let pass_descriptor = RenderPassDescriptor {
        label: Some("cortao_composite"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: destination,
            depth_slice: None,
            resolve_target: None,
            ops: Operations::default(),
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    };

    let mut pass = ctx.command_encoder().begin_render_pass(&pass_descriptor);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.draw(0..3, 0..1);
}
