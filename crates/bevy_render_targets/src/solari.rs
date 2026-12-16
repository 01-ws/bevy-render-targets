//! Solari, Bevy's raytraced lighting (`bevy_solari`), as a lighting target.
//!
//! [`RenderFeatures::lighting`] selects it per camera, like an AO technique or
//! an upscaler. Selecting it does what `bevy_solari` asks of an app:
//!
//! - the camera gets [`SolariLighting`], a main texture the lighting pass can
//!   write to, and no MSAA; Solari's required components add the deferred,
//!   depth and motion-vector prepasses;
//! - opaque materials render deferred (Solari lights the G-buffer) for as long
//!   as a camera uses it, and forward again afterwards;
//! - every mesh with a `StandardMaterial` that rays should hit gets a
//!   [`RaytracingMesh3d`], after its vertex layout is made the one Solari
//!   reads (position, normal, UV, tangent; 32-bit indices).
//!
//! What Solari itself does not do (as of Bevy 0.20) stays visible here: it has
//! no denoiser of its own (it expects DLSS Ray Reconstruction; TAA or a
//! temporal upscaler averages some of the noise), rays treat every surface as
//! opaque (see [`SolariSceneRules`] for what that means for cut-out foliage),
//! and point, spot and area lights do not light anything; emissive meshes,
//! directional lights, the atmosphere and environment maps do. So while a
//! camera uses Solari, every area light (`RectLight`) and point light gets an
//! emissive stand-in of its shape and light ([`SolariLightStandIn`]): a panel
//! facing the way the light does, or a small ball. It is in the raytraced
//! scene only (no `Mesh3d`): it lights, and the camera does not see it, as the
//! light itself is not seen. [`NoSolariStandIn`] keeps one from a light whose
//! glow is already a mesh (a lamp's glass); spot lights get none. A material's
//! `emissive` is radiance in the scene's own units there: it is multiplied by
//! the camera's exposure, whatever `emissive_exposure_weight` says.
//!
//! Where the GPU or the graphics API has no ray queries, the selection is
//! kept, the camera renders with the rasterised lighting, and
//! [`LightingReasons::solari`] says why.
//!
//! # What the first use costs for good
//!
//! Switching Solari off gives back what belongs to the camera (its prepasses,
//! its lighting pass and their textures, the deferred materials) but not the
//! raytraced scene's geometry. The first time a camera uses Solari:
//!
//! - each mesh that joins the scene is converted in place to Solari's layout:
//!   tangents are generated, 16-bit indices widened to 32 bits, a second UV
//!   set dropped. The rasterised lighting draws the converted mesh from then
//!   on; the mesh is not converted back.
//! - `bevy_solari` builds a bottom-level acceleration structure (BLAS) for
//!   every mesh with that layout, whether or not anything traces it, and
//!   keeps it until the mesh changes or is dropped. A mesh that has the
//!   layout when it loads gets its BLAS then, with or without Solari.
//! - the top-level structure's instance buffers keep the size of the most
//!   instances they held.
//!
//! So the first activation adds a fixed amount of GPU memory (the BLASes,
//! wider index buffers, tangents) for the rest of the run, and is logged with
//! the size of the converted geometry; a later activation adds only meshes
//! not seen before, and switching off returns to that level. The conversion
//! is lazy on purpose: converting at load would charge every run on a
//! ray-query GPU for a lighting most never select, and converting back on
//! each switch would upload every mesh and rebuild every BLAS each time.

use bevy::{
    camera::CameraMainTextureUsages,
    core_pipeline::prepass::{
        DeferredPrepass, DeferredPrepassDoubleBuffer, DepthPrepassDoubleBuffer, MotionVectorPrepass,
    },
    ecs::world::EntityWorldMut,
    mesh::Indices,
    pbr::DefaultOpaqueRendererMethod,
    platform::collections::{HashMap, HashSet},
    prelude::*,
    render::{
        render_resource::{TextureUsages, WgpuFeatures},
        renderer::{RenderAdapterInfo, RenderDevice},
        RenderApp,
    },
    solari::prelude::{RaytracingMesh3d, SolariLighting, SolariPlugins},
};

use crate::{LightingReasons, LightingTechnique, RenderFeatures, RendererCapabilities};

/// Solari panics on an emissive mesh with more triangles than this.
const MAX_EMISSIVE_TRIANGLES: usize = 65_535;

