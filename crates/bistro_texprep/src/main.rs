//! Adds full mip chains to the Bistro textures.
//!
//! The qian-o glTF/KTX2 conversion ships every texture as a single-level UASTC
//! KTX2 (Zstandard supercompressed). Without mips, every texture is sampled at
//! full resolution at any distance:
//!
//! - High-frequency textures alias into sparkling dots. The pharmacy sign's
//!   emissive map is an LED-dot grid, so with HDR emission and bloom it turns
//!   into hundreds of flickering points across the map.
//! - Minified 2048x2048 fetches thrash the texture cache, which is the worst
//!   case for bandwidth-starved integrated GPUs (Iris Xe).
//!
//! This tool rewrites each single-level UASTC KTX2 as a BC7 KTX2 with a full
//! mip chain:
//!
//! - level 0 is transcoded from the original UASTC blocks (no re-encode);
//! - level 1 is box-filtered from level 0 (in linear light for sRGB data);
//! - levels 2.. are generated and encoded by basisu (UASTC), then transcoded
//!   to BC7.
//!
//! BC7 is what Bevy transcodes UASTC to on desktop anyway, so the GPU format
//! and memory are unchanged; load time drops because nothing is transcoded at
//! runtime any more.
//!
//! ```text
//! cargo run -p bistro_texprep --release -- packs/bistro/Textures
//! ```
//!
//! It also completes the normal maps. They hold X and Y only (blue is 0 in
//! every texel), which a shader that reads three channels takes for a normal
//! pointing into the surface. Blue is rebuilt as `sqrt(1 - x² - y²)`; level 0
//! of a normal map is therefore encoded again, at basisu's default quality.
//!
//! Originals are moved to `<dir>.nomips` unless `--no-backup` is given.
//! Already-processed files (more than one level) are skipped, so the tool is
//! idempotent. `--redo-normals` converts the `*_Normal.ktx2` files again from
//! their originals in `<dir>.nomips`, for textures that were processed before
//! the tool completed normal maps.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use basis_universal::{
    BasisTextureFormat, ColorSpace, Compressor, CompressorParams, DecodeFlags,
    LowLevelUastcTranscoder, SliceParametersUastc, TranscodeParameters, Transcoder,
    TranscoderBlockFormat, TranscoderTextureFormat,
};

/// `VK_FORMAT_BC7_UNORM_BLOCK`. Bevy decides sRGB from how the glTF uses the
/// texture, not from the format, exactly as it does for UASTC.
const VK_FORMAT_BC7_UNORM_BLOCK: u32 = 145;
const KHR_DF_MODEL_BC7: u32 = 134;
const KHR_DF_PRIMARIES_BT709: u32 = 1;
const KHR_DF_TRANSFER_LINEAR: u32 = 1;
const KHR_DF_TRANSFER_SRGB: u32 = 2;
const KTX2_IDENTIFIER: [u8; 12] = [
    0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
];

