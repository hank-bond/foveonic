//! Measures completed ordinary egui navigator drawing against repeated full-resolution float presentation.

use super::gpu_tests::{state, state_for, texture};
use super::*;
use foveonic::color_space::TiffColorSpace;

fn pixels(rs: &egui_wgpu::RenderState, texture: &wgpu::Texture) -> Vec<u8> {
    let row =
        (texture.width() * texture.format().block_copy_size(None).unwrap()).div_ceil(256) * 256;
    let buffer = rs.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Synthetic presentation comparison"),
        size: u64::from(row * texture.height()),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = rs.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(texture.height()),
            },
        },
        texture.size(),
    );
    rs.queue.submit(Some(encoder.finish()));
    let (tx, rx) = mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            tx.send(result).unwrap();
        });
    rs.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    rx.recv().unwrap().unwrap();
    let bytes = buffer
        .slice(..)
        .get_mapped_range()
        .expect("mapped")
        .to_vec();
    buffer.unmap();
    bytes
}

fn displayed_pixel(rs: &egui_wgpu::RenderState, texture: &wgpu::Texture) -> [u8; 4] {
    let bytes = pixels(rs, texture);
    std::array::from_fn(|channel| {
        let value = half::f16::from_le_bytes([bytes[channel * 2], bytes[channel * 2 + 1]]).to_f32();
        if channel == 3 {
            (value.clamp(0., 1.) * 255.).round() as u8
        } else {
            (foveonic::preview::encode_sample(foveonic::color_space::TiffColorSpace::Srgb, value)
                / 257) as u8
        }
    })
}

#[test]
#[ignore = "requires a GPU"]
fn signed_difference_subtracts_unmapped_samples_and_preserves_display_neutral() {
    let rs = state();
    let make_source = || {
        texture(
            &rs,
            [1, 1],
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        )
    };
    let output = make_source();
    let input = make_source();
    let target = texture(
        &rs,
        [1, 1],
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let upload = |texture: &wgpu::Texture, value: [f32; 4]| {
        rs.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&value),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16),
                rows_per_image: Some(1),
            },
            texture.size(),
        );
    };
    for (space, range) in [
        (Space::CalibratedLayers, 4095.),
        (
            Space::LinearRgb(foveonic::image::ColorSpace::AdobeRgb),
            4095.,
        ),
        (Space::ToneMappedRgb(foveonic::image::ColorSpace::Srgb), 1.),
    ] {
        for baseline in [-range * 0.125, range * 2.] {
            for gain in [1., 32., 1024.] {
                for (fraction, expected) in
                    [(-1., 0_u8), (-0.5, 64), (0., 128), (0.5, 191), (1., 255)]
                {
                    let delta = fraction * range / gain;
                    upload(&input, [baseline, baseline, baseline, 1.]);
                    // Change only channel 1 to catch accidental use of another channel.
                    upload(&output, [baseline, baseline + delta, baseline, 1.]);
                    viewport::prepare_preview(
                        &rs,
                        &foveonic::priority::Gate::default(),
                        &output,
                        space,
                        &target,
                        viewport::Mapping {
                            channel: 1,
                            input: false,
                            difference_gain: gain,
                            signal_scale: 1.,
                        },
                        Some(&input),
                        None,
                    );
                    let bytes = displayed_pixel(&rs, &target);
                    for value in &bytes[..3] {
                        assert!(
                            value.abs_diff(expected) <= 1,
                            "{space:?} baseline={baseline} gain={gain} delta={delta}: {value} != {expected}"
                        );
                    }
                    assert_eq!(bytes[3], 255);
                }
            }
        }
    }
    // The normal output mapping must ignore a retained reference when Difference is off.
    upload(&output, [0.25; 4]);
    upload(&input, [0.9; 4]);
    viewport::prepare_preview(
        &rs,
        &foveonic::priority::Gate::default(),
        &output,
        Space::ToneMappedRgb(foveonic::image::ColorSpace::Srgb),
        &target,
        viewport::Mapping::normal(1),
        Some(&input),
        None,
    );
    assert!(displayed_pixel(&rs, &target)[0].abs_diff(137) <= 1);
    viewport::prepare_preview(
        &rs,
        &foveonic::priority::Gate::default(),
        &input,
        Space::ToneMappedRgb(foveonic::image::ColorSpace::Srgb),
        &target,
        viewport::Mapping {
            input: true,
            ..viewport::Mapping::normal(1)
        },
        Some(&input),
        None,
    );
    assert!(displayed_pixel(&rs, &target)[0].abs_diff(243) <= 1);
}