/// On a camera that this crate switched to Solari; remembers what to undo.
#[derive(Component, Clone, Copy, Debug)]
pub struct SolariCamera {
    /// The camera's main-texture usages before Solari.
    previous_usages: Option<TextureUsages>,
    /// The camera had its own deferred prepass.
    had_deferred_prepass: bool,
    /// The camera had its own motion-vector prepass. `SolariLighting`
    /// requires one; without this it stayed after Solari, with its texture
    /// and its pass, on a camera nothing else asked it of.
    had_motion_vector_prepass: bool,
    previous_msaa: Option<Msaa>,
}

/// On a mesh entity that this crate gave a [`RaytracingMesh3d`].
#[derive(Component, Clone, Copy, Debug)]
pub struct SolariMesh;

/// Put this on a mesh entity to keep it out of the raytraced scene (rays pass
/// through it, and it is not a light).
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct NoRaytracing;

/// Put this on a point or area light whose light Solari already has from an
/// emissive mesh (a lamp's glowing glass): it gets no stand-in.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct NoSolariStandIn;

/// The emissive mesh that lights for a point or area light under Solari,
/// which does not light with those lights itself. A child of its light.
#[derive(Component, Clone, Copy, Debug)]
pub struct SolariLightStandIn {
    /// The light's radiance per lumen: 1 / (pi * area) for a panel, the same
    /// over a ball's surface for a point light.
    per_lumen: f32,
}

/// On a light that has a [`SolariLightStandIn`]: that entity.
#[derive(Component, Clone, Copy, Debug)]
struct StandInOf(Entity);

/// A point light with no radius of its own gets a ball this big, in metres.
const POINT_STAND_IN_RADIUS: f32 = 0.05;

/// On a camera whose [`RenderFeatures::lighting`] is Solari: everything is
/// set up for Solari (the raytraced scene, a main texture a compute pass can
/// write, no MSAA, and whatever an application stages for it), but Solari's
/// real-time lighting pass, and with it its denoisers, does not run. The
/// rasterised lighting draws the picture unless an application's own pass
/// replaces it: a path-traced reference to measure Solari against.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct SolariLightingOff;

pub(crate) fn build(app: &mut App) {
    // Solari's plugin makes every opaque material deferred, for the whole app.
    // Here that only holds while a camera uses Solari.
    let method = app
        .world()
        .get_resource::<DefaultOpaqueRendererMethod>()
        .cloned();
    app.add_plugins(SolariPlugins);
    app.insert_resource(method.unwrap_or_else(DefaultOpaqueRendererMethod::forward));
    app.init_resource::<SolariSceneRules>()
        .init_resource::<SolariSceneProgress>()
        .add_systems(Update, sync_lighting.after(crate::sync_ao_technique))
        // After the welding: Solari is given a scene file's mesh as it will
        // stay, not one that is changed again after it (weld.rs).
        .add_systems(
            PostUpdate,
            (
                sync_raytracing_meshes.after(crate::weld::WeldSystems),
                sync_light_stand_ins,
            ),
        );
}

/// Radiance per lumen of a one-sided panel `width` by `height`: what Bevy gives a `RectLight`
/// (its lumens over pi times its area).
pub fn panel_radiance_per_lumen(width: f32, height: f32) -> f32 {
    1.0 / (std::f32::consts::PI * (width * height).max(1e-6))
}

/// Radiance per lumen of a ball of `radius` that sends its light out evenly: the lumens over
/// 4 pi are its candela, over pi r^2 its radiance.
pub fn ball_radiance_per_lumen(radius: f32) -> f32 {
    1.0 / (4.0 * std::f32::consts::PI * std::f32::consts::PI * radius.max(1e-3).powi(2))
}

/// The stand-in's shapes: a square a metre across facing +Z, and a ball a metre across, in
/// Solari's vertex layout.
#[derive(Default)]
struct StandInShapes(Option<(Handle<Mesh>, Handle<Mesh>)>);

