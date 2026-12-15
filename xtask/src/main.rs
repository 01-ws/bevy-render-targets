//! Workspace tasks, in Rust so they run the same on every OS.
//!
//! ```text
//! cargo xtask dist                 build (dist profile) and package
//! cargo xtask dist --no-build      package what target/dist already has
//! cargo xtask dist --link-packs    also link the packs installed in this tree into the package
//! cargo xtask dist --clean         empty the output folder first
//! cargo xtask dist --zip           also write dist/brt-demo-<os>-<arch>.zip, the package as players get it
//! cargo xtask dist --out <dir>     package somewhere else
//! cargo xtask dist --ffx-sdk <dir> --xess-sdk <dir>
//!                                  take the FSR 4 and XeSS runtimes from extracted SDKs
//!                                  (or set FFX_SDK and XESS_SDK)
//! cargo xtask dist --sign <identity>
//!                                  macOS: sign with this identity and the hardened
//!                                  runtime instead of ad hoc
//! cargo xtask fidelity <reference> <candidate> [--out report.md] [--min-psnr dB] ...
//!                                  compare two capture-plan runs screenshot by
//!                                  screenshot (src/fidelity.rs, docs/capture-plan.md)
//! ```
//!
//! The package is `dist/brt-demo`: the game (`demo`, the one thing to run;
//! it chooses its graphics API and GPU itself, in its settings), the vendor
//! upscaler runtimes that are present, `assets/` and the license and readme
//! files. On macOS it is `dist/brt-demo.app`, an application bundle whose
//! executable is the game:
//!
//! ```text
//! brt-demo.app/Contents/Info.plist
//! brt-demo.app/Contents/MacOS/      demo
//! brt-demo.app/Contents/Resources/  assets/, readme and licenses
//! ```
//!
//! `assets/` is the tree's own without the packs that are our internal
//! tests ([`TEST_PACKS`]); a run from the source tree still has them. The
//! launcher (`bevy_render_launcher`) is not in the package: it stays in the
//! workspace, a library and a program for other games.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod fidelity;

const EXE: &str = std::env::consts::EXE_SUFFIX;

/// Packs under `assets/packs` that are our internal tests, not for players
/// (the demo's `scenes::DEBUG_PACKS`): left out of the package.
const TEST_PACKS: &[&str] = &["proving-ground"];

/// What an earlier package had and this one does not: taken out of a package
/// that is updated in place.
const NO_LONGER_PACKAGED: &[&str] = &["launcher.exe", "launcher", "launcher.toml"];

/// Vendor runtimes, loaded from next to the game: the file, what it is for,
/// and which SDK has it. A missing one only disables that upscaler.
#[cfg(windows)]
const VENDOR_LIBRARIES: &[(&str, &str, Option<Sdk>)] = &[
    (
        "amd_fidelityfx_loader_dx12.dll",
        "FSR 4",
        Some(Sdk::FidelityFx),
    ),
    (
        "amd_fidelityfx_upscaler_dx12.dll",
        "FSR 4",
        Some(Sdk::FidelityFx),
    ),
    ("libxess.dll", "XeSS", Some(Sdk::Xess)),
    ("nvngx_dlss.dll", "DLSS", None),
    ("nvngx_dlssg.dll", "DLSS frame generation", None),
    // Not in the SDK files the build downloads: packaged when the developer
    // has put it in `vendor/`. NVIDIA's driver may have a copy of its own.
    (
        "nvngx_dlssd.dll",
        "DLSS Ray Reconstruction (where the driver has no copy of its own)",
        None,
    ),
];
#[cfg(not(windows))]
const VENDOR_LIBRARIES: &[(&str, &str, Option<Sdk>)] = &[];

/// A vendor SDK the user extracted somewhere; never part of the repository.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
enum Sdk {
    /// AMD FidelityFX SDK: `--ffx-sdk` or `FFX_SDK`.
    FidelityFx,
    /// Intel XeSS SDK: `--xess-sdk` or `XESS_SDK`.
    Xess,
}

