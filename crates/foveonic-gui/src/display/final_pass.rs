//! Draws the window's composition into its surface, converting to a destination display profile and encoding for the surface's tag.

use super::{profile::LUT_SIZE, Presentation, Profile};
use eframe::{egui_wgpu, wgpu};
use std::{collections::HashMap, sync::Arc};

/// The format egui and the viewport draw into: extended encoded sRGB, as on
/// macOS, so UI blending and photographic encoding stay the same.
pub const COMPOSITION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const LUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The pure power KWin and Mutter decode 8-bit sRGB windows with. The
/// pass-through Wayland window decodes with it too, so it shows as the
/// desktop's other windows do: on each platform the app matches how the system
/// decodes other sRGB windows (owner, 2026-12-08).
const PASS_THROUGH_GAMMA: f32 = 2.2;

/// Shared between the painter, which draws with it, and the display host,
/// which chooses the destination profile.
#[derive(Clone, Default)]
pub struct FinalPass(Arc<foveonic::platform::sync::Mutex<State>>);

struct State {
    convert_to: Option<Arc<Profile>>,
    sdr_white: f32,
    gpu: Option<Gpu>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            convert_to: None,
            sdr_white: 1.,
            gpu: None,
        }
    }
}

struct Gpu {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    sampler: wgpu::Sampler,
    /// By output format, conversion, linear output and the bits of the output's
    /// white and gamma.
    pipelines: HashMap<(wgpu::TextureFormat, bool, bool, u32, u32), wgpu::RenderPipeline>,
    /// The LUT on the GPU and the profile it was built from.
    lut: Option<(Arc<Profile>, wgpu::TextureView)>,
    /// Bound in place of a LUT when nothing converts.
    empty_lut: wgpu::TextureView,
}

impl FinalPass {
    #[cfg_attr(
        any(macos, browser),
        allow(dead_code, reason = "these hosts convert themselves")
    )]
    pub fn set(&self, convert_to: Option<Arc<Profile>>, sdr_white: f32) {
        let mut state = self.0.lock().unwrap();
        state.convert_to = convert_to;
        state.sdr_white = sdr_white;
    }

    pub fn configuration(&self) -> egui_wgpu::FinalPass {
        let pass = self.clone();
        egui_wgpu::FinalPass {
            composition_format: COMPOSITION_FORMAT,
            draw: Arc::new(move |frame| pass.draw(frame)),
            pass_through_gamma: PASS_THROUGH_GAMMA,
        }
    }

    pub fn draw(&self, frame: egui_wgpu::FinalPassFrame<'_>) {
        let mut state = self.0.lock().unwrap();
        let state = &mut *state;
        let output = Presentation {
            format: frame.output_format,
            color_space: frame.output_color_space,
        };
        let gpu = state.gpu.get_or_insert_with(|| Gpu::new(frame.device));
        let lut = match &state.convert_to {
            Some(profile) => gpu.lut_for(frame.device, frame.encoder, profile).clone(),
            None => gpu.empty_lut.clone(),
        };
        let pipeline = gpu
            .pipeline(
                frame.device,
                &output,
                state.convert_to.is_some(),
                state.sdr_white,
            )
            .clone();
        let bind_group = frame.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("final pass"),
            layout: &gpu.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(frame.composition),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&lut),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&gpu.sampler),
                },
            ],
        });
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("final pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame.output,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Presentation {
    /// Linear float surfaces and sRGB formats take linear values.
    fn linear_output(&self) -> bool {
        self.linear_float() || self.format.has_srgb_suffix()
    }

    /// The surface takes linear float values whose white sits by value: it is
    /// tagged scRGB, or it is pass-through, which the app describes as linear
    /// extended sRGB with white at 1.
    fn linear_float(&self) -> bool {
        matches!(
            self.color_space,
            wgpu::SurfaceColorSpace::ExtendedSrgbLinear | wgpu::SurfaceColorSpace::PassThrough
        )
    }

    /// The pure power linear output decodes with, 0 for the sRGB curve, as the
    /// shader takes it.
    fn output_gamma(&self) -> f32 {
        if self.color_space == wgpu::SurfaceColorSpace::PassThrough {
            PASS_THROUGH_GAMMA
        } else {
            0.
        }
    }

    /// The output value of SDR white. Only linear float surfaces place white by
    /// value.
    fn output_white(&self, sdr_white: f32) -> f32 {
        if self.linear_float() {
            sdr_white
        } else {
            1.
        }
    }
}

