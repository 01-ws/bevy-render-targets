//! Sealed packs: an official pack as one file that is read where it lies and
//! cannot simply be unpacked.
//!
//! A [`pak`](crate::pak) is a ZIP anyone can open: right for a community
//! pack, which people build, pass on and look into. An official pack (the
//! demos a publisher ships, its artists' work) is sealed instead:
//!
//! - **Every file is encrypted** (ChaCha20-Poly1305) under a key of its own,
//!   made when the pack is sealed. The names of the files are in an index
//!   that is encrypted too; each entry carries its file's SHA-256, checked as
//!   the file is read.
//! - **The pack's key is wrapped** with a distribution key that the
//!   publisher's builds carry (compiled in from `BRT_SEAL_KEY` when they are
//!   built, never in the source). A build without it lists the pack as
//!   one that needs the publisher's build, and nothing more.
//! - **It is signed** (Ed25519) by its publisher: the manifest, the wrapped
//!   key and the index, so nothing in them can be changed without the
//!   signature failing. A pack signed by a key of [`OFFICIAL_SIGNERS`] is
//!   official; `BRT_TRUSTED_SIGNERS` adds signers a machine trusts.
//! - **It is read in place**: [`PacksReader`] serves its files to the asset
//!   server out of the file, decrypted in memory. Nothing is written to disk,
//!   so an installed pack does not take its size twice.
//!
//! What it is not: secret from someone who takes the distribution key out of
//! a build, or the pictures out of the GPU. It keeps a downloaded pack from
//! being unzipped and its files reused, as a benchmark's packs are, and it
//! says whose a pack is.
//!
//! The manifest stays readable (a menu shows the pack before it is opened).
//!
//! ```text
//! "BRTSEAL1"
//! u32 length, pack.toml                        the manifest, as text
//! u32 length, seal (TOML)                      format, key id, wrapped key, signer, index nonce
//! u32 length, index (encrypted JSON)           every file: offset, length, nonce, SHA-256
//! 64 bytes, signature                          Ed25519 over the SHA-256 of all of the above
//! the files, encrypted, one after another
//! ```

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::{MANIFEST, Manifest, parse, safe_relative};

/// What a sealed pack's file starts with.
pub const MAGIC: &[u8; 8] = b"BRTSEAL1";
/// The format of a seal.
const FORMAT: u32 = 2;

/// The publishers whose packs are official: their signing keys' public
/// halves, in hex. A public key is not a secret; the private half is kept
/// by the publisher, outside any repository.
pub const OFFICIAL_SIGNERS: &[&str] = &[
    // The publisher's key goes here (`brt-pack keygen`): none yet.
];

/// A distribution key: what the packs' own keys are wrapped with.
#[derive(Clone)]
pub struct DistributionKey {
    /// Which key: written into a pack, so a build knows whether it has it.
    pub id: String,
    pub key: [u8; 32],
}

impl std::fmt::Debug for DistributionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DistributionKey({})", self.id)
    }
}

impl DistributionKey {
    /// `<id>:<64 hex digits>`, as `BRT_SEAL_KEY` and a key file hold it.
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
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|error| error.to_string())?;
        Self::parse(&format!("{id}:{}", hex(&key)))
    }

    pub fn text(&self) -> String {
        format!("{}:{}", self.id, hex(&self.key))
    }
}

/// The distribution keys this build has: the one compiled in from
/// `BRT_SEAL_KEY` when it was built, and one `BRT_SEAL_KEY` names as it runs
/// (a test machine's).
pub fn distribution_keys() -> Vec<DistributionKey> {
    let mut keys = Vec::new();
    if let Some(text) = option_env!("BRT_SEAL_KEY")
        && let Ok(key) = DistributionKey::parse(text)
    {
        keys.push(key);
    }
    if let Ok(text) = std::env::var("BRT_SEAL_KEY")
        && let Ok(key) = DistributionKey::parse(&text)
        && !keys.iter().any(|known| known.id == key.id)
    {
        keys.push(key);
    }
    keys
}

