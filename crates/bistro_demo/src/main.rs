//! The demo for bevy-render-targets: its ambient-occlusion techniques (CORTAO
//! among them), upscalers, Solari lighting and presentation. It opens on the
//! main menu (`main_menu.rs`) and shows the demo picked there.
//!
//! Run with the full bundle:
//! `cargo run -p bistro_demo --release`
//!
//! The Bistro's assets are not committed. See `scripts/prepare_bistro.js` and
//! `docs/bistro.md`.

use std::{collections::VecDeque, f32::consts::PI};

#[cfg(any(feature = "full", feature = "dlss", feature = "xess"))]
use bevy::render::RenderPlugin;
use bevy::{
    anti_alias::taa::TemporalAntiAliasing,
    camera::{Exposure, Hdr, primitives::Aabb, visibility::RenderLayers},
    camera_controller::free_camera::{FreeCamera, FreeCameraPlugin, FreeCameraState},
    color::LinearRgba,
    curve::cubic_splines::LinearSpline,
    diagnostic::{DiagnosticsStore, FrameCount, FrameTimeDiagnosticsPlugin},
    gltf::GltfMaterialName,
    light::{
        Atmosphere, AtmosphereEnvironmentMapLight, CascadeShadowConfigBuilder, Skybox, SunDisk,
        TransmittedShadowReceiver, atmosphere::ScatteringMedium,
    },
    pbr::{AtmosphereSettings, ScreenSpaceTransmission, ScreenSpaceTransmissionQuality},
    post_process::{
        auto_exposure::{AutoExposure, AutoExposureCompensationCurve, AutoExposurePlugin},
        bloom::Bloom,
    },
    prelude::*,
    render::render_resource::Face,
    window::{MonitorSelection, WindowMode, WindowPosition},
    world_serialization::WorldInstanceReady,
};
use bevy_cortao::{Cortao, CortaoDisplay};
use bevy_render_targets::{
    AoTechnique, CameraCut, LightingTechnique, RenderExtrasPlugin, RenderExtrasPrePlugin,
    RenderFeatures, RenderReadiness, RendererCapabilities, UpscalerQuality, UpscalerTechnique,
};

#[cfg(feature = "solari")]
mod ao_reference;
mod apply;
mod bench;
mod capture;
mod capture_plan;
mod cli;
mod clouds;
mod dev_api;
mod display;
mod loading;
mod main_menu;
mod offscreen;
mod pause;
mod scenes;
mod settings;
#[allow(dead_code)]
mod solari_reference;
mod street_probe;
mod tour;

/// The player's camera. The street's reflection probe has a camera of its
/// own (`street_probe`), which is not what any setting or control is about.
pub(crate) type MainView = (
    With<Camera3d>,
    Without<street_probe::CaptureCamera>,
    // Nor is the camera under a sheet of water that draws its mirror picture.
    Without<bevy_water2::MirrorCamera>,
);
use cli::{Cli, configure_environment};
use settings::{LightingState, SettingsPlugin, SettingsRoot, sun_transform};

fn main() -> AppExit {
    let cli = Cli::parse();
    configure_environment(&cli);
    if let Some(refusal) = backend_refusal(
        wgpu::Backends::from_env(),
        wgpu::Instance::enabled_backend_features(),
    ) {
        eprintln!("{refusal}");
        std::process::exit(2);
    }

    // Nothing is kept from one run to the next: every run starts from the
    // defaults and what the command line and the environment say.
    let fullscreen = cli.fullscreen();
    let presentation = display::Presentation::from_env();

    // The packs: what is bundled in `assets/packs` and installed in `packs`,
    // next to each other under the asset root (`configure_environment`).
    let root = bevy::asset::io::file::FileAssetReader::get_base_path();
    let installed = bevy_render_packs::installed_dir(&root);
    let _ = std::fs::create_dir_all(&installed);
    // `--install <file.pak>`: a pack as one file, unpacked into the installed
    // packs with every file held against its checksum, and nothing else.
    if let Some(file) = cli.install().filter(|name| {
        std::path::Path::new(name)
            .extension()
            .is_some_and(|extension| extension == bevy_render_packs::pak::EXTENSION)
    }) {
        match bevy_render_packs::pak::unpack(std::path::Path::new(file), &installed, &mut |_| {}) {
            Ok(target) => {
                println!("{file} is installed in {}", target.display());
                std::process::exit(0);
            }
            Err(error) => {
                eprintln!("error: {error}");
                std::process::exit(1);
            }
        }
    }
    // A pak that lies in the folder of installed packs is a pack from now on.
    for (pak, result) in bevy_render_packs::pak::unpack_dropped(&installed, &mut |_| {}) {
        if let Err(error) = result {
            eprintln!("warning: {}: {error}", pak.display());
        }
    }
    for problem in scenes::discover(&root) {
        eprintln!("warning: {problem}");
    }
    if scenes::all().is_empty() {
        eprintln!(
            "error: no pack found under {} (assets/packs/<id>/pack.toml, or packs/<id>/pack.toml)",
            root.display()
        );
        // Git Bash spells C:\Users as /c/Users, which Windows reads as a
        // folder named `c` on the current drive: the packs are there, the
        // path is not.
        if cfg!(windows) && root.to_string_lossy().starts_with('/') {
            eprintln!(
                "       that path is spelled the Git Bash way: give it as C:/..., not /c/... (BEVY_ASSET_ROOT)"
            );
        }
        std::process::exit(2);
    }
    // `--install <pack>`: download and prepare it, and nothing else.
    if let Some(name) = cli.install() {
        let Some(scene) = scenes::SceneId::from_name(name) else {
            eprintln!("error: --install: no pack `{name}` is known");
            std::process::exit(2);
        };
        match scenes::install_now(scene, cli.low_end()) {
            Ok(()) => {
                println!("{} is installed", scene.label());
                std::process::exit(0);
            }
            Err(error) => {
                eprintln!("error: {}: {error}", scene.label());
                std::process::exit(1);
            }
        }
    }
    // A person who starts the demo and names no scene gets the main menu
    // (`main_menu.rs`), with no scene behind it. Not a benchmark, a capture
    // plan, an offscreen run or the dev API, which each want a scene.
    let menu_at_start = !cli.scene_given()
        && !cli.benchmark()
        && offscreen::pace().is_none()
        && std::env::var_os(dev_api::ENV).is_none()
        && std::env::var_os("BISTRO_PLAN").is_none();
    // A pack named to open on is downloaded first if it is not here: its
    // first run.
    let opening = if menu_at_start {
        scenes::menu()
    } else {
        cli.scene()
    };
    if let Err(error) = scenes::install_now(opening, cli.low_end()) {
        eprintln!("error: {}: {error}", opening.label());
        std::process::exit(1);
    }
    scenes::set_current(opening);
    let mut app = App::new();
    // `packs://`, where installed packs are read from: before the asset plugin.
    app.add_plugins(bevy_render_packs::PacksPlugin);
    app.add_plugins(RenderExtrasPrePlugin);

    #[allow(unused_mut)]
    let mut default_plugins = DefaultPlugins
        .set(ImagePlugin {
            // `BISTRO_ANISOTROPY=n` replaces the glTF samplers with a trilinear,
            // n-times anisotropic one (Bevy only uses the glTF filters while
            // the default sampler is not anisotropic).
            //
            // Otherwise trilinear, as Bevy's own `ImagePlugin::default()`.
            // `ImageSamplerDescriptor::default()` is nearest on every filter,
            // and every image without a sampler of its own takes it: the
            // reflection maps Bevy filters from the street's cubemap were read
            // texel by texel, which gave every texel in a reflection a hard
            // edge. (The size of those blocks in window glass was Bevy's probe
            // box magnifying the reflection: `patches/bevy_pbr`.) The scene's
            // textures all bring a trilinear sampler and are not affected.
            default_sampler: match env_parse::<u16>("BISTRO_ANISOTROPY") {
                Some(n) if n > 1 => bevy::image::ImageSamplerDescriptor {
                    anisotropy_clamp: n,
                    ..bevy::image::ImageSamplerDescriptor::linear()
                },
                _ => bevy::image::ImageSamplerDescriptor::linear(),
            },
        })
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: "bevy-render-targets - Demo".into(),
                resolution: bevy::window::WindowResolution::new(cli.width(), cli.height())
                    .with_scale_factor_override(1.0),
                mode: if fullscreen {
                    // `Current` can fail before the window has a monitor on the
                    // Intel display; the primary monitor is the laptop panel.
                    WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
                } else {
                    WindowMode::Windowed
                },
                // Vsync, except in a benchmark (see `bench`); `BISTRO_PRESENT`
                // fixes the mode for both.
                present_mode: presentation.mode(),
                ..default()
            }),
            ..default()
        });

    // DLSS and XeSS take part in Vulkan device creation; this keeps WGPU_BACKEND=dx12 working.
    #[cfg(any(feature = "full", feature = "dlss", feature = "xess"))]
    {
        default_plugins = default_plugins.set(RenderPlugin {
            render_creation: bevy_render_targets::render_creation(),
            ..default()
        });
    }
    // Without them, Bevy's own device creation, with smaller memory blocks
    // (`bevy_render_targets::memory_hints`).
    #[cfg(not(any(feature = "full", feature = "dlss", feature = "xess")))]
    {
        default_plugins = default_plugins.set(RenderPlugin {
            render_creation: bevy_render_targets::wgpu_settings().into(),
            ..default()
        });
    }

    // Offscreen: no window plugin's event loop, so no window and no swap
    // chain; the app is stepped by a plain loop instead (`offscreen.rs`).
    let offscreen = offscreen::pace();
    if offscreen.is_some() {
        default_plugins = default_plugins.disable::<bevy::winit::WinitPlugin>();
    }
    if let Some(period) = offscreen {
        app.add_plugins(bevy::app::ScheduleRunnerPlugin::run_loop(period));
    }
    app.add_plugins(default_plugins)
        .add_plugins(FrameTimeDiagnosticsPlugin::default())
        .add_plugins(FreeCameraPlugin)
        .add_plugins(RenderExtrasPlugin)
        .insert_resource(LightingState {
            azimuth_deg: cli.sun_azimuth(),
            elevation_deg: cli.sun_elevation(),
        })
        .add_plugins(display::DisplayPlugin)
        .add_plugins(apply::ApplyPlugin)
        .add_plugins(SettingsPlugin)
        .add_plugins(pause::PausePlugin)
        .add_plugins(offscreen::OffscreenPlugin)
        // The main menu: up when a person starts the demo.
        .add_plugins(main_menu::MainMenuPlugin {
            open_at_start: menu_at_start,
        })
        .add_plugins(bench::BenchPlugin {
            player: cli.benchmark(),
        })
        .add_plugins(tour::TourPlugin)
        // `BISTRO_PLAN` and `BISTRO_DETERMINISTIC` (capture.rs). Read before
        // the window opens: a plan that does not read exits here.
        .add_plugins(capture::CapturePlugin)
        // `BISTRO_DEV_API`: drive this one instance from outside (dev_api.rs).
        .add_plugins(dev_api::DevApiPlugin)
        // The loading screen, and the render readiness it waits for (`loading.rs`).
        .add_plugins(loading::LoadingPlugin)
        .add_plugins(clouds::CloudsPlugin)
        .insert_resource(scenes::SelectedScene(opening))
        .insert_resource(scenes::SceneChangeRequest::default())
        .init_resource::<scenes::LayerFiles>()
        .init_resource::<scenes::SceneFloats>()
        .init_resource::<scenes::SceneEffects>()
        .init_resource::<scenes::SceneEffectsAuthored>()
        .add_systems(Update, scenes::follow_scene_effects)
        .add_systems(
            Update,
            (
                (scenes::poll_installs, scenes::scene_swap).chain(),
                scenes::follow_gpu_budget,
                // On the scene's own layers: before a change of scene, which
                // brings new ones.
                scenes::apply_layers.before(scenes::scene_swap),
                scenes::follow_layer_loads.after(scenes::apply_layers),
                scenes::orbit_camera.after(controls),
                scenes::follow_camera_fov.after(controls),
            ),
        );
    // `BISTRO_AO_REFERENCE=1`: the ambient occlusion is ray-traced, to measure
    // the screen-space techniques against (see `ao_reference.rs`).
    #[cfg(feature = "solari")]
    if env_parse::<u32>("BISTRO_AO_REFERENCE").is_some_and(|on| on != 0) {
        app.add_plugins(ao_reference::AoReferencePlugin);
    }
    app.add_systems(PostUpdate, frame_generation_debug)
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.58, 0.68, 0.82),
            brightness: if std::env::var_os("BISTRO_NO_ATMOSPHERE").is_none() {
                0.0
            } else {
                cli.ambient()
            },
            ..default()
        })
        // Atmosphere supplies the sky; the static-environment fallback keeps a
        // soft blue background.
        .insert_resource(ClearColor(
            if std::env::var_os("BISTRO_NO_ATMOSPHERE").is_none() {
                Color::srgb(0.0, 0.0, 0.0)
            } else {
                Color::srgb(0.55, 0.68, 0.86)
            },
        ))
        .insert_resource(cli.policy())
        .insert_resource(cli)
        .init_resource::<DisplayState>()
        .init_resource::<CameraMode>()
        .init_resource::<WalkState>()
        .init_resource::<DayNight>()
        .init_resource::<ExposureHold>()
        .init_resource::<LampLevel>()
        .init_resource::<LampMaterials>()
        .init_resource::<TranslucentMaterials>()
        .add_systems(Startup, (setup, spawn_stats, log_bindless))
        .add_systems(
            Update,
            (
                (
                    controls,
                    update_camera_mode,
                    update_mode_ui,
                    day_night_cycle,
                )
                    .chain(),
                sync_taa,
                animate_cortao_seed,
                update_stats,
                toggle_fullscreen,
            ),
        )
        .add_observer(drop_interior_shell)
        .add_observer(fix_scene_materials)
        .add_observer(scenes::keep_indoors_dry)
        .add_observer(scenes::play_scene_animations)
        .add_observer(scenes::float_scene_nodes)
        .add_observer(scale_fake_gi)
        .add_observer(queue_scene_lights)
        .add_systems(Last, add_pending_scene_lights)
        .add_systems(Update, stage_lamps.after(day_night_cycle))
        .add_plugins(bevy_render_weather::WeatherPlugin {
            rain_layer: RAIN_LAYER,
        })
        .add_plugins(bevy_water2::WaterPlugin)
        .add_plugins(bevy_render_geometry_cache::GeometryCachePlugin)
        .add_plugins(bevy_render_scatter::ScatterPlugin)
        .add_systems(
            Update,
            scenes::play_sequences.before(bevy_render_geometry_cache::GeometryCacheSystems),
        )
        .add_systems(
            Update,
            (
                scenes::rise_water,
                scenes::rain_on_water,
                scenes::turn_springs,
                scenes::blow_with_the_weather,
            )
                .after(bevy_render_weather::WeatherSystems)
                .before(bevy_water2::WaterSystems),
        )
        .init_resource::<WeatherSky>()
        .add_systems(
            Update,
            (shade_sun, weather_sky_reset, weather_sky_light)
                .chain()
                .after(day_night_cycle)
                .after(bevy_render_weather::WeatherSystems),
        )
        .add_systems(Update, stage_translucency)
        .add_plugins((AutoExposurePlugin, street_probe::StreetProbePlugin))
        .add_systems(Update, (stage_auto_exposure, stage_interior_probe))
        .add_systems(Update, hand_exposure_to_upscaler.after(stage_auto_exposure))
        .add_systems(
            Update,
            apply_perf
                .run_if(resource_exists::<SceneDetail>)
                .run_if(resource_exists::<PerfKnobs>),
        );

    // The plan's exit code (3 for a step that failed) is the process's:
    // `AppExit` is a `Termination`.
    app.run()
}

/// The GPU's class: it picks the starting values of [`SceneDetail`].
/// `Igpu` is picked automatically on integrated GPUs (`BISTRO_PROFILE=full|igpu`
/// overrides). It is not a setting of its own: the Graphics menu changes each
/// value it starts from.
///
/// Measured on Iris Xe, Vulkan, 1920x1200: 16.3 -> 22.3 FPS with the
/// integrated-GPU values.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScaleProfile {
    Full,
    Igpu,
}

impl ScaleProfile {
    fn detect(adapter: Option<&bevy::render::renderer::RenderAdapterInfo>) -> Self {
        match std::env::var("BISTRO_PROFILE").as_deref() {
            Ok("igpu") | Ok("low") => return Self::Igpu,
            Ok("full") | Ok("high") => return Self::Full,
            _ => {}
        }
        // `wgpu::DeviceType` is not re-exported by Bevy; its Debug name is stable.
        match adapter
            .map(|info| format!("{:?}", info.device_type))
            .as_deref()
        {
            Some("IntegratedGpu") => Self::Igpu,
            _ => Self::Full,
        }
    }

    pub(crate) fn pick<T>(self, full: T, igpu: T) -> T {
        match self {
            Self::Full => full,
            Self::Igpu => igpu,
        }
    }
}

/// Which lights cast contact shadows: Bevy's screen-space shadows, marched
/// through the depth buffer toward the light, for gaps a shadow map is too
/// coarse for.
///
/// Off by default. They darken the same crevices, contacts and leaves that
/// ambient occlusion darkens, so with an AO technique on those places were
/// darkened twice (Le Paris Club, 4K, CORTAO: 1.6% of the scene's pixels more
/// than 20 levels darker with the sun's on). The sun's cost 5% of the frame rate on
/// the RX 6850M XT and 6% on the Iris Xe; the lamps' a third, for every lamp
/// a pixel is lit by marches the depth buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContactShadowLights {
    Off,
    Sun,
    SunAndLamps,
}

