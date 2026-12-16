//! The publisher's catalog: which official packs there are, in which
//! version, where each is, and the updates from the version before. It is
//! signed by the publisher, so a build trusts only what its publisher listed,
//! and it counts up (`sequence`), so an older catalog is not taken for a newer
//! one.
//!
//! What [`publish`] writes (`[publish] out`), served as it is from a CDN:
//!
//! ```text
//! catalog.json                                 {"body": <the catalog as JSON text>, "signature": <hex>}
//! packs/<id>/<version>/<id>.pak                the sealed pack
//! packs/<id>/<version>/<id>-<from>-<to>.brtpatch   the update from the version before
//! packs/<id>/<version>/pack.toml, card, ...    what a menu shows before it is downloaded
//! ```
//!
//! Or released on GitHub (`[publish] github`), in one public repository
//! (`[publish] repo`): each pack's manifest and pictures in its folder `<id>/`,
//! its sealed file and update as assets of the release `<id>-v<version>`, the
//! catalog as `catalog.json` at the top (`scripts/release_packs.ps1` pushes
//! and releases them). The catalog then names those addresses; nothing else
//! changes.
//!
//! On a player's machine, in the folder of installed packs:
//!
//! ```text
//! .catalog/catalog.json                        the last catalog that held
//! .catalog/<id>/pack.toml, card, ...           a listed pack's menu entry
//! <id>.pak                                     an installed pack
//! .fetch/                                      downloads until they are checked
//! ```
//!
//! [`refresh`] fetches the catalog when the application starts; [`merge`]
//! puts a listed pack that is not installed, or is installed in an older
//! version, in the menu to download ([`crate::State::Fetch`]); [`install`]
//! downloads it, or the update when the installed version has one, checks
//! it, and puts it in place.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::install::{Progress, Stage};
use crate::sealed::{self, from_hex, hex};
use crate::{MANIFEST, Origin, Pack, State, installed_dir, later, parse, patch};

/// The folder, in the folder of installed packs, the catalog is kept in.
pub const DIR: &str = ".catalog";
/// The catalog's file name.
pub const FILE: &str = "catalog.json";
const FORMAT: u32 = 1;

/// The catalog.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub format: u32,
    /// The publisher's public key, in hex: who signed it.
    pub publisher: String,
    /// Counts up with every catalog the publisher makes.
    pub sequence: u64,
    /// `YYYY-MM-DD`.
    pub generated: String,
    pub packs: Vec<Listed>,
}

/// A pack the catalog lists. Addresses are relative to the catalog's.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The sealed pack: its address, size and SHA-256.
    pub url: String,
    pub size: u64,
    pub sha256: String,
    /// What a menu shows before the pack is downloaded: its manifest and the
    /// pictures it names (the card, the page's picture), beside it.
    pub manifest_url: String,
    #[serde(default)]
    pub pictures: Vec<String>,
    /// Updates to this version.
    #[serde(default)]
    pub updates: Vec<Update>,
}

/// An update to a listed pack from an earlier version ([`crate::patch`]).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Update {
    pub from_version: String,
    pub from_size: u64,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    body: String,
    signature: String,
}

/// The catalog as its file: signed by `signer`.
pub fn sign(catalog: &Catalog, signer: &SigningKey) -> Result<Vec<u8>, String> {
    let body = serde_json::to_string_pretty(catalog).map_err(|error| error.to_string())?;
    let signature = signer.sign(body.as_bytes());
    serde_json::to_vec_pretty(&Signed {
        body,
        signature: hex(&signature.to_bytes()),
    })
    .map_err(|error| error.to_string())
}

