//! Installing a pack: downloading what its manifest names from where it names
//! it, checking it, and laying it out so the pack can be shown.
//!
//! A pack's heavy files do not travel with its manifest. The manifest says
//! where each comes from (`[[source]]`: a URL, a size, a SHA-256, and which
//! files of the archive are wanted), so the bytes come from their own
//! publisher and are known to be the ones the pack was made for. Installing
//! is the same on every machine and has no step a person does by hand:
//!
//! 1. the archive is taken from the local cache if it is there, else
//!    downloaded (from a mirror if one is set, else from the source), a
//!    broken download being resumed, not restarted;
//! 2. its size and SHA-256 are checked against the manifest;
//! 3. the files the manifest wants are taken out of it, into `packs/<id>/`;
//! 4. the source is marked done, so a second install does nothing.
//!
//! Downloads are made with `curl`, as the workspace's other downloads are: it
//! is part of Windows 10, macOS and every Linux distribution, follows the
//! redirects publishers' download links use, resumes, and honours the
//! system's proxy and certificate settings, which a client compiled into the
//! application would not.
//!
//! A manifest cannot run anything: a source is data, and what is done with it
//! is this module's fixed steps. That is what lets a pack come from anyone.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::{Archive, MANIFEST, Pack, Source, optimize};

/// The folder inside an installed pack where downloads are kept until they
/// are checked, and where each finished source leaves its mark.
pub const FETCH_DIR: &str = ".fetch";

/// Where archives may come from besides their source.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// A folder of archives named by their SHA-256. One found there is used
    /// without a download; one downloaded is left there for the next install
    /// (another pack, another checkout, another machine that shares it).
    pub cache: Option<PathBuf>,
    /// A base URL that serves archives by their SHA-256 (`<mirror>/<sha256>`):
    /// tried before the source, which is used when the mirror does not have
    /// the archive. For several test machines behind one download.
    pub mirror: Option<String>,
    /// Install the pack's low-end variant, where it offers one: its textures
    /// reduced after the download ([`optimize`]).
    pub low_end: bool,
}

impl Options {
    /// `BRT_PACK_CACHE` and `BRT_PACK_MIRROR`.
    pub fn from_env() -> Self {
        let text = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        Self {
            cache: text("BRT_PACK_CACHE").map(PathBuf::from),
            mirror: text("BRT_PACK_MIRROR"),
            low_end: false,
        }
    }
}

/// What an install is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Downloading,
    Verifying,
    Extracting,
    /// The low-end pass: `done` of `total` textures.
    Optimizing,
}

/// How far an install is: `done` of `total` bytes of `stage`, for source
/// `source` (from 1) of `sources`. The low-end pass, when there is one,
/// counts as a source of its own, the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub source: usize,
    pub sources: usize,
    pub stage: Stage,
    pub done: u64,
    pub total: u64,
}

impl Progress {
    /// The whole install's progress, 0 to 1: a source's download is most of
    /// its time, the check and the extraction the rest.
    pub fn fraction(&self) -> f32 {
        let within = if self.total == 0 {
            0.0
        } else {
            self.done as f32 / self.total as f32
        };
        let (from, share) = match self.stage {
            Stage::Downloading => (0.0, 0.8),
            Stage::Verifying => (0.8, 0.05),
            Stage::Extracting => (0.85, 0.15),
            Stage::Optimizing => (0.0, 1.0),
        };
        let source = from + share * within.clamp(0.0, 1.0);
        ((self.source.saturating_sub(1)) as f32 + source) / self.sources.max(1) as f32
    }
}