/// The scene's quality settings, one value for each thing they change (the
/// Graphics menu). They start from the GPU's class ([`ScaleProfile`]) and the
/// `BISTRO_*` switches. Until 2026-12-07 they were one "Scene detail" row,
/// Full or Reduced, that changed all of them at once.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct SceneDetail {
    /// Sun shadows: High is a 2048 shadow map in 3 cascades to 100 m, Low a
    /// 1024 map in 2 cascades to 60 m. `BISTRO_SHADOW_MAP_SIZE`,
    /// `BISTRO_CASCADES` and `BISTRO_SHADOW_DISTANCE` set each part.
    pub shadows_high: bool,
    /// Which lights cast contact shadows. `BISTRO_CONTACT_SHADOWS=0|1|2`
    /// starts with off, the sun's, or the lamps' too.
    pub contact_shadows: ContactShadowLights,
    /// The lamps' point lights reach their full range, or half of it.
    /// `BISTRO_LIGHT_RANGE_SCALE` sets the share.
    pub lamp_range_full: bool,
    /// The lamps that can cast shadows do (the Classroom's six pendants). A
    /// point light's shadow is six views drawn every frame. Off on an
    /// integrated GPU, and on DirectX 12, where wgpu's cost for each view is
    /// several times Vulkan's: the Classroom at night, RTX 4090, 8 ms a frame
    /// on Vulkan and 39 ms on DirectX 12 with them, 6 ms and 20 ms without
    /// (CHALLENGES.md). `BISTRO_LAMP_SHADOWS=0|1` sets it.
    pub lamp_shadows: bool,
    /// The clouds' ray steps: 28 view and 4 light steps, or 16 and 3.
    /// `BISTRO_CLOUD_STEPS` sets the view steps.
    pub clouds_high: bool,
}

impl SceneDetail {
    fn for_profile(profile: ScaleProfile) -> Self {
        Self {
            shadows_high: profile == ScaleProfile::Full,
            contact_shadows: match env_parse::<u32>("BISTRO_CONTACT_SHADOWS") {
                Some(1) => ContactShadowLights::Sun,
                Some(n) if n >= 2 => ContactShadowLights::SunAndLamps,
                _ => ContactShadowLights::Off,
            },
            lamp_range_full: profile == ScaleProfile::Full,
            lamp_shadows: env_parse::<u32>("BISTRO_LAMP_SHADOWS")
                .map_or(profile == ScaleProfile::Full, |on| on != 0),
            clouds_high: profile == ScaleProfile::Full,
        }
    }

    fn shadow_profile(self) -> ScaleProfile {
        if self.shadows_high {
            ScaleProfile::Full
        } else {
            ScaleProfile::Igpu
        }
    }

    /// The cloud steps' profile ([`clouds::Clouds::steps_for`]).
    pub(crate) fn cloud_profile(self) -> ScaleProfile {
        if self.clouds_high {
            ScaleProfile::Full
        } else {
            ScaleProfile::Igpu
        }
    }

    /// Sun shadow-map resolution; `BISTRO_SHADOW_MAP_SIZE` wins.
    fn shadow_map_size(self) -> usize {
        env_parse("BISTRO_SHADOW_MAP_SIZE").unwrap_or(self.shadow_profile().pick(2048, 1024))
    }

    /// Sun cascades; `BISTRO_CASCADES` and `BISTRO_SHADOW_DISTANCE` win.
    fn cascades(self) -> bevy::light::CascadeShadowConfig {
        let profile = self.shadow_profile();
        CascadeShadowConfigBuilder {
            num_cascades: env_parse("BISTRO_CASCADES").unwrap_or(profile.pick(3, 2)),
            minimum_distance: 0.05,
            maximum_distance: env_parse("BISTRO_SHADOW_DISTANCE")
                .unwrap_or(profile.pick(100.0, 60.0)),
            first_cascade_far_bound: 10.0,
            ..default()
        }
        .build()
    }

    fn sun_contact_shadows(self) -> bool {
        self.contact_shadows != ContactShadowLights::Off
    }

    fn lamp_contact_shadows(self) -> bool {
        self.contact_shadows == ContactShadowLights::SunAndLamps
    }

    /// Practical-light reach; `BISTRO_LIGHT_RANGE_SCALE` wins.
    fn light_range_scale(self) -> f32 {
        env_parse::<f32>("BISTRO_LIGHT_RANGE_SCALE").unwrap_or(if self.lamp_range_full {
            1.0
        } else {
            0.5
        })
    }
}

/// How much of a scene's scatter is drawn to begin with: Medium, and Low on
/// a GPU that shares its memory with the system. `BISTRO_SCATTER=low|medium|
/// high|ultra` overrides; the Scene menu changes it as the demo runs. A
/// measurement names it (`scatter.detail`), so two can be compared.
fn scatter_detail(profile: ScaleProfile) -> bevy_render_scatter::ScatterDetail {
    use bevy_render_scatter::DetailPreset;
    let asked = std::env::var("BISTRO_SCATTER").ok().and_then(|name| {
        DetailPreset::ALL
            .into_iter()
            .find(|preset| preset.label().eq_ignore_ascii_case(name.trim()))
    });
    asked
        .unwrap_or(match profile {
            ScaleProfile::Igpu => DetailPreset::Low,
            ScaleProfile::Full => DetailPreset::Medium,
        })
        .detail()
}

/// Whether the camera draws its meshes directly instead of with Bevy's
/// indirect, GPU-culled draws. `BISTRO_DIRECT_DRAWING=0|1` overrides.
///
/// On DirectX 12 an indirect draw call that carries the first instance takes
/// Intel's driver about 0.1 ms. Opaque meshes go out in a few multi-draws, but
/// every glass and transparent mesh is a call of its own, so the glass pass
/// alone took 8 ms. Measured on Iris Xe, DX12, 1920x1200: 15.8 -> 21.0 FPS
/// (Vulkan: 22.6). AMD pays 0.35 ms for the same calls and keeps GPU culling.
fn direct_drawing(adapter: Option<&bevy::render::renderer::RenderAdapterInfo>) -> bool {
    const INTEL: u32 = 0x8086;
    if let Some(wanted) = env_parse::<u32>("BISTRO_DIRECT_DRAWING") {
        return wanted != 0;
    }
    // `wgpu::Backend` is not re-exported by Bevy; its Debug name is stable.
    adapter.is_some_and(|info| info.vendor == INTEL && format!("{:?}", info.backend) == "Dx12")
}

/// Scene costs the menus switch at run time, on top of [`SceneDetail`].
#[derive(Resource, Clone, Copy, Debug)]
pub(crate) struct PerfKnobs {
    /// Sun shadow maps (`BISTRO_SUN_SHADOWS=0` starts with them off).
    pub sun_shadows: bool,
    /// The point lights placed at the scene's lamps (`BISTRO_NO_PRACTICAL_LIGHTS`
    /// does not place them at all).
    pub practical_lights: bool,
    /// Leaves and curtains let light through. Off by default
    /// (`BISTRO_TRANSLUCENCY=1` starts with it on): see [`stage_translucency`]
    /// for why. Each light is worked out a second time for their far side.
    pub translucency: bool,
    /// The exposure follows what the camera sees (`BISTRO_AUTO_EXPOSURE=0`
    /// starts without). Not a cost; it is here because a menu row switches it.
    pub auto_exposure: bool,
}

impl PerfKnobs {
    fn from_env() -> Self {
        Self {
            sun_shadows: env_parse::<u32>("BISTRO_SUN_SHADOWS") != Some(0),
            practical_lights: true,
            translucency: env_parse::<u32>("BISTRO_TRANSLUCENCY").is_some_and(|on| on != 0)
                && std::env::var_os("BISTRO_NO_TRANSMISSION").is_none(),
            auto_exposure: env_parse::<u32>("BISTRO_AUTO_EXPOSURE") != Some(0),
        }
    }
}

/// The base colour of window glass: the share of the light it lets through.
const CLEAR_GLASS: f32 = 0.92;
/// Glass's `StandardMaterial::reflectance`. 0.5 is real glass (4% head-on,
/// everything at a grazing angle); Bevy fades reflections out below that.
/// Real glass needs something real to reflect: with the street's cubemap a
/// pane shows the houses opposite. Without it a pane would mirror the sky
/// map's horizon and hide the room, so its reflections are faded out.
const GLASS_REFLECTANCE: f32 = 0.5;
const GLASS_REFLECTANCE_SKY_ONLY: f32 = 0.2;

/// How much of the light on the far side of a leaf comes through it. Bevy's
/// own Bistro example uses this for every cut-out material.
const LEAF_TRANSMISSION: f32 = 0.6;

/// The cut-out materials that are thin and let light through: leaves, plants,
/// curtains. (The forged iron and the lettering are cut-outs too.)
fn lets_light_through(name: &str) -> bool {
    name.contains("foliage") || name.contains("plants") || name.contains("curtain")
}

/// The materials of [`lets_light_through`], for [`stage_translucency`].
#[derive(Resource, Default)]
pub(crate) struct TranslucentMaterials(Vec<Handle<StandardMaterial>>);

/// What auto exposure aims for. Bevy's auto exposure measures the picture's
/// brightness (the mean of log2 luminance, the darkest and brightest tenth
/// left out) and corrects it to a target. The target here is
/// `AUTO_EXPOSURE_FLOOR` for a dark picture, and a brighter picture keeps a
/// third of what it has over that: a sunlit square stays brighter than a
/// shaded street. The exposure the day/night cycle sets (EV100 13.5 by day, 6
/// at night) is where the measurement starts from, so the night stays night;
/// the room behind the windows, 100 times darker than the street by day, is
/// what this is for.
const AUTO_EXPOSURE_FLOOR: f32 = -3.4;
const AUTO_EXPOSURE_FOLLOW: f32 = 0.35;
const AUTO_EXPOSURE_AT_ZERO: f32 = -1.8;
/// The measured range, in stops around the exposure the camera is set to.
const AUTO_EXPOSURE_RANGE: std::ops::RangeInclusive<f32> = -10.0..=6.0;

/// Tells the upscaler what exposure the picture is shown at.
///
/// Bevy's auto exposure runs after the upscale, so the colour an upscaler is
/// given is as many stops from the picture as auto exposure adds: 1.2 too
/// bright on the Proving Ground's carts, 3.5 too dark in its dark box. An
/// upscaler that is told (`UpscalingExposure`; XeSS takes it) judges the
/// frames before by the picture that is shown. What auto exposure adds is
/// read back from the GPU a frame or two late (the workspace's patch to
/// `bevy_post_process`); with auto exposure off it is nothing.
#[cfg(feature = "upscaling")]
fn hand_exposure_to_upscaler(
    mut commands: Commands,
    readings: Option<Res<bevy::post_process::auto_exposure::AutoExposureReadings>>,
    mut cameras: Query<
        (
            Entity,
            Has<AutoExposure>,
            Option<&mut bevy_render_targets::bevy_upscalers::UpscalingExposure>,
        ),
        (
            crate::MainView,
            With<bevy_render_targets::bevy_upscalers::Upscaling>,
        ),
    >,
) {
    for (camera, auto, given) in &mut cameras {
        let stops = readings
            .as_deref()
            .filter(|_| auto)
            .and_then(|readings| readings.get(camera))
            .unwrap_or(0.0);
        let scale = 2f32.powf(stops);
        match given {
            // Not every frame for a hair's difference.
            Some(mut given) if (given.0 - scale).abs() > scale * 0.005 => given.0 = scale,
            Some(_) => {}
            None => {
                commands.entity(camera).insert(
                    bevy_render_targets::bevy_upscalers::UpscalingExposure(scale),
                );
            }
        }
    }
}

/// No upscalers in this build: nobody to tell.
#[cfg(not(feature = "upscaling"))]
fn hand_exposure_to_upscaler() {}

/// Puts Bevy's auto exposure on the camera, or takes it off, with the menu's
/// row (`BISTRO_AUTO_EXPOSURE=0` starts without).
fn stage_auto_exposure(
    mut commands: Commands,
    knobs: Option<Res<PerfKnobs>>,
    cameras: Query<(Entity, Has<AutoExposure>), (crate::MainView, Without<MeteringExposure>)>,
    mut curves: ResMut<Assets<AutoExposureCompensationCurve>>,
    mut curve: Local<Option<Handle<AutoExposureCompensationCurve>>>,
) {
    let on = knobs.is_none_or(|knobs| knobs.auto_exposure);
    for (camera, has) in &cameras {
        if on && !has {
            let handle = curve.get_or_insert_with(|| auto_exposure_curve(&mut curves));
            commands.entity(camera).insert(AutoExposure {
                range: AUTO_EXPOSURE_RANGE,
                compensation_curve: handle.clone(),
                ..default()
            });
        } else if !on && has {
            commands.entity(camera).remove::<AutoExposure>();
        }
    }
}

/// The demo's auto exposure curve: see [`AUTO_EXPOSURE_FLOOR`].
pub(crate) fn auto_exposure_curve(
    curves: &mut Assets<AutoExposureCompensationCurve>,
) -> Handle<AutoExposureCompensationCurve> {
    let floor = env_parse("BISTRO_AUTO_EXPOSURE_FLOOR").unwrap_or(AUTO_EXPOSURE_FLOOR);
    // Where the line through AT_ZERO meets the floor.
    let knee = (floor - AUTO_EXPOSURE_AT_ZERO) / AUTO_EXPOSURE_FOLLOW;
    let top = *AUTO_EXPOSURE_RANGE.end();
    curves.add(
        AutoExposureCompensationCurve::from_curve(LinearSpline::new([
            Vec2::new(*AUTO_EXPOSURE_RANGE.start(), floor),
            Vec2::new(knee, floor),
            Vec2::new(top, AUTO_EXPOSURE_AT_ZERO + AUTO_EXPOSURE_FOLLOW * top),
        ]))
        .expect("the curve's points are in order"),
    )
}

/// The demo's auto exposure, adapting at `speed` stops a second (Bevy's
/// default is 3 brightening and 1 darkening): what a capture plan meters a
/// camera with (`capture.rs`).
pub(crate) fn metering_auto_exposure(
    curve: Handle<AutoExposureCompensationCurve>,
    speed: f32,
) -> AutoExposure {
    AutoExposure {
        range: AUTO_EXPOSURE_RANGE,
        compensation_curve: curve,
        speed_brighten: speed,
        speed_darken: speed,
        ..default()
    }
}

/// On a camera whose auto exposure a capture plan runs to meter it:
/// [`stage_auto_exposure`] leaves it alone.
#[derive(Component)]
pub(crate) struct MeteringExposure;

/// An exposure a capture plan metered and froze: while it is set the day
/// clock does not move the camera's exposure (`day_night_cycle`).
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct ExposureHold(pub Option<f32>);

/// The light inside the bistro that is not a lamp's: daylight that came in
/// through the windows, and what the room's own surfaces pass on.
#[derive(Component)]
struct InteriorProbe;

/// Luminance of the room by day and at night, in cd/m2. An evenly lit room of
/// 100 cd/m2 has about 300 lux on its surfaces.
const INTERIOR_DAY: f32 = 120.0;
const INTERIOR_NIGHT: f32 = 6.0;

/// Reflection probes over the bistro's dining room.
///
/// Without them the room is lit by the sky like everything else: the sky
/// light has no shadows, so by day the room is filled with blue light that
/// could never get in, and every glossy surface in it reflects the sky.
/// Inside a probe the surroundings are a room: an even warm white.
///
/// A probe is a box and the room is not: its two street fronts are 95 degrees
/// apart and the door cuts the corner between them. So there are three boxes:
/// one turned to each front and ending inside that front's wall, and one
/// behind the door, ending just inside it. The street side of the walls and
/// of the door keeps the sky.
fn spawn_interior_probe(commands: &mut Commands, images: &mut Assets<Image>) {
    if std::env::var_os("BISTRO_NO_INTERIOR").is_some()
        || env_parse::<u32>("BISTRO_INTERIOR_PROBE") == Some(0)
    {
        return;
    }
    // Below the floor and above the ceiling there is nothing to light.
    const BOTTOM: f32 = -1.5;
    const TOP: f32 = 8.0;
    // The weight of a probe falls to nothing over this distance at its sides.
    const EDGE: f32 = 0.1;
    // (yaw in degrees, from and to along the box's X, from and to along its Z)
    let boxes = [
        // Along the front with the lanterns; X goes into the room.
        (28.6_f32, -3.5_f32, 16.5_f32, -21.0_f32, -1.5_f32),
        // Along the front with the terrace; +Z is the street.
        (23.5, -0.3, 16.5, -3.0, 0.95),
        // Behind the door, which cuts the corner between the two fronts at
        // 65 degrees to the X axis: from just inside it into the room, and
        // between its jambs.
        (-25.5, -0.24, 3.0, -3.3, -0.1),
    ];
    for (yaw, x0, x1, z0, z1) in boxes {
        let (sin, cos) = yaw.to_radians().sin_cos();
        let (x, z) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
        let size = Vec3::new(x1 - x0, TOP - BOTTOM, z1 - z0);
        commands.spawn((
            InteriorProbe,
            scenes::SceneRoot,
            LightProbe {
                falloff: Vec3::new(EDGE / size.x, 0.02, EDGE / size.z),
            },
            EnvironmentMapLight {
                intensity: INTERIOR_DAY,
                ..EnvironmentMapLight::solid_color(images, Color::srgb(1.0, 0.92, 0.8))
            },
            Transform {
                translation: Vec3::new(x * cos - z * sin, (BOTTOM + TOP) * 0.5, x * sin + z * cos),
                rotation: Quat::from_rotation_y(-yaw.to_radians()),
                scale: size,
            },
        ));
    }
}