#[test]
#[ignore = "requires a GPU"]
fn romm_presentation_converts_and_clips_without_changing_float_source() {
    let rs = state();
    let source = texture(
        &rs,
        [1, 1],
        wgpu::TextureFormat::Rgba32Float,
        wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let target = texture(
        &rs,
        [1, 1],
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    // At low intensity, ROMM green converts to approximately (-0.073, 0.123, -0.015)
    // in linear sRGB. This distinguishes its primary conversion from Adobe RGB.
    for (green, expected) in [(0.1_f32, 98_u8), (1.2, 255)] {
        let value = [0., green, 0., 1.];
        rs.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&value),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16),
                rows_per_image: Some(1),
            },
            source.size(),
        );
        let before = pixels(&rs, &source);
        viewport::prepare_preview(
            &rs,
            &foveonic::priority::Gate::default(),
            &source,
            Space::ToneMappedRgb(foveonic::image::ColorSpace::ProPhotoRgb),
            &target,
            viewport::Mapping::normal(-1),
            None,
            None,
        );
        let displayed = displayed_pixel(&rs, &target);
        assert_eq!(displayed[0], 0);
        assert!(
            displayed[1].abs_diff(expected) <= 1,
            "green={green}: {:?}",
            &displayed[..4]
        );
        assert_eq!(displayed[2], 0);
        assert_eq!(displayed[3], 255);
        assert_eq!(pixels(&rs, &source), before);
        let retained = f32::from_le_bytes(before[4..8].try_into().unwrap());
        assert_eq!(retained, green);
    }
}

/// Largest difference between drawing paths: two half-float steps just below one,
/// since the egui path stores and samples a half-float tile before encoding.
const DRAWING_TOLERANCE: f32 = 1. / 1024.;

#[test]
#[ignore = "requires a GPU; reports completed old/new navigator drawing without profiling synchronization"]
fn ordinary_navigator_drawing_cost() {
    // Presentation and navigator tiles use half floats on every platform.
    let rs = state_for(wgpu::TextureFormat::Rgba16Float);
    let extent = [512, 341];
    let source = texture(
        &rs,
        [4704, 3136],
        wgpu::TextureFormat::Rgba32Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let tile = texture(
        &rs,
        extent,
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let old_target = texture(
        &rs,
        extent,
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let new_target = texture(
        &rs,
        extent,
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    // Native-sized synthetic source, initialized entirely on GPU. No photographic samples are read back.
    let view = source.create_view(&Default::default());
    let mut encoder = rs.device.create_command_encoder(&Default::default());
    {
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Synthetic float source"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.15,
                        g: 0.35,
                        b: 0.65,
                        a: 1.,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
    }
    rs.queue.submit(Some(encoder.finish()));
    let space = Space::ToneMappedRgb(foveonic::image::ColorSpace::Srgb);
    viewport::prepare_preview(
        &rs,
        &foveonic::priority::Gate::default(),
        &source,
        space,
        &tile,
        viewport::Mapping::normal(-1),
        None,
        None,
    );
    rs.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    let id = rs.renderer.write().register_native_texture(
        &rs.device,
        &tile.create_view(&Default::default()),
        wgpu::FilterMode::Linear,
    );
    let rect = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(extent[0] as f32, extent[1] as f32),
    );
    let mut mesh = egui::epaint::Mesh::with_texture(id);
    mesh.add_rect_with_uv(
        rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        egui::Color32::WHITE,
    );
    let jobs = [egui::epaint::ClippedPrimitive {
        clip_rect: rect,
        primitive: egui::epaint::Primitive::Mesh(mesh),
    }];
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: extent,
        pixels_per_point: 1.,
    };
    let draw_new = || {
        let mut renderer = rs.renderer.write();
        let mut encoder = rs.device.create_command_encoder(&Default::default());
        let commands = renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &screen);
        assert!(commands.is_empty());
        let view = new_target.create_view(&Default::default());
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Ordinary egui navigator"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            renderer.render(&mut pass, &jobs, &screen);
        }
        rs.queue.submit(Some(encoder.finish()));
    };
    let draw_old = || {
        viewport::prepare_preview(
            &rs,
            &foveonic::priority::Gate::default(),
            &source,
            space,
            &old_target,
            viewport::Mapping::normal(-1),
            None,
            None,
        );
    };
    draw_old();
    draw_new();
    let old = pixels(&rs, &old_target);
    let new = pixels(&rs, &new_target);
    let floats = |bytes: Vec<u8>| -> Vec<f32> {
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| half::f16::from_le_bytes(b).to_f32())
            .collect()
    };
    // Preparation writes linear samples to float targets, and egui encodes
    // the tile it samples for the encoded framebuffer.
    let encoded = |(i, linear): (usize, &f32)| {
        if i % 4 == 3 {
            *linear
        } else {
            f32::from(foveonic::preview::encode_sample(
                TiffColorSpace::Srgb,
                *linear,
            )) / 65535.
        }
    };
    let (old, new) = (floats(old), floats(new));
    let largest = old
        .iter()
        .enumerate()
        .map(encoded)
        .zip(&new)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max);
    assert!(largest <= DRAWING_TOLERANCE, "largest difference {largest}");
    // Alternate the order so warming and clock changes do not favor one path.
    // Include preparation, submission, and completion but leave shared overlays out.
    let mut old_ms = Vec::new();
    let mut new_ms = Vec::new();
    for round in 0..5 {
        for ordinary in if round % 2 == 0 {
            [false, true]
        } else {
            [true, false]
        } {
            let started = Instant::now();
            for _ in 0..25 {
                if ordinary {
                    draw_new();
                } else {
                    draw_old();
                }
            }
            // Wait once for the batch so per-draw waits do not distort the cost of
            // ordinary drawing.
            rs.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("GPU polling failed");
            let elapsed = started.elapsed().as_secs_f64() * 1000. / 25.;
            if ordinary {
                new_ms.push(elapsed);
            } else {
                old_ms.push(elapsed);
            }
        }
    }
    old_ms.sort_by(f64::total_cmp);
    new_ms.sort_by(f64::total_cmp);
    eprintln!(
        "NAVIGATOR-DRAW old_completed_median_ms={:.3} ordinary_completed_median_ms={:.3} old_rounds={old_ms:?} ordinary_rounds={new_ms:?}",
        old_ms[2], new_ms[2]
    );
    rs.renderer.write().free_texture(&id);
}

