//! Sealed packs: an official pack as one file that is read where it lies and
//! cannot simply be unpacked.
//!
//! A [`pak`](crate::pak) is a ZIP anyone can open: right for a community
//! pack, which people build, pass on and look into. An official pack (the
//! demos a publisher ships, its artists' work) is sealed instead:
//!
//! - **Every file is encrypted** (ChaCha20-Poly1305) under a key of its own,
//!   after it is compressed (zstd) where that pays. The files' names, keys,
//!   sizes and SHA-256s are in an index that is encrypted under the pack's
//!   key, a new one every time the pack is sealed. A file is read and checked
//!   against its SHA-256 as the asset server asks for it.
//! - **The pack's key is wrapped** with a generation of the publisher's
//!   distribution key ([`crate::publisher`]): builds carry the last few
//!   generations, built in from the publisher's configuration when they are
//!   built, never in the source. A build without the key lists the pack as
//!   one that needs the publisher's build, and nothing more.
//! - **It is signed** (Ed25519) by its publisher: the manifest, the seal and
//!   the index, so nothing in them can be changed without the signature
//!   failing. A pack signed by a key of [`OFFICIAL_SIGNERS`] is official.
//! - **It is read in place**: [`PacksReader`] serves its files to the asset
//!   server out of the file, decrypted in memory. Nothing is written to disk.
//! - **It is sealed again cheaply.** A file is its content's: its key and its
//!   ciphertext follow its SHA-256, so sealing a pack again copies every file
//!   that did not change from the previous seal as it is, without reading it
//!   back, compressing or encrypting it. Only what changed costs anything, and
//!   an update ([`crate::patch`]) carries only that.
//!
//! What it is not: secret from someone who takes the distribution key out of
//! a build, or the pictures out of the GPU. It keeps a downloaded pack from
//! being unzipped and its files reused, and it says whose a pack is.
//!
//! The manifest stays readable (a menu shows the pack before it is opened).
//! The head is at the end, so a pack is written in one pass:
//!
//! ```text
//! "BRTSEAL3"
//! the files, each compressed or not, then encrypted, one after another
//! u32 length, pack.toml                        the manifest, as text
//! u32 length, seal (TOML)                      format, key id, wrapped key, signer, index nonce
//! u32 length, index (encrypted JSON)           every file: offset, length, size, key, nonce, SHA-256
//! 64 bytes, signature                          Ed25519 over the SHA-256 of the three parts and the head's offset
//! u64, the head's offset                       where the manifest's length is
//! "BRTSEAL3"
//! ```

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::{MANIFEST, Manifest, parse, safe_relative};

/// What a sealed pack's file starts and ends with.
pub const MAGIC: &[u8; 8] = b"BRTSEAL3";
/// The format of a seal.
const FORMAT: u32 = 3;
/// The trailer: the head's offset and the magic again.
const TRAILER: u64 = 16;

/// The publishers whose packs are official: their signing keys' public
/// halves, in hex. A public key is not a secret; the secret it comes from is
/// kept by the publisher, outside any repository ([`crate::publisher`]).
pub const OFFICIAL_SIGNERS: &[&str] = &[
    // ZERO ONE WORKS, the official packs (`brt-pack init` prints a publisher's key).
    "82b4adc2422c489d57fe001535e952d54cdd36b4471393f5c0d5d3a25329e794",
];

/// What the build script built in from the publisher's configuration, if
/// the build had one: the distribution keys (each masked), the signer, and
/// where the catalog is.
mod built {
    include!(concat!(env!("OUT_DIR"), "/keyring.rs"));
}

/// The catalog's address this build was made with, if any.
pub fn built_catalog_url() -> Option<&'static str> {
    built::CATALOG_URL
}

/// A distribution key: what the packs' own keys are wrapped with.
#[derive(Clone)]
pub struct DistributionKey {
    /// Which key: written into a pack, so a build knows whether it has it.
    pub id: String,
    pub key: [u8; 32],
}

impl Drop for DistributionKey {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

impl std::fmt::Debug for DistributionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DistributionKey({})", self.id)
    }
}

impl DistributionKey {
    /// `<id>:<64 hex digits>`, as `BRT_SEAL_KEY` holds it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (id, hex) = text
            .trim()
            .split_once(':')
            .ok_or("a distribution key is `<id>:<64 hex digits>`")?;
        let key = from_hex::<32>(hex).ok_or("a distribution key is 32 bytes in hex")?;
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("a distribution key's id is letters, digits and dashes".into());
        }
        Ok(Self {
            id: id.to_string(),
            key,
        })
    }

    /// A new key, `id` by name.
    pub fn generate(id: &str) -> Result<Self, String> {
        let key = random::<32>()?;
        Self::parse(&format!("{id}:{}", hex(&key)))
    }

    pub fn text(&self) -> String {
        format!("{}:{}", self.id, hex(&self.key))
    }
}

/// The distribution keys this build has: those built in from the
/// publisher's configuration, and, in a debug build, one `BRT_SEAL_KEY` names
/// as it runs (a test machine's).
pub fn distribution_keys() -> Vec<DistributionKey> {
    let mut keys: Vec<DistributionKey> = built::KEYS
        .iter()
        .map(|(id, masked, mask)| {
            let mut key = [0u8; 32];
            for (at, byte) in key.iter_mut().enumerate() {
                *byte = masked[at] ^ mask[at];
            }
            DistributionKey {
                id: (*id).to_string(),
                key,
            }
        })
        .collect();
    if cfg!(debug_assertions)
        && let Ok(text) = std::env::var("BRT_SEAL_KEY")
        && let Ok(key) = DistributionKey::parse(&text)
        && !keys.iter().any(|known| known.id == key.id)
    {
        keys.push(key);
    }
    keys
}