impl Sdk {
    fn option(self) -> &'static str {
        match self {
            Sdk::FidelityFx => "--ffx-sdk",
            Sdk::Xess => "--xess-sdk",
        }
    }

    fn variable(self) -> &'static str {
        match self {
            Sdk::FidelityFx => "FFX_SDK",
            Sdk::Xess => "XESS_SDK",
        }
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let task = args.next();
    let result = match task.as_deref() {
        Some("dist") => dist(args.collect()),
        // Exits 1 when a pair is outside the thresholds given.
        Some("fidelity") => match fidelity::run(args.collect()) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::from(1),
            Err(error) => Err(error),
        },
        _ => Err(format!(
            "usage: cargo xtask dist [--no-build] [--link-packs] [--clean] [--out <dir>] [--ffx-sdk <dir>] \
             [--xess-sdk <dir>] [--sign <identity>]\n       {}",
            fidelity::USAGE
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn dist(args: Vec<String>) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("no workspace root")?
        .to_path_buf();
    let mut build = true;
    let mut clean = false;
    let mut link_packs = false;
    let mut zip = false;
    let mut out = root
        .join("dist")
        .join(if BUNDLE { "brt-demo.app" } else { "brt-demo" });
    let mut identity: Option<String> = None;
    let mut sdks: Vec<(Sdk, PathBuf)> = [Sdk::FidelityFx, Sdk::Xess]
        .into_iter()
        .filter_map(|sdk| Some((sdk, PathBuf::from(std::env::var_os(sdk.variable())?))))
        .collect();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-build" => build = false,
            "--clean" => clean = true,
            "--link-packs" => link_packs = true,
            "--zip" => zip = true,
            "--out" => out = PathBuf::from(args.next().ok_or("--out <dir>")?),
            option @ ("--ffx-sdk" | "--xess-sdk") => {
                let sdk = if option == "--ffx-sdk" {
                    Sdk::FidelityFx
                } else {
                    Sdk::Xess
                };
                let dir = PathBuf::from(args.next().ok_or_else(|| format!("{option} <dir>"))?);
                if !dir.is_dir() {
                    return Err(format!("{option}: {} is not a folder", dir.display()));
                }
                // The option wins over the environment.
                sdks.retain(|(named, _)| *named != sdk);
                sdks.push((sdk, dir));
            }
            "--sign" if BUNDLE => identity = Some(args.next().ok_or("--sign <identity>")?),
            other => return Err(format!("unknown option {other}")),
        }
    }

    if build {
        // `full` compiles every target that exists on the platform; on macOS
        // it is left off because it pulls in DLSS, and DLSS pulls in Bevy's
        // raw Vulkan init, which does not build there. `windowed`: on
        // Windows, a window and no console; what the game prints goes to
        // game.log.
        let mut demo = vec!["build", "--profile", "dist", "-p", "demo"];
        if cfg!(any(windows, target_os = "linux")) {
            demo.extend(["--features", "full,windowed"]);
        } else {
            demo.extend(["--features", "windowed"]);
        }
        cargo(&root, &demo)?;
    }

    let target = root.join("target");
    let built = target.join("dist");
    // Links to packs first, each as a link: what they point at is somebody's
    // installed scene, or a pack's own repository.
    unlink_packs(&out.join(if BUNDLE {
        "Contents/Resources/packs"
    } else {
        "packs"
    }))?;
    if clean && out.exists() {
        std::fs::remove_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    // Where the executables go, and where everything else does.
    let (programs, resources) = if BUNDLE {
        (out.join("Contents/MacOS"), out.join("Contents/Resources"))
    } else {
        (out.clone(), out.clone())
    };
    for dir in [&programs, &resources] {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }

    let game = format!("demo{EXE}");
    let from = built.join(&game);
    if !from.is_file() {
        return Err(format!(
            "{} is missing; run without --no-build",
            from.display()
        ));
    }
    copy(&from, &programs.join(&game))?;
    for gone in NO_LONGER_PACKAGED {
        for dir in [&programs, &resources] {
            remove_if_there(&dir.join(gone))?;
        }
    }

    // Vendor runtimes: the SDK the user named, then `vendor/` (where
    // scripts/fetch_vendor_sdks.ps1 puts the SDKs and a developer puts SDKs
    // or DLLs by hand; never committed), then the FSR 4 and XeSS runtimes
    // that bevy_upscalers' build provisions (`auto-install`, which the dist
    // build's `full` feature turns on; checked against their pinned hashes),
    // then the dist build, then the release build (where
    // scripts/stage_vendor_runtimes.ps1 copies them), then the DLSS SDK that
    // bevy_upscalers' build downloads.
    let vendor = root.join("vendor");
    let search = [
        target.join("vendor-runtimes/FidelityFX-SDK-2.4.0"),
        target.join("vendor-runtimes/XeSS_SDK_3.0.2"),
        built.clone(),
        target.join("release"),
        target.join("dlss-sdk/v310.9.16/lib/Windows_x86_64/rel"),
    ];
    for (library, what, sdk) in VENDOR_LIBRARIES {
        let from_sdk = sdks
            .iter()
            .filter(|(named, _)| Some(*named) == *sdk)
            .find_map(|(_, dir)| find_file(dir, library));
        let found = from_sdk
            .or_else(|| find_file(&vendor, library))
            .or_else(|| {
                search
                    .iter()
                    .map(|dir| dir.join(library))
                    .find(|path| path.is_file())
            });
        match (found, sdk) {
            (Some(from), _) => copy(&from, &programs.join(library))?,
            (None, Some(sdk)) => eprintln!(
                "warning: {library} not found; {what} will be unavailable in the package \
                 (build without --no-build on Windows x64, which provisions it into \
                 target/vendor-runtimes; or put the SDK in vendor/, pass {} <dir> or set {} \
                 to the extracted SDK)",
                sdk.option(),
                sdk.variable()
            ),
            (None, None) => {
                eprintln!("warning: {library} not found; {what} will be unavailable in the package")
            }
        }
    }

    copy_vc_runtime(&programs)?;

    let files = root.join("crates/demo/dist");
    for (from, to) in [
        (files.join("README.txt"), "README.txt"),
        (root.join("LICENSE"), "LICENSE"),
        (
            root.join("THIRD_PARTY_LICENSES.md"),
            "THIRD_PARTY_LICENSES.md",
        ),
    ] {
        copy(&from, &resources.join(to))?;
    }

    // The assets without our test packs; a package updated in place loses
    // the ones an earlier package had.
    let assets = resources.join("assets");
    let test_packs: Vec<PathBuf> = TEST_PACKS
        .iter()
        .map(|pack| root.join("assets/packs").join(pack))
        .collect();
    for pack in TEST_PACKS {
        let packaged = assets.join("packs").join(pack);
        if packaged.exists() {
            std::fs::remove_dir_all(&packaged)
                .map_err(|e| format!("{}: {e}", packaged.display()))?;
        }
    }
    let copied = copy_tree(&root.join("assets"), &assets, &test_packs)?;

    if BUNDLE {
        let version = package_version(&root.join("crates/demo/Cargo.toml"))?;
        let plist = out.join("Contents/Info.plist");
        std::fs::write(&plist, info_plist(&version))
            .map_err(|e| format!("{}: {e}", plist.display()))?;
        sign_bundle(&out, &programs.join("demo"), identity.as_deref())?;
    }

    let linked = if link_packs {
        link_installed_packs(&root.join("packs"), &resources.join("packs"))?
    } else {
        Vec::new()
    };
    if !linked.is_empty() {
        println!(
            "Linked the packs installed in this tree: {}",
            linked.join(", ")
        );
    }

    let size = folder_size(&out);
    println!(
        "Packaged {} ({:.2} GB; {copied} asset files updated)",
        out.display(),
        size as f64 / (1u64 << 30) as f64
    );
    if zip {
        if !linked.is_empty() {
            return Err("--zip with --link-packs: a package for players carries no linked packs".into());
        }
        let os = match std::env::consts::OS {
            "macos" => "macos",
            other => other,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            other => other,
        };
        let archive = out
            .parent()
            .ok_or("no folder above the package")?
            .join(format!("brt-demo-{os}-{arch}.zip"));
        let written = zip_package(&out, &archive)?;
        println!(
            "Zipped {} ({:.2} GB, {written} files)",
            archive.display(),
            std::fs::metadata(&archive).map_or(0, |m| m.len()) as f64 / (1u64 << 30) as f64
        );
    }
    Ok(())
}