/// The signers this machine trusts: [`OFFICIAL_SIGNERS`] and those
/// `BRT_TRUSTED_SIGNERS` names (hex, separated by commas).
pub fn trusted_signers() -> Vec<[u8; 32]> {
    let extra = std::env::var("BRT_TRUSTED_SIGNERS").unwrap_or_default();
    OFFICIAL_SIGNERS
        .iter()
        .copied()
        .chain(extra.split(',').map(str::trim).filter(|hex| !hex.is_empty()))
        .filter_map(from_hex::<32>)
        .collect()
}

/// A new signing key for a publisher: its secret, and its public half in
/// hex (for [`OFFICIAL_SIGNERS`] or `BRT_TRUSTED_SIGNERS`).
pub fn generate_signer() -> Result<(String, String), String> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|error| error.to_string())?;
    let key = SigningKey::from_bytes(&seed);
    Ok((hex(&seed), hex(key.verifying_key().as_bytes())))
}

/// A signing key from its secret in hex.
pub fn signer_from_hex(text: &str) -> Result<SigningKey, String> {
    from_hex::<32>(text.trim())
        .map(|seed| SigningKey::from_bytes(&seed))
        .ok_or_else(|| "a signing key is 32 bytes in hex".into())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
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

/// One file of a sealed pack.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
struct Entry {
    /// Where its ciphertext starts, after the signature, and how long it is.
    offset: u64,
    length: u64,
    nonce: String,
    /// The SHA-256 of what it decrypts to.
    sha256: String,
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
    pub bytes: u64,
    pub sealed: u64,
}

/// Whether the file at `path` is a sealed pack.
pub fn is_sealed(path: &Path) -> bool {
    let mut head = [0u8; 8];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && &head == MAGIC
}

fn files_of(dir: &Path, under: &str, into: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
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
            files_of(&entry.path(), &path, into)?;
        } else {
            into.push(path);
        }
    }
    Ok(())
}

/// Seals the pack in `dir` into `out`: its files encrypted under a new key,
/// that key wrapped with `distribution`, the whole signed by `signer`.
pub fn seal(
    dir: &Path,
    out: &Path,
    signer: &SigningKey,
    distribution: &DistributionKey,
    progress: &mut dyn FnMut(&str),
) -> Result<SealedWritten, String> {
    let manifest_text = std::fs::read_to_string(dir.join(MANIFEST))
        .map_err(|error| format!("{}: {error}", dir.join(MANIFEST).display()))?;
    let manifest = parse(&manifest_text)?;
    let mut paths = Vec::new();
    files_of(dir, "", &mut paths)?;
    paths.sort();
    paths.retain(|path| path != MANIFEST);

    let content_key = random::<32>()?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&content_key));
    let mut files = BTreeMap::new();
    let mut blobs: Vec<Vec<u8>> = Vec::new();
    let mut offset = 0u64;
    let mut bytes = 0u64;
    for path in &paths {
        if !safe_relative(path) {
            return Err(format!("`{path}`: not a name a pack's file can have"));
        }
        progress(path);
        let plain = std::fs::read(dir.join(path)).map_err(|error| format!("{path}: {error}"))?;
        bytes += plain.len() as u64;
        let nonce = random::<12>()?;
        let sealed = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &plain,
                    aad: path.as_bytes(),
                },
            )
            .map_err(|_| format!("{path}: could not be encrypted"))?;
        files.insert(
            path.clone(),
            Entry {
                offset,
                length: sealed.len() as u64,
                nonce: hex(&nonce),
                sha256: hex(&Sha256::digest(&plain)),
            },
        );
        offset += sealed.len() as u64;
        blobs.push(sealed);
    }
    let index = serde_json::to_vec(&Index {
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        files,
    })
    .map_err(|error| error.to_string())?;
    let index_nonce = random::<12>()?;
    let index_sealed = cipher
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
                msg: &content_key,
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

    let mut head = Vec::new();
    head.extend_from_slice(MAGIC);
    for part in [manifest_text.as_bytes(), seal_text.as_bytes(), &index_sealed] {
        head.extend_from_slice(&(part.len() as u32).to_le_bytes());
        head.extend_from_slice(part);
    }
    let signature = signer.sign(&Sha256::digest(&head));

    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let file = File::create(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let mut writer = BufWriter::new(file);
    let write = |writer: &mut BufWriter<File>, bytes: &[u8]| {
        writer
            .write_all(bytes)
            .map_err(|error| format!("{}: {error}", out.display()))
    };
    write(&mut writer, &head)?;
    write(&mut writer, &signature.to_bytes())?;
    for blob in &blobs {
        write(&mut writer, blob)?;
    }
    writer
        .flush()
        .map_err(|error| format!("{}: {error}", out.display()))?;
    Ok(SealedWritten {
        path: out.to_path_buf(),
        id: manifest.id,
        version: manifest.version,
        files: paths.len(),
        bytes,
        sealed: std::fs::metadata(out).map_or(0, |meta| meta.len()),
    })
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
    /// Whether the signature holds and the signer is one this machine
    /// trusts ([`trusted_signers`]).
    pub trusted: bool,
    /// Whether the signer is a publisher of [`OFFICIAL_SIGNERS`].
    pub official: bool,
    seal: SealParts,
}