fn main() {
    let mut dir = None;
    let mut backup = true;
    let mut redo_normals = false;
    let mut threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-backup" => backup = false,
            "--redo-normals" => redo_normals = true,
            "--threads" => {
                threads = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .expect("--threads <n>")
            }
            "-h" | "--help" => {
                println!(
                    "usage: bistro_texprep [--no-backup] [--redo-normals] [--threads N] <Textures dir>"
                );
                return;
            }
            other => dir = Some(PathBuf::from(other)),
        }
    }
    let dir = dir.unwrap_or_else(|| PathBuf::from("packs/bistro/Textures"));
    if !dir.is_dir() {
        // Checked first: started from the wrong folder (say, double-clicked in
        // target/release), it must not create anything.
        eprintln!(
            "bistro_texprep: {} not found. This is a build tool for the Bistro textures, run by\n\
             scripts/fetch_bistro.ps1 from the workspace root; the demo does not need it.\n\
             usage: bistro_texprep [--no-backup] [--redo-normals] [--threads N] <Textures dir>",
            dir.display()
        );
        std::process::exit(2);
    }
    let backup_dir = backup.then(|| {
        let mut name = dir.file_name().unwrap().to_os_string();
        name.push(".nomips");
        dir.with_file_name(name)
    });
    if let Some(backup_dir) = &backup_dir {
        std::fs::create_dir_all(backup_dir).expect("create backup dir");
    }

    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "ktx2"))
        .collect();
    // Biggest first, so the slowest files do not end up alone at the end.
    files.sort_by_key(|path| std::cmp::Reverse(std::fs::metadata(path).map_or(0, |m| m.len())));

    basis_universal::encoder_init();
    basis_universal::transcoder_init();

    let next = AtomicUsize::new(0);
    let report = Mutex::new(Report::default());
    let started = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads.max(1) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(index) else { break };
                    let outcome = process(path, backup_dir.as_deref(), redo_normals);
                    let mut report = report.lock().unwrap();
                    match &outcome {
                        Ok(Outcome::Converted { levels }) => {
                            report.converted += 1;
                            println!(
                                "[{}/{}] {} -> {levels} levels",
                                index + 1,
                                files.len(),
                                path.file_name().unwrap().to_string_lossy()
                            );
                        }
                        Ok(Outcome::Skipped(why)) => {
                            report.skipped += 1;
                            if !why.is_empty() {
                                println!(
                                    "[{}/{}] {}: skipped ({why})",
                                    index + 1,
                                    files.len(),
                                    path.file_name().unwrap().to_string_lossy()
                                );
                            }
                        }
                        Err(error) => {
                            report.failed += 1;
                            eprintln!(
                                "[{}/{}] {}: FAILED: {error}",
                                index + 1,
                                files.len(),
                                path.display()
                            );
                        }
                    }
                }
            });
        }
    });
    let report = report.into_inner().unwrap();
    println!(
        "done in {:.1}s: {} converted, {} skipped, {} failed",
        started.elapsed().as_secs_f32(),
        report.converted,
        report.skipped,
        report.failed
    );
    if report.failed > 0 {
        std::process::exit(1);
    }
}

#[derive(Default)]
struct Report {
    converted: usize,
    skipped: usize,
    failed: usize,
}

