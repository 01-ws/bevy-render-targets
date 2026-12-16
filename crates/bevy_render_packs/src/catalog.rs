//! Where a publisher's official packs are: a **catalog** of the demos, and
//! each demo's own **releases**.
//!
//! The catalog is a global record: which demos the publisher has, their
//! names, and where each one's releases are listed. It changes only when a
//! demo is added, renamed or removed. A demo's releases are its own file,
//! beside its manifest: every version still released, what each needs of the
//! build that opens it ([`READS`]), its sealed file, size and SHA-256, its menu
//! entry, and its updates. Releasing a demo writes that demo's file and
//! nothing else, so demos are released one at a time.
//!
//! Both are signed by the publisher, and both count up (`sequence`), so an
//! older file is not taken for a newer one. Each file's name carries its
//! format: a build reads the names of the formats it knows, so a later format
//! is a new file that older builds never meet (the first catalog, format 1,
//! `catalog.json`, stays as the builds that read it last saw it).
//!
//! What [`publish`] writes (`[publish] out`), served as it is from a CDN:
//!
//! ```text
//! catalog-v2.json                              the catalog: {"body": <JSON text>, "signature": <hex>}
//! packs/<id>/releases-v1.json                  the demo's releases, signed the same way
//! packs/<id>/<version>/<id>.pak                a sealed pack
//! packs/<id>/<version>/<id>-<from>-<to>.brtpatch   the update from the version before
//! packs/<id>/<version>/pack.toml, card, ...    what a menu shows before it is downloaded
//! ```
//!
//! Released on GitHub (`[publish] github`), each demo's folder `<id>/` holds
//! its manifest, pictures and `releases-v1.json`; its sealed file and update
//! are the assets of the release `<id>-v<version>`; the catalog is
//! `catalog-v2.json` at the top (`scripts/release_packs.ps1`).
//!
//! On a player's machine, in the folder of installed packs:
//!
//! ```text
//! .catalog/catalog-v2.json                     the last catalog that held
//! .catalog/<id>.releases-v1.json               the last releases of a demo that held
//! .catalog/<id>/pack.toml, card, ...           the menu entry of the release this build takes
//! <id>.pak                                     an installed pack
//! .fetch/                                      downloads until they are checked
//! ```
//!
//! [`refresh`] fetches the catalog and each demo's releases when the
//! application starts, and takes, for each demo, the latest release this
//! build can open ([`choose`]); [`merge`] puts a demo that is not installed,
//! or is installed in an earlier version, in the menu to download
//! ([`crate::State::Fetch`]); [`install`] downloads it, or the update when the
//! installed version has one, checks it, and puts it in place.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::install::{Progress, Stage};
use crate::sealed::{self, from_hex, hex};
use crate::{MANIFEST, Origin, Pack, State, installed_dir, later, parse, patch};

/// The folder, in the folder of installed packs, the catalog is kept in.
pub const DIR: &str = ".catalog";
/// The catalog's file name: format 2.
pub const FILE: &str = "catalog-v2.json";
const FORMAT: u32 = 2;
/// A demo's releases, beside its manifest: format 1.
pub const RELEASES: &str = "releases-v1.json";
const RELEASES_FORMAT: u32 = 1;
/// The first catalog's file (format 1: every pack's one version in it). Left
/// as it was for the builds that read it; [`publish`] reads it once, to carry
/// what it listed into each demo's releases.
pub const FILE_V1: &str = "catalog.json";

/// What a pack can need of the build that opens it.
pub mod needs {
    /// Sealed, format 3 (`sealed.rs`).
    pub const SEALED_3: &str = "sealed-3";
    /// Its index keeps each image's size (sealed by a build that writes
    /// them; builds before that refuse an index with them).
    pub const IMAGE_SIZES: &str = "index-image-sizes";
    /// Textures prepared at publication (Basis Universal UASTC, `prepare.rs`).
    pub const BASIS_UASTC: &str = "basis-uastc";
}

/// What this build opens. A release that needs anything else is left for a
/// later build, and the latest one this build opens is offered instead.
pub const READS: &[&str] = &[needs::SEALED_3, needs::IMAGE_SIZES, needs::BASIS_UASTC];

/// The catalog: the publisher's demos.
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
    pub demos: Vec<Demo>,
}

/// One demo the catalog lists.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Demo {
    pub id: String,
    pub name: String,
    /// Its releases' file, relative to the catalog's address.
    pub releases: String,
}

