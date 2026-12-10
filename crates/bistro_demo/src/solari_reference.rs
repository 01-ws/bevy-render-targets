//! Path-traced ground truth for Solari: the picture every Solari
//! configuration is measured against.
//!
//! `BISTRO_SOLARI_REFERENCE=1` (any run) or a capture plan's
//! `reference = "pathtraced"` (see `docs/capture-plan.md`) turns it on. Then,
//! while the camera's lighting is Solari and no upscaler is selected:
//!
//! - the scene is staged exactly as for Solari: the same raytraced scene (the
//!   meshes `bevy_render_targets` gives Solari, under the same
//!   [`SolariSceneRules`]), the same lamp emission, sun, sky and exposure;
//! - Solari's real-time lighting pass does not run, and with it none of its
//!   denoisers ([`SolariLightingOff`]); AO is off under Solari anyway; TAA and
//!   its jitter are taken off the camera;
//! - after the main pass, `bevy_solari`'s path tracer (its own shader,
//!   `bevy_solari::pathtracer`, unchanged) adds one sample per pixel to an
//!   average, and the average replaces the picture wherever the depth prepass
//!   has a surface. The sky (no surface) stays the rasterised one: Bevy's
//!   atmosphere and the cloud dome, as under Solari, which also leaves the sky
//!   to the rasteriser. Bloom and tonemapping follow as for any picture.
//!
//! The average starts again whenever something it depends on changes: the
//! camera (a cut), its projection or size, the exposure, a directional light,
//! the environment light, or the scene (meshes joining or leaving it, a
//! material changing; the average then waits [`SCENE_QUIET_FRAMES`] frames
//! for the acceleration structure). [`ReferenceAccumulation`] counts the
//! samples, which a plan's `settle` waits for.
//!
//! Why the demo dispatches the path tracer itself instead of putting
//! `bevy_solari`'s `Pathtracer` component on the camera: that plugin's system
//! is ordered only after the main pass and before tonemapping, so it is
//! unordered with bloom (which it would overwrite or not, from one build to
//! the next); its sample count is in a texture no one else can read; and its
//! own reset follows `GlobalTransform` change detection only. The shader, the
//! accumulation (one sample per pixel and frame into an `rgba32float`
//! average, alpha the sample count, seeded by it) and the bindings are
//! upstream's.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use bevy::prelude::*;

/// Frames the scene has to stay as it is before the average starts: meshes
/// reach the acceleration structure some frames after they were handed over
/// (as for the AO reference).
pub(crate) const SCENE_QUIET_FRAMES: u32 = 90;

/// The reference is on for this run (`BISTRO_SOLARI_REFERENCE=1`, or a
/// plan's `reference = "pathtraced"`).
#[derive(Resource, Clone, Copy, Debug, Default)]
pub(crate) struct SolariReferenceMode;

/// On the camera while the path tracer draws its picture: TAA stays off it.
#[derive(Component, Clone, Copy, Debug, Default)]
pub(crate) struct PathTraced;

/// What the render world has added up: `samples` frames of the path tracer
/// in the average that `epoch` started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Traced {
    pub epoch: u32,
    pub samples: u32,
}

/// [`Traced`], written by the render world and read by the main world.
#[derive(Resource, Clone, Default)]
pub(crate) struct TracedShared(pub Arc<Mutex<Traced>>);

/// Everything the average depends on besides the scene: a change starts it
/// again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fingerprint {
    pub world_from_view: Mat4,
    pub clip_from_view: Mat4,
    pub viewport: UVec2,
    pub ev100: f32,
    /// Each directional light: direction, colour times illuminance.
    pub lights: Vec<[f32; 6]>,
    /// The environment light's intensity and rotation.
    pub environment: Option<(f32, Quat)>,
}

impl Fingerprint {
    /// What differs from `other`, by name; `None` when they are the same
    /// picture (within float noise).
    pub(crate) fn difference(&self, other: &Fingerprint) -> Option<&'static str> {
        if !self
            .world_from_view
            .abs_diff_eq(other.world_from_view, 1e-5)
        {
            return Some("camera");
        }
        if !self.clip_from_view.abs_diff_eq(other.clip_from_view, 1e-6)
            || self.viewport != other.viewport
        {
            return Some("projection");
        }
        if (self.ev100 - other.ev100).abs() > 1e-5 {
            return Some("exposure");
        }
        let close = |a: f32, b: f32| (a - b).abs() <= 1e-5 * a.abs().max(b.abs()).max(1.0);
        if self.lights.len() != other.lights.len()
            || self
                .lights
                .iter()
                .zip(&other.lights)
                .any(|(a, b)| a.iter().zip(b).any(|(a, b)| !close(*a, *b)))
        {
            return Some("light");
        }
        match (self.environment, other.environment) {
            (None, None) => None,
            (Some((a, ra)), Some((b, rb))) if close(a, b) && ra.abs_diff_eq(rb, 1e-6) => None,
            _ => Some("environment"),
        }
    }
}