enum Outcome {
    Converted { levels: usize },
    Skipped(&'static str),
}

/// Whether `path` is one of the Bistro normal maps, going by its name.
fn is_normal_map(path: &Path) -> bool {
    path.file_stem()
        .is_some_and(|stem| stem.to_string_lossy().ends_with("_Normal"))
}

/// Fills in blue for a normal map that holds X and Y only.
fn complete_normals(rgba: &mut [u8]) {
    for texel in rgba.as_chunks_mut::<4>().0 {
        let x = texel[0] as f32 / 127.5 - 1.0;
        let y = texel[1] as f32 / 127.5 - 1.0;
        let z = (1.0 - x * x - y * y).max(0.0).sqrt();
        texel[2] = ((z * 0.5 + 0.5) * 255.0 + 0.5) as u8;
    }
}

fn process(path: &Path, backup_dir: Option<&Path>, redo_normals: bool) -> Result<Outcome, String> {
    // Again from the original, for a normal map converted before blue was rebuilt.
    let original = backup_dir
        .filter(|_| redo_normals && is_normal_map(path))
        .map(|dir| dir.join(path.file_name().unwrap()))
        .filter(|original| original.is_file());
    let bytes = std::fs::read(original.as_deref().unwrap_or(path)).map_err(|e| e.to_string())?;
    let reader = ktx2::Reader::new(&bytes[..]).map_err(|e| format!("parse: {e:?}"))?;
    let header = reader.header();
    if header.level_count > 1 {
        return Ok(Outcome::Skipped(if original.is_some() {
            "its original has mips already"
        } else {
            ""
        }));
    }
    if header.format.is_some() {
        return Ok(Outcome::Skipped("not UASTC"));
    }
    let (width, height) = (header.pixel_width, header.pixel_height);
    if width < 4 || height < 4 {
        return Ok(Outcome::Skipped("smaller than one block"));
    }
    let srgb = matches!(
        reader.transfer_function(),
        Some(ktx2::TransferFunction::SRGB)
    );

    let level0 = reader.levels().next().ok_or("no level 0")?;
    let uastc = match header.supercompression_scheme {
        None => level0.data.to_vec(),
        Some(ktx2::SupercompressionScheme::Zstandard) => {
            use std::io::Read;
            let mut data = level0.data;
            let mut decoder = ruzstd::decoding::StreamingDecoder::new(&mut data)
                .map_err(|e| format!("zstd: {e:?}"))?;
            let mut out = Vec::new();
            decoder.read_to_end(&mut out).map_err(|e| e.to_string())?;
            out
        }
        Some(other) => return Err(format!("unsupported supercompression {other:?}")),
    };

    let blocks = |w: u32, h: u32| (w.div_ceil(4), h.div_ceil(4));
    let (bx, by) = blocks(width, height);
    if uastc.len() != (bx * by * 16) as usize {
        return Err(format!(
            "level 0 is {} bytes, expected {} UASTC bytes",
            uastc.len(),
            bx * by * 16
        ));
    }
    let slice = || SliceParametersUastc {
        num_blocks_x: bx,
        num_blocks_y: by,
        has_alpha: true,
        original_width: width,
        original_height: height,
    };
    dbg_step("uastc read");
    let low_level = LowLevelUastcTranscoder::new();
    let bc7_level0 = low_level
        .transcode_slice(
            &uastc,
            slice(),
            DecodeFlags::HIGH_QUALITY,
            TranscoderBlockFormat::BC7,
        )
        .map_err(|e| format!("UASTC->BC7: {e:?}"))?;
    // basis-universal 0.3.1 passes the row pitch of uncompressed output in
    // *blocks* (width / 4) where basisu expects pixels, and basisu then writes
    // past the buffer. Telling the wrapper the width is 4x makes its pitch come
    // out as `width` pixels; basisu only uses the pitch and row count for
    // uncompressed output, so the decode itself is unchanged.
    let mut rgba0 = low_level
        .transcode_slice(
            &uastc,
            SliceParametersUastc {
                original_width: width * 4,
                ..slice()
            },
            DecodeFlags::HIGH_QUALITY,
            TranscoderBlockFormat::RGBA32,
        )
        .map_err(|e| format!("UASTC->RGBA: {e:?}"))?;
    if rgba0.len() != (width * height * 4) as usize {
        return Err(format!("RGBA decode is {} bytes", rgba0.len()));
    }

    if let Some(dir) = std::env::var_os("TEXPREP_DUMP") {
        let name = path.file_stem().unwrap().to_string_lossy();
        let _ = std::fs::write(
            Path::new(&dir).join(format!("{name}_{width}x{height}.rgba")),
            &rgba0,
        );
    }
    dbg_step("level0 transcoded");
    let two_channel_normals =
        !srgb && is_normal_map(path) && rgba0.as_chunks::<4>().0.iter().all(|texel| texel[2] == 0);
    let level0 = if two_channel_normals {
        complete_normals(&mut rgba0);
        encode(&rgba0, width, height, srgb, false)?.swap_remove(0)
    } else {
        bc7_level0
    };
    let mut levels: Vec<Vec<u8>> = vec![level0];

    // Level 1 from a correct 2x2 box filter, the rest from basisu.
    let (w1, h1) = ((width / 2).max(1), (height / 2).max(1));
    let rgba1 = downsample(&rgba0, width, height, w1, h1, srgb);
    levels.extend(encode(&rgba1, w1, h1, srgb, true)?);

    // Every level must have exactly the BC7 block count of its size.
    for (index, level) in levels.iter().enumerate() {
        let (w, h) = ((width >> index).max(1), (height >> index).max(1));
        let (bx, by) = blocks(w, h);
        if level.len() != (bx * by * 16) as usize {
            return Err(format!(
                "level {index} ({w}x{h}) is {} bytes, expected {}",
                level.len(),
                bx * by * 16
            ));
        }
    }
    let expected = 32 - width.max(height).leading_zeros() as usize;
    if levels.len() != expected {
        return Err(format!("{} levels, expected {expected}", levels.len()));
    }

    dbg_step("levels");
    let out = write_ktx2(width, height, srgb, &levels);
    // Sanity: Bevy reads it with the same crate.
    let check = ktx2::Reader::new(&out[..]).map_err(|e| format!("re-read: {e:?}"))?;
    if check.header().level_count as usize != levels.len() {
        return Err("re-read level count mismatch".into());
    }

    if let Some(backup_dir) = backup_dir {
        let target = backup_dir.join(path.file_name().unwrap());
        if !target.exists() {
            std::fs::write(&target, &bytes).map_err(|e| format!("backup: {e}"))?;
        }
    }
    let temp = path.with_extension("ktx2.tmp");
    std::fs::write(&temp, &out).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| e.to_string())?;
    Ok(Outcome::Converted {
        levels: levels.len(),
    })
}

