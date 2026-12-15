//! A pack as one file: `<id>.pak`.
//!
//! A pack is a folder, and a folder is awkward to pass on: thousands of files, nothing that says
//! they all arrived, nothing that says they are the ones that were sent. A `.pak` is that folder
//! in one file that says both.
//!
//! It is a ZIP, so anything opens it. In it, in this order:
//!
//! - `pack.toml`, the pack's manifest, first, so that what the pack is can be read without
//!   reading the pack;
//! - `checksums.toml`: the pack's id and version, the SHA-256 of every file, and one hash over
//!   all of those, which is the pack's;
//! - the files, under the paths they have in the folder.
//!
//! What is compressed already (textures, pictures, geometry caches) is stored as it is; the
//! rest (scene files, their buffers, tables) is deflated. The same folder makes the same file,
//! byte for byte: entries are in the order of their names and carry no time.
//!
//! [`write`] makes one, [`open`] reads what it says of itself, [`unpack`] puts it into a folder
//! of installed packs, checking every file against its checksum as it goes and leaving what was
//! there until the new one is whole.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::{MANIFEST, Manifest, parse, safe_relative};

/// A pak's file extension.
pub const EXTENSION: &str = "pak";
/// The file in a pak that holds its checksums.
pub const CHECKSUMS: &str = "checksums.toml";
/// The file an unpacked pak leaves in its folder: the hash of the pak it came from.
pub const MARK: &str = ".pak";
/// The format of `checksums.toml`.
const FORMAT: u32 = 1;

/// What [`write`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub path: PathBuf,
    pub id: String,
    pub version: String,
    /// The pack's hash: SHA-256 over every file's path and checksum.
    pub hash: String,
    pub files: usize,
    /// The files' size, and the pak's.
    pub bytes: u64,
    pub packed: u64,
}

/// What a pak says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Contents {
    pub manifest: Manifest,
    pub hash: String,
    /// Every file by its path, with its SHA-256.
    pub files: BTreeMap<String, String>,
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The pack's hash: over `path:checksum` for every file, in the order of the paths.
fn pack_hash(files: &BTreeMap<String, String>) -> String {
    let mut hasher = Sha256::new();
    for (path, checksum) in files {
        hasher.update(path.as_bytes());
        hasher.update(b":");
        hasher.update(checksum.as_bytes());
        hasher.update(b"\n");
    }
    hex(hasher.finalize())
}

/// What is compressed as it is: deflating it again costs time and gains nothing.
fn stored(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "ktx2" | "basis" | "geocache" | "zst" | "ogg" | "mp3"
    )
}

/// The files of a pack's folder, by their path in it. What starts with a dot is not the pack's
/// (a download's staging, a repository's own folder).
fn collect(dir: &Path, under: &str, into: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = if under.is_empty() {
            name
        } else {
            format!("{under}/{name}")
        };
        if entry.path().is_dir() {
            collect(&entry.path(), &path, into)?;
        } else {
            into.push(path);
        }
    }
    Ok(())
}

fn checksum(path: &Path) -> Result<(String, u64), String> {
    let at = |error: std::io::Error| format!("{}: {error}", path.display());
    let mut file = BufReader::new(File::open(path).map_err(at)?);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut bytes = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(at)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        bytes += read as u64;
    }
    Ok((hex(hasher.finalize()), bytes))
}

fn checksums_text(id: &str, version: &str, hash: &str, files: &BTreeMap<String, String>) -> String {
    let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
    let mut text = format!(
        "format = {FORMAT}\nid = \"{}\"\nversion = \"{}\"\nhash = \"{hash}\"\n\n[files]\n",
        quoted(id),
        quoted(version)
    );
    for (path, checksum) in files {
        text.push_str(&format!("\"{}\" = \"{checksum}\"\n", quoted(path)));
    }
    text
}

