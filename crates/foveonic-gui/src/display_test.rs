//! Checks wide-gamut output and unchanged premultiplied UI blending on the floating surface.

use super::*;
use eframe::egui;
use wgpu::util::DeviceExt;

#[test]
fn display_context_and_refresh_transitions_are_stable() {
    let float = wgpu::TextureFormat::Rgba16Float;
    let extended = display_context(float, float, wgpu::SurfaceColorSpace::ExtendedSrgb);
    assert_eq!(extended["surface_format"], "Rgba16Float");
    assert_eq!(extended["composition_encoding"], "extended encoded sRGB");
    let srgb = wgpu::TextureFormat::Bgra8UnormSrgb;
    let fallback = display_context(srgb, srgb, wgpu::SurfaceColorSpace::Auto);
    assert_eq!(
        fallback["composition_encoding"],
        "linear input to sRGB attachment"
    );
    assert!(!Target::for_format(wgpu::TextureFormat::Bgra8UnormSrgb).extended());
    let surface = |format| Presentation {
        format,
        color_space: wgpu::SurfaceColorSpace::Auto,
    };
    assert_eq!(surface(srgb).srgb_fallback(), FLOATING_SURFACE);
    assert!(!surface(float).srgb_fallback());
    let mut error = None;
    assert_eq!(
        failure_change(&mut error, Some("unavailable")),
        FailureChange::Failed
    );
    assert_eq!(
        failure_change(&mut error, Some("unavailable")),
        FailureChange::Unchanged
    );
    assert_eq!(
        failure_change(&mut error, Some("different")),
        FailureChange::Failed
    );
    assert_eq!(failure_change(&mut error, None), FailureChange::Recovered);
    assert_eq!(failure_change(&mut error, None), FailureChange::Unchanged);
}

pub(crate) fn device() -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    pollster::block_on(adapter.request_device(&Default::default())).unwrap()
}
fn target(device: &wgpu::Device) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Floating display check"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}
fn read(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> [f32; 4] {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Floating display readback"),
        size: 256,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    let (sender, receiver) = foveonic::platform::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        sender.send(r).unwrap();
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    receiver.recv().unwrap().unwrap();
    let data = buffer.slice(..).get_mapped_range().expect("mapped");
    std::array::from_fn(|i| {
        half::f16::from_bits(u16::from_le_bytes([data[i * 2], data[i * 2 + 1]])).to_f32()
    })
}
pub(crate) fn encode(v: f32) -> f32 {
    let a = v.abs();
    v.signum()
        * if a <= 0.0031308 {
            12.92 * a
        } else {
            1.055 * a.powf(1. / 2.4) - 0.055
        }
}

#[test]
#[ignore = "gpu"]
fn photographic_shader_preserves_extended_colors_and_retains_the_srgb_fallback() {
    let (device, queue) = device();
    let source = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Adobe RGB source"),
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        size: wgpu::Extent3d {
            width: 6,
            height: 6,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    // Bilinear sampling at the center sees solid green. The surrounding black
    // pixels must contribute when the photograph is reduced for display.
    let mut pixels = [[[0_f32, 0., 0., 1.]; 6]; 6];
    for row in &mut pixels[2..4] {
        row[2..4].fill([0., 1., 0., 1.]);
    }
    queue.write_texture(
        source.as_image_copy(),
        bytemuck::cast_slice(&pixels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(6 * 16),
            rows_per_image: None,
        },
        source.size(),
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Actual photographic display shader"),
        source: wgpu::ShaderSource::Wgsl(
            format!(
                "{}\n{}",
                egui_wgpu::COLOR_TRANSFORM_SHADER,
                include_str!("view.wgsl")
            )
            .into(),
        ),
    });
    use foveonic::color_space::{ColorSpace, TiffColorSpace};
    let primaries = TiffColorSpace::Srgb.transform(ColorSpace::AdobeRgb);
    let colors = [false, true].into_iter().flat_map(|extended| {
        [
            None,
            Some(TiffColorSpace::AdobeRgb),
            Some(TiffColorSpace::Srgb),
            Some(TiffColorSpace::ProPhotoRgb),
        ]
        .map(|gamut| (extended, gamut, [0.; 4], 1.))
    });
    let filtered = [
        (false, None, [1., 3., 1., 0.], 3. / 4.),
        (false, None, [1.5, 3., 1., 0.], 17. / 24.),
        (false, None, [3., 3., 0.5, 0.], 13. / 18.),
        (false, None, [3., 3., 1., 0.], 4. / 9.),
        (false, None, [6., 6., 1., 0.], 1. / 9.),
    ];
    for (extended, gamut, sampling, green) in colors.chain(filtered) {
        let transform = gamut
            .map(|space| {
                egui_wgpu::ColorTransform::new(
                    space.transform(ColorSpace::Srgb),
                    TiffColorSpace::Srgb.transform(space.into()),
                )
            })
            .unwrap_or_default();
        let params = ViewParams {
            rotation: [[1., 0., 0., 0.], [0., 1., 0., 0.]],
            rect: [0., 0., 1., 1.],
            circle: [0.; 4],
            sampling,
            options: [-1., 1., 1., 0.],
            primaries,
            color_transform: transform,
        };
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let constants = [("EXTENDED_DISPLAY", f64::from(extended))];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::TextureFormat::Rgba16Float.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let view = source.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        let output = target(&device);
        let output_view = output.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..6, 0..1);
        }
        queue.submit([encoder.finish()]);
        let actual = read(&device, &queue, &output);
        let expected = if extended && gamut != Some(TiffColorSpace::Srgb) {
            [
                encode(primaries[0][1]),
                encode(primaries[1][1]),
                encode(primaries[2][1]),
                1.,
            ]
        } else {
            [0., encode((green * primaries[1][1]).clamp(0., 1.)), 0., 1.]
        };
        for (a, b) in actual.into_iter().zip(expected) {
            assert!(
                (a - b).abs() < 0.0005,
                "extended={extended} sampling={sampling:?}: {actual:?} != {expected:?}"
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn floating_egui_keeps_white_transparency_white() {
    let (device, queue) = device();
    let mut renderer = egui_wgpu::Renderer::new(
        &device,
        wgpu::TextureFormat::Rgba16Float,
        egui_wgpu::RendererOptions {
            msaa_samples: 1,
            dithering: false,
            ..Default::default()
        },
    );
    let texture_id = egui::TextureId::Managed(0);
    renderer.update_texture(
        &device,
        &queue,
        texture_id,
        &egui::epaint::ImageDelta::full(
            egui::ColorImage::filled(
                [1, 1],
                egui::Color32::from_rgba_premultiplied(128, 128, 128, 128),
            ),
            egui::TextureOptions::NEAREST,
        ),
    );
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1., 1.));
    let mut mesh = egui::Mesh::with_texture(texture_id);
    mesh.add_rect_with_uv(rect, rect, egui::Color32::WHITE);
    let jobs = [egui::ClippedPrimitive {
        clip_rect: rect,
        primitive: egui::epaint::Primitive::Mesh(mesh),
    }];
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [1, 1],
        pixels_per_point: 1.,
    };
    use foveonic::color_space::{ColorSpace, TiffColorSpace};
    for destination in [
        None,
        Some(TiffColorSpace::Srgb),
        Some(TiffColorSpace::AdobeRgb),
        Some(TiffColorSpace::ProPhotoRgb),
    ] {
        renderer.set_color_transform(
            destination
                .map(|space| {
                    egui_wgpu::ColorTransform::new(
                        space.transform(ColorSpace::Srgb),
                        TiffColorSpace::Srgb.transform(space.into()),
                    )
                })
                .unwrap_or_default(),
        );
        let output = target(&device);
        let output_view = output.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let commands = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        queue.submit(commands.into_iter().chain([encoder.finish()]));
        let actual = read(&device, &queue, &output);
        assert!(
            actual.iter().all(|v| (*v - 1.).abs() < 0.0005),
            "premultiplied white gained a dark fringe: {actual:?}"
        );
    }
}

