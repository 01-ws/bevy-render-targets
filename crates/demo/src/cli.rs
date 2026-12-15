//! Startup options for the demo.
//!
//! Only settings that cannot be changed live are CLI arguments. The menu bar
//! changes AO, upscaling, lighting, camera and path settings. The `BRT_*`
//! environment variables remain available for automated startup overrides.
//!
//! ```text
//! cargo run -p demo --release -- --backend dx12 --width 1280 --height 720
//! ```

use std::path::Path;

use bevy::prelude::Resource;
use bevy_render_targets::{
    AoTechnique, LightingTechnique, RenderTargetPolicy, UpscalerQuality, UpscalerTechnique,
};

use crate::scenes::SceneId;

#[derive(Resource, Clone, Debug, Default)]
pub struct Cli {
    width: Option<u32>,
    height: Option<u32>,
    backend: Option<String>,
    benchmark: bool,
    lock: Option<String>,
    /// A pack's id; the packs are found after the arguments are read.
    scene: Option<String>,
    /// A pack to download and prepare, without opening the demo.
    install: Option<String>,
    /// Install a pack's low-end variant.
    low_end: bool,
    /// List the debug packs in the main menu.
    debug: bool,
}

impl Cli {
    pub fn parse() -> Self {
        let mut cli = Self::default();
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "-h" | "--help" => {
                    Self::print_help();
                    std::process::exit(0);
                }
                "--width" => cli.width = Some(number(&mut args, &arg)),
                "--height" => cli.height = Some(number(&mut args, &arg)),
                "--backend" => cli.backend = Some(text(&mut args, &arg)),
                "--benchmark" => cli.benchmark = true,
                "--scene" => cli.scene = Some(text(&mut args, &arg)),
                "--install" => cli.install = Some(text(&mut args, &arg)),
                "--low-end" => cli.low_end = true,
                "--debug" => cli.debug = true,
                "--lock" => {
                    let names = text(&mut args, &arg);
                    if let Err(error) = RenderTargetPolicy::from_names(&names) {
                        eprintln!("error: --lock: {error}\n");
                        std::process::exit(2);
                    }
                    cli.lock = Some(names);
                }
                unknown => {
                    eprintln!("error: unknown argument `{unknown}`\n");
                    Self::print_help();
                    std::process::exit(2);
                }
            }
        }

        cli
    }

    /// `--lock dlss,solari`: render targets this run does not offer, as a
    /// game would lock what it does not ship. `BEVY_RENDER_TARGETS_LOCK` adds
    /// to it (the render-targets crate reads that itself).
    pub fn policy(&self) -> RenderTargetPolicy {
        self.lock
            .as_deref()
            .and_then(|names| RenderTargetPolicy::from_names(names).ok())
            .unwrap_or_default()
    }

    /// Run the player's benchmark once the scene is loaded.
    pub fn benchmark(&self) -> bool {
        self.benchmark
    }

    /// `--low-end`: a pack that is downloaded is installed as its low-end
    /// variant, its textures reduced, where it offers one.
    pub fn low_end(&self) -> bool {
        self.low_end
    }

    /// `--debug` or `BRT_DEBUG=1`: the main menu lists the debug packs
    /// ([`crate::scenes::DEBUG_PACKS`]): our internal test packs.
    pub fn debug(&self) -> bool {
        self.debug
            || std::env::var("BRT_DEBUG").is_ok_and(|value| !matches!(value.trim(), "" | "0" | "false" | "off"))
    }

    /// Whether a scene to open on was named (`--scene` or `BRT_SCENE`).
    pub fn scene_given(&self) -> bool {
        self.scene.is_some() || std::env::var_os("BRT_SCENE").is_some()
    }

    /// `--install <pack>`: the pack to download and prepare.
    pub fn install(&self) -> Option<&str> {
        self.install.as_deref()
    }

    /// The scene a run opens on when it does not open on the main menu: the
    /// pack `--scene` names, else `BRT_SCENE`'s, else
    /// [`crate::scenes::DEFAULT_PACK`] (a scripted run's; a player's
    /// `--benchmark` takes [`crate::scenes::first_ready_demo`] instead).
    pub fn scene(&self) -> SceneId {
        self.scene
            .clone()
            .or_else(|| std::env::var("BRT_SCENE").ok())
            .map(|name| scene_from_name(&name))
            .unwrap_or_default()
    }

    pub fn width(&self) -> u32 {
        self.width.unwrap_or(1600)
    }

    pub fn height(&self) -> u32 {
        self.height.unwrap_or(900)
    }

    // Runtime-adjustable defaults below are env-only. The menus are
    // the normal way to change them; these exist for scripted launches.

    pub fn ao(&self) -> AoTechnique {
        match std::env::var("BRT_AO").ok() {
            Some(name) => ao_from_name(&name).unwrap_or_else(|| {
                eprintln!("warning: unknown AO `{name}`, using CORTAO");
                AoTechnique::Cortao
            }),
            // The cheapest technique and, of the three measured against it,
            // the closest to ray-traced occlusion (README, "Measured against
            // ray-traced occlusion").
            None => AoTechnique::Cortao,
        }
    }

    pub fn upscaler(&self) -> UpscalerTechnique {
        match std::env::var("BRT_UPSCALER").ok() {
            Some(name) => upscaler_from_name(&name).unwrap_or_else(|| {
                eprintln!("warning: unknown upscaler `{name}`, using Off");
                UpscalerTechnique::Off
            }),
            None => UpscalerTechnique::Off,
        }
    }

    pub fn quality(&self) -> UpscalerQuality {
        match std::env::var("BRT_QUALITY").ok() {
            Some(name) => quality_from_name(&name).unwrap_or_else(|| {
                eprintln!("warning: unknown quality `{name}`, using Quality");
                UpscalerQuality::Quality
            }),
            None => UpscalerQuality::Quality,
        }
    }

    /// `BRT_LIGHTING=solari` starts with the raytraced lighting.
    pub fn lighting(&self) -> LightingTechnique {
        std::env::var("BRT_LIGHTING")
            .ok()
            .and_then(|name| lighting_from_name(&name))
            .unwrap_or(LightingTechnique::Raster)
    }

    /// `BRT_SOLARI_DENOISER=dlss-rr` starts Solari with DLSS Ray
    /// Reconstruction as its denoiser, `metalfx-denoiser` with Apple's
    /// MetalFX denoised scaler, `svgf` with the workspace's own filter;
    /// `none` (the default) with none.
    pub fn solari_denoiser(&self) -> bevy_render_targets::SolariDenoiser {
        use bevy_render_targets::SolariDenoiser;
        match std::env::var("BRT_SOLARI_DENOISER") {
            Ok(name) => SolariDenoiser::from_name(&name).unwrap_or_else(|| {
                eprintln!("warning: unknown Solari denoiser `{name}`, using none");
                SolariDenoiser::None
            }),
            Err(_) => SolariDenoiser::None,
        }
    }

    pub fn framegen(&self) -> bool {
        env_flag("BRT_FRAMEGEN")
    }

    pub fn fullscreen(&self) -> bool {
        env_flag("BRT_FULLSCREEN")
    }

    /// `BRT_CAMERA=n`: the scene opens on its static camera `n`.
    pub fn camera(&self) -> Option<usize> {
        env_number("BRT_CAMERA")
    }

    /// `BRT_CAMERA_POS=x,y,z` with `BRT_CAMERA_LOOK_AT=x,y,z`: the
    /// scene opens with the view exactly there, as the position readout
    /// writes it.
    pub fn camera_place(&self) -> Option<bevy::prelude::Transform> {
        use bevy::prelude::{Transform, Vec3};
        let vec3 = |name: &str| -> Option<Vec3> {
            let value = std::env::var(name).ok()?;
            let parts: Vec<f32> = value
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            (parts.len() == 3).then(|| Vec3::new(parts[0], parts[1], parts[2]))
        };
        let (position, target) = (vec3("BRT_CAMERA_POS")?, vec3("BRT_CAMERA_LOOK_AT")?);
        Some(Transform::from_translation(position).looking_at(target, Vec3::Y))
    }

    pub fn sun(&self) -> f32 {
        env_number("BRT_SUN").unwrap_or(100_000.0)
    }

    /// `BRT_SUN_AZIMUTH`: the scene opens with its sun at this azimuth.
    pub fn sun_azimuth(&self) -> Option<f32> {
        env_number("BRT_SUN_AZIMUTH")
    }

    /// `BRT_SUN_ELEVATION`: the scene opens with its sun this high.
    pub fn sun_elevation(&self) -> Option<f32> {
        env_number("BRT_SUN_ELEVATION")
    }

    pub fn ambient(&self) -> f32 {
        env_number("BRT_AMBIENT").unwrap_or(50.0)
    }

    pub fn ibl(&self) -> f32 {
        env_number("BRT_IBL_INTENSITY").unwrap_or(600.0)
    }

    pub fn bloom(&self) -> f32 {
        env_number("BRT_BLOOM").unwrap_or(0.04)
    }

    pub fn print_help() {
        println!(
            "Demo startup options (pass after `--`):\n\
             \n\
             cargo run -p demo --release -- --backend dx12 --width 1280 --height 720\n\
             \n\
             --width <px> --height <px>          initial window size (default: 1600x900)\n\
             --backend <vulkan|dx12>             graphics backend for this run only (the one kept\n\
             \x20                                   for every start is chosen in the settings)\n\
             --benchmark                         measure the frame rate once the scene is loaded, and show it\n\
             --scene <pack>                the pack to open, by its id (without it: the main menu;\n\
             \x20                             with --benchmark: the first installed demo);\n\
             \x20                             one that is not here yet is downloaded first\n\
             --install <pack>              download and prepare a pack, and exit;\n\
             \x20                             or <file.pak>: unpack a pack that is one file\n\
             --low-end                     with --install or --scene: the pack's low-end variant,\n\
             \x20                             its textures reduced for a GPU with little memory\n\
             --lock <names>                      render targets not to offer, e.g. dlss,solari,framegen\n\
             --debug                             list the internal test packs in the main menu\n\
             -h, --help\n\
             \n\
             AO, upscaler, quality, frame generation, lighting, camera and path\n\
             are changed live in the menus. Use BRT_* environment\n\
             variables only for scripted startup overrides.\n"
        );
    }
}