/// The signers this machine trusts: [`OFFICIAL_SIGNERS`], the one this build
/// was made with, and those `BRT_TRUSTED_SIGNERS` names (hex, separated by
/// commas).
pub fn trusted_signers() -> Vec<[u8; 32]> {
    let extra = std::env::var("BRT_TRUSTED_SIGNERS").unwrap_or_default();
    OFFICIAL_SIGNERS
        .iter()
        .copied()
        .chain(built::SIGNER)
        .chain(extra.split(',').map(str::trim).filter(|hex| !hex.is_empty()))
        .filter_map(from_hex::<32>)
        .collect()
}

/// A new signing key: its secret, and its public half in hex (for
/// [`OFFICIAL_SIGNERS`] or `BRT_TRUSTED_SIGNERS`). Publishers derive theirs
/// from their configuration ([`crate::publisher`]); this is for tests and
/// one-off signers.
pub fn generate_signer() -> Result<(String, String), String> {
    let seed = Zeroizing::new(random::<32>()?);
    let key = SigningKey::from_bytes(&seed);
    Ok((hex(&*seed), hex(key.verifying_key().as_bytes())))
}

/// A signing key from its secret in hex.
pub fn signer_from_hex(text: &str) -> Result<SigningKey, String> {
    from_hex::<32>(text.trim())
        .map(|seed| SigningKey::from_bytes(&seed))
        .ok_or_else(|| "a signing key is 32 bytes in hex".into())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.trim();
    if text.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|error| error.to_string())?;
    Ok(out)
}

/// The seal: what is needed to open the index, in the clear.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    format: u32,
    /// The distribution key the pack's key is wrapped with.
    key_id: String,
    /// The pack's key: nonce and ciphertext, in hex.
    wrapped_key: String,
    /// The publisher's public key, in hex.
    signer: String,
    /// The index's nonce, in hex.
    index_nonce: String,
}

/// One file of a sealed pack. A file is its content's: two paths with the
/// same SHA-256 share one stored copy, and a file that did not change keeps
/// its key, nonce and ciphertext from one seal to the next.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    /// Where its ciphertext starts in the file, and how long it is.
    pub offset: u64,
    pub length: u64,
    /// Its size as a file.
    pub size: u64,
    /// The SHA-256 of the file, in hex: also what its encryption is bound to.
    pub sha256: String,
    /// Its own key and nonce, in hex.
    key: String,
    nonce: String,
    /// Compressed with zstd before it was encrypted.
    #[serde(default)]
    zstd: bool,
    /// An image's width and height, read from its header when it was sealed,
    /// so that what a scene's textures will take is known before any of them
    /// is read (`figures`). A pack sealed before this has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<[u32; 2]>,
}

/// The width and height of the image file at `source`, from its header.
fn image_of(source: &Path) -> Option<[u32; 2]> {
    let mut head = Vec::with_capacity(brt_texels::header::HEAD);
    File::open(source)
        .ok()?
        .take(brt_texels::header::HEAD as u64)
        .read_to_end(&mut head)
        .ok()?;
    let size = brt_texels::header::image_size(&head)?;
    Some([size.width, size.height])
}

