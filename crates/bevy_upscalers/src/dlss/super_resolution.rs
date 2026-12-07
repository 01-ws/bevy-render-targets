//! DLSS Super Resolution, and DLSS Ray Reconstruction, which is Super Resolution that denoises a
//! raytraced picture on the way: it reads what Super Resolution reads plus guide buffers that say
//! what the surface behind every pixel is, and replaces it (the two never run on the same view).

use std::sync::Arc;

use super::ngx::{Binding, Feature, Ngx, Parameters, transition};
use super::{ffi, params};
use crate::{FrameGenError, UpscalingQuality};

/// What [`DlssUpscaler`] reads and writes for one frame; as
/// [`FsrUpscaleInputs`](crate::fsr::FsrUpscaleInputs), but owned, because DirectX 12 runs it later.
#[derive(Clone, Debug)]
pub(crate) struct DlssUpscaleInputs {
    pub color: wgpu::Texture,
    pub depth: wgpu::Texture,
    pub motion_vectors: wgpu::Texture,
    pub output: wgpu::Texture,
    /// What Ray Reconstruction reads on top; `None` for Super Resolution.
    pub guides: Option<DlssGuides>,
    pub motion_vector_scale: [f32; 2],
    pub jitter: [f32; 2],
    pub delta_ms: f32,
    pub reset: bool,
}

/// The surface behind every pixel of the colour, at the render resolution, for Ray Reconstruction.
#[derive(Clone, Debug)]
pub(crate) struct DlssGuides {
    /// What the surface reflects diffusely, `rgba8unorm`.
    pub diffuse_albedo: wgpu::Texture,
    /// What it reflects specularly towards the camera, `rgba8unorm`.
    pub specular_albedo: wgpu::Texture,
    /// The world-space normal, and the roughness in alpha, `rgba16float`.
    pub normal_roughness: wgpu::Texture,
    /// How what a mirror shows moved; the surface's own motion vectors where there is none.
    pub specular_motion_vectors: Option<wgpu::Texture>,
}

/// DLSS Super Resolution or Ray Reconstruction for one view at one pair of resolutions.
pub(crate) struct DlssUpscaler {
    feature: Feature,
    render_size: [u32; 2],
    output_size: [u32; 2],
    ray_reconstruction: bool,
}

const WHAT: &str = "DLSS Super Resolution";
const WHAT_RR: &str = "DLSS Ray Reconstruction";

/// `NVSDK_NGX_DLSS_Denoise_Mode_DLUnified`: the one mode there is.
const DENOISE_UNIFIED: i32 = 1;
/// `NVSDK_NGX_DLSS_Roughness_Mode_Packed`: the roughness is the alpha of the normals.
const ROUGHNESS_PACKED: u32 = 1;
/// `NVSDK_NGX_DLSS_Depth_Type_HW`: the depth buffer as it is, not a linear depth.
const DEPTH_HARDWARE: u32 = 1;

// `NVSDK_NGX_DLSS_Feature_Flags`.
const IS_HDR: i32 = 1 << 0;
const MOTION_VECTORS_LOW_RES: i32 = 1 << 1;
const DEPTH_INVERTED: i32 = 1 << 3;
const AUTO_EXPOSURE: i32 = 1 << 6;

/// `NVSDK_NGX_PerfQuality_Value`.
fn perf_quality(quality: UpscalingQuality) -> i32 {
    match quality {
        UpscalingQuality::Performance => 0,
        UpscalingQuality::Balanced => 1,
        UpscalingQuality::Quality => 2,
        UpscalingQuality::UltraPerformance => 3,
        UpscalingQuality::NativeAa => 5,
    }
}

impl DlssUpscaler {
    /// `ray_reconstruction` makes it DLSS Ray Reconstruction: [`DlssUpscaleInputs::guides`] are
    /// read then, and the picture is denoised as well.
    pub fn new(
        ngx: &Arc<Ngx>,
        quality: UpscalingQuality,
        output_size: [u32; 2],
        ray_reconstruction: bool,
    ) -> Result<Self, FrameGenError> {
        let perf_quality = perf_quality(quality);
        let render_size = if quality == UpscalingQuality::NativeAa {
            output_size
        } else if ray_reconstruction {
            ngx.optimal_render_size_of(
                params::RR_OPTIMAL_SETTINGS_CALLBACK,
                output_size,
                perf_quality,
            )?
        } else {
            ngx.optimal_render_size(output_size, perf_quality)?
        };
        let (what, id) = if ray_reconstruction {
            (WHAT_RR, ffi::FEATURE_RAY_RECONSTRUCTION)
        } else {
            (WHAT, ffi::FEATURE_SUPER_SAMPLING)
        };
        let feature = Feature::new(ngx, what, id, |parameters| {
            parameters.set_u32(params::WIDTH, render_size[0]);
            parameters.set_u32(params::HEIGHT, render_size[1]);
            parameters.set_u32(params::OUT_WIDTH, output_size[0]);
            parameters.set_u32(params::OUT_HEIGHT, output_size[1]);
            parameters.set_i32(params::PERF_QUALITY, perf_quality);
            parameters.set_i32(
                params::CREATE_FLAGS,
                IS_HDR | MOTION_VECTORS_LOW_RES | DEPTH_INVERTED | AUTO_EXPOSURE,
            );
            parameters.set_i32(params::ENABLE_OUTPUT_SUBRECTS, 0);
            if ray_reconstruction {
                parameters.set_i32(params::RR_DENOISE_MODE, DENOISE_UNIFIED);
                parameters.set_u32(params::RR_ROUGHNESS_MODE, ROUGHNESS_PACKED);
                parameters.set_u32(params::RR_USE_HW_DEPTH, DEPTH_HARDWARE);
            }
        })?;
        Ok(Self {
            feature,
            render_size,
            output_size,
            ray_reconstruction,
        })
    }

