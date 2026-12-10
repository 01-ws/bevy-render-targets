//! Finds (or, with `auto-install`, downloads) NVIDIA's DLSS SDK and links its static library.
//!
//! With `auto-install`, also provisions the FSR 4 and XeSS runtime DLLs for Windows x64: the
//! pinned archives in src/runtime_pins.rs are downloaded, the DLLs taken out and checked, and
//! cached in the target directory, where the game finds them (src/runtime_dll.rs).

use std::env;
use std::path::PathBuf;

#[cfg(feature = "auto-install")]
#[path = "src/runtime_pins.rs"]
#[allow(dead_code)]
mod pins;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=DLSS_SDK");
    println!("cargo:rerun-if-env-changed=DOCS_RS");
    println!("cargo:rustc-check-cfg=cfg(dlss)");
    // A stand-in for NGX, see src/dlss/stub.rs.
    println!("cargo:rustc-check-cfg=cfg(dlss_stub)");
    #[cfg(feature = "auto-install")]
    auto_install::runtimes();
    dlss();
}

/// Links the DLSS SDK, with the `dlss` feature.
fn dlss() {
    if env::var_os("CARGO_FEATURE_DLSS").is_none() {
        return;
    }
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let env = env::var("CARGO_CFG_TARGET_ENV").unwrap();
    let link_dir = match (os.as_str(), arch.as_str(), env.as_str()) {
        ("windows", "x86_64", "msvc") => "lib/Windows_x86_64/x64",
        ("linux", "x86_64", "gnu") => "lib/Linux_x86_64",
        // NVIDIA has no libraries there: DLSS is compiled out.
        _ => return,
    };
    println!("cargo:rustc-cfg=dlss");
    if env::var_os("DOCS_RS").is_some() {
        return;
    }

    let sdk = match env::var_os("DLSS_SDK") {
        // Absolute: rustc does not run where this does.
        Some(sdk) => std::path::absolute(&sdk).unwrap_or_else(|_| PathBuf::from(sdk)),
        #[cfg(feature = "auto-install")]
        None => auto_install::install(&os),
        #[cfg(not(feature = "auto-install"))]
        None => panic!(
            "\n\nThe `dlss` feature links NVIDIA's DLSS SDK. Either set DLSS_SDK to a checkout of \
             https://github.com/NVIDIA/DLSS, or enable the `auto-install` feature, which downloads \
             it under NVIDIA's licence.\n\n"
        ),
    };
    let link_dir = sdk.join(link_dir);
    assert!(
        link_dir.is_dir(),
        "DLSS_SDK: {} does not exist",
        link_dir.display()
    );
    println!("cargo:rustc-link-search=native={}", link_dir.display());
    println!("cargo:rerun-if-changed={}", link_dir.display());
    if os == "windows" {
        let static_crt = env::var("CARGO_CFG_TARGET_FEATURE")
            .is_ok_and(|features| features.split(',').any(|f| f == "crt-static"));
        let library = if static_crt {
            "nvsdk_ngx_s"
        } else {
            "nvsdk_ngx_d"
        };
        println!("cargo:rustc-link-lib=static={library}");
        for library in ["advapi32", "user32", "shell32"] {
            println!("cargo:rustc-link-lib={library}");
        }
    } else {
        println!("cargo:rustc-link-lib=static=nvsdk_ngx");
        println!("cargo:rustc-link-lib=stdc++");
        println!("cargo:rustc-link-lib=dl");
    }
}