/// Gives every point and area light an emissive stand-in while a camera uses Solari, keeps its
/// light the light's (its lumens, its colour, whether it is shown), and takes the stand-ins
/// away afterwards.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn sync_light_stand_ins(
    mut commands: Commands,
    cameras: Query<(), With<SolariCamera>>,
    rects: Query<
        (Entity, &bevy::light::RectLight, &InheritedVisibility, Option<&StandInOf>),
        Without<NoSolariStandIn>,
    >,
    points: Query<
        (Entity, &PointLight, &InheritedVisibility, Option<&StandInOf>),
        Without<NoSolariStandIn>,
    >,
    had: Query<(Entity, &StandInOf)>,
    stand_ins: Query<(&SolariLightStandIn, &MeshMaterial3d<StandardMaterial>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut shapes: Local<StandInShapes>,
) {
    if cameras.is_empty() {
        for (light, of) in &had {
            commands.entity(of.0).despawn();
            commands.entity(light).remove::<StandInOf>();
        }
        return;
    }
    let (square, ball) = shapes
        .0
        .get_or_insert_with(|| {
            let mut square = Rectangle::new(1.0, 1.0).mesh().build();
            let mut ball = Sphere::new(0.5).mesh().ico(2).expect("a small icosphere");
            make_ready(&mut square);
            make_ready(&mut ball);
            (meshes.add(square), meshes.add(ball))
        })
        .clone();

    // What each light gives: its colour times its lumens, none while it is hidden.
    let emitted = |color: Color, lumens: f32, shown: bool| -> LinearRgba {
        let linear = color.to_linear();
        let lumens = if shown { lumens.max(0.0) } else { 0.0 };
        LinearRgba::rgb(linear.red * lumens, linear.green * lumens, linear.blue * lumens)
    };
    let mut keep = |light: Entity,
                    of: Option<&StandInOf>,
                    light_out: LinearRgba,
                    make: &dyn Fn() -> (Transform, Handle<Mesh>, f32)| {
        match of.and_then(|of| stand_ins.get(of.0).ok()) {
            Some((stand_in, material)) => {
                let wanted = light_out * stand_in.per_lumen;
                if materials
                    .get(&material.0)
                    .is_some_and(|current| current.emissive != wanted)
                {
                    if let Some(mut current) = materials.get_mut(&material.0) {
                        current.emissive = wanted;
                    }
                }
            }
            None => {
                let (transform, mesh, per_lumen) = make();
                let material = materials.add(StandardMaterial {
                    base_color: Color::BLACK,
                    emissive: light_out * per_lumen,
                    unlit: true,
                    ..default()
                });
                let stand_in = commands
                    .spawn((
                        SolariLightStandIn { per_lumen },
                        RaytracingMesh3d(mesh),
                        MeshMaterial3d(material),
                        transform,
                        ChildOf(light),
                        Name::new("Solari light stand-in"),
                    ))
                    .id();
                commands.entity(light).insert(StandInOf(stand_in));
            }
        }
    };
    for (light, rect, shown, of) in &rects {
        let (width, height) = (rect.width.max(1e-3), rect.height.max(1e-3));
        keep(light, of, emitted(rect.color, rect.intensity, shown.get()), &|| {
            (
                // The square faces +Z; the light shines along its -Z.
                Transform::from_rotation(Quat::from_rotation_y(std::f32::consts::PI))
                    .with_scale(Vec3::new(width, height, 1.0)),
                square.clone(),
                panel_radiance_per_lumen(width, height),
            )
        });
    }
    for (light, point, shown, of) in &points {
        let radius = if point.radius > 0.0 {
            point.radius
        } else {
            POINT_STAND_IN_RADIUS
        };
        keep(light, of, emitted(point.color, point.intensity, shown.get()), &|| {
            (
                Transform::from_scale(Vec3::splat(radius * 2.0)),
                ball.clone(),
                ball_radiance_per_lumen(radius),
            )
        });
    }
}

/// The device features Solari needs, in words.
const REQUIRED: [(WgpuFeatures, &str); 5] = [
    (WgpuFeatures::EXPERIMENTAL_RAY_QUERY, "ray queries"),
    (WgpuFeatures::BUFFER_BINDING_ARRAY, "arrays of buffers"),
    (WgpuFeatures::TEXTURE_BINDING_ARRAY, "arrays of textures"),
    (
        WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
        "non-uniform indexing",
    ),
    (
        WgpuFeatures::PARTIALLY_BOUND_BINDING_ARRAY,
        "partially bound arrays",
    ),
];

/// How many lights a pixel looks at before it picks the one it traces a ray
/// to. ReSTIR keeps a good pick over frames and neighbours, so Bevy's 8 are
/// plenty. Without it, in a scene with hundreds of lamps, 8 rarely include the
/// sun: sunlit ground gets one very bright sample in twenty-odd frames, which
/// no denoiser averages well. Looking at more costs no rays.
fn primary_di_samples(restir: bool) -> u32 {
    if restir {
        SolariLighting::default().primary_di_samples
    } else {
        32
    }
}

/// Why Solari cannot run on a device that lacks `missing`.
fn missing_reason(missing: WgpuFeatures, directx: bool) -> String {
    let mut names: Vec<&str> = REQUIRED
        .iter()
        .filter(|(feature, _)| missing.contains(*feature))
        .map(|(_, name)| *name)
        .collect();
    if names.is_empty() {
        names.push("a feature it needs");
    }
    let hint = if directx && !missing.contains(WgpuFeatures::EXPERIMENTAL_RAY_QUERY) {
        "; wgpu has them on Vulkan"
    } else {
        ""
    };
    format!("this GPU or graphics API lacks {}{hint}", names.join(", "))
}