/// The reference's bookkeeping in the main world: which average is being
/// added up, since when, and how many samples it has.
#[derive(Resource)]
pub(crate) struct ReferenceAccumulation {
    epoch: u32,
    /// When the current average started; `None` while there is none.
    started: Option<Instant>,
    last: Option<Fingerprint>,
    /// Frames since the scene last changed.
    quiet: u32,
    /// Averages started, and why the last one was.
    pub resets: u32,
    pub last_reason: &'static str,
    shared: TracedShared,
}

impl ReferenceAccumulation {
    pub(crate) fn new(shared: TracedShared) -> Self {
        Self {
            epoch: 0,
            started: None,
            last: None,
            quiet: 0,
            resets: 0,
            last_reason: "",
            shared,
        }
    }

    /// One frame: the camera's [`Fingerprint`] while the path tracer draws
    /// (`None` while it does not), and whether the scene changed. Returns why
    /// a new average starts, if one does.
    pub(crate) fn observe(
        &mut self,
        now: Instant,
        fingerprint: Option<Fingerprint>,
        scene_changed: bool,
    ) -> Option<&'static str> {
        self.quiet = if scene_changed {
            0
        } else {
            self.quiet.saturating_add(1)
        };
        let Some(fingerprint) = fingerprint else {
            self.started = None;
            self.last = None;
            return None;
        };
        let reason = if self.quiet < SCENE_QUIET_FRAMES {
            // Held until the scene has been still for long enough.
            self.started = None;
            None
        } else if self.started.is_none() {
            Some(if self.last.is_none() { "on" } else { "scene" })
        } else {
            self.last
                .as_ref()
                .and_then(|last| last.difference(&fingerprint))
        };
        self.last = Some(fingerprint);
        if let Some(reason) = reason {
            self.epoch = self.epoch.wrapping_add(1);
            self.started = Some(now);
            self.resets += 1;
            self.last_reason = reason;
        }
        reason
    }

    /// The average the render world should add to, or `None` while it should
    /// not trace (held, or off).
    pub(crate) fn epoch(&self) -> Option<u32> {
        self.started.map(|_| self.epoch)
    }

    /// Samples per pixel in the current average.
    pub(crate) fn samples(&self) -> u32 {
        let Some(epoch) = self.epoch() else {
            return 0;
        };
        let traced = *self.shared.0.lock().unwrap();
        if traced.epoch == epoch {
            traced.samples
        } else {
            0
        }
    }

    /// Seconds since the current average started.
    pub(crate) fn seconds(&self, now: Instant) -> f32 {
        self.started
            .map_or(0.0, |started| (now - started).as_secs_f32())
    }
}

#[cfg(feature = "solari")]
pub(crate) use render::SolariReferencePlugin;

#[cfg(feature = "solari")]
mod render {
    use bevy::{
        anti_alias::taa::TemporalAntiAliasing,
        asset::{embedded_asset, load_embedded_asset},
        camera::Exposure,
        core_pipeline::{
            prepass::{DepthPrepass, ViewPrepassTextures},
            schedule::{Core3d, Core3dSystems},
        },
        image::ToExtents,
        light::EnvironmentMapLight,
        render::{
            Render, RenderApp, RenderSystems,
            camera::{ExtractedCamera, TemporalJitter},
            extract_component::{ExtractComponent, ExtractComponentPlugin},
            render_resource::{
                BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
                CachedComputePipelineId, ComputePassDescriptor, ComputePipelineDescriptor,
                ImageSubresourceRange, PipelineCache, ShaderStages, StorageTextureAccess,
                TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
                TextureUsages,
                binding_types::{texture_2d, texture_depth_2d, texture_storage_2d, uniform_buffer},
            },
            renderer::{RenderContext, RenderDevice, ViewQuery},
            texture::{CachedTexture, TextureCache},
            view::{ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms},
        },
        shader::Shader,
        solari::{
            pathtracer::PathtracingPlugin,
            prelude::SolariPlugins,
            scene::{RaytracingMesh3d, RaytracingSceneBindings},
        },
    };
    use bevy_render_targets::{
        LightingTechnique, RenderFeatures, RendererCapabilities, SolariLightingOff,
        SolariSceneRules, UpscalerTechnique,
    };

