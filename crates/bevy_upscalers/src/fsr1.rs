//! AMD FSR 1: spatial upscaling, after temporal anti-aliasing at the render resolution.
//!
//! FSR 1 reconstructs edges from one frame and wants an anti-aliased one, so a small TAA pass runs
//! first on the jittered frame, with the depth and motion vectors the temporal techniques read.
//! Then EASU upscales and RCAS sharpens (`fsr1.wgsl`). Plain WGSL compute: it runs wherever wgpu
//! does, and costs far less than FSR 3.1; the choice for GPUs where FSR 3.1 costs more than it
//! saves.

use crate::FrameGenError;
use crate::textures::storage_texture;

/// What [`Fsr1Upscaler::record`] reads and writes for one frame.
pub(crate) struct Fsr1UpscaleInputs<'a> {
    /// The frame, scene-linear, at the render resolution. `Rgba16Float`.
    pub color: &'a wgpu::Texture,
    /// Reversed-Z depth at the render resolution. `R32Float`.
    pub depth: &'a wgpu::Texture,
    /// Bevy's motion vectors at the render resolution. `Rg16Float`.
    pub motion_vectors: &'a wgpu::Texture,
    /// The upscaled frame: `Rgba16Float` with `STORAGE_BINDING`, the output resolution large.
    pub output: &'a wgpu::Texture,
    /// How far the camera jitter moved the picture this frame, in render-resolution pixels (the
    /// FSR, DLSS and XeSS convention). The anti-aliasing pass takes it out.
    pub jitter: [f32; 2],
    /// Sharpening, 0 to 1.
    pub sharpness: f32,
    /// Forget the frames before this one: after a camera cut.
    pub reset: bool,
}

/// An FSR 1 upscaler for one view at one pair of resolutions.
pub(crate) struct Fsr1Upscaler {
    render_size: [u32; 2],
    output_size: [u32; 2],
    taa: wgpu::ComputePipeline,
    taa_layout: wgpu::BindGroupLayout,
    easu: wgpu::ComputePipeline,
    rcas: wgpu::ComputePipeline,
    filter_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The anti-aliased frame, last and this one, in turns.
    history: [wgpu::Texture; 2],
    /// EASU's output, which RCAS sharpens.
    upscaled: wgpu::Texture,
    frame: usize,
}

/// The new frame's weight in the history.
const BLEND: f32 = 0.1;

impl Fsr1Upscaler {
    /// Compiles the three passes and allocates the history.
    pub fn new(
        device: &wgpu::Device,
        render_size: [u32; 2],
        output_size: [u32; 2],
    ) -> Result<Self, FrameGenError> {
        catch_errors(device, || Self::create(device, render_size, output_size))
    }