pub(crate) fn finish(app: &mut App) {
    let missing = app.get_sub_app(RenderApp).and_then(|render_app| {
        let features = render_app
            .world()
            .get_resource::<RenderDevice>()?
            .features();
        Some(SolariPlugins::required_wgpu_features().difference(features))
    });
    let directx = app.get_sub_app(RenderApp).is_some_and(|render_app| {
        render_app
            .world()
            .get_resource::<RenderAdapterInfo>()
            .is_some_and(|info| info.backend.to_str() == "dx12")
    });
    let reason = match missing {
        None => Some("no renderer".to_string()),
        Some(missing) if missing.is_empty() => None,
        Some(missing) => Some(missing_reason(missing, directx)),
    };
    let mut capabilities = *app.world().resource::<RendererCapabilities>();
    capabilities.lighting_solari = reason.is_none();
    app.insert_resource(capabilities);
    app.world_mut().resource_mut::<LightingReasons>().solari = reason;
}

/// Whether a camera with these features renders with Solari.
pub fn solari_wanted(features: &RenderFeatures, capabilities: &RendererCapabilities) -> bool {
    features.lighting == LightingTechnique::Solari && capabilities.lighting_solari
}

#[allow(clippy::type_complexity)]
fn sync_lighting(
    mut commands: Commands,
    capabilities: Res<RendererCapabilities>,
    mut cameras: Query<
        (
            Entity,
            &RenderFeatures,
            Option<&mut SolariLighting>,
            Option<&SolariCamera>,
            Option<&CameraMainTextureUsages>,
            Option<&Msaa>,
            Has<DeferredPrepass>,
            Has<MotionVectorPrepass>,
            Has<SolariLightingOff>,
        ),
        With<Camera3d>,
    >,
    mut method: ResMut<DefaultOpaqueRendererMethod>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut deferred: Local<bool>,
) {
    let mut any = false;
    for (entity, features, lighting, ours, usages, msaa, has_deferred, has_motion, pass_off) in
        &mut cameras
    {
        let wanted = solari_wanted(features, &capabilities);
        any |= wanted;
        let lighting_pass = || SolariLighting {
            restir: features.solari_restir,
            primary_di_samples: primary_di_samples(features.solari_restir),
            ..default()
        };
        match (wanted, lighting, ours) {
            // Set up for Solari, without its lighting pass.
            (true, Some(_), Some(_)) if pass_off => {
                commands.entity(entity).remove::<SolariLighting>();
            }
            (true, None, Some(_)) if pass_off => {}
            // The pass back on a camera set up already.
            (true, None, Some(_)) => {
                commands.entity(entity).insert(lighting_pass());
            }
            (true, None, None) => {
                let mut with_storage = usages.copied().unwrap_or_default();
                with_storage.0 |= TextureUsages::STORAGE_BINDING;
                let mut camera = commands.entity(entity);
                camera.insert((
                    with_storage,
                    Msaa::Off,
                    SolariCamera {
                        previous_usages: usages.map(|usages| usages.0),
                        had_deferred_prepass: has_deferred,
                        had_motion_vector_prepass: has_motion,
                        previous_msaa: msaa.copied(),
                    },
                ));
                if !pass_off {
                    camera.insert(lighting_pass());
                }
            }
            (true, Some(mut lighting), _) => {
                if lighting.restir != features.solari_restir {
                    lighting.restir = features.solari_restir;
                    lighting.primary_di_samples = primary_di_samples(features.solari_restir);
                    lighting.reset = true;
                }
            }
            (false, _, Some(ours)) => {
                let mut camera = commands.entity(entity);
                camera.remove::<(
                    SolariLighting,
                    SolariCamera,
                    DeferredPrepassDoubleBuffer,
                    DepthPrepassDoubleBuffer,
                )>();
                if !ours.had_deferred_prepass {
                    camera.remove::<DeferredPrepass>();
                }
                if !ours.had_motion_vector_prepass {
                    // Decided when the command is applied: a temporal
                    // technique another system inserts this frame
                    // (`sync_upscaler`, an application's TAA) still needs it.
                    camera.queue(|mut camera: EntityWorldMut| {
                        if !needs_motion_vectors(&camera) {
                            camera.remove::<MotionVectorPrepass>();
                        }
                    });
                }
                match ours.previous_usages {
                    Some(usages) => camera.insert(CameraMainTextureUsages(usages)),
                    None => camera.remove::<CameraMainTextureUsages>(),
                };
                if let Some(msaa) = ours.previous_msaa {
                    camera.insert(msaa);
                }
            }
            (false, _, None) => {}
        }
    }

    if any != *deferred {
        *deferred = any;
        *method = if any {
            DefaultOpaqueRendererMethod::deferred()
        } else {
            DefaultOpaqueRendererMethod::forward()
        };
        // Materials pick the method up when they are prepared again. Each
        // switch prepares every material again; the pipelines of each method
        // are specialised the first time only (the pipeline cache keeps
        // them). Bevy 0.20 has no stable alternative: a deferred material is
        // drawn on no view without a deferred prepass (the forward opaque
        // phases skip it), and a forward one is missing from the G-buffer
        // Solari lights.
        for _ in materials.iter_mut() {}
    }
}