/// A catalog file's catalog, if its signature holds. `trusted`: also that its
/// publisher is one this machine trusts ([`sealed::trusted_signers`]).
pub fn verify(bytes: &[u8], trusted: bool) -> Result<Catalog, String> {
    let signed: Signed =
        serde_json::from_slice(bytes).map_err(|error| format!("not a catalog: {error}"))?;
    let catalog: Catalog =
        serde_json::from_str(&signed.body).map_err(|error| format!("not a catalog: {error}"))?;
    if catalog.format != FORMAT {
        return Err(format!("a catalog of format {}, this build reads {FORMAT}", catalog.format));
    }
    let publisher =
        from_hex::<32>(&catalog.publisher).ok_or("the catalog's publisher is not a key")?;
    let signature = from_hex::<64>(&signed.signature).ok_or("the catalog's signature is not hex")?;
    let holds = VerifyingKey::from_bytes(&publisher)
        .map(|key| {
            key.verify(signed.body.as_bytes(), &Signature::from_bytes(&signature))
                .is_ok()
        })
        .unwrap_or(false);
    if !holds {
        return Err("the catalog's signature does not hold".into());
    }
    if trusted && !sealed::trusted_signers().contains(&publisher) {
        return Err(format!(
            "the catalog is signed by {}, whom this build does not trust",
            catalog.publisher
        ));
    }
    for pack in &catalog.packs {
        let fine = |path: &str| path.contains("://") || crate::safe_relative(path);
        if !crate::safe_relative(&pack.id)
            || pack.id.contains('/')
            || !fine(&pack.url)
            || !fine(&pack.manifest_url)
            || pack.pictures.iter().any(|picture| !crate::safe_relative(picture))
            || pack.updates.iter().any(|update| !fine(&update.url))
        {
            return Err(format!("the catalog's entry for `{}` is not well formed", pack.id));
        }
    }
    Ok(catalog)
}

/// Where the catalog is: `BRT_CATALOG_URL`, else the address this build was
/// made with ([`sealed::built_catalog_url`]).
pub fn url() -> Option<String> {
    std::env::var("BRT_CATALOG_URL")
        .ok()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| sealed::built_catalog_url().map(str::to_string))
}

/// `relative` resolved against the catalog's address `base`.
pub fn resolve(base: &str, relative: &str) -> String {
    if relative.contains("://") {
        return relative.to_string();
    }
    let folder = base.rsplit_once('/').map_or(base, |(folder, _)| folder);
    format!("{folder}/{relative}")
}