impl Entry {
    /// Its nonce, in hex: with its SHA-256, what tells its ciphertext apart.
    pub fn nonce_hex(&self) -> &str {
        &self.nonce
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Index {
    id: String,
    version: String,
    files: BTreeMap<String, Entry>,
}

/// What [`seal`] made.
#[derive(Clone, Debug)]
pub struct SealedWritten {
    pub path: PathBuf,
    pub id: String,
    pub version: String,
    pub files: usize,
    /// The files' bytes.
    pub bytes: u64,
    /// The sealed file's size.
    pub sealed: u64,
    /// Files whose ciphertext came from the previous seal as it was.
    pub reused: usize,
    /// Files compressed and encrypted afresh, and their bytes.
    pub written: usize,
    pub written_bytes: u64,
}

/// Whether the file at `path` is a sealed pack.
pub fn is_sealed(path: &Path) -> bool {
    let mut head = [0u8; 8];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && &head == MAGIC
}

/// The files of the pack folder `dir`, relative, sorted, without the
/// manifest and without what starts with a dot.
pub fn files_of(dir: &Path) -> Result<Vec<String>, String> {
    fn walk(dir: &Path, under: &str, into: &mut Vec<String>) -> Result<(), String> {
        let entries =
            std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // What starts with a dot (a download's staging, a repository) is not the pack's.
            if name.starts_with('.') {
                continue;
            }
            let path = if under.is_empty() {
                name.clone()
            } else {
                format!("{under}/{name}")
            };
            if entry.path().is_dir() {
                walk(&entry.path(), &path, into)?;
            } else {
                into.push(path);
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    walk(dir, "", &mut paths)?;
    paths.sort();
    paths.retain(|path| path != MANIFEST);
    Ok(paths)
}

/// The SHA-256s of a pack folder's files, remembered by size and time of
/// change, so sealing a pack again does not read what did not change. Kept
/// beside the sealed packs ([`HashCache::load`]).
#[derive(serde::Serialize, serde::Deserialize, Default)]
pub struct HashCache {
    files: BTreeMap<String, (u64, u64, String)>,
}

impl HashCache {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        std::fs::write(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// The SHA-256 of `file`, from the cache if its size and time match.
    pub fn sha256(&mut self, file: &Path) -> Result<String, String> {
        let meta = std::fs::metadata(file).map_err(|error| format!("{}: {error}", file.display()))?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_nanos() as u64);
        let key = file.to_string_lossy().into_owned();
        if let Some((size, time, sha)) = self.files.get(&key)
            && *size == meta.len()
            && *time == modified
        {
            return Ok(sha.clone());
        }
        let sha = sha256_of_file(file)?;
        self.files.insert(key, (meta.len(), modified, sha.clone()));
        Ok(sha)
    }
}

/// The SHA-256 of a file, in hex, read in pieces.
pub fn sha256_of_file(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut reader = BufReader::with_capacity(1 << 20, file);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

/// The zstd level a publisher seals with (feature `publish`). Sealing is done
/// once and again only for what changed, and every download is smaller: on
/// prepared textures (UASTC) it gives 66-72% of the size where ruzstd's one
/// level gives 84-94%, losing nothing. ruzstd reads it like any other level.
#[cfg(feature = "publish")]
const PUBLISH_LEVEL: i32 = 19;

/// `plain` as a zstd frame: libzstd at [`PUBLISH_LEVEL`] with a publisher's
/// build (on a quarter of the cores, as the rest of the publish step), ruzstd
/// at its fastest otherwise.
fn compress(plain: &[u8]) -> Result<Vec<u8>, String> {
    #[cfg(feature = "publish")]
    {
        let workers = (std::thread::available_parallelism().map_or(1, |n| n.get()) / 4).max(1);
        let mut compressor = zstd::bulk::Compressor::new(PUBLISH_LEVEL).map_err(|error| error.to_string())?;
        compressor
            .multithread(workers as u32)
            .map_err(|error| error.to_string())?;
        compressor.compress(plain).map_err(|error| error.to_string())
    }
    #[cfg(not(feature = "publish"))]
    {
        Ok(ruzstd::encoding::compress_to_vec(plain, ruzstd::encoding::CompressionLevel::Fastest))
    }
}

/// Files that are compressed already: zstd would spend time on them for
/// nothing. A `.basis` file is not among them: a prepared texture
/// (`brt-pack prepare`) is UASTC, GPU blocks with no entropy coding, which
/// zstd makes smaller (an ETC1S one is kept as it is by the check below).
fn compressed_already(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".jpg", ".jpeg", ".png", ".webp", ".ktx2", ".zip", ".pak", ".ogg", ".mp3", ".mp4", ".webm",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// Seals the pack in `dir` into `out`: each file compressed where that pays
/// and encrypted under a key of its own, the index under a new pack key
/// wrapped with `distribution`, the whole signed by `signer`.
///
/// With `previous` (the pack as it was last sealed, open), a file whose
/// SHA-256 it already has is copied from it as it is: its ciphertext, key and
/// nonce. `cache` remembers the files' SHA-256s, so a file that did not change
/// is not read at all. The pack is written in one pass, to a file beside
/// `out`, then put in its place.
pub fn seal(
    dir: &Path,
    out: &Path,
    signer: &SigningKey,
    distribution: &DistributionKey,
    previous: Option<&Sealed>,
    cache: &mut HashCache,
    progress: &mut dyn FnMut(&str),
) -> Result<SealedWritten, String> {
    let manifest_text = std::fs::read_to_string(dir.join(MANIFEST))
        .map_err(|error| format!("{}: {error}", dir.join(MANIFEST).display()))?;
    let manifest = parse(&manifest_text)?;
    let paths = files_of(dir)?;

    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let partial = out.with_extension("pak.partial");
    let file = File::create(&partial).map_err(|error| format!("{}: {error}", partial.display()))?;
    let mut writer = BufWriter::with_capacity(1 << 20, file);
    let fail = |error: std::io::Error| format!("{}: {error}", partial.display());
    writer.write_all(MAGIC).map_err(fail)?;
    let mut at = MAGIC.len() as u64;

    // The previous seal's file, to copy ciphertext out of.
    let mut previous_file = match previous {
        Some(sealed) => Some(
            File::open(&sealed.path).map_err(|error| format!("{}: {error}", sealed.path.display()))?,
        ),
        None => None,
    };
    let previous_by_sha: HashMap<&str, &Entry> = previous
        .map(|sealed| {
            sealed
                .files
                .values()
                .map(|entry| (entry.sha256.as_str(), entry))
                .collect()
        })
        .unwrap_or_default();

    let mut files = BTreeMap::new();
    let mut here_by_sha: HashMap<String, Entry> = HashMap::new();
    let (mut bytes, mut reused, mut written, mut written_bytes) = (0u64, 0usize, 0usize, 0u64);
    for path in &paths {
        if !safe_relative(path) {
            return Err(format!("`{path}`: not a name a pack's file can have"));
        }
        progress(path);
        let source = dir.join(path);
        let sha = cache.sha256(&source)?;
        // The same content twice in this pack: one stored copy.
        if let Some(entry) = here_by_sha.get(&sha) {
            bytes += entry.size;
            files.insert(path.clone(), entry.clone());
            continue;
        }
        let entry = if let (Some(old), Some(from)) = (previous_by_sha.get(sha.as_str()), previous_file.as_mut()) {
            // Unchanged since the last seal: its ciphertext as it is.
            from.seek(SeekFrom::Start(old.offset))
                .map_err(|error| format!("{}: {error}", path))?;
            let copied = std::io::copy(&mut from.take(old.length), &mut writer).map_err(fail)?;
            if copied != old.length {
                return Err(format!("the previous seal ends inside `{path}`"));
            }
            reused += 1;
            Entry {
                offset: at,
                image: image_of(&source),
                ..(*old).clone()
            }
        } else {
            let plain =
                Zeroizing::new(std::fs::read(&source).map_err(|error| format!("{path}: {error}"))?);
            let stored: Zeroizing<Vec<u8>>;
            let mut zstd = false;
            let body: &[u8] = if compressed_already(path) || plain.len() < 512 {
                &plain
            } else {
                let packed = Zeroizing::new(compress(plain.as_slice())?);
                if packed.len() + packed.len() / 20 < plain.len() {
                    zstd = true;
                    stored = packed;
                    &stored
                } else {
                    &plain
                }
            };
            let key = Zeroizing::new(random::<32>()?);
            let nonce = random::<12>()?;
            let sealed = ChaCha20Poly1305::new(Key::from_slice(&*key))
                .encrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: body,
                        aad: sha.as_bytes(),
                    },
                )
                .map_err(|_| format!("{path}: could not be encrypted"))?;
            writer.write_all(&sealed).map_err(fail)?;
            written += 1;
            written_bytes += plain.len() as u64;
            Entry {
                offset: at,
                length: sealed.len() as u64,
                size: plain.len() as u64,
                sha256: sha.clone(),
                key: hex(&*key),
                nonce: hex(&nonce),
                zstd,
                image: image_of(&source),
            }
        };
        at += entry.length;
        bytes += entry.size;
        here_by_sha.insert(sha, entry.clone());
        files.insert(path.clone(), entry);
    }

    // The index, under a new pack key; the pack key, under the distribution key.
    let index = Zeroizing::new(
        serde_json::to_vec(&Index {
            id: manifest.id.clone(),
            version: manifest.version.clone(),
            files,
        })
        .map_err(|error| error.to_string())?,
    );
    let pack_key = Zeroizing::new(random::<32>()?);
    let index_nonce = random::<12>()?;
    let index_sealed = ChaCha20Poly1305::new(Key::from_slice(&*pack_key))
        .encrypt(
            Nonce::from_slice(&index_nonce),
            Payload {
                msg: &index,
                aad: manifest_text.as_bytes(),
            },
        )
        .map_err(|_| "the index could not be encrypted")?;
    let wrap_nonce = random::<12>()?;
    let wrapped = ChaCha20Poly1305::new(Key::from_slice(&distribution.key))
        .encrypt(
            Nonce::from_slice(&wrap_nonce),
            Payload {
                msg: pack_key.as_slice(),
                aad: distribution.id.as_bytes(),
            },
        )
        .map_err(|_| "the pack's key could not be wrapped")?;
    let seal_text = toml::to_string(&Seal {
        format: FORMAT,
        key_id: distribution.id.clone(),
        wrapped_key: format!("{}{}", hex(&wrap_nonce), hex(&wrapped)),
        signer: hex(signer.verifying_key().as_bytes()),
        index_nonce: hex(&index_nonce),
    })
    .map_err(|error| error.to_string())?;

    let head_offset = at;
    let head = head_bytes(&[manifest_text.as_bytes(), seal_text.as_bytes(), &index_sealed]);
    let signature = signer.sign(&signed_digest(&head, head_offset));
    writer.write_all(&head).map_err(fail)?;
    writer.write_all(&signature.to_bytes()).map_err(fail)?;
    writer.write_all(&head_offset.to_le_bytes()).map_err(fail)?;
    writer.write_all(MAGIC).map_err(fail)?;
    writer.flush().map_err(fail)?;
    drop(writer);
    drop(previous_file);
    replace(&partial, out)?;
    Ok(SealedWritten {
        path: out.to_path_buf(),
        id: manifest.id,
        version: manifest.version,
        files: paths.len(),
        bytes,
        sealed: std::fs::metadata(out).map_or(0, |meta| meta.len()),
        reused,
        written,
        written_bytes,
    })
}

/// Puts `from` in the place of `to`.
pub(crate) fn replace(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        std::fs::remove_file(to).map_err(|error| format!("{}: {error}", to.display()))?;
    }
    std::fs::rename(from, to).map_err(|error| format!("{}: {error}", to.display()))
}

fn head_bytes(parts: &[&[u8]]) -> Vec<u8> {
    let mut head = Vec::new();
    for part in parts {
        head.extend_from_slice(&(part.len() as u32).to_le_bytes());
        head.extend_from_slice(part);
    }
    head
}

fn signed_digest(head: &[u8], head_offset: u64) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(MAGIC);
    hasher.update(head);
    hasher.update(head_offset.to_le_bytes());
    hasher.finalize().to_vec()
}

/// What a sealed pack says of itself without its key: its manifest, the
/// distribution key it needs, and who signed it.
#[derive(Clone, Debug)]
pub struct Public {
    pub manifest: Manifest,
    pub manifest_text: String,
    pub key_id: String,
    /// The signer's public key, in hex.
    pub signer: String,
    /// Whether the signer is one this machine trusts ([`trusted_signers`]).
    /// The signature itself always holds: a pack whose does not is not read.
    pub trusted: bool,
    /// Whether the signer is a publisher of [`OFFICIAL_SIGNERS`].
    pub official: bool,
    /// Where the files end and the head begins.
    pub head_offset: u64,
    seal: SealParts,
}

#[derive(Clone, Debug)]
struct SealParts {
    wrapped_key: String,
    index_nonce: String,
    index: Vec<u8>,
}

fn read_part(reader: &mut impl Read, path: &Path) -> Result<Vec<u8>, String> {
    let mut length = [0u8; 4];
    reader
        .read_exact(&mut length)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let length = u32::from_le_bytes(length) as usize;
    if length > 1 << 30 {
        return Err(format!("{}: not a sealed pack", path.display()));
    }
    let mut part = vec![0u8; length];
    reader
        .read_exact(&mut part)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(part)
}

/// Reads what a sealed pack says of itself, and checks its signature.
pub fn open_public(path: &Path) -> Result<Public, String> {
    let bad = || format!("{}: not a sealed pack (format {FORMAT})", path.display());
    let mut file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let length = file
        .metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len();
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic).map_err(|_| bad())?;
    if &magic != MAGIC || length < MAGIC.len() as u64 + TRAILER + 64 {
        return Err(bad());
    }
    file.seek(SeekFrom::End(-(TRAILER as i64)))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut trailer = [0u8; TRAILER as usize];
    file.read_exact(&mut trailer).map_err(|_| bad())?;
    if &trailer[8..] != MAGIC {
        return Err(bad());
    }
    let head_offset = u64::from_le_bytes(trailer[..8].try_into().unwrap_or_default());
    if head_offset < MAGIC.len() as u64 || head_offset > length - TRAILER - 64 {
        return Err(bad());
    }
    file.seek(SeekFrom::Start(head_offset))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut reader = BufReader::new(file);
    let manifest_bytes = read_part(&mut reader, path)?;
    let seal_bytes = read_part(&mut reader, path)?;
    let index = read_part(&mut reader, path)?;
    let mut signature = [0u8; 64];
    reader
        .read_exact(&mut signature)
        .map_err(|error| format!("{}: {error}", path.display()))?;

    let manifest_text = String::from_utf8(manifest_bytes.clone())
        .map_err(|_| format!("{}: its manifest is not text", path.display()))?;
    let seal_text = String::from_utf8(seal_bytes.clone())
        .map_err(|_| format!("{}: its seal is not text", path.display()))?;
    let seal: Seal =
        toml::from_str(&seal_text).map_err(|error| format!("{}: {error}", path.display()))?;
    if seal.format != FORMAT {
        return Err(format!(
            "{}: a sealed pack of format {}, this build reads {FORMAT}",
            path.display(),
            seal.format
        ));
    }
    let manifest = parse(&manifest_text).map_err(|error| format!("{}: {error}", path.display()))?;

    let head = head_bytes(&[&manifest_bytes, &seal_bytes, &index]);
    let signer = from_hex::<32>(&seal.signer)
        .ok_or_else(|| format!("{}: its signer is not a key", path.display()))?;
    let holds = VerifyingKey::from_bytes(&signer)
        .map(|key| {
            key.verify(
                &signed_digest(&head, head_offset),
                &Signature::from_bytes(&signature),
            )
            .is_ok()
        })
        .unwrap_or(false);
    if !holds {
        return Err(format!(
            "{}: its signature does not hold: it was changed after it was sealed",
            path.display()
        ));
    }
    let official = OFFICIAL_SIGNERS
        .iter()
        .filter_map(|hex| from_hex::<32>(hex))
        .any(|known| known == signer);
    let trusted = trusted_signers().contains(&signer);
    Ok(Public {
        manifest,
        manifest_text,
        key_id: seal.key_id,
        signer: seal.signer,
        trusted,
        official,
        head_offset,
        seal: SealParts {
            wrapped_key: seal.wrapped_key,
            index_nonce: seal.index_nonce,
            index,
        },
    })
}

/// A sealed pack, open: its files can be read.
pub struct Sealed {
    pub path: PathBuf,
    pub public: Public,
    files: BTreeMap<String, Entry>,
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sealed({}, {} files)", self.path.display(), self.files.len())
    }
}

