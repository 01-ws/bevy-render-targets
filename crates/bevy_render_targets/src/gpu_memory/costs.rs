//! What the heavy features cost in GPU memory: the one table of estimates.
//!
//! Each feature is a fixed part plus bytes per pixel, at the output size
//! (what the window shows) or the render size (what is rendered before an
//! upscaler, `output / ratio²`). The figures are deliberately on the high side:
//! the gate refuses what would not fit with them, and a feature that is
//! refused a little early costs less than one that runs the device out of
//! memory (OutOfMemory, a lost device, an SDK that fails to create its
//! context). Where a figure was measured, the comment says where; the rest
//! is counted from the textures the feature allocates, rounded up.
//!
//! At the two sizes the measurements were taken at, `cost_table` in the tests
//! prints the totals (`cargo test -p bevy_render_targets cost_table --
//! --nocapture`); `docs/gpu-memory.md` has them.

use crate::{SolariDenoiser, UpscalerQuality, UpscalerTechnique};

pub(crate) const MIB: u64 = 1 << 20;

/// A fixed part and parts per pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost {
    pub fixed: u64,
    pub per_output_pixel: u64,
    pub per_render_pixel: u64,
}

impl Cost {
    const fn new(fixed_mib: u64, per_output_pixel: u64, per_render_pixel: u64) -> Self {
        Self {
            fixed: fixed_mib * MIB,
            per_output_pixel,
            per_render_pixel,
        }
    }

    pub fn bytes(self, output_pixels: u64, render_pixels: u64) -> u64 {
        self.fixed + self.per_output_pixel * output_pixels + self.per_render_pixel * render_pixels
    }
}

// --- The table --------------------------------------------------------------

/// The rasterised view's own textures at the render size: HDR colour (8 B)
/// twice for the post-process ping-pong, depth (4), the normal and motion
/// vector prepasses (8), bloom's mip chain (~3), the AO target and its
/// history (~8), the transmission copy (8), rounded up to 64 B. Only its
/// change matters: a quality that renders more pixels costs this per pixel
/// more.
pub const RASTER_VIEW: Cost = Cost::new(0, 0, 64);

/// Solari's lighting. Measured: its working set at 4K is about 1.5 to 2 GB,
/// and building the scene for ray tracing (BLAS, the mesh slabs it reads)
/// costs a few hundred MB once. Modelled as 256 MiB of world cache and light
/// structures, 384 MiB for the scene's acceleration structures, and 200 B per
/// rendered pixel for its G-buffer, ReSTIR reservoirs (direct and indirect,
/// two frames each) and lighting targets: 1.8 GiB of working set at native
/// 4K, 2.2 GiB with the scene.
pub const SOLARI: Cost = Cost::new(256 + 384, 0, 200);

/// SVGF (`solari_svgf.rs`): six `Rgba16Float` textures at the render size
/// (illumination ping-pong, history, moments).
pub const SVGF: Cost = Cost::new(0, 0, 6 * 8);

/// DLSS Ray Reconstruction. Measured on the RTX 3050 Ti at 1920x1200 (oom-2):
/// NGX's working memory about 160 MiB, plus its guide textures at the render
/// size (20 B: two `Rgba8Unorm` albedos, `Rgba16Float` normal and roughness,
/// `R32Float` roughness). NGX's own memory grows with the output: 96 B per
/// output pixel on top of 96 MiB gives 300 MiB at 1920x1200 and about 860
/// MiB at 4K ("hundreds of MB at 4K").
pub const DLSS_RAY_RECONSTRUCTION: Cost = Cost::new(96, 96, 20);

/// The MetalFX temporal denoised scaler: Ray Reconstruction's guides and a
/// scaler of the same kind. Apple memory is shared, so the figure counts
/// against the working set.
pub const METALFX_DENOISER: Cost = Cost::new(64, 64, 20);

/// The inputs every temporal upscaler reads at the render size and that
/// exist only while one runs: the reactive and transparency masks, the
/// dilated depth and motion (12 B).
const UPSCALER_INPUTS: u64 = 12;

/// DLSS Super Resolution: NGX's feature at the output size ("hundreds of MB
/// at 4K"): 64 MiB plus 40 B per output pixel, 380 MiB at 4K.
pub const DLSS: Cost = Cost::new(64, 40, UPSCALER_INPUTS);

/// Intel XeSS. Measured on the RTX 3050 Ti at 1920x1200 (oom-2 triage):
/// context creation failed (`XESS_RESULT_ERROR_UNKNOWN`, -1000) with 213 MiB
/// free and succeeded with 601 MiB free, so it needs between the two. 96 MiB
/// plus 120 B per output pixel is 360 MiB there, above the middle of that
/// range, and 1 GiB at 4K.
pub const XESS: Cost = Cost::new(96, 120, UPSCALER_INPUTS);

/// AMD FSR 3.1 (`sp-fidelity`, WGSL): its internal textures at the output
/// size (history, luma, lock, accumulation), 32 MiB plus 32 B per output
/// pixel.
pub const FSR31: Cost = Cost::new(32, 32, UPSCALER_INPUTS);