/// A demo's releases.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Releases {
    pub format: u32,
    /// The publisher's public key, in hex: the catalog's.
    pub publisher: String,
    pub id: String,
    /// Counts up with every change to this demo's releases.
    pub sequence: u64,
    /// Every version still released, the latest first.
    pub releases: Vec<Release>,
}

/// One released version of a demo. Addresses are relative to the releases'
/// file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub version: String,
    /// `YYYY-MM-DD`.
    pub published: String,
    /// What the build that opens it must read ([`needs`]).
    pub needs: Vec<String>,
    /// The sealed pack: its address, size and SHA-256.
    pub url: String,
    pub size: u64,
    pub sha256: String,
    /// What a menu shows before the pack is downloaded: its manifest and the
    /// pictures it names, beside it.
    pub manifest_url: String,
    #[serde(default)]
    pub pictures: Vec<String>,
    /// Updates to this version.
    #[serde(default)]
    pub updates: Vec<Update>,
}

/// The first catalog (format 1), as [`FILE_V1`] holds it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CatalogV1 {
    pub format: u32,
    pub publisher: String,
    pub sequence: u64,
    pub generated: String,
    pub packs: Vec<Listed>,
}

/// A demo as this build takes it: the release [`choose`] took, with its
/// addresses whole. What the menu and [`install`] work from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub manifest_url: String,
    #[serde(default)]
    pub pictures: Vec<String>,
    #[serde(default)]
    pub updates: Vec<Update>,
}

/// An update to a release from an earlier version ([`crate::patch`]).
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

/// `value` as its file: signed by `signer`.
fn sign_value<T: Serialize>(value: &T, signer: &SigningKey) -> Result<Vec<u8>, String> {
    let body = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let signature = signer.sign(body.as_bytes());
    serde_json::to_vec_pretty(&Signed {
        body,
        signature: hex(&signature.to_bytes()),
    })
    .map_err(|error| error.to_string())
}

/// A signed file's value, if `publisher` (hex) signed it. `trusted`: also that
/// this machine trusts that publisher ([`sealed::trusted_signers`]).
fn open_value<T: DeserializeOwned>(
    bytes: &[u8],
    what: &str,
    publisher_of: impl Fn(&T) -> &str,
    trusted: bool,
) -> Result<T, String> {
    let signed: Signed = serde_json::from_slice(bytes).map_err(|error| format!("not {what}: {error}"))?;
    let value: T = serde_json::from_str(&signed.body).map_err(|error| format!("not {what}: {error}"))?;
    let publisher_hex = publisher_of(&value).to_string();
    let publisher = from_hex::<32>(&publisher_hex).ok_or_else(|| format!("{what}: its publisher is not a key"))?;
    let signature =
        from_hex::<64>(&signed.signature).ok_or_else(|| format!("{what}: its signature is not hex"))?;
    let holds = VerifyingKey::from_bytes(&publisher)
        .map(|key| {
            key.verify(signed.body.as_bytes(), &Signature::from_bytes(&signature))
                .is_ok()
        })
        .unwrap_or(false);
    if !holds {
        return Err(format!("{what}: its signature does not hold"));
    }
    if trusted && !sealed::trusted_signers().contains(&publisher) {
        return Err(format!("{what} is signed by {publisher_hex}, whom this build does not trust"));
    }
    Ok(value)
}

/// An address in a catalog or releases file: whole, or a path inside.
fn fine_address(path: &str) -> bool {
    path.contains("://") || crate::safe_relative(path)
}

fn fine_id(id: &str) -> bool {
    crate::safe_relative(id) && !id.contains('/')
}

/// The catalog as its file: signed by `signer`.
pub fn sign(catalog: &Catalog, signer: &SigningKey) -> Result<Vec<u8>, String> {
    sign_value(catalog, signer)
}

/// A catalog file's catalog, if its signature holds. `trusted`: also that its
/// publisher is one this machine trusts.
pub fn verify(bytes: &[u8], trusted: bool) -> Result<Catalog, String> {
    let catalog: Catalog = open_value(bytes, "a catalog", |catalog: &Catalog| &catalog.publisher, trusted)?;
    if catalog.format != FORMAT {
        return Err(format!("a catalog of format {}, this build reads {FORMAT}", catalog.format));
    }
    for demo in &catalog.demos {
        if !fine_id(&demo.id) || !fine_address(&demo.releases) {
            return Err(format!("the catalog's entry for `{}` is not well formed", demo.id));
        }
    }
    Ok(catalog)
}