/// Opens a sealed pack with one of `keys`: checks its signature and that its
/// signer is trusted, unwraps its key and reads its index.
pub fn mount(path: &Path, keys: &[DistributionKey]) -> Result<Sealed, String> {
    mount_as(path, keys, &[])
}

/// [`mount`], trusting `also` besides the signers this machine trusts (a
/// publisher opening its own packs).
pub fn mount_as(path: &Path, keys: &[DistributionKey], also: &[[u8; 32]]) -> Result<Sealed, String> {
    let public = open_public(path)?;
    let signer = from_hex::<32>(&public.signer).unwrap_or_default();
    if !public.trusted && !also.contains(&signer) {
        return Err(format!(
            "{}: signed by {}, whom this machine does not trust (BRT_TRUSTED_SIGNERS)",
            path.display(),
            public.signer
        ));
    }
    let key = keys
        .iter()
        .find(|key| key.id == public.key_id)
        .ok_or_else(|| {
            format!(
                "{}: an official pack: it opens in the publisher's build (key `{}`)",
                path.display(),
                public.key_id
            )
        })?;
    let wrapped = public.seal.wrapped_key.clone();
    let nonce = from_hex::<12>(wrapped.get(..24).unwrap_or_default())
        .ok_or_else(|| format!("{}: its wrapped key is not hex", path.display()))?;
    let wrapped_bytes: Vec<u8> = (24..wrapped.len())
        .step_by(2)
        .filter_map(|at| wrapped.get(at..at + 2))
        .filter_map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect();
    let pack_key = Zeroizing::new(
        ChaCha20Poly1305::new(Key::from_slice(&key.key))
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &wrapped_bytes,
                    aad: key.id.as_bytes(),
                },
            )
            .map_err(|_| format!("{}: its key does not open with key `{}`", path.display(), key.id))?,
    );
    let index_nonce = from_hex::<12>(&public.seal.index_nonce)
        .ok_or_else(|| format!("{}: its index nonce is not hex", path.display()))?;
    let index = Zeroizing::new(
        ChaCha20Poly1305::new(Key::from_slice(&pack_key))
            .decrypt(
                Nonce::from_slice(&index_nonce),
                Payload {
                    msg: &public.seal.index,
                    aad: public.manifest_text.as_bytes(),
                },
            )
            .map_err(|_| format!("{}: its index does not open", path.display()))?,
    );
    let index: Index =
        serde_json::from_slice(&index).map_err(|error| format!("{}: {error}", path.display()))?;
    if index.id != public.manifest.id || index.version != public.manifest.version {
        return Err(format!("{}: its index is another pack's", path.display()));
    }
    for (name, entry) in &index.files {
        if !safe_relative(name) || entry.offset + entry.length > public.head_offset {
            return Err(format!("{}: its index is not this file's", path.display()));
        }
    }
    Ok(Sealed {
        path: path.to_path_buf(),
        public,
        files: index.files,
    })
}