/// `package` as a zip at `archive`, its folder at the top (`brt-demo/...`,
/// `brt-demo.app/...`), deflated, executables marked as such for Unix. Skips
/// `packs/` (installed scenes are not part of a package). Returns the number
/// of files.
fn zip_package(package: &Path, archive: &Path) -> Result<usize, String> {
    use std::io::Write;
    let top = package
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the package folder has no name")?
        .to_string();
    let file = std::fs::File::create(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    let mut writer = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let mut count = 0usize;
    let mut stack = vec![package.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|entry| entry.ok())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let relative = path
                .strip_prefix(package)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            if relative == "packs" || relative == "Contents/Resources/packs" {
                continue;
            }
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let name = format!("{top}/{relative}");
            let executable = relative.ends_with(".exe")
                || relative.ends_with(".dylib")
                || (!relative.contains('.') && !relative.ends_with("LICENSE"))
                || relative.contains("Contents/MacOS/");
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .large_file(std::fs::metadata(&path).map_or(false, |m| m.len() >= u32::MAX as u64))
                .unix_permissions(if executable { 0o755 } else { 0o644 });
            writer.start_file(name, options).map_err(|e| e.to_string())?;
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            writer.write_all(&bytes).map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    writer.finish().map_err(|e| e.to_string())?;
    Ok(count)
}

/// Whether the package is a macOS application bundle.
const BUNDLE: bool = cfg!(target_os = "macos");

/// Identifies the app to macOS. Use your own reverse-DNS name before signing
/// with a Developer ID.
const BUNDLE_IDENTIFIER: &str = "ws.01.brt-demo";

/// MetalFX, which the game links, is part of macOS 13 and later.
const MINIMUM_MACOS: &str = "13.0";

/// `version = "..."` of the `[package]` in `manifest`.
fn package_version(manifest: &Path) -> Result<String, String> {
    let text =
        std::fs::read_to_string(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix("version"))
        .and_then(|rest| rest.trim().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"').to_string())
        .filter(|version| !version.is_empty())
        .ok_or_else(|| format!("{}: no version", manifest.display()))
}

/// `Info.plist` of the bundle: the game is what macOS starts.
fn info_plist(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>brt-demo</string>
    <key>CFBundleDisplayName</key>
    <string>brt-demo</string>
    <key>CFBundleIdentifier</key>
    <string>{BUNDLE_IDENTIFIER}</string>
    <key>CFBundleExecutable</key>
    <string>demo</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>{version}</string>
    <key>LSMinimumSystemVersion</key>
    <string>{MINIMUM_MACOS}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.games</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
"#
    )
}

/// Signs the game, then the bundle (its executable and a seal over the rest).
/// Ad hoc without an identity: enough to run where it was built, or after the
/// player allows it. With one (a Developer ID), with the hardened runtime and
/// a timestamp, as notarisation needs; see `docs/shipping.md`.
fn sign_bundle(bundle: &Path, game: &Path, identity: Option<&str>) -> Result<(), String> {
    for path in [game, bundle] {
        let mut codesign = Command::new("codesign");
        codesign.args(["--force", "--sign", identity.unwrap_or("-")]);
        if identity.is_some() {
            codesign.args(["--options", "runtime", "--timestamp"]);
        }
        let status = codesign
            .arg(path)
            .status()
            .map_err(|e| format!("cannot run codesign: {e}"))?;
        if !status.success() {
            return Err(format!("codesign {} failed", path.display()));
        }
    }
    Ok(())
}

/// The game and the FSR 4 / XeSS runtimes link the Visual C++
/// runtime dynamically. Put Microsoft's redistributable copies next to them
/// (app-local deployment), so the package also runs where the Visual C++
/// Redistributable is not installed. Taken from `VCToolsRedistDir` (set in a
/// Visual Studio developer prompt) or the newest Visual Studio install.
#[cfg(windows)]
fn copy_vc_runtime(out: &Path) -> Result<(), String> {
    const DLLS: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
    let Some(crt) = vc_runtime_dir() else {
        eprintln!(
            "warning: Visual C++ redistributable DLLs not found (install Visual Studio Build Tools); \
             the package then needs the Visual C++ Redistributable (x64) on the player's machine"
        );
        return Ok(());
    };
    for dll in DLLS {
        copy(&crt.join(dll), &out.join(dll))?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn copy_vc_runtime(_: &Path) -> Result<(), String> {
    Ok(())
}

/// `...\VC\Redist\MSVC\<newest version>\x64\Microsoft.VC14x.CRT`.
#[cfg(windows)]
fn vc_runtime_dir() -> Option<PathBuf> {
    fn subdirs(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect()
    }
    fn crt_in(redist_version: &Path) -> Option<PathBuf> {
        let mut crts: Vec<PathBuf> = subdirs(&redist_version.join("x64"))
            .into_iter()
            .filter(|dir| {
                dir.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with("Microsoft.VC14") && name.ends_with(".CRT")
                    })
            })
            .collect();
        crts.sort();
        crts.pop()
    }
    fn version_key(path: &Path) -> Vec<u32> {
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    }

    if let Some(dir) = std::env::var_os("VCToolsRedistDir").and_then(|dir| crt_in(Path::new(&dir)))
    {
        return Some(dir);
    }
    // <Program Files>\Microsoft Visual Studio\<year>\<edition>\VC\Redist\MSVC\<version>
    let mut versions = Vec::new();
    for program_files in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(base) = std::env::var_os(program_files) else {
            continue;
        };
        for year in subdirs(&Path::new(&base).join("Microsoft Visual Studio")) {
            for edition in subdirs(&year) {
                versions.extend(subdirs(&edition.join("VC/Redist/MSVC")));
            }
        }
    }
    versions.sort_by_key(|path| version_key(path));
    versions.iter().rev().find_map(|version| crt_in(version))
}