#[test]
#[ignore = "requires a GPU"]
fn rotation_presentation_preserves_quarter_turn_pixel_locations() {
    let rs = state();
    let source = texture(
        &rs,
        [4, 3],
        wgpu::TextureFormat::Rgba32Float,
        wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let values: Vec<f32> = (0..12)
        .flat_map(|i| [0.1 + i as f32 * 0.04, 0.25, 0.5, 1.])
        .collect();
    rs.queue.write_texture(
        source.as_image_copy(),
        bytemuck::cast_slice(&values),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(64),
            rows_per_image: Some(3),
        },
        source.size(),
    );
    for turns in 0..4 {
        let extent = if turns % 2 == 0 { [4, 3] } else { [3, 4] };
        let target = texture(
            &rs,
            extent,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        viewport::prepare_preview(
            &rs,
            &foveonic::priority::Gate::default(),
            &source,
            Space::ToneMappedRgb(foveonic::image::ColorSpace::Srgb),
            &target,
            viewport::Mapping::normal(-1),
            None,
            Some(crate::framing::Presentation {
                rotation: foveonic::rotation::Rotation { turns, degrees: 0. },
                native_extent: [4, 3],
            }),
        );
        let bytes = pixels(&rs, &target);
        for y in 0..extent[1] {
            for x in 0..extent[0] {
                let [sx, sy] = match turns {
                    0 => [x, y],
                    1 => [y, 2 - x],
                    2 => [3 - x, 2 - y],
                    _ => [3 - y, x],
                };
                let v = values[((sy * 4 + sx) * 4) as usize];
                let offset = (y * 256 + x * 8) as usize;
                let actual = half::f16::from_le_bytes([bytes[offset], bytes[offset + 1]]).to_f32();
                assert!(
                    (actual - v).abs() < 0.0005,
                    "turns {turns} {x},{y}: {actual} vs {v}"
                );
            }
        }
    }
}

/// A photograph stored with half its rows, as Merrill Medium is, must turn
/// like the same photograph stored with all of them.
#[test]
#[ignore = "requires a GPU"]
fn free_rotation_follows_the_photograph_shape_not_the_stored_rows() {
    const SIDE: u32 = 32;
    let rs = state();
    // Red and green hold the horizontal and vertical texture position, so
    // each drawn pixel reports where in the photograph it was sampled.
    let rotated = |rows: u32| {
        let source = texture(
            &rs,
            [SIDE, rows],
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let values: Vec<f32> = (0..rows)
            .flat_map(|y| {
                (0..SIDE).flat_map(move |x| {
                    [
                        (x as f32 + 0.5) / SIDE as f32,
                        (y as f32 + 0.5) / rows as f32,
                        0.,
                        1.,
                    ]
                })
            })
            .collect();
        rs.queue.write_texture(
            source.as_image_copy(),
            bytemuck::cast_slice(&values),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIDE * 16),
                rows_per_image: Some(rows),
            },
            source.size(),
        );
        let target = texture(
            &rs,
            [SIDE, SIDE],
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        viewport::prepare_preview(
            &rs,
            &foveonic::priority::Gate::default(),
            &source,
            Space::ToneMappedRgb(foveonic::image::ColorSpace::Srgb),
            &target,
            viewport::Mapping::normal(-1),
            None,
            Some(crate::framing::Presentation {
                rotation: foveonic::rotation::Rotation {
                    turns: 0,
                    degrees: 30.,
                },
                native_extent: [SIDE, SIDE],
            }),
        );
        pixels(&rs, &target)
    };
    let full = rotated(SIDE);
    let half = rotated(SIDE / 2);
    let sample = |bytes: &[u8], x: u32, y: u32, channel: u32| {
        // Rows of 16-bit RGBA texels need no padding at this width.
        let offset = ((y * SIDE + x) * 8 + channel * 2) as usize;
        half::f16::from_le_bytes([bytes[offset], bytes[offset + 1]]).to_f32()
    };
    // The middle stays inside the photograph at any angle.
    for y in SIDE / 4..SIDE * 3 / 4 {
        for x in SIDE / 4..SIDE * 3 / 4 {
            for channel in 0..2 {
                let (expected, actual) =
                    (sample(&full, x, y, channel), sample(&half, x, y, channel));
                assert!(
                    (actual - expected).abs() < 0.02,
                    "{x},{y} channel {channel}: {actual} vs {expected}"
                );
            }
        }
    }
}