#[cfg(feature = "auto-install")]
mod auto_install {
    use std::fs::{self, File};
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, SystemTime};
    use std::{env, process};

    use sha2::{Digest, Sha256};

    use crate::pins::{self, Runtime, file_name};

    /// The same as in src/dlss/libraries.rs.
    const VERSION: &str = "v310.9.16";

    /// Set (to anything), the FSR 4 and XeSS runtimes are not downloaded: for a build that is only
    /// compiled, or a machine without the network that deploys the runtimes some other way.
    const NO_DOWNLOAD: &str = "BEVY_UPSCALERS_NO_RUNTIME_DOWNLOAD";

    /// Path in the repository, SHA-256.
    const LINUX: &[(&str, &str)] = &[
        (
            "lib/Linux_x86_64/libnvsdk_ngx.a",
            "d3c50bb0d9624fc35e502a8e929b8fc1e2b505017ebdb84c0d5b627e11a235df",
        ),
        (
            "lib/Linux_x86_64/rel/libnvidia-ngx-dlss.so.310.9.16",
            "30982c937afed85c96b8d313323de9a650a2eec6de1bb0f714b21750f4ce98f6",
        ),
        (
            "lib/Linux_x86_64/rel/libnvidia-ngx-dlssg.so.310.9.16",
            "574839cae01c835de4d5845c36ca9cf75361f8160bd52397142c36a24e29e6f7",
        ),
        // Ray Reconstruction: NGX loads it from next to the other libraries.
        (
            "lib/Linux_x86_64/rel/libnvidia-ngx-dlssd.so.310.9.16",
            "a5d59de18841f15779039dda567a15dd723ba737915f489271fdb5f109fbfb96",
        ),
    ];
    const WINDOWS: &[(&str, &str)] = &[
        (
            "lib/Windows_x86_64/x64/nvsdk_ngx_d.lib",
            "bc43df9ec032004fde681d3e3afd01cde239e03a0125b822e88674c84287f99c",
        ),
        (
            "lib/Windows_x86_64/x64/nvsdk_ngx_s.lib",
            "7b9a5239c1145af5f645ab472aa066f9ea79db36ac819562312aae69d65f3765",
        ),
        (
            "lib/Windows_x86_64/rel/nvngx_dlss.dll",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        ),
        (
            "lib/Windows_x86_64/rel/nvngx_dlssg.dll",
            "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
        ),
        // Ray Reconstruction (Solari's DLSS denoiser); NVIDIA-signed, 310.9.16.
        (
            "lib/Windows_x86_64/rel/nvngx_dlssd.dll",
            "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
        ),
    ];
    const LICENSE: (&str, &str) = (
        "LICENSE.txt",
        "d4216e39ebef5f9b50a6712ebb37beeb5379862a67733a9999c651f21592aaf0",
    );

    /// Downloads what is needed of the SDK, once.
    pub fn install(os: &str) -> PathBuf {
        let root = cache_dir("dlss-sdk").join(VERSION);
        let files = if os == "windows" { WINDOWS } else { LINUX };
        for (path, sha256) in files.iter().chain([&LICENSE]) {
            let file = root.join(path);
            if hash(&file).as_deref() == Some(*sha256) {
                continue;
            }
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            let url = format!("https://raw.githubusercontent.com/NVIDIA/DLSS/{VERSION}/{path}");
            // Downloaded next to it and moved into place, so that neither an interrupted build nor
            // two at once leave half a file.
            let part = file.with_extension(format!("part{}", process::id()));
            download(&url, &part, "the DLSS SDK");
            let got = hash(&part);
            assert!(
                got.as_deref() == Some(*sha256),
                "{url} has SHA-256 {got:?}, expected {sha256}"
            );
            fs::rename(&part, &file).unwrap();
        }
        root
    }

    /// The FSR 4 and XeSS runtimes the enabled features use, on Windows x64: AMD and Intel ship
    /// them for nothing else.
    pub fn runtimes() {
        println!("cargo:rerun-if-changed=src/runtime_pins.rs");
        println!("cargo:rerun-if-env-changed={NO_DOWNLOAD}");
        let target = |key| env::var(key).unwrap_or_default();
        if target("CARGO_CFG_TARGET_OS") != "windows"
            || target("CARGO_CFG_TARGET_ARCH") != "x86_64"
            || env::var_os("DOCS_RS").is_some()
        {
            return;
        }
        let skip = env::var_os(NO_DOWNLOAD).is_some_and(|value| !value.is_empty());
        for runtime in [&pins::FSR4, &pins::XESS] {
            let feature = format!("CARGO_FEATURE_{}", runtime.feature.to_uppercase());
            if env::var_os(feature).is_none() {
                continue;
            }
            if skip {
                // What an earlier build cached is still found; nothing else is, and the game
                // reports the runtime missing.
                println!(
                    "cargo:warning={} runtime not provisioned: {NO_DOWNLOAD} is set",
                    runtime.what
                );
                continue;
            }
            let folder = provision(runtime);
            // Deleted, it comes back with the next build.
            for (path, _) in runtime.files {
                println!(
                    "cargo:rerun-if-changed={}",
                    folder.join(file_name(path)).display()
                );
            }
        }
    }

    /// Makes sure the cache has `runtime`'s files with their pinned hashes; -> its folder.
    fn provision(runtime: &Runtime) -> PathBuf {
        let folder = cache_dir(pins::CACHE).join(runtime.folder);
        let missing: Vec<_> = runtime
            .files
            .iter()
            .filter(|(path, sha256)| {
                hash(&folder.join(file_name(path))).as_deref() != Some(*sha256)
            })
            .collect();
        if missing.is_empty() {
            return folder;
        }
        fs::create_dir_all(&folder).unwrap();
        // An archive put there by hand (a machine without the network) is used as it is.
        let placed = folder.join(runtime.archive);
        let (archive, downloaded) = if placed.is_file() {
            (placed, false)
        } else {
            let part = folder.join(format!("{}.part{}", runtime.archive, process::id()));
            download(runtime.url, &part, runtime.what);
            (part, true)
        };
        let taken = take_out(runtime, &archive, &folder, &missing);
        // Only the DLLs are kept.
        if downloaded {
            let _ = fs::remove_file(&archive);
        }
        if let Err(error) = taken {
            panic!(
                "\n\n`auto-install`, {}: {error}\n\nThe `{}` feature provisions its runtime from \
                 {}. To provision it without the network, put that archive in {} and build \
                 again (an archive already there is used as it is: delete it if it is not that \
                 one). {NO_DOWNLOAD} skips provisioning.\n\n",
                runtime.what,
                runtime.feature,
                runtime.url,
                folder.display()
            );
        }
        folder
    }

    /// Checks `archive` where it has a pinned hash, and takes `files` out of it into `folder`,
    /// each checked before it is moved into place.
    fn take_out(
        runtime: &Runtime,
        archive: &Path,
        folder: &Path,
        files: &[&(&str, &str)],
    ) -> Result<(), String> {
        if let Some(sha256) = runtime.archive_sha256 {
            let got = hash(archive);
            if got.as_deref() != Some(sha256) {
                return Err(format!(
                    "{} has SHA-256 {}, expected {sha256}",
                    archive.display(),
                    got.as_deref().unwrap_or("(unreadable)")
                ));
            }
        }
        let error = |error: &dyn std::fmt::Display| format!("{}: {error}", archive.display());
        let mut zip = File::open(archive)
            .map_err(|e| error(&e))
            .and_then(|file| zip::ZipArchive::new(file).map_err(|e| error(&e)))?;
        let names: Vec<String> = zip
            .file_names()
            .filter_map(Result::ok)
            .map(|name| name.into_owned())
            .collect();
        for (path, sha256) in files {
            let name = names
                .iter()
                .find(|name| in_archive(name, path))
                .ok_or_else(|| error(&format!("has no {path}")))?;
            let index = zip
                .index_for_name(name)
                .ok_or_else(|| error(&format!("has no {name}")))?;
            let mut entry = zip.by_index(index).map_err(|e| error(&e))?;
            let file = folder.join(file_name(path));
            let part = folder.join(format!("{}.part{}", file_name(path), process::id()));
            let written = File::create(&part).and_then(|mut out| {
                io::copy(&mut entry, &mut out)?;
                // The archive's time, not now: a file newer than this build's start would make
                // cargo run this script again on the next build (rerun-if-changed).
                match entry.last_modified().and_then(system_time) {
                    Some(time) => out.set_modified(time),
                    None => Ok(()),
                }
            });
            if let Err(e) = written {
                let _ = fs::remove_file(&part);
                return Err(format!("{}: {e}", part.display()));
            }
            let got = hash(&part);
            if got.as_deref() != Some(*sha256) {
                let _ = fs::remove_file(&part);
                return Err(format!(
                    "{path} has SHA-256 {}, expected {sha256}",
                    got.as_deref().unwrap_or("(unreadable)")
                ));
            }
            if let Err(e) = fs::rename(&part, &file) {
                let _ = fs::remove_file(&part);
                // Another build may have put the same file there first, or be using it.
                if hash(&file).as_deref() != Some(*sha256) {
                    return Err(format!("{}: {e}", file.display()));
                }
            }
        }
        Ok(())
    }

    /// Whether `name` in an archive is `path`, at its root or in a single top folder (as in a
    /// GitHub tag archive, `<repository>-<tag>/`).
    fn in_archive(name: &str, path: &str) -> bool {
        name == path || name.split_once('/').is_some_and(|(_, rest)| rest == path)
    }

    /// An archive entry's (MS-DOS) time, as a file time.
    fn system_time(time: zip::DateTime) -> Option<SystemTime> {
        // Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's days_from_civil).
        let (month, day) = (i64::from(time.month()), i64::from(time.day()));
        let year = i64::from(time.year()) - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year - era * 400;
        let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let days = era * 146_097 + day_of_era - 719_468;
        let seconds = days * 86_400
            + i64::from(time.hour()) * 3600
            + i64::from(time.minute()) * 60
            + i64::from(time.second());
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(seconds).ok()?))
    }

    /// Downloads `url` to `to` with curl.
    fn download(url: &str, to: &Path, what: &str) {
        let status = Command::new("curl")
            .args([
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--retry",
                "3",
            ])
            .arg("--output")
            .arg(to)
            .arg(url)
            .status()
            .unwrap_or_else(|_| {
                panic!("auto-install downloads {what} with curl, which was not found")
            });
        if !status.success() {
            let _ = fs::remove_file(to);
            panic!("downloading {url} failed");
        }
    }

    /// `name` in the target directory, where every build of the workspace shares it and
    /// `cargo clean` removes it.
    fn cache_dir(name: &str) -> PathBuf {
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
        // <target>/<profile>/build/..., whatever the profile is called.
        out.ancestors()
            .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map_or_else(|| out.clone(), Path::to_path_buf)
            .join(name)
    }

    fn hash(file: &Path) -> Option<String> {
        let mut file = File::open(file).ok()?;
        let mut sha256 = Sha256::new();
        io::copy(&mut file, &mut sha256).ok()?;
        Some(
            sha256
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        )
    }
}