/// With cloud shade on (`Clouds::shade`, off by default), a cloud in front of
/// the sun dims it for the scene. The light's colour carries it: its
/// illuminance stays what the sky and the sliders say. With it off the shade
/// is 1 and the sun keeps its colour.
fn shade_sun(
    shade: Res<clouds::CloudShade>,
    weather: Res<bevy_render_weather::Weather>,
    mut suns: Query<&mut DirectionalLight, With<SunLight>>,
) {
    let Ok(mut sun) = suns.single_mut() else {
        return;
    };
    let color = scenes::sun_color().to_linear();
    // Under the weather's cloud the sky's light is white, not blue
    // (`Weather::cloud_tint`).
    let tint = weather.cloud_tint();
    let shaded = Color::linear_rgb(
        color.red * shade.0 * tint.x,
        color.green * shade.0 * tint.y,
        color.blue * shade.0 * tint.z,
    );
    if sun.color != shaded {
        sun.color = shaded;
    }
}

/// The render layer the rain is drawn on: the player's view has it, the
/// street probe's capture camera does not.
pub(crate) const RAIN_LAYER: usize = 7;

/// How much a stroke of lightning adds to the sky's light, as a multiple of
/// what a storm's sky gives. A little: enough that what the stroke does not
/// reach is not black beside it. At 3.5 the whole picture went white at once
/// (eight times its level on the A18 Pro), which is a flashbulb and not a
/// bolt.
const LIGHTNING_FILL: f32 = 0.4;

/// What the weather has multiplied the sky light's strength by.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct WeatherSky(pub f32);

impl Default for WeatherSky {
    fn default() -> Self {
        Self(1.0)
    }
}

/// Under a closed sky the sun is all but gone and the sky is not. The sun is
/// dimmed through its colour (`shade_sun`), and Bevy's atmosphere takes its
/// light from that colour, so the sky light dims with it; this gives the sky
/// light back what the weather says the sky still gives. In sixteenths of a
/// stop, so that a change of weather does not rewrite the light every frame.
///
/// The light that is changed is the one the atmosphere generates
/// (`EnvironmentMapLight`): `AtmosphereEnvironmentMapLight`'s strength is
/// read once, when it is inserted.
fn weather_sky_light(
    weather: Res<bevy_render_weather::Weather>,
    mut applied: ResMut<WeatherSky>,
    mut views: Query<&mut EnvironmentMapLight, MainView>,
) {
    let wanted = weather.sky_through() / weather.sun_through();
    let wanted = ((wanted.log2() * 16.0).round() / 16.0).exp2();
    // Lightning lights the cloud, and the cloud lights everything under it:
    // without that a flash is a hard patch of light from above and black
    // beside it. The stroke itself is the weather's own light.
    let wanted = wanted * (1.0 + LIGHTNING_FILL * weather.flash());
    if (wanted - applied.0).abs() < 1e-4 || views.is_empty() {
        return;
    }
    for mut sky in &mut views {
        sky.intensity *= wanted / applied.0;
    }
    applied.0 = wanted;
}

/// A new camera's sky light is as its scene made it: nothing of the weather
/// is in it yet.
fn weather_sky_reset(
    mut applied: ResMut<WeatherSky>,
    added: Query<(), (Added<EnvironmentMapLight>, MainView)>,
) {
    if !added.is_empty() {
        applied.0 = 1.0;
    }
}

/// The room is as bright as the daylight outside lets it be.
fn stage_interior_probe(
    suns: Query<&DirectionalLight, With<SunLight>>,
    shade: Res<clouds::CloudShade>,
    mut probes: Query<&mut EnvironmentMapLight, With<InteriorProbe>>,
) {
    let Ok(sun) = suns.single() else {
        return;
    };
    let daylight =
        (sun.illuminance / 100_000.0).clamp(0.0, 1.0) * (SKY_SHARE + (1.0 - SKY_SHARE) * shade.0);
    let intensity = INTERIOR_NIGHT + (INTERIOR_DAY - INTERIOR_NIGHT) * daylight;
    for mut probe in &mut probes {
        if (probe.intensity - intensity).abs() > 0.01 * intensity {
            probe.intensity = intensity;
        }
    }
}

/// Switches translucency with the menu's row. It is off by default and not
/// part of the benchmark or of the reference scene: with it on, the leaves'
/// brightness depends on the light behind them and does not hold steady
/// across the AO techniques and lighting conditions, so it cannot be tuned
/// against them yet (`docs/remaining-work.md`, "Foliage translucency").
/// Under Solari it is off whatever the row says: a surface that lets light
/// through is drawn forward, where the sun and the lamps light it without
/// shadows while everything around it is lit by rays, and in the shade and at
/// dusk the leaves glowed.
fn stage_translucency(
    knobs: Option<Res<PerfKnobs>>,
    translucent: Res<TranslucentMaterials>,
    capabilities: Option<Res<RendererCapabilities>>,
    cameras: Query<&RenderFeatures, crate::MainView>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut applied: Local<Option<(bool, usize)>>,
) {
    let raytraced = capabilities.is_some_and(|capabilities| {
        cameras.iter().any(|features| {
            features.lighting == LightingTechnique::Solari
                && capabilities.supports_lighting(LightingTechnique::Solari)
        })
    });
    let on = knobs.is_some_and(|knobs| knobs.translucency) && !raytraced;
    let state = (on, translucent.0.len());
    if *applied == Some(state) {
        return;
    }
    *applied = Some(state);
    let transmission = if on { LEAF_TRANSMISSION } else { 0.0 };
    for handle in &translucent.0 {
        if let Some(mut material) = materials.get_mut(handle)
            && material.diffuse_transmission != transmission
        {
            material.diffuse_transmission = transmission;
        }
    }
}

/// A point light placed at a lamp, with the range it has at full lamp range.
#[derive(Component)]
pub(crate) struct PracticalLight {
    base_range: f32,
    base_intensity: f32,
    /// A lamp whose light is worth a shadow: it casts one while
    /// [`SceneDetail::lamp_shadows`] is on.
    casts_shadows: bool,
    /// When it comes on at dusk, 0..1: lamps switch on one by one.
    order: f32,
}

/// The scene root whose lamp a [`PracticalLight`] stands at. A scene file
/// that is instanced again (its asset was dropped and loaded anew, as after a
/// scene change and back) gets its lamps again, and the first set goes.
#[derive(Component)]
pub(crate) struct LampOf(Entity);

/// How far the lamps are on, 0..1. They follow the sun's height, on a
/// hand-placed sky as under the clock: the lamp glass and signs (`glow`) come
/// on as the sun sets, then the point lights (`lights`) one by one; at dawn
/// the other way round. `BISTRO_LAMPS_BY_DAY=1` keeps both on at any hour.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct LampLevel {
    pub glow: f32,
    pub lights: f32,
}

impl Default for LampLevel {
    fn default() -> Self {
        Self {
            glow: 1.0,
            lights: 1.0,
        }
    }
}

impl LampLevel {
    /// From the sine of the sun's altitude.
    fn from_sun(altitude: f32) -> Self {
        Self {
            // From 10 degrees above the horizon to just below it.
            glow: 1.0 - smoothstep(-0.02, 0.17, altitude),
            // From just above the horizon to 11 degrees below it.
            lights: 1.0 - smoothstep(-0.2, 0.02, altitude),
        }
    }
}

/// The lamp materials, their full emission and what to multiply it by under
/// Solari, for [`stage_lamps`].
#[derive(Resource, Default)]
pub(crate) struct LampMaterials {
    materials: Vec<(Handle<StandardMaterial>, LinearRgba, f32)>,
    seen: std::collections::HashSet<AssetId<StandardMaterial>>,
}