    use super::*;
    use crate::{MainView, MeteringExposure};

    /// `bevy_solari`'s path tracer, which [`PathtracingPlugin`] embeds.
    const PATHTRACER_SHADER: &str = "embedded://bevy_solari/pathtracer/pathtracer.wesl";

    pub(crate) struct SolariReferencePlugin;

    impl Plugin for SolariReferencePlugin {
        fn build(&self, app: &mut App) {
            embedded_asset!(app, "solari_reference.wesl");
            let shared = TracedShared::default();
            // The path tracer's shader. The plugin's own system only runs for
            // cameras with its `Pathtracer`, which none has.
            app.add_plugins((
                PathtracingPlugin,
                ExtractComponentPlugin::<ReferenceView>::default(),
            ))
            .insert_resource(SolariReferenceMode)
            .insert_resource(ReferenceAccumulation::new(shared.clone()))
            // Solari's scene, kept while the exposure is metered in raster
            // (no rebuild of the acceleration structure after every
            // metering). Cut-out foliage as Solari has it: out of the rays.
            .insert_resource(SolariSceneRules {
                keep_without_camera: true,
                ..default()
            })
            .add_systems(Update, follow_lighting.before(crate::sync_taa))
            .add_systems(
                PostUpdate,
                track_accumulation
                    .after(TransformSystems::Propagate)
                    .after(bevy::camera::CameraUpdateSystems),
            );
            if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
                render_app.insert_resource(shared);
            }
        }