    fn create(device: &wgpu::Device, render_size: [u32; 2], output_size: [u32; 2]) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fsr1"),
            source: wgpu::ShaderSource::Wgsl(include_str!("fsr1.wgsl").into()),
        });
        let compute = wgpu::ShaderStages::COMPUTE;
        let params = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: compute,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: compute,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba16Float,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let taa_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fsr1_taa"),
            entries: &[
                params,
                texture(1, false),
                texture(2, false),
                texture(3, false),
                texture(4, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: compute,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                storage(6),
            ],
        });
        let filter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fsr1_filter"),
            entries: &[params, texture(10, false), storage(11)],
        });
        let pipeline = |layout: &wgpu::BindGroupLayout, entry_point| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry_point),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let format = wgpu::TextureFormat::Rgba16Float;
        Self {
            render_size,
            output_size,
            taa: pipeline(&taa_layout, "taa"),
            easu: pipeline(&filter_layout, "easu"),
            rcas: pipeline(&filter_layout, "rcas"),
            taa_layout,
            filter_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("fsr1_history"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            history: [0, 1].map(|_| storage_texture(device, "fsr1_history", render_size, format)),
            upscaled: storage_texture(device, "fsr1_upscaled", output_size, format),
            frame: 0,
        }
    }

    /// The resolution it upscales from.
    pub fn render_size(&self) -> [u32; 2] {
        self.render_size
    }

    /// The length of the jitter sequence the anti-aliasing pass expects.
    pub fn jitter_phase_count(&self) -> u32 {
        8
    }

    /// Records the three passes.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &Fsr1UpscaleInputs,
    ) {
        // `Params` in fsr1.wgsl.
        let value: [f32; 8] = [
            self.render_size[0] as f32,
            self.render_size[1] as f32,
            self.output_size[0] as f32,
            self.output_size[1] as f32,
            if inputs.reset { 1.0 } else { BLEND },
            // RCAS takes stops below full strength: 2 at 0, 0 (full) at 1.
            (-2.0 * (1.0 - inputs.sharpness.clamp(0.0, 1.0))).exp2(),
            inputs.jitter[0],
            inputs.jitter[1],
        ];
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fsr1_params"),
            size: size_of::<[f32; 8]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: true,
        });
        params
            .slice(..)
            .get_mapped_range_mut()
            .expect("mapped at creation")
            .copy_from_slice(bytemuck::cast_slice(&value));
        params.unmap();

        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        let (previous, next) = (self.frame % 2, (self.frame + 1) % 2);
        self.frame = next;
        let (previous, next) = (view(&self.history[previous]), view(&self.history[next]));
        let upscaled = view(&self.upscaled);
        let output = view(inputs.output);
        let (color, depth, motion) = (
            view(inputs.color),
            view(inputs.depth),
            view(inputs.motion_vectors),
        );
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let uniform = wgpu::BindGroupEntry {
            binding: 0,
            resource: params.as_entire_binding(),
        };
        let taa = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fsr1_taa"),
            layout: &self.taa_layout,
            entries: &[
                uniform.clone(),
                texture(1, &color),
                texture(2, &depth),
                texture(3, &motion),
                texture(4, &previous),
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                texture(6, &next),
            ],
        });
        let filter = |source, destination| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fsr1_filter"),
                layout: &self.filter_layout,
                entries: &[
                    uniform.clone(),
                    texture(10, source),
                    texture(11, destination),
                ],
            })
        };
        let easu = filter(&next, &upscaled);
        let rcas = filter(&upscaled, &output);

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("fsr1"),
            timestamp_writes: None,
        });
        let groups = |[width, height]: [u32; 2]| (width.div_ceil(8), height.div_ceil(8));
        for (pipeline, group, size) in [
            (&self.taa, &taa, self.render_size),
            (&self.easu, &easu, self.output_size),
            (&self.rcas, &rcas, self.output_size),
        ] {
            let (x, y) = groups(size);
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(x, y, 1);
        }
    }
}