/// The scene `name` stands for, as `--scene` and `BRT_SCENE` write it.
pub fn scene_from_name(name: &str) -> SceneId {
    SceneId::from_name(name).unwrap_or_else(|| {
        let known: Vec<&str> = crate::scenes::all()
            .into_iter()
            .map(SceneId::name)
            .collect();
        eprintln!(
            "warning: no pack `{name}` is installed (there is: {}); opening {}",
            known.join(", "),
            SceneId::default().label()
        );
        SceneId::default()
    })
}

/// The AO technique `name` stands for, as `BRT_AO` and capture plans write
/// it (`gtao` is the legacy VBAO alias).
pub fn ao_from_name(name: &str) -> Option<AoTechnique> {
    Some(match name {
        "cortao" => AoTechnique::Cortao,
        "cacao" => AoTechnique::Cacao,
        "hbao" => AoTechnique::Hbao,
        "off" => AoTechnique::Off,
        "vbao" | "bevy-vbao" | "ssao" | "gtao" | "bevy-gtao" => AoTechnique::BevyVbao,
        _ => return None,
    })
}

/// The upscaler `name` stands for, as `BRT_UPSCALER` and capture plans
/// write it (`fsr` is FSR 3.1).
pub fn upscaler_from_name(name: &str) -> Option<UpscalerTechnique> {
    Some(match name {
        "fsr1" | "fsr1.0" => UpscalerTechnique::Fsr1,
        "fsr" | "fsr31" | "fsr3.1" => UpscalerTechnique::Fsr31,
        "fsr4" | "fsr4.1" | "fsr4.1.2" => UpscalerTechnique::Fsr4,
        "dlss" => UpscalerTechnique::Dlss,
        "xess" | "xess3" => UpscalerTechnique::Xess,
        "metalfx" | "mfx" => UpscalerTechnique::MetalFx,
        "off" => UpscalerTechnique::Off,
        _ => return None,
    })
}