/// Makes `out` of the pack in the folder `dir`. `progress` is told each file as it goes in.
///
/// The folder's manifest has to read: a pak is made of a pack, not of a folder.
pub fn write(dir: &Path, out: &Path, progress: &mut dyn FnMut(&str)) -> Result<Written, String> {
    let manifest_path = dir.join(MANIFEST);
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .map_err(|error| format!("{}: {error}", manifest_path.display()))?;
    let manifest =
        parse(&manifest_text).map_err(|error| format!("{}: {error}", manifest_path.display()))?;

    let mut paths = Vec::new();
    collect(dir, "", &mut paths)?;
    paths.sort();
    let mut files = BTreeMap::new();
    let mut sizes = BTreeMap::new();
    let mut bytes = 0u64;
    for path in &paths {
        if !safe_relative(path) {
            return Err(format!("`{path}`: not a name a pack's file can have"));
        }
        let (sum, size) = checksum(&dir.join(path))?;
        bytes += size;
        files.insert(path.clone(), sum);
        sizes.insert(path.clone(), size);
    }
    let hash = pack_hash(&files);
    let checksums = checksums_text(&manifest.id, &manifest.version, &hash, &files);

    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let at =
        |what: &str, error: &dyn std::fmt::Display| format!("{}: {what}: {error}", out.display());
    let file = File::create(out).map_err(|error| at("create", &error))?;
    let mut zip = zip::ZipWriter::new(BufWriter::new(file));
    let options = |path: &str, size: u64| {
        zip::write::SimpleFileOptions::default()
            .compression_method(if stored(path) {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            })
            // No time: the same folder is the same file.
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(0o644)
            .large_file(size >= 0xFFFF_0000)
    };
    zip.start_file(MANIFEST, options(MANIFEST, manifest_text.len() as u64))
        .map_err(|error| at(MANIFEST, &error))?;
    zip.write_all(manifest_text.as_bytes())
        .map_err(|error| at(MANIFEST, &error))?;
    zip.start_file(CHECKSUMS, options(CHECKSUMS, checksums.len() as u64))
        .map_err(|error| at(CHECKSUMS, &error))?;
    zip.write_all(checksums.as_bytes())
        .map_err(|error| at(CHECKSUMS, &error))?;
    for path in &paths {
        if path == MANIFEST {
            continue;
        }
        progress(path);
        zip.start_file(path.as_str(), options(path, sizes[path]))
            .map_err(|error| at(path, &error))?;
        let mut source =
            BufReader::new(File::open(dir.join(path)).map_err(|error| format!("{path}: {error}"))?);
        std::io::copy(&mut source, &mut zip).map_err(|error| at(path, &error))?;
    }
    zip.finish()
        .and_then(|mut writer| writer.flush().map_err(Into::into))
        .map_err(|error| at("finish", &error))?;
    let packed = std::fs::metadata(out).map_or(0, |meta| meta.len());
    Ok(Written {
        path: out.to_path_buf(),
        id: manifest.id,
        version: manifest.version,
        hash,
        files: files.len(),
        bytes,
        packed,
    })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Checksums {
    format: u32,
    id: String,
    version: String,
    hash: String,
    files: BTreeMap<String, String>,
}

type Archive = zip::ZipArchive<BufReader<File>>;

fn archive(pak: &Path) -> Result<Archive, String> {
    let file = File::open(pak).map_err(|error| format!("{}: {error}", pak.display()))?;
    zip::ZipArchive::new(BufReader::new(file))
        .map_err(|error| format!("{}: not a pak: {error}", pak.display()))
}

fn text_of(zip: &mut Archive, pak: &Path, name: &str) -> Result<String, String> {
    let at = |error: &dyn std::fmt::Display| format!("{}: {name}: {error}", pak.display());
    let mut entry = zip.by_name(name).map_err(|error| at(&error))?;
    let mut text = String::new();
    entry
        .read_to_string(&mut text)
        .map_err(|error| at(&error))?;
    Ok(text)
}

fn contents(zip: &mut Archive, pak: &Path) -> Result<Contents, String> {
    let at = |error: String| format!("{}: {error}", pak.display());
    let manifest = parse(&text_of(zip, pak, MANIFEST)?).map_err(at)?;
    let checksums: Checksums = toml::from_str(&text_of(zip, pak, CHECKSUMS)?)
        .map_err(|error| at(format!("{CHECKSUMS}: {error}")))?;
    if checksums.format != FORMAT {
        return Err(at(format!(
            "{CHECKSUMS} format {} (this build reads format {FORMAT})",
            checksums.format
        )));
    }
    if checksums.id != manifest.id || checksums.version != manifest.version {
        return Err(at(format!(
            "{CHECKSUMS} is of `{}` {}, the manifest of `{}` {}",
            checksums.id, checksums.version, manifest.id, manifest.version
        )));
    }
    if pack_hash(&checksums.files) != checksums.hash {
        return Err(at(format!(
            "{CHECKSUMS}: its hash is not that of its files"
        )));
    }
    if let Some(path) = checksums.files.keys().find(|path| !safe_relative(path)) {
        return Err(at(format!("`{path}`: not a name a pack's file can have")));
    }
    Ok(Contents {
        manifest,
        hash: checksums.hash,
        files: checksums.files,
    })
}

/// What the pak at `pak` says of itself: its manifest, its hash, its files' checksums. The
/// files themselves are not read; [`unpack`] and [`check`] read them.
pub fn open(pak: &Path) -> Result<Contents, String> {
    contents(&mut archive(pak)?, pak)
}

/// Reads every file of the pak and holds it against its checksum. `into`, if given, is a folder
/// each file is written to as it is read.
fn read_all(
    pak: &Path,
    into: Option<&Path>,
    progress: &mut dyn FnMut(&str),
) -> Result<Contents, String> {
    let mut zip = archive(pak)?;
    let contents = contents(&mut zip, pak)?;
    let mut buffer = vec![0u8; 1 << 20];
    for (path, expected) in &contents.files {
        progress(path);
        let at = |error: &dyn std::fmt::Display| format!("{}: {path}: {error}", pak.display());
        let mut entry = zip.by_name(path).map_err(|error| at(&error))?;
        let mut out = match into {
            Some(folder) => {
                let target = folder.join(path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| at(&error))?;
                }
                Some(BufWriter::new(
                    File::create(&target).map_err(|error| at(&error))?,
                ))
            }
            None => None,
        };
        let mut hasher = Sha256::new();
        loop {
            let read = entry.read(&mut buffer).map_err(|error| at(&error))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            if let Some(out) = &mut out {
                out.write_all(&buffer[..read]).map_err(|error| at(&error))?;
            }
        }
        if let Some(mut out) = out {
            out.flush().map_err(|error| at(&error))?;
        }
        if hex(hasher.finalize()) != *expected {
            return Err(at(&"is not the file its checksum is of"));
        }
    }
    // Nothing rides along: a pak holds what its checksums name, and its two own files.
    for index in 0..zip.len() {
        let entry = zip
            .by_index(index)
            .map_err(|error| format!("{}: {error}", pak.display()))?;
        let name = entry
            .name()
            .map_err(|error| format!("{}: {error}", pak.display()))?
            .into_owned();
        if !entry.is_dir() && name != CHECKSUMS && !contents.files.contains_key(&name) {
            return Err(format!(
                "{}: `{name}` is in the pak and not in its checksums",
                pak.display()
            ));
        }
    }
    Ok(contents)
}

