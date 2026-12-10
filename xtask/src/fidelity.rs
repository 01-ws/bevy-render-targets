//! `cargo xtask fidelity <reference> <candidate>`: compares two capture runs
//! (`BISTRO_PLAN`, docs/capture-plan.md) screenshot by screenshot.
//!
//! Each input is a run's JSON lines file or a folder. A folder's `*.jsonl`
//! files are read; a folder without any is taken as `<name>.png` files.
//! Screenshots are paired by step name (`step`, else `label`), or with
//! `--by-camera` every candidate against the reference's capture of the same
//! camera (a ground-truth run: the path-traced Solari reference, the
//! ray-traced AO reference).
//!
//! Per pair: PSNR over RGB, SSIM on luma (Gaussian window 11, sigma 1.5),
//! CIEDE2000 colour difference after sRGB -> CIELAB (D65) (mean, 99th
//! percentile, max, and the share of pixels over 2.3, a just noticeable
//! difference), and NVIDIA FLIP (LDR, mean) through `flip-rs`, a pure-Rust
//! port. Writes a CSV with every pair and a Markdown summary that flags the
//! pairs outside the thresholds given; exits 1 when any pair is flagged.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

pub const USAGE: &str = "usage: cargo xtask fidelity <reference dir|jsonl> <candidate dir|jsonl> \
[--out report.md] [--csv report.csv] [--heatmaps <dir>] [--ppd <pixels per degree>] \
[--min-psnr <dB>] [--min-ssim <0..1>] [--max-mean-delta-e <dE>] [--max-delta-e <dE>] \
[--max-p99-delta-e <dE>] [--max-flip <0..1>] [--jobs <n>] \
[--by-camera [--reference-name <name with {camera}>]]";

/// An 8-bit sRGB picture, RGB interleaved, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Image {
    pub fn new(width: usize, height: usize, rgb: Vec<u8>) -> Self {
        assert_eq!(rgb.len(), width * height * 3);
        Self { width, height, rgb }
    }

    fn pixels(&self) -> impl Iterator<Item = [u8; 3]> + '_ {
        self.rgb.as_chunks::<3>().0.iter().copied()
    }
}

/// Reads a PNG as 8-bit sRGB RGB: palettes expanded, 16 bits cut to 8,
/// alpha dropped (screenshots are opaque), grey repeated.
pub fn load_png(path: &Path) -> Result<Image, String> {
    let file = std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut buffer = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| format!("{}: too large", path.display()))?
    ];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let (width, height) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => {
            return Err(format!("{}: palette not expanded", path.display()));
        }
    };
    let mut rgb = Vec::with_capacity(width * height * 3);
    for row in buffer.chunks_exact(info.line_size).take(height) {
        for pixel in row[..width * channels].chunks_exact(channels) {
            match channels {
                1 | 2 => rgb.extend_from_slice(&[pixel[0]; 3]),
                _ => rgb.extend_from_slice(&pixel[..3]),
            }
        }
    }
    Ok(Image::new(width, height, rgb))
}