/// Whether something other than Solari on this camera reads the
/// motion-vector prepass: TAA, an upscaler or frame generation, which each
/// require it.
fn needs_motion_vectors(camera: &EntityWorldMut) -> bool {
    #[cfg(feature = "upscaling")]
    let temporal = camera.contains::<bevy_upscalers::Upscaling>()
        || camera.contains::<bevy_upscalers::FrameGeneration>();
    #[cfg(not(feature = "upscaling"))]
    let temporal = false;
    temporal || camera.contains::<bevy::anti_alias::taa::TemporalAntiAliasing>()
}

/// Which meshes join the raytraced scene.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SolariSceneRules {
    /// Alpha-masked materials (foliage cards, fences) block rays. Solari has
    /// no alpha test, so a masked card blocks them as its whole quad and a
    /// tree becomes a solid, self-shadowed blob. Off by default: masked
    /// meshes then neither cast nor receive raytraced shadows.
    pub masked_block_rays: bool,
    /// Keep the scene in the acceleration structure while no camera is lit by
    /// Solari, for an application's own raytraced pass. Off by default: the
    /// meshes leave the top-level structure, so nothing is traced or rebuilt.
    /// The meshes keep Solari's layout and their BLASes, and the top-level
    /// buffers keep their size (see the module documentation).
    pub keep_without_camera: bool,
}

/// What [`sync_raytracing_meshes`] remembers between frames.
#[derive(Default)]
struct SceneState {
    /// Meshes with the layout Solari reads, and their triangle counts.
    ready: HashMap<AssetId<Mesh>, usize>,
    /// Meshes that cannot get that layout.
    unusable: HashSet<AssetId<Mesh>>,
    /// Entities looked at and left out; looked at again when a material or
    /// the rules change.
    rejected: HashSet<Entity>,
    /// Meshes converted to Solari's layout this run, for the log.
    converted: Converted,
}

/// What converting meshes to Solari's layout added, for good (see the module
/// documentation).
#[derive(Default)]
struct Converted {
    meshes: usize,
    triangles: usize,
    /// Vertex and index bytes before and after.
    before: usize,
    after: usize,
    /// `meshes` when it was last logged.
    logged: usize,
}

/// A mesh's vertex and index data, in bytes.
fn geometry_bytes(mesh: &Mesh) -> usize {
    mesh.get_vertex_buffer_size() + mesh.get_index_buffer_bytes().map_or(0, <[u8]>::len)
}

/// How many meshes [`sync_raytracing_meshes`] has still to look at, while a
/// camera uses Solari (0 otherwise): the raytraced scene is incomplete until
/// it is 0. [`crate::RenderReadiness`] waits for it.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SolariSceneProgress {
    pub pending: usize,
}