/// Reads the whole pak and holds every file against its checksum.
pub fn check(pak: &Path, progress: &mut dyn FnMut(&str)) -> Result<Contents, String> {
    read_all(pak, None, progress)
}

/// The hash of the pak a pack's folder was unpacked from, if it was.
pub fn unpacked_from(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(MARK))
        .ok()
        .map(|hash| hash.trim().to_string())
}

/// Puts the pack of `pak` into `installed`, the folder of installed packs, as `<installed>/<id>`.
///
/// Every file is held against its checksum as it is written, into a folder beside the pack's
/// own. Only when all of it is there and right does it take the pack's place; what was
/// installed before is there until then, and is still there if anything fails. A pack that is
/// this very pak already is left as it is.
///
/// A pack's folder that is a link (a developer's tree links a pack's own repository) is not
/// replaced.
pub fn unpack(
    pak: &Path,
    installed: &Path,
    progress: &mut dyn FnMut(&str),
) -> Result<PathBuf, String> {
    let already = open(pak)?;
    let id = already.manifest.id.clone();
    let target = installed.join(&id);
    let is_link = std::fs::symlink_metadata(&target)
        .map(|meta| meta.file_type().is_symlink() || std::fs::read_link(&target).is_ok())
        .unwrap_or(false);
    if is_link {
        return Err(format!(
            "{} is a link to a pack somewhere else: not replaced",
            target.display()
        ));
    }
    if unpacked_from(&target).as_deref() == Some(already.hash.as_str()) {
        return Ok(target);
    }
    let staging = installed.join(format!(".{id}.unpacking"));
    let old = installed.join(format!(".{id}.replaced"));
    let at = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    for leftover in [&staging, &old] {
        if leftover.exists() {
            std::fs::remove_dir_all(leftover).map_err(|error| at(leftover, error))?;
        }
    }
    std::fs::create_dir_all(&staging).map_err(|error| at(&staging, error))?;
    let contents = match read_all(pak, Some(&staging), progress) {
        Ok(contents) => contents,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    std::fs::write(staging.join(MARK), format!("{}\n", contents.hash))
        .map_err(|error| at(&staging, error))?;
    if target.exists() {
        std::fs::rename(&target, &old).map_err(|error| at(&target, error))?;
    }
    if let Err(error) = std::fs::rename(&staging, &target) {
        // Back as it was.
        if old.exists() {
            let _ = std::fs::rename(&old, &target);
        }
        return Err(at(&target, error));
    }
    if old.exists() {
        std::fs::remove_dir_all(&old).map_err(|error| at(&old, error))?;
    }
    Ok(target)
}

/// Unpacks every `.pak` that lies in `installed` itself: a pak dropped into the folder of
/// installed packs is a pack the next time the application starts. What each came to.
pub fn unpack_dropped(
    installed: &Path,
    progress: &mut dyn FnMut(&str),
) -> Vec<(PathBuf, Result<PathBuf, String>)> {
    let Ok(entries) = std::fs::read_dir(installed) else {
        return Vec::new();
    };
    let mut paks: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == EXTENSION))
        // A sealed pack is read where it lies, not unpacked.
        .filter(|path| !crate::sealed::is_sealed(path))
        .collect();
    paks.sort();
    paks.into_iter()
        .map(|pak| {
            let result = unpack(&pak, installed, progress);
            (pak, result)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brt-pak-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn a_pack(root: &Path, version: &str) -> PathBuf {
        let dir = root.join("source").join("small");
        std::fs::create_dir_all(dir.join("textures")).unwrap();
        std::fs::create_dir_all(dir.join(".fetch")).unwrap();
        std::fs::write(
            dir.join(MANIFEST),
            format!(
                "format = 1\nid = \"small\"\nname = \"Small\"\nversion = \"{version}\"\nlicense = \"x\"\n[[file]]\npath = \"small.glb\"\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join("small.glb"), vec![7u8; 40_000]).unwrap();
        std::fs::write(dir.join("textures/a.png"), b"not really a picture").unwrap();
        // Not the pack's: a download's staging.
        std::fs::write(dir.join(".fetch/half.part"), b"half").unwrap();
        dir
    }

    #[test]
    fn a_pack_goes_into_a_pak_and_comes_out_the_same() {
        let root = folder("round");
        let dir = a_pack(&root, "1.0.0");
        let pak = root.join("small.pak");
        let written = write(&dir, &pak, &mut |_| {}).unwrap();
        assert_eq!((written.id.as_str(), written.files), ("small", 3));
        assert_eq!(
            written.bytes,
            40_000 + 20 + std::fs::metadata(dir.join(MANIFEST)).unwrap().len()
        );
        // The scene file deflates; the pak is smaller than the pack.
        assert!(written.packed < written.bytes);

        // The same folder is the same file.
        let again = root.join("again.pak");
        write(&dir, &again, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(&pak).unwrap(), std::fs::read(&again).unwrap());

        let contents = open(&pak).unwrap();
        assert_eq!(contents.hash, written.hash);
        assert_eq!(contents.manifest.name, "Small");
        assert!(contents.files.contains_key("textures/a.png"));
        assert!(!contents.files.keys().any(|path| path.contains(".fetch")));
        check(&pak, &mut |_| {}).unwrap();

        let installed = root.join("packs");
        let target = unpack(&pak, &installed, &mut |_| {}).unwrap();
        assert_eq!(target, installed.join("small"));
        assert_eq!(
            std::fs::read(target.join("small.glb")).unwrap(),
            vec![7u8; 40_000]
        );
        assert_eq!(
            unpacked_from(&target).as_deref(),
            Some(written.hash.as_str())
        );
        // And it is a pack to the scan.
        let (packs, problems) = crate::scan(&root);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(packs.iter().any(|pack| pack.manifest.id == "small"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_later_pak_takes_the_place_of_the_pack_and_a_dropped_one_is_unpacked() {
        let root = folder("later");
        let dir = a_pack(&root, "1.0.0");
        let installed = root.join("packs");
        std::fs::create_dir_all(&installed).unwrap();
        write(&dir, &installed.join("small.pak"), &mut |_| {}).unwrap();
        let results = unpack_dropped(&installed, &mut |_| {});
        assert_eq!(results.len(), 1);
        let target = results[0].1.clone().unwrap();
        // Something of the old pack that the new one does not have.
        std::fs::write(target.join("stale.txt"), b"old").unwrap();

        // The same pak again changes nothing.
        unpack_dropped(&installed, &mut |_| {});
        assert!(target.join("stale.txt").exists());

        let later = a_pack(&root, "1.1.0");
        std::fs::write(later.join("small.glb"), vec![9u8; 1_000]).unwrap();
        write(&later, &installed.join("small.pak"), &mut |_| {}).unwrap();
        let results = unpack_dropped(&installed, &mut |_| {});
        assert!(results[0].1.is_ok(), "{:?}", results[0].1);
        assert_eq!(
            std::fs::read(target.join("small.glb")).unwrap(),
            vec![9u8; 1_000]
        );
        assert!(!target.join("stale.txt").exists());
        assert!(!installed.join(".small.replaced").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pak_that_was_changed_is_refused_and_what_was_installed_stays() {
        let root = folder("changed");
        let dir = a_pack(&root, "1.0.0");
        let pak = root.join("small.pak");
        write(&dir, &pak, &mut |_| {}).unwrap();
        let installed = root.join("packs");
        let target = unpack(&pak, &installed, &mut |_| {}).unwrap();

        // A pak with the same checksums and another file under one of them.
        let wrong = root.join("wrong.pak");
        let mut zip = zip::ZipWriter::new(File::create(&wrong).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        let mut source = archive(&pak).unwrap();
        for name in [MANIFEST, CHECKSUMS, "textures/a.png"] {
            zip.start_file(name, options).unwrap();
            let mut bytes = Vec::new();
            source
                .by_name(name)
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.start_file("small.glb", options).unwrap();
        zip.write_all(&[8u8; 40_000]).unwrap();
        zip.finish().unwrap();
        // Its own hash is another, so it is not "already installed": make it claim to be new.
        std::fs::remove_file(target.join(MARK)).unwrap();
        let error = unpack(&wrong, &installed, &mut |_| {}).unwrap_err();
        assert!(error.contains("small.glb"), "{error}");
        assert!(error.contains("checksum"), "{error}");
        assert_eq!(
            std::fs::read(target.join("small.glb")).unwrap(),
            vec![7u8; 40_000]
        );
        assert!(!installed.join(".small.unpacking").exists());

        // And one with a file its checksums do not name.
        let extra = root.join("extra.pak");
        let mut zip = zip::ZipWriter::new(File::create(&extra).unwrap());
        let mut source = archive(&pak).unwrap();
        for name in [MANIFEST, CHECKSUMS, "textures/a.png", "small.glb"] {
            zip.start_file(name, options).unwrap();
            let mut bytes = Vec::new();
            source
                .by_name(name)
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.start_file("rides/along.exe", options).unwrap();
        zip.write_all(b"no").unwrap();
        zip.finish().unwrap();
        assert!(
            check(&extra, &mut |_| {})
                .unwrap_err()
                .contains("not in its checksums")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