#[derive(Clone, Debug)]
struct SealParts {
    wrapped_key: String,
    index_nonce: String,
    index: Vec<u8>,
    data_start: u64,
}

fn read_part(file: &mut File, path: &Path) -> Result<Vec<u8>, String> {
    let mut length = [0u8; 4];
    file.read_exact(&mut length)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let length = u32::from_le_bytes(length) as usize;
    if length > 1 << 30 {
        return Err(format!("{}: not a sealed pack", path.display()));
    }
    let mut part = vec![0u8; length];
    file.read_exact(&mut part)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(part)
}

/// Reads what a sealed pack says of itself, and checks its signature.
pub fn open_public(path: &Path) -> Result<Public, String> {
    let mut file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if &magic != MAGIC {
        return Err(format!("{}: not a sealed pack", path.display()));
    }
    let manifest_bytes = read_part(&mut file, path)?;
    let seal_bytes = read_part(&mut file, path)?;
    let index = read_part(&mut file, path)?;
    let mut signature = [0u8; 64];
    file.read_exact(&mut signature)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let data_start = file
        .stream_position()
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

    let mut head = Vec::new();
    head.extend_from_slice(MAGIC);
    for part in [&manifest_bytes, &seal_bytes, &index] {
        head.extend_from_slice(&(part.len() as u32).to_le_bytes());
        head.extend_from_slice(part);
    }
    let signer = from_hex::<32>(&seal.signer)
        .ok_or_else(|| format!("{}: its signer is not a key", path.display()))?;
    let holds = VerifyingKey::from_bytes(&signer)
        .map(|key| {
            key.verify(&Sha256::digest(&head), &Signature::from_bytes(&signature))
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
        seal: SealParts {
            wrapped_key: seal.wrapped_key,
            index_nonce: seal.index_nonce,
            index,
            data_start,
        },
    })
}