/// Gives the scene's meshes to Solari while a camera uses it, and takes them
/// back afterwards. Preparing a mesh can mean generating tangents, so a frame
/// only does a few milliseconds of it.
///
/// Runs after `Update`, so that a material an app changed this frame (a lamp
/// switched on) is judged before Solari sees it.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn sync_raytracing_meshes(
    mut commands: Commands,
    cameras: Query<(), With<SolariCamera>>,
    rules: Res<SolariSceneRules>,
    candidates: Query<
        (Entity, &Mesh3d, &MeshMaterial3d<StandardMaterial>),
        (Without<RaytracingMesh3d>, Without<NoRaytracing>),
    >,
    ours: Query<(Entity, &Mesh3d, &MeshMaterial3d<StandardMaterial>), With<SolariMesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
    materials: Res<Assets<StandardMaterial>>,
    mut progress: ResMut<SolariSceneProgress>,
    mut state: Local<SceneState>,
) {
    if cameras.is_empty() && !rules.keep_without_camera {
        for (entity, ..) in &ours {
            commands
                .entity(entity)
                .remove::<(RaytracingMesh3d, SolariMesh)>();
        }
        state.rejected.clear();
        progress.set_if_neq(SolariSceneProgress { pending: 0 });
        return;
    }

    if materials.is_changed() || rules.is_changed() {
        // A material may have become glass, or a light on a mesh too big to
        // be one; and what was left out may fit now.
        state.rejected.clear();
        for (entity, mesh_handle, material_handle) in &ours {
            let fits = materials.get(&material_handle.0).is_some_and(|material| {
                let triangles = state.ready.get(&mesh_handle.id()).copied().unwrap_or(0);
                material_joins(material, *rules) && light_fits(material, triangles)
            });
            if !fits {
                commands
                    .entity(entity)
                    .remove::<(RaytracingMesh3d, SolariMesh)>();
            }
        }
    }

    let start = std::time::Instant::now();
    let mut joined = 0;
    for (entity, mesh_handle, material_handle) in &candidates {
        if state.rejected.contains(&entity) {
            continue;
        }
        let Some(material) = materials.get(&material_handle.0) else {
            continue;
        };
        let id = mesh_handle.id();
        if !material_joins(material, *rules) || state.unusable.contains(&id) {
            state.rejected.insert(entity);
            continue;
        }
        let triangles = match state.ready.get(&id) {
            Some(triangles) => *triangles,
            None => {
                let Some(mesh) = meshes.get(id) else {
                    continue;
                };
                let fits = mesh_fits(mesh);
                let ready = fits && mesh_is_ready(mesh);
                let triangles = triangle_count(mesh);
                let usable = fits
                    && (ready
                        || meshes.get_mut(id).is_some_and(|mut mesh| {
                            let before = geometry_bytes(&mesh);
                            let made = make_ready(&mut mesh);
                            if made {
                                let converted = &mut state.converted;
                                converted.meshes += 1;
                                converted.triangles += triangles;
                                converted.before += before;
                                converted.after += geometry_bytes(&mesh);
                            }
                            made
                        }));
                if !usable {
                    state.unusable.insert(id);
                    state.rejected.insert(entity);
                    continue;
                }
                state.ready.insert(id, triangles);
                triangles
            }
        };
        if !light_fits(material, triangles) {
            state.rejected.insert(entity);
            continue;
        }
        commands
            .entity(entity)
            .insert((RaytracingMesh3d(mesh_handle.0.clone()), SolariMesh));
        joined += 1;
        if start.elapsed().as_millis() > 6 {
            break;
        }
    }
    // The ones still without a decision (left for the next frame, or waiting
    // for their mesh or material to load).
    let pending = candidates
        .iter()
        .filter(|(entity, ..)| !state.rejected.contains(entity))
        .count()
        .saturating_sub(joined);
    progress.set_if_neq(SolariSceneProgress { pending });
    let converted = &mut state.converted;
    if pending == 0 && converted.meshes > converted.logged {
        converted.logged = converted.meshes;
        const MIB: f64 = 1024.0 * 1024.0;
        info!(
            "solari: {} meshes ({} triangles) converted to the raytracing layout, \
             {:.1} -> {:.1} MiB of vertex and index data; they keep it, and their BLASes, \
             until the app exits",
            converted.meshes,
            converted.triangles,
            converted.before as f64 / MIB,
            converted.after as f64 / MIB,
        );
    }
}

/// A material that emits light: a light source for Solari.
pub fn material_emits(material: &StandardMaterial) -> bool {
    material.emissive.red > 0.0 || material.emissive.green > 0.0 || material.emissive.blue > 0.0
}

/// Rays treat every surface as opaque, so glass and other blended or
/// transmissive surfaces stay out of the raytraced scene: light passes
/// through them. Masked surfaces follow [`SolariSceneRules`]: where cut-outs
/// block rays, a leaf that also lets some light through its body
/// (`diffuse_transmission`) is still a leaf in the way.
pub fn material_blocks_rays(material: &StandardMaterial, rules: SolariSceneRules) -> bool {
    let clear = material.specular_transmission > 0.0;
    match material.alpha_mode {
        AlphaMode::Opaque => !clear && material.diffuse_transmission <= 0.0,
        AlphaMode::Mask(_) => rules.masked_block_rays && !clear,
        _ => false,
    }
}

/// Whether a mesh with this material joins the raytraced scene: it blocks
/// rays, or it is a light (lamp glass lights the scene whatever its blending).
pub fn material_joins(material: &StandardMaterial, rules: SolariSceneRules) -> bool {
    material_emits(material) || material_blocks_rays(material, rules)
}

/// Solari's limit on the size of a mesh that is a light.
fn light_fits(material: &StandardMaterial, triangles: usize) -> bool {
    !material_emits(material) || triangles <= MAX_EMISSIVE_TRIANGLES
}

