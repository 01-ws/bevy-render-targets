//! `brt-pack`: packs as single files (`bevy_render_packs::pak`).
//!
//! ```text
//! brt-pack make <pack folder> [<out.pak>]   a pak of the pack in the folder (default: <id>.pak here)
//! brt-pack list <file.pak>                  what a pak says of itself
//! brt-pack check <file.pak>                 read all of it and hold every file against its checksum
//! brt-pack unpack <file.pak> <packs folder> install it: <packs folder>/<id>
//! brt-pack keygen <folder> [<key id>]       a publisher's signing key and a distribution key
//! brt-pack seal <pack folder> <out.pak> <signing key file> <distribution key file>
//!                                           an official pack: encrypted, signed, read in place
//! ```
//!
//! Keep the key files out of every repository. The signing key's public half
//! goes into `sealed::OFFICIAL_SIGNERS` (or `BRT_TRUSTED_SIGNERS`); the
//! distribution key into the publisher's builds as `BRT_SEAL_KEY` when they
//! are built.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bevy_render_packs::{pak, sealed};

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn run(args: &[String]) -> Result<(), String> {
    let usage = "brt-pack make <pack folder> [<out.pak>] | list <file.pak> | check <file.pak> | \
                 unpack <file.pak> <packs folder> | keygen <folder> [<key id>] | \
                 seal <pack folder> <out.pak> <signing key file> <distribution key file>";
    match args {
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
                if files % 200 == 0 {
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
        [command, folder, rest @ ..] if command == "keygen" && rest.len() <= 1 => {
            let folder = Path::new(folder);
            let id = rest.first().map_or("official-1", String::as_str);
            let signing = folder.join("publisher.key");
            let distribution = folder.join(format!("{id}.seal.key"));
            for path in [&signing, &distribution] {
                if path.exists() {
                    return Err(format!("{}: there already; not replaced", path.display()));
                }
            }
            std::fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
            let (secret, public) = sealed::generate_signer()?;
            std::fs::write(&signing, format!("{secret}\n"))
                .map_err(|error| format!("{}: {error}", signing.display()))?;
            let key = sealed::DistributionKey::generate(id)?;
            std::fs::write(&distribution, format!("{}\n", key.text()))
                .map_err(|error| format!("{}: {error}", distribution.display()))?;
            println!(
                "signing key       {}\npublic half       {public}\ndistribution key  {} ({id})\n\
                 Keep both files out of every repository.",
                signing.display(),
                distribution.display()
            );
            Ok(())
        }
        [command, folder, out, signing, distribution] if command == "seal" => {
            let read = |path: &String| {
                std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))
            };
            let signer = sealed::signer_from_hex(&read(signing)?)?;
            let key = sealed::DistributionKey::parse(&read(distribution)?)?;
            let mut files = 0usize;
            let written = sealed::seal(Path::new(folder), Path::new(out), &signer, &key, &mut |_| {
                files += 1;
                if files % 200 == 0 {
                    eprintln!("  {files} files");
                }
            })?;
            println!(
                "{}: {} {}, {} files, {} sealed as {}, key `{}`",
                written.path.display(),
                written.id,
                written.version,
                written.files,
                megabytes(written.bytes),
                megabytes(written.sealed),
                key.id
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
            let open = sealed::mount(Path::new(file), &sealed::distribution_keys())?;
            let paths: Vec<String> = open.paths().cloned().collect();
            for path in &paths {
                open.read(path)?;
            }
            println!(
                "{} {}: sealed; all {} files open and are what was sealed",
                open.public.manifest.id,
                open.public.manifest.version,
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
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