fn save_png(path: &Path, width: usize, height: usize, rgb: &[u8]) -> Result<(), String> {
    let file =
        std::fs::File::create(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(rgb))
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// Peak signal-to-noise ratio over the RGB channels, in dB; infinite for
/// identical pictures.
pub fn psnr(a: &Image, b: &Image) -> f64 {
    let squared: f64 = a
        .rgb
        .iter()
        .zip(&b.rgb)
        .map(|(x, y)| {
            let d = f64::from(*x) - f64::from(*y);
            d * d
        })
        .sum();
    let mse = squared / a.rgb.len().max(1) as f64;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

/// Luma, Rec. 601 weights on the sRGB values, as SSIM is usually taken.
fn luma(image: &Image) -> Vec<f32> {
    image
        .pixels()
        .map(|[r, g, b]| 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b))
        .collect()
}

/// Separable Gaussian blur, edges clamped.
fn blur(values: &[f32], width: usize, height: usize, kernel: &[f32]) -> Vec<f32> {
    let radius = kernel.len() / 2;
    let mut across = vec![0.0f32; values.len()];
    for y in 0..height {
        let row = &values[y * width..(y + 1) * width];
        for x in 0..width {
            let mut sum = 0.0;
            for (k, weight) in kernel.iter().enumerate() {
                let sx = (x + k).saturating_sub(radius).min(width - 1);
                sum += weight * row[sx];
            }
            across[y * width + x] = sum;
        }
    }
    let mut out = vec![0.0f32; values.len()];
    for y in 0..height {
        for (k, weight) in kernel.iter().enumerate() {
            let sy = (y + k).saturating_sub(radius).min(height - 1);
            let source = &across[sy * width..(sy + 1) * width];
            let target = &mut out[y * width..(y + 1) * width];
            for (t, s) in target.iter_mut().zip(source) {
                *t += weight * s;
            }
        }
    }
    out
}

fn gaussian(size: usize, sigma: f32) -> Vec<f32> {
    let center = (size / 2) as f32;
    let weights: Vec<f32> = (0..size)
        .map(|i| (-((i as f32 - center).powi(2)) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    weights.iter().map(|w| w / total).collect()
}

/// Mean structural similarity of the luma (Wang et al. 2004): an 11-tap
/// Gaussian window of sigma 1.5, K1 0.01, K2 0.03, L 255. 1 for identical.
pub fn ssim(a: &Image, b: &Image) -> f64 {
    if a == b {
        return 1.0;
    }
    let (width, height) = (a.width, a.height);
    let x = luma(a);
    let y = luma(b);
    let kernel = gaussian(11, 1.5);
    let mu_x = blur(&x, width, height, &kernel);
    let mu_y = blur(&y, width, height, &kernel);
    // (Co)variances do not change with an offset: taken around each
    // picture's mean, the f32 sums keep their precision.
    let centered = |values: &[f32]| {
        let mean = values.iter().map(|v| f64::from(*v)).sum::<f64>() / values.len().max(1) as f64;
        values.iter().map(|v| v - mean as f32).collect::<Vec<_>>()
    };
    let (xc, yc) = (centered(&x), centered(&y));
    let product = |p: &[f32], q: &[f32]| p.iter().zip(q).map(|(p, q)| p * q).collect::<Vec<_>>();
    let mu_xc = blur(&xc, width, height, &kernel);
    let mu_yc = blur(&yc, width, height, &kernel);
    let xx = blur(&product(&xc, &xc), width, height, &kernel);
    let yy = blur(&product(&yc, &yc), width, height, &kernel);
    let xy = blur(&product(&xc, &yc), width, height, &kernel);
    let c1 = (0.01f64 * 255.0).powi(2);
    let c2 = (0.03f64 * 255.0).powi(2);
    let mut total = 0.0f64;
    for i in 0..x.len() {
        let (mx, my) = (f64::from(mu_x[i]), f64::from(mu_y[i]));
        let (mxc, myc) = (f64::from(mu_xc[i]), f64::from(mu_yc[i]));
        let vx = (f64::from(xx[i]) - mxc * mxc).max(0.0);
        let vy = (f64::from(yy[i]) - myc * myc).max(0.0);
        let cov = f64::from(xy[i]) - mxc * myc;
        total +=
            ((2.0 * mx * my + c1) * (2.0 * cov + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2));
    }
    total / x.len().max(1) as f64
}

fn srgb_to_linear(value: u8) -> f64 {
    let v = f64::from(value) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// CIELAB (D65 white) of an 8-bit sRGB colour.
pub fn srgb_to_lab(rgb: [u8; 3], linear: &[f64; 256]) -> [f64; 3] {
    let [r, g, b] = rgb.map(|v| linear[v as usize]);
    let x = 0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = 0.019_333_9 * r + 0.119_192_0 * g + 0.950_304_1 * b;
    let f = |t: f64| {
        const DELTA: f64 = 6.0 / 29.0;
        if t > DELTA * DELTA * DELTA {
            t.cbrt()
        } else {
            t / (3.0 * DELTA * DELTA) + 4.0 / 29.0
        }
    };
    let (fx, fy, fz) = (f(x / 0.950_47), f(y), f(z / 1.088_83));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn linear_table() -> [f64; 256] {
    std::array::from_fn(|i| srgb_to_linear(i as u8))
}

/// CIEDE2000 colour difference (Sharma, Wu and Dalal 2005), kL = kC = kH = 1.
pub fn ciede2000(lab1: [f64; 3], lab2: [f64; 3]) -> f64 {
    use std::f64::consts::PI;
    let [l1, a1, b1] = lab1;
    let [l2, a2, b2] = lab2;
    let c1 = a1.hypot(b1);
    let c2 = a2.hypot(b2);
    let c_bar = (c1 + c2) / 2.0;
    let c_bar7 = c_bar.powi(7);
    let g = 0.5 * (1.0 - (c_bar7 / (c_bar7 + 25f64.powi(7))).sqrt());
    let a1p = (1.0 + g) * a1;
    let a2p = (1.0 + g) * a2;
    let c1p = a1p.hypot(b1);
    let c2p = a2p.hypot(b2);
    let hue = |b: f64, a: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a).to_degrees().rem_euclid(360.0)
        }
    };
    let h1p = hue(b1, a1p);
    let h2p = hue(b2, a2p);
    let dlp = l2 - l1;
    let dcp = c2p - c1p;
    let dhp = if c1p * c2p == 0.0 {
        0.0
    } else if (h2p - h1p).abs() <= 180.0 {
        h2p - h1p
    } else if h2p - h1p > 180.0 {
        h2p - h1p - 360.0
    } else {
        h2p - h1p + 360.0
    };
    let dhp_big = 2.0 * (c1p * c2p).sqrt() * (dhp.to_radians() / 2.0).sin();
    let l_bar = (l1 + l2) / 2.0;
    let c_bar_p = (c1p + c2p) / 2.0;
    let h_bar_p = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (h_bar_p - 30.0).to_radians().cos()
        + 0.24 * (2.0 * h_bar_p).to_radians().cos()
        + 0.32 * (3.0 * h_bar_p + 6.0).to_radians().cos()
        - 0.20 * (4.0 * h_bar_p - 63.0).to_radians().cos();
    let d_theta = 30.0 * (-((h_bar_p - 275.0) / 25.0).powi(2)).exp();
    let c_bar_p7 = c_bar_p.powi(7);
    let r_c = 2.0 * (c_bar_p7 / (c_bar_p7 + 25f64.powi(7))).sqrt();
    let s_l = 1.0 + 0.015 * (l_bar - 50.0).powi(2) / (20.0 + (l_bar - 50.0).powi(2)).sqrt();
    let s_c = 1.0 + 0.045 * c_bar_p;
    let s_h = 1.0 + 0.015 * c_bar_p * t;
    let r_t = -(2.0 * d_theta * PI / 180.0).sin() * r_c;
    let (l, c, h) = (dlp / s_l, dcp / s_c, dhp_big / s_h);
    (l * l + c * c + h * h + r_t * c * h).sqrt()
}

/// CIEDE2000 over the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeltaE {
    pub mean: f64,
    pub p99: f64,
    pub max: f64,
    /// Share of pixels over 2.3 (a just noticeable difference), 0..1.
    pub over_jnd: f64,
}

pub fn delta_e(a: &Image, b: &Image) -> DeltaE {
    let linear = linear_table();
    let mut values: Vec<f32> = a
        .pixels()
        .zip(b.pixels())
        .map(|(p, q)| {
            if p == q {
                0.0
            } else {
                ciede2000(srgb_to_lab(p, &linear), srgb_to_lab(q, &linear)) as f32
            }
        })
        .collect();
    if values.is_empty() {
        return DeltaE::default();
    }
    let mean = values.iter().map(|v| f64::from(*v)).sum::<f64>() / values.len() as f64;
    let over = values.iter().filter(|v| **v > 2.3).count() as f64 / values.len() as f64;
    let rank = ((values.len() - 1) as f64 * 0.99).round() as usize;
    let (_, p99, _) = values.select_nth_unstable_by(rank, f32::total_cmp);
    let p99 = f64::from(*p99);
    let max = values.iter().copied().fold(0.0f32, f32::max);
    DeltaE {
        mean,
        p99,
        max: f64::from(max),
        over_jnd: over,
    }
}

/// Mean LDR-FLIP error, 0 (identical) to 1, at `ppd` pixels per degree; and
/// the error map as a Magma heatmap.
pub fn flip(a: &Image, b: &Image, ppd: f32) -> Result<(f64, Vec<u8>), String> {
    let reference = flip_rs::RgbImage::new(a.width, a.height, a.rgb.clone())
        .map_err(|error| format!("FLIP: {error:?}"))?;
    let test = flip_rs::RgbImage::new(b.width, b.height, b.rgb.clone())
        .map_err(|error| format!("FLIP: {error:?}"))?;
    let map =
        flip_rs::ldr_flip(&reference, &test, ppd).map_err(|error| format!("FLIP: {error:?}"))?;
    let mean = f64::from(map.statistics().mean);
    let heatmap = map
        .colorize()
        .map_err(|error| format!("FLIP: {error:?}"))?
        .into_pixels()
        .into_iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    Ok((mean, heatmap))
}

/// Everything measured of one pair.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    pub width: usize,
    pub height: usize,
    pub psnr: f64,
    pub ssim: f64,
    pub delta_e: DeltaE,
    pub flip: f64,
    /// The reference or the candidate has nothing in it (see [`blank`]).
    pub reference_blank: bool,
    pub candidate_blank: bool,
}

