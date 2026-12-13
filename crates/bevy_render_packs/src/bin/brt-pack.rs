//! `brt-pack`: packs as single files (`bevy_render_packs::pak`).
//!
//! ```text
//! brt-pack make <pack folder> [<out.pak>]   a pak of the pack in the folder (default: <id>.pak here)
//! brt-pack list <file.pak>                  what a pak says of itself
//! brt-pack check <file.pak>                 read all of it and hold every file against its checksum
//! brt-pack unpack <file.pak> <packs folder> install it: <packs folder>/<id>
//! ```

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bevy_render_packs::pak;

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn run(args: &[String]) -> Result<(), String> {
    let usage = "brt-pack make <pack folder> [<out.pak>] | list <file.pak> | check <file.pak> | \
                 unpack <file.pak> <packs folder>";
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