/// Scales lamp emission and practical lights to [`LampLevel`].
#[allow(clippy::too_many_arguments)]
fn stage_lamps(
    level: Res<LampLevel>,
    knobs: Option<Res<PerfKnobs>>,
    lamp_materials: Res<LampMaterials>,
    capabilities: Option<Res<RendererCapabilities>>,
    cameras: Query<&RenderFeatures, crate::MainView>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut lights: Query<(&PracticalLight, &mut PointLight, &mut Visibility)>,
    mut applied: Local<(f32, usize, bool)>,
) {
    let glow = level.glow;
    let count = lamp_materials.materials.len();
    // Under Solari the lamp glass is the light: its emission is radiance, and
    // the point lights below light nothing but glass.
    let raytraced = capabilities.is_some_and(|capabilities| {
        cameras.iter().any(|features| {
            features.lighting == LightingTechnique::Solari
                && capabilities.supports_lighting(LightingTechnique::Solari)
        })
    });
    if (applied.0 - glow).abs() > 0.002
        || applied.1 != count
        || applied.2 != raytraced
        || (glow != applied.0 && (glow == 0.0 || glow == 1.0))
    {
        for (handle, full, radiance) in &lamp_materials.materials {
            if let Some(mut material) = materials.get_mut(handle) {
                let gain = if raytraced { *radiance } else { 1.0 };
                material.emissive = *full * (glow * gain);
            }
        }
        *applied = (glow, count, raytraced);
    }
    let enabled = knobs.is_none_or(|knobs| knobs.practical_lights);
    for (practical, mut light, mut visibility) in &mut lights {
        let start = practical.order * 0.8;
        let on = smoothstep(start, start + 0.2, level.lights);
        let intensity = practical.base_intensity * on;
        if (light.intensity - intensity).abs() > 1e-3 {
            light.intensity = intensity;
        }
        visibility.set_if_neq(if enabled && on > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// A stable 0..1 number per lamp position.
fn lamp_order(position: Vec3) -> f32 {
    let hash = (position.dot(Vec3::new(12.9898, 78.233, 37.719))).sin() * 43_758.547;
    hash.fract().abs()
}

/// Applies the scene's detail and the menu's knobs when either changes, so
/// the menus can switch them without a restart.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn apply_perf(
    detail: Res<SceneDetail>,
    knobs: Res<PerfKnobs>,
    capabilities: Res<RendererCapabilities>,
    cameras: Query<&RenderFeatures, crate::MainView>,
    mut raytraced: Local<bool>,
    mut shadow_map: ResMut<bevy::light::DirectionalLightShadowMap>,
    mut suns: Query<(&mut DirectionalLight, &mut bevy::light::CascadeShadowConfig), With<SunLight>>,
    mut lights: Query<(&PracticalLight, &mut PointLight)>,
) {
    // Solari traces the sun's shadows, so its shadow maps would be drawn for
    // nothing.
    let solari = cameras.iter().any(|features| {
        features.lighting == LightingTechnique::Solari
            && capabilities.supports_lighting(LightingTechnique::Solari)
    });
    if !(detail.is_changed() || knobs.is_changed() || solari != *raytraced) {
        return;
    }
    *raytraced = solari;
    let size = detail.shadow_map_size();
    if shadow_map.size != size {
        shadow_map.size = size;
    }
    for (mut sun, mut cascades) in &mut suns {
        let shadow_maps = knobs.sun_shadows && !solari;
        if sun.shadow_maps_enabled != shadow_maps {
            sun.shadow_maps_enabled = shadow_maps;
        }
        // The sun's contact shadows go with its shadow maps.
        let contact = shadow_maps && detail.sun_contact_shadows();
        if sun.contact_shadows_enabled != contact {
            sun.contact_shadows_enabled = contact;
        }
        *cascades = detail.cascades();
    }
    // `stage_lamps` shows and hides the lights.
    let scale = detail.light_range_scale();
    let lamp_contact = detail.lamp_contact_shadows() && !solari;
    for (practical, mut light) in &mut lights {
        light.range = practical.base_range * scale;
        if light.contact_shadows_enabled != lamp_contact {
            light.contact_shadows_enabled = lamp_contact;
        }
        // Solari traces the lamps' shadows as it does the sun's.
        let shadow_maps = practical.casts_shadows && detail.lamp_shadows && !solari;
        if light.shadow_maps_enabled != shadow_maps {
            light.shadow_maps_enabled = shadow_maps;
        }
    }
    info!("Scene detail {:?}, {knobs:?}", *detail);
}

/// Whether `StandardMaterial` is bindless on this device. Without it every
/// material is its own bind group and batch, which costs DX12 a lot of CPU
/// time per frame (see `patches/README.md`).
fn log_bindless(device: Option<Res<bevy::render::renderer::RenderDevice>>) {
    let Some(device) = device else {
        return;
    };
    let bindless = bevy::render::material_bind_groups::material_uses_bindless_resources::<
        StandardMaterial,
    >(&device);
    let limits = device.limits();
    info!(
        "StandardMaterial bindless: {bindless} (texture binding arrays: {}, sampler array limit: {}, slab: {})",
        device
            .features()
            .contains(bevy::render::settings::WgpuFeatures::TEXTURE_BINDING_ARRAY),
        limits.max_binding_array_sampler_elements_per_shader_stage,
        bevy::render::render_resource::auto_bindless_slab_resource_limit(),
    );
}

/// The sky's environment maps, when the atmosphere is off (`BISTRO_NO_ATMOSPHERE`).
const ENV_DIFFUSE: &str = "environment_maps/san_giuseppe_bridge_4k_diffuse.ktx2";
const ENV_SPECULAR: &str = "environment_maps/san_giuseppe_bridge_4k_specular.ktx2";

/// The scene's textures are kept on the GPU only.
///
/// Bevy's glTF loader keeps a main-world (CPU) copy of every texture by
/// default (`GltfLoaderSettings::load_materials` is both worlds, and it
/// becomes each texture's `asset_usage`). The Bistro's textures are 1.75 GB
/// of BC7, and nothing here reads their texels on the CPU: the materials are
/// changed through their parameters (`fix_scene_materials`), which keeps the
/// texture handles and does not touch the images, and `prepare_asset` of a
/// material finds the textures in the render world whether or not the main
/// world has their data. Without the copy the main world keeps each image's
/// size and format only. On a GPU that shares memory with the CPU (Apple,
/// AMD APUs, Intel integrated) the copy was taken from the same pool as the
/// GPU's. See docs/bistro.md, "Assets".
///
/// The meshes keep theirs (`load_meshes` stays at both worlds, ~241 MB):
/// Solari reads them on the CPU and rewrites their vertex layout
/// (`bevy_render_targets::make_mesh_raytraceable`).
fn gpu_only_textures(settings: &mut bevy::gltf::GltfLoaderSettings) {
    settings.load_materials = bevy::asset::RenderAssetUsages::RENDER_WORLD;
}

/// A glTF file's first scene with [`gpu_only_textures`], which the loading
/// screen does not wait for: a layer's, loaded behind the scene that is up.
pub(crate) fn load_scene_behind(
    asset_server: &AssetServer,
    path: &str,
) -> Handle<bevy::world_serialization::WorldAsset> {
    asset_server
        .load_builder()
        .with_settings(gpu_only_textures)
        .load(format!("{path}#Scene0"))
}

/// Loads a glTF file's first scene with [`gpu_only_textures`], and has the
/// readiness wait for the file and everything in it. The file itself is what
/// is tracked: its `#Scene0` lists the meshes but not the textures.
pub(crate) fn load_scene(
    asset_server: &AssetServer,
    readiness: &mut RenderReadiness,
    path: impl Into<String>,
) -> Handle<bevy::world_serialization::WorldAsset> {
    let path: String = path.into();
    let file: Handle<bevy::gltf::Gltf> = asset_server
        .load_builder()
        .with_settings(gpu_only_textures)
        .load(path.clone());
    readiness.track_asset(path.clone(), file.untyped());
    asset_server
        .load_builder()
        .with_settings(gpu_only_textures)
        .load(format!("{path}#Scene0"))
}

/// An environment map, on the GPU only like the scene's textures: Bevy reads
/// only its size and format in the main world.
fn load_environment_map(
    asset_server: &AssetServer,
    readiness: &mut RenderReadiness,
    path: &'static str,
) -> Handle<Image> {
    let handle: Handle<Image> = asset_server
        .load_builder()
        .with_settings(|settings: &mut bevy::image::ImageLoaderSettings| {
            settings.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
        })
        .load(path);
    readiness.track_asset(path, handle.clone().untyped());
    handle
}

fn setup(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut scattering_mediums: ResMut<Assets<ScatteringMedium>>,
    mut lighting: ResMut<LightingState>,
    mut day_night: ResMut<DayNight>,
    cli: Res<Cli>,
    adapter: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
    mut readiness: ResMut<RenderReadiness>,
    mut images: ResMut<Assets<Image>>,
) {
    let profile = ScaleProfile::detect(adapter.as_deref());
    info!("Scene profile: {profile:?} (BISTRO_PROFILE=full|igpu overrides)");
    let mut detail = SceneDetail::for_profile(profile);
    // Lamp shadows start off on DirectX 12 (`SceneDetail::lamp_shadows`).
    let dx12 = adapter
        .as_deref()
        .is_some_and(|info| format!("{:?}", info.backend) == "Dx12");
    if dx12 && env_parse::<u32>("BISTRO_LAMP_SHADOWS").is_none() {
        detail.lamp_shadows = false;
    }
    commands.insert_resource(profile);
    commands.insert_resource(scatter_detail(profile));
    commands.insert_resource(detail);
    commands.insert_resource(PerfKnobs::from_env());
    commands.insert_resource(bevy::light::DirectionalLightShadowMap {
        size: detail.shadow_map_size(),
    });

    // Each scene spawns its geometry and hands back its camera/sun pose; the
    // one shared pipeline (below) spawns the camera, sun and IBL for all.
    // The same path a scene change takes (`scenes::scene_swap`).
    let scene = scenes::current();
    let definition = scenes::spawn_scene(
        &mut scenes::SceneBuild {
            commands: &mut commands,
            asset_server: &asset_server,
            images: &mut images,
            readiness: &mut readiness,
            cli: &cli,
        },
        scene,
    );
    lighting.azimuth_deg = definition.sun_azimuth_deg;
    lighting.elevation_deg = definition.sun_elevation_deg;
    day_night.day_ev = definition.exposure_ev100;
    // Offscreen: the view is drawn into an image of the window's size.
    if offscreen::pace().is_some() {
        offscreen::make_target(&mut images, cli.width(), cli.height());
    }

    spawn_demo_pipeline(
        &mut commands,
        &asset_server,
        &mut scattering_mediums,
        &mut readiness,
        &cli,
        adapter.as_deref(),
        &detail,
        &definition,
    );
}

/// The Bistro: the street, the dining room behind its windows, the room's
/// light probes, and (opt in) the upstream "fake GI" lights.
pub(crate) fn spawn_bistro(
    build: &mut scenes::SceneBuild,
    pack: &bevy_render_packs::Pack,
) -> scenes::SceneDefinition {
    let cli = build.cli;
    build.commands.spawn((
        WorldAssetRoot(load_scene(
            build.asset_server,
            build.readiness,
            pack.asset("BistroExterior.gltf"),
        )),
        scenes::SceneRoot,
        scenes::BistroRoot,
        scenes::SceneLamps,
    ));
    // The interior is visible through the cafe/shop windows and carries its
    // own practical lights. The original Bistro demo loads both scenes.
    if std::env::var_os("BISTRO_NO_INTERIOR").is_none() {
        build.commands.spawn((
            WorldAssetRoot(load_scene(
                build.asset_server,
                build.readiness,
                pack.asset("BistroInterior_Wine.gltf"),
            )),
            InteriorScene,
            interior_fit(),
            scenes::SceneRoot,
            scenes::BistroRoot,
            scenes::SceneLamps,
        ));
        spawn_interior_probe(build.commands, build.images);
    }

    // The upstream "fake GI" file is not bounce light: its seven spot lights
    // point straight up/sideways (90 degrees about X), so they illuminate the
    // undersides of awnings, tables, plants, and facades. With the qian-o
    // conversion they read as a strong light from below and blow out nearby
    // props. They are opt-in for comparison with the upstream demo.
    if cli.fake_gi() {
        build.commands.spawn((
            WorldAssetRoot(load_scene(
                build.asset_server,
                build.readiness,
                pack.asset("BistroExteriorFakeGI.gltf"),
            )),
            FakeGiRoot,
            scenes::SceneRoot,
            scenes::BistroRoot,
        ));
    }

    // The Bistro's camera pose: a captured preset, the CLI's choice, or an
    // explicit `BISTRO_CAMERA_POS`/`BISTRO_CAMERA_LOOK_AT`.
    let presets = bistro_camera_presets();
    let mut camera = presets[cli.camera().unwrap_or(0).min(presets.len() - 1)];
    let vec3 = |name: &str| -> Option<Vec3> {
        let value = std::env::var(name).ok()?;
        let parts: Vec<f32> = value
            .split(',')
            .filter_map(|v| v.trim().parse().ok())
            .collect();
        (parts.len() == 3).then(|| Vec3::new(parts[0], parts[1], parts[2]))
    };
    if let (Some(position), Some(target)) =
        (vec3("BISTRO_CAMERA_POS"), vec3("BISTRO_CAMERA_LOOK_AT"))
    {
        camera = Transform::from_translation(position).looking_at(target, Vec3::Y);
    }
    scenes::SceneDefinition {
        camera,
        fov_degrees: 60.0,
        far: 1000.0,
        sun_azimuth_deg: cli.sun_azimuth(),
        sun_elevation_deg: cli.sun_elevation(),
        exposure_ev100: cli.exposure(),
    }
}

/// The demo's one shared render pipeline: the camera (with its render
/// features, AO, upscaler, lighting, TAA, transmission), the atmosphere, the
/// IBL and the sun with its cascades. Every scene gets this; a
/// [`scenes::SceneDefinition`] supplies only the camera pose, the sun
/// direction and the exposure.
pub(crate) fn spawn_demo_pipeline(
    commands: &mut Commands,
    asset_server: &AssetServer,
    scattering_mediums: &mut Assets<ScatteringMedium>,
    mut readiness: &mut RenderReadiness,
    cli: &Cli,
    adapter: Option<&bevy::render::renderer::RenderAdapterInfo>,
    detail: &SceneDetail,
    definition: &scenes::SceneDefinition,
) {
    let use_atmosphere = std::env::var_os("BISTRO_NO_ATMOSPHERE").is_none();
    let no_ibl = std::env::var_os("BISTRO_NO_IBL").is_some();
    let ibl_intensity = cli.ibl();

    if use_atmosphere {
        let medium = scattering_mediums.add(ScatteringMedium::earth(256, 256));
        commands.spawn(Atmosphere::earth(medium));
    }

    let camera = commands
        .spawn((
            Camera3d::default(),
            Hdr,
            Msaa::Off,
            Exposure {
                ev100: definition.exposure_ev100,
            },
            definition.camera,
            // The scene, the cloud dome (sky only, see `clouds`) and the rain.
            RenderLayers::from_layers(&[0, clouds::CLOUD_LAYER, RAIN_LAYER]),
            bevy_render_weather::WeatherCamera,
            bevy_render_scatter::ScatterViewer,
            (
                bevy_water2::WaterViewer,
                bevy_render_targets::landscape::TerrainViewer,
            ),
            Projection::Perspective(PerspectiveProjection {
                fov: definition.fov_degrees.to_radians(),
                near: 0.1,
                far: definition.far,
                ..default()
            }),
            FreeCamera {
                walk_speed: 8.0,
                run_speed: 24.0,
                ..default()
            },
            // Window glass is a transmissive material: what is behind it is
            // read from a copy of the picture made before the glass is drawn.
            // With 0 steps there is no copy and every pane is black, which
            // hides the interior (Bevy's own Bistro example uses 0, with a
            // scene file whose glass is not transmissive).
            ScreenSpaceTransmission {
                steps: env_parse("BISTRO_TRANSMISSION_STEPS").unwrap_or(1),
                quality: ScreenSpaceTransmissionQuality::Low,
            },
            RenderFeatures {
                // CORTAO unless `BISTRO_AO` names another (`Cli::ao`); O steps on.
                ao: cli.ao(),
                upscaler: cli.upscaler(),
                upscaler_quality: cli.quality(),
                frame_generation: cli.framegen(),
                lighting: cli.lighting(),
                // ReSTIR follows the denoiser (`SolariDenoiser::default_restir`,
                // measured in docs/solari-denoising.md) unless
                // `BISTRO_SOLARI_RESTIR` is 0 or 1.
                solari_restir: env_parse::<u32>("BISTRO_SOLARI_RESTIR")
                    .map_or(cli.solari_denoiser().default_restir(), |on| on != 0),
                // `BISTRO_SOLARI_DENOISER=dlss-rr` (DLSS Ray Reconstruction)
                // or `svgf` (this workspace's own filter, any GPU).
                solari_denoiser: cli.solari_denoiser(),
                // CACAO traces every pixel here, as CORTAO does: at half
                // resolution its rebuild leaves blotches in dark nooks that
                // the temporal filter cannot average away.
                // `BISTRO_CACAO_HALF=1`, or the menu's "AO resolution" row,
                // turns half resolution on.
                cacao_half_resolution: env_parse::<u32>("BISTRO_CACAO_HALF")
                    .is_some_and(|on| on != 0),
                ..default()
            },
            TemporalAntiAliasing::default(),
            // `BISTRO_CORTAO_*` set a parameter at start, for tuning runs.
            Cortao {
                max_radius: env_parse("BISTRO_CORTAO_RADIUS").unwrap_or(0.75),
                max_screenspace_radius_height_ratio: env_parse("BISTRO_CORTAO_SCREEN_RADIUS")
                    .unwrap_or(0.1),
                // Measured against ray-traced occlusion (`BISTRO_AO_REFERENCE`):
                // the reference value of 4 is the closest on solid geometry
                // and 12% too dark on hedges; 2 is the closest overall.
                max_slope_compensation: env_parse("BISTRO_CORTAO_SLOPE").unwrap_or(2.0),
                backface_threshold: env_parse("BISTRO_CORTAO_BACKFACE_THRESHOLD")
                    .unwrap_or(Cortao::default().backface_threshold),
                backface_boost: env_parse("BISTRO_CORTAO_BACKFACE_BOOST")
                    .unwrap_or(Cortao::default().backface_boost),
                mip_bias: env_parse("BISTRO_CORTAO_MIP_BIAS").unwrap_or(Cortao::default().mip_bias),
                strength: env_parse("BISTRO_CORTAO_STRENGTH").unwrap_or(Cortao::default().strength),
                // Every pixel is traced, as in the reference implementation.
                // Half resolution (one pixel in four, rebuilt by the filter)
                // leaves 2x2 blotches that a temporal filter cannot average
                // away, and under an upscaler it traces a third of the output
                // resolution: the occlusion reads as noise. `BISTRO_CORTAO_HALF=1`,
                // or the menu's "AO resolution" row, turns it on.
                half_resolution: env_parse::<u32>("BISTRO_CORTAO_HALF").is_some_and(|on| on != 0),
                // `BISTRO_CORTAO_VIEW=ao` or `bent` shows CORTAO's buffer
                // instead of the picture.
                display: match std::env::var("BISTRO_CORTAO_VIEW").as_deref() {
                    Ok("ao") => CortaoDisplay::VisualizeOcclusion,
                    Ok("bent") => CortaoDisplay::VisualizeBentNormal,
                    _ => CortaoDisplay::SceneOnly,
                },
                ..default()
            },
        ))
        .id();

    // Offscreen, the view's picture goes to the image, and the menus with it.
    if let Some(image) = offscreen::target() {
        commands.entity(camera).insert((
            bevy::camera::RenderTarget::from(image),
            bevy::ui::IsDefaultUiCamera,
            // The lamps' shadow detail follows this view: there is no window
            // for Bevy to find the view by.
            bevy::camera::ShadowLodOrigin,
        ));
    }

    match std::env::var("BISTRO_SHADOW_FILTER").as_deref() {
        Ok("hw2x2") | Ok("hardware") => {
            commands
                .entity(camera)
                .insert(bevy::light::ShadowFilteringMethod::Hardware2x2);
        }
        Ok("temporal") => {
            commands
                .entity(camera)
                .insert(bevy::light::ShadowFilteringMethod::Temporal);
        }
        _ => {}
    }

    // Two-phase GPU occlusion culling (needs the depth prepass, which TAA and
    // every AO/upscaler path already require). Skips meshes hidden behind
    // walls, e.g. the interior scene seen from the square.
    if env_parse::<u32>("BISTRO_OCCLUSION_CULLING").unwrap_or(0) != 0 {
        commands.entity(camera).insert((
            bevy::core_pipeline::prepass::DepthPrepass,
            bevy::render::occlusion_culling::OcclusionCulling,
        ));
    }

    let occlusion_culling = env_parse::<u32>("BISTRO_OCCLUSION_CULLING").unwrap_or(0) != 0;
    if direct_drawing(adapter) && !occlusion_culling {
        info!("Drawing meshes directly (BISTRO_DIRECT_DRAWING=0|1 overrides)");
        commands
            .entity(camera)
            .insert(bevy::render::view::NoIndirectDrawing);
    }

    // The lights say which of them have contact shadows (`SceneDetail`,
    // which the Graphics menu changes); the camera only allows them.
    if env_parse::<u32>("BISTRO_CONTACT_SHADOWS") != Some(0) {
        commands
            .entity(camera)
            .insert(bevy::pbr::ContactShadows::default());
    }

    if std::env::var_os("BISTRO_NO_BLOOM").is_none() {
        commands.entity(camera).insert(Bloom {
            intensity: cli.bloom(),
            ..default()
        });
    }

    if use_atmosphere {
        commands
            .entity(camera)
            .insert(AtmosphereSettings::default());
        if !no_ibl {
            commands
                .entity(camera)
                .insert(AtmosphereEnvironmentMapLight {
                    // The full-strength atmosphere IBL washes out the Bistro
                    // materials; keep enough sky fill without flattening the sun.
                    intensity: 0.35,
                    ..default()
                });
        }
    } else if !no_ibl {
        commands.entity(camera).insert(EnvironmentMapLight {
            diffuse_map: load_environment_map(&asset_server, &mut readiness, ENV_DIFFUSE),
            specular_map: load_environment_map(&asset_server, &mut readiness, ENV_SPECULAR),
            intensity: ibl_intensity,
            ..default()
        });
    }

    // Diagnostic: show the IBL cubemap itself so its orientation is visible.
    if !use_atmosphere && std::env::var_os("BISTRO_SKYBOX").is_some() {
        commands.entity(camera).insert(Skybox {
            image: Some(load_environment_map(
                &asset_server,
                &mut readiness,
                ENV_SPECULAR,
            )),
            // The IBL intensity is far too bright for a visible skybox with
            // scene exposure; default to a readable diagnostic brightness.
            brightness: std::env::var("BISTRO_SKYBOX_BRIGHTNESS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(ibl_intensity * 0.05),
            ..default()
        });
    }

    if std::env::var_os("BISTRO_NO_SUN").is_none() {
        let sun = commands
            .spawn((
                SunLight,
                DirectionalLight {
                    color: Color::srgb(1.0, 0.87, 0.78),
                    // The atmosphere path wants raw sunlight; the explicit
                    // BISTRO_SUN override still wins for static-env comparisons.
                    illuminance: cli.sun(),
                    shadow_maps_enabled: env_parse::<u32>("BISTRO_SUN_SHADOWS") != Some(0),
                    shadow_depth_bias: 0.1,
                    shadow_normal_bias: 0.2,
                    contact_shadows_enabled: detail.sun_contact_shadows(),
                    ..default()
                },
                sun_transform(definition.sun_azimuth_deg, definition.sun_elevation_deg),
                SunDisk::EARTH,
                detail.cascades(),
            ))
            .id();
        // Shadow cascades get the same two-phase occlusion culling.
        if env_parse::<u32>("BISTRO_OCCLUSION_CULLING").unwrap_or(0) != 0 {
            commands
                .entity(sun)
                .insert(bevy::render::occlusion_culling::OcclusionCulling);
        }

        commands.spawn((
            MoonLight,
            DirectionalLight {
                color: Color::srgb(0.55, 0.68, 1.0),
                illuminance: 0.0,
                shadow_maps_enabled: false,
                ..default()
            },
            sun_transform(
                definition.sun_azimuth_deg + 180.0,
                -definition.sun_elevation_deg,
            ),
            SunDisk {
                angular_size: 0.007,
                intensity: 0.35,
            },
        ));
    }
}

/// A parsed environment variable, for scripted tuning runs.
pub(crate) fn env_parse<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
}

#[derive(Component)]
pub(crate) struct SunLight;

#[derive(Component)]
pub(crate) struct MoonLight;

#[derive(Component)]
struct FakeGiRoot;

#[derive(Component)]
pub(crate) struct StatsRoot;

#[derive(Component)]
struct StatsText;

#[derive(Component)]
struct ModeText;

/// Where the view is and what lights it, in the form `BISTRO_CAMERA_POS`,
/// `BISTRO_CAMERA_LOOK_AT`, `BISTRO_SUN_AZIMUTH` and `BISTRO_SUN_ELEVATION`
/// take: a screenshot carries what it takes to stand in the same place.
#[derive(Component)]
pub(crate) struct PlaceText;

#[derive(Component)]
struct FrameBar;

#[derive(Resource, Default)]
pub(crate) struct DisplayState {
    windowed_size: Option<Vec2>,
    windowed_position: Option<IVec2>,
}

impl DisplayState {
    /// The window's size before it went fullscreen.
    pub(crate) fn windowed_size(&self) -> Option<Vec2> {
        self.windowed_size
    }
}

const GRAPH_BARS: usize = 88;
const GRAPH_HEIGHT: f32 = 48.0;
const GRAPH_MAX_MS: f32 = 33.3;
const LABEL_COLOR: Color = Color::srgb(0.72, 0.78, 0.9);
const VALUE_COLOR: Color = Color::srgb(0.95, 0.82, 0.4);
const HINT_COLOR: Color = Color::srgb(0.52, 0.58, 0.7);
const FRAME_GOOD: Color = Color::srgb(0.3, 0.9, 0.45);
const FRAME_WARN: Color = Color::srgb(0.95, 0.75, 0.25);
const FRAME_BAD: Color = Color::srgb(0.95, 0.3, 0.25);

#[derive(Resource, Default)]
struct FrameGraph {
    history: VecDeque<f32>,
    bars: Vec<Entity>,
}

/// "API Vulkan   GPU AMD Radeon RX 6850M XT": the graphics API and the GPU the
/// demo renders on, for the performance overlay.
fn renderer_line(adapter: Option<&bevy::render::renderer::RenderAdapterInfo>) -> String {
    let Some(info) = adapter else {
        return "No renderer".to_string();
    };
    // `wgpu::Backend` is not re-exported by Bevy; its Debug name is stable.
    let api = match format!("{:?}", info.backend).as_str() {
        "Dx12" => "DirectX 12".to_string(),
        "Gl" => "OpenGL".to_string(),
        other => other.to_string(),
    };
    let mut gpu = info.name.clone();
    for mark in ["(R)", "(TM)", "(tm)", "\u{2122}", "\u{ae}"] {
        gpu = gpu.replace(mark, "");
    }
    // AMD's Vulkan driver reports its trademark sign as a plain "T".
    let gpu = gpu.replace("RadeonT ", "Radeon ");
    let gpu = gpu.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("API {api}   GPU {gpu}")
}

fn spawn_stats(
    mut commands: Commands,
    adapter: Option<Res<bevy::render::renderer::RenderAdapterInfo>>,
) {
    let mut bar_entities = Vec::with_capacity(GRAPH_BARS);

    let panel = commands
        .spawn((
            StatsRoot,
            Node {
                position_type: PositionType::Absolute,
                top: px(12),
                left: px(12),
                width: px(300),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(8)),
                row_gap: px(4),
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(px(8)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.86)),
            BorderColor::all(Color::srgba(0.3, 0.36, 0.46, 0.7)),
        ))
        .id();

    commands.entity(panel).with_children(|panel| {
        panel.spawn((
            Text::new("PERFORMANCE"),
            TextFont::from_font_size(12.0),
            TextColor(Color::WHITE),
        ));
        panel.spawn((
            StatsText,
            Text::new("FPS   --    frame   -- ms"),
            TextFont::from_font_size(11.0),
            TextColor(VALUE_COLOR),
        ));
        panel.spawn((
            ModeText,
            Text::new("MODE Fly   Alt+F cycle   Esc menu"),
            TextFont::from_font_size(8.5),
            TextColor(LABEL_COLOR),
        ));
        panel.spawn((
            PlaceText,
            Text::new(""),
            TextFont::from_font_size(9.0),
            TextColor(LABEL_COLOR),
        ));
        panel
            .spawn(Node {
                width: percent(100.0),
                height: px(GRAPH_HEIGHT),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexEnd,
                column_gap: px(1.0),
                ..default()
            })
            .with_children(|row| {
                for _ in 0..GRAPH_BARS {
                    let bar = row
                        .spawn((
                            FrameBar,
                            Node {
                                width: px(2.0),
                                height: px(1.0),
                                ..default()
                            },
                            BackgroundColor(FRAME_GOOD),
                        ))
                        .id();
                    bar_entities.push(bar);
                }
            });
        panel.spawn((
            Text::new("16.7 ms = 60 FPS    33.3 ms = 30 FPS"),
            TextFont::from_font_size(8.0),
            TextColor(HINT_COLOR),
        ));
        panel.spawn((
            Text::new(renderer_line(adapter.as_deref())),
            TextFont::from_font_size(9.0),
            TextColor(LABEL_COLOR),
        ));
        panel.spawn((
            Text::new("Alt+Enter fullscreen    N day/night"),
            TextFont::from_font_size(7.5),
            TextColor(HINT_COLOR),
        ));
    });

    commands.insert_resource(FrameGraph {
        history: vec![0.0; GRAPH_BARS].into(),
        bars: bar_entities,
    });
}

/// The shown scene's static cameras (`scenes::SceneId::cameras`).
pub(crate) fn camera_presets() -> Vec<Transform> {
    scenes::current()
        .cameras()
        .into_iter()
        .map(|camera| camera.transform)
        .collect()
}

/// The Bistro's static cameras, which its tour and benchmark are measured on.
pub(crate) fn bistro_camera_presets() -> Vec<Transform> {
    // Captured placements 2-6. Keep their yaw; the height and tilt match the
    // old "Street" reference preset.
    let mut presets = vec![
        street_tilt_camera(10.2707, -47.1961, 167.34),
        street_tilt_camera(-15.0939, 4.1259, 48.10),
        street_tilt_camera(-4.6711, 5.9564, -0.22),
        street_tilt_camera(-4.8085, -4.9517, 16.65),
        street_tilt_camera(-9.3826, 10.3034, 99.09),
    ];
    // Inside the bistro: the bar and the laid tables from beside the door,
    // and the room from its far end, looking at the door and the windows of
    // both fronts. Not there when the dining room is not loaded.
    if std::env::var_os("BISTRO_NO_INTERIOR").is_none() {
        presets.extend([
            Transform::from_xyz(4.4, 2.85, -4.4).looking_at(Vec3::new(13.1, 2.6, 0.0), Vec3::Y),
            Transform::from_xyz(13.1, 2.85, -2.2).looking_at(Vec3::new(-3.3, 2.2, -1.1), Vec3::Y),
        ]);
    }
    presets
}

/// Captured camera position and yaw with the Street preset's height and tilt.
fn street_tilt_camera(x: f32, z: f32, yaw_degrees: f32) -> Transform {
    const STREET_HEIGHT: f32 = 2.9985719;
    const STREET_PITCH_DEGREES: f32 = 0.24707014;

    let yaw = yaw_degrees.to_radians();
    let pitch = STREET_PITCH_DEGREES.to_radians();
    let direction = Vec3::new(
        pitch.cos() * yaw.sin(),
        pitch.sin(),
        -pitch.cos() * yaw.cos(),
    );
    let position = Vec3::new(x, STREET_HEIGHT, z);
    Transform::from_translation(position).looking_at(position + direction, Vec3::Y)
}

/// How the free camera behaves when it is not on a static camera.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CameraMode {
    /// A static camera; free movement is disabled.
    Static,
    /// Grounded walk with floor clamping.
    Walk,
    /// Free 6-DOF fly camera.
    #[default]
    Fly,
}