/// Installs `pack` under `root` (the folder that holds `assets/`), into
/// `packs/<id>/`: its manifest and notices, then every source its manifest
/// names. Returns the installed pack's folder. Safe to call again: what is
/// done is not done twice, and a download that stopped goes on from where it
/// was.
pub fn install(
    pack: &Pack,
    root: &Path,
    options: &Options,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, String> {
    // A pack from the publisher's catalog: a sealed pack, or its update.
    if let Some(listed) = &pack.catalog {
        return crate::catalog::install(listed, root, progress);
    }
    let manifest = &pack.manifest;
    let target = crate::installed_dir(root).join(&manifest.id);
    let fetch = target.join(FETCH_DIR);
    std::fs::create_dir_all(&fetch).map_err(|error| format!("{}: {error}", fetch.display()))?;
    copy_small_files(&pack.dir, &target)?;

    // The low-end pass: asked for now, or this is a low-end install already,
    // and what is downloaded now has to match what is there. It runs when
    // something was downloaded for it to reduce; on its own it runs once.
    let pending = !sources_done(&target, &manifest.sources);
    let reduce = manifest
        .low_end
        .map(|low_end| low_end.texture_size)
        .filter(|size| {
            let marked = reduced_mark(&target, *size).is_file();
            (options.low_end && (pending || !marked)) || (marked && pending)
        });
    let sources = manifest.sources.len() + usize::from(reduce.is_some());
    for (index, source) in manifest.sources.iter().enumerate() {
        let done = fetch.join(format!("{}.done", source.sha256));
        if done.is_file() {
            continue;
        }
        let mut report = |stage: Stage, done: u64, total: u64| {
            progress(Progress {
                source: index + 1,
                sources,
                stage,
                done,
                total,
            });
        };
        let archive = obtain(source, &fetch, options, &mut report)?;
        match source.archive {
            Archive::Zip => extract_zip(source, &archive.path, &target, &mut report)?,
            Archive::File => {
                let to = target.join(source.path.as_deref().unwrap_or_default());
                place(&archive.path, &to, archive.ours)?;
            }
        }
        std::fs::write(&done, format!("{}\n", source.url))
            .map_err(|error| format!("{}: {error}", done.display()))?;
        // The archive has served: into the cache if there is one, else gone.
        if archive.ours && archive.path.is_file() {
            match &options.cache {
                Some(cache) => {
                    let _ = std::fs::create_dir_all(cache);
                    let kept = cache.join(&source.sha256);
                    if std::fs::rename(&archive.path, &kept).is_err() {
                        let _ = std::fs::remove_file(&archive.path);
                    }
                }
                None => {
                    let _ = std::fs::remove_file(&archive.path);
                }
            }
        }
    }
    if let Some(size) = reduce {
        let summary = optimize::reduce_textures(&target, manifest, size, &mut |done, total| {
            progress(Progress {
                source: sources,
                sources,
                stage: Stage::Optimizing,
                done,
                total,
            });
        })?;
        let mark = reduced_mark(&target, size);
        std::fs::write(
            &mark,
            format!(
                "{} of {} textures reduced to {size}: {} -> {} bytes\n",
                summary.reduced, summary.images, summary.bytes_before, summary.bytes_after
            ),
        )
        .map_err(|error| format!("{}: {error}", mark.display()))?;
    }
    Ok(target)
}

/// The mark an installed pack carries once its textures were reduced to
/// `size`.
pub fn reduced_mark(pack_dir: &Path, size: u32) -> PathBuf {
    pack_dir
        .join(FETCH_DIR)
        .join(format!("low-end-{size}.done"))
}

/// Whether every one of `sources` has been downloaded into `pack_dir`.
pub fn sources_done(pack_dir: &Path, sources: &[Source]) -> bool {
    sources.iter().all(|source| {
        pack_dir
            .join(FETCH_DIR)
            .join(format!("{}.done", source.sha256))
            .is_file()
    })
}

/// The manifest and the notices beside it (licence, attribution, readme):
/// the small files at the top of the pack's folder.
pub(crate) fn copy_small_files(from: &Path, to: &Path) -> Result<(), String> {
    if from == to || from.as_os_str().is_empty() {
        return Ok(());
    }
    let entries =
        std::fs::read_dir(from).map_err(|error| format!("{}: {error}", from.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let small = entry
            .metadata()
            .is_ok_and(|file| file.is_file() && file.len() <= 1024 * 1024);
        if !small {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        std::fs::copy(&path, to.join(name))
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    if !to.join(MANIFEST).is_file() {
        return Err(format!("{}: no {MANIFEST} to install from", from.display()));
    }
    Ok(())
}

/// An archive on disk, checked. `ours`: it was downloaded by this install
/// (and is this install's to move or remove), not found in the cache.
struct Obtained {
    path: PathBuf,
    ours: bool,
}

/// The source's archive, from the cache, the mirror or the source, with its
/// size and SHA-256 as the manifest has them.
fn obtain(
    source: &Source,
    fetch: &Path,
    options: &Options,
    report: &mut dyn FnMut(Stage, u64, u64),
) -> Result<Obtained, String> {
    if let Some(cache) = &options.cache {
        let cached = cache.join(&source.sha256);
        if cached.is_file() {
            if verify(source, &cached, report).is_ok() {
                return Ok(Obtained {
                    path: cached,
                    ours: false,
                });
            }
            // Not what its name says: left alone, and not used.
        }
    }
    let part = fetch.join(format!("{}.part", source.sha256));
    // A download finished earlier and not yet checked is not made again.
    let whole = part.metadata().is_ok_and(|file| file.len() == source.size);
    if !whole {
        let mut urls = Vec::new();
        if let Some(mirror) = &options.mirror {
            urls.push(format!(
                "{}/{}",
                mirror.trim_end_matches('/'),
                source.sha256
            ));
        }
        urls.push(source.url.clone());
        let mut last = String::new();
        let mut fetched = false;
        for url in &urls {
            match download(url, &part, source.size, report) {
                Ok(()) => {
                    fetched = true;
                    break;
                }
                Err(error) => last = error,
            }
        }
        if !fetched {
            return Err(last);
        }
    }
    if let Err(error) = verify(source, &part, report) {
        // What is there is not the archive: the next install starts afresh.
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    Ok(Obtained {
        path: part,
        ours: true,
    })
}

/// Downloads `url` to `part` with curl, going on from what `part` already
/// has.
pub(crate) fn download(
    url: &str,
    part: &Path,
    size: u64,
    report: &mut dyn FnMut(Stage, u64, u64),
) -> Result<(), String> {
    for resume in [true, false] {
        let have = part.metadata().map_or(0, |file| file.len());
        if !resume {
            let _ = std::fs::remove_file(part);
        }
        let mut command = Command::new("curl");
        command
            .args(["--location", "--fail", "--silent", "--show-error"])
            .args(["--retry", "3", "--retry-delay", "2"])
            .args(["--user-agent", "bevy-render-packs"])
            .arg("--output")
            .arg(part);
        if resume && have > 0 {
            command.args(["--continue-at", "-"]);
        }
        command
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| {
            format!("curl could not be started ({error}): packs are downloaded with curl")
        })?;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    report(
                        Stage::Downloading,
                        part.metadata().map_or(0, |file| file.len()),
                        size,
                    );
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(error) => return Err(format!("curl: {error}")),
            }
        };
        if status.success() {
            report(Stage::Downloading, size, size);
            return Ok(());
        }
        let mut said = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = stderr.read_to_string(&mut said);
        }
        // 33 and 36: the server does not resume, or what is there cannot be
        // resumed. Once more from the start; any other failure is the answer.
        let cannot_resume = matches!(status.code(), Some(33) | Some(36));
        if !(resume && have > 0 && cannot_resume) {
            return Err(format!("{url}: {}", said.trim()));
        }
    }
    Err(format!(
        "{url}: the download could not be resumed or restarted"
    ))
}

/// Checks `path` against the manifest's size and SHA-256.
fn verify(
    source: &Source,
    path: &Path,
    report: &mut dyn FnMut(Stage, u64, u64),
) -> Result<(), String> {
    let size = path
        .metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len();
    if size != source.size {
        return Err(format!(
            "{}: {size} bytes, and the pack was made for {} (the source changed, or the download is incomplete)",
            source.url, source.size
        ));
    }
    let mut file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut read = 0u64;
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        read += count as u64;
        if read % (64 << 20) < count as u64 {
            report(Stage::Verifying, read, size);
        }
    }
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if digest != source.sha256 {
        return Err(format!(
            "{}: SHA-256 {digest}, and the pack was made for {} (the source changed)",
            source.url, source.sha256
        ));
    }
    report(Stage::Verifying, size, size);
    Ok(())
}