fn cargo(root: &Path, args: &[&str]) -> Result<(), String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cargo {} failed", args.join(" ")))
    }
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("copy {} -> {}: {e}", from.display(), to.display()))
}

/// The file or folder at `path` taken away, if it is there.
fn remove_if_there(path: &Path) -> Result<(), String> {
    let result = match std::fs::symlink_metadata(path) {
        Err(_) => return Ok(()),
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
    };
    result.map_err(|e| format!("{}: {e}", path.display()))
}

/// Copy `from` into `to`, skipping files that are already there with the same
/// size and an equal or newer time, and the folders `skip` (paths under
/// `from`). Returns how many files were copied.
fn copy_tree(from: &Path, to: &Path, skip: &[PathBuf]) -> Result<usize, String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut copied = 0;
    let entries = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if skip.contains(&path) {
            continue;
        }
        let dest = to.join(entry.file_name());
        let meta = entry.metadata().map_err(|e| e.to_string())?;
        if meta.is_dir() {
            copied += copy_tree(&path, &dest, skip)?;
        } else if !up_to_date(&meta, &dest) {
            copy(&path, &dest)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// The first file called `name` under `dir`, x64 builds before others (SDKs
/// ship one per architecture).
fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    fn collect(dir: &Path, name: &str, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, name, found);
            } else if path
                .file_name()
                .is_some_and(|file| file.eq_ignore_ascii_case(name))
            {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    collect(dir, name, &mut found);
    let other_architecture = |path: &PathBuf| {
        let path = path.to_string_lossy().to_ascii_lowercase();
        ["arm64", "aarch64", "x86\\", "x86/", "win32"]
            .iter()
            .any(|part| path.contains(part))
    };
    found.sort_by_key(|path| (other_architecture(path), path.clone()));
    found.into_iter().next()
}