/// The sky's clock. Off, the sun stays where the menu's sliders put it and
/// the exposure is the slider's. On, the sun follows `time_hours` along its
/// daily arc, and the exposure and the lamps follow the sun's height.
#[derive(Resource, Clone, Copy, Debug)]
pub(crate) struct DayNight {
    pub enabled: bool,
    /// The clock advances by itself. Off, the hour stays put unless something
    /// sets it (the tour) or a swap is under way.
    pub running: bool,
    pub time_hours: f32,
    pub speed_hours_per_second: f32,
    /// The arc's highest point, at noon, in degrees.
    pub peak_elevation: f32,
    /// Turns the arc about the vertical, so that it can pass through a sun
    /// placed by hand ([`DayNight::adopt`]).
    pub azimuth_offset: f32,
    /// The exposure in full daylight.
    pub day_ev: f32,
    /// Seconds into a day/night swap: twelve hours in [`SWAP_SECONDS`].
    pub swap: Option<f32>,
    /// What a button or key asked for; [`day_night_cycle`] carries it out.
    pub request: Option<SkyRequest>,
}

/// Asked of the sky by the Scene menu or a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SkyRequest {
    /// Start the running clock, or go back to the sliders.
    ToggleCycle,
    /// Twelve hours on, quickly: day to night or night to day.
    Swap,
}

/// The sun's highest point on the default arc, in degrees.
const PEAK_ELEVATION: f32 = 75.0;
/// The exposure at night: set for the lamps.
pub(crate) const NIGHT_EV: f32 = 6.0;
/// How long a day/night swap takes.
const SWAP_SECONDS: f32 = 4.0;
/// The share of the daylight on the street that is not straight from the
/// sun: what is left of it when a cloud takes the sun away altogether.
pub(crate) const SKY_SHARE: f32 = 0.35;

impl Default for DayNight {
    fn default() -> Self {
        Self {
            enabled: std::env::var("BISTRO_DAY_NIGHT")
                .map(|value| value == "1")
                .unwrap_or(false),
            running: true,
            time_hours: std::env::var("BISTRO_TIME_HOURS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(12.0),
            // One full day in 240 seconds. `BISTRO_DAY_SPEED` (hours per
            // second) overrides; 0 holds the sky at `BISTRO_TIME_HOURS`.
            speed_hours_per_second: env_parse("BISTRO_DAY_SPEED").unwrap_or(0.1),
            peak_elevation: PEAK_ELEVATION,
            azimuth_offset: 0.0,
            day_ev: env_parse("BISTRO_EXPOSURE").unwrap_or(13.5),
            swap: None,
            // `BISTRO_NIGHT=1` starts with a swap to the night.
            request: (env_parse("BISTRO_NIGHT") == Some(1)).then_some(SkyRequest::Swap),
        }
    }
}

impl DayNight {
    /// The sun's azimuth and elevation at `hours`, in degrees. Twelve hours
    /// later it is exactly opposite.
    pub(crate) fn sun_at(&self, hours: f32) -> (f32, f32) {
        let phase = (hours - 6.0) / 24.0 * (2.0 * PI);
        (
            hours / 24.0 * 360.0 - 90.0 + self.azimuth_offset,
            phase.sin() * self.peak_elevation,
        )
    }

    /// Puts the clock and the arc where the sun already is, so that turning
    /// the clock on does not move the sun.
    pub(crate) fn adopt(&mut self, azimuth: f32, elevation: f32) {
        self.peak_elevation = PEAK_ELEVATION.max(elevation.abs());
        let phase = (elevation / self.peak_elevation).clamp(-1.0, 1.0).asin();
        self.time_hours = (6.0 + phase / (2.0 * PI) * 24.0).rem_euclid(24.0);
        self.azimuth_offset = 0.0;
        self.azimuth_offset = azimuth - self.sun_at(self.time_hours).0;
    }

    /// The sky held at `hours` on the default arc, the clock stopped: what
    /// the tour does, and a capture plan's `time_hours`.
    pub(crate) fn hold_at(&mut self, hours: f32) {
        self.enabled = true;
        self.running = false;
        self.reset_arc();
        self.time_hours = hours;
    }

    /// Back to the default arc, which the tour and the bench measure on.
    pub(crate) fn reset_arc(&mut self) {
        self.peak_elevation = PEAK_ELEVATION;
        self.azimuth_offset = 0.0;
        self.swap = None;
    }