impl Sealed {
    /// Whether the pack has a file at `path` (relative, forward slashes).
    pub fn has(&self, path: &str) -> bool {
        path == MANIFEST || self.files.contains_key(path)
    }

    /// The files' paths.
    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.files.keys()
    }

    /// The files, by path.
    pub fn entries(&self) -> &BTreeMap<String, Entry> {
        &self.files
    }

    /// The generation of the distribution key it is sealed under, if its key
    /// id says one (`<name>-g<generation>`).
    pub fn generation(&self) -> Option<u32> {
        self.public.key_id.rsplit_once("-g")?.1.parse().ok()
    }

    /// A file of the pack, decrypted and held against its checksum.
    pub fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        if path == MANIFEST {
            return Ok(self.public.manifest_text.clone().into_bytes());
        }
        let entry = self
            .files
            .get(path)
            .ok_or_else(|| format!("{}: no `{path}` in it", self.path.display()))?;
        let mut file =
            File::open(&self.path).map_err(|error| format!("{}: {error}", self.path.display()))?;
        file.seek(SeekFrom::Start(entry.offset))
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
        let mut sealed = vec![0u8; entry.length as usize];
        file.read_exact(&mut sealed)
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
        let key = Zeroizing::new(
            from_hex::<32>(&entry.key)
                .ok_or_else(|| format!("{}: `{path}`'s key is not hex", self.path.display()))?,
        );
        let nonce = from_hex::<12>(&entry.nonce)
            .ok_or_else(|| format!("{}: `{path}`'s nonce is not hex", self.path.display()))?;
        let body = ChaCha20Poly1305::new(Key::from_slice(&*key))
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &sealed,
                    aad: entry.sha256.as_bytes(),
                },
            )
            .map_err(|_| format!("{}: `{path}` does not open", self.path.display()))?;
        let plain = if entry.zstd {
            let mut decoder = ruzstd::decoding::StreamingDecoder::new(body.as_slice())
                .map_err(|error| format!("{}: `{path}`: {error}", self.path.display()))?;
            let mut plain = Vec::with_capacity(entry.size as usize);
            decoder
                .read_to_end(&mut plain)
                .map_err(|error| format!("{}: `{path}`: {error}", self.path.display()))?;
            let mut body = body;
            body.zeroize();
            plain
        } else {
            body
        };
        if hex(&Sha256::digest(&plain)) != entry.sha256 {
            return Err(format!(
                "{}: `{path}` is not what was sealed",
                self.path.display()
            ));
        }
        Ok(plain)
    }
}

