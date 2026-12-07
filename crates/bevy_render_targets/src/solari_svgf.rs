//! A denoiser for Solari's lighting that needs no vendor SDK and no
//! particular GPU: `shaders/solari_svgf.wgsl`, five compute passes over the
//! picture Solari leaves in the view target.
//!
//! It runs wherever Solari runs. The surface colour is divided out, the light
//! is averaged over the frames a surface stays in view and then over
//! neighbours on the same surface, and the colour is multiplied back in. An
//! upscaler or TAA follows as it would without a denoiser.
//!
//! The passes run after the opaque pass and before glass is drawn, so what is
//! seen through a window is denoised and the window itself is left alone.

use bevy::{
    camera::MainPassResolutionOverride,
    core_pipeline::{
        core_3d::{main_opaque_pass_3d, main_transparent_pass_3d},
        prepass::ViewPrepassTextures,
        Core3d, Core3dSystems,
    },
    pbr::main_transmissive_pass_3d,
    prelude::*,
    render::{
        camera::ExtractedCamera,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        render_resource::{
            BindGroupDescriptor, BindGroupEntry, BindingResource, Buffer, BufferDescriptor,
            BufferUsages, ComputePassDescriptor, ComputePipeline, Extent3d,
            RawComputePipelineDescriptor, ShaderModuleDescriptor, ShaderSource, Texture,
            TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, TextureView,
        },
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        view::{ExtractedView, ViewTarget},
        Render, RenderApp, RenderSystems,
    },
    solari::prelude::SolariLighting,
};

use crate::{
    active_solari_denoiser, RenderFeatures, RendererCapabilities, SolariDenoiser,
    SolariDenoiserReasons,
};

/// On a camera: [`SolariDenoiser::Svgf`] denoises its Solari lighting. Kept
/// by this crate from [`RenderFeatures::solari_denoiser`].
#[derive(Component, ExtractComponent, Reflect, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[extract_app(RenderApp)]
#[reflect(Component, Default, Clone, PartialEq)]
pub struct SolariSvgf;

const SHADER: &str = include_str!("shaders/solari_svgf.wgsl");

/// What Solari writes and the filter works in.
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// The filter's passes after the temporal one, in order.
const FILTER_PASSES: [&str; 4] = [
    "a_trous_1",
    "a_trous_2",
    "a_trous_4",
    "a_trous_8_and_resolve",
];

#[derive(Resource)]
struct SvgfPipelines {
    temporal: ComputePipeline,
    filter: [ComputePipeline; 4],
}

impl SvgfPipelines {
    fn new(device: &RenderDevice) -> Self {
        let module = device
            .wgpu_device()
            .create_shader_module(ShaderModuleDescriptor {
                label: Some("solari_svgf"),
                source: ShaderSource::Wgsl(SHADER.into()),
            });
        // Each pipeline's layout is made from what its entry point uses.
        let pipeline = |entry_point| {
            device.create_compute_pipeline(&RawComputePipelineDescriptor {
                label: Some(entry_point),
                layout: None,
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: default(),
                cache: None,
            })
        };
        Self {
            temporal: pipeline("temporal"),
            filter: FILTER_PASSES.map(pipeline),
        }
    }
}

/// `Denoise` of the shader, as WGSL lays it out: the matrix, the camera's
/// position at byte 64, the exposure at 76, the size at 80, the reset at 88.
const UNIFORM_SIZE: usize = 96;

#[allow(clippy::chunks_exact_to_as_chunks)]
fn uniform(
    world_from_clip: Mat4,
    camera_position: Vec3,
    exposure: f32,
    size: Vec2,
    reset: bool,
) -> [u8; UNIFORM_SIZE] {
    let mut floats = [0.0_f32; UNIFORM_SIZE / 4];
    floats[..16].copy_from_slice(&world_from_clip.to_cols_array());
    floats[16..19].copy_from_slice(&camera_position.to_array());
    floats[19] = exposure;
    floats[20..22].copy_from_slice(&size.to_array());
    floats[22] = if reset { 1.0 } else { 0.0 };
    let mut bytes = [0; UNIFORM_SIZE];
    for (chunk, float) in bytes.chunks_exact_mut(4).zip(floats) {
        chunk.copy_from_slice(&float.to_le_bytes());
    }
    bytes
}