/// Takes the files the source wants out of its zip archive, into `target`.
fn extract_zip(
    source: &Source,
    archive: &Path,
    target: &Path,
    report: &mut dyn FnMut(Stage, u64, u64),
) -> Result<(), String> {
    let at = |error: &dyn std::fmt::Display| format!("{}: {error}", source.url);
    let file = File::open(archive).map_err(|error| at(&error))?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file)).map_err(|error| at(&error))?;
    // What is wanted, and how much of it there is.
    let mut wanted = Vec::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|error| at(&error))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|error| at(&error))?.replace('\\', "/");
        if !source.take.iter().any(|pattern| glob(pattern, &name)) {
            continue;
        }
        let relative = name.strip_prefix(source.strip.as_str()).unwrap_or(&name);
        let relative = match source.into.trim_end_matches('/') {
            "" => relative.to_string(),
            into => format!("{into}/{relative}"),
        };
        if !crate::safe_relative(&relative) {
            return Err(at(&format!("`{name}` would be written outside the pack")));
        }
        total += entry.size();
        wanted.push((index, relative));
    }
    if wanted.is_empty() {
        return Err(at(&"none of the files the pack takes is in the archive"));
    }
    let mut done = 0u64;
    let mut buffer = vec![0u8; 1 << 20];
    for (index, relative) in wanted {
        let mut entry = zip.by_index(index).map_err(|error| at(&error))?;
        let to = target.join(&relative);
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("{}: {error}", folder.display()))?;
        }
        let partial = to.with_extension("partial");
        {
            let mut out = File::create(&partial)
                .map_err(|error| format!("{}: {error}", partial.display()))?;
            loop {
                let count = entry.read(&mut buffer).map_err(|error| at(&error))?;
                if count == 0 {
                    break;
                }
                out.write_all(&buffer[..count])
                    .map_err(|error| format!("{}: {error}", partial.display()))?;
                done += count as u64;
                report(Stage::Extracting, done, total);
            }
        }
        std::fs::rename(&partial, &to).map_err(|error| format!("{}: {error}", to.display()))?;
    }
    report(Stage::Extracting, total, total);
    Ok(())
}