/// Writes every file of a sealed pack, and its manifest, into `dir`: a pack
/// folder again, to be changed and sealed anew. Needs the pack's key.
pub fn unseal(sealed: &Sealed, dir: &Path, progress: &mut dyn FnMut(&str)) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    std::fs::write(dir.join(MANIFEST), &sealed.public.manifest_text)
        .map_err(|error| format!("{}: {error}", dir.display()))?;
    for path in sealed.paths() {
        progress(path);
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        let plain = Zeroizing::new(sealed.read(path)?);
        std::fs::write(&target, &*plain).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    Ok(sealed.files.len())
}

/// The sealed packs that are open, by the folder name their asset paths use
/// (their id): what [`PacksReader`] serves.
pub fn mounted() -> &'static RwLock<HashMap<String, Arc<Sealed>>> {
    static MOUNTED: OnceLock<RwLock<HashMap<String, Arc<Sealed>>>> = OnceLock::new();
    MOUNTED.get_or_init(Default::default)
}

/// Makes a sealed pack's files readable through `packs://<id>/...`.
pub fn serve(sealed: Arc<Sealed>) {
    let id = sealed.public.manifest.id.clone();
    if let Ok(mut mounted) = mounted().write() {
        mounted.insert(id, sealed);
    }
}

/// The sealed pack served as `folder`, if one is.
pub fn served(folder: &str) -> Option<Arc<Sealed>> {
    mounted().read().ok()?.get(folder).cloned()
}