/// `rgba` as BC7 (by way of UASTC), with its mip chain if `mips` is set: the
/// levels, largest first.
fn encode(
    rgba: &[u8],
    width: u32,
    height: u32,
    srgb: bool,
    mips: bool,
) -> Result<Vec<Vec<u8>>, String> {
    let mut params = CompressorParams::new();
    params.set_basis_format(BasisTextureFormat::UASTC4x4);
    // A base level is looked at up close; the mips are not.
    params.set_uastc_quality_level(if mips {
        basis_universal::UASTC_QUALITY_MIN
    } else {
        basis_universal::UASTC_QUALITY_DEFAULT
    });
    params.set_rdo_uastc(None);
    let space = if srgb {
        ColorSpace::Srgb
    } else {
        ColorSpace::Linear
    };
    params.set_color_space(space);
    params.set_mip_color_space(space);
    params.set_generate_mipmaps(mips);
    params.set_mipmap_smallest_dimension(1);
    params.set_print_status_to_stdout(false);
    params.source_image_mut(0).init(rgba, width, height, 4);

    dbg_step("params");
    let mut compressor = Compressor::new(1);
    // SAFETY: the parameters above are valid basisu UASTC settings.
    unsafe {
        if !compressor.init(&params) {
            return Err("basisu init failed".into());
        }
        compressor
            .process()
            .map_err(|e| format!("basisu encode: {e:?}"))?;
    }
    dbg_step("encoded");
    let basis = compressor.basis_file().to_vec();
    drop(compressor);

    let mut transcoder = Transcoder::new();
    transcoder
        .prepare_transcoding(&basis)
        .map_err(|_| "basis prepare failed")?;
    let mut levels = Vec::new();
    for level in 0..transcoder.image_level_count(&basis, 0) {
        let bc7 = transcoder
            .transcode_image_level(
                &basis,
                TranscoderTextureFormat::BC7_RGBA,
                TranscodeParameters {
                    image_index: 0,
                    level_index: level,
                    decode_flags: Some(DecodeFlags::HIGH_QUALITY),
                    output_row_pitch_in_blocks_or_pixels: None,
                    output_rows_in_pixels: None,
                },
            )
            .map_err(|e| format!("basis->BC7 level {level}: {e:?}"))?;
        levels.push(bc7);
    }
    transcoder.end_transcoding();
    Ok(levels)
}

