//! `brt-pack`: packs as single files (`bevy_render_packs::pak`), and the
//! publisher's sealed packs, updates and catalog.
//!
//! ```text
//! brt-pack make <pack folder> [<out.pak>]      a pak of the pack in the folder (default: <id>.pak here)
//! brt-pack list <file.pak>                     what a pak or a sealed pack says of itself
//! brt-pack check <file.pak | folder>           read all of it and hold every file against its checksum
//! brt-pack unpack <file.pak> <packs folder>    install a pak: <packs folder>/<id>
//!
//! The publisher (its configuration: brt-publisher.toml here, or --config <file>):
//! brt-pack init [<name>]                       a configuration with a new secret (never committed)
//! brt-pack publish [<id> ...]                  seal what changed, make updates, sign the catalog
//! brt-pack prepare <pack folder> <out folder>
//!                                              the pack with its scene textures as Basis Universal (src/prepare.rs)
//! brt-pack seal <pack folder> <out.pak> [--previous <old.pak>]
//!                                              one sealed pack, copying what did not change from the old one
//! brt-pack unseal <file.pak> <folder>          a sealed pack as a folder again, to change it
//! brt-pack diff <old.pak> <new.pak> <out.brtpatch>
//!                                              the update from one seal of a pack to the next
//! brt-pack apply <old.pak> <update.brtpatch> [<out.pak>]
//!                                              apply an update (no key needed)
//! brt-pack catalog <catalog.json>              what a catalog lists, and whether it holds
//! brt-pack keyring <out.toml>                  what a build needs to open the packs, without the secret
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bevy_render_packs::publisher::Publisher;
use bevy_render_packs::{catalog, pak, patch, sealed};

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// Takes `--config <file>` out of the arguments; the configuration's path.
fn config_path(args: &mut Vec<String>) -> PathBuf {
    if let Some(at) = args.iter().position(|arg| arg == "--config")
        && at + 1 < args.len()
    {
        let path = PathBuf::from(args.remove(at + 1));
        args.remove(at);
        return path;
    }
    Publisher::path_in(Path::new("."))
}

/// Every generation of the publisher's distribution key up to the next one:
/// the publisher can open any pack it sealed.
fn publisher_keys(publisher: &Publisher) -> Result<Vec<sealed::DistributionKey>, String> {
    (0..=publisher.generation() + 1)
        .map(|generation| publisher.distribution(generation))
        .collect()
}

/// A sealed pack opened with the publisher's keys, trusting its own signer.
fn open_own(path: &Path, publisher: &Publisher) -> Result<sealed::Sealed, String> {
    let own = *publisher.signer()?.verifying_key().as_bytes();
    sealed::mount_as(path, &publisher_keys(publisher)?, &[own])
}