mod reader {
    use std::path::Path;

    use bevy::asset::io::{
        AssetReader, AssetReaderError, PathStream, Reader, VecReader, file::FileAssetReader,
    };

    use super::served;

    /// The `packs://` source's reader: a sealed pack's files out of the pack
    /// ([`super::serve`]), everything else from the folder of installed
    /// packs.
    pub struct PacksReader {
        pub(crate) folder: FileAssetReader,
    }

    impl PacksReader {
        pub fn new(folder: &str) -> Self {
            Self {
                folder: FileAssetReader::new(folder),
            }
        }
    }

    /// The sealed pack a path is in, and the file's path in it.
    fn in_sealed(path: &Path) -> Option<(std::sync::Arc<super::Sealed>, String)> {
        let mut parts = path.components();
        let first = parts.next()?.as_os_str().to_str()?;
        let sealed = served(first)?;
        let rest = parts
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        Some((sealed, rest))
    }

    impl AssetReader for PacksReader {
        async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
            if let Some((sealed, file)) = in_sealed(path) {
                return sealed
                    .read(&file)
                    .map(VecReader::new)
                    .map_err(|_| AssetReaderError::NotFound(path.to_path_buf()));
            }
            let mut reader = self.folder.read(path).await?;
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).await?;
            Ok(VecReader::new(bytes))
        }

        async fn read_meta<'a>(
            &'a self,
            path: &'a Path,
        ) -> Result<impl Reader + 'a, AssetReaderError> {
            if in_sealed(path).is_some() {
                // A sealed pack carries no .meta files.
                return Err(AssetReaderError::NotFound(path.to_path_buf()));
            }
            let mut reader = self.folder.read_meta(path).await?;
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).await?;
            Ok(VecReader::new(bytes))
        }

        async fn read_directory<'a>(
            &'a self,
            path: &'a Path,
        ) -> Result<Box<PathStream>, AssetReaderError> {
            if in_sealed(path).is_some() {
                return Err(AssetReaderError::NotFound(path.to_path_buf()));
            }
            self.folder.read_directory(path).await
        }

        async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
            if let Some((sealed, file)) = in_sealed(path) {
                return Ok(file.is_empty()
                    || sealed
                        .paths()
                        .any(|known| known.starts_with(&format!("{file}/"))));
            }
            self.folder.is_directory(path).await
        }
    }
}