/// A sealed pack, open: its files can be read.
pub struct Sealed {
    pub path: PathBuf,
    pub public: Public,
    cipher: ChaCha20Poly1305,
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
    let public = open_public(path)?;
    if !public.trusted {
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
    let content_key = ChaCha20Poly1305::new(Key::from_slice(&key.key))
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &wrapped_bytes,
                aad: key.id.as_bytes(),
            },
        )
        .map_err(|_| format!("{}: its key does not open with key `{}`", path.display(), key.id))?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&content_key));
    let index_nonce = from_hex::<12>(&public.seal.index_nonce)
        .ok_or_else(|| format!("{}: its index nonce is not hex", path.display()))?;
    let index = cipher
        .decrypt(
            Nonce::from_slice(&index_nonce),
            Payload {
                msg: &public.seal.index,
                aad: public.manifest_text.as_bytes(),
            },
        )
        .map_err(|_| format!("{}: its index does not open", path.display()))?;
    let index: Index =
        serde_json::from_slice(&index).map_err(|error| format!("{}: {error}", path.display()))?;
    if index.id != public.manifest.id || index.version != public.manifest.version {
        return Err(format!("{}: its index is another pack's", path.display()));
    }
    Ok(Sealed {
        path: path.to_path_buf(),
        public,
        cipher,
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
        file.seek(SeekFrom::Start(self.public.seal.data_start + entry.offset))
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
        let mut sealed = vec![0u8; entry.length as usize];
        file.read_exact(&mut sealed)
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
        let nonce = from_hex::<12>(&entry.nonce)
            .ok_or_else(|| format!("{}: `{path}`'s nonce is not hex", self.path.display()))?;
        let plain = self
            .cipher
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &sealed,
                    aad: path.as_bytes(),
                },
            )
            .map_err(|_| format!("{}: `{path}` does not open", self.path.display()))?;
        if hex(&Sha256::digest(&plain)) != entry.sha256 {
            return Err(format!(
                "{}: `{path}` is not what was sealed",
                self.path.display()
            ));
        }
        Ok(plain)
    }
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
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brt-sealed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn a_pack(root: &Path) -> PathBuf {
        let dir = root.join("small");
        std::fs::create_dir_all(dir.join("textures")).unwrap();
        std::fs::write(
            dir.join(MANIFEST),
            "format = 1\nid = \"small\"\nname = \"Small\"\nversion = \"1.0.0\"\nlicense = \"x\"\n\n[[file]]\npath = \"scene.glb\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("scene.glb"), b"glTF and then some").unwrap();
        std::fs::write(dir.join("textures/sand.png"), vec![7u8; 5000]).unwrap();
        dir
    }

    #[test]
    fn a_sealed_pack_opens_with_its_key_and_its_signer_and_not_otherwise() {
        let root = folder("open");
        let dir = a_pack(&root);
        let (secret, public) = generate_signer().unwrap();
        let signer = signer_from_hex(&secret).unwrap();
        let key = DistributionKey::generate("test-1").unwrap();
        let out = root.join("small.pak");
        let written = seal(&dir, &out, &signer, &key, &mut |_| {}).unwrap();
        assert_eq!(written.files, 2);
        assert!(is_sealed(&out));

        // Its files are not in it as they are: neither a name nor the bytes.
        let raw = std::fs::read(&out).unwrap();
        let find = |needle: &[u8]| raw.windows(needle.len()).any(|window| window == needle);
        assert!(!find(b"textures/sand.png"));
        assert!(!find(b"glTF and then some"));
        // Its manifest is.
        assert!(find(b"name = \"Small\""));

        // Untrusted signer: not opened.
        assert!(mount(&out, std::slice::from_ref(&key)).unwrap_err().contains("trust"));
        // SAFETY: tests in this module run with the variable set as they need it.
        unsafe { std::env::set_var("BRT_TRUSTED_SIGNERS", &public) };
        let public_view = open_public(&out).unwrap();
        assert!(public_view.trusted && !public_view.official);
        assert_eq!(public_view.key_id, "test-1");
        // Without the key: listed, not opened.
        assert!(mount(&out, &[]).unwrap_err().contains("publisher's build"));
        let other = DistributionKey::generate("test-1").unwrap();
        assert!(mount(&out, &[other]).is_err());

        let sealed = mount(&out, std::slice::from_ref(&key)).unwrap();
        assert_eq!(sealed.read("scene.glb").unwrap(), b"glTF and then some");
        assert_eq!(sealed.read("textures/sand.png").unwrap(), vec![7u8; 5000]);
        assert!(sealed.has("textures/sand.png") && !sealed.has("missing.png"));
        assert!(sealed.read(MANIFEST).unwrap().starts_with(b"format = 1"));

        // A byte changed anywhere: the signature or the file fails.
        let mut bent = raw.clone();
        let last = bent.len() - 3;
        bent[last] ^= 1;
        std::fs::write(&out, &bent).unwrap();
        let sealed = mount(&out, std::slice::from_ref(&key)).unwrap();
        assert!(sealed.read("textures/sand.png").is_err() || sealed.read("scene.glb").is_err());
        let mut bent = raw.clone();
        bent[20] ^= 1;
        std::fs::write(&out, &bent).unwrap();
        assert!(open_public(&out).is_err());
        unsafe { std::env::remove_var("BRT_TRUSTED_SIGNERS") };
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keys_read_as_they_are_written() {
        let key = DistributionKey::generate("official-1").unwrap();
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