/// AMD FSR 4 (AMD's runtime, a neural network): the network's weights and
/// working buffers on top of what FSR 3.1 keeps, 128 MiB plus 48 B per
/// output pixel.
pub const FSR4: Cost = Cost::new(128, 48, UPSCALER_INPUTS);

/// Apple MetalFX temporal scaler.
pub const METALFX: Cost = Cost::new(16, 24, UPSCALER_INPUTS);

/// FSR 1: one spatial pass into one `Rgba16Float` output.
pub const FSR1: Cost = Cost::new(0, 8, 0);

/// DLSS Frame Generation: NGX's optical flow and interpolation at the output
/// size ("hundreds of MB at 4K"), and the presenter's extra frames (each an
/// `Rgba8Unorm` at the output size, three of them). 128 MiB plus 96 B per
/// output pixel, 890 MiB at 4K.
pub const DLSS_FRAME_GENERATION: Cost = Cost::new(128, 96, 0);

/// FSR 3.1 Frame Generation: optical flow, the interpolated frame and the
/// presenter's extra frames at the output size. 32 MiB plus 64 B per output
/// pixel, 540 MiB at 4K.
pub const FSR_FRAME_GENERATION: Cost = Cost::new(32, 64, 0);

// --- Using it ---------------------------------------------------------------

/// What runs on one camera, as far as memory goes. `upscaler` and `quality`
/// are what runs: under a denoiser that upscales, its technique (DLSS for Ray
/// Reconstruction, MetalFX for the MetalFX denoiser) and the quality it runs
/// at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub solari: bool,
    pub denoiser: SolariDenoiser,
    pub upscaler: UpscalerTechnique,
    pub quality: UpscalerQuality,
    pub frame_generation: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            solari: false,
            denoiser: SolariDenoiser::None,
            upscaler: UpscalerTechnique::Off,
            quality: UpscalerQuality::Quality,
            frame_generation: false,
        }
    }
}

/// The output size divided by the render size, per axis (`bevy_upscalers`'
/// `UpscalingQuality::ratio`).
pub fn ratio(quality: UpscalerQuality) -> f64 {
    match quality {
        UpscalerQuality::NativeAa => 1.0,
        UpscalerQuality::Quality => 1.5,
        UpscalerQuality::Balanced => 1.7,
        UpscalerQuality::Performance => 2.0,
        UpscalerQuality::UltraPerformance => 3.0,
    }
}

impl Setup {
    /// Whether an upscaler runs, so that the quality sets the render size.
    pub fn upscales(&self) -> bool {
        self.upscaler != UpscalerTechnique::Off || self.denoiser.upscales()
    }

    /// The pixels rendered for `output_pixels` shown.
    pub fn render_pixels(&self, output_pixels: u64) -> u64 {
        if !self.upscales() {
            return output_pixels;
        }
        let ratio = ratio(self.quality);
        (output_pixels as f64 / (ratio * ratio)).ceil() as u64
    }