    /// Hours to add this frame for a swap that is `elapsed` seconds in, and
    /// the swap's new state.
    fn swap_step(elapsed: f32, delta: f32) -> (f32, Option<f32>) {
        let ease = |seconds: f32| smoothstep(0.0, SWAP_SECONDS, seconds);
        let next = elapsed + delta;
        (
            12.0 * (ease(next) - ease(elapsed)),
            (next < SWAP_SECONDS).then_some(next),
        )
    }
}

/// How much of the day's exposure the sun's height calls for: 1 with the sun
/// up, 0 at night. From the sine of the sun's altitude.
pub(crate) fn daylight(altitude: f32) -> f32 {
    // Most of the way between 11 degrees under the horizon and 6 above it;
    // the rest eases in up to 25 degrees, as the low sun gains strength.
    0.7 * smoothstep(-0.2, 0.1, altitude) + 0.3 * smoothstep(0.0, 0.42, altitude)
}

/// What is left of the sun's light once it is under the horizon. It stays on
/// through twilight, when it still lights the sky from below.
fn sun_strength(altitude: f32) -> f32 {
    smoothstep(-0.3, -0.14, altitude)
}

#[derive(Resource)]
struct WalkState {
    floor_y: f32,
    eye_height: f32,
    last_position: Vec3,
}

impl Default for WalkState {
    fn default() -> Self {
        Self {
            floor_y: 0.0,
            // The captured walk poses were ~0.5 m too low at 1.7 m.
            eye_height: 2.2,
            last_position: Vec3::ZERO,
        }
    }
}

pub(crate) fn update_camera_mode(
    mode: Res<CameraMode>,
    mut walk: ResMut<WalkState>,
    mut cameras: Query<(&mut Transform, &mut FreeCameraState), crate::MainView>,
) {
    let Ok((mut transform, mut free_camera)) = cameras.single_mut() else {
        return;
    };

    match *mode {
        CameraMode::Static => {
            free_camera.enabled = false;
            walk.last_position = transform.translation;
        }
        CameraMode::Fly => {
            free_camera.enabled = true;
            walk.last_position = transform.translation;
        }
        CameraMode::Walk => {
            free_camera.enabled = true;

            let ground = walk.floor_y + walk.eye_height;
            let delta = transform.translation - walk.last_position;
            let mut next = walk.last_position + Vec3::new(delta.x, 0.0, delta.z);

            // Drop to the floor when entering walk mode, then ease over small
            // height changes. The Bistro exterior is effectively flat here.
            next.y = if (transform.translation.y - ground).abs() > 2.0 {
                ground
            } else {
                transform.translation.y.lerp(ground, 0.35)
            };

            transform.translation = next;
            walk.last_position = next;
        }
    }
}

fn update_mode_ui(
    mode: Res<CameraMode>,
    day_night: Res<DayNight>,
    mut texts: Query<&mut Text, With<ModeText>>,
) {
    let label = match *mode {
        CameraMode::Static => "Static",
        CameraMode::Walk => "Walk",
        CameraMode::Fly => "Fly",
    };
    let sky = if day_night.enabled {
        format!("{:.1}h", day_night.time_hours)
    } else {
        "manual".to_string()
    };
    let value = format!("MODE {label}   SKY {sky}   Alt+F   Esc menu");
    if let Ok(mut text) = texts.single_mut()
        && text.0 != value
    {
        text.0 = value;
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn day_night_cycle(
    time: Res<Time>,
    mut cycle: ResMut<DayNight>,
    mut lighting: ResMut<LightingState>,
    mut sun: Query<
        (&mut DirectionalLight, &mut Transform, &mut SunDisk),
        (With<SunLight>, Without<MoonLight>, Without<Camera3d>),
    >,
    mut moon: Query<
        (&mut DirectionalLight, &mut Transform, &mut SunDisk),
        (With<MoonLight>, Without<SunLight>, Without<Camera3d>),
    >,
    mut exposure: Query<&mut Exposure, crate::MainView>,
    mut lamps: ResMut<LampLevel>,
    cli: Res<Cli>,
    hold: Res<ExposureHold>,
) {
    if let Some(request) = cycle.request {
        cycle.request = None;
        // Leaving the sliders: the clock starts where the sun is, and keeps
        // the exposure the daylight was set to.
        let leave_sliders = |cycle: &mut DayNight| {
            cycle.adopt(lighting.azimuth_deg, lighting.elevation_deg);
            if lighting.elevation_deg > 15.0
                && let Ok(exposure) = exposure.single()
            {
                cycle.day_ev = exposure.ev100;
            }
            cycle.enabled = true;
        };
        match request {
            SkyRequest::ToggleCycle if cycle.enabled && cycle.running => cycle.enabled = false,
            SkyRequest::ToggleCycle => {
                if !cycle.enabled {
                    leave_sliders(&mut cycle);
                }
                cycle.running = true;
            }
            SkyRequest::Swap if cycle.swap.is_none() => {
                if !cycle.enabled {
                    leave_sliders(&mut cycle);
                    cycle.running = false;
                }
                cycle.swap = Some(0.0);
            }
            SkyRequest::Swap => {}
        }
    }
    if !cycle.enabled && cycle.swap.is_some() {
        cycle.swap = None;
    }

    if cycle.enabled {
        let delta = time.delta_secs();
        let mut hours = cycle.time_hours;
        if cycle.running {
            hours += delta * cycle.speed_hours_per_second;
        }
        if let Some(elapsed) = cycle.swap {
            let (step, swap) = DayNight::swap_step(elapsed, delta);
            hours += step;
            cycle.swap = swap;
        }
        cycle.time_hours = hours.rem_euclid(24.0);
        let (azimuth, elevation) = cycle.sun_at(cycle.time_hours);
        lighting.azimuth_deg = azimuth;
        lighting.elevation_deg = elevation;
    }

    let altitude = lighting.elevation_deg.to_radians().sin();
    // The lamps follow the sun, whoever placed it: off by day.
    lamps.set_if_neq(if std::env::var_os("BISTRO_LAMPS_BY_DAY").is_some() {
        LampLevel::default()
    } else {
        LampLevel::from_sun(altitude)
    });

    if cycle.enabled {
        // The sun is the same light as on a static sky. Bevy's atmosphere
        // reddens and dims it near the horizon, for the sky and for what it
        // lights, so neither is done here.
        let strength = sun_strength(altitude);
        if let Ok((mut light, mut transform, mut disk)) = sun.single_mut() {
            light.illuminance = cli.sun() * strength;
            disk.intensity = strength;
            *transform = sun_transform(lighting.azimuth_deg, lighting.elevation_deg);
        }
        // Night is exposed for the lamps, day for the sun; a capture plan's
        // metered exposure stays as it was frozen.
        if hold.0.is_none()
            && let Ok(mut exposure) = exposure.single_mut()
        {
            exposure.ev100 = NIGHT_EV + (cycle.day_ev - NIGHT_EV) * daylight(altitude);
        }
    }

    // The moon is opposite the sun and takes over around the horizon. Both
    // lights are partly on through twilight, so there is no flip.
    if let Ok((mut light, mut transform, mut disk)) = moon.single_mut() {
        let night = 1.0 - smoothstep(-0.16, 0.16, altitude);
        light.illuminance = 30.0 * night;
        disk.intensity = 0.35 * night;
        *transform = sun_transform(lighting.azimuth_deg + 180.0, -lighting.elevation_deg);
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The keys. `U`, `Y`, `F`, `L` and `O` change heavy settings: like their
/// menu rows they stage the change, which is made once the presses stop
/// (`apply.rs`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn controls(
    keys: Res<ButtonInput<KeyCode>>,
    capabilities: Res<RendererCapabilities>,
    memory: Option<Res<bevy_render_targets::GpuMemoryGate>>,
    mut mode: ResMut<CameraMode>,
    heavy: apply::HeavyRead,
    mut staged: ResMut<apply::Staged>,
    mut cameras: Query<(Entity, &mut Transform), crate::MainView>,
    mut free_cameras: Query<&mut FreeCameraState, crate::MainView>,
    paused: Res<pause::Paused>,
    mut commands: Commands,
    mut settings_ui: Query<&mut Visibility, With<SettingsRoot>>,
    mut debug: ResMut<display::DebugView>,
    mut day_night: ResMut<DayNight>,
) {
    // The Esc menu (pause.rs) owns Esc; shortcuts wait while it is open.
    if paused.is_open() {
        return;
    }
    // N: twelve hours on, day to night or back.
    if keys.just_pressed(KeyCode::KeyN) {
        day_night.request = Some(SkyRequest::Swap);
    }
    // H: the menu bar.
    if keys.just_pressed(KeyCode::KeyH)
        && let Ok(mut visibility) = settings_ui.single_mut()
    {
        *visibility = match *visibility {
            Visibility::Hidden => Visibility::Visible,
            _ => Visibility::Hidden,
        };
    }
    // F1: the performance overlay, as the Debug menu's row.
    if keys.just_pressed(KeyCode::F1) {
        debug.stats = !debug.stats;
    }

    let alt_pressed = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

    // Alt+F cycles Static -> Walk -> Fly -> Walk. From a static camera the
    // first press puts you into walk mode.
    if alt_pressed && keys.just_pressed(KeyCode::KeyF) {
        *mode = match *mode {
            CameraMode::Static => CameraMode::Walk,
            CameraMode::Walk => CameraMode::Fly,
            CameraMode::Fly => CameraMode::Walk,
        };
        if let Ok(mut free_camera) = free_cameras.single_mut() {
            free_camera.enabled = *mode != CameraMode::Static;
            free_camera.velocity = Vec3::ZERO;
        }
    }

    if let Ok((camera, mut cameras)) = cameras.single_mut() {
        let presets = camera_presets();
        let mut preset = None;
        if keys.just_pressed(KeyCode::Digit1) {
            preset = Some(0);
        } else if keys.just_pressed(KeyCode::Digit2) {
            preset = Some(1);
        } else if keys.just_pressed(KeyCode::Digit3) {
            preset = Some(2);
        }
        if let Some(index) = preset.filter(|index| *index < presets.len()) {
            *cameras = presets[index];
            // A jump: the upscaler or TAA must not blend the old view in.
            commands.entity(camera).insert(CameraCut);
            *mode = CameraMode::Static;
            if let Ok(mut free_camera) = free_cameras.single_mut() {
                free_camera.enabled = false;
                free_camera.velocity = Vec3::ZERO;
            }
        }
    }

    // The heavy keys step on from what is staged, and stage.
    let Some(running) = heavy.running() else {
        return;
    };
    let mut features = staged.overlay(&running);

    if keys.just_pressed(KeyCode::KeyL) {
        let next = match features.lighting {
            LightingTechnique::Raster => LightingTechnique::Solari,
            LightingTechnique::Solari => LightingTechnique::Raster,
        };
        if capabilities.supports_lighting(next) {
            features.lighting = next;
        }
    }

    if keys.just_pressed(KeyCode::KeyO) {
        let order = AoTechnique::ALL;
        let start = order
            .iter()
            .position(|technique| *technique == features.ao)
            .unwrap_or(0);
        for step in 1..=order.len() {
            let next = order[(start + step) % order.len()];
            if capabilities.supports_ao(next) {
                features.ao = next;
                break;
            }
        }
    }

    if keys.just_pressed(KeyCode::KeyU) {
        let order = UpscalerTechnique::ALL;
        let start = order
            .iter()
            .position(|t| *t == features.upscaler)
            .unwrap_or(0);
        for step in 1..=order.len() {
            let next = order[(start + step) % order.len()];
            if capabilities.supports_upscaler(next) {
                features.upscaler = next;
                break;
            }
        }
    }

    if keys.just_pressed(KeyCode::KeyY) {
        let order = UpscalerQuality::ALL;
        let start = order
            .iter()
            .position(|q| *q == features.upscaler_quality)
            .unwrap_or(0);
        // The next quality that fits in GPU memory (`GpuMemoryGate`): one
        // that renders more pixels than fit is skipped.
        for step in 1..=order.len() {
            let next = order[(start + step) % order.len()];
            if memory
                .as_deref()
                .is_none_or(|memory| memory.quality_reason(next).is_none())
            {
                features.upscaler_quality = next;
                break;
            }
        }
    }

    if keys.just_pressed(KeyCode::KeyF) && !alt_pressed {
        features.frame_generation = !features.frame_generation;
    }

    if features != staged.overlay(&running) {
        staged.stage(features, &running);
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn update_stats(
    time: Res<Time>,
    diagnostics: Res<DiagnosticsStore>,
    mut graph: ResMut<FrameGraph>,
    mut texts: Query<&mut Text, (With<StatsText>, Without<PlaceText>)>,
    mut places: Query<&mut Text, (With<PlaceText>, Without<StatsText>)>,
    views: Query<&GlobalTransform, MainView>,
    suns: Query<&GlobalTransform, With<SunLight>>,
    mut bars: Query<(&mut Node, &mut BackgroundColor), With<FrameBar>>,
) {
    if let (Ok(mut text), Ok(view)) = (places.single_mut(), views.single()) {
        text.0 = place_line(view, suns.single().ok());
    }

    let fps = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FPS)
        .and_then(|diagnostic| diagnostic.smoothed())
        .unwrap_or_default() as f32;
    let frame_ms = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FRAME_TIME)
        .and_then(|diagnostic| diagnostic.smoothed())
        .unwrap_or_else(|| time.delta_secs_f64() * 1000.0) as f32;

    graph.history.push_back(frame_ms);
    while graph.history.len() > graph.bars.len() {
        graph.history.pop_front();
    }

    if let Ok(mut text) = texts.single_mut() {
        let fps_label = if fps > 0.0 {
            format!("{fps:5.1}")
        } else {
            "  -- ".to_string()
        };
        text.0 = format!("FPS {fps_label}    frame {frame_ms:5.2} ms");
    }

    for (index, &entity) in graph.bars.iter().enumerate() {
        if let Ok((mut node, mut color)) = bars.get_mut(entity) {
            let ms = graph.history.get(index).copied().unwrap_or(0.0);
            node.height = px((ms.clamp(0.0, GRAPH_MAX_MS) / GRAPH_MAX_MS * GRAPH_HEIGHT).max(1.0));
            *color = BackgroundColor(frame_color(ms));
        }
    }
}

/// "POS x,y,z  LOOK x,y,z" and "YAW  PITCH  SUN az el": the look-at point is
/// 5 m ahead. Yaw is the presets' (0 looks along -Z, 90 along +X); the sun's
/// angles are those of the menu's sliders.
fn place_line(view: &GlobalTransform, sun: Option<&GlobalTransform>) -> String {
    let position = view.translation();
    let forward = view.forward().as_vec3();
    let look = position + forward * 5.0;
    let yaw = forward.x.atan2(-forward.z).to_degrees().rem_euclid(360.0);
    let pitch = forward.y.clamp(-1.0, 1.0).asin().to_degrees();
    let sun = sun.map_or(String::new(), |sun| {
        let to_sun = sun.back().as_vec3();
        format!(
            "   SUN az {:.1} el {:.1}",
            to_sun.x.atan2(to_sun.z).to_degrees().rem_euclid(360.0),
            to_sun.y.clamp(-1.0, 1.0).asin().to_degrees()
        )
    });
    format!(
        "POS {:.2},{:.2},{:.2}   LOOK {:.2},{:.2},{:.2}\nYAW {yaw:.1}   PITCH {pitch:.1}{sun}",
        position.x, position.y, position.z, look.x, look.y, look.z
    )
}

fn frame_color(ms: f32) -> Color {
    if ms <= 16.7 {
        FRAME_GOOD
    } else if ms <= 33.3 {
        FRAME_WARN
    } else {
        FRAME_BAD
    }
}

/// `Alt+Enter`: windowed or fullscreen, at once, wherever the demo is: the
/// main menu, the loading screen, a scene, a menu over it.
fn toggle_fullscreen(
    keys: Res<ButtonInput<KeyCode>>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
    mut display: ResMut<DisplayState>,
    mut staged: ResMut<apply::Staged>,
) {
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let enter = keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter);
    if !(alt && enter) {
        return;
    }
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    let on = !is_fullscreen(&window);
    set_fullscreen(&mut window, &mut display, on);
    // The Window row's change, if one was waiting, is this one's to make.
    staged.unstage(apply::Field::Fullscreen);
    info!(
        "settings: window {}",
        if on { "fullscreen" } else { "windowed" }
    );
}

pub(crate) fn is_fullscreen(window: &Window) -> bool {
    matches!(
        window.mode,
        WindowMode::BorderlessFullscreen(_) | WindowMode::Fullscreen(..)
    )
}

/// Borderless fullscreen on the window's monitor, or back to the window's
/// size and place before it (`Alt+Enter`, the Display menu).
pub(crate) fn set_fullscreen(window: &mut Window, display: &mut DisplayState, on: bool) {
    if is_fullscreen(window) == on {
        return;
    }
    if on {
        display.windowed_size = Some(window.resolution.size());
        display.windowed_position = match window.position {
            WindowPosition::At(position) => Some(position),
            _ => None,
        };
        window.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);
    } else {
        window.mode = WindowMode::Windowed;
        if let Some(size) = display.windowed_size {
            window.resolution.set(size.x, size.y);
        }
        if let Some(position) = display.windowed_position {
            window.position = WindowPosition::At(position);
        }
    }
}

/// CORTAO's per-pixel rotation is static by default. Under TAA or an upscaler,
/// a new seed each rendered frame turns that noise into a converged, smooth
/// result.
///
/// The seed follows the frame counter, not the clock. A clock-based seed
/// (`elapsed * 60`) changed only every second frame at 120 FPS: the noise
/// pattern, which is fixed to screen pixels, held still for two frames while
/// the camera jitter moved the scene under it, and every AO-darkened surface
/// shook at half the frame rate under each temporal filter.
fn animate_cortao_seed(frames: Res<FrameCount>, mut cameras: Query<&mut Cortao>) {
    let seed = frames.0;
    for mut cortao in &mut cameras {
        cortao.random_seed = seed;
    }
}

/// `BISTRO_FRAMEGEN_DEBUG=only-generated|internals` and `BISTRO_FRAMEGEN_PROTECT_UI=0`: what frame
/// generation shows and whether it keeps the UI still, to check its artefacts on screen.
#[cfg(feature = "upscaling")]
fn frame_generation_debug(
    mut cameras: Query<&mut bevy_render_targets::bevy_upscalers::FrameGeneration>,
    mut wanted: Local<
        Option<(
            bevy_render_targets::bevy_upscalers::FrameGenerationDebug,
            bool,
        )>,
    >,
) {
    use bevy_render_targets::bevy_upscalers::FrameGenerationDebug;
    let (debug, protect_ui) = *wanted.get_or_insert_with(|| {
        let debug = match std::env::var("BISTRO_FRAMEGEN_DEBUG").as_deref() {
            Ok("only-generated") => FrameGenerationDebug::OnlyGenerated,
            Ok("internals") => FrameGenerationDebug::Internals,
            _ => FrameGenerationDebug::Off,
        };
        let protect_ui = std::env::var("BISTRO_FRAMEGEN_PROTECT_UI").as_deref() != Ok("0");
        (debug, protect_ui)
    });
    for mut generation in &mut cameras {
        if generation.debug != debug || generation.protect_ui != protect_ui {
            generation.debug = debug;
            generation.protect_ui = protect_ui;
        }
    }
}

#[cfg(not(feature = "upscaling"))]
fn frame_generation_debug() {}

#[cfg(feature = "upscaling")]
type UpscalingActive = Has<bevy_render_targets::bevy_upscalers::prelude::Upscaling>;
#[cfg(not(feature = "upscaling"))]
type UpscalingActive = ();

/// Keep TAA as the denoiser whenever no upscaler runs: with the upscaler Off,
/// and also when the selected upscaler is unavailable (it is not replaced by
/// another one; the camera renders natively). `sync_upscaler` removes TAA
/// while an upscaler is running. Not while the path-traced reference draws
/// (`solari_reference`): its picture has no jitter.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_taa(
    mut commands: Commands,
    cameras: Query<
        (Entity, Has<TemporalAntiAliasing>, UpscalingActive),
        (With<RenderFeatures>, Without<solari_reference::PathTraced>),
    >,
) {
    for (entity, has_taa, upscaling) in &cameras {
        #[cfg(feature = "upscaling")]
        let upscaling: bool = upscaling;
        #[cfg(not(feature = "upscaling"))]
        let upscaling = {
            let () = upscaling;
            false
        };
        if !upscaling && !has_taa {
            commands
                .entity(entity)
                .insert(TemporalAntiAliasing::default());
        }
    }
}

#[derive(Component)]
pub(crate) struct SceneLightsPending {
    frames: u8,
}

/// Wait until the instanced scene's transforms and mesh bounds have been
/// propagated, then add real practical lights at the lamp positions.
/// The dining room's scene file.
#[derive(Component)]
struct InteriorScene;

/// Puts the dining room at the street's scale.
///
/// The two scene files were made at one scale and in one place: the dining
/// room's file has the bistro's building in it a second time (its doors, door
/// and window frames, the panelling of both fronts and the walls above), and
/// at the street's scale 54 of those 55 pieces lie on the street file's to
/// the centimetre. The converted files do not load that way: the street's
/// root node has a scale of 0.016 and the room's 0.01461, with a small shift.
/// So the room was 9% too small, with gaps between its walls and the
/// building, and its copy of the building stood 0.2 to 0.7 m behind the real
/// one: two doors one behind the other and a second set of frames in every
/// window. `BISTRO_INTERIOR_FIT=0` loads the file as it is.
fn interior_fit() -> Transform {
    if env_parse::<u32>("BISTRO_INTERIOR_FIT") == Some(0) {
        return Transform::IDENTITY;
    }
    const STREET_SCALE: f32 = 0.016;
    const ROOM_SCALE: f32 = 0.01461;
    const ROOM_SHIFT: Vec3 = Vec3::new(0.065, -0.033, 0.021);
    let scale = STREET_SCALE / ROOM_SCALE;
    Transform::from_translation(-ROOM_SHIFT * scale).with_scale(Vec3::splat(scale))
}

/// Takes the dining room file's copy of the bistro's building out (see
/// `interior_fit`): the street file's building is the one that is drawn.
/// `BISTRO_INTERIOR_SHELL=1` keeps both.
///
/// The other observers of [`WorldInstanceReady`] may run before or after
/// this one (Bevy orders them by a hash of their entities) and queue commands
/// for the shell's entities: theirs are `try_` commands.
fn drop_interior_shell(
    scene_ready: On<WorldInstanceReady>,
    interiors: Query<(), With<InteriorScene>>,
    children: Query<&Children>,
    names: Query<&Name>,
    mut commands: Commands,
) {
    if !interiors.contains(scene_ready.entity)
        || env_parse::<u32>("BISTRO_INTERIOR_SHELL") == Some(1)
    {
        return;
    }
    for entity in children.iter_descendants(scene_ready.entity) {
        if names
            .get(entity)
            .is_ok_and(|name| name.as_str().contains(INTERIOR_SHELL))
        {
            commands.entity(entity).try_despawn();
        }
    }
}

/// What the nodes of the bistro's building are called in both scene files.
const INTERIOR_SHELL: &str = "Exterior_Paris_Building_01";

fn queue_scene_lights(
    scene_ready: On<WorldInstanceReady>,
    lamps: Query<(), With<scenes::SceneLamps>>,
    mut commands: Commands,
) {
    // Only a scene file that has lamps is searched for them.
    if !lamps.contains(scene_ready.entity) {
        return;
    }
    commands
        .entity(scene_ready.entity)
        .insert(SceneLightsPending { frames: 3 });
}

fn lamp_light_for_material(name: &str) -> Option<(f32, f32, Color, f32)> {
    // (intensity in lumens, range, color, dedupe distance in metres)
    if name.contains("shopsign_pharmacy_emissive") {
        // The LED cross is one light source, not hundreds of LEDs: one soft
        // green light per sign panel.
        Some((4_000.0, 7.0, Color::srgb(0.3, 1.0, 0.45), 1.5))
    } else if name.contains("emissive_streetlight") || name.contains("lanternemissive") {
        Some((25_000.0, 12.0, Color::srgb(1.0, 0.72, 0.38), 2.5))
    } else if name.contains("spotlight_glass_emissive") {
        Some((15_000.0, 10.0, Color::srgb(1.0, 0.82, 0.6), 2.0))
    } else if name.contains("ceiling_lamp") {
        Some((20_000.0, 8.0, Color::srgb(1.0, 0.78, 0.5), 1.2))
    } else if name.contains("wall_light_interior") {
        Some((10_000.0, 6.0, Color::srgb(1.0, 0.75, 0.48), 1.0))
    } else if name.contains("lightbulb") || name.contains("lantern") {
        Some((8_000.0, 5.0, Color::srgb(1.0, 0.7, 0.42), 1.0))
    } else if name.contains(CLASSROOM_PENDANT) {
        // The Classroom's six pendants (the file spells it "ceilling").
        Some((14_000.0, 9.0, Color::srgb(1.0, 0.86, 0.68), 1.0))
    } else if name.contains("blackboardlight") {
        // The strip over the blackboard: one light for its whole length.
        Some((3_000.0, 4.0, Color::srgb(1.0, 0.95, 0.85), 3.0))
    } else {
        None
    }
}

/// The material of the Classroom's pendant lamps' shades.
const CLASSROOM_PENDANT: &str = "ceillinglamp_light";

fn add_pending_scene_lights(
    mut commands: Commands,
    mut roots: Query<(Entity, &mut SceneLightsPending)>,
    children: Query<&Children>,
    lamps: Query<(&GlobalTransform, Option<&Aabb>, Option<&GltfMaterialName>)>,
    placed_lamps: Query<(Entity, &LampOf)>,
    detail: Option<Res<SceneDetail>>,
    knobs: Option<Res<PerfKnobs>>,
) {
    let detail = detail.map_or(SceneDetail::for_profile(ScaleProfile::Full), |detail| {
        *detail
    });
    let shown = if knobs.is_none_or(|knobs| knobs.practical_lights) {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    let skip_lights = std::env::var_os("BISTRO_NO_PRACTICAL_LIGHTS").is_some();
    let range_scale = detail.light_range_scale();
    for (root, mut pending) in &mut roots {
        if skip_lights {
            commands.entity(root).remove::<SceneLightsPending>();
            continue;
        }
        if pending.frames > 0 {
            pending.frames -= 1;
            continue;
        }

        // Instanced a second time: the lamps of the first are replaced.
        for (lamp, of) in &placed_lamps {
            if of.0 == root {
                commands.entity(lamp).despawn();
            }
        }
        let mut placed: Vec<(Vec3, f32)> = Vec::new();
        let mut added = 0;

        for entity in children.iter_descendants(root) {
            let Ok((transform, aabb, material_name)) = lamps.get(entity) else {
                continue;
            };
            let Some(material_name) = material_name else {
                continue;
            };
            let label = material_name.0.to_ascii_lowercase();
            let Some((intensity, range, color, spacing)) = lamp_light_for_material(&label) else {
                continue;
            };
            let Some(aabb) = aabb else {
                continue;
            };

            let position = transform.transform_point(Vec3::from(aabb.center));
            // Fixtures are made of several emissive pieces (glass, bulb,
            // lantern): collapse them into one point light per physical lamp.
            if placed.iter().any(|(other, other_spacing)| {
                position.distance(*other) < spacing.min(*other_spacing)
            }) {
                continue;
            }
            placed.push((position, spacing));

            commands.spawn((
                PracticalLight {
                    base_range: range,
                    base_intensity: intensity,
                    // Six lamps over thirty desks: at night the room is
                    // their light and the desks' shadows.
                    casts_shadows: label.contains(CLASSROOM_PENDANT),
                    order: lamp_order(position),
                },
                PointLight {
                    color,
                    intensity,
                    range: range * range_scale,
                    contact_shadows_enabled: detail.lamp_contact_shadows(),
                    shadow_maps_enabled: detail.lamp_shadows && label.contains(CLASSROOM_PENDANT),
                    ..default()
                },
                Transform::from_translation(position),
                shown,
                LampOf(root),
            ));
            added += 1;
        }

        if added > 0 {
            info!("added {added} practical scene light(s)");
        }
        commands.entity(root).remove::<SceneLightsPending>();
    }
}

fn scale_fake_gi(
    scene_ready: On<WorldInstanceReady>,
    roots: Query<(), With<FakeGiRoot>>,
    children: Query<&Children>,
    mut lights: Query<&mut SpotLight>,
) {
    if roots.get(scene_ready.entity).is_err() {
        return;
    }
    for entity in children.iter_descendants(scene_ready.entity) {
        if let Ok(mut light) = lights.get_mut(entity) {
            light.intensity *= 0.15;
        }
    }
}

/// What a lamp material's emission is multiplied by under Solari, where it is
/// radiance (cd/m2) and the camera's exposure applies to it: a lamp's glass
/// then has some tens of thousands of nits, which lights the street about as
/// the point lights do; a shop sign has a few hundred.
fn lamp_radiance(name: &str) -> f32 {
    if name.contains("shopsign") {
        150.0
    } else {
        2_000.0
    }
}

fn lamp_emissive(name: &str) -> Option<(f32, f32, f32)> {
    if name.contains("streetlight_glass")
        || name.contains("streetlight_support_bulb")
        || name.contains("emissive_streetlight")
    {
        Some((14.0, 6.5, 2.2))
    } else if name.contains("spotlight_glass") || name.contains("spotlight_emissive") {
        Some((12.0, 6.0, 2.6))
    } else if name.contains("lanternemissive") {
        Some((8.0, 4.5, 1.8))
    } else if name.contains("lightbulb") || name.contains("light_bulb") {
        Some((18.0, 9.0, 3.5))
    } else if name.contains("ceiling_lamp")
        || name.contains("wall_light")
        || name.contains("wall_lamp")
    {
        Some((8.0, 4.5, 2.0))
    } else if name.contains("stringlight") && name.contains("emissive") {
        // The bulbs only: `Stringlights` is the wire. Neutral, the emissive
        // map has each bulb's colour.
        Some((4.0, 4.0, 4.0))
    } else if name.contains("shopsign_pharmacy") && name.contains("emissive") {
        // Neutral gain: the emissive map carries the green. A warm (4, 3, 2)
        // gain turned the cross yellow and, with no mips on the LED-dot map,
        // made each LED an HDR spark (see crates/bistro_texprep).
        Some((2.5, 2.5, 2.5))
    } else if name.contains("shopsign") && name.contains("emissive") {
        Some((4.0, 3.0, 2.0))
    } else if name.contains(CLASSROOM_PENDANT) {
        Some((10.0, 8.6, 6.6))
    } else if name.contains("blackboardlight") {
        Some((6.0, 5.8, 5.2))
    } else {
        None
    }
}

/// The alpha-blended materials that are a drink or the ice in one.
fn drink(name: &str) -> bool {
    name.contains("wine") || name == "beer" || name == "ice"
}

/// The roughness and metalness of a material, by its name: `(perceptual
/// roughness, metallic)`.
///
/// The asset's packed Specular maps (R occlusion, G roughness, B metalness)
/// are 16x16 constants for all but three materials: occlusion 0, roughness
/// 188/255 (0.74), metalness 0 or 1. The values each material had in the
/// engine the scene was made in are lost, and stone, wood, paint, cloth, wet
/// cobbles and chrome all shared one roughness. These are typical measured
/// ranges for each kind of surface. The Vespa, the bistro's main door and the
/// traffic sign have real maps and keep them. `BISTRO_FINISHES=0` uses the
/// asset's values.
///
/// A bare metal reflects at least about half the light that meets it head on,
/// and its base colour is that reflectance. Several materials marked metal
/// have a base colour far darker than any metal (`Banner_Metal` sRGB 14,
/// `Streetlight_Metal` 82, `MASTER_Black_Metal` 123): they are painted or
/// blackened iron, and as metals they showed as dark mirrors of the street.
fn finish(name: &str) -> Option<(f32, f32)> {
    let any = |words: &[&str]| words.iter().any(|word| name.contains(word));
    // Real maps.
    if any(&["vespa", "bistro_main_door", "trafficsign"]) {
        return None;
    }
    // Glass and lamps are handled on their own.
    if any(&["glass", "emissive", "light_bulb", "lightbulb", "bulb"]) {
        return None;
    }
    Some(if any(&["chrome1"]) {
        (0.15, 1.0)
    } else if any(&["cutlery_chrome", "beertap"]) {
        (0.22, 1.0)
    } else if any(&["metal_bronze_01", "plants_metal_base"]) {
        (0.35, 1.0)
    } else if any(&["brushed_metal", "painting_metal"]) {
        (0.4, 1.0)
    } else if any(&["master_bronze"]) {
        // Weathered statue bronze.
        (0.55, 1.0)
    } else if any(&[
        "antenna_metal",
        "metal_worn",
        "master_metal",
        "ceiling_lamp",
    ]) && !any(&["metal_pipe"])
    {
        (0.6, 1.0)
    } else if any(&[
        "black_metal",
        "grain_metal",
        "metal_pipe",
        "banner_metal",
        "forge_metal",
        "streetlight_metal",
        "streetlight_chains",
        "toffeejar_metal",
        "grid1",
        "bollards",
        "radiator",
        "chimneys_metal",
        "roofing_metal",
    ]) {
        // Painted or blackened iron and zinc.
        (0.5, 0.0)
    } else if any(&["plates_ceramic"]) {
        // Glazed china.
        (0.15, 0.0)
    } else if any(&["floor_tile"]) {
        // Cement tiles: satin, not glazed. Glossier, the sheen at a low
        // angle hid their pattern.
        (0.55, 0.0)
    } else if any(&["wood_polished", "interior_01_wood", "table_03", "bartrim"]) && !any(&["stuco"])
    {
        // Worn varnish.
        (0.45, 0.0)
    } else if any(&[
        "wood_painted",
        "master_doors",
        "green_wood",
        "rollup_door",
        "paris_chair",
        "table_terrace",
        "bistro_sign",
        "shopsign",
        "menusign",
        "streetsign",
        "electricbox",
        "trashcan",
        "sidewalkbarrier",
        "awning_beams",
        "awnings_beams",
    ]) {
        // Gloss paint and enamel.
        (0.45, 0.0)
    } else if any(&[
        "plastic",
        "caps",
        "napkinholder",
        "ashtray",
        "cashregister",
        "barstool",
    ]) {
        (0.4, 0.0)
    } else if any(&["_wet"]) {
        // Cobbles and ground that the scene calls wet.
        (0.4, 0.0)
    } else if any(&["leaves", "hedges", "ivy_leaf", "flowers", "plants_plants"])
        && !any(&["pavement", "cobble"])
    {
        // Waxy leaves.
        (0.55, 0.0)
    } else if any(&[
        "fabric", "cloth", "curtain", "doormat", "rubber", "wicker", "trunk", "branches",
    ]) {
        (0.9, 0.0)
    } else if any(&[
        "concrete",
        "plaster",
        "brick",
        "pavement",
        "cobble",
        "curbstone",
        "roofing",
        "stuco",
        "trim",
        "cornice",
        "balcony",
        "plantpots",
    ]) {
        // Stone, render and terracotta.
        (0.85, 0.0)
    } else {
        return None;
    })
}

/// Lamp glass that the asset gives a black base colour: it is meant to be
/// seen by its emission only (the asset's readme: emissive surfaces for ray
/// tracing, analytic lights for rasterising), so a lamp that is off comes out
/// black. These get the look of opal glass instead, which is what an unlit
/// lamp shows by day.
fn lamp_glass(name: &str) -> bool {
    name.contains("emissive_streetlight")
        || name.contains("spotlight_glass")
        || name.contains("spotlight_emissive")
        || name.contains("lanternemissive")
        || name.contains("streetlight_support_bulb")
        || name.contains("light_bulb")
        || name.contains("lightbulb")
}

/// Normalize the raw Bistro materials after instancing: the normal maps have
/// their green channel the other way up, the packed Specular map needs a sane
/// metallic path, and the source file contains authoring cameras that must
/// not survive.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn fix_scene_materials(
    scene_ready: On<WorldInstanceReady>,
    children: Query<&Children>,
    materials: Query<(&MeshMaterial3d<StandardMaterial>, Option<&GltfMaterialName>)>,
    mut assets: ResMut<Assets<StandardMaterial>>,
    cameras: Query<Entity, With<Camera>>,
    cli: Res<Cli>,
    mut lamp_materials: ResMut<LampMaterials>,
    mut translucent: ResMut<TranslucentMaterials>,
    bistro: Query<(), With<scenes::BistroRoot>>,
    suns: Query<(), With<DirectionalLight>>,
    light_ranges: Query<&scenes::SceneLightRange>,
    mut point_lights: Query<&mut PointLight>,
    mut commands: Commands,
) {
    if !bistro.contains(scene_ready.entity) {
        // The file's point lights reach as far as its pack says.
        if let Ok(range) = light_ranges.get(scene_ready.entity) {
            for entity in children.iter_descendants(scene_ready.entity) {
                if let Ok(mut light) = point_lights.get_mut(entity) {
                    light.range = range.0;
                }
            }
        }
        fix_other_scene_materials(
            scene_ready.entity,
            &children,
            &materials,
            &mut assets,
            &cameras,
            &suns,
            &mut lamp_materials,
            &mut commands,
        );
        return;
    }
    for entity in children.iter_descendants(scene_ready.entity) {
        if let Ok((handle, name)) = materials.get(entity)
            && let Some(mut material) = assets.get_mut(handle)
        {
            // The Bistro normal maps are DirectX-style (green points down the
            // image); glTF and Bevy expect it to point up. `bistro_texprep`
            // has rebuilt their blue channel, which the source leaves at 0.
            // `--no-normals` / BISTRO_NORMALS=0 turns them off.
            if cli.normals() {
                material.flip_normal_map_y = true;
            } else {
                material.normal_map_texture = None;
            }
            // Metalness comes from the scene's metallic/roughness maps: the
            // scooter's chrome and the door handles are metal, stone and wood
            // are not. `BISTRO_METALNESS_MAPS=0` is the earlier handling:
            // dielectric unless the material name says metal.
            if env_parse::<u32>("BISTRO_METALNESS_MAPS") == Some(0)
                && name.is_none_or(|name| !name.0.to_ascii_lowercase().contains("metal"))
            {
                material.metallic = 0.0;
            }
            // With the sun corrected, the packed metallic/roughness path is
            // usable and keeps stone, wood, and the scooter's paint detail.
            // `--flat-materials` / BISTRO_FLAT_MATERIALS=1 falls back to a
            // uniform dielectric roughness for debugging.
            if cli.flat_materials() {
                material.metallic = 0.0;
                material.perceptual_roughness = 0.6;
                material.metallic_roughness_texture = None;
            } else if env_parse::<u32>("BISTRO_FINISHES") != Some(0)
                && let Some((roughness, metallic)) =
                    name.and_then(|name| finish(&name.0.to_ascii_lowercase()))
            {
                // The map is a constant (see `finish`).
                material.perceptual_roughness = roughness;
                material.metallic = metallic;
                material.metallic_roughness_texture = None;
            }

            if std::env::var_os("BISTRO_NO_TRANSMISSION").is_some() {
                material.specular_transmission = 0.0;
                material.diffuse_transmission = 0.0;
            }
            // Glass. The scene marks it as transmissive and gives it a
            // near-black base colour, and Bevy tints what is seen through a
            // transmissive surface with its base colour: every window was a
            // black pane and the interior behind it could not be seen. Window
            // glass lets about nine tenths of the light through, and it casts
            // no shadow. (Wine bottles keep their dark glass.)
            if material.specular_transmission > 0.0 && env_parse::<u32>("BISTRO_GLASS") != Some(0) {
                if name.is_none_or(|name| !name.0.to_ascii_lowercase().contains("wine")) {
                    material.base_color = Color::srgb(CLEAR_GLASS, CLEAR_GLASS, CLEAR_GLASS);
                    material.base_color_texture = None;
                }
                // What a pane reflects is the sky's environment map, which
                // knows nothing of the houses across the street: at an angle
                // a window was a mirror of the horizon and hid the room
                // behind it. Glass is no metal, and it reflects little.
                material.metallic = 0.0;
                material.reflectance =
                    env_parse("BISTRO_GLASS_REFLECTANCE").unwrap_or(if street_probe::enabled() {
                        GLASS_REFLECTANCE
                    } else {
                        GLASS_REFLECTANCE_SKY_ONLY
                    });
                // `try_`: `drop_interior_shell` may have despawned it (see
                // `scene_observer_tests`).
                commands
                    .entity(entity)
                    .try_insert(bevy::light::NotShadowCaster);
            }

            // Drinks. The scene's wine, beer and ice are alpha-blended, and
            // they are inside glasses: Bevy draws blended surfaces after
            // glass, and glass has written its depth by then, so every glass
            // on the tables was empty. Dark drinks are opaque here (the glass
            // around them shows them, as it shows anything opaque behind it).
            // Water is next to invisible in the scene (alpha 0.09) and stays.
            if material.alpha_mode == AlphaMode::Blend
                && name.is_some_and(|name| drink(&name.0.to_ascii_lowercase()))
                && env_parse::<u32>("BISTRO_DRINKS") != Some(0)
            {
                material.alpha_mode = AlphaMode::Opaque;
                material.base_color.set_alpha(1.0);
                material.perceptual_roughness = 0.08;
            }

            if let Some(name) = name {
                let name = name.0.to_ascii_lowercase();
                if let Some((r, g, b)) = lamp_emissive(&name) {
                    // The qian-o conversion drops most practical lamp emission.
                    // Push the lamp materials into HDR so they glow and bloom.
                    material.emissive = LinearRgba::rgb(r, g, b);
                    if lamp_glass(&name) && env_parse::<u32>("BISTRO_LAMP_GLASS") != Some(0) {
                        material.base_color = Color::srgb(0.86, 0.84, 0.78);
                        // A texture with a cut-out keeps its shape.
                        if material.alpha_mode == AlphaMode::Opaque {
                            material.base_color_texture = None;
                        }
                        material.metallic = 0.0;
                        material.metallic_roughness_texture = None;
                        material.perceptual_roughness = 0.35;
                        material.specular_transmission = 0.0;
                    }
                    if lamp_materials.seen.insert(handle.id()) {
                        lamp_materials.materials.push((
                            handle.0.clone(),
                            material.emissive,
                            lamp_radiance(&name),
                        ));
                    }
                }
            }

            match material.alpha_mode {
                AlphaMode::Mask(_) => {
                    // `stage_translucency` gives leaves and curtains theirs.
                    material.diffuse_transmission = 0.0;
                    if name.is_some_and(|name| lets_light_through(&name.0.to_ascii_lowercase()))
                        && !translucent.0.contains(&handle.0)
                    {
                        translucent.0.push(handle.0.clone());
                    }
                    material.double_sided = true;
                    material.cull_mode = None;
                    material.thickness = 0.2;
                    commands
                        .entity(entity)
                        .try_insert(TransmittedShadowReceiver);
                }
                AlphaMode::Opaque => {
                    material.double_sided = false;
                    material.cull_mode = Some(Face::Back);
                }
                _ => {}
            }
        }

        // The source file contains a few authoring cameras. Keep its lights:
        // the interior relies on them.
        if cameras.get(entity).is_ok() {
            commands.entity(entity).try_despawn();
        }
    }
}

/// What every scene file but the Bistro's gets once it is instanced. Their
/// materials are used as their files give them (the Bistro's normal-map flip,
/// finishes and glass are that asset's own repairs); only what Bevy needs is
/// set: a cut-out card (leaves, petals, cloth) is seen and lit from both
/// sides, and the file's own cameras and directional lights do not survive.
fn fix_other_scene_materials(
    root: Entity,
    children: &Query<&Children>,
    materials: &Query<(&MeshMaterial3d<StandardMaterial>, Option<&GltfMaterialName>)>,
    assets: &mut Assets<StandardMaterial>,
    cameras: &Query<Entity, With<Camera>>,
    suns: &Query<(), With<DirectionalLight>>,
    lamp_materials: &mut LampMaterials,
    commands: &mut Commands,
) {
    for entity in children.iter_descendants(root) {
        if let Ok((handle, name)) = materials.get(entity) {
            if let Some(material) = assets.get(handle)
                && matches!(material.alpha_mode, AlphaMode::Mask(_))
                && (!material.double_sided || material.cull_mode.is_some())
                && let Some(mut material) = assets.get_mut(handle)
            {
                material.double_sided = true;
                material.cull_mode = None;
            }
            // A lamp's shade glows with the lamps (`stage_lamps`): off by
            // day, on as the sun goes.
            if let Some(name) = name.map(|name| name.0.to_ascii_lowercase())
                && let Some((r, g, b)) = lamp_emissive(&name)
                && lamp_materials.seen.insert(handle.id())
                && let Some(mut material) = assets.get_mut(handle)
            {
                material.emissive = LinearRgba::rgb(r, g, b);
                lamp_materials.materials.push((
                    handle.0.clone(),
                    material.emissive,
                    lamp_radiance(&name),
                ));
            }
        }
        // The view and the sun are the shared pipeline's: the file's own
        // camera and directional light would be a second of each.
        if cameras.get(entity).is_ok() || suns.contains(entity) {
            commands.entity(entity).try_despawn();
        }
    }
}

/// The observers of a scene that is ready do not depend on each other's
/// order. Bevy runs the observers of one event in the order of a hash of
/// their entities, and any resource or entity added at start-up can change
/// it: when `drop_interior_shell` ran before `fix_scene_materials`, the
/// second inserted components into the shell it had despawned, and the
/// demo panicked as the dining room appeared (2026-12-09, a capture plan
/// with `deterministic = true`, whose resource moved the observers).
#[cfg(test)]
mod scene_observer_tests {
    use super::*;
    use bevy::asset::uuid::Uuid;
    use bevy::reflect::{FromReflect, tuple_struct::DynamicTupleStruct};
    use bevy::world_serialization::InstanceId;

