//! Where a vendor runtime DLL (FSR 4, XeSS) is looked for, in this order:
//!
//! 1. the file an environment variable names: `BEVY_RENDER_TARGETS_FSR4_DLL`,
//!    `BEVY_RENDER_TARGETS_XESS_DLL`;
//! 2. next to the executable;
//! 3. the current directory, then `target/runtime` of the package cargo runs;
//! 4. with `auto-install`, the copy the build provisioned (build.rs): in the
//!    target directory the executable was built in, `vendor-runtimes/<SDK>/`,
//!    and only when its SHA-256 is the pinned one (runtime_pins.rs).
//!
//! The `CORTAO_*` names the variables replace came from this workspace's first
//! prototype, which was CORTAO (now one of its ambient-occlusion techniques).
//! The old names still work, with a warning, so a script that sets one does
//! not silently lose its runtime.
//!
//! When none is there the runtime is *missing*: not something this GPU cannot
//! do, but a machine the runtime was not deployed on.
//! [`FrameGenError::RuntimeMissing`] says so, and [`Unavailable`] carries it to
//! [`UpscalerStatus`](crate::UpscalerStatus).

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::FrameGenError;
use crate::runtime_pins::Runtime;

/// A vendor runtime DLL and where it can be named.
pub(crate) struct Dll {
    /// Its file name.
    pub name: &'static str,
    /// The technique, in messages.
    pub what: &'static str,
    /// The variable that names the file.
    pub variable: &'static str,
    /// The variable's former name.
    pub legacy: &'static str,
    /// Where `auto-install` provisions it from.
    #[cfg_attr(not(feature = "auto-install"), allow(dead_code))]
    pub provisioned: &'static Runtime,
}

/// Why a native technique does not run here.
#[derive(Debug)]
pub(crate) struct Unavailable {
    pub reason: String,
    /// Its runtime is not deployed on this machine: an environment error, not
    /// something the GPU or the platform cannot do.
    pub runtime_missing: bool,
}

impl From<FrameGenError> for Unavailable {
    fn from(error: FrameGenError) -> Self {
        let runtime_missing = matches!(error, FrameGenError::RuntimeMissing { .. });
        let reason = match error {
            FrameGenError::Native(reason) => reason,
            other => other.to_string(),
        };
        Self {
            reason,
            runtime_missing,
        }
    }
}

/// The file to load for `dll`, in the order in the module documentation.
pub(crate) fn find(dll: &Dll) -> Result<PathBuf, FrameGenError> {
    if let Some(path) = override_path(dll.variable, dll.legacy) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join(dll.name));
    }
    candidates.push(PathBuf::from(dll.name));
    if let Some(manifest) = std::env::var_os("CARGO_MANIFEST_DIR") {
        candidates.push(
            PathBuf::from(manifest)
                .join("target")
                .join("runtime")
                .join(dll.name),
        );
    }
    if let Some(path) = candidates.into_iter().find(|path| path.is_file()) {
        return Ok(path);
    }
    #[cfg(feature = "auto-install")]
    if let Some(path) = provisioned::find(dll) {
        return Ok(path);
    }
    Err(FrameGenError::RuntimeMissing {
        what: dll.what,
        dll: dll.name,
        variable: dll.variable,
    })
}

/// -> the value of `name`, else of `legacy` (warning once that it is renamed).
pub(crate) fn override_path(name: &str, legacy: &'static str) -> Option<OsString> {
    pick(
        std::env::var_os(name),
        std::env::var_os(legacy),
        name,
        legacy,
    )
}

fn pick(
    current: Option<OsString>,
    old: Option<OsString>,
    name: &str,
    legacy: &'static str,
) -> Option<OsString> {
    if current.is_some() {
        return current;
    }
    let old = old?;
    // The first lookup is an early capability probe, made before Bevy's log
    // subscriber exists, so a log line alone is lost there: the notice goes
    // to stderr once, and to the log on every lookup (a few per run).
    static WARNED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let first = WARNED
        .get_or_init(Default::default)
        .lock()
        .map(|mut warned| warned.insert(legacy))
        .unwrap_or(false);
    if first {
        eprintln!("warning: {legacy} is deprecated: set {name} instead");
    }
    bevy::log::warn!("{legacy} is deprecated: set {name} instead");
    Some(old)
}

/// The copy `auto-install` cached in the target directory.
///
/// No path of the machine the game was built on is compiled in (as for DLSS,
/// see dlss/libraries.rs): the cache is looked for above the executable, where
/// cargo puts it (`<target>/<profile>/`, `<target>/<profile>/examples/`,
/// `<target>/<triple>/<profile>/`...). Above an installed game that can be a
/// folder anybody may create, so a file there is loaded only if it is the
/// pinned one, and kept open without write or delete sharing from the check on
/// for as long as the process runs, so that it cannot be swapped before or
/// while it is loaded.
#[cfg(feature = "auto-install")]
mod provisioned {
    use std::fs::File;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use super::Dll;
    use crate::runtime_pins::{CACHE, file_name};

    /// How many folders, from the executable's own, can hold the cache: it is
    /// in `<target>` (or `<target>/<triple>` when cargo builds for a named
    /// target). Programs and examples are one or two below it
    /// (`<profile>/`, `<profile>/examples/`); test programs are five
    /// (`<profile>/build/<package>/<hash>/out/`, cargo's build directory).
    const LEVELS: usize = 6;

    /// The files looked at, the ones that are the pinned ones still open.
    static CHECKED: Mutex<Vec<(PathBuf, Option<File>)>> = Mutex::new(Vec::new());