fn up_to_date(source: &std::fs::Metadata, dest: &Path) -> bool {
    let Ok(existing) = std::fs::metadata(dest) else {
        return false;
    };
    existing.len() == source.len()
        && matches!((existing.modified(), source.modified()), (Ok(d), Ok(s)) if d >= s)
}

/// Takes away the links in a package's `packs` folder, and only the links.
fn unlink_packs(packs: &Path) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(packs) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_link = std::fs::symlink_metadata(&path)
            .map(|meta| meta.file_type().is_symlink() || is_junction(&path))
            .unwrap_or(false);
        if is_link {
            // A link to a folder is itself removed as a folder on Windows and
            // as a file elsewhere; neither touches what it points at.
            std::fs::remove_dir(&path)
                .or_else(|_| std::fs::remove_file(&path))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Whether `path` is a Windows junction: a link to a folder that
/// `is_symlink` does not always own up to.
fn is_junction(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        std::fs::symlink_metadata(path)
            .map(|meta| meta.file_attributes() & REPARSE_POINT != 0)
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// `--link-packs`: the packs installed in the workspace's own `packs` folder,
/// linked into the package's. For a package that is tried on the machine it
/// was built on: the scenes that are already here are there, and nothing is
/// downloaded again. Not for a package that goes anywhere else.
fn link_installed_packs(installed: &Path, into: &Path) -> Result<Vec<String>, String> {
    let Ok(entries) = std::fs::read_dir(installed) else {
        return Ok(Vec::new());
    };
    std::fs::create_dir_all(into).map_err(|e| format!("{}: {e}", into.display()))?;
    let mut linked = Vec::new();
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    dirs.sort();
    for dir in dirs {
        if !dir.join("pack.toml").is_file() {
            continue;
        }
        let Some(name) = dir.file_name() else {
            continue;
        };
        // Where it is: a pack in the tree may itself be a link.
        let target = std::fs::canonicalize(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let link = into.join(name);
        if std::fs::symlink_metadata(&link).is_ok() {
            // A pack the package downloaded for itself stays as it is.
            continue;
        }
        #[cfg(windows)]
        {
            // A junction: no privilege is needed for one. `canonicalize` gives
            // a `\?\` path, which `mklink` does not take.
            let plain = target
                .to_string_lossy()
                .trim_start_matches(r"\?\")
                .to_string();
            let status = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(&link)
                .arg(&plain)
                .stdout(std::process::Stdio::null())
                .status()
                .map_err(|e| format!("mklink: {e}"))?;
            if !status.success() {
                return Err(format!("could not link {} to {plain}", link.display()));
            }
        }
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&target, &link)
            .map_err(|e| format!("{}: {e}", link.display()))?;
        linked.push(name.to_string_lossy().into_owned());
    }
    Ok(linked)
}

fn folder_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => folder_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}