    fn instance_id() -> InstanceId {
        let mut id = DynamicTupleStruct::default();
        id.insert(Uuid::nil());
        InstanceId::from_reflect(&id).expect("InstanceId is a Uuid")
    }

    /// The dining room's shell, with glass and a cut-out leaf in it, and
    /// glass outside it; the observers registered after `padding` entities
    /// and in either order, so that every order they can run in is seen.
    fn interior_ready(padding: usize, shell_first: bool) -> (World, Entity, Entity) {
        let mut world = World::new();
        world.insert_resource(Cli::default());
        world.init_resource::<LampMaterials>();
        world.init_resource::<TranslucentMaterials>();
        let mut materials = Assets::<StandardMaterial>::default();
        let glass = materials.add(StandardMaterial {
            specular_transmission: 0.9,
            ..default()
        });
        let leaf = materials.add(StandardMaterial {
            alpha_mode: AlphaMode::Mask(0.5),
            ..default()
        });
        world.insert_resource(materials);
        for _ in 0..padding {
            world.spawn_empty();
        }
        if shell_first {
            world.add_observer(drop_interior_shell);
            world.add_observer(fix_scene_materials);
        } else {
            world.add_observer(fix_scene_materials);
            world.add_observer(drop_interior_shell);
        }
        let root = world.spawn((InteriorScene, scenes::BistroRoot)).id();
        let shell = world.spawn((Name::new(INTERIOR_SHELL), ChildOf(root))).id();
        world.spawn((MeshMaterial3d(glass.clone()), ChildOf(shell)));
        world.spawn((MeshMaterial3d(leaf), ChildOf(shell)));
        let pane = world.spawn((MeshMaterial3d(glass), ChildOf(root))).id();
        world.trigger(WorldInstanceReady {
            entity: root,
            instance_id: instance_id(),
        });
        world.flush();
        (world, shell, pane)
    }