/// A picture with nothing in it: black (mean luma under 1 of 255) or one
/// flat colour (luma standard deviation under half a level). A capture can
/// come out so with its size and frame rate in order (MetalFX on an A18 Pro).
pub fn blank(image: &Image) -> bool {
    let luma = luma(image);
    let n = luma.len().max(1) as f64;
    let mean = luma.iter().map(|v| f64::from(*v)).sum::<f64>() / n;
    let variance = luma
        .iter()
        .map(|v| (f64::from(*v) - mean).powi(2))
        .sum::<f64>()
        / n;
    mean < 1.0 || variance.sqrt() < 0.5
}

pub fn compare(a: &Image, b: &Image, ppd: f32) -> Result<(Metrics, Vec<u8>), String> {
    if (a.width, a.height) != (b.width, b.height) {
        return Err(format!(
            "sizes differ: {}x{} and {}x{}",
            a.width, a.height, b.width, b.height
        ));
    }
    let (flip, heatmap) = flip(a, b, ppd)?;
    Ok((
        Metrics {
            width: a.width,
            height: a.height,
            psnr: psnr(a, b),
            ssim: ssim(a, b),
            delta_e: delta_e(a, b),
            flip,
            reference_blank: blank(a),
            candidate_blank: blank(b),
        },
        heatmap,
    ))
}

/// Limits outside which a pair is flagged; `None` is no limit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Thresholds {
    pub min_psnr: Option<f64>,
    pub min_ssim: Option<f64>,
    pub max_mean_delta_e: Option<f64>,
    pub max_p99_delta_e: Option<f64>,
    pub max_delta_e: Option<f64>,
    pub max_flip: Option<f64>,
}

impl Thresholds {
    fn any(&self) -> bool {
        *self != Self::default()
    }

    /// What `metrics` is outside of.
    pub fn check(&self, metrics: &Metrics) -> Vec<String> {
        let mut out = Vec::new();
        // Flagged whatever the thresholds: a blank picture compares as
        // nothing at all.
        if metrics.reference_blank {
            out.push("reference blank".to_string());
        }
        if metrics.candidate_blank {
            out.push("candidate blank".to_string());
        }
        let mut below = |name: &str, value: f64, limit: Option<f64>| {
            if let Some(limit) = limit
                && value < limit
            {
                out.push(format!("{name} {value:.4} < {limit}"));
            }
        };
        below("PSNR", metrics.psnr, self.min_psnr);
        below("SSIM", metrics.ssim, self.min_ssim);
        let mut above = |name: &str, value: f64, limit: Option<f64>| {
            if let Some(limit) = limit
                && value > limit
            {
                out.push(format!("{name} {value:.4} > {limit}"));
            }
        };
        above("mean dE", metrics.delta_e.mean, self.max_mean_delta_e);
        above("p99 dE", metrics.delta_e.p99, self.max_p99_delta_e);
        above("max dE", metrics.delta_e.max, self.max_delta_e);
        above("FLIP", metrics.flip, self.max_flip);
        out
    }
}

/// A screenshot of a run, and its line.
#[derive(Clone, Debug)]
pub struct Shot {
    pub name: String,
    pub image: PathBuf,
    pub line: Option<Value>,
}

/// The screenshots of a run: a JSON lines file, or a folder of them, or a
/// folder of PNGs.
pub fn read_run(input: &Path) -> Result<(Vec<Shot>, Vec<String>), String> {
    let mut warnings = Vec::new();
    let mut shots = Vec::new();
    if input.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(input)
            .map_err(|error| format!("{}: {error}", input.display()))?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        entries.sort();
        let lines: Vec<&PathBuf> = entries
            .iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
            .collect();
        if lines.is_empty() {
            for path in entries.iter().filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            }) {
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                shots.push(Shot {
                    name,
                    image: path.clone(),
                    line: None,
                });
            }
        } else {
            for file in lines {
                read_lines(file, &mut shots, &mut warnings)?;
            }
        }
    } else if input.is_file() {
        read_lines(input, &mut shots, &mut warnings)?;
    } else {
        return Err(format!("{} does not exist", input.display()));
    }
    if shots.is_empty() {
        return Err(format!("{}: no screenshots", input.display()));
    }
    // The last capture of a name wins (a rerun appended to the same file).
    let mut seen = std::collections::HashMap::new();
    for (index, shot) in shots.iter().enumerate() {
        if seen.insert(shot.name.clone(), index).is_some() {
            warnings.push(format!(
                "{}: `{}` is there more than once; the last one is used",
                input.display(),
                shot.name
            ));
        }
    }
    let mut kept: Vec<Shot> = shots
        .into_iter()
        .enumerate()
        .filter(|(index, shot)| seen.get(&shot.name) == Some(index))
        .map(|(_, shot)| shot)
        .collect();
    kept.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((kept, warnings))
}

