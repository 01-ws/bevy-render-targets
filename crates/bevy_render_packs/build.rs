//! Builds in what opens the publisher's sealed packs, from its configuration
//! (`brt-publisher.toml` at the workspace's root, or `BRT_PUBLISHER_CONFIG`),
//! when the build has one: the generations of the distribution key a build
//! carries (each masked, so no key sits in the binary as it is), the signer's
//! public key, and the catalog's address. Without the configuration, a
//! keyring (`brt-keyring.toml` beside it, or `BRT_KEYRING`; `brt-pack keyring`
//! writes one) gives the same without the secret: for machines that build
//! but do not publish. Without either nothing is built in, and sealed packs
//! list without opening.

use std::path::PathBuf;

#[path = "src/keyderive.rs"]
mod keyderive;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let config = std::env::var_os("BRT_PUBLISHER_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../brt-publisher.toml"));
    let keyring = std::env::var_os("BRT_KEYRING")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../brt-keyring.toml"));
    println!("cargo:rerun-if-env-changed=BRT_KEYRING");
    println!("cargo:rerun-if-changed={}", keyring.display());
    println!("cargo:rerun-if-env-changed=BRT_PUBLISHER_CONFIG");
    println!("cargo:rerun-if-env-changed=BRT_CATALOG_URL");
    println!("cargo:rerun-if-changed={}", config.display());
    println!("cargo:rerun-if-changed=src/keyderive.rs");

    let mut keys = String::new();
    let mut signer = "None".to_string();
    let mut catalog = std::env::var("BRT_CATALOG_URL")
        .ok()
        .filter(|url| !url.is_empty());
    let found = std::fs::read_to_string(&config)
        .map(|text| (ring(&text), config.clone()))
        .or_else(|_| std::fs::read_to_string(&keyring).map(|text| (from_keyring(&text), keyring.clone())));
    if let Ok((parsed, from)) = found {
        let config = from;
        match parsed {
            Ok((ring, public, base_url)) => {
                for (id, key) in ring {
                    let mut mask = [0u8; 32];
                    getrandom::fill(&mut mask).expect("random bytes");
                    let masked: Vec<u8> = key.iter().zip(mask).map(|(k, m)| k ^ m).collect();
                    keys.push_str(&format!("    ({id:?}, {masked:?}, {mask:?}),\n"));
                }
                signer = format!("Some({public:?})");
                if catalog.is_none() && !base_url.is_empty() {
                    // The catalog of format 2 (bevy_render_packs::catalog::FILE).
                    catalog = Some(format!("{}/catalog-v2.json", base_url.trim_end_matches('/')));
                }
            }
            Err(error) => println!("cargo:warning={}: {error}", config.display()),
        }
    }
    let catalog = match catalog {
        Some(url) => format!("Some({url:?})"),
        None => "None".into(),
    };
    let code = format!(
        "/// Generations of the distribution key: id, the key masked, the mask.\n\
         pub(crate) const KEYS: &[(&str, [u8; 32], [u8; 32])] = &[\n{keys}];\n\
         /// The publisher's public key, in hex.\n\
         pub(crate) const SIGNER: Option<&str> = {signer};\n\
         /// Where the publisher's catalog is.\n\
         pub(crate) const CATALOG_URL: Option<&str> = {catalog};\n"
    );
    std::fs::write(out.join("keyring.rs"), code).expect("keyring.rs");
}

type Ring = (Vec<(String, [u8; 32])>, String, String);

/// A keyring file: the keys, the signer and the catalog's address, as they are.
fn from_keyring(text: &str) -> Result<Ring, String> {
    let table: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
    let keyring = table.get("keyring").and_then(|v| v.as_table()).ok_or("no [keyring]")?;
    let signer = keyring.get("signer").and_then(|v| v.as_str()).ok_or("no signer")?.to_string();
    let catalog = keyring.get("catalog_url").and_then(|v| v.as_str()).unwrap_or_default();
    // The catalog's address names the file; the ring carries the folder it is in.
    let base = catalog
        .strip_suffix("/catalog-v2.json")
        .or_else(|| catalog.strip_suffix("/catalog.json"))
        .unwrap_or(catalog)
        .to_string();
    let mut ring = Vec::new();
    for key in keyring.get("key").and_then(|v| v.as_array()).ok_or("no [[keyring.key]]")? {
        let id = key.get("id").and_then(|v| v.as_str()).ok_or("a key without an id")?;
        let hex = key.get("key").and_then(|v| v.as_str()).ok_or("a key without its key")?;
        if hex.len() != 64 {
            return Err(format!("key `{id}` is not 32 bytes in hex"));
        }
        let mut bytes = [0u8; 32];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).map_err(|_| format!("key `{id}` is not hex"))?;
        }
        ring.push((id.to_string(), bytes));
    }
    Ok((ring, signer, base))
}

/// The keys a build carries, the signer's public key and the CDN's address.
fn ring(text: &str) -> Result<Ring, String> {
    let table: toml::Table = toml::from_str(text).map_err(|error| error.to_string())?;
    let identity = table.get("identity").and_then(|v| v.as_table()).ok_or("no [identity]")?;
    let name = identity.get("name").and_then(|v| v.as_str()).ok_or("no [identity] name")?;
    let secret_hex = identity.get("secret").and_then(|v| v.as_str()).ok_or("no [identity] secret")?;
    let mut secret = [0u8; 32];
    if secret_hex.len() != 64 {
        return Err("[identity] secret is 32 bytes in hex".into());
    }
    for (at, byte) in secret.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&secret_hex[at * 2..at * 2 + 2], 16)
            .map_err(|_| "[identity] secret is 32 bytes in hex")?;
    }
    let rotation = table.get("rotation").and_then(|v| v.as_table());
    let get = |key: &str| rotation.and_then(|r| r.get(key));
    let enabled = get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
    let start = get("start").and_then(|v| v.as_str()).unwrap_or("2026-12-15");
    let days = get("days").and_then(|v| v.as_integer()).unwrap_or(90).max(0) as u32;
    let keep = get("keep").and_then(|v| v.as_integer()).unwrap_or(4).max(1) as u32;
    let current = if enabled {
        let start = keyderive::days_from_date(start).ok_or("[rotation] start is YYYY-MM-DD")?;
        keyderive::generation_on(keyderive::today(), start, days)
    } else {
        0
    };
    let (first, last) = if enabled {
        (current.saturating_sub(keep - 1), current + 1)
    } else {
        (0, 0)
    };
    let ring = (first..=last)
        .map(|generation| {
            (
                keyderive::key_id(name, generation),
                keyderive::distribution_key(&secret, generation),
            )
        })
        .collect();
    let seed = keyderive::signing_seed(&secret);
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key();
    let public: String = public.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    let base_url = table
        .get("publish")
        .and_then(|v| v.as_table())
        .and_then(|p| p.get("base_url"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    Ok((ring, public, base_url))
}
