//! Updates to sealed packs: a patch carries what changed between two seals of
//! a pack, and turns the old file into the new one where it is installed.
//!
//! A file that did not change keeps its ciphertext from one seal to the next
//! ([`crate::sealed::seal`]), so the new pack is mostly runs of bytes the old
//! one already has. A patch is the new file described as those runs, and the
//! bytes it does not have:
//!
//! ```text
//! "BRTPTCH1"
//! u32 length, header (JSON)    the pack, both versions, both files' size and SHA-256,
//!                              and the new file as runs: [0, offset, length] from the
//!                              old file, [1, offset, length] from the patch's bytes
//! the patch's bytes
//! ```
//!
//! Applying a patch needs no key: it copies runs and checks the result's
//! SHA-256 as it writes, then puts the new file in place of the old. Making
//! one needs the publisher's keys, to read which files the two seals share.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::sealed::{self, Sealed};

/// What a patch's file starts with.
pub const MAGIC: &[u8; 8] = b"BRTPTCH1";
/// A patch's file extension.
pub const EXTENSION: &str = "brtpatch";

/// What a patch says of itself.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub id: String,
    pub from_version: String,
    pub to_version: String,
    pub from_size: u64,
    pub from_sha256: String,
    pub to_size: u64,
    pub to_sha256: String,
    /// The new file, as runs: `[0, offset, length]` from the old file,
    /// `[1, offset, length]` from the patch's bytes.
    pub runs: Vec<[u64; 3]>,
}

/// What [`make`] wrote.
#[derive(Clone, Debug)]
pub struct Made {
    pub header: Header,
    /// The patch file's size.
    pub size: u64,
    /// Of the new file's bytes, how many the old file already had.
    pub kept: u64,
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |error| format!("{}: {error}", path.display())
}

/// Makes the patch that turns `old` into `new` (two seals of one pack, open)
/// into `out`. A file of `new` is taken from `old` when both hold the same
/// ciphertext for it: the same content, key and nonce.
pub fn make(old: &Sealed, new: &Sealed, out: &Path) -> Result<Made, String> {
    if old.public.manifest.id != new.public.manifest.id {
        return Err("a patch is between two seals of one pack".into());
    }
    let new_size = std::fs::metadata(&new.path).map_err(io(&new.path))?.len();
    let old_size = std::fs::metadata(&old.path).map_err(io(&old.path))?.len();
    // Where each of new's stored copies is in old, if old has it as it is.
    let in_old: std::collections::HashMap<(&str, &str), &sealed::Entry> = old
        .entries()
        .values()
        .map(|entry| ((entry.sha256.as_str(), entry.nonce_hex()), entry))
        .collect();
    let mut stored: Vec<&sealed::Entry> = new.entries().values().collect();
    stored.sort_by_key(|entry| entry.offset);
    stored.dedup_by_key(|entry| entry.offset);

    // The runs: what old has, and the gaps between, which the patch carries.
    let mut runs: Vec<[u64; 3]> = Vec::new();
    let mut carried: Vec<(u64, u64)> = Vec::new(); // ranges of new's file
    let mut payload = 0u64;
    let mut at = 0u64;
    let mut push_new = |runs: &mut Vec<[u64; 3]>, from: u64, to: u64, payload: &mut u64| {
        if to > from {
            push(runs, [1, *payload, to - from]);
            carried.push((from, to - from));
            *payload += to - from;
        }
    };
    for entry in stored {
        match in_old.get(&(entry.sha256.as_str(), entry.nonce_hex())) {
            Some(old_entry) if old_entry.length == entry.length => {
                push_new(&mut runs, at, entry.offset, &mut payload);
                push(&mut runs, [0, old_entry.offset, entry.length]);
                at = entry.offset + entry.length;
            }
            _ => {}
        }
    }
    push_new(&mut runs, at, new_size, &mut payload);

    let header = Header {
        id: new.public.manifest.id.clone(),
        from_version: old.public.manifest.version.clone(),
        to_version: new.public.manifest.version.clone(),
        from_size: old_size,
        from_sha256: sealed::sha256_of_file(&old.path)?,
        to_size: new_size,
        to_sha256: sealed::sha256_of_file(&new.path)?,
        runs,
    };
    let header_bytes = serde_json::to_vec(&header).map_err(|error| error.to_string())?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let mut writer = BufWriter::with_capacity(1 << 20, File::create(out).map_err(io(out))?);
    writer.write_all(MAGIC).map_err(io(out))?;
    writer
        .write_all(&(header_bytes.len() as u32).to_le_bytes())
        .map_err(io(out))?;
    writer.write_all(&header_bytes).map_err(io(out))?;
    let mut source = File::open(&new.path).map_err(io(&new.path))?;
    for (offset, length) in carried {
        source.seek(SeekFrom::Start(offset)).map_err(io(&new.path))?;
        let copied = std::io::copy(&mut (&mut source).take(length), &mut writer).map_err(io(out))?;
        if copied != length {
            return Err(format!("{}: shorter than its index", new.path.display()));
        }
    }
    writer.flush().map_err(io(out))?;
    drop(writer);
    Ok(Made {
        kept: new_size - payload,
        size: std::fs::metadata(out).map_err(io(out))?.len(),
        header,
    })
}

fn push(runs: &mut Vec<[u64; 3]>, run: [u64; 3]) {
    if run[2] == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last[0] == run[0]
        && last[1] + last[2] == run[1]
    {
        last[2] += run[2];
        return;
    }
    runs.push(run);
}