fn read_lines(
    file: &Path,
    shots: &mut Vec<Shot>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let text =
        std::fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let folder = file.parent().unwrap_or(Path::new(""));
    let stem = file.file_stem().unwrap_or_default();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|error| format!("{}:{}: {error}", file.display(), number + 1))?;
        let Some(name) = value["step"]
            .as_str()
            .or(value["label"].as_str())
            .filter(|name| !name.is_empty())
            .map(str::to_string)
        else {
            warnings.push(format!("{}:{}: no step name", file.display(), number + 1));
            continue;
        };
        // Where it was written, else where it would be next to this file
        // (a run copied from another machine).
        let recorded = value["screenshot"].as_str().map(PathBuf::from);
        let candidates = recorded
            .iter()
            .flat_map(|path| {
                [
                    Some(path.clone()),
                    path.file_name().map(|file| folder.join(stem).join(file)),
                    path.file_name().map(|file| folder.join(file)),
                ]
            })
            .flatten()
            .chain([
                folder.join(stem).join(format!("{name}.png")),
                folder.join(format!("{name}.png")),
            ]);
        let image = candidates.into_iter().find(|path| path.is_file());
        match image {
            Some(image) => shots.push(Shot {
                name,
                image,
                line: Some(value),
            }),
            None => warnings.push(format!(
                "{}:{}: no screenshot found for `{name}`",
                file.display(),
                number + 1
            )),
        }
    }
    Ok(())
}

/// The camera a capture shows: its line's `camera`, else a name ending in
/// `cam<N>` (a folder of PNGs).
pub fn camera_of(shot: &Shot) -> Option<u64> {
    if let Some(camera) = shot.line.as_ref().and_then(|line| line["camera"].as_u64()) {
        return Some(camera);
    }
    let (_, digits) = shot.name.rsplit_once("cam")?;
    digits
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
}

/// Pairs of (reference, candidate), and the names left unpaired in each.
pub type Pairing = (Vec<(Shot, Shot)>, Vec<String>, Vec<String>);

/// Pairs by step name.
pub fn pair_by_name(reference: &[Shot], candidate: &[Shot]) -> Pairing {
    let names_b: std::collections::HashMap<&str, &Shot> = candidate
        .iter()
        .map(|shot| (shot.name.as_str(), shot))
        .collect();
    let names_a: std::collections::HashSet<&str> =
        reference.iter().map(|shot| shot.name.as_str()).collect();
    let pairs = reference
        .iter()
        .filter_map(|a| {
            names_b
                .get(a.name.as_str())
                .map(|b| (a.clone(), (*b).clone()))
        })
        .collect();
    let only_reference = reference
        .iter()
        .map(|shot| shot.name.clone())
        .filter(|name| !names_b.contains_key(name.as_str()))
        .collect();
    let only_candidate = candidate
        .iter()
        .map(|shot| shot.name.clone())
        .filter(|name| !names_a.contains(name.as_str()))
        .collect();
    (pairs, only_reference, only_candidate)
}