    #[test]
    fn the_shell_goes_and_the_rest_is_fixed_in_any_observer_order() {
        for padding in 0..16 {
            for shell_first in [true, false] {
                let (world, shell, pane) = interior_ready(padding, shell_first);
                assert!(world.get_entity(shell).is_err(), "the shell stays");
                assert!(
                    world.get::<bevy::light::NotShadowCaster>(pane).is_some(),
                    "the pane casts a shadow"
                );
            }
        }
    }
}

#[cfg(test)]
mod finish_tests {
    use super::finish;

    fn of(name: &str) -> Option<(f32, f32)> {
        finish(&name.to_ascii_lowercase())
    }

    #[test]
    fn dark_metals_are_paint_and_bright_ones_metal() {
        for painted in [
            "MASTER_Black_Metal",
            "Banner_Metal",
            "Streetlight_Metal",
            "Bollards",
        ] {
            assert_eq!(of(painted).map(|f| f.1), Some(0.0), "{painted}");
        }
        for metal in [
            "Metal_Chrome1",
            "Cutlery_chrome",
            "Metal_Bronze_01",
            "MASTER_Metal",
        ] {
            assert_eq!(of(metal).map(|f| f.1), Some(1.0), "{metal}");
        }
        // The pipe is not `MASTER_Metal`.
        assert_eq!(of("MASTER_Metal_Pipe").map(|f| f.1), Some(0.0));
    }

    #[test]
    fn names_that_share_words_get_their_own_finish() {
        // Cobbles with leaves on them are stone, wet ones are smoother.
        assert_eq!(of("Pavement_Cobble_Leaves_BLENDSHADER"), Some((0.85, 0.0)));
        assert_eq!(
            of("Pavement_Cobblestone_Wet_Leaves_BLENDSHADER"),
            Some((0.4, 0.0))
        );
        assert_eq!(of("Foliage_Leaves.DoubleSided"), Some((0.55, 0.0)));
        // Stucco is not varnished wood.
        assert_eq!(of("MASTER_Interior_01_Wooden_stuco"), Some((0.85, 0.0)));
        assert_eq!(of("MASTER_Interior_01_Wood"), Some((0.45, 0.0)));
    }

    #[test]
    fn real_maps_glass_and_lamps_are_left_alone() {
        for name in [
            "Vespa",
            "MASTER_Bistro_Main_Door",
            "Paris_TrafficSign_A",
            "MASTER_Glass_Exterior",
            "Paris_StringLights_01_Red_Color_Emissive",
            "Streetlight_Support_Bulb",
        ] {
            assert_eq!(of(name), None, "{name}");
        }
    }
}

#[cfg(test)]
mod fullscreen_tests {
    use super::*;

    #[test]
    fn alt_enter_switches_the_window_at_once_with_no_scene_up() {
        // The main menu: a window, and no scene camera.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<DisplayState>()
            .init_resource::<apply::Staged>()
            .add_systems(Update, toggle_fullscreen);
        let window = app
            .world_mut()
            .spawn((Window::default(), bevy::window::PrimaryWindow))
            .id();
        let press = |app: &mut App| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::AltLeft);
            keys.press(KeyCode::Enter);
            app.update();
            app.world()
                .get::<Window>(window)
                .is_some_and(is_fullscreen)
        };
        assert!(press(&mut app), "the first Alt+Enter goes fullscreen");
        assert!(!press(&mut app), "the second comes back to the window");
        // Enter alone does nothing to the window.
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::Enter);
        app.update();
        assert!(!app.world().get::<Window>(window).is_some_and(is_fullscreen));
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn the_readout_gives_back_what_placed_the_camera_and_the_sun() {
        // The Le Paris Club preset: (-4.6711, 3.0, 5.9564), yaw -0.22.
        let view = GlobalTransform::from(street_tilt_camera(-4.6711, 5.9564, -0.22));
        let sun = GlobalTransform::from(settings::sun_transform(214.0, 35.0));
        let line = place_line(&view, Some(&sun));
        assert!(line.starts_with("POS -4.67,3.00,5.96"), "{line}");
        assert!(line.contains("YAW 359.8"), "{line}");
        assert!(line.contains("SUN az 214.0 el 35.0"), "{line}");
        // The look-at point reproduces the view through BISTRO_CAMERA_LOOK_AT.
        let look = line
            .split("LOOK ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap();
        let look: Vec<f32> = look.split(',').map(|v| v.parse().unwrap()).collect();
        let again = Transform::from_translation(view.translation())
            .looking_at(Vec3::new(look[0], look[1], look[2]), Vec3::Y);
        assert!(again.forward().dot(view.forward().as_vec3()) > 0.9999);
    }
}

#[cfg(test)]
mod sky_tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        let azimuth = (a.0 - b.0).rem_euclid(360.0);
        azimuth.min(360.0 - azimuth) < 1e-2 && (a.1 - b.1).abs() < 1e-2
    }

    #[test]
    fn the_clock_starts_where_the_sun_is() {
        for sun in [
            (-43.6, 55.0),
            (120.0, 5.0),
            (10.0, -30.0),
            (0.0, 89.0),
            (-170.0, 0.0),
        ] {
            let mut sky = DayNight::default();
            sky.adopt(sun.0, sun.1);
            assert!(close(sky.sun_at(sky.time_hours), sun), "{sun:?}");
        }
    }

    #[test]
    fn twelve_hours_on_the_sun_is_opposite() {
        let mut sky = DayNight::default();
        sky.adopt(-43.6, 55.0);
        let (azimuth, elevation) = sky.sun_at(sky.time_hours + 12.0);
        assert!(close((azimuth, elevation), (-43.6 + 180.0, -55.0)));
    }

    #[test]
    fn a_swap_is_twelve_hours_and_ends() {
        let (mut hours, mut swap, mut frames) = (0.0, Some(0.0), 0);
        while let Some(elapsed) = swap {
            let (step, next) = DayNight::swap_step(elapsed, 1.0 / 60.0);
            assert!(step >= 0.0);
            hours += step;
            swap = next;
            frames += 1;
        }
        assert!((hours - 12.0).abs() < 1e-3, "{hours}");
        assert!((frames as f32 / 60.0 - SWAP_SECONDS).abs() < 0.1);
    }

    /// The sky's system alone, on a clock that moves 0.1 s an update.
    fn sky_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(100),
            ))
            .insert_resource(Cli::default())
            .insert_resource(LightingState::default())
            .insert_resource(DayNight {
                enabled: false,
                ..default()
            })
            .init_resource::<LampLevel>()
            .init_resource::<ExposureHold>()
            .add_systems(Update, day_night_cycle);
        let world = app.world_mut();
        world.spawn((SunLight, DirectionalLight::default(), SunDisk::EARTH));
        world.spawn((MoonLight, DirectionalLight::default(), SunDisk::EARTH));
        world.spawn((Camera3d::default(), Exposure { ev100: 12.0 }));
        app.update();
        app
    }

    fn ask(app: &mut App, request: SkyRequest, updates: usize) {
        app.world_mut().resource_mut::<DayNight>().request = Some(request);
        for _ in 0..updates {
            app.update();
        }
    }

    fn sun(app: &mut App) -> (f32, f32) {
        let lighting = app.world().resource::<LightingState>();
        (lighting.azimuth_deg, lighting.elevation_deg)
    }

    fn exposure(app: &mut App) -> f32 {
        let world = app.world_mut();
        world.query::<&Exposure>().single(world).unwrap().ev100
    }

    fn sun_lux(app: &mut App) -> f32 {
        let world = app.world_mut();
        let mut suns = world.query_filtered::<&DirectionalLight, With<SunLight>>();
        suns.single(world).unwrap().illuminance
    }

    #[test]
    fn a_swap_goes_to_night_and_back() {
        let mut app = sky_app();
        let day = sun(&mut app);
        assert!(day.1 > 0.0);

        // To night: the sun ends up opposite, the clock does not run on.
        ask(&mut app, SkyRequest::Swap, 60);
        let sky = *app.world().resource::<DayNight>();
        assert!(sky.enabled && !sky.running && sky.swap.is_none());
        assert!(close(sun(&mut app), (day.0 + 180.0, -day.1)));
        assert_eq!(exposure(&mut app), NIGHT_EV);
        assert_eq!(sun_lux(&mut app), 0.0);
        assert_eq!(*app.world().resource::<LampLevel>(), LampLevel::default());
        let held = app.world().resource::<DayNight>().time_hours;
        ask(&mut app, SkyRequest::Swap, 0);
        assert_eq!(app.world().resource::<DayNight>().time_hours, held);

        // And back: the same sun, and the exposure the day had.
        ask(&mut app, SkyRequest::Swap, 60);
        assert!(close(sun(&mut app), day));
        assert!((exposure(&mut app) - 12.0).abs() < 1e-3);
        assert_eq!(sun_lux(&mut app), Cli::default().sun());
    }

    #[test]
    fn the_day_cycle_starts_from_the_sun_and_stops() {
        let mut app = sky_app();
        let day = sun(&mut app);
        ask(&mut app, SkyRequest::ToggleCycle, 1);
        let sky = *app.world().resource::<DayNight>();
        assert!(sky.enabled && sky.running);
        // One update on: 0.1 s at 0.1 hours a second.
        let (azimuth, elevation) = sun(&mut app);
        assert!((azimuth - day.0).abs() < 1.0 && (elevation - day.1).abs() < 1.0);
        ask(&mut app, SkyRequest::ToggleCycle, 1);
        assert!(!app.world().resource::<DayNight>().enabled);
    }

    #[test]
    fn exposure_and_sun_follow_the_height() {
        // Full daylight well above the horizon, night well below it.
        assert_eq!(daylight(0.5), 1.0);
        assert_eq!(daylight(-0.3), 0.0);
        // The sun still lights the sky from just under the horizon.
        assert_eq!(sun_strength(-0.1), 1.0);
        assert_eq!(sun_strength(-0.4), 0.0);
    }
}

/// -> why the backends `WGPU_BACKEND` asks for cannot run, if this build has
/// none of them. Without this Bevy finds no adapter and panics with "Unable
/// to find a GPU", which reads like a driver problem (CHALLENGES.md, B49).
fn backend_refusal(wanted: Option<wgpu::Backends>, built: wgpu::Backends) -> Option<String> {
    let wanted = wanted?;
    if wanted.is_empty() || wanted.intersects(built) {
        return None;
    }
    let mut refusal = format!(
        "WGPU_BACKEND asks for {wanted:?}, which this build does not include (it has {built:?})."
    );
    if wanted.contains(wgpu::Backends::GL) {
        refusal.push_str(" OpenGL is not a supported backend: see CHALLENGES.md, B49.");
    }
    Some(refusal)
}

#[cfg(test)]
mod backend_tests {
    use super::backend_refusal;
    use wgpu::Backends;

    #[test]
    fn a_backend_the_build_lacks_is_refused_with_a_reason() {
        let built = Backends::VULKAN | Backends::DX12;
        let refusal = backend_refusal(Some(Backends::GL), built).expect("refused");
        assert!(
            refusal.contains("GL") && refusal.contains("B49"),
            "{refusal}"
        );
        assert!(!refusal.contains("  "), "no runs of spaces: {refusal}");
        // another missing backend is refused without the OpenGL note
        let metal = backend_refusal(Some(Backends::METAL), built).expect("refused");
        assert!(
            metal.contains("METAL") && !metal.contains("OpenGL"),
            "{metal}"
        );
        assert_eq!(backend_refusal(Some(Backends::VULKAN), built), None);
        assert_eq!(
            backend_refusal(Some(Backends::GL | Backends::VULKAN), built),
            None
        );
        assert_eq!(backend_refusal(None, built), None);
    }
}