    /// Whether this is Ray Reconstruction, which does not run without
    /// [`DlssUpscaleInputs::guides`].
    pub fn ray_reconstruction(&self) -> bool {
        self.ray_reconstruction
    }

    fn what(&self) -> &'static str {
        if self.ray_reconstruction {
            WHAT_RR
        } else {
            WHAT
        }
    }

    pub fn render_size(&self) -> [u32; 2] {
        self.render_size
    }

    /// NVIDIA's recommendation: eight samples for every output pixel.
    pub fn jitter_phase_count(&self) -> u32 {
        let ratio = self.output_size[0] as f32 / self.render_size[0] as f32;
        (8.0 * ratio * ratio).ceil() as u32
    }

    /// Commands to submit before [`Self::evaluate`].
    pub fn prepare(&self, inputs: &DlssUpscaleInputs) -> wgpu::CommandBuffer {
        let mut encoder =
            self.feature
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("dlss_transitions"),
                });
        let guides = inputs.guides.iter().flat_map(|guides| {
            [
                Some(&guides.diffuse_albedo),
                Some(&guides.specular_albedo),
                Some(&guides.normal_roughness),
                guides.specular_motion_vectors.as_ref(),
            ]
            .into_iter()
            .flatten()
        });
        transition(
            &mut encoder,
            [&inputs.color, &inputs.depth, &inputs.motion_vectors]
                .into_iter()
                .chain(guides),
            [&inputs.output],
        );
        encoder.finish()
    }

    /// Whether [`Self::evaluate`] executes right away, and so has to wait until everything before
    /// is submitted.
    pub fn executes(&self) -> bool {
        self.feature.executes()
    }

    /// Runs DLSS. On Vulkan, returns the commands to submit.
    pub fn evaluate(
        &mut self,
        inputs: &DlssUpscaleInputs,
    ) -> Result<Option<wgpu::CommandBuffer>, FrameGenError> {
        let render_size = self.render_size;
        let what = self.what();
        let mut bindings = vec![
            Binding::input(params::COLOR, &inputs.color),
            Binding::input(params::DEPTH, &inputs.depth),
            Binding::input(params::MOTION_VECTORS, &inputs.motion_vectors),
        ];
        match (&inputs.guides, self.ray_reconstruction) {
            (Some(guides), true) => bindings.extend([
                Binding::input(params::RR_DIFFUSE_ALBEDO, &guides.diffuse_albedo),
                Binding::input(params::RR_SPECULAR_ALBEDO, &guides.specular_albedo),
                Binding::input(params::RR_NORMALS, &guides.normal_roughness),
                // Packed into the normals.
                Binding::optional(params::RR_ROUGHNESS, None),
                Binding::input(
                    params::RR_SPECULAR_MOTION_VECTORS,
                    guides
                        .specular_motion_vectors
                        .as_ref()
                        .unwrap_or(&inputs.motion_vectors),
                ),
            ]),
            (None, true) => {
                return Err(FrameGenError::DlssUnavailable(
                    "DLSS Ray Reconstruction was given no guide buffers".into(),
                ));
            }
            (_, false) => {}
        }
        self.feature.evaluate(
            what,
            &bindings,
            |parameters: &mut Parameters| {
                parameters.set_f32(params::JITTER_X, inputs.jitter[0]);
                parameters.set_f32(params::JITTER_Y, inputs.jitter[1]);
                parameters.set_f32(params::SHARPNESS, 0.0);
                parameters.set_i32(params::RESET, i32::from(inputs.reset));
                parameters.set_f32(params::MV_SCALE_X, inputs.motion_vector_scale[0]);
                parameters.set_f32(params::MV_SCALE_Y, inputs.motion_vector_scale[1]);
                parameters.set_u32(params::RENDER_WIDTH, render_size[0]);
                parameters.set_u32(params::RENDER_HEIGHT, render_size[1]);
                parameters.set_f32(params::PRE_EXPOSURE, 1.0);
                parameters.set_f32(params::EXPOSURE_SCALE, 1.0);
                parameters.set_f32(params::FRAME_TIME, inputs.delta_ms);
            },
            vec![(
                Binding::output(params::OUTPUT, &inputs.output),
                Box::new(|_: &mut Parameters| {}),
            )],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_quality_is_another_value() {
        let mut values = UpscalingQuality::ALL.map(perf_quality);
        values.sort_unstable();
        assert_eq!(values, [0, 1, 2, 3, 5]);
    }
}