        fn finish(&self, app: &mut App) {
            let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
                return;
            };
            let features = render_app.world().resource::<RenderDevice>().features();
            let missing = SolariPlugins::required_wgpu_features().difference(features);
            if !missing.is_empty() {
                warn!(
                    "Solari reference: this GPU or graphics API lacks {missing:?}; the picture stays rasterised"
                );
                return;
            }
            render_app
                .add_systems(
                    Render,
                    prepare_textures.in_set(RenderSystems::PrepareResources),
                )
                .add_systems(
                    Core3d,
                    path_trace
                        .after(Core3dSystems::MainPass)
                        .before(Core3dSystems::EarlyPostProcess),
                );
        }
    }

    /// On the camera, for the render world: the average to add to, if any.
    #[derive(Component, Clone, Copy, Debug, ExtractComponent)]
    #[extract_app(RenderApp)]
    struct ReferenceView {
        /// `None` while the scene settles: nothing is traced.
        epoch: Option<u32>,
    }

    /// The path tracer draws while the camera's lighting is Solari, at full
    /// resolution, and the exposure is not being metered.
    #[allow(clippy::type_complexity)]
    fn follow_lighting(
        mut commands: Commands,
        capabilities: Res<RendererCapabilities>,
        cameras: Query<
            (
                Entity,
                &RenderFeatures,
                Has<PathTraced>,
                Has<MeteringExposure>,
                Has<TemporalAntiAliasing>,
            ),
            MainView,
        >,
    ) {
        for (entity, features, traced, metering, taa) in &cameras {
            let wanted = features.lighting == LightingTechnique::Solari
                && capabilities.lighting_solari
                && features.upscaler == UpscalerTechnique::Off
                && !metering;
            let mut camera = commands.entity(entity);
            if wanted {
                if !traced {
                    info!("Solari reference: the path tracer draws the picture");
                    camera.insert((PathTraced, SolariLightingOff, DepthPrepass));
                }
                if taa || !traced {
                    camera.remove::<(TemporalAntiAliasing, TemporalJitter)>();
                }
            } else if traced {
                info!("Solari reference: off (rasterised or Solari lighting draws)");
                camera.remove::<(PathTraced, SolariLightingOff, ReferenceView)>();
            }
        }
    }

    /// Starts a new average when the picture would change, and tells the
    /// render world which one to add to.
    #[allow(clippy::type_complexity, clippy::too_many_arguments)]
    fn track_accumulation(
        mut commands: Commands,
        mut accumulation: ResMut<ReferenceAccumulation>,
        cameras: Query<
            (
                Entity,
                &Camera,
                &GlobalTransform,
                &Exposure,
                Option<&EnvironmentMapLight>,
                Option<&ReferenceView>,
            ),
            (MainView, With<PathTraced>),
        >,
        lights: Query<(&DirectionalLight, &GlobalTransform)>,
        added: Query<(), Added<RaytracingMesh3d>>,
        mut removed: RemovedComponents<RaytracingMesh3d>,
        mut materials: MessageReader<AssetEvent<StandardMaterial>>,
    ) {
        let scene_changed =
            !added.is_empty() || removed.read().count() > 0 || materials.read().count() > 0;
        let camera = cameras.single().ok();
        let fingerprint = camera.and_then(|(_, camera, transform, exposure, environment, _)| {
            Some(Fingerprint {
                world_from_view: transform.to_matrix(),
                clip_from_view: camera.clip_from_view(),
                viewport: camera.physical_viewport_size()?,
                ev100: exposure.ev100,
                lights: lights
                    .iter()
                    .map(|(light, transform)| {
                        let direction = transform.forward();
                        let color = light.color.to_linear() * light.illuminance;
                        [
                            direction.x,
                            direction.y,
                            direction.z,
                            color.red,
                            color.green,
                            color.blue,
                        ]
                    })
                    .collect(),
                environment: environment.map(|light| (light.intensity, light.rotation)),
            })
        });
        let now = Instant::now();
        if let Some(reason) = accumulation.observe(now, fingerprint, scene_changed) {
            info!(
                "Solari reference: a new average ({reason}), the {}th",
                accumulation.resets
            );
        }
        if let Some((entity, .., view)) = camera {
            let epoch = accumulation.epoch();
            if view.is_none_or(|view| view.epoch != epoch) {
                commands.entity(entity).insert(ReferenceView { epoch });
            }
        }
    }

    /// The average and the path tracer's picture of it.
    #[derive(Component)]
    struct ReferenceTextures {
        accumulation: CachedTexture,
        traced: CachedTexture,
    }

    fn prepare_textures(
        mut commands: Commands,
        mut texture_cache: ResMut<TextureCache>,
        render_device: Res<RenderDevice>,
        views: Query<(Entity, &ExtractedCamera), With<ReferenceView>>,
    ) {
        for (entity, camera) in &views {
            let Some(size) = camera.physical_viewport_size else {
                continue;
            };
            let mut texture = |label: &'static str, format, usage| {
                texture_cache.get(
                    &render_device,
                    TextureDescriptor {
                        label: Some(label),
                        size: size.to_extents(),
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    },
                )
            };
            let accumulation = texture(
                "solari_reference_accumulation",
                TextureFormat::Rgba32Float,
                TextureUsages::STORAGE_BINDING,
            );
            let traced = texture(
                "solari_reference_traced",
                TextureFormat::Rgba16Float,
                TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
            );
            commands.entity(entity).insert(ReferenceTextures {
                accumulation,
                traced,
            });
        }
    }

    struct Pipelines {
        trace_layout: BindGroupLayoutDescriptor,
        trace: CachedComputePipelineId,
        composite_layout: BindGroupLayoutDescriptor,
        composite: CachedComputePipelineId,
        _shader: Handle<Shader>,
    }

    /// What the render world added up.
    #[derive(Default)]
    struct Progress {
        epoch: Option<u32>,
        /// The accumulation texture the average is in.
        texture: Option<bevy::render::render_resource::TextureId>,
        samples: u32,
    }

    #[allow(clippy::too_many_arguments)]
    fn path_trace(
        view: ViewQuery<(
            &ReferenceView,
            &ReferenceTextures,
            &ExtractedCamera,
            &ViewTarget,
            &ViewPrepassTextures,
            &ViewUniformOffset,
        )>,
        scene: Option<Res<RaytracingSceneBindings>>,
        view_uniforms: Res<ViewUniforms>,
        pipeline_cache: Res<PipelineCache>,
        asset_server: Res<AssetServer>,
        render_device: Res<RenderDevice>,
        shared: Res<TracedShared>,
        mut pipelines: Local<Option<Pipelines>>,
        mut progress: Local<Progress>,
        mut ctx: RenderContext,
    ) {
        let (reference, textures, camera, target, prepass, view_offset) = view.into_inner();
        let Some(epoch) = reference.epoch else {
            return;
        };
        let Some(scene) = scene else {
            return;
        };
        let (Some(scene_bind_group), Some(depth), Some(view_binding), Some(size)) = (
            &scene.bind_group,
            prepass.depth_only_view(),
            view_uniforms.uniforms.binding(),
            camera.physical_viewport_size,
        ) else {
            return;
        };
        // The frame the camera turns to Solari or away from it, the main
        // texture may not be one a compute pass can write yet.
        if !target
            .main_texture()
            .usage()
            .contains(TextureUsages::STORAGE_BINDING)
        {
            return;
        }

        let made = pipelines.get_or_insert_with(|| {
            // Upstream's layout (`bevy_solari::pathtracer::node`).
            let trace_layout = BindGroupLayoutDescriptor::new(
                "solari_reference_trace_layout",
                &BindGroupLayoutEntries::sequential(
                    ShaderStages::COMPUTE,
                    (
                        texture_storage_2d(
                            TextureFormat::Rgba32Float,
                            StorageTextureAccess::ReadWrite,
                        ),
                        texture_storage_2d(
                            TextureFormat::Rgba16Float,
                            StorageTextureAccess::WriteOnly,
                        ),
                        uniform_buffer::<ViewUniform>(true),
                    ),
                ),
            );
            let shader: Handle<Shader> = asset_server.load(PATHTRACER_SHADER);
            let trace = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some("solari_reference_trace".into()),
                layout: vec![scene.bind_group_layout.clone(), trace_layout.clone()],
                shader: shader.clone(),
                ..default()
            });
            let composite_layout = BindGroupLayoutDescriptor::new(
                "solari_reference_composite_layout",
                &BindGroupLayoutEntries::sequential(
                    ShaderStages::COMPUTE,
                    (
                        texture_2d(TextureSampleType::Float { filterable: false }),
                        texture_depth_2d(),
                        texture_storage_2d(
                            TextureFormat::Rgba16Float,
                            StorageTextureAccess::WriteOnly,
                        ),
                    ),
                ),
            );
            let composite = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some("solari_reference_composite".into()),
                layout: vec![composite_layout.clone()],
                shader: load_embedded_asset!(asset_server.as_ref(), "solari_reference.wesl"),
                ..default()
            });
            Pipelines {
                trace_layout,
                trace,
                composite_layout,
                composite,
                _shader: shader,
            }
        });
        let (Some(trace), Some(composite)) = (
            pipeline_cache.get_compute_pipeline(made.trace),
            pipeline_cache.get_compute_pipeline(made.composite),
        ) else {
            return;
        };

        let trace_bind_group = render_device.create_bind_group(
            "solari_reference_trace_bind_group",
            &pipeline_cache.get_bind_group_layout(&made.trace_layout),
            &BindGroupEntries::sequential((
                &textures.accumulation.default_view,
                &textures.traced.default_view,
                view_binding,
            )),
        );
        let composite_bind_group = render_device.create_bind_group(
            "solari_reference_composite_bind_group",
            &pipeline_cache.get_bind_group_layout(&made.composite_layout),
            &BindGroupEntries::sequential((
                &textures.traced.default_view,
                depth,
                target.get_unsampled_color_attachment().view,
            )),
        );

        let encoder = ctx.command_encoder();
        // A new average, or a new texture (the cache's may hold anything).
        let texture = textures.accumulation.texture.id();
        if progress.epoch != Some(epoch) || progress.texture != Some(texture) {
            encoder.clear_texture(
                &textures.accumulation.texture,
                &ImageSubresourceRange::default(),
            );
            *progress = Progress {
                epoch: Some(epoch),
                texture: Some(texture),
                samples: 0,
            };
        }
        let groups = (size.x.div_ceil(8), size.y.div_ceil(8), 1);
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("solari_reference_trace"),
                timestamp_writes: None,
            });
            pass.set_pipeline(trace);
            pass.set_bind_group(0, scene_bind_group, &[]);
            pass.set_bind_group(1, &trace_bind_group, &[view_offset.offset]);
            pass.dispatch_workgroups(groups.0, groups.1, groups.2);
        }
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
                label: Some("solari_reference_composite"),
                timestamp_writes: None,
            });
            pass.set_pipeline(composite);
            pass.set_bind_group(0, &composite_bind_group, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, groups.2);
        }
        progress.samples += 1;
        *shared.0.lock().unwrap() = Traced {
            epoch,
            samples: progress.samples,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn fingerprint() -> Fingerprint {
        Fingerprint {
            world_from_view: Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)),
            clip_from_view: Mat4::from_scale(Vec3::new(0.97, 1.73, 0.1)),
            viewport: UVec2::new(3840, 2160),
            ev100: 9.5,
            lights: vec![[0.0, -1.0, 0.0, 1e5, 9e4, 8e4]],
            environment: Some((0.35, Quat::IDENTITY)),
        }
    }

    /// The render world adds one sample a frame to the epoch it was given.
    fn render(accumulation: &ReferenceAccumulation) {
        if let Some(epoch) = accumulation.epoch() {
            let mut traced = accumulation.shared.0.lock().unwrap();
            if traced.epoch != epoch {
                *traced = Traced { epoch, samples: 0 };
            }
            traced.samples += 1;
        }
    }

    #[test]
    fn the_average_waits_for_a_still_scene_then_counts_samples() {
        let mut accumulation = ReferenceAccumulation::new(TracedShared::default());
        let start = Instant::now();
        // The scene is still coming in: nothing is traced.
        for _ in 0..20 {
            assert_eq!(accumulation.observe(start, Some(fingerprint()), true), None);
            render(&accumulation);
            assert_eq!(accumulation.epoch(), None);
            assert_eq!(accumulation.samples(), 0);
        }
        let mut started = None;
        for frame in 0..SCENE_QUIET_FRAMES + 10 {
            let now = start + Duration::from_millis(u64::from(frame) * 10);
            if let Some(reason) = accumulation.observe(now, Some(fingerprint()), false) {
                assert_eq!(reason, "scene");
                started = Some(now);
            }
            render(&accumulation);
        }
        assert!(started.is_some());
        assert_eq!(accumulation.resets, 1);
        assert_eq!(accumulation.samples(), 11);
        let now = started.unwrap() + Duration::from_secs(2);
        assert!((accumulation.seconds(now) - 2.0).abs() < 1e-3);
    }

    #[test]
    fn a_cut_or_a_new_exposure_starts_again_and_nothing_else_does() {
        let mut accumulation = ReferenceAccumulation::new(TracedShared::default());
        let now = Instant::now();
        for _ in 0..SCENE_QUIET_FRAMES + 5 {
            accumulation.observe(now, Some(fingerprint()), false);
            render(&accumulation);
        }
        let samples = accumulation.samples();
        assert!(samples > 0);
        // Float noise in the camera's matrix is not a cut.
        let mut noisy = fingerprint();
        noisy.world_from_view.w_axis.x += 1e-7;
        assert_eq!(accumulation.observe(now, Some(noisy), false), None);
        render(&accumulation);
        assert_eq!(accumulation.samples(), samples + 1);

        let mut cut = fingerprint();
        cut.world_from_view = Mat4::from_translation(Vec3::new(5.0, 2.0, 3.0));
        assert_eq!(
            accumulation.observe(now, Some(cut.clone()), false),
            Some("camera")
        );
        assert_eq!(accumulation.samples(), 0);
        render(&accumulation);
        assert_eq!(accumulation.samples(), 1);

        let mut exposed = cut.clone();
        exposed.ev100 = 7.25;
        assert_eq!(
            accumulation.observe(now, Some(exposed.clone()), false),
            Some("exposure")
        );
        let mut sun = exposed.clone();
        sun.lights[0][3] *= 1.1;
        assert_eq!(
            accumulation.observe(now, Some(sun.clone()), false),
            Some("light")
        );
        let mut sky = sun.clone();
        sky.environment = Some((0.5, Quat::IDENTITY));
        assert_eq!(
            accumulation.observe(now, Some(sky.clone()), false),
            Some("environment")
        );
        let mut wider = sky.clone();
        wider.clip_from_view = Mat4::from_scale(Vec3::new(0.78, 1.39, 0.1));
        assert_eq!(
            accumulation.observe(now, Some(wider.clone()), false),
            Some("projection")
        );
        assert_eq!(accumulation.resets, 6);

        // Off (metering), then on again: a new average.
        assert_eq!(accumulation.observe(now, None, false), None);
        assert_eq!(accumulation.epoch(), None);
        assert_eq!(accumulation.samples(), 0);
        assert_eq!(accumulation.observe(now, Some(wider), false), Some("on"));
    }
}