/// Every candidate against the reference's capture of the same camera. The
/// reference must have one capture per camera, or `name` (`{camera}` for the
/// number) picks it among several.
pub fn pair_by_camera(
    reference: &[Shot],
    candidate: &[Shot],
    name: Option<&str>,
) -> Result<Pairing, String> {
    let mut by_camera: std::collections::BTreeMap<u64, Vec<&Shot>> = Default::default();
    for shot in reference {
        let Some(camera) = camera_of(shot) else {
            continue;
        };
        if name.is_none_or(|name| name.replace("{camera}", &camera.to_string()) == shot.name) {
            by_camera.entry(camera).or_default().push(shot);
        }
    }
    let mut chosen = std::collections::BTreeMap::new();
    for (camera, shots) in by_camera {
        if let [shot] = shots.as_slice() {
            chosen.insert(camera, *shot);
        } else {
            return Err(format!(
                "the reference has {} captures of camera {camera} ({}): pick one with --reference-name",
                shots.len(),
                shots
                    .iter()
                    .map(|shot| shot.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let mut pairs = Vec::new();
    let mut only_candidate = Vec::new();
    let mut used = std::collections::HashSet::new();
    for shot in candidate {
        match camera_of(shot).and_then(|camera| chosen.get(&camera)) {
            Some(reference) => {
                used.insert(reference.name.clone());
                pairs.push(((*reference).clone(), shot.clone()));
            }
            None => only_candidate.push(shot.name.clone()),
        }
    }
    let only_reference = reference
        .iter()
        .map(|shot| shot.name.clone())
        .filter(|name| !used.contains(name))
        .collect();
    Ok((pairs, only_reference, only_candidate))
}

struct Options {
    reference: PathBuf,
    candidate: PathBuf,
    out: PathBuf,
    csv: Option<PathBuf>,
    heatmaps: Option<PathBuf>,
    ppd: f32,
    jobs: usize,
    thresholds: Thresholds,
    /// Pair every candidate with the reference's capture of its camera.
    by_camera: bool,
    /// Which of the reference's captures of a camera, `{camera}` its number.
    reference_name: Option<String>,
}

fn parse_args(args: Vec<String>) -> Result<Options, String> {
    let mut positional = Vec::new();
    let mut out = PathBuf::from("fidelity-report.md");
    let mut csv = None;
    let mut heatmaps = None;
    let mut by_camera = false;
    let mut reference_name = None;
    let mut ppd = flip_rs::DEFAULT_PPD;
    let mut jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut thresholds = Thresholds::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        let number = |name: &str, text: String| {
            text.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("{name}: `{text}` is not a number"))
        };
        match arg.as_str() {
            "--out" => out = PathBuf::from(value("--out")?),
            "--csv" => csv = Some(PathBuf::from(value("--csv")?)),
            "--heatmaps" => heatmaps = Some(PathBuf::from(value("--heatmaps")?)),
            "--ppd" => ppd = number("--ppd", value("--ppd")?)? as f32,
            "--jobs" => {
                jobs = value("--jobs")?
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("--jobs: a count of 1 or more")?;
            }
            "--min-psnr" => thresholds.min_psnr = Some(number(&arg, value(&arg)?)?),
            "--min-ssim" => thresholds.min_ssim = Some(number(&arg, value(&arg)?)?),
            "--max-mean-delta-e" => thresholds.max_mean_delta_e = Some(number(&arg, value(&arg)?)?),
            "--max-p99-delta-e" => thresholds.max_p99_delta_e = Some(number(&arg, value(&arg)?)?),
            "--max-delta-e" => thresholds.max_delta_e = Some(number(&arg, value(&arg)?)?),
            "--max-flip" => thresholds.max_flip = Some(number(&arg, value(&arg)?)?),
            "--by-camera" => by_camera = true,
            "--reference-name" => reference_name = Some(value("--reference-name")?),
            "-h" | "--help" => return Err(USAGE.into()),
            other if other.starts_with("--") => {
                return Err(format!("unknown option {other}\n{USAGE}"));
            }
            _ => positional.push(PathBuf::from(arg)),
        }
    }
    let [reference, candidate]: [PathBuf; 2] = positional
        .try_into()
        .map_err(|_| format!("two runs to compare\n{USAGE}"))?;
    if !(ppd.is_finite() && ppd > 0.0) {
        return Err("--ppd must be positive".into());
    }
    if reference_name.is_some() && !by_camera {
        return Err("--reference-name goes with --by-camera".into());
    }
    Ok(Options {
        reference,
        candidate,
        out,
        csv,
        heatmaps,
        ppd,
        jobs,
        thresholds,
        by_camera,
        reference_name,
    })
}

/// One pair's result.
struct Row {
    name: String,
    reference: Shot,
    candidate: Shot,
    result: Result<Metrics, String>,
    flags: Vec<String>,
}

/// `cargo xtask fidelity`: `Ok(true)` when no pair is flagged.
pub fn run(args: Vec<String>) -> Result<bool, String> {
    let options = parse_args(args)?;
    let (reference, mut warnings) = read_run(&options.reference)?;
    let (candidate, more) = read_run(&options.candidate)?;
    warnings.extend(more);
    let (pairs, only_reference, only_candidate) = if options.by_camera {
        pair_by_camera(&reference, &candidate, options.reference_name.as_deref())?
    } else {
        pair_by_name(&reference, &candidate)
    };
    let only_reference: Vec<&str> = only_reference.iter().map(String::as_str).collect();
    let only_candidate: Vec<&str> = only_candidate.iter().map(String::as_str).collect();
    if pairs.is_empty() {
        return Err(if options.by_camera {
            "no camera is in both runs".into()
        } else {
            "no screenshot names are in both runs".into()
        });
    }
    if let Some(dir) = &options.heatmaps {
        std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    eprintln!(
        "fidelity: {} pairs on {} threads",
        pairs.len(),
        options.jobs.min(pairs.len())
    );

    // Pairs are independent; FLIP is the slow part.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<Result<Metrics, String>>>> =
        pairs.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..options.jobs.min(pairs.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((a, b)) = pairs.get(index) else {
                        break;
                    };
                    let result = load_png(&a.image).and_then(|image_a| {
                        let image_b = load_png(&b.image)?;
                        let (metrics, heatmap) = compare(&image_a, &image_b, options.ppd)?;
                        if let Some(dir) = &options.heatmaps {
                            save_png(
                                &dir.join(format!("{}.flip.png", b.name)),
                                metrics.width,
                                metrics.height,
                                &heatmap,
                            )?;
                        }
                        Ok(metrics)
                    });
                    *results[index].lock().unwrap() = Some(result);
                }
            });
        }
    });

    let rows: Vec<Row> = pairs
        .into_iter()
        .zip(results)
        .map(|((reference, candidate), result)| {
            let result = result
                .into_inner()
                .unwrap()
                .expect("every pair is measured");
            let flags = match &result {
                Ok(metrics) => options.thresholds.check(metrics),
                Err(error) => vec![error.clone()],
            };
            Row {
                name: candidate.name.clone(),
                reference,
                candidate,
                result,
                flags,
            }
        })
        .collect();

    let csv_path = options
        .csv
        .clone()
        .unwrap_or_else(|| options.out.with_extension("csv"));
    for path in [&options.out, &csv_path] {
        if let Some(folder) = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("{}: {error}", folder.display()))?;
        }
    }
    std::fs::write(&csv_path, csv(&rows))
        .map_err(|error| format!("{}: {error}", csv_path.display()))?;
    let report = markdown(
        &options,
        &csv_path,
        &rows,
        &only_reference,
        &only_candidate,
        &warnings,
        &reference,
        &candidate,
    );
    std::fs::write(&options.out, &report)
        .map_err(|error| format!("{}: {error}", options.out.display()))?;
    for warning in &warnings {
        eprintln!("fidelity: warning: {warning}");
    }
    let flagged = rows.iter().filter(|row| !row.flags.is_empty()).count();
    eprintln!(
        "fidelity: {} pairs, {flagged} flagged, {} only in the reference, {} only in the candidate; wrote {} and {}",
        rows.len(),
        only_reference.len(),
        only_candidate.len(),
        options.out.display(),
        csv_path.display()
    );
    Ok(flagged == 0)
}

