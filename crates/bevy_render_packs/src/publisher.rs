//! A publisher's configuration: the one secret its official packs are sealed
//! and signed with, how its distribution key rotates, and where publishing
//! reads and writes. Kept in `brt-publisher.toml` at the workspace's root (or
//! where `BRT_PUBLISHER_CONFIG` names), which git ignores: it is the
//! publisher's identity, and is never committed.
//!
//! ```toml
//! [identity]
//! name = "official"        # distribution keys are <name>-g<generation>
//! secret = "<64 hex digits>"
//!
//! [rotation]
//! enabled = true
//! start = "2026-12-15"     # generation 0 begins
//! days = 90                # a new generation every 90 days
//! keep = 4                 # generations a build still opens
//!
//! [publish]
//! packs = "packs"          # the pack folders that are published
//! out = "dist/cdn"         # what goes on the CDN
//! base_url = "https://cdn.example.com/brt"   # where the CDN serves `out`
//! ```
//!
//! `brt-pack init` writes one with a new secret.

use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::keyderive;
use crate::sealed::DistributionKey;

/// The configuration's file name, at the workspace's root.
pub const CONFIG: &str = "brt-publisher.toml";

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Publisher {
    pub identity: Identity,
    #[serde(default)]
    pub rotation: Rotation,
    #[serde(default)]
    pub publish: Publish,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    /// Letters, digits and dashes: what the distribution keys' ids start with.
    pub name: String,
    /// 32 bytes in hex. Everything else is derived from it.
    pub secret: String,
}