impl Gpu {
    fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("final pass"),
            entries: &[
                texture_entry(0, wgpu::TextureViewDimension::D2, false),
                texture_entry(1, wgpu::TextureViewDimension::D3, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("final pass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("final pass LUT"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let empty_lut = lut_texture(device, 1).create_view(&Default::default());
        Self {
            layout,
            pipeline_layout,
            shader: device.create_shader_module(wgpu::include_wgsl!("final_pass.wgsl")),
            sampler,
            pipelines: HashMap::new(),
            lut: None,
            empty_lut,
        }
    }

    fn pipeline(
        &mut self,
        device: &wgpu::Device,
        output: &Presentation,
        convert: bool,
        sdr_white: f32,
    ) -> &wgpu::RenderPipeline {
        let linear = output.linear_output();
        let white = output.output_white(sdr_white);
        let gamma = output.output_gamma();
        let key = (
            output.format,
            convert,
            linear,
            white.to_bits(),
            gamma.to_bits(),
        );
        self.pipelines.entry(key).or_insert_with(|| {
            let constants = [
                ("convert", f64::from(u8::from(convert))),
                ("linear_output", f64::from(u8::from(linear))),
                ("white", f64::from(white)),
                ("output_gamma", f64::from(gamma)),
            ];
            let compilation_options = wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("final pass"),
                layout: Some(&self.pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &self.shader,
                    entry_point: Some("vs_main"),
                    compilation_options: compilation_options.clone(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_main"),
                    compilation_options,
                    targets: &[Some(output.format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    /// Uploads a new profile's LUT through the frame's own commands, so the
    /// upload needs no queue operation of its own.
    fn lut_for(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        profile: &Arc<Profile>,
    ) -> &wgpu::TextureView {
        if !self
            .lut
            .as_ref()
            .is_some_and(|(uploaded, _)| Arc::ptr_eq(uploaded, profile))
        {
            let size = LUT_SIZE as u32;
            let texture = lut_texture(device, size);
            let texel_bytes = LUT_FORMAT.block_copy_size(None).expect("a color format");
            let row = size * texel_bytes;
            let padded_row = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("final pass LUT upload"),
                size: u64::from(padded_row * size * size),
                usage: wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            });
            let padding = (padded_row - row) as usize;
            let rows = profile
                .lut
                .as_chunks::<LUT_SIZE>()
                .0
                .iter()
                .flat_map(|texels| {
                    texels
                        .iter()
                        .flatten()
                        .flat_map(|value| value.to_le_bytes())
                        .chain(std::iter::repeat_n(0, padding))
                });
            buffer
                .slice(..)
                .get_mapped_range_mut()
                .expect("mapped at creation")
                .slice(..)
                .write_iter(rows);
            buffer.unmap();
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_row),
                        rows_per_image: Some(size),
                    },
                },
                texture.as_image_copy(),
                texture.size(),
            );
            self.lut = Some((profile.clone(), texture.create_view(&Default::default())));
        }
        &self.lut.as_ref().unwrap().1
    }
}

fn texture_entry(
    binding: u32,
    view_dimension: wgpu::TextureViewDimension,
    filterable: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension,
            multisampled: false,
        },
        count: None,
    }
}

fn lut_texture(device: &wgpu::Device, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("final pass LUT"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: size,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: LUT_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::profile::tests::{
        adobe_rgb, srgb_decode, ADOBE_GAMMA, LIGHT_TOLERANCE, SRGB_RED_IN_ADOBE,
    };
    use crate::display::tests::{device, encode};
    use half::f16;

    /// Encoded extended sRGB, as egui composes: red, mid grey, white and a
    /// green outside sRGB.
    const COMPOSITION: [[f32; 4]; 4] = [
        [1., 0., 0., 1.],
        [0.5, 0.5, 0.5, 1.],
        [1., 1., 1., 1.],
        [-0.2, 1.1, -0.1, 1.],
    ];
    const BYTES_PER_ROW: u32 = 256;

    /// Draws `COMPOSITION` through the pass into `format` and reads it back.
    fn present(
        format: wgpu::TextureFormat,
        color_space: wgpu::SurfaceColorSpace,
        convert_to: Option<Profile>,
        sdr_white: f32,
    ) -> Vec<[f32; 4]> {
        let (device, queue) = device();
        let extent = wgpu::Extent3d {
            width: COMPOSITION.len() as u32,
            height: 1,
            depth_or_array_layers: 1,
        };
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let composition = texture(
            COMPOSITION_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let texels: Vec<u8> = COMPOSITION
            .iter()
            .flatten()
            .flat_map(|value| f16::from_f32(*value).to_le_bytes())
            .collect();
        queue.write_texture(
            composition.as_image_copy(),
            &texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: None,
                rows_per_image: None,
            },
            extent,
        );
        let output = texture(
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let pass = FinalPass::default();
        pass.set(convert_to.map(Arc::new), sdr_white);
        let mut encoder = device.create_command_encoder(&Default::default());
        pass.draw(egui_wgpu::FinalPassFrame {
            device: &device,
            encoder: &mut encoder,
            composition: &composition.create_view(&Default::default()),
            output: &output.create_view(&Default::default()),
            output_format: format,
            output_color_space: color_space,
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(BYTES_PER_ROW),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(BYTES_PER_ROW),
                    rows_per_image: None,
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
        let data = buffer.slice(..).get_mapped_range().expect("mapped");
        let channels: Vec<f32> = match format {
            wgpu::TextureFormat::Rgba16Float => data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|bytes| f16::from_le_bytes(*bytes).to_f32())
                .collect(),
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
                data.iter().map(|&byte| f32::from(byte) / 255.).collect()
            }
            _ => unreachable!("the tests read only these formats"),
        };
        channels
            .as_chunks::<4>()
            .0
            .iter()
            .take(COMPOSITION.len())
            .copied()
            .collect()
    }

    fn assert_near(actual: f32, expected: f32, tolerance: f32, what: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{what}: {actual} against {expected}"
        );
    }

    /// 8-bit quantization plus half-float rounding.
    const EIGHT_BIT_TOLERANCE: f32 = 1. / 255.;
    const HALF_TOLERANCE: f32 = 2e-3;
    /// SDR white at 200 nits under Windows HDR, where scRGB 1.0 is 80 nits.
    const HDR_SDR_WHITE: f32 = 2.5;

    #[test]
    #[ignore = "requires a GPU"]
    fn surfaces_without_a_profile_show_the_composition() {
        // An sRGB format encodes the pass's linear output in hardware.
        for format in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ] {
            let shown = present(format, wgpu::SurfaceColorSpace::Auto, None, 1.);
            for (texel, expected) in shown.iter().zip(COMPOSITION) {
                for (channel, value) in texel.iter().zip(expected) {
                    let what = format!("{format:?}");
                    assert_near(*channel, value.clamp(0., 1.), EIGHT_BIT_TOLERANCE, &what);
                }
            }
        }
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn scrgb_keeps_extended_colors_in_linear_light_at_the_sdr_white() {
        for sdr_white in [1., HDR_SDR_WHITE] {
            let shown = present(
                wgpu::TextureFormat::Rgba16Float,
                wgpu::SurfaceColorSpace::ExtendedSrgbLinear,
                None,
                sdr_white,
            );
            for (texel, expected) in shown.iter().zip(COMPOSITION) {
                for channel in 0..3 {
                    let light = expected[channel].signum() * srgb_decode(expected[channel].abs());
                    let tolerance = HALF_TOLERANCE * sdr_white;
                    assert_near(texel[channel], light * sdr_white, tolerance, "scRGB");
                }
            }
        }
    }

    /// The pass-through Wayland window decodes with a pure 2.2 power, as KWin
    /// and Mutter decode 8-bit sRGB windows, and keeps white at 1 and colors
    /// outside sRGB.
    #[test]
    #[ignore = "requires a GPU"]
    fn a_wayland_pass_through_window_decodes_as_the_desktop_with_white_at_one() {
        let shown = present(
            wgpu::TextureFormat::Rgba16Float,
            wgpu::SurfaceColorSpace::PassThrough,
            None,
            1.,
        );
        for (texel, expected) in shown.iter().zip(COMPOSITION) {
            for channel in 0..3 {
                let value = expected[channel];
                let light = value.signum() * value.abs().powf(PASS_THROUGH_GAMMA);
                assert_near(texel[channel], light, HALF_TOLERANCE, "pass-through");
            }
        }
        assert_eq!(shown[2][..3], [1.; 3], "white");
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn a_profile_converts_red_to_device_values_and_keeps_neutrals() {
        let adobe = || Some(Profile::from_icc(&adobe_rgb()).unwrap());
        let untagged = present(
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::SurfaceColorSpace::Auto,
            adobe(),
            1.,
        );
        let scrgb = present(
            wgpu::TextureFormat::Rgba16Float,
            wgpu::SurfaceColorSpace::ExtendedSrgbLinear,
            adobe(),
            1.,
        );
        let light = |value: f32| value.max(0.).powf(ADOBE_GAMMA);
        let grey = srgb_decode(0.5).powf(1. / ADOBE_GAMMA);
        for channel in 0..3 {
            // Untagged surfaces take device values. scRGB takes them decoded
            // as sRGB, which Windows shows unchanged in SDR.
            for shown in [&untagged, &scrgb.iter().map(|t| t.map(encode)).collect()] {
                assert_near(
                    light(shown[0][channel]),
                    light(SRGB_RED_IN_ADOBE[channel]),
                    LIGHT_TOLERANCE + EIGHT_BIT_TOLERANCE,
                    "red",
                );
                assert_near(
                    shown[1][channel],
                    grey,
                    EIGHT_BIT_TOLERANCE + HALF_TOLERANCE,
                    "grey",
                );
                assert_near(shown[2][channel], 1., EIGHT_BIT_TOLERANCE, "white");
            }
        }
    }
}