/// A demo's releases as their file: signed by `signer`.
pub fn sign_releases(releases: &Releases, signer: &SigningKey) -> Result<Vec<u8>, String> {
    sign_value(releases, signer)
}

/// A releases file's releases of demo `id`, if signed by `publisher` (hex).
pub fn verify_releases(bytes: &[u8], id: &str, publisher: &str, trusted: bool) -> Result<Releases, String> {
    let what = format!("the releases of `{id}`");
    let releases: Releases = open_value(bytes, &what, |releases: &Releases| &releases.publisher, trusted)?;
    if releases.format != RELEASES_FORMAT {
        return Err(format!("{what}: format {}, this build reads {RELEASES_FORMAT}", releases.format));
    }
    if releases.publisher != publisher {
        return Err(format!("{what}: signed by another publisher than the catalog"));
    }
    if releases.id != id {
        return Err(format!("{what}: the file is `{}`'s", releases.id));
    }
    for release in &releases.releases {
        if !fine_address(&release.url)
            || !fine_address(&release.manifest_url)
            || release.pictures.iter().any(|picture| !crate::safe_relative(picture))
            || release.updates.iter().any(|update| !fine_address(&update.url))
        {
            return Err(format!("{what}: {} is not well formed", release.version));
        }
    }
    Ok(releases)
}

/// The first catalog's file (format 1), if its signature holds.
pub fn verify_v1(bytes: &[u8]) -> Result<CatalogV1, String> {
    let catalog: CatalogV1 = open_value(bytes, "a catalog", |catalog: &CatalogV1| &catalog.publisher, false)?;
    if catalog.format != 1 {
        return Err(format!("a catalog of format {}, not 1", catalog.format));
    }
    Ok(catalog)
}

/// The latest release a build that reads `reads` opens: one that needs
/// nothing else.
pub fn choose<'a>(releases: &'a Releases, reads: &[&str]) -> Option<&'a Release> {
    releases
        .releases
        .iter()
        .filter(|release| release.needs.iter().all(|need| reads.contains(&need.as_str())))
        .fold(None, |best: Option<&Release>, release| match best {
            Some(best) if !later(&release.version, &best.version) => Some(best),
            _ => Some(release),
        })
}

/// `release` of demo `demo` as this build takes it, its addresses whole
/// (resolved against its releases' address `at`).
fn listed(demo: &Demo, release: &Release, at: &str) -> Listed {
    Listed {
        id: demo.id.clone(),
        name: demo.name.clone(),
        version: release.version.clone(),
        url: resolve(at, &release.url),
        size: release.size,
        sha256: release.sha256.clone(),
        manifest_url: resolve(at, &release.manifest_url),
        pictures: release.pictures.clone(),
        updates: release
            .updates
            .iter()
            .map(|update| Update {
                url: resolve(at, &update.url),
                ..update.clone()
            })
            .collect(),
    }
}

/// Where the catalog is: `BRT_CATALOG_URL`, else the address this build was
/// made with ([`sealed::built_catalog_url`]).
pub fn url() -> Option<String> {
    std::env::var("BRT_CATALOG_URL")
        .ok()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| sealed::built_catalog_url().map(str::to_string))
}

/// `relative` resolved against the address `base` (of a file).
pub fn resolve(base: &str, relative: &str) -> String {
    if relative.contains("://") {
        return relative.to_string();
    }
    let folder = base.rsplit_once('/').map_or(base, |(folder, _)| folder);
    format!("{folder}/{relative}")
}

/// Fetches a small file (a catalog, releases, a manifest, a picture) with curl.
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
        Err(format!("{url}: {}", String::from_utf8_lossy(&output.stderr).trim()))
    }
}

/// Where a demo's releases are kept on this machine.
fn kept_releases(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.{RELEASES}"))
}

/// The catalog this machine last fetched and held.
pub fn cached_catalog(root: &Path) -> Option<Catalog> {
    let bytes = std::fs::read(installed_dir(root).join(DIR).join(FILE)).ok()?;
    verify(&bytes, true).ok()
}