/// Puts a single-file source where the manifest says: moved when the file is
/// this install's, copied when it is the cache's.
fn place(from: &Path, to: &Path, ours: bool) -> Result<(), String> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    if ours && std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|error| format!("{}: {error}", to.display()))
}

/// Whether `name` (a path with forward slashes) matches `pattern`: `*` is
/// any run of characters within a folder, `**` any run across folders, `?`
/// one character that is not a slash.
pub fn glob(pattern: &str, name: &str) -> bool {
    fn matches(pattern: &[u8], name: &[u8]) -> bool {
        match pattern {
            [] => name.is_empty(),
            [b'*', b'*', rest @ ..] => {
                let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                (0..=name.len()).any(|skip| matches(rest, &name[skip..]))
            }
            [b'*', rest @ ..] => (0..=name.len())
                .take_while(|skip| *skip == 0 || name[skip - 1] != b'/')
                .any(|skip| matches(rest, &name[skip..])),
            [b'?', rest @ ..] => {
                matches!(name, [first, ..] if *first != b'/') && matches(rest, &name[1..])
            }
            [first, rest @ ..] => {
                matches!(name, [head, ..] if head == first) && matches(rest, &name[1..])
            }
        }
    }
    matches(pattern.as_bytes(), name.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, State, read};

    #[test]
    fn globs_match_within_and_across_folders() {
        assert!(glob("a/b.txt", "a/b.txt"));
        assert!(glob("a/*.png", "a/wall.png"));
        assert!(!glob("a/*.png", "a/b/wall.png"));
        assert!(glob("a/**", "a/b/wall.png"));
        assert!(glob("a/**/*.png", "a/b/c/wall.png"));
        assert!(glob("a/**/*.png", "a/wall.png"));
        assert!(glob("main/tex?.bin", "main/tex1.bin"));
        assert!(!glob("main/tex?.bin", "main/tex/.bin"));
        assert!(!glob("a/*.png", "b/wall.png"));
    }

    /// A zip with a scene, a texture and a file the pack does not want.
    fn archive(folder: &Path) -> (PathBuf, u64, String) {
        let path = folder.join("source.zip");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in [
            ("main/scene.gltf", &b"{\"asset\":{}}"[..]),
            ("main/textures/wall.png", &b"png bytes"[..]),
            ("main/scene.max", &b"not wanted"[..]),
            ("main/notice.txt", &b"the licence"[..]),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        (path, bytes.len() as u64, digest)
    }

    fn manifest(url: &str, size: u64, sha256: &str) -> String {
        format!(
            r#"
format = 1
id = "fetched"
name = "Fetched"
version = "1.0.0"
license = "CC-BY-4.0"

[[source]]
url = "{url}"
size = {size}
sha256 = "{sha256}"
take = ["main/scene.gltf", "main/textures/*", "main/notice.txt"]
strip = "main/"

[[file]]
path = "scene.gltf"
"#
        )
    }

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("brt-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// The manifest alone is a pack that can be had; installed, it is one that
    /// can be shown, with the files it took and none it did not.
    #[test]
    fn a_pack_is_installed_from_the_cache_without_a_download() {
        let root = scratch("cache");
        let (zip, size, sha256) = archive(&root);
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::rename(&zip, cache.join(&sha256)).unwrap();

        let bundled = root.join("assets/packs/fetched");
        std::fs::create_dir_all(&bundled).unwrap();
        // The URL answers nothing: the cache has the archive.
        std::fs::write(
            bundled.join(MANIFEST),
            manifest("https://invalid.invalid/source.zip", size, &sha256),
        )
        .unwrap();
        std::fs::write(bundled.join("ATTRIBUTION.md"), "whose it is").unwrap();

        let pack = read(&bundled, Origin::Bundled).unwrap();
        assert_eq!(pack.state, State::Fetch { bytes: size });

        let options = Options {
            cache: Some(cache.clone()),
            ..Options::default()
        };
        let mut stages = Vec::new();
        let target = install(&pack, &root, &options, &mut |progress| {
            if stages.last() != Some(&progress.stage) {
                stages.push(progress.stage);
            }
        })
        .unwrap();
        assert_eq!(target, root.join("packs/fetched"));
        assert_eq!(stages, [Stage::Verifying, Stage::Extracting]);
        assert_eq!(
            std::fs::read(target.join("scene.gltf")).unwrap(),
            b"{\"asset\":{}}"
        );
        assert!(target.join("textures/wall.png").is_file());
        assert!(target.join("notice.txt").is_file());
        assert!(target.join("ATTRIBUTION.md").is_file());
        assert!(!target.join("scene.max").exists());
        // The cache keeps its archive.
        assert!(cache.join(&sha256).is_file());

        let installed = read(&target, Origin::Installed).unwrap();
        assert_eq!(installed.state, State::Ready);
        // A second install has nothing to do.
        let mut calls = 0;
        install(&installed, &root, &options, &mut |_| calls += 1).unwrap();
        assert_eq!(calls, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_archive_that_is_not_the_one_named_is_refused() {
        let root = scratch("wrong");
        let (zip, size, _) = archive(&root);
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let wrong = "0".repeat(64);
        std::fs::copy(&zip, cache.join(&wrong)).unwrap();
        let bundled = root.join("assets/packs/fetched");
        std::fs::create_dir_all(&bundled).unwrap();
        std::fs::write(
            bundled.join(MANIFEST),
            // A file URL: the download itself succeeds, and is then refused.
            manifest(&file_url(&zip), size, &wrong),
        )
        .unwrap();
        let pack = read(&bundled, Origin::Bundled).unwrap();
        let options = Options {
            cache: Some(cache),
            ..Options::default()
        };
        let error = install(&pack, &root, &options, &mut |_| {}).unwrap_err();
        assert!(error.contains("SHA-256"), "{error}");
        assert!(!root.join("packs/fetched/scene.gltf").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn file_url(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        if text.starts_with('/') {
            format!("file://{text}")
        } else {
            format!("file:///{text}")
        }
    }

    /// The whole path, with curl: a download, the check, the extraction, and
    /// the archive gone afterwards.
    #[test]
    fn a_pack_is_downloaded_checked_and_laid_out() {
        let root = scratch("download");
        let (zip, size, sha256) = archive(&root);
        let bundled = root.join("assets/packs/fetched");
        std::fs::create_dir_all(&bundled).unwrap();
        std::fs::write(
            bundled.join(MANIFEST),
            manifest(&file_url(&zip), size, &sha256),
        )
        .unwrap();
        let pack = read(&bundled, Origin::Bundled).unwrap();

        let mut last = None;
        let target = install(&pack, &root, &Options::default(), &mut |progress| {
            last = Some(progress);
        })
        .unwrap();
        let last = last.unwrap();
        assert_eq!(last.stage, Stage::Extracting);
        assert!((last.fraction() - 1.0).abs() < 1e-6);
        assert!(target.join("scene.gltf").is_file());
        assert!(sources_done(&target, &pack.manifest.sources));
        // Nothing of the download is left but the mark that it was done.
        let left: Vec<String> = std::fs::read_dir(target.join(FETCH_DIR))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, [format!("{sha256}.done")]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