fn field(line: &Option<Value>, key: &str) -> String {
    match line.as_ref().map(|line| &line[key]) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn csv_text(text: &str) -> String {
    if text.contains([',', '"', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn number(value: f64) -> String {
    if value.is_infinite() {
        "inf".into()
    } else {
        format!("{value:.4}")
    }
}

fn csv(rows: &[Row]) -> String {
    let mut out = String::from(
        "name,status,width,height,psnr_db,ssim,delta_e_mean,delta_e_p99,delta_e_max,delta_e_over_2_3_pct,flip_mean,flags,\
reference_fps,candidate_fps,reference_upscaler_running,candidate_upscaler_running,reference_image,candidate_image,reference_name\n",
    );
    for row in rows {
        let status = if row.result.is_err() {
            "error"
        } else if row.flags.is_empty() {
            "ok"
        } else {
            "flagged"
        };
        let metrics = match &row.result {
            Ok(m) => [
                m.width.to_string(),
                m.height.to_string(),
                number(m.psnr),
                number(m.ssim),
                number(m.delta_e.mean),
                number(m.delta_e.p99),
                number(m.delta_e.max),
                number(m.delta_e.over_jnd * 100.0),
                number(m.flip),
            ]
            .join(","),
            Err(_) => ",,,,,,,,".into(),
        };
        let _ = writeln!(
            out,
            "{},{status},{metrics},{},{},{},{},{},{},{},{}",
            csv_text(&row.name),
            csv_text(&row.flags.join("; ")),
            field(&row.reference.line, "fps"),
            field(&row.candidate.line, "fps"),
            csv_text(&field(&row.reference.line, "upscaler_running")),
            csv_text(&field(&row.candidate.line, "upscaler_running")),
            csv_text(&row.reference.image.to_string_lossy()),
            csv_text(&row.candidate.image.to_string_lossy()),
            csv_text(&row.reference.name),
        );
    }
    out
}

/// The machine a run was on, from its first line.
fn machine(shots: &[Shot]) -> String {
    let line = shots.iter().find_map(|shot| shot.line.clone());
    let Some(line) = line else {
        return "(PNG files, no lines)".into();
    };
    let get = |key: &str| field(&Some(line.clone()), key);
    format!(
        "{} ({}), driver {}, output {}, {}",
        get("adapter"),
        get("backend"),
        get("driver_version"),
        get("output"),
        get("window_mode")
    )
}

#[allow(clippy::too_many_arguments)]
fn markdown(
    options: &Options,
    csv_path: &Path,
    rows: &[Row],
    only_reference: &[&str],
    only_candidate: &[&str],
    warnings: &[String],
    reference: &[Shot],
    candidate: &[Shot],
) -> String {
    let mut out = String::new();
    let flagged: Vec<&Row> = rows.iter().filter(|row| !row.flags.is_empty()).collect();
    let _ = writeln!(out, "# Fidelity comparison\n");
    let _ = writeln!(
        out,
        "- Reference: `{}`: {}",
        options.reference.display(),
        machine(reference)
    );
    let _ = writeln!(
        out,
        "- Candidate: `{}`: {}",
        options.candidate.display(),
        machine(candidate)
    );
    let _ = writeln!(
        out,
        "- {} pairs, **{} flagged**; {} only in the reference, {} only in the candidate",
        rows.len(),
        flagged.len(),
        only_reference.len(),
        only_candidate.len()
    );
    let _ = writeln!(out, "- Every pair: `{}`", csv_path.display());
    let t = &options.thresholds;
    let limits: Vec<String> = [
        t.min_psnr.map(|v| format!("PSNR >= {v} dB")),
        t.min_ssim.map(|v| format!("SSIM >= {v}")),
        t.max_mean_delta_e.map(|v| format!("mean dE00 <= {v}")),
        t.max_p99_delta_e.map(|v| format!("p99 dE00 <= {v}")),
        t.max_delta_e.map(|v| format!("max dE00 <= {v}")),
        t.max_flip.map(|v| format!("FLIP <= {v}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let _ = writeln!(
        out,
        "- Thresholds: {}",
        if t.any() {
            limits.join(", ")
        } else {
            "none (nothing is flagged but errors)".into()
        }
    );
    let _ = writeln!(out, "- FLIP at {:.2} pixels per degree\n", options.ppd);

    let table = |out: &mut String, rows: &[&Row]| {
        let _ = writeln!(
            out,
            "| Step | PSNR dB | SSIM | mean dE | p99 dE | max dE | dE > 2.3 | FLIP | FPS ref / cand | Flags |"
        );
        let _ = writeln!(out, "|---|---:|---:|---:|---:|---:|---:|---:|---:|---|");
        for row in rows {
            let step = if row.reference.name == row.candidate.name {
                row.name.clone()
            } else {
                format!("{} vs {}", row.candidate.name, row.reference.name)
            };
            let fps = format!(
                "{} / {}",
                field(&row.reference.line, "fps"),
                field(&row.candidate.line, "fps")
            );
            match &row.result {
                Ok(m) => {
                    let _ = writeln!(
                        out,
                        "| {} | {} | {:.4} | {:.3} | {:.3} | {:.2} | {:.2}% | {:.4} | {fps} | {} |",
                        step,
                        if m.psnr.is_infinite() {
                            "inf".to_string()
                        } else {
                            format!("{:.2}", m.psnr)
                        },
                        m.ssim,
                        m.delta_e.mean,
                        m.delta_e.p99,
                        m.delta_e.max,
                        m.delta_e.over_jnd * 100.0,
                        m.flip,
                        row.flags.join("; ")
                    );
                }
                Err(error) => {
                    let _ = writeln!(out, "| {step} | | | | | | | | {fps} | {error} |");
                }
            }
        }
        let _ = writeln!(out);
    };
    if !flagged.is_empty() {
        let _ = writeln!(out, "## Flagged\n");
        table(&mut out, &flagged);
    }
    let _ = writeln!(out, "## All pairs\n");
    let all: Vec<&Row> = rows.iter().collect();
    table(&mut out, &all);
    if !only_reference.is_empty() || !only_candidate.is_empty() {
        let _ = writeln!(out, "## Not paired\n");
        if !only_reference.is_empty() {
            let _ = writeln!(
                out,
                "- Only in the reference: {}",
                only_reference.join(", ")
            );
        }
        if !only_candidate.is_empty() {
            let _ = writeln!(
                out,
                "- Only in the candidate: {}",
                only_candidate.join(", ")
            );
        }
        let _ = writeln!(out);
    }
    if !warnings.is_empty() {
        let _ = writeln!(out, "## Warnings\n");
        for warning in warnings {
            let _ = writeln!(out, "- {warning}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with detail: a gradient and a checkerboard.
    fn pattern(width: usize, height: usize) -> Image {
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let check = if (x / 4 + y / 4) % 2 == 0 { 40 } else { 0 };
                rgb.extend_from_slice(&[
                    (x * 200 / width) as u8 + check,
                    (y * 200 / height) as u8 + check,
                    ((x + y) * 100 / (width + height)) as u8 + check,
                ]);
            }
        }
        Image::new(width, height, rgb)
    }

    fn flat(width: usize, height: usize, rgb: [u8; 3]) -> Image {
        Image::new(width, height, rgb.repeat(width * height))
    }

    #[test]
    fn identical_pictures_score_perfectly() {
        let a = pattern(64, 48);
        let (metrics, _) = compare(&a, &a.clone(), flip_rs::DEFAULT_PPD).unwrap();
        assert!(metrics.psnr.is_infinite());
        assert!((metrics.ssim - 1.0).abs() < 1e-9, "{}", metrics.ssim);
        assert_eq!(metrics.delta_e, DeltaE::default());
        assert_eq!(metrics.flip, 0.0);
        assert!(
            Thresholds {
                min_psnr: Some(40.0),
                min_ssim: Some(0.99),
                max_mean_delta_e: Some(0.1),
                max_p99_delta_e: Some(0.1),
                max_delta_e: Some(0.1),
                max_flip: Some(0.01),
            }
            .check(&metrics)
            .is_empty()
        );
    }

    #[test]
    fn a_known_shift_gives_the_known_difference() {
        // Every channel 10 brighter: MSE 100.
        let a = flat(32, 32, [128, 128, 128]);
        let b = flat(32, 32, [138, 138, 138]);
        let expected_psnr = 10.0 * (255.0f64 * 255.0 / 100.0).log10();
        assert!((psnr(&a, &b) - expected_psnr).abs() < 1e-9);
        assert!((expected_psnr - 28.1308).abs() < 1e-4);

        // Flat pictures have no structure: SSIM is the luminance term.
        let c1 = (0.01f64 * 255.0).powi(2);
        let expected_ssim = (2.0 * 128.0 * 138.0 + c1) / (128.0f64.powi(2) + 138.0f64.powi(2) + c1);
        assert!((ssim(&a, &b) - expected_ssim).abs() < 1e-5);

        // Grey to grey: CIEDE2000 is the lightness difference over S_L.
        let linear = linear_table();
        let l1 = srgb_to_lab([128; 3], &linear);
        let l2 = srgb_to_lab([138; 3], &linear);
        assert!(l1[1].abs() < 1e-3 && l1[2].abs() < 1e-3);
        let l_bar = (l1[0] + l2[0]) / 2.0;
        let s_l = 1.0 + 0.015 * (l_bar - 50.0).powi(2) / (20.0 + (l_bar - 50.0).powi(2)).sqrt();
        let expected = (l2[0] - l1[0]) / s_l;
        let measured = delta_e(&a, &b);
        assert!(
            (measured.mean - expected).abs() < 1e-3,
            "{measured:?} {expected}"
        );
        assert!((measured.max - expected).abs() < 1e-3);
        assert!((measured.p99 - expected).abs() < 1e-3);
        // About 3.4: over a just noticeable difference everywhere.
        assert_eq!(measured.over_jnd, 1.0);
        // sRGB 128 is L* 53.59 (a published value).
        assert!((l1[0] - 53.585).abs() < 0.01, "{}", l1[0]);

        let (metrics, _) = compare(&a, &b, flip_rs::DEFAULT_PPD).unwrap();
        assert!(metrics.flip > 0.0 && metrics.flip < 1.0);
        let flags = Thresholds {
            min_psnr: Some(30.0),
            max_mean_delta_e: Some(1.0),
            ..Default::default()
        }
        .check(&metrics);
        // Flat pictures are blank, whatever the thresholds; then the two limits.
        assert_eq!(flags.len(), 4, "{flags:?}");
        assert_eq!(flags[..2], ["reference blank", "candidate blank"]);
    }

    #[test]
    fn a_change_in_one_place_shows_in_the_max_not_the_mean() {
        let a = pattern(64, 64);
        let mut b = a.clone();
        b.rgb[0..3].copy_from_slice(&[255, 0, 0]);
        let measured = delta_e(&a, &b);
        assert!(measured.max > 30.0, "{measured:?}");
        assert!(measured.mean < measured.max / 1000.0);
        assert_eq!(measured.p99, 0.0);
        assert!(ssim(&a, &b) < 1.0 && ssim(&a, &b) > 0.99);
        assert!(psnr(&a, &b) > 40.0);
    }

    /// Sharma, Wu and Dalal's test data for CIEDE2000 (pairs 1, 7, 17, 25).
    #[test]
    fn ciede2000_matches_the_published_pairs() {
        let pairs = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            (
                [60.2574, -34.0099, 36.2677],
                [60.4626, -34.1751, 39.4387],
                1.2644,
            ),
            (
                [22.7233, 20.0904, -46.6940],
                [23.0331, 14.9730, -42.5619],
                2.0373,
            ),
        ];
        for (a, b, expected) in pairs {
            let measured = ciede2000(a, b);
            assert!(
                (measured - expected).abs() < 1e-4,
                "{a:?} {b:?}: {measured} != {expected}"
            );
            assert!((ciede2000(b, a) - expected).abs() < 1e-4);
        }
    }

    #[test]
    fn a_blank_picture_is_flagged_without_thresholds() {
        let picture = pattern(64, 48);
        let black = flat(64, 48, [0, 0, 0]);
        assert!(blank(&black) && !blank(&picture));
        // Dark is not blank: the bar at the street's exposure.
        let mut dark = picture.clone();
        dark.rgb.iter_mut().for_each(|v| *v /= 16);
        assert!(!blank(&dark));
        let (metrics, _) = compare(&picture, &black, flip_rs::DEFAULT_PPD).unwrap();
        assert_eq!(
            Thresholds::default().check(&metrics),
            ["candidate blank".to_string()]
        );
    }

    #[test]
    fn pictures_of_different_sizes_are_an_error() {
        assert!(compare(&flat(4, 4, [0; 3]), &flat(4, 5, [0; 3]), 67.0).is_err());
    }

    #[test]
    fn runs_pair_by_step_name_and_find_moved_screenshots() {
        let root = std::env::temp_dir().join(format!("xtask-fidelity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(a.join("run")).unwrap();
        std::fs::create_dir_all(b.join("run")).unwrap();
        let picture = pattern(16, 16);
        let mut darker = picture.clone();
        darker
            .rgb
            .iter_mut()
            .for_each(|v| *v = v.saturating_sub(20));
        for (folder, image) in [(&a, &picture), (&b, &darker)] {
            for name in ["one", "two"] {
                save_png(
                    &folder.join("run").join(format!("{name}.png")),
                    16,
                    16,
                    &image.rgb,
                )
                .unwrap();
            }
        }
        // The reference's line names a path on another machine; the file is
        // next to the lines, in the folder named after them.
        std::fs::write(
            a.join("run.jsonl"),
            "{\"step\":\"one\",\"fps\":100.0,\"screenshot\":\"D:/elsewhere/run/one.png\"}\n\
             {\"step\":\"two\",\"fps\":90.0,\"screenshot\":null}\n\
             {\"step\":\"three\",\"screenshot\":null}\n",
        )
        .unwrap();
        // The candidate is a folder of PNGs only: names are the file names.
        let (shots, warnings) = read_run(&a).unwrap();
        assert_eq!(
            shots.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert!(
            warnings.iter().any(|w| w.contains("`three`")),
            "{warnings:?}"
        );

        let out = root.join("report.md");
        let clean = run(vec![
            a.to_string_lossy().into(),
            b.join("run").to_string_lossy().into(),
            "--out".into(),
            out.to_string_lossy().into(),
            "--heatmaps".into(),
            root.join("heat").to_string_lossy().into(),
            "--min-psnr".into(),
            "20".into(),
        ])
        .unwrap();
        // About 20 darker in every channel (22 dB): over 20, not flagged.
        assert!(clean);
        let csv = std::fs::read_to_string(root.join("report.csv")).unwrap();
        assert_eq!(csv.lines().count(), 3, "{csv}");
        assert!(
            csv.lines().nth(1).unwrap().starts_with("one,ok,16,16,"),
            "{csv}"
        );
        assert!(root.join("heat").join("one.flip.png").is_file());
        let flagged = run(vec![
            a.to_string_lossy().into(),
            b.join("run").to_string_lossy().into(),
            "--out".into(),
            out.to_string_lossy().into(),
            "--min-psnr".into(),
            "30".into(),
        ])
        .unwrap();
        assert!(!flagged);
        let report = std::fs::read_to_string(&out).unwrap();
        assert!(report.contains("**2 flagged**"), "{report}");
        assert!(report.contains("## Flagged"));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn shot(name: &str, camera: Option<u64>) -> Shot {
        Shot {
            name: name.into(),
            image: PathBuf::from(format!("{name}.png")),
            line: camera.map(|camera| serde_json::json!({ "step": name, "camera": camera })),
        }
    }

    #[test]
    fn every_candidate_pairs_with_the_reference_of_its_camera() {
        // A path-traced reference run, and a Solari run (lines, and PNGs).
        let reference = [
            shot("pathtraced-cam0", Some(0)),
            shot("pathtraced-cam5", Some(5)),
            shot("pathtraced-cam6", Some(6)),
        ];
        let candidate = [
            shot("raster-native-cam0", Some(0)),
            shot("solari-svgf-restir-off-native-cam0", Some(0)),
            shot("solari-dlss-rr-restir-on-quality-cam5", None),
            shot("solari-none-restir-on-native-cam2", Some(2)),
            shot("no-camera", None),
        ];
        let (pairs, only_reference, only_candidate) =
            pair_by_camera(&reference, &candidate, None).unwrap();
        let names: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(a, b)| (a.name.as_str(), b.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("pathtraced-cam0", "raster-native-cam0"),
                ("pathtraced-cam0", "solari-svgf-restir-off-native-cam0"),
                ("pathtraced-cam5", "solari-dlss-rr-restir-on-quality-cam5"),
            ]
        );
        assert_eq!(only_reference, ["pathtraced-cam6"]);
        assert_eq!(
            only_candidate,
            ["solari-none-restir-on-native-cam2", "no-camera"]
        );

        // Two captures of a camera (a convergence check): one is picked.
        let reference = [
            shot("pathtraced-cam5-n2048", Some(5)),
            shot("pathtraced-cam5", Some(5)),
        ];
        let candidate = [shot("solari-svgf-cam5", Some(5))];
        let error = pair_by_camera(&reference, &candidate, None).unwrap_err();
        assert!(error.contains("--reference-name"), "{error}");
        let (pairs, only_reference, _) =
            pair_by_camera(&reference, &candidate, Some("pathtraced-cam{camera}")).unwrap();
        assert_eq!(pairs[0].0.name, "pathtraced-cam5");
        assert_eq!(only_reference, ["pathtraced-cam5-n2048"]);

        // By name, as before.
        let (pairs, only_reference, only_candidate) =
            pair_by_name(&[shot("a", None), shot("b", None)], &[shot("b", None)]);
        assert_eq!(pairs.len(), 1);
        assert_eq!(only_reference, ["a"]);
        assert!(only_candidate.is_empty());
        assert!(
            parse_args(vec![
                "a".into(),
                "b".into(),
                "--reference-name".into(),
                "x".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn options_are_checked() {
        assert!(parse_args(vec!["a".into()]).is_err());
        assert!(
            parse_args(vec![
                "a".into(),
                "b".into(),
                "--max-flip".into(),
                "x".into()
            ])
            .is_err()
        );
        assert!(parse_args(vec!["a".into(), "b".into(), "--bogus".into()]).is_err());
        let options = parse_args(vec![
            "a".into(),
            "b".into(),
            "--max-flip".into(),
            "0.05".into(),
            "--min-ssim".into(),
            "0.98".into(),
        ])
        .unwrap();
        assert_eq!(options.thresholds.max_flip, Some(0.05));
        assert_eq!(options.thresholds.min_ssim, Some(0.98));
        assert_eq!(options.out, PathBuf::from("fidelity-report.md"));
    }
}