/// What the denoiser keeps for a view between frames.
#[derive(Component)]
struct SvgfState {
    size: UVec2,
    /// Normal, distance and frames gathered; this frame's and the last one's
    /// take turns.
    surface: [TextureView; 2],
    /// The light gathered so far, likewise.
    light: [TextureView; 2],
    /// Between the filter's passes.
    filter: [TextureView; 2],
    uniform: Buffer,
    /// Which of the two holds this frame.
    current: usize,
    _textures: [Texture; 6],
}

impl SvgfState {
    fn new(device: &RenderDevice, size: UVec2) -> Self {
        let texture = |label| {
            device.create_texture(&TextureDescriptor {
                label: Some(label),
                size: Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: FORMAT,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
                view_formats: &[],
            })
        };
        let textures = [
            "solari_svgf_surface_a",
            "solari_svgf_surface_b",
            "solari_svgf_light_a",
            "solari_svgf_light_b",
            "solari_svgf_filter_a",
            "solari_svgf_filter_b",
        ]
        .map(texture);
        let view = |index: usize| textures[index].create_view(&default());
        Self {
            size,
            surface: [view(0), view(1)],
            light: [view(2), view(3)],
            filter: [view(4), view(5)],
            uniform: device.create_buffer(&BufferDescriptor {
                label: Some("solari_svgf"),
                size: UNIFORM_SIZE as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            current: 0,
            _textures: textures,
        }
    }
}

/// Keeps the marker on the cameras whose Solari lighting this denoises.
fn sync_svgf(
    mut commands: Commands,
    capabilities: Res<RendererCapabilities>,
    reasons: Res<SolariDenoiserReasons>,
    cameras: Query<(Entity, &RenderFeatures, Has<SolariSvgf>), With<Camera>>,
) {
    for (entity, features, has) in &cameras {
        let wanted =
            active_solari_denoiser(features, &capabilities, &reasons) == SolariDenoiser::Svgf;
        if wanted && !has {
            commands.entity(entity).insert(SolariSvgf);
        } else if !wanted && has {
            commands.entity(entity).remove::<SolariSvgf>();
        }
    }
}

#[allow(clippy::type_complexity)]
fn prepare_svgf(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipelines: Option<Res<SvgfPipelines>>,
    mut wanted: Query<
        (
            Entity,
            &ExtractedView,
            &ExtractedCamera,
            Option<&MainPassResolutionOverride>,
            Option<&mut SvgfState>,
        ),
        (With<SolariSvgf>, With<SolariLighting>),
    >,
    unwanted: Query<
        Entity,
        (
            With<SvgfState>,
            Or<(Without<SolariSvgf>, Without<SolariLighting>)>,
        ),
    >,
) {
    for entity in &unwanted {
        commands.entity(entity).remove::<SvgfState>();
    }
    if wanted.is_empty() {
        return;
    }
    if pipelines.is_none() {
        // The first camera that wants them pays for the pipelines.
        commands.insert_resource(SvgfPipelines::new(&device));
    }
    for (entity, view, camera, resolution, state) in &mut wanted {
        let size = resolution.map_or(view.viewport.zw(), |resolution| resolution.0);
        if size.min_element() == 0 {
            continue;
        }
        let data = |reset| {
            uniform(
                view.world_from_view.to_matrix() * view.clip_from_view.inverse(),
                view.world_from_view.translation(),
                camera.exposure,
                size.as_vec2(),
                reset,
            )
        };
        match state {
            Some(mut state) if state.size == size => {
                state.current = 1 - state.current;
                queue.write_buffer(&state.uniform, 0, &data(false));
            }
            // New, or of another size: nothing gathered is of use.
            _ => {
                let state = SvgfState::new(&device, size);
                queue.write_buffer(&state.uniform, 0, &data(true));
                commands.entity(entity).insert(state);
            }
        }
    }
}

fn denoise(
    view: ViewQuery<(&SvgfState, &ViewTarget, &ViewPrepassTextures)>,
    pipelines: Option<Res<SvgfPipelines>>,
    mut ctx: RenderContext,
) {
    let (state, target, prepass) = view.into_inner();
    let Some(pipelines) = pipelines else { return };
    let (Some(gbuffer), Some(depth), Some(motion)) = (
        prepass.deferred_view(),
        prepass.depth_only_view(),
        prepass.motion_vectors_view(),
    ) else {
        return;
    };
    if prepass.size.width < state.size.x || prepass.size.height < state.size.y {
        return;
    }
    // Solari writes the same format; anything else is not its picture.
    if target.main_texture_format() != FORMAT {
        return;
    }
    let picture = target.main_texture_view();
    let (now, before) = (state.current, 1 - state.current);

    let device = ctx.render_device().wgpu_device().clone();
    let uniform = BindGroupEntry {
        binding: 0,
        resource: state.uniform.as_entire_binding(),
    };
    let temporal = device.create_bind_group(&BindGroupDescriptor {
        label: Some("solari_svgf_temporal"),
        layout: &pipelines.temporal.get_bind_group_layout(0),
        entries: &[
            uniform.clone(),
            texture_entry(1, gbuffer),
            texture_entry(2, depth),
            texture_entry(3, motion),
            texture_entry(4, picture),
            texture_entry(5, &state.surface[before]),
            texture_entry(6, &state.light[before]),
            texture_entry(7, &state.surface[now]),
            texture_entry(8, &state.light[now]),
            texture_entry(11, &state.filter[0]),
        ],
    });
    // The filter goes back and forth between its two textures; its last pass
    // reads the G-buffer again and writes the picture.
    let filter: Vec<_> = pipelines
        .filter
        .iter()
        .enumerate()
        .map(|(pass, pipeline)| {
            let mut entries = vec![
                texture_entry(9, &state.filter[pass % 2]),
                texture_entry(10, &state.surface[now]),
            ];
            if pass + 1 == pipelines.filter.len() {
                entries.extend([
                    uniform.clone(),
                    texture_entry(1, gbuffer),
                    texture_entry(2, depth),
                    texture_entry(11, picture),
                ]);
            } else {
                entries.push(texture_entry(11, &state.filter[1 - pass % 2]));
            }
            device.create_bind_group(&BindGroupDescriptor {
                label: Some("solari_svgf_filter"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            })
        })
        .collect();

    let (width, height) = (state.size.x.div_ceil(8), state.size.y.div_ceil(8));
    {
        let mut pass = ctx
            .command_encoder()
            .begin_compute_pass(&ComputePassDescriptor {
                label: Some("solari_svgf_temporal"),
                timestamp_writes: None,
            });
        pass.set_pipeline(&pipelines.temporal);
        pass.set_bind_group(0, &temporal, &[]);
        pass.dispatch_workgroups(width, height, 1);
    }
    // A pass of its own: the temporal one reads the picture this one writes.
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("solari_svgf_filter"),
            timestamp_writes: None,
        });
    for (pipeline, group) in pipelines.filter.iter().zip(&filter) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(width, height, 1);
    }
}