/// Reads a patch's header.
pub fn header(path: &Path) -> Result<(Header, u64), String> {
    let mut file = BufReader::new(File::open(path).map_err(io(path))?);
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic).map_err(io(path))?;
    if &magic != MAGIC {
        return Err(format!("{}: not a pack update", path.display()));
    }
    let mut length = [0u8; 4];
    file.read_exact(&mut length).map_err(io(path))?;
    let length = u32::from_le_bytes(length) as usize;
    if length > 64 << 20 {
        return Err(format!("{}: not a pack update", path.display()));
    }
    let mut bytes = vec![0u8; length];
    file.read_exact(&mut bytes).map_err(io(path))?;
    let header: Header =
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((header, (MAGIC.len() + 4 + length) as u64))
}

/// Applies the patch at `patch` to the installed pack `old`, writing the new
/// pack to `out` (which may be `old` itself: the new file is written beside
/// it and then put in its place). Checks the old file's size and the new
/// one's SHA-256; on any mismatch nothing is replaced.
pub fn apply(old: &Path, patch: &Path, out: &Path) -> Result<Header, String> {
    let (header, payload_start) = header(patch)?;
    let old_size = std::fs::metadata(old).map_err(io(old))?.len();
    if old_size != header.from_size {
        return Err(format!(
            "{}: not the version this update is for ({})",
            old.display(),
            header.from_version
        ));
    }
    let partial = out.with_extension("pak.partial");
    let result = (|| {
        let mut writer = BufWriter::with_capacity(1 << 20, File::create(&partial).map_err(io(&partial))?);
        let mut hasher = Sha256::new();
        let mut from_old = File::open(old).map_err(io(old))?;
        let mut from_patch = File::open(patch).map_err(io(patch))?;
        let mut buffer = vec![0u8; 1 << 20];
        let mut written = 0u64;
        for [kind, offset, length] in &header.runs {
            let (file, start, name) = match kind {
                0 => (&mut from_old, *offset, old),
                1 => (&mut from_patch, payload_start + offset, patch),
                _ => return Err(format!("{}: an unknown run", patch.display())),
            };
            file.seek(SeekFrom::Start(start)).map_err(io(name))?;
            let mut left = *length;
            while left > 0 {
                let take = left.min(buffer.len() as u64) as usize;
                file.read_exact(&mut buffer[..take]).map_err(io(name))?;
                hasher.update(&buffer[..take]);
                writer.write_all(&buffer[..take]).map_err(io(&partial))?;
                left -= take as u64;
            }
            written += length;
        }
        writer.flush().map_err(io(&partial))?;
        if written != header.to_size || sealed::hex(&hasher.finalize()) != header.to_sha256 {
            return Err(format!(
                "{}: the update did not give the pack it is for",
                patch.display()
            ));
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    sealed::replace(&partial, out)?;
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MANIFEST;
    use crate::sealed::tests::{a_pack, folder, trusted_signer};
    use crate::sealed::{HashCache, seal};

    #[test]
    fn an_update_carries_only_what_changed_and_gives_the_new_pack() {
        let root = folder("patch");
        let dir = a_pack(&root, "1.0.0");
        // A large file that will not change.
        std::fs::write(dir.join("textures/big.png"), vec![3u8; 200_000]).unwrap();
        let (signer, key, trust) = trusted_signer();
        let mount = |path: &Path, keys: &[crate::sealed::DistributionKey]| crate::sealed::mount_as(path, keys, &[trust]);
        let mut cache = HashCache::default();
        let v1 = root.join("v1.pak");
        seal(&dir, &v1, &signer, &key, None, &mut cache, &mut |_| {}).unwrap();
        let old = mount(&v1, std::slice::from_ref(&key)).unwrap();

        std::fs::write(dir.join("scene.glb"), b"the scene, changed".repeat(40)).unwrap();
        let manifest = std::fs::read_to_string(dir.join(MANIFEST)).unwrap().replace("1.0.0", "1.1.0");
        std::fs::write(dir.join(MANIFEST), manifest).unwrap();
        let v2 = root.join("v2.pak");
        seal(&dir, &v2, &signer, &key, Some(&old), &mut cache, &mut |_| {}).unwrap();
        let new = mount(&v2, std::slice::from_ref(&key)).unwrap();

        let update = root.join("v1-v2.brtpatch");
        let made = make(&old, &new, &update).unwrap();
        assert!(made.size < 20_000, "the update carries {} bytes", made.size);
        assert!(made.kept > 200_000);
        assert_eq!((made.header.from_version.as_str(), made.header.to_version.as_str()), ("1.0.0", "1.1.0"));

        // Applied where the old pack is installed: the new pack, byte for byte.
        let installed = root.join("installed.pak");
        std::fs::copy(&v1, &installed).unwrap();
        drop(old);
        apply(&installed, &update, &installed).unwrap();
        assert_eq!(std::fs::read(&installed).unwrap(), std::fs::read(&v2).unwrap());
        let opened = mount(&installed, std::slice::from_ref(&key)).unwrap();
        assert_eq!(opened.read("scene.glb").unwrap(), b"the scene, changed".repeat(40));

        // On the wrong file, or a damaged update, nothing is replaced.
        let before = std::fs::read(&installed).unwrap();
        assert!(apply(&installed, &update, &installed).is_err());
        assert_eq!(std::fs::read(&installed).unwrap(), before);
        let _ = std::fs::remove_dir_all(&root);
    }
}