fn triangle_count(mesh: &Mesh) -> usize {
    mesh.indices().map_or(mesh.count_vertices(), Indices::len) / 3
}

/// A mesh Solari can take, apart from what [`make_ready`] changes.
fn mesh_fits(mesh: &Mesh) -> bool {
    use bevy::mesh::PrimitiveTopology;
    mesh.enable_raytracing
        && mesh.primitive_topology() == PrimitiveTopology::TriangleList
        && mesh.contains_attribute(Mesh::ATTRIBUTE_POSITION)
        && mesh.contains_attribute(Mesh::ATTRIBUTE_NORMAL)
        && !mesh.contains_attribute(Mesh::ATTRIBUTE_COLOR)
        && !mesh.contains_attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
        && triangle_count(mesh) > 0
}

/// The vertex layout and index type Solari reads.
fn mesh_is_ready(mesh: &Mesh) -> bool {
    mesh.contains_attribute(Mesh::ATTRIBUTE_UV_0)
        && mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT)
        && !mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1)
        && matches!(mesh.indices(), Some(Indices::U32(_)))
}

/// Gives a mesh that layout: adds UVs and tangents where missing, drops a
/// second UV set, widens 16-bit indices. `false` if it cannot be done.
pub fn make_ready(mesh: &mut Mesh) -> bool {
    let vertices = mesh.count_vertices();
    if mesh.indices().is_none() {
        mesh.insert_indices(Indices::U32((0..vertices as u32).collect()));
    }
    if let Some(indices @ Indices::U16(_)) = mesh.indices_mut() {
        *indices = Indices::U32(indices.iter().map(|index| index as u32).collect());
    }
    if !mesh.contains_attribute(Mesh::ATTRIBUTE_UV_0) {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0_f32, 0.0]; vertices]);
        if !mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT) {
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_TANGENT,
                vec![[0.0_f32, 0.0, 0.0, 0.0]; vertices],
            );
        }
    }
    if !mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT) && mesh.generate_tangents().is_err() {
        return false;
    }
    mesh.remove_attribute(Mesh::ATTRIBUTE_UV_1);
    mesh_is_ready(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::PrimitiveTopology;

    fn triangle() -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0_f32, 0.0, 1.0]; 3])
        .with_inserted_indices(Indices::U16(vec![0, 1, 2]))
    }

    #[test]
    fn a_plain_mesh_is_made_ready() {
        let mut mesh = triangle();
        assert!(mesh_fits(&mesh));
        assert!(!mesh_is_ready(&mesh));
        assert!(make_ready(&mut mesh));
        assert!(matches!(mesh.indices(), Some(Indices::U32(indices)) if indices == &[0, 1, 2]));
        assert!(mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT));
    }

    #[test]
    fn tangents_come_from_the_uvs_and_a_second_uv_set_goes() {
        let mut mesh = triangle()
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[0.0_f32, 0.0], [1.0, 0.0], [0.0, 1.0]],
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0_f32, 0.0]; 3]);
        assert!(make_ready(&mut mesh));
        assert!(!mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1));
        assert!(mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT));
    }

    #[test]
    fn glass_and_big_emissive_meshes_stay_out() {
        let glass = StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            ..default()
        };
        let rules = SolariSceneRules::default();
        assert!(!material_joins(&glass, rules));
        let transmissive = StandardMaterial {
            specular_transmission: 0.9,
            ..default()
        };
        assert!(!material_joins(&transmissive, rules));
        assert!(material_joins(&StandardMaterial::default(), rules));

        // Cut-out cards only on request; lamp glass always, as a light.
        let leaves = StandardMaterial {
            alpha_mode: AlphaMode::Mask(0.5),
            ..default()
        };
        assert!(!material_joins(&leaves, rules));
        assert!(material_joins(
            &leaves,
            SolariSceneRules {
                masked_block_rays: true,
                ..default()
            }
        ));
        // Leaves that let light through their bodies are still in the way.
        let translucent_leaves = StandardMaterial {
            diffuse_transmission: 0.4,
            ..leaves.clone()
        };
        assert!(!material_joins(&translucent_leaves, rules));
        assert!(material_joins(
            &translucent_leaves,
            SolariSceneRules {
                masked_block_rays: true,
                ..default()
            }
        ));
        let lamp_glass = StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            emissive: LinearRgba::rgb(5.0, 4.0, 3.0),
            ..default()
        };
        assert!(material_joins(&lamp_glass, rules));

        let count = (MAX_EMISSIVE_TRIANGLES + 1) * 3;
        let big = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0_f32; 3]; count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0_f32, 0.0, 1.0]; count])
        .with_inserted_indices(Indices::U32((0..count as u32).collect()));
        let lamp = StandardMaterial {
            emissive: LinearRgba::rgb(5.0, 4.0, 3.0),
            ..default()
        };
        assert!(mesh_fits(&big));
        assert!(!light_fits(&lamp, triangle_count(&big)));
        assert!(light_fits(
            &StandardMaterial::default(),
            triangle_count(&big)
        ));
    }

    #[test]
    fn the_reason_names_what_is_missing() {
        let reason = missing_reason(WgpuFeatures::BUFFER_BINDING_ARRAY, true);
        assert_eq!(
            reason,
            "this GPU or graphics API lacks arrays of buffers; wgpu has them on Vulkan"
        );
        let reason = missing_reason(
            WgpuFeatures::EXPERIMENTAL_RAY_QUERY | WgpuFeatures::BUFFER_BINDING_ARRAY,
            false,
        );
        assert_eq!(
            reason,
            "this GPU or graphics API lacks ray queries, arrays of buffers"
        );
    }

    #[test]
    fn a_camera_can_be_set_up_for_solari_without_its_lighting_pass() {
        let mut app = App::new();
        app.insert_resource(RendererCapabilities {
            lighting_solari: true,
            ..default()
        })
        .insert_resource(DefaultOpaqueRendererMethod::forward())
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, sync_lighting);
        let camera = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                RenderFeatures {
                    lighting: LightingTechnique::Solari,
                    ..default()
                },
                SolariLightingOff,
            ))
            .id();
        app.update();
        let entity = app.world().entity(camera);
        assert!(entity.get::<SolariCamera>().is_some());
        assert!(entity.get::<SolariLighting>().is_none());
        assert!(entity
            .get::<CameraMainTextureUsages>()
            .is_some_and(|usages| usages.0.contains(TextureUsages::STORAGE_BINDING)));
        assert_eq!(entity.get::<Msaa>(), Some(&Msaa::Off));

        // The pass on again, and off again.
        app.world_mut()
            .entity_mut(camera)
            .remove::<SolariLightingOff>();
        app.update();
        assert!(app.world().entity(camera).get::<SolariLighting>().is_some());
        app.world_mut().entity_mut(camera).insert(SolariLightingOff);
        app.update();
        let entity = app.world().entity(camera);
        assert!(entity.get::<SolariLighting>().is_none());
        assert!(entity.get::<SolariCamera>().is_some());
    }

    /// What the camera has after Solari was on and off again: motion
    /// vectors, `SolariCamera`, a deferred prepass.
    fn solari_on_then_off(at_spawn: impl Bundle, while_on: impl Bundle) -> (bool, bool, bool) {
        let mut app = App::new();
        app.insert_resource(RendererCapabilities {
            lighting_solari: true,
            ..default()
        })
        .insert_resource(DefaultOpaqueRendererMethod::forward())
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, sync_lighting);
        let camera = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                RenderFeatures {
                    lighting: LightingTechnique::Solari,
                    ..default()
                },
                at_spawn,
            ))
            .id();
        app.update();
        let mut entity = app.world_mut().entity_mut(camera);
        assert!(entity.contains::<MotionVectorPrepass>());
        entity.insert(while_on);
        entity.get_mut::<RenderFeatures>().unwrap().lighting = LightingTechnique::default();
        app.update();
        let camera = app.world().entity(camera);
        (
            camera.contains::<MotionVectorPrepass>(),
            camera.contains::<SolariCamera>(),
            camera.contains::<DeferredPrepass>(),
        )
    }

    #[test]
    fn solari_takes_its_motion_vectors_with_it() {
        assert_eq!(solari_on_then_off((), ()), (false, false, false));
    }

    #[test]
    fn motion_vectors_stay_for_taa_or_a_camera_that_had_them() {
        // TAA switched on while Solari ran (it requires motion vectors,
        // which Solari had added already).
        let taa = bevy::anti_alias::taa::TemporalAntiAliasing::default();
        assert!(solari_on_then_off((), taa).0);
        assert!(solari_on_then_off(MotionVectorPrepass, ()).0);
    }

    #[test]
    fn solari_needs_the_capability() {
        let features = RenderFeatures {
            lighting: LightingTechnique::Solari,
            ..default()
        };
        let capabilities = RendererCapabilities::default();
        assert!(!solari_wanted(&features, &capabilities));
        let capabilities = RendererCapabilities {
            lighting_solari: true,
            ..capabilities
        };
        assert!(solari_wanted(&features, &capabilities));
        assert!(!solari_wanted(&RenderFeatures::default(), &capabilities));
    }
}