impl Drop for Identity {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Rotation {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// `YYYY-MM-DD`: generation 0 begins.
    pub start: String,
    /// The length of a generation, in days.
    #[serde(default = "Rotation::default_days")]
    pub days: u32,
    /// How many generations a build still opens (the current one included).
    #[serde(default = "Rotation::default_keep")]
    pub keep: u32,
}

fn yes() -> bool {
    true
}

impl Rotation {
    fn default_days() -> u32 {
        90
    }
    fn default_keep() -> u32 {
        4
    }
}

impl Default for Rotation {
    fn default() -> Self {
        Self {
            enabled: true,
            start: "2026-12-15".into(),
            days: Self::default_days(),
            keep: Self::default_keep(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Publish {
    /// The folder of pack folders that are published (relative to the file).
    #[serde(default = "Publish::default_packs")]
    pub packs: String,
    /// The folder publishing writes: what goes on the CDN.
    #[serde(default = "Publish::default_out")]
    pub out: String,
    /// The address the CDN serves `out` at; the catalog's addresses are under
    /// it, and a build that carries this configuration looks there for the
    /// catalog. `file://` for a folder on this machine.
    #[serde(default)]
    pub base_url: String,
    /// A GitHub organisation (or user) the packs are released under, if
    /// they are, in its public repository `repo`: each pack's manifest and
    /// pictures in the folder `<id>/`, its sealed file and update as assets of
    /// the release `<id>-v<version>`, and the catalog as `catalog-v2.json` at the
    /// top. The catalog then names those addresses.
    #[serde(default)]
    pub github: String,
    #[serde(default = "Publish::default_repo")]
    pub repo: String,
}

impl Publish {
    fn default_packs() -> String {
        "packs".into()
    }
    fn default_out() -> String {
        "dist/cdn".into()
    }
    fn default_repo() -> String {
        "bevy-render-targets-demos".into()
    }

    /// Where a pack's files are served, as the catalog names them: on GitHub
    /// (`github`), or under the catalog's own address.
    pub fn addresses(&self, id: &str, version: &str) -> Addresses {
        let pak = format!("{id}.{}", crate::pak::EXTENSION);
        if self.github.is_empty() {
            let folder = format!("packs/{id}/{version}");
            return Addresses {
                folder: folder.clone(),
                release: folder.clone(),
                pak: format!("{folder}/{pak}"),
                manifest: format!("{folder}/{}", crate::MANIFEST),
            };
        }
        let repo = format!("{}/{}", self.github, self.repo);
        let tag = format!("{id}-v{version}");
        let release = format!("https://github.com/{repo}/releases/download/{tag}");
        Addresses {
            folder: format!("packs/{id}/{version}"),
            pak: format!("{release}/{pak}"),
            release,
            manifest: format!(
                "https://raw.githubusercontent.com/{repo}/{tag}/{id}/{}",
                crate::MANIFEST
            ),
        }
    }
}

/// Where one version of a pack is: `folder`, in the publication's output; the
/// others, as the catalog names them.
#[derive(Clone, Debug, PartialEq)]
pub struct Addresses {
    pub folder: String,
    /// Where its sealed file and its update are (a release, or `folder`).
    pub release: String,
    pub pak: String,
    pub manifest: String,
}

impl Default for Publish {
    fn default() -> Self {
        Self {
            packs: Self::default_packs(),
            out: Self::default_out(),
            base_url: String::new(),
            github: String::new(),
            repo: Self::default_repo(),
        }
    }
}

impl Publisher {
    /// A new configuration with a new secret.
    pub fn generate(name: &str) -> Result<Self, String> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("a publisher's name is letters, digits and dashes".into());
        }
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(|error| error.to_string())?;
        let text = hex(&secret);
        secret.zeroize();
        Ok(Self {
            identity: Identity {
                name: name.into(),
                secret: text,
            },
            rotation: Rotation {
                start: date_of(keyderive::today()),
                ..Rotation::default()
            },
            publish: Publish::default(),
        })
    }

    /// Reads `path`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text =
            std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let publisher: Self =
            toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        publisher.secret()?;
        if keyderive::days_from_date(&publisher.rotation.start).is_none() {
            return Err(format!("{}: [rotation] start is a date, YYYY-MM-DD", path.display()));
        }
        Ok(publisher)
    }

    /// Where the configuration is looked for: `BRT_PUBLISHER_CONFIG`, else
    /// `brt-publisher.toml` in `root`.
    pub fn path_in(root: &Path) -> PathBuf {
        std::env::var_os("BRT_PUBLISHER_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join(CONFIG))
    }

    /// The text of the file, with a note on what it is.
    pub fn text(&self) -> Result<String, String> {
        let body = toml::to_string(self).map_err(|error| error.to_string())?;
        Ok(format!(
            "# The publisher's identity for sealing official packs (bevy_render_packs::publisher).\n\
             # SECRET: never commit it (git ignores this file). Keep a copy somewhere safe: losing\n\
             # the secret means packs can no longer be published under the same signer.\n\n{body}"
        ))
    }

    fn secret(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, String> {
        from_hex(&self.identity.secret)
            .map(zeroize::Zeroizing::new)
            .ok_or_else(|| "[identity] secret is 32 bytes in hex".into())
    }

    /// The signing key every pack and catalog is signed with.
    pub fn signer(&self) -> Result<SigningKey, String> {
        Ok(SigningKey::from_bytes(&keyderive::signing_seed(&*self.secret()?)))
    }

    /// The signing key's public half, in hex: what goes into
    /// `sealed::OFFICIAL_SIGNERS`.
    pub fn public_key(&self) -> Result<String, String> {
        Ok(hex(self.signer()?.verifying_key().as_bytes()))
    }

    /// The generation in force today.
    pub fn generation(&self) -> u32 {
        if !self.rotation.enabled {
            return 0;
        }
        let start = keyderive::days_from_date(&self.rotation.start).unwrap_or(0);
        keyderive::generation_on(keyderive::today(), start, self.rotation.days)
    }

    /// Generation `generation` of the distribution key.
    pub fn distribution(&self, generation: u32) -> Result<DistributionKey, String> {
        Ok(DistributionKey {
            id: keyderive::key_id(&self.identity.name, generation),
            key: keyderive::distribution_key(&*self.secret()?, generation),
        })
    }

    /// The keys a build carries: the last `keep` generations and the next one
    /// (so a pack sealed after the build, in the next period, still opens).
    pub fn build_keyring(&self) -> Result<Vec<DistributionKey>, String> {
        let current = self.generation();
        let keep = if self.rotation.enabled { self.rotation.keep.max(1) } else { 1 };
        let first = current.saturating_sub(keep - 1);
        let last = if self.rotation.enabled { current + 1 } else { current };
        (first..=last).map(|generation| self.distribution(generation)).collect()
    }

    /// What a build needs to open the publisher's packs, without the secret
    /// they come from: the keys of [`Publisher::build_keyring`], the signer's
    /// public key and the catalog's address, as `brt-keyring.toml`. A machine
    /// that builds the application (another OS, a build server) gets this
    /// file instead of the configuration; it holds what every build carries
    /// anyway, and cannot seal or sign.
    pub fn keyring_text(&self) -> Result<String, String> {
        let mut text = String::new();
        text.push_str("# What a build needs to open the publisher's sealed packs (bevy_render_packs::publisher).\n");
        text.push_str("# No secret it can seal or sign with; still, keep it out of every repository.\n\n");
        text.push_str("[keyring]\n");
        text.push_str(&format!("signer = \"{}\"
", self.public_key()?));
        let catalog = if self.publish.base_url.is_empty() {
            String::new()
        } else {
            format!("{}/{}", self.publish.base_url.trim_end_matches('/'), crate::catalog::FILE)
        };
        text.push_str(&format!("catalog_url = \"{catalog}\"
"));
        for key in self.build_keyring()? {
            text.push_str(&format!("
[[keyring.key]]
id = \"{}\"
key = \"{}\"
", key.id, hex(&key.key)));
        }
        Ok(text)
    }

    /// Whether a pack sealed under `generation` should be sealed again: it is
    /// about to fall out of what builds carry.
    pub fn stale(&self, generation: u32) -> bool {
        // Builds carry the last `keep` generations: one about to be the
        // oldest of them is sealed again, a period before it falls out.
        self.rotation.enabled && generation + self.rotation.keep.max(1) - 1 <= self.generation()
    }

    /// The generation a distribution key's id names, if it is this
    /// publisher's.
    pub fn generation_of(&self, key_id: &str) -> Option<u32> {
        key_id
            .strip_prefix(&format!("{}-g", self.identity.name))?
            .parse()
            .ok()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Today as `YYYY-MM-DD`.
pub fn today_text() -> String {
    date_of(keyderive::today())
}

/// `YYYY-MM-DD` of a day since 1970-01-01.
fn date_of(days: i64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_on_github_are_a_folder_and_a_release_of_one_repository() {
        let mut publish = Publish::default();
        let here = publish.addresses("beach-house", "0.1.2");
        assert_eq!(here.pak, "packs/beach-house/0.1.2/beach-house.pak");
        publish.github = "01-ws".into();
        let there = publish.addresses("beach-house", "0.1.2");
        assert_eq!(
            there.pak,
            "https://github.com/01-ws/bevy-render-targets-demos/releases/download/beach-house-v0.1.2/beach-house.pak"
        );
        assert_eq!(
            there.manifest,
            "https://raw.githubusercontent.com/01-ws/bevy-render-targets-demos/beach-house-v0.1.2/beach-house/pack.toml"
        );
        assert_eq!(there.folder, here.folder);
    }

    #[test]
    fn dates_go_both_ways() {
        for text in ["1970-01-01", "2000-02-29", "2026-12-15", "2031-07-04"] {
            assert_eq!(date_of(keyderive::days_from_date(text).unwrap()), text);
        }
        assert!(keyderive::days_from_date("2026-13-01").is_none());
    }

    #[test]
    fn one_secret_gives_one_signer_and_rotating_keys() {
        let mut publisher = Publisher::generate("official").unwrap();
        let text = publisher.text().unwrap();
        assert!(text.contains("SECRET"));
        let again: Publisher = toml::from_str(&text).unwrap();
        assert_eq!(again.public_key().unwrap(), publisher.public_key().unwrap());

        // Rotation: 90-day generations from a start 200 days ago: generation 2.
        publisher.rotation.start = date_of(keyderive::today() - 200);
        assert_eq!(publisher.generation(), 2);
        let ring = publisher.build_keyring().unwrap();
        let ids: Vec<&str> = ring.iter().map(|key| key.id.as_str()).collect();
        assert_eq!(ids, ["official-g0", "official-g1", "official-g2", "official-g3"]);
        assert_ne!(ring[0].key, ring[1].key);
        assert_eq!(publisher.generation_of("official-g7"), Some(7));
        assert_eq!(publisher.generation_of("other-g7"), None);
        assert!(!publisher.stale(0));
        // 300 days: generation 3, builds carry g0..g4, and g0 is the oldest.
        publisher.rotation.start = date_of(keyderive::today() - 300);
        assert!(publisher.stale(0) && !publisher.stale(1));

        publisher.rotation.enabled = false;
        assert_eq!(publisher.generation(), 0);
        assert_eq!(publisher.build_keyring().unwrap().len(), 1);
    }
}