/// Fetches a small file (a catalog, a manifest, a picture) with curl.
fn fetch_small(url: &str, to: &Path) -> Result<(), String> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let output = Command::new("curl")
        .args(["--location", "--fail", "--silent", "--show-error", "--max-time", "10"])
        .args(["--user-agent", "bevy-render-packs"])
        .arg("--output")
        .arg(to)
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("curl could not be started ({error})"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{url}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// The catalog this machine last fetched and held.
pub fn cached(root: &Path) -> Option<Catalog> {
    let bytes = std::fs::read(installed_dir(root).join(DIR).join(FILE)).ok()?;
    verify(&bytes, true).ok()
}

/// Fetches the catalog ([`url`]) and keeps it if it holds and is not older
/// than the one kept, with each listed pack's manifest and pictures. Returns
/// the catalog in force (the kept one when the fetch fails), or `None` when
/// there is no catalog at all.
pub fn refresh(root: &Path) -> Result<Option<Catalog>, String> {
    let Some(url) = url() else {
        return Ok(cached(root));
    };
    let dir = installed_dir(root).join(DIR);
    let fresh = dir.join(format!("{FILE}.new"));
    let kept = cached(root);
    let fetched = fetch_small(&url, &fresh).and_then(|()| {
        let bytes = std::fs::read(&fresh).map_err(|error| error.to_string())?;
        verify(&bytes, true).map(|catalog| (catalog, bytes))
    });
    let _ = std::fs::remove_file(&fresh);
    let (catalog, bytes) = match fetched {
        Ok(fetched) => fetched,
        Err(error) => {
            return match kept {
                Some(kept) => {
                    bevy::log::warn!("the pack catalog: {error}; using the one from before");
                    Ok(Some(kept))
                }
                None => Err(error),
            };
        }
    };
    if let Some(kept) = &kept
        && kept.publisher == catalog.publisher
        && kept.sequence > catalog.sequence
    {
        return Err(format!(
            "{url}: an older catalog ({}) than the one this machine has ({})",
            catalog.sequence, kept.sequence
        ));
    }
    for pack in &catalog.packs {
        let entry = dir.join(&pack.id);
        let manifest = entry.join(MANIFEST);
        let current = std::fs::read_to_string(&manifest)
            .ok()
            .and_then(|text| parse(&text).ok())
            .is_some_and(|manifest| manifest.version == pack.version);
        if current {
            continue;
        }
        let _ = std::fs::remove_dir_all(&entry);
        let base = resolve(&url, &pack.manifest_url);
        fetch_small(&base, &manifest)?;
        for picture in &pack.pictures {
            fetch_small(&resolve(&base, picture), &entry.join(picture))?;
        }
    }
    std::fs::write(dir.join(FILE), &bytes)
        .map_err(|error| format!("{}: {error}", dir.join(FILE).display()))?;
    Ok(Some(catalog))
}

/// Puts what the catalog lists into `packs`: a listed pack that is not
/// installed, to download; an installed sealed pack the catalog has a later
/// version of, to update. A pack installed as a folder (a working copy) is
/// left as it is.
pub fn merge(root: &Path, packs: &mut Vec<Pack>, problems: &mut Vec<String>) {
    let Some(catalog) = cached(root) else {
        return;
    };
    let dir = installed_dir(root).join(DIR);
    for listed in catalog.packs {
        if let Some(pack) = packs.iter_mut().find(|pack| pack.manifest.id == listed.id) {
            if pack.sealed.is_some() && later(&listed.version, &pack.manifest.version) {
                let update = pack_file(root, &listed.id)
                    .metadata()
                    .ok()
                    .and_then(|meta| {
                        listed.updates.iter().find(|update| {
                            update.from_version == pack.manifest.version
                                && update.from_size == meta.len()
                        })
                    })
                    .map(|update| update.size);
                pack.state = State::Fetch {
                    bytes: update.unwrap_or(listed.size),
                };
                pack.catalog = Some(listed);
            }
            continue;
        }
        let folder = dir.join(&listed.id);
        match std::fs::read_to_string(folder.join(MANIFEST))
            .map_err(|error| error.to_string())
            .and_then(|text| parse(&text))
        {
            Ok(manifest) => packs.push(Pack {
                manifest,
                origin: Origin::Installed,
                state: State::Fetch { bytes: listed.size },
                reduced_to: None,
                dir: folder,
                folder: format!("{DIR}/{}", listed.id),
                sealed: None,
                catalog: Some(listed),
            }),
            Err(error) => problems.push(format!("the catalog's `{}`: {error}", listed.id)),
        }
    }
}

/// Where an installed sealed pack lies.
pub fn pack_file(root: &Path, id: &str) -> PathBuf {
    installed_dir(root).join(format!("{id}.{}", crate::pak::EXTENSION))
}

/// Downloads a listed pack, or the update from the version installed, checks
/// it and puts the pack in place. Returns the pack's file.
pub fn install(
    listed: &Listed,
    root: &Path,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, String> {
    let url = url().ok_or("no catalog address (BRT_CATALOG_URL)")?;
    let target = pack_file(root, &listed.id);
    let fetch = installed_dir(root).join(crate::install::FETCH_DIR);
    std::fs::create_dir_all(&fetch).map_err(|error| format!("{}: {error}", fetch.display()))?;
    let mut report = |stage: Stage, done: u64, total: u64| {
        progress(Progress {
            source: 1,
            sources: 1,
            stage,
            done,
            total,
        })
    };
    // The update, when the installed pack is the version it is from.
    let installed = sealed::open_public(&target).ok();
    let size = target.metadata().map_or(0, |meta| meta.len());
    let update = installed.as_ref().and_then(|public| {
        listed
            .updates
            .iter()
            .find(|update| update.from_version == public.manifest.version && update.from_size == size)
    });
    if let Some(update) = update {
        let part = fetch.join(format!("{}-{}-{}.{}", listed.id, update.from_version, listed.version, patch::EXTENSION));
        crate::install::download(&resolve(&url, &update.url), &part, update.size, &mut report)?;
        check(&part, update.size, &update.sha256, &mut report)?;
        let applied = patch::apply(&target, &part, &target);
        let _ = std::fs::remove_file(&part);
        if applied.is_ok() {
            return Ok(target);
        }
        // An update that does not apply: the whole pack instead.
    }
    let part = fetch.join(format!("{}-{}.{}.part", listed.id, listed.version, crate::pak::EXTENSION));
    crate::install::download(&resolve(&url, &listed.url), &part, listed.size, &mut report)?;
    if let Err(error) = check(&part, listed.size, &listed.sha256, &mut report) {
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    sealed::replace(&part, &target)?;
    Ok(target)
}

/// Checks a download's size and SHA-256.
fn check(
    path: &Path,
    size: u64,
    sha256: &str,
    report: &mut dyn FnMut(Stage, u64, u64),
) -> Result<(), String> {
    let have = path.metadata().map_or(0, |meta| meta.len());
    if have != size {
        return Err(format!("{}: {have} bytes, and {size} are listed", path.display()));
    }
    report(Stage::Verifying, 0, size);
    if sealed::sha256_of_file(path)? != sha256 {
        let _ = std::fs::remove_file(path);
        return Err(format!("{}: not the file the catalog lists", path.display()));
    }
    report(Stage::Verifying, size, size);
    Ok(())
}

/// What [`publish`] did with one pack.
#[derive(Clone, Debug)]
pub struct Published {
    pub id: String,
    pub version: String,
    /// `sealed`, `updated` (sealed again, with an update from the version
    /// before), `kept` (nothing changed) or `resealed` (moved to the current
    /// key generation).
    pub what: &'static str,
    pub written: Option<sealed::SealedWritten>,
    pub update_size: Option<u64>,
}

/// Publishes the pack folders of `[publish] packs` (or only `only`) into
/// `[publish] out`: each prepared (its scene textures made for the GPU,
/// `prepare.rs`, in `out/.prepared/<id>`) and sealed, or sealed again from its last publication
/// (copying what did not change, with an update from that version), and a
/// new catalog signed. A pack that did not change keeps its publication; one
/// that changed without a new version number gets the next one, written
/// into its manifest.
pub fn publish(
    config: &Path,
    only: &[String],
    progress: &mut dyn FnMut(&str),
) -> Result<Vec<Published>, String> {
    let publisher = crate::publisher::Publisher::load(config)?;
    let base = config.parent().unwrap_or(Path::new("."));
    let packs_dir = base.join(&publisher.publish.packs);
    let out = base.join(&publisher.publish.out);
    std::fs::create_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    let signer = publisher.signer()?;
    let public = publisher.public_key()?;
    let own = *signer.verifying_key().as_bytes();
    let generation = publisher.generation();
    let current_key = publisher.distribution(generation)?;

    let previous = std::fs::read(out.join(FILE))
        .ok()
        .map(|bytes| verify(&bytes, false))
        .transpose()?
        .filter(|catalog| catalog.publisher == public);
    let mut listed: Vec<Listed> = previous.as_ref().map(|c| c.packs.clone()).unwrap_or_default();

    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&packs_dir)
        .map_err(|error| format!("{}: {error}", packs_dir.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.join(MANIFEST).is_file())
        .collect();
    dirs.sort();
    let mut done = Vec::new();
    for dir in dirs {
        let text = std::fs::read_to_string(dir.join(MANIFEST))
            .map_err(|error| format!("{}: {error}", dir.display()))?;
        let manifest = parse(&text).map_err(|error| format!("{}: {error}", dir.display()))?;
        if !only.is_empty() && !only.contains(&manifest.id) {
            continue;
        }
        progress(&format!("{}:", manifest.id));
        let id = manifest.id.clone();
        let cache_path = out.join(".cache").join(format!("{id}.json"));
        std::fs::create_dir_all(cache_path.parent().unwrap_or(&out))
            .map_err(|error| error.to_string())?;
        let mut cache = sealed::HashCache::load(&cache_path);
        let before = listed.iter().find(|pack| pack.id == id).cloned();
        let previous_pak = before.as_ref().map(|pack| {
            out.join(publisher.publish.addresses(&id, &pack.version).folder)
                .join(format!("{id}.{}", crate::pak::EXTENSION))
        });
        let previous_open = match &previous_pak {
            Some(path) if path.is_file() => {
                let public_view = sealed::open_public(path)?;
                let generation_of = publisher
                    .generation_of(&public_view.key_id)
                    .ok_or_else(|| format!("{}: sealed under another publisher's key", path.display()))?;
                let key = publisher.distribution(generation_of)?;
                // The publisher's own packs: trusted whatever this build trusts.
                Some(sealed::mount_as(path, std::slice::from_ref(&key), &[own])?)
            }
            _ => None,
        };

        // The pack as players get it: its scene textures prepared for the GPU
        // (prepare.rs), made again only where the authored pack changed. This
        // copy, not the authored folder, is what is compared and sealed.
        let stage = out.join(".prepared").join(&id);
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 4).max(2));
        let prepared = crate::prepare::prepare(
            &dir,
            &stage,
            &out.join(".cache").join(format!("{id}-prepare.json")),
            threads,
            &|finished, total| {
                if finished == total || finished.is_multiple_of(25) {
                    eprintln!("  textures {finished} of {total}");
                }
            },
        )?;
        progress(&format!(
            "  textures: {} prepared, {} encoded now, {} kept",
            prepared.textures, prepared.encoded, prepared.kept
        ));

        // Did anything change? The manifest, or any file's content.
        let mut changed = previous_open
            .as_ref()
            .is_none_or(|open| open.public.manifest_text != text);
        if !changed && let Some(open) = &previous_open {
            let files = sealed::files_of(&stage)?;
            changed = files.len() != open.entries().len();
            for file in &files {
                if changed {
                    break;
                }
                let sha = cache.sha256(&stage.join(file))?;
                changed = open.entries().get(file).is_none_or(|entry| entry.sha256 != sha);
            }
        }
        let stale = previous_open
            .as_ref()
            .and_then(|open| open.generation())
            .is_some_and(|generation| publisher.stale(generation));
        if !changed && !stale {
            cache.save(&cache_path)?;
            // Its addresses as the configuration has them now (the packs may
            // have moved to another host).
            if let Some(entry) = listed.iter_mut().find(|pack| pack.id == id) {
                readdress(entry, &publisher.publish);
            }
            done.push(Published {
                id,
                version: manifest.version,
                what: "kept",
                written: None,
                update_size: None,
            });
            continue;
        }

        // A new version: the manifest's, or the next one after the last published.
        let mut version = manifest.version.clone();
        let mut text = text;
        if let Some(before) = &before
            && !later(&version, &before.version)
        {
            version = next_version(&before.version);
            text = with_version(&text, &version)?;
            std::fs::write(dir.join(MANIFEST), &text)
                .map_err(|error| format!("{}: {error}", dir.display()))?;
            std::fs::write(stage.join(MANIFEST), &text)
                .map_err(|error| format!("{}: {error}", stage.display()))?;
            progress(&format!("  version {} -> {version} (written into its manifest)", manifest.version));
        }
        let manifest = parse(&text)?;
        let addresses = publisher.publish.addresses(&id, &version);
        let folder = out.join(&addresses.folder);
        let pak = folder.join(format!("{id}.{}", crate::pak::EXTENSION));
        let written = sealed::seal(
            &stage,
            &pak,
            &signer,
            &current_key,
            previous_open.as_ref(),
            &mut cache,
            &mut |file| progress(&format!("  {file}")),
        )?;
        cache.save(&cache_path)?;
        // What a menu shows before the download.
        std::fs::write(folder.join(MANIFEST), &text).map_err(|error| error.to_string())?;
        let mut pictures = Vec::new();
        for picture in manifest.card.iter().chain(manifest.page.picture.iter()) {
            if dir.join(picture).is_file() && !pictures.contains(picture) {
                let to = folder.join(picture);
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                std::fs::copy(dir.join(picture), &to).map_err(|error| format!("{picture}: {error}"))?;
                pictures.push(picture.clone());
            }
        }
        // The update from the version before.
        let mut updates = Vec::new();
        let mut update_size = None;
        if let (Some(before), Some(open)) = (&before, &previous_open) {
            let new_open = sealed::mount_as(&pak, std::slice::from_ref(&current_key), &[own])?;
            // Beside the sealed file: one release holds both.
            let name = format!("{id}-{}-{version}.{}", before.version, patch::EXTENSION);
            let local = folder.join(&name);
            let made = patch::make(open, &new_open, &local)?;
            update_size = Some(made.size);
            updates.push(Update {
                from_version: before.version.clone(),
                from_size: before.size,
                sha256: sealed::sha256_of_file(&local)?,
                size: made.size,
                url: format!("{}/{name}", addresses.release),
            });
        }
        let entry = Listed {
            id: id.clone(),
            name: manifest.name.clone(),
            version: version.clone(),
            url: addresses.pak.clone(),
            size: written.sealed,
            sha256: sealed::sha256_of_file(&pak)?,
            manifest_url: addresses.manifest.clone(),
            pictures,
            updates,
        };
        // The version before is no longer served: its update is.
        drop(previous_open);
        if let Some(before) = &before
            && before.version != version
        {
            let _ = std::fs::remove_dir_all(out.join(publisher.publish.addresses(&id, &before.version).folder));
        }
        listed.retain(|pack| pack.id != id);
        listed.push(entry);
        done.push(Published {
            id,
            version,
            what: match (&before, changed) {
                (None, _) => "sealed",
                (Some(_), true) => "updated",
                (Some(_), false) => "resealed",
            },
            written: Some(written),
            update_size,
        });
    }
    listed.sort_by(|a, b| a.id.cmp(&b.id));
    let catalog = Catalog {
        format: FORMAT,
        publisher: public,
        sequence: previous.map_or(1, |catalog| catalog.sequence + 1),
        generated: crate::publisher::today_text(),
        packs: listed,
    };
    let bytes = sign(&catalog, &signer)?;
    std::fs::write(out.join(FILE), bytes).map_err(|error| format!("{}: {error}", out.display()))?;
    Ok(done)
}

/// A listed pack's addresses, as `publish` serves them now.
fn readdress(entry: &mut Listed, publish: &crate::publisher::Publish) {
    let addresses = publish.addresses(&entry.id, &entry.version);
    entry.url = addresses.pak;
    entry.manifest_url = addresses.manifest;
    for update in &mut entry.updates {
        update.url = format!(
            "{}/{}-{}-{}.{}",
            addresses.release,
            entry.id,
            update.from_version,
            entry.version,
            patch::EXTENSION
        );
    }
}

/// `1.2.3` -> `1.2.4`; anything else gets `.1` after it.
fn next_version(version: &str) -> String {
    let mut parts: Vec<u64> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<Vec<u64>>>()
        .unwrap_or_default();
    if parts.is_empty() {
        return format!("{version}.1");
    }
    if let Some(last) = parts.last_mut() {
        *last += 1;
    }
    parts.iter().map(u64::to_string).collect::<Vec<_>>().join(".")
}

/// The manifest's text with its `version` replaced.
fn with_version(text: &str, version: &str) -> Result<String, String> {
    let mut done = false;
    // Only a top-level `version`: one under a table is that table's.
    let mut in_table = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        in_table = in_table || trimmed.starts_with('[');
        if !done
            && !in_table
            && trimmed.starts_with("version")
            && trimmed["version".len()..].trim_start().starts_with('=')
        {
            let ending = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            out.push_str(&format!("version = \"{version}\"{ending}"));
            done = true;
        } else {
            out.push_str(line);
        }
    }
    if !done {
        return Err("the manifest has no version line".into());
    }
    parse(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sealed::tests::folder;

    #[test]
    fn versions_move_on() {
        assert_eq!(next_version("0.1.0"), "0.1.1");
        assert_eq!(next_version("2"), "3");
        let text = "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"0.1.0\"\nlicense = \"x\"\n\n\
                    [[file]]\npath = \"a.glb\"\n";
        let moved = with_version(text, "0.1.1").unwrap();
        assert!(moved.contains("version = \"0.1.1\"") && moved.contains("path = \"a.glb\""));
    }

    #[test]
    fn a_catalog_holds_only_as_signed() {
        let (secret, public) = sealed::generate_signer().unwrap();
        let signer = sealed::signer_from_hex(&secret).unwrap();
        let catalog = Catalog {
            format: FORMAT,
            publisher: public.clone(),
            sequence: 3,
            generated: "2026-12-15".into(),
            packs: vec![Listed {
                id: "small".into(),
                name: "Small".into(),
                version: "1.0.0".into(),
                url: "packs/small/1.0.0/small.pak".into(),
                size: 10,
                sha256: "00".into(),
                manifest_url: "packs/small/1.0.0/pack.toml".into(),
                pictures: vec!["card.jpg".into()],
                updates: Vec::new(),
            }],
        };
        let bytes = sign(&catalog, &signer).unwrap();
        assert_eq!(verify(&bytes, false).unwrap(), catalog);
        // Not trusted until this machine trusts the publisher.
        assert!(verify(&bytes, true).is_err());
        // Changed after it was signed: refused.
        let text = String::from_utf8(bytes).unwrap().replace("1.0.0", "9.0.0");
        assert!(verify(text.as_bytes(), false).is_err());
        assert_eq!(
            resolve("file:///C:/cdn/catalog.json", "packs/a.pak"),
            "file:///C:/cdn/packs/a.pak"
        );
    }

    /// The whole path: publish, list, download, change, publish again,
    /// update by the patch.
    #[test]
    fn a_published_pack_downloads_and_updates() {
        let root = folder("catalog");
        let work = root.join("work");
        let pack_dir = crate::sealed::tests::a_pack(&work, "0.1.0");
        std::fs::write(pack_dir.join("textures/big.png"), vec![5u8; 300_000]).unwrap();
        // The publisher's configuration, with everything under `root`.
        let mut publisher = crate::publisher::Publisher::generate("test").unwrap();
        publisher.publish.packs = "work".into();
        publisher.publish.out = "cdn".into();
        let config = root.join("brt-publisher.toml");
        std::fs::write(&config, publisher.text().unwrap()).unwrap();
        let first = publish(&config, &[], &mut |_| {}).unwrap();
        assert_eq!(first[0].what, "sealed");

        // A player's machine: this build trusts the publisher and has its key.
        let player = root.join("player");
        std::fs::create_dir_all(player.join("packs")).unwrap();
        let url = format!("file:///{}", root.join("cdn").join(FILE).display()).replace('\\', "/");
        // SAFETY: this test is the only one that sets these.
        unsafe {
            std::env::set_var("BRT_CATALOG_URL", &url);
            std::env::set_var(
                "BRT_TRUSTED_SIGNERS",
                format!("{},{}", std::env::var("BRT_TRUSTED_SIGNERS").unwrap_or_default(), publisher.public_key().unwrap()),
            );
            std::env::set_var("BRT_SEAL_KEY", publisher.distribution(publisher.generation()).unwrap().text());
        }
        let catalog = refresh(&player).unwrap().unwrap();
        assert_eq!(catalog.packs[0].version, "0.1.0");
        let mut packs = Vec::new();
        merge(&player, &mut packs, &mut Vec::new());
        assert!(matches!(packs[0].state, State::Fetch { .. }));
        let listed = packs[0].catalog.clone().unwrap();
        let file = install(&listed, &player, &mut |_| {}).unwrap();
        let installed = crate::read(&file, Origin::Installed).unwrap();
        assert_eq!(installed.sealed.as_ref().unwrap().read("textures/big.png").unwrap(), vec![5u8; 300_000]);

        // Nothing changed: kept as it was.
        assert_eq!(publish(&config, &[], &mut |_| {}).unwrap()[0].what, "kept");
        // A file changes: a new version (written into the manifest) and an update.
        std::fs::write(pack_dir.join("scene.glb"), b"a new scene".repeat(30)).unwrap();
        let second = publish(&config, &[], &mut |_| {}).unwrap();
        assert_eq!((second[0].what, second[0].version.as_str()), ("updated", "0.1.1"));
        assert!(second[0].update_size.unwrap() < 20_000);
        assert!(std::fs::read_to_string(pack_dir.join(MANIFEST)).unwrap().contains("0.1.1"));

        // The player's machine sees the update, and takes it by the patch.
        let catalog = refresh(&player).unwrap().unwrap();
        assert_eq!(catalog.sequence, 3);
        let mut packs = vec![installed];
        merge(&player, &mut packs, &mut Vec::new());
        let State::Fetch { bytes } = packs[0].state else { panic!("no update") };
        assert!(bytes < 20_000, "{bytes}");
        let listed = packs[0].catalog.clone().unwrap();
        let file = install(&listed, &player, &mut |_| {}).unwrap();
        let updated = crate::read(&file, Origin::Installed).unwrap();
        assert_eq!(updated.manifest.version, "0.1.1");
        assert_eq!(updated.sealed.as_ref().unwrap().read("scene.glb").unwrap(), b"a new scene".repeat(30));
        unsafe {
            std::env::remove_var("BRT_CATALOG_URL");
            std::env::remove_var("BRT_SEAL_KEY");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