    /// The estimated bytes of everything in this setup that the table
    /// covers, at `output_pixels`. Only differences between two setups mean
    /// anything: the scene, the shadow maps and the rest are not in it.
    pub fn bytes(&self, output_pixels: u64) -> u64 {
        let render = self.render_pixels(output_pixels);
        let at = |cost: Cost| cost.bytes(output_pixels, render);
        let mut total = at(RASTER_VIEW);
        if self.solari {
            total += at(SOLARI);
            total += match self.denoiser {
                SolariDenoiser::None => 0,
                SolariDenoiser::Svgf => at(SVGF),
                SolariDenoiser::DlssRayReconstruction => at(DLSS_RAY_RECONSTRUCTION),
                SolariDenoiser::MetalFxDenoiser => at(METALFX_DENOISER),
            };
        }
        // A denoiser that upscales is the upscaler.
        if !(self.solari && self.denoiser.upscales()) {
            total += match self.upscaler {
                UpscalerTechnique::Off => 0,
                UpscalerTechnique::Fsr1 => at(FSR1),
                UpscalerTechnique::Fsr31 => at(FSR31),
                UpscalerTechnique::Fsr4 => at(FSR4),
                UpscalerTechnique::Dlss => at(DLSS),
                UpscalerTechnique::Xess => at(XESS),
                UpscalerTechnique::MetalFx => at(METALFX),
            };
        }
        if self.frame_generation {
            total += match self.upscaler {
                UpscalerTechnique::Dlss => at(DLSS_FRAME_GENERATION),
                _ => at(FSR_FRAME_GENERATION),
            };
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UHD: u64 = 3840 * 2160;
    const WUXGA: u64 = 1920 * 1200;

    fn gib(bytes: u64) -> f64 {
        bytes as f64 / (1u64 << 30) as f64
    }

    #[test]
    fn costs_scale_with_the_pixels() {
        let dlss = Setup {
            upscaler: UpscalerTechnique::Dlss,
            quality: UpscalerQuality::NativeAa,
            ..Setup::default()
        };
        let off = Setup::default();
        let at_4k = dlss.bytes(UHD) - off.bytes(UHD);
        let at_1080 = dlss.bytes(UHD / 4) - off.bytes(UHD / 4);
        // A quarter of the pixels: the per-pixel part is a quarter, the fixed
        // part stays.
        assert_eq!(at_4k - DLSS.fixed, 4 * (at_1080 - DLSS.fixed));
        // A lower quality renders fewer pixels.
        let performance = Setup {
            quality: UpscalerQuality::Performance,
            ..dlss
        };
        assert_eq!(performance.render_pixels(UHD), UHD / 4);
        assert!(performance.bytes(UHD) < dlss.bytes(UHD));
        // Without an upscaler the quality changes nothing.
        let native = Setup {
            quality: UpscalerQuality::UltraPerformance,
            ..off
        };
        assert_eq!(native.bytes(UHD), off.bytes(UHD));
    }

    #[test]
    fn the_measured_figures_are_covered() {
        // Solari's working set at 4K, measured 1.5 to 2 GB, plus its scene.
        let solari = Setup {
            solari: true,
            quality: UpscalerQuality::NativeAa,
            ..Setup::default()
        };
        let working_set = solari.bytes(UHD) - Setup::default().bytes(UHD) - 384 * MIB;
        assert!(
            (1.5..=2.0).contains(&gib(working_set)),
            "{}",
            gib(working_set)
        );
        // XeSS at 1920x1200: failed with 213 MiB free, ran with 601 MiB.
        let xess = Setup {
            upscaler: UpscalerTechnique::Xess,
            quality: UpscalerQuality::Quality,
            ..Setup::default()
        };
        let base = Setup {
            quality: UpscalerQuality::Quality,
            ..Setup::default()
        };
        let need = xess.bytes(WUXGA).saturating_sub(base.bytes(WUXGA));
        assert!((213 * MIB..601 * MIB).contains(&need), "{}", need / MIB);
        // Ray Reconstruction at 1920x1200: at least the measured 160 MiB
        // and its guides.
        let rr = Setup {
            solari: true,
            denoiser: SolariDenoiser::DlssRayReconstruction,
            upscaler: UpscalerTechnique::Dlss,
            quality: UpscalerQuality::NativeAa,
            frame_generation: false,
        };
        let rr_only = rr.bytes(WUXGA) - solari.bytes(WUXGA);
        assert!(rr_only >= 160 * MIB + 20 * WUXGA);
    }

    /// The table at 4K and 1920x1200, for `docs/gpu-memory.md`.
    #[test]
    fn cost_table() {
        let rows: [(&str, Setup); 10] = [
            (
                "Solari (with its scene)",
                Setup {
                    solari: true,
                    ..Setup::default()
                },
            ),
            (
                "Solari + SVGF",
                Setup {
                    solari: true,
                    denoiser: SolariDenoiser::Svgf,
                    ..Setup::default()
                },
            ),
            (
                "Solari + DLSS RR",
                Setup {
                    solari: true,
                    denoiser: SolariDenoiser::DlssRayReconstruction,
                    upscaler: UpscalerTechnique::Dlss,
                    ..Setup::default()
                },
            ),
            (
                "DLSS",
                Setup {
                    upscaler: UpscalerTechnique::Dlss,
                    ..Setup::default()
                },
            ),
            (
                "DLSS + FG",
                Setup {
                    upscaler: UpscalerTechnique::Dlss,
                    frame_generation: true,
                    ..Setup::default()
                },
            ),
            (
                "XeSS",
                Setup {
                    upscaler: UpscalerTechnique::Xess,
                    ..Setup::default()
                },
            ),
            (
                "FSR 3.1",
                Setup {
                    upscaler: UpscalerTechnique::Fsr31,
                    ..Setup::default()
                },
            ),
            (
                "FSR 3.1 + FG",
                Setup {
                    upscaler: UpscalerTechnique::Fsr31,
                    frame_generation: true,
                    ..Setup::default()
                },
            ),
            (
                "FSR 4",
                Setup {
                    upscaler: UpscalerTechnique::Fsr4,
                    ..Setup::default()
                },
            ),
            (
                "MetalFX",
                Setup {
                    upscaler: UpscalerTechnique::MetalFx,
                    ..Setup::default()
                },
            ),
        ];
        println!("| Setup (Quality) | over TAA at 3840x2160 | over TAA at 1920x1200 |");
        for (name, setup) in rows {
            // Against TAA at full resolution: what switching it on from the
            // demo's default asks for.
            let over =
                |pixels: u64| setup.bytes(pixels) as i64 - Setup::default().bytes(pixels) as i64;
            println!(
                "| {name} | {} MiB | {} MiB |",
                over(UHD) / MIB as i64,
                over(WUXGA) / MIB as i64
            );
        }
    }
}