pub use reader::PacksReader;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brt-sealed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn a_pack(root: &Path, version: &str) -> PathBuf {
        let dir = root.join("small");
        std::fs::create_dir_all(dir.join("textures")).unwrap();
        std::fs::write(
            dir.join(MANIFEST),
            format!(
                "format = 1\nid = \"small\"\nname = \"Small\"\nversion = \"{version}\"\nlicense = \"x\"\n\n[[file]]\npath = \"scene.glb\"\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join("scene.glb"), b"glTF and then some".repeat(100)).unwrap();
        std::fs::write(dir.join("textures/sand.png"), vec![7u8; 5000]).unwrap();
        std::fs::write(dir.join("textures/sand_copy.png"), vec![7u8; 5000]).unwrap();
        dir
    }

    /// A signer, its public key (to trust it with [`mount_as`]), and a key.
    pub(crate) fn trusted_signer() -> (SigningKey, DistributionKey, [u8; 32]) {
        let (secret, _) = generate_signer().unwrap();
        let signer = signer_from_hex(&secret).unwrap();
        let public = *signer.verifying_key().as_bytes();
        (signer, DistributionKey::generate("test-g1").unwrap(), public)
    }

    #[test]
    fn a_sealed_pack_opens_with_its_key_and_its_signer_and_not_otherwise() {
        let root = folder("open");
        let dir = a_pack(&root, "1.0.0");
        let (untrusted_secret, _) = generate_signer().unwrap();
        let untrusted = signer_from_hex(&untrusted_secret).unwrap();
        let key = DistributionKey::generate("test-g1").unwrap();
        let out = root.join("small.pak");
        seal(&dir, &out, &untrusted, &key, None, &mut HashCache::default(), &mut |_| {}).unwrap();
        // Untrusted signer: not opened.
        assert!(mount(&out, std::slice::from_ref(&key)).unwrap_err().contains("trust"));

        let (signer, key, trust) = trusted_signer();
        let mount = |path: &Path, keys: &[DistributionKey]| mount_as(path, keys, &[trust]);
        let written =
            seal(&dir, &out, &signer, &key, None, &mut HashCache::default(), &mut |_| {}).unwrap();
        assert_eq!(written.files, 3);
        assert!(is_sealed(&out));
        // The two identical textures are stored once, and the scene compressed.
        assert!(written.sealed < 5000 + 1800 + 2000, "{}", written.sealed);

        // Its files are not in it as they are: neither a name nor the bytes.
        let raw = std::fs::read(&out).unwrap();
        let find = |needle: &[u8]| raw.windows(needle.len()).any(|window| window == needle);
        assert!(!find(b"textures/sand.png"));
        assert!(!find(b"glTF and then some"));
        // Its manifest is.
        assert!(find(b"name = \"Small\""));

        let public_view = open_public(&out).unwrap();
        assert!(!public_view.trusted && !public_view.official);
        assert_eq!(public_view.key_id, "test-g1");
        // Without the key: listed, not opened.
        assert!(mount(&out, &[]).unwrap_err().contains("publisher's build"));
        let other = DistributionKey::generate("test-g1").unwrap();
        assert!(mount(&out, &[other]).is_err());

        let sealed = mount(&out, std::slice::from_ref(&key)).unwrap();
        assert_eq!(sealed.generation(), Some(1));
        assert_eq!(sealed.read("scene.glb").unwrap(), b"glTF and then some".repeat(100));
        assert_eq!(sealed.read("textures/sand.png").unwrap(), vec![7u8; 5000]);
        assert_eq!(sealed.read("textures/sand_copy.png").unwrap(), vec![7u8; 5000]);
        assert!(sealed.has("textures/sand.png") && !sealed.has("missing.png"));
        assert!(sealed.read(MANIFEST).unwrap().starts_with(b"format = 1"));

        // Unsealed again: the same folder.
        let back = root.join("back");
        unseal(&sealed, &back, &mut |_| {}).unwrap();
        assert_eq!(std::fs::read(back.join("scene.glb")).unwrap(), std::fs::read(dir.join("scene.glb")).unwrap());
        assert_eq!(std::fs::read_to_string(back.join(MANIFEST)).unwrap(), std::fs::read_to_string(dir.join(MANIFEST)).unwrap());
        drop(sealed);

        // A byte changed anywhere: the signature or the file fails.
        let mut bent = raw.clone();
        bent[12] ^= 1;
        std::fs::write(&out, &bent).unwrap();
        let sealed = mount(&out, std::slice::from_ref(&key)).unwrap();
        assert!(sealed.read("textures/sand.png").is_err() || sealed.read("scene.glb").is_err());
        drop(sealed);
        let mut bent = raw.clone();
        let near_end = bent.len() - 100;
        bent[near_end] ^= 1;
        std::fs::write(&out, &bent).unwrap();
        assert!(open_public(&out).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sealing_again_copies_what_did_not_change() {
        let root = folder("again");
        let dir = a_pack(&root, "1.0.0");
        let (signer, key, trust) = trusted_signer();
        let mount = |path: &Path, keys: &[DistributionKey]| mount_as(path, keys, &[trust]);
        let first = root.join("first.pak");
        let mut cache = HashCache::default();
        let one = seal(&dir, &first, &signer, &key, None, &mut cache, &mut |_| {}).unwrap();
        assert_eq!((one.reused, one.written), (0, 2));

        // One file changed, one added; the version moves on.
        std::fs::write(dir.join("scene.glb"), b"another scene".repeat(50)).unwrap();
        std::fs::write(dir.join("notes.txt"), b"new").unwrap();
        let manifest = std::fs::read_to_string(dir.join(MANIFEST)).unwrap().replace("1.0.0", "1.0.1");
        std::fs::write(dir.join(MANIFEST), manifest).unwrap();
        let previous = mount(&first, std::slice::from_ref(&key)).unwrap();
        // A new generation of the key: only the pack's key is wrapped anew.
        let next_key = DistributionKey::generate("test-g2").unwrap();
        let second = root.join("second.pak");
        let two = seal(&dir, &second, &signer, &next_key, Some(&previous), &mut cache, &mut |_| {})
            .unwrap();
        assert_eq!((two.reused, two.written), (1, 2));
        let opened = mount(&second, std::slice::from_ref(&next_key)).unwrap();
        assert_eq!(opened.read("textures/sand.png").unwrap(), vec![7u8; 5000]);
        assert_eq!(opened.read("scene.glb").unwrap(), b"another scene".repeat(50));
        assert_eq!(opened.public.manifest.version, "1.0.1");
        // The texture's ciphertext is the very same bytes.
        let old = &previous.entries()["textures/sand.png"];
        let new = &opened.entries()["textures/sand.png"];
        let bytes = |path: &Path, entry: &Entry| {
            std::fs::read(path).unwrap()[entry.offset as usize..(entry.offset + entry.length) as usize].to_vec()
        };
        assert_eq!(bytes(&first, old), bytes(&second, new));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keys_read_as_they_are_written() {
        let key = DistributionKey::generate("official-g1").unwrap();
        assert_eq!(DistributionKey::parse(&key.text()).unwrap().key, key.key);
        assert!(DistributionKey::parse("no-colon").is_err());
        assert!(DistributionKey::parse("bad id:00").is_err());
        let (secret, public) = generate_signer().unwrap();
        assert_eq!(
            hex(signer_from_hex(&secret).unwrap().verifying_key().as_bytes()),
            public
        );
    }
}