    pub(super) fn find(dll: &Dll) -> Option<PathBuf> {
        let runtime = dll.provisioned;
        let exe = std::env::current_exe().ok()?;
        let folder = exe
            .ancestors()
            .skip(1)
            .take(LEVELS)
            .map(|dir| dir.join(CACHE).join(runtime.folder))
            .find(|folder| folder.join(dll.name).is_file())?;
        // All of the runtime or nothing: each file the pinned one.
        for (path, sha256) in runtime.files {
            if !pinned(&folder.join(file_name(path)), sha256, dll.what) {
                return None;
            }
        }
        // FSR 4's loader is shipped next to the upscaler. Loaded first, by its
        // full path, a load of it by name from the upscaler resolves to it, as
        // it would next to the executable; the cache is not a folder Windows
        // searches. (Each call adds a reference; the module stays for the
        // process anyway.)
        for (path, _) in runtime.files {
            let name = file_name(path);
            if name != dll.name {
                load(&folder.join(name), dll.what);
            }
        }
        Some(folder.join(dll.name))
    }

    fn load(path: &Path, what: &str) {
        use windows::Win32::System::LibraryLoader::LoadLibraryW;
        let wide = windows::core::HSTRING::from(path.as_os_str());
        // SAFETY: the file is the pinned vendor runtime, held unwritable (`pinned`).
        if let Err(error) = unsafe { LoadLibraryW(&wide) } {
            bevy::log::warn!("{what}: could not load {}: {error}", path.display());
        }
    }

    /// Whether `path` has the SHA-256 `sha256`; checked once per process.
    fn pinned(path: &Path, sha256: &str, what: &str) -> bool {
        let mut checked = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, file)) = checked.iter().find(|(seen, _)| seen == path) {
            return file.is_some();
        }
        let file = open(path).ok().filter(|file| {
            let got = hash(file);
            if got.as_deref() != Some(sha256) {
                bevy::log::warn!(
                    "{}: not the {what} runtime auto-install provisions (SHA-256 {}, \
                     expected {sha256}); not loading it",
                    path.display(),
                    got.as_deref().unwrap_or("unreadable"),
                );
            }
            got.as_deref() == Some(sha256)
        });
        let pinned = file.is_some();
        checked.push((path.to_path_buf(), file));
        pinned
    }

    /// Opens `path` for reading, others may only read it while it is open.
    fn open(path: &Path) -> std::io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
    }

    fn hash(mut file: &File) -> Option<String> {
        use sha2::{Digest, Sha256};
        let mut sha256 = Sha256::new();
        std::io::copy(&mut file, &mut sha256).ok()?;
        Some(
            sha256
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_pinned_file_is_taken_and_it_stays_unwritable() {
            let dir = std::env::temp_dir()
                .join(format!("bevy_upscalers-provisioned-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let good = dir.join("good.dll");
            let bad = dir.join("bad.dll");
            std::fs::write(&good, b"abc").unwrap();
            std::fs::write(&bad, b"abd").unwrap();
            // SHA-256 of "abc".
            let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
            assert!(pinned(&good, abc, "test"));
            assert!(!pinned(&bad, abc, "test"));
            // The answer is remembered, and the pinned file is held open.
            assert!(pinned(&good, abc, "test"));
            assert!(std::fs::write(&good, b"evil").is_err());
            assert!(std::fs::rename(&good, dir.join("moved.dll")).is_err());
            CHECKED.lock().unwrap().clear();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_name_wins_and_the_old_one_still_works() {
        let new = Some(OsString::from("new.dll"));
        let old = Some(OsString::from("old.dll"));
        assert_eq!(pick(new.clone(), old.clone(), "NEW", "OLD_A"), new);
        assert_eq!(pick(None, old.clone(), "NEW", "OLD_B"), old);
        assert_eq!(pick(None, None, "NEW", "OLD_C"), None);
    }

    #[test]
    fn a_missing_runtime_is_told_apart_from_a_refusal() {
        let missing = Unavailable::from(FrameGenError::RuntimeMissing {
            what: "XeSS",
            dll: "libxess.dll",
            variable: "BEVY_RENDER_TARGETS_XESS_DLL",
        });
        assert!(missing.runtime_missing);
        assert!(
            missing
                .reason
                .starts_with("XeSS runtime not found: deploy libxess.dll")
        );
        let refused = Unavailable::from(FrameGenError::Native("unsupported device".into()));
        assert!(!refused.runtime_missing);
        assert_eq!(refused.reason, "unsupported device");
    }

    // After a build with `auto-install` and `xess` has provisioned the runtime:
    // `cargo test -p bevy_upscalers --features xess,auto-install --lib -- --ignored`.
    #[cfg(feature = "auto-install")]
    #[test]
    #[ignore = "needs the XeSS runtime provisioned in this target directory"]
    fn the_provisioned_runtime_is_found_above_the_executable() {
        let dll = Dll {
            name: "libxess.dll",
            what: "XeSS",
            variable: "BEVY_UPSCALERS_TEST_UNSET_XESS_DLL",
            legacy: "BEVY_UPSCALERS_TEST_UNSET_XESS_DLL_OLD",
            provisioned: &crate::runtime_pins::XESS,
        };
        let path = find(&dll).unwrap();
        assert!(
            path.ends_with("vendor-runtimes/XeSS_SDK_3.0.2/libxess.dll"),
            "{path:?}"
        );
    }

    #[test]
    fn a_dll_nowhere_is_missing() {
        let dll = Dll {
            name: "bevy_upscalers_no_such_runtime.dll",
            what: "Nothing",
            variable: "BEVY_UPSCALERS_TEST_NO_SUCH_DLL",
            legacy: "BEVY_UPSCALERS_TEST_NO_SUCH_DLL_OLD",
            provisioned: &crate::runtime_pins::XESS,
        };
        assert!(matches!(
            find(&dll),
            Err(FrameGenError::RuntimeMissing { .. })
        ));
    }
}