/// Reconfiguring a window surface while another thread submits must still run
/// every work-done callback registered for that other thread's submissions.
/// This guards against an upstream regression: wgpu 30 failed a configuration
/// that a submission raced and dropped the callbacks it had collected, about
/// 245 per run here. wgpu 31 fixed it, so the app no longer holds submissions
/// while it configures a surface.
///
/// A surface without a window needs a Core Animation layer, so the test
/// exists only on macOS.
#[test]
#[ignore = "gpu macos"]
#[cfg(macos)]
fn a_surface_reconfigure_racing_a_submission_keeps_its_work_done_callbacks() {
    use foveonic::platform::sync::{mpsc, Mutex};
    use std::sync::Arc;
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("race"),
        size: 1 << 20,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let markers = Arc::new(Mutex::new(Vec::new()));
    let submit = {
        let (device, markers) = (device.clone(), markers.clone());
        move || {
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.clear_buffer(&buffer, 0, None);
            let (sender, receiver) = mpsc::channel::<()>();
            queue.submit([encoder.finish()]);
            queue.on_submitted_work_done(move || {
                let _ = sender.send(());
            });
            markers.lock().unwrap().push(receiver);
        }
    };
    let configure_errors = race_surface_reconfigures(&instance, &adapter, &device, submit);
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let dropped = markers
        .lock()
        .unwrap()
        .iter()
        .filter(|marker| matches!(marker.try_recv(), Err(mpsc::TryRecvError::Disconnected)))
        .count();
    assert_eq!(
        dropped, 0,
        "work-done callbacks were dropped without running"
    );
    assert_eq!(configure_errors, 0, "a submission failed a configuration");
}

/// Reconfigure a Core Animation layer's surface 400 times while another
/// thread repeats `submit`, and count failed configurations.
/// Each configuration waits until `submit` has run twice since the last, so
/// every one races fresh work.
#[cfg(macos)]
fn race_surface_reconfigures(
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    mut submit: impl FnMut() + Send + 'static,
) -> u32 {
    use objc2::{msg_send, runtime::AnyClass, runtime::AnyObject};
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };
    const CONFIGURES: u32 = 400;
    let class = AnyClass::get(c"CAMetalLayer").unwrap();
    // SAFETY: CAMetalLayer's `new` returns an owned layer, kept for the test.
    let layer: *mut AnyObject = unsafe { msg_send![class, new] };
    // SAFETY: the layer outlives the surface; it is never released here.
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer.cast()))
    }
    .unwrap();
    let mut config = surface.get_default_config(adapter, 64, 64).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let submitted = Arc::new(AtomicUsize::new(0));
    let submitter = {
        let (stop, submitted) = (stop.clone(), submitted.clone());
        foveonic::platform::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                submit();
                submitted.fetch_add(1, Ordering::Release);
            }
        })
    };
    let mut configure_errors = 0;
    for step in 0..CONFIGURES {
        let before = submitted.load(Ordering::Acquire);
        while submitted.load(Ordering::Acquire) < before + 2 {
            assert!(!submitter.is_finished(), "the submitting thread stopped");
            foveonic::platform::thread::yield_now();
        }
        config.width = 64 + step % 2 * 32;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(device, &config);
        configure_errors += u32::from(pollster::block_on(scope.pop()).is_some());
    }
    stop.store(true, Ordering::Release);
    submitter.join().unwrap();
    configure_errors
}