fn run(mut args: Vec<String>) -> Result<(), String> {
    let config = config_path(&mut args);
    // `--threads <n|all>`: the publishing work on more than a quarter of the cores.
    if let Some(at) = args.iter().position(|arg| arg == "--threads") {
        let value = args.get(at + 1).cloned().ok_or("--threads takes a number or `all`")?;
        let threads = bevy_render_packs::workers::parse(&value).ok_or("--threads takes a number or `all`")?;
        bevy_render_packs::workers::set(threads);
        args.drain(at..=at + 1);
    }
    // `publish --prepare-only`: the packs prepared into the publication, nothing sealed.
    let prepare_only = match args.iter().position(|arg| arg == "--prepare-only") {
        Some(at) => {
            args.remove(at);
            true
        }
        None => false,
    };
    let usage = "brt-pack make <pack folder> [<out.pak>] | list <file.pak> | check <file.pak | folder> | \
                 unpack <file.pak> <packs folder> | init [<name>] | publish [--prepare-only] [<id> ...] | \
                 prepare <pack folder> <out folder> | seal <pack folder> <out.pak> [--previous <old.pak>] | unseal <file.pak> <folder> | \
                 diff <old.pak> <new.pak> <out.brtpatch> | apply <old.pak> <update.brtpatch> [<out.pak>] | \
                 catalog <catalog.json>  (publisher commands take --config <file>; publish and prepare take --threads <n|all>)";
    let publisher = || Publisher::load(&config);
    match args.as_slice() {
        [command, rest @ ..] if command == "init" && rest.len() <= 1 => {
            if config.exists() {
                return Err(format!("{}: there already; not replaced", config.display()));
            }
            let name = rest.first().map_or("official", String::as_str);
            let new = Publisher::generate(name)?;
            std::fs::write(&config, new.text()?)
                .map_err(|error| format!("{}: {error}", config.display()))?;
            println!(
                "{}: publisher `{name}`, key generation {} now, rotating every {} days\n\
                 public key {}\n\
                 Put the public key into sealed::OFFICIAL_SIGNERS. Keep a copy of the file somewhere safe;\n\
                 never commit it.",
                config.display(),
                new.generation(),
                new.rotation.days,
                new.public_key()?
            );
            Ok(())
        }
        [command, ids @ ..] if command == "publish" => {
            let done = catalog::publish(&config, ids, prepare_only, &mut |line| {
                if !line.starts_with("  ") || line.starts_with("  version") {
                    eprintln!("{line}");
                }
            })?;
            for one in &done {
                match &one.written {
                    Some(written) => println!(
                        "{} {}: {} ({} files; {} copied as they were, {} sealed afresh ({}); {}{})",
                        one.id,
                        one.version,
                        one.what,
                        written.files,
                        written.reused,
                        written.written,
                        megabytes(written.written_bytes),
                        megabytes(written.sealed),
                        one.update_size
                            .map(|size| format!(", update {}", megabytes(size)))
                            .unwrap_or_default()
                    ),
                    None => println!("{} {}: {}", one.id, one.version, one.what),
                }
            }
            Ok(())
        }
        [command, folder, out] if command == "prepare" => {
            let threads = bevy_render_packs::workers::get();
            // What was encoded last time, beside the prepared copy (not in it).
            let stamps = Path::new(out).with_extension("prepare.json");
            let done = bevy_render_packs::prepare::prepare(
                Path::new(folder),
                Path::new(out),
                &stamps,
                threads,
                &|finished, total| {
                    if finished.is_multiple_of(10) || finished == total {
                        eprintln!("  {finished} of {total} textures");
                    }
                },
            )?;
            println!(
                "{out}: {} textures; {} encoded as Basis Universal ({} as authored, {} as written), {} kept from the last time",
                done.textures,
                done.encoded,
                megabytes(done.bytes_before),
                megabytes(done.bytes_after),
                done.kept
            );
            Ok(())
        }
        [command, folder, out, rest @ ..] if command == "seal" => {
            let publisher = publisher()?;
            let previous = match rest {
                [] => None,
                [flag, old] if flag == "--previous" => Some(open_own(Path::new(old), &publisher)?),
                _ => return Err(usage.into()),
            };
            let key = publisher.distribution(publisher.generation())?;
            let mut files = 0usize;
            let written = sealed::seal(
                Path::new(folder),
                Path::new(out),
                &publisher.signer()?,
                &key,
                previous.as_ref(),
                &mut sealed::HashCache::default(),
                &mut |_| {
                    files += 1;
                    if files.is_multiple_of(200) {
                        eprintln!("  {files} files");
                    }
                },
            )?;
            println!(
                "{}: {} {}, {} files, {} sealed as {}, key `{}`; {} copied from the previous seal",
                written.path.display(),
                written.id,
                written.version,
                written.files,
                megabytes(written.bytes),
                megabytes(written.sealed),
                key.id,
                written.reused
            );
            Ok(())
        }
        [command, file, folder] if command == "unseal" => {
            let open = open_own(Path::new(file), &publisher()?)?;
            let files = sealed::unseal(&open, Path::new(folder), &mut |_| {})?;
            println!("{}: {files} files and the manifest", folder);
            Ok(())
        }
        [command, old, new, out] if command == "diff" => {
            let publisher = publisher()?;
            let made = patch::make(
                &open_own(Path::new(old), &publisher)?,
                &open_own(Path::new(new), &publisher)?,
                Path::new(out),
            )?;
            println!(
                "{out}: {} {} -> {}, {} (of {}; {} kept from the old pack)",
                made.header.id,
                made.header.from_version,
                made.header.to_version,
                megabytes(made.size),
                megabytes(made.header.to_size),
                megabytes(made.kept)
            );
            Ok(())
        }
        [command, old, update, rest @ ..] if command == "apply" && rest.len() <= 1 => {
            let out = rest.first().map_or(old.as_str(), String::as_str);
            let header = patch::apply(Path::new(old), Path::new(update), Path::new(out))?;
            println!("{out}: {} {} -> {}", header.id, header.from_version, header.to_version);
            Ok(())
        }
        [command, out] if command == "keyring" => {
            let publisher = publisher()?;
            std::fs::write(out, publisher.keyring_text()?).map_err(|error| format!("{out}: {error}"))?;
            println!(
                "{out}: {} key generation(s), signer {}, for builds on other machines (move it as you would a password)",
                publisher.build_keyring()?.len(),
                publisher.public_key()?
            );
            Ok(())
        }
        [command, file] if command == "catalog" => {
            // A catalog on disk, and each demo's releases beside it.
            let bytes = std::fs::read(file).map_err(|error| format!("{file}: {error}"))?;
            let listed = catalog::verify(&bytes, false)?;
            let trusted = catalog::verify(&bytes, true).is_ok();
            println!(
                "{file}: sequence {}, {} demos, signed by {}{}",
                listed.sequence,
                listed.demos.len(),
                listed.publisher,
                if trusted { " (trusted)" } else { " (not trusted by this build)" }
            );
            let folder = Path::new(file).parent().unwrap_or(Path::new("."));
            for demo in &listed.demos {
                // Beside the catalog as it is served, or where publish wrote it.
                let path = Some(folder.join(&demo.releases))
                    .filter(|path| path.is_file())
                    .unwrap_or_else(|| folder.join("packs").join(&demo.id).join(catalog::RELEASES));
                let releases = std::fs::read(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| catalog::verify_releases(&bytes, &demo.id, &listed.publisher, false));
                match releases {
                    Ok(releases) => {
                        let taken = catalog::choose(&releases, catalog::READS).map(|release| release.version.clone());
                        println!(
                            "  {} ({}): releases sequence {}, this build takes {}",
                            demo.id,
                            demo.name,
                            releases.sequence,
                            taken.as_deref().unwrap_or("none")
                        );
                        for release in &releases.releases {
                            println!(
                                "    {} ({}): {}, needs {}, {} update(s)",
                                release.version,
                                release.published,
                                megabytes(release.size),
                                release.needs.join(" + "),
                                release.updates.len()
                            );
                        }
                    }
                    Err(error) => println!("  {}: {}: {error}", demo.id, path.display()),
                }
            }
            Ok(())
        }
        [command, folder, rest @ ..] if command == "make" && rest.len() <= 1 => {
            let folder = Path::new(folder);
            let out = match rest.first() {
                Some(out) => PathBuf::from(out),
                // By the pack's id, which is what a packs folder knows it by.
                None => {
                    let manifest =
                        std::fs::read_to_string(folder.join(bevy_render_packs::MANIFEST))
                            .map_err(|error| format!("{}: {error}", folder.display()))?;
                    let id = bevy_render_packs::parse(&manifest)?.id;
                    PathBuf::from(format!("{id}.{}", pak::EXTENSION))
                }
            };
            let mut files = 0usize;
            let written = pak::write(folder, &out, &mut |_| {
                files += 1;
                if files.is_multiple_of(200) {
                    eprintln!("  {files} files");
                }
            })?;
            println!(
                "{}: {} {}, {} files, {} as {} ({:.0}%)\nhash {}",
                written.path.display(),
                written.id,
                written.version,
                written.files,
                megabytes(written.bytes),
                megabytes(written.packed),
                written.packed as f64 / written.bytes.max(1) as f64 * 100.0,
                written.hash
            );
            Ok(())
        }
        [command, file] if command == "list" && sealed::is_sealed(Path::new(file)) => {
            let public = sealed::open_public(Path::new(file))?;
            println!(
                "{} {} ({}): sealed, key `{}`, signed by {}{}",
                public.manifest.id,
                public.manifest.version,
                public.manifest.name,
                public.key_id,
                public.signer,
                if public.official { " (official)" } else if public.trusted { " (trusted)" } else { "" }
            );
            Ok(())
        }
        [command, file] if command == "check" && sealed::is_sealed(Path::new(file)) => {
            // This build's keys; or the publisher's, where its configuration is.
            let open = match publisher() {
                Ok(publisher) => open_own(Path::new(file), &publisher)?,
                Err(_) => sealed::mount(Path::new(file), &sealed::distribution_keys())?,
            };
            let paths: Vec<String> = open.paths().cloned().collect();
            for path in &paths {
                open.read(path)?;
            }
            println!(
                "{} {}: sealed (key `{}`); all {} files open and are what was sealed",
                open.public.manifest.id,
                open.public.manifest.version,
                open.public.key_id,
                paths.len()
            );
            Ok(())
        }
        [command, file] if command == "list" => {
            let contents = pak::open(Path::new(file))?;
            println!(
                "{} {} ({}): {} files\nhash {}",
                contents.manifest.id,
                contents.manifest.version,
                contents.manifest.name,
                contents.files.len(),
                contents.hash
            );
            for (path, checksum) in &contents.files {
                println!("{checksum}  {path}");
            }
            Ok(())
        }
        // A pack folder: its manifest is read and checked as the engine reads it.
        [command, folder] if command == "check" && Path::new(folder).is_dir() => {
            let pack =
                bevy_render_packs::read(Path::new(folder), bevy_render_packs::Origin::Installed)?;
            println!(
                "{} {}: the manifest reads and passes its checks",
                pack.manifest.id, pack.manifest.version
            );
            Ok(())
        }
        [command, file] if command == "check" => {
            let contents = pak::check(Path::new(file), &mut |_| {})?;
            println!(
                "{} {}: all {} files are what their checksums say\nhash {}",
                contents.manifest.id,
                contents.manifest.version,
                contents.files.len(),
                contents.hash
            );
            Ok(())
        }
        [command, file, packs] if command == "unpack" => {
            let target = pak::unpack(Path::new(file), Path::new(packs), &mut |_| {})?;
            println!("installed in {}", target.display());
            Ok(())
        }
        _ => Err(usage.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