/// What this machine last fetched: for each demo of the catalog, the latest
/// release this build opens.
pub fn cached(root: &Path) -> Option<Vec<Listed>> {
    let catalog = cached_catalog(root)?;
    let dir = installed_dir(root).join(DIR);
    let base = url().unwrap_or_default();
    Some(
        catalog
            .demos
            .iter()
            .filter_map(|demo| {
                let bytes = std::fs::read(kept_releases(&dir, &demo.id)).ok()?;
                let releases = verify_releases(&bytes, &demo.id, &catalog.publisher, true).ok()?;
                let release = choose(&releases, READS)?;
                Some(listed(demo, release, &resolve(&base, &demo.releases)))
            })
            .collect(),
    )
}

/// Fetches a signed file to `kept` if it holds (`open`) and is not older than
/// the one kept there; the kept one when the fetch fails.
fn refresh_file<T>(
    url: &str,
    kept: &Path,
    open: impl Fn(&[u8]) -> Result<T, String>,
    sequence: impl Fn(&T) -> u64,
) -> Result<T, String> {
    let fresh = kept.with_extension("new");
    let before = std::fs::read(kept).ok().and_then(|bytes| open(&bytes).ok());
    let fetched = fetch_small(url, &fresh).and_then(|()| {
        let bytes = std::fs::read(&fresh).map_err(|error| error.to_string())?;
        open(&bytes).map(|value| (value, bytes))
    });
    let _ = std::fs::remove_file(&fresh);
    match (fetched, before) {
        (Ok((value, _)), Some(before)) if sequence(&before) > sequence(&value) => {
            bevy::log::warn!("{url}: older than the one this machine has; kept that one");
            Ok(before)
        }
        (Ok((value, bytes)), _) => {
            std::fs::write(kept, &bytes).map_err(|error| format!("{}: {error}", kept.display()))?;
            Ok(value)
        }
        (Err(error), Some(before)) => {
            bevy::log::warn!("{error}; using the one from before");
            Ok(before)
        }
        (Err(error), None) => Err(error),
    }
}

/// Fetches the catalog ([`url`]) and each demo's releases, keeping each that
/// holds and is not older than the one kept, and the menu entry of the
/// release this build takes. Returns what this build takes ([`cached`]), or
/// `None` when there is no catalog at all.
pub fn refresh(root: &Path) -> Result<Option<Vec<Listed>>, String> {
    let Some(url) = url() else {
        return Ok(cached(root));
    };
    let dir = installed_dir(root).join(DIR);
    std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let catalog = refresh_file(&url, &dir.join(FILE), |bytes| verify(bytes, true), |catalog| catalog.sequence)?;
    let mut problems = Vec::new();
    for demo in &catalog.demos {
        let at = resolve(&url, &demo.releases);
        let releases = match refresh_file(
            &at,
            &kept_releases(&dir, &demo.id),
            |bytes| verify_releases(bytes, &demo.id, &catalog.publisher, true),
            |releases| releases.sequence,
        ) {
            Ok(releases) => releases,
            Err(error) => {
                problems.push(error);
                continue;
            }
        };
        let Some(release) = choose(&releases, READS) else {
            continue;
        };
        let taken = listed(demo, release, &at);
        let entry = dir.join(&demo.id);
        let manifest = entry.join(MANIFEST);
        let current = std::fs::read_to_string(&manifest)
            .ok()
            .and_then(|text| parse(&text).ok())
            .is_some_and(|manifest| manifest.version == taken.version);
        if current {
            continue;
        }
        let _ = std::fs::remove_dir_all(&entry);
        if let Err(error) = fetch_small(&taken.manifest_url, &manifest).and_then(|()| {
            taken
                .pictures
                .iter()
                .try_for_each(|picture| fetch_small(&resolve(&taken.manifest_url, picture), &entry.join(picture)))
        }) {
            problems.push(error);
        }
    }
    for problem in &problems {
        bevy::log::warn!("the pack catalog: {problem}");
    }
    Ok(cached(root))
}