fn texture_entry(binding: u32, view: &TextureView) -> BindGroupEntry<'_> {
    BindGroupEntry {
        binding,
        resource: BindingResource::TextureView(view),
    }
}

pub(crate) fn build(app: &mut App) {
    app.register_type::<SolariSvgf>()
        .add_plugins(ExtractComponentPlugin::<SolariSvgf>::default())
        .add_systems(
            Update,
            sync_svgf.after(crate::denoiser::sync_denoiser_reasons),
        );
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .add_systems(Render, prepare_svgf.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            denoise
                .in_set(Core3dSystems::MainPass)
                .after(main_opaque_pass_3d)
                .before(main_transmissive_pass_3d)
                .before(main_transparent_pass_3d),
        );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_denoiser_shader_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("the denoiser WGSL must parse");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("the denoiser WGSL must pass validation");
        let entry_points: Vec<_> = module
            .entry_points
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert!(entry_points.contains(&"temporal"));
        for pass in FILTER_PASSES {
            assert!(entry_points.contains(&pass), "{pass} is missing");
        }
    }

    #[test]
    fn the_uniform_is_laid_out_as_the_shader_reads_it() {
        let bytes = uniform(
            Mat4::IDENTITY,
            Vec3::new(1.0, 2.0, 3.0),
            0.5,
            Vec2::new(4.0, 5.0),
            true,
        );
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!([float(0), float(60)], [1.0, 1.0]);
        assert_eq!([float(64), float(72), float(76)], [1.0, 3.0, 0.5]);
        assert_eq!([float(80), float(84), float(88)], [4.0, 5.0, 1.0]);
    }
}