/// 2x2 box filter (exact halving), in linear light for sRGB colour.
fn downsample(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32, srgb: bool) -> Vec<u8> {
    let to_linear: Vec<f32> = (0..256)
        .map(|v| {
            let c = v as f32 / 255.0;
            if !srgb {
                c
            } else if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect();
    let from_linear = |c: f32| -> u8 {
        let c = c.clamp(0.0, 1.0);
        let s = if !srgb {
            c
        } else if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0 + 0.5) as u8
    };
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for y in 0..dh {
        for x in 0..dw {
            let mut sum = [0f32; 4];
            let mut n = 0.0;
            for oy in 0..2 {
                for ox in 0..2 {
                    let sx = (x * 2 + ox).min(sw - 1);
                    let sy = (y * 2 + oy).min(sh - 1);
                    let i = ((sy * sw + sx) * 4) as usize;
                    for c in 0..3 {
                        sum[c] += to_linear[src[i + c] as usize];
                    }
                    sum[3] += src[i + 3] as f32 / 255.0;
                    n += 1.0;
                }
            }
            let o = ((y * dw + x) * 4) as usize;
            for c in 0..3 {
                out[o + c] = from_linear(sum[c] / n);
            }
            out[o + 3] = ((sum[3] / n).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }
    out
}

/// A KTX2 with BC7 levels, base level first in `levels`.
fn write_ktx2(width: u32, height: u32, srgb: bool, levels: &[Vec<u8>]) -> Vec<u8> {
    let level_count = levels.len();
    let header_len = 80usize;
    let level_index_len = 24 * level_count;
    let dfd_offset = header_len + level_index_len;
    // dfdTotalSize + one basic block with one sample.
    let dfd_len = 4 + 24 + 16;

    let mut dfd = Vec::with_capacity(dfd_len);
    let push = |v: &mut Vec<u8>, w: u32| v.extend_from_slice(&w.to_le_bytes());
    push(&mut dfd, dfd_len as u32);
    push(&mut dfd, 0); // vendor 0 (Khronos), descriptor type 0 (basic)
    push(&mut dfd, 2 | (40 << 16)); // version 2, block size 40
    let transfer = if srgb {
        KHR_DF_TRANSFER_SRGB
    } else {
        KHR_DF_TRANSFER_LINEAR
    };
    push(
        &mut dfd,
        KHR_DF_MODEL_BC7 | (KHR_DF_PRIMARIES_BT709 << 8) | (transfer << 16),
    );
    push(&mut dfd, 3 | (3 << 8)); // 4x4x1x1 texel block (stored minus one)
    push(&mut dfd, 16); // bytesPlane0
    push(&mut dfd, 0); // bytesPlane4..7
    push(&mut dfd, 127 << 16); // bit offset 0, bit length 128-1, channel BC7 colour
    push(&mut dfd, 0); // sample position
    push(&mut dfd, 0); // lower
    push(&mut dfd, u32::MAX); // upper

    // Level data: smallest first, each 16-byte aligned.
    let mut offset = dfd_offset + dfd_len;
    let mut placed = vec![(0usize, 0usize); level_count];
    for index in (0..level_count).rev() {
        offset = offset.next_multiple_of(16);
        placed[index] = (offset, levels[index].len());
        offset += levels[index].len();
    }

    let mut out = Vec::with_capacity(offset);
    out.extend_from_slice(&KTX2_IDENTIFIER);
    for word in [
        VK_FORMAT_BC7_UNORM_BLOCK,
        1, // typeSize
        width,
        height,
        0, // pixelDepth
        0, // layerCount
        1, // faceCount
        level_count as u32,
        0, // supercompressionScheme
        dfd_offset as u32,
        dfd_len as u32,
        0, // kvdByteOffset
        0, // kvdByteLength
    ] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&0u64.to_le_bytes()); // sgdByteOffset
    out.extend_from_slice(&0u64.to_le_bytes()); // sgdByteLength
    debug_assert_eq!(out.len(), header_len);
    for &(offset, len) in &placed {
        out.extend_from_slice(&(offset as u64).to_le_bytes());
        out.extend_from_slice(&(len as u64).to_le_bytes());
        out.extend_from_slice(&(len as u64).to_le_bytes());
    }
    out.extend_from_slice(&dfd);
    for index in (0..level_count).rev() {
        let (offset, _) = placed[index];
        out.resize(offset, 0);
        out.extend_from_slice(&levels[index]);
    }
    out
}

fn dbg_step(what: &str) {
    if std::env::var_os("TEXPREP_DEBUG").is_some() {
        eprintln!("  .. {what}");
    }
}