/// Puts what the catalog lists into `packs`: a demo that is not installed,
/// to download; an installed sealed pack the catalog has a later version of
/// (that this build opens), to update. A pack installed as a folder (a
/// working copy) is left as it is.
pub fn merge(root: &Path, packs: &mut Vec<Pack>, problems: &mut Vec<String>) {
    let Some(listed) = cached(root) else {
        return;
    };
    let dir = installed_dir(root).join(DIR);
    for listed in listed {
        if let Some(pack) = packs.iter_mut().find(|pack| pack.manifest.id == listed.id) {
            if pack.sealed.is_some() && later(&listed.version, &pack.manifest.version) {
                let update = pack_file(root, &listed.id)
                    .metadata()
                    .ok()
                    .and_then(|meta| {
                        listed.updates.iter().find(|update| {
                            update.from_version == pack.manifest.version && update.from_size == meta.len()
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

/// Downloads a listed demo, or the update from the version installed, checks
/// it and puts the pack in place. Returns the pack's file.
pub fn install(listed: &Listed, root: &Path, progress: &mut dyn FnMut(Progress)) -> Result<PathBuf, String> {
    let base = url().unwrap_or_default();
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
        let part = fetch.join(format!(
            "{}-{}-{}.{}",
            listed.id,
            update.from_version,
            listed.version,
            patch::EXTENSION
        ));
        crate::install::download(&resolve(&base, &update.url), &part, update.size, &mut report)?;
        check(&part, update.size, &update.sha256, &mut report)?;
        let applied = patch::apply(&target, &part, &target);
        let _ = std::fs::remove_file(&part);
        if applied.is_ok() {
            return Ok(target);
        }
        // An update that does not apply: the whole pack instead.
    }
    let part = fetch.join(format!("{}-{}.{}.part", listed.id, listed.version, crate::pak::EXTENSION));
    crate::install::download(&resolve(&base, &listed.url), &part, listed.size, &mut report)?;
    if let Err(error) = check(&part, listed.size, &listed.sha256, &mut report) {
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    sealed::replace(&part, &target)?;
    Ok(target)
}

/// Checks a download's size and SHA-256.
fn check(path: &Path, size: u64, sha256: &str, report: &mut dyn FnMut(Stage, u64, u64)) -> Result<(), String> {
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

/// A demo's releases' file in the publication's output, and its address
/// relative to the catalog's.
fn releases_paths(publish: &crate::publisher::Publish, id: &str) -> (String, String) {
    let in_out = format!("packs/{id}/{RELEASES}");
    let address = if publish.github.is_empty() {
        in_out.clone()
    } else {
        format!("{id}/{RELEASES}")
    };
    (in_out, address)
}

/// What the first catalog (format 1) listed of a demo, as its first release:
/// sealed before image sizes and prepared textures, so it needs only the
/// sealed format. Its addresses as a releases' file names them.
fn release_from_v1(entry: &Listed, published: &str, publish: &crate::publisher::Publish) -> Release {
    let addresses = publish.addresses(&entry.id, &entry.version);
    let pak = format!("{}.{}", entry.id, crate::pak::EXTENSION);
    Release {
        version: entry.version.clone(),
        published: published.to_string(),
        needs: vec![needs::SEALED_3.to_string()],
        url: release_address(publish, &addresses, &pak),
        size: entry.size,
        sha256: entry.sha256.clone(),
        manifest_url: if publish.github.is_empty() {
            release_address(publish, &addresses, MANIFEST)
        } else {
            addresses.manifest.clone()
        },
        pictures: entry.pictures.clone(),
        updates: entry
            .updates
            .iter()
            .map(|update| Update {
                url: release_address(
                    publish,
                    &addresses,
                    &format!("{}-{}-{}.{}", entry.id, update.from_version, entry.version, patch::EXTENSION),
                ),
                ..update.clone()
            })
            .collect(),
    }
}

/// The latest release, whatever it needs.
fn latest(releases: &Releases) -> Option<&Release> {
    releases.releases.iter().fold(None, |best: Option<&Release>, release| match best {
        Some(best) if !later(&release.version, &best.version) => Some(best),
        _ => Some(release),
    })
}

/// Publishes the pack folders of `[publish] packs` (or only `only`) into
/// `[publish] out`: each prepared (its scene textures made for the GPU,
/// `prepare.rs`, in `out/.prepared/<id>`) and sealed, or sealed again from its
/// last release (copying what did not change, with an update from that
/// version). A demo that changed gets a new release in its own releases'
/// file; one that did not is left as it is. The catalog is signed again only
/// when a demo is added or renamed. A demo that changed without a new version
/// number gets the next one, written into its manifest.
pub fn publish(
    config: &Path,
    only: &[String],
    prepare_only: bool,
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
    let today = crate::publisher::today_text();

    let previous = std::fs::read(out.join(FILE))
        .ok()
        .map(|bytes| verify(&bytes, false))
        .transpose()?
        .filter(|catalog| catalog.publisher == public);
    // What the first catalog listed: each demo's first release, until the
    // demo has a releases' file of its own.
    let v1 = std::fs::read(out.join(FILE_V1))
        .ok()
        .and_then(|bytes| verify_v1(&bytes).ok())
        .filter(|catalog| catalog.publisher == public);
    let mut demos: Vec<Demo> = previous.as_ref().map(|c| c.demos.clone()).unwrap_or_default();

    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&packs_dir)
        .map_err(|error| format!("{}: {error}", packs_dir.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.join(MANIFEST).is_file())
        .collect();
    dirs.sort();
    let mut done = Vec::new();
    for dir in dirs {
        let text = std::fs::read_to_string(dir.join(MANIFEST)).map_err(|error| format!("{}: {error}", dir.display()))?;
        let manifest = parse(&text).map_err(|error| format!("{}: {error}", dir.display()))?;
        if !only.is_empty() && !only.contains(&manifest.id) {
            continue;
        }
        progress(&format!("{}:", manifest.id));
        let id = manifest.id.clone();
        let (releases_in_out, releases_address) = releases_paths(&publisher.publish, &id);
        let releases_path = out.join(&releases_in_out);
        let mut releases = match std::fs::read(&releases_path) {
            Ok(bytes) => verify_releases(&bytes, &id, &public, false)?,
            Err(_) => Releases {
                format: RELEASES_FORMAT,
                publisher: public.clone(),
                id: id.clone(),
                sequence: 0,
                releases: v1
                    .iter()
                    .flat_map(|catalog| catalog.packs.iter().map(move |pack| (pack, &catalog.generated)))
                    .filter(|(pack, _)| pack.id == id)
                    .map(|(pack, generated)| release_from_v1(pack, generated, &publisher.publish))
                    .collect(),
            },
        };
        let first_file = releases.sequence == 0 && !releases.releases.is_empty();
        let cache_path = out.join(".cache").join(format!("{id}.json"));
        std::fs::create_dir_all(cache_path.parent().unwrap_or(&out)).map_err(|error| error.to_string())?;
        let mut cache = sealed::HashCache::load(&cache_path);
        // The last release: what the new one is compared with and updates from.
        let before = latest(&releases).cloned();
        let previous_pak = before.as_ref().map(|release| {
            out.join(publisher.publish.addresses(&id, &release.version).folder)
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
        let threads = crate::workers::get();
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
        if prepare_only {
            done.push(Published {
                id,
                version: manifest.version,
                what: "prepared",
                written: None,
                update_size: None,
            });
            continue;
        }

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
            if first_file {
                // Carried over from the first catalog: its file, as it was.
                write_releases(&releases_path, &mut releases, &signer)?;
            }
            add_demo(&mut demos, &id, &manifest.name, &releases_address);
            done.push(Published {
                id,
                version: manifest.version,
                what: "kept",
                written: None,
                update_size: None,
            });
            continue;
        }

        // A new version: the manifest's, or the next one after the last released.
        let mut version = manifest.version.clone();
        let mut text = text;
        if let Some(before) = &before
            && !later(&version, &before.version)
        {
            version = next_version(&before.version);
            text = with_version(&text, &version)?;
            std::fs::write(dir.join(MANIFEST), &text).map_err(|error| format!("{}: {error}", dir.display()))?;
            std::fs::write(stage.join(MANIFEST), &text).map_err(|error| format!("{}: {error}", stage.display()))?;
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
                url: release_address(&publisher.publish, &addresses, &name),
            });
        }
        // What a build must read to open it.
        let mut needs = vec![needs::SEALED_3.to_string(), needs::IMAGE_SIZES.to_string()];
        if prepared.textures > 0 {
            needs.push(needs::BASIS_UASTC.to_string());
        }
        let release = Release {
            version: version.clone(),
            published: today.clone(),
            needs,
            url: release_address(&publisher.publish, &addresses, &format!("{id}.{}", crate::pak::EXTENSION)),
            size: written.sealed,
            sha256: sealed::sha256_of_file(&pak)?,
            manifest_url: if publisher.publish.github.is_empty() {
                release_address(&publisher.publish, &addresses, MANIFEST)
            } else {
                addresses.manifest.clone()
            },
            pictures,
            updates,
        };
        drop(previous_open);
        // On a CDN the earlier versions stay where they are, still released;
        // on GitHub they are the assets of their own releases, and the copy
        // here is only what the next update is made from.
        if let Some(before) = &before
            && before.version != version
            && !publisher.publish.github.is_empty()
        {
            let _ = std::fs::remove_dir_all(out.join(publisher.publish.addresses(&id, &before.version).folder));
        }
        releases.releases.retain(|release| release.version != version);
        releases.releases.insert(0, release);
        releases.releases.sort_by(|a, b| {
            if later(&a.version, &b.version) {
                std::cmp::Ordering::Less
            } else if later(&b.version, &a.version) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        write_releases(&releases_path, &mut releases, &signer)?;
        add_demo(&mut demos, &id, &manifest.name, &releases_address);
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
    if prepare_only {
        return Ok(done);
    }
    demos.sort_by(|a, b| a.id.cmp(&b.id));
    // The catalog: signed again only when its list of demos changed.
    if previous.as_ref().is_none_or(|catalog| catalog.demos != demos) {
        let catalog = Catalog {
            format: FORMAT,
            publisher: public,
            sequence: previous.map_or(1, |catalog| catalog.sequence + 1),
            generated: today,
            demos,
        };
        let bytes = sign(&catalog, &signer)?;
        std::fs::write(out.join(FILE), bytes).map_err(|error| format!("{}: {error}", out.display()))?;
        progress("catalog: signed again (its demos changed)");
    } else {
        progress("catalog: unchanged");
    }
    Ok(done)
}

/// Adds or renames demo `id` in the catalog's list.
fn add_demo(demos: &mut Vec<Demo>, id: &str, name: &str, releases: &str) {
    let demo = Demo {
        id: id.to_string(),
        name: name.to_string(),
        releases: releases.to_string(),
    };
    match demos.iter_mut().find(|demo| demo.id == id) {
        Some(existing) => *existing = demo,
        None => demos.push(demo),
    }
}

/// `releases` written to `path`, one sequence on.
fn write_releases(path: &Path, releases: &mut Releases, signer: &SigningKey) -> Result<(), String> {
    releases.sequence += 1;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    std::fs::write(path, sign_releases(releases, signer)?).map_err(|error| format!("{}: {error}", path.display()))
}

/// A file of one release, as its releases' file names it: whole on GitHub,
/// relative to the releases' file (`packs/<id>/`) on a CDN.
fn release_address(publish: &crate::publisher::Publish, addresses: &crate::publisher::Addresses, file: &str) -> String {
    if publish.github.is_empty() {
        let version = addresses.folder.rsplit('/').next().unwrap_or_default();
        format!("{version}/{file}")
    } else {
        format!("{}/{file}", addresses.release)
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

    fn release(version: &str, needs: &[&str]) -> Release {
        Release {
            version: version.into(),
            published: "2026-12-16".into(),
            needs: needs.iter().map(|need| need.to_string()).collect(),
            url: format!("{version}/small.pak"),
            size: 10,
            sha256: "00".into(),
            manifest_url: format!("{version}/pack.toml"),
            pictures: vec!["card.jpg".into()],
            updates: Vec::new(),
        }
    }

    #[test]
    fn a_catalog_and_releases_hold_only_as_signed() {
        let (secret, public) = sealed::generate_signer().unwrap();
        let signer = sealed::signer_from_hex(&secret).unwrap();
        let catalog = Catalog {
            format: FORMAT,
            publisher: public.clone(),
            sequence: 3,
            generated: "2026-12-16".into(),
            demos: vec![Demo {
                id: "small".into(),
                name: "Small".into(),
                releases: "packs/small/releases-v1.json".into(),
            }],
        };
        let bytes = sign(&catalog, &signer).unwrap();
        assert_eq!(verify(&bytes, false).unwrap(), catalog);
        // Not trusted until this machine trusts the publisher.
        assert!(verify(&bytes, true).is_err());
        // Changed after it was signed: refused.
        let text = String::from_utf8(bytes).unwrap().replace("Small", "Large");
        assert!(verify(text.as_bytes(), false).is_err());

        let releases = Releases {
            format: RELEASES_FORMAT,
            publisher: public.clone(),
            id: "small".into(),
            sequence: 1,
            releases: vec![release("1.0.0", &[needs::SEALED_3])],
        };
        let bytes = sign_releases(&releases, &signer).unwrap();
        assert_eq!(verify_releases(&bytes, "small", &public, false).unwrap(), releases);
        // Another demo's file, or another publisher's: refused.
        assert!(verify_releases(&bytes, "large", &public, false).is_err());
        let (_, other) = sealed::generate_signer().unwrap();
        assert!(verify_releases(&bytes, "small", &other, false).is_err());
        assert_eq!(
            resolve("file:///C:/cdn/packs/small/releases-v1.json", "1.0.0/small.pak"),
            "file:///C:/cdn/packs/small/1.0.0/small.pak"
        );
    }

    #[test]
    fn a_build_takes_the_latest_release_it_opens() {
        let releases = Releases {
            format: RELEASES_FORMAT,
            publisher: String::new(),
            id: "small".into(),
            sequence: 2,
            releases: vec![
                release("0.1.1", &[needs::SEALED_3, needs::IMAGE_SIZES, needs::BASIS_UASTC]),
                release("0.1.0", &[needs::SEALED_3]),
            ],
        };
        // This build: the latest.
        assert_eq!(choose(&releases, READS).unwrap().version, "0.1.1");
        // A build that reads only the first sealed packs: the release it opens.
        assert_eq!(choose(&releases, &[needs::SEALED_3]).unwrap().version, "0.1.0");
        // One that opens none of them: nothing offered.
        assert!(choose(&releases, &[]).is_none());
        // A later release that needs something no build reads yet: left out.
        let mut ahead = releases.clone();
        ahead.releases.insert(0, release("0.2.0", &["sealed-4"]));
        assert_eq!(choose(&ahead, READS).unwrap().version, "0.1.1");
    }

    /// The whole path: publish, list, download, change, publish again,
    /// update by the patch; the catalog is not signed again for a release.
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
        let first = publish(&config, &[], false, &mut |_| {}).unwrap();
        assert_eq!(first[0].what, "sealed");
        let catalog_bytes = std::fs::read(root.join("cdn").join(FILE)).unwrap();

        // A player's machine: this build trusts the publisher and has its key.
        let player = root.join("player");
        std::fs::create_dir_all(player.join("packs")).unwrap();
        let url = format!("file:///{}", root.join("cdn").join(FILE).display()).replace('\\', "/");
        // SAFETY: this test is the only one that sets these.
        unsafe {
            std::env::set_var("BRT_CATALOG_URL", &url);
            std::env::set_var(
                "BRT_TRUSTED_SIGNERS",
                format!(
                    "{},{}",
                    std::env::var("BRT_TRUSTED_SIGNERS").unwrap_or_default(),
                    publisher.public_key().unwrap()
                ),
            );
            std::env::set_var("BRT_SEAL_KEY", publisher.distribution(publisher.generation()).unwrap().text());
        }
        let listed = refresh(&player).unwrap().unwrap();
        assert_eq!(listed[0].version, "0.1.0");
        let mut packs = Vec::new();
        merge(&player, &mut packs, &mut Vec::new());
        assert!(matches!(packs[0].state, State::Fetch { .. }));
        let listed = packs[0].catalog.clone().unwrap();
        let file = install(&listed, &player, &mut |_| {}).unwrap();
        let installed = crate::read(&file, Origin::Installed).unwrap();
        assert_eq!(installed.sealed.as_ref().unwrap().read("textures/big.png").unwrap(), vec![5u8; 300_000]);

        // Nothing changed: kept as it was.
        assert_eq!(publish(&config, &[], false, &mut |_| {}).unwrap()[0].what, "kept");
        // A file changes: a new version (written into the manifest) and an update.
        std::fs::write(pack_dir.join("scene.glb"), b"a new scene".repeat(30)).unwrap();
        let second = publish(&config, &[], false, &mut |_| {}).unwrap();
        assert_eq!((second[0].what, second[0].version.as_str()), ("updated", "0.1.1"));
        assert!(second[0].update_size.unwrap() < 20_000);
        assert!(std::fs::read_to_string(pack_dir.join(MANIFEST)).unwrap().contains("0.1.1"));
        // The catalog is the same file: only the demo's releases changed, and
        // they keep the earlier version, still released.
        assert_eq!(std::fs::read(root.join("cdn").join(FILE)).unwrap(), catalog_bytes);
        let releases_file = root.join("cdn").join("packs").join(&first[0].id).join(RELEASES);
        let releases =
            verify_releases(&std::fs::read(&releases_file).unwrap(), &first[0].id, &publisher.public_key().unwrap(), false)
                .unwrap();
        let versions: Vec<&str> = releases.releases.iter().map(|release| release.version.as_str()).collect();
        assert_eq!((versions, releases.sequence), (vec!["0.1.1", "0.1.0"], 2));

        // The player's machine sees the update, and takes it by the patch.
        refresh(&player).unwrap().unwrap();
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