/// The upscaler quality `name` stands for, as `BRT_QUALITY` and capture
/// plans write it.
pub fn quality_from_name(name: &str) -> Option<UpscalerQuality> {
    Some(match name {
        "native" | "native-aa" | "dlaa" => UpscalerQuality::NativeAa,
        "quality" => UpscalerQuality::Quality,
        "balanced" => UpscalerQuality::Balanced,
        "performance" | "perf" => UpscalerQuality::Performance,
        "ultra" | "ultra-performance" => UpscalerQuality::UltraPerformance,
        _ => return None,
    })
}

/// The lighting `name` stands for, as `BRT_LIGHTING` and capture plans
/// write it. `BRT_LIGHTING` takes anything else as Raster.
pub fn lighting_from_name(name: &str) -> Option<LightingTechnique> {
    Some(match name {
        "solari" | "raytraced" => LightingTechnique::Solari,
        "raster" => LightingTechnique::Raster,
        _ => return None,
    })
}

/// Resolve the workspace asset/DLSS paths for `cargo run` and local binaries.
///
/// Bevy and `bevy_upscalers` look at `CARGO_MANIFEST_DIR`, which for a workspace
/// member points at `crates/demo`, while the assets live at the
/// workspace root. Set the environment before the Bevy app starts so plain
/// `cargo run -p demo --release` works.
///
/// A packaged build (`cargo xtask dist`) has `assets/` next to the
/// executable, or in `Contents/Resources` of a macOS application bundle; that
/// wins, and nothing of the build machine is used.
pub fn configure_environment(cli: &Cli) {
    let packaged = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .into_iter()
        .flat_map(|dir| [dir.join("../Resources"), dir])
        .find(|dir| dir.join("assets").is_dir());
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    if let Some(dir) = packaged {
        if std::env::var_os("BEVY_ASSET_ROOT").is_none() {
            set_env("BEVY_ASSET_ROOT", dir);
        }
    } else if let Some(workspace) = manifest.parent().and_then(Path::parent)
        && workspace.join("assets").is_dir()
    {
        if std::env::var_os("BEVY_ASSET_ROOT").is_none() {
            set_env("BEVY_ASSET_ROOT", workspace);
        }
        // bevy_upscalers only searches target/dlss-sdk when this is set; it then
        // walks the executable's ancestors, so the value itself is not used.
        set_env("CARGO_MANIFEST_DIR", workspace);
    }

    if let Some(backend) = &cli.backend {
        set_env("WGPU_BACKEND", backend);
    }
}

/// Set an environment variable during single-threaded startup.
fn set_env(key: &str, value: impl AsRef<std::ffi::OsStr>) {
    // SAFETY: called before `App::new()` and before any Bevy worker threads.
    unsafe { std::env::set_var(key, value) };
}

fn number<T>(args: &mut impl Iterator<Item = String>, flag: &str) -> T
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let raw = text(args, flag);
    raw.parse().unwrap_or_else(|error| {
        eprintln!("error: invalid value for `{flag}`: `{raw}` ({error})\n");
        Cli::print_help();
        std::process::exit(2);
    })
}

fn text(args: &mut impl Iterator<Item = String>, flag: &str) -> String {
    args.next().unwrap_or_else(|| {
        eprintln!("error: `{flag}` requires a value\n");
        Cli::print_help();
        std::process::exit(2);
    })
}

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true") || value == "yes")
        .unwrap_or(false)
}

fn env_number<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
}