/// Runs `create`, and turns the wgpu errors it raised into one.
fn catch_errors<T>(device: &wgpu::Device, create: impl FnOnce() -> T) -> Result<T, FrameGenError> {
    use wgpu::ErrorFilter::{Internal, OutOfMemory, Validation};
    let mut scopes =
        [Validation, OutOfMemory, Internal].map(|filter| device.push_error_scope(filter));
    scopes.reverse();
    let created = create();
    let mut error = None;
    for scope in scopes {
        let mut future = std::pin::pin!(scope.pop());
        let context = &mut std::task::Context::from_waker(std::task::Waker::noop());
        if let std::task::Poll::Ready(Some(found)) = future.as_mut().poll(context) {
            error = Some(found);
        }
    }
    match error {
        Some(error) => Err(FrameGenError::Build(format!("FSR 1: {error}"))),
        None => Ok(created),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use half::f16;

    const RENDER: [u32; 2] = [16, 16];
    const OUTPUT: [u32; 2] = [24, 24];

    /// Upscales a frame `pixel(x, y)` gives, 4 frames still, and reads back the output.
    fn upscale(pixel: impl Fn(u32, u32) -> [f32; 3]) -> Option<Vec<[f32; 3]>> {
        let (_, device, queue) = crate::textures::test_gpu_with(
            wgpu::Backends::all(),
            wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES,
        )?;
        let mut upscaler = Fsr1Upscaler::new(&device, RENDER, OUTPUT).expect("built");
        let texture = |size, format| storage_texture(&device, "test", size, format);
        let color = texture(RENDER, wgpu::TextureFormat::Rgba16Float);
        let depth = texture(RENDER, wgpu::TextureFormat::R32Float);
        let motion = texture(RENDER, wgpu::TextureFormat::Rg16Float);
        let output = texture(OUTPUT, wgpu::TextureFormat::Rgba16Float);
        let mut texels = Vec::new();
        for y in 0..RENDER[1] {
            for x in 0..RENDER[0] {
                let [r, g, b] = pixel(x, y);
                texels.extend([r, g, b, 1.0].map(f16::from_f32));
            }
        }
        let write = |texture: &wgpu::Texture, bytes: &[u8], texel: u32| {
            queue.write_texture(
                texture.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(RENDER[0] * texel),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: RENDER[0],
                    height: RENDER[1],
                    depth_or_array_layers: 1,
                },
            );
        };
        write(&color, bytemuck::cast_slice(&texels), 8);
        let texel_count = (RENDER[0] * RENDER[1]) as usize;
        write(&depth, bytemuck::cast_slice(&vec![0.5f32; texel_count]), 4);
        write(
            &motion,
            bytemuck::cast_slice(&vec![f16::ZERO; texel_count * 2]),
            4,
        );

        let row = (OUTPUT[0] * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test"),
            size: (row * OUTPUT[1]) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        for frame in 0..4 {
            let inputs = Fsr1UpscaleInputs {
                color: &color,
                depth: &depth,
                motion_vectors: &motion,
                output: &output,
                jitter: [0.0; 2],
                sharpness: 0.0,
                reset: frame == 0,
            };
            upscaler.record(&device, &mut encoder, &inputs);
        }
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: OUTPUT[0],
                height: OUTPUT[1],
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = readback.slice(..).get_mapped_range().expect("mapped");
        let mut pixels = Vec::new();
        for y in 0..OUTPUT[1] {
            let line: &[f16] =
                bytemuck::cast_slice(&data[(y * row) as usize..][..(OUTPUT[0] * 8) as usize]);
            pixels.extend(line.chunks(4).map(|p| [p[0], p[1], p[2]].map(f16::to_f32)));
        }
        Some(pixels)
    }

    #[test]
    fn flat_colour_stays_flat() {
        let Some(pixels) = upscale(|_, _| [0.5, 0.25, 0.125]) else {
            return;
        };
        for pixel in &pixels {
            for (got, want) in pixel.iter().zip([0.5, 0.25, 0.125]) {
                assert!((got - want).abs() < 0.01, "{pixel:?}");
            }
        }
    }

    #[test]
    fn hdr_survives() {
        let Some(pixels) = upscale(|_, _| [8.0, 2.0, 0.5]) else {
            return;
        };
        for pixel in &pixels {
            for (got, want) in pixel.iter().zip([8.0f32, 2.0, 0.5]) {
                assert!((got - want).abs() < want * 0.03, "{pixel:?}");
            }
        }
    }

    #[test]
    fn an_edge_stays_in_range_and_in_order() {
        let Some(pixels) = upscale(|x, _| if x < 8 { [0.0; 3] } else { [1.0; 3] }) else {
            return;
        };
        for y in 0..OUTPUT[1] as usize {
            let line = &pixels[y * OUTPUT[0] as usize..][..OUTPUT[0] as usize];
            // No ringing: within the input's range, and rising across the edge.
            assert!(
                line.iter().all(|p| p[0] >= -1e-3 && p[0] <= 1.0 + 1e-2),
                "{line:?}"
            );
            assert!(
                line.windows(2).all(|w| w[1][0] >= w[0][0] - 1e-2),
                "{line:?}"
            );
            assert!(line[0][0] < 0.01 && line[OUTPUT[0] as usize - 1][0] > 0.99);
        }
    }
}
