//! Checks navigator mapping, photograph shape, preparation cost and restoration of cached photographic sources.

use super::*;
use crate::{
    editor::Rendition,
    rendering::{
        request::{PreviewRequest, RequestId},
        worker::{tests::TestWorker, RenderResult, Update},
    },
};
use foveonic::render::{Engine, ProcessingQuality, Recipe, Scale};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) fn state() -> egui_wgpu::RenderState {
    state_for(wgpu::TextureFormat::Rgba8UnormSrgb)
}
pub(crate) fn state_for(format: wgpu::TextureFormat) -> egui_wgpu::RenderState {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Navigator test"),
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        memory_hints: Default::default(),
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        default_queue: wgpu::QueueDescriptor::default(),
    }))
    .unwrap();
    let renderer = egui_wgpu::Renderer::new(
        &device,
        format,
        egui_wgpu::RendererOptions {
            msaa_samples: 1,
            dithering: false,
            ..Default::default()
        },
    );
    let rs = egui_wgpu::RenderState {
        available_adapters: vec![adapter.clone()],
        instance,
        adapter,
        device,
        queue,
        target_format: format,
        surface_format: format,
        surface_color_space: wgpu::SurfaceColorSpace::Auto,
        renderer: Arc::new(egui::epaint::mutex::RwLock::new(renderer)),
    };
    viewport::install(&rs, &crate::display::QueueOrder::default());
    rs
}
pub(crate) fn texture(
    rs: &egui_wgpu::RenderState,
    size: [u32; 2],
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    rs.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Navigator fixture"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}
/// The thread's renderer handle can be the last one. Released after `main`
/// returns, it drops GPU objects while the driver unloads.
#[test]
#[ignore = "gpu"]
fn dropping_the_navigator_waits_for_its_thread_to_release_the_renderer() {
    let rs = state();
    let navigator = Navigator::new(rs.clone(), egui::Context::default(), Arc::new(Cache::new()));
    drop(navigator);
    assert_eq!(Arc::strong_count(&rs.renderer), 1);
}
#[test]
#[ignore = "gpu"]
fn gpu_mapping_matches_main_presentation_for_layers_rgb_ratios_signed_and_channels() {
    let rs = state();
    let source = texture(
        &rs,
        [4, 4],
        wgpu::TextureFormat::Rgba32Float,
        wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let target = texture(
        &rs,
        [4, 4],
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    for (space, value, channel, expected) in [
        (Space::SensorLayers, [4095_f32, 2047.5, 0., 1.], -1, 255u8),
        (
            Space::LinearRgb(foveonic::image::ColorSpace::AdobeRgb),
            [2047.5, 2047.5, 2047.5, 1.],
            -1,
            188,
        ),
        (
            Space::ToneMappedRgb(foveonic::image::ColorSpace::Srgb),
            [0.1, 0.5, 0.9, 1.],
            1,
            188,
        ),
        (
            Space::ToneMappedRgb(foveonic::image::ColorSpace::ProPhotoRgb),
            [0.5, 0.5, 0.5, 1.],
            -1,
            188,
        ),
        (Space::ScalarField, [0.5, 0.5, 0.5, 1.], -1, 128),
        (Space::LuminanceRatio, [1., 1., 1., 1.], -1, 128),
        (Space::SignedDetail, [0., 0., 0., 1.], -1, 128),
    ] {
        rs.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&[value; 16]),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(64),
                rows_per_image: Some(4),
            },
            source.size(),
        );
        viewport::prepare_preview(
            &rs,
            &foveonic::priority::Gate::default(),
            &source,
            space,
            &target,
            viewport::Mapping::normal(channel),
            None,
            None,
        );
        let buffer = rs.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Synthetic navigator pixels"),
            size: 1024,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = rs.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(4),
                },
            },
            target.size(),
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
        let bytes = buffer.slice(..).get_mapped_range().expect("mapped");
        for c in 0..3 {
            let linear = half::f16::from_le_bytes([bytes[c * 2], bytes[c * 2 + 1]]).to_f32();
            let encoded = (foveonic::preview::encode_sample(
                foveonic::color_space::TiffColorSpace::Srgb,
                linear,
            ) / 257) as u8;
            assert!(
                (i32::from(encoded) - i32::from(expected)).abs() <= 1,
                "{space:?} {channel} {c}: {}",
                bytes[c]
            );
        }
        assert_eq!(half::f16::from_le_bytes([bytes[6], bytes[7]]).to_f32(), 1.);
        drop(bytes);
        buffer.unmap();
    }
    let target = texture(
        &rs,
        [512, 341],
        wgpu::TextureFormat::Rgba16Float,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    viewport::prepare_preview(
        &rs,
        &foveonic::priority::Gate::default(),
        &source,
        Space::ScalarField,
        &target,
        viewport::Mapping::normal(-1),
        None,
        None,
    );
    rs.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    let start = Instant::now();
    for _ in 0..25 {
        viewport::prepare_preview(
            &rs,
            &foveonic::priority::Gate::default(),
            &source,
            Space::ScalarField,
            &target,
            viewport::Mapping::normal(-1),
            None,
            None,
        );
        rs.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
    }
    eprintln!(
        "NAVIGATOR-PREP completed_average_ms={:.3}",
        start.elapsed().as_secs_f64() * 1000. / 25.
    );
}

fn pinned(name: &str) -> PathBuf {
    let directory = foveonic::test_originals();
    let path = directory.join(name);
    let inputs: serde_json::Value =
        serde_json::from_str(include_str!("../../../scripts/profiling/test_inputs.json")).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        inputs["sample_hashes"][name].as_str().unwrap(),
        "pinned navigator original: {}",
        path.display()
    );
    path
}

fn render(
    worker: &TestWorker,
    path: &Path,
    revision: u64,
    rendition: Rendition,
    output: &str,
) -> RenderResult {
    let settings = foveonic::render::RenderRequest {
        recipe: Recipe {
            exposure: if rendition == Rendition::Current {
                if revision == 1 {
                    0.2
                } else {
                    0.7
                }
            } else {
                0.
            },
            ..Default::default()
        },
        parameters: foveonic::render::RenderParameters {
            output_size: Some([32, 48]),
            ..Default::default()
        },
    };
    deliver(
        worker,
        PreviewRequest {
            detail: false,
            framing_preview: false,
            calibration: None,
            rendition,
            id: RequestId(revision),
            path: path.to_owned(),
            settings,
            preview_scale: Scale::new(8).unwrap(),
            output: output.into(),
            comparison: false,
        },
    )
}

/// Render one request and wait until its source work settles.
fn deliver(worker: &TestWorker, request: PreviewRequest) -> RenderResult {
    let id = request.id;
    worker.submit(request);
    let frame = loop {
        if let Update::Image(reply) = worker
            .replies
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
        {
            assert_eq!(reply.request.id, id);
            break reply.result.unwrap_rendered();
        }
    };
    worker.whole_delivered(id);
    let deadline = Instant::now() + Duration::from_secs(5);
    while worker.busy() {
        assert!(Instant::now() < deadline, "source render did not settle");
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
    frame
}

fn settle(navigator: &mut Navigator, frame: &RenderResult, context: &egui::Context) -> bool {
    settle_with(navigator, frame, viewport::Mapping::normal(-1), context)
}

fn settle_with(
    navigator: &mut Navigator,
    frame: &RenderResult,
    mapping: viewport::Mapping,
    context: &egui::Context,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        navigator.update(Some(frame), mapping, false, context);
        if navigator.ready(frame, mapping) {
            assert!(navigator.image(frame, mapping).id.is_some());
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
}

/// A render worker on the navigator's device with disk reuse disabled.
fn test_worker(rs: &egui_wgpu::RenderState, context: &egui::Context) -> TestWorker {
    let engine = Engine::from_device(
        rs.device.clone(),
        rs.queue.clone(),
        rs.adapter.get_info().name,
    )
    .unwrap();
    let worker = TestWorker::new(engine, context.clone());
    worker.cache.configure(foveonic::disk_cache::Settings {
        enabled: false,
        ..Default::default()
    });
    worker
}

/// A retained photograph remains a valid navigator source after newer alternate views.
#[test]
#[ignore = "gpu originals"]
fn cached_current_sources_restore_after_newer_views_and_photo_switches() {
    let rs = state();
    let context = egui::Context::default();
    let worker = test_worker(&rs, &context);
    let first = pinned("blue-parking-sign.x3f");
    let second = pinned("merrill-hazy-coast.x3f");
    let older_current = render(&worker, &first, 1, Rendition::Current, "final");
    let current = render(&worker, &first, 6, Rendition::Current, "final");
    let camera = render(&worker, &first, 10, Rendition::Camera, "final");
    let inspection = render(&worker, &first, 11, Rendition::Current, "sensor.layers");
    let other = render(&worker, &second, 12, Rendition::Current, "final");
    let mapping = viewport::Mapping::normal(-1);
    let mut failures = Vec::new();
    let mut navigator = Navigator::new(rs.clone(), context.clone(), worker.cache.clone());
    for (label, frame) in [
        ("Current", &current),
        ("Camera", &camera),
        ("cached Current after Camera", &current),
        ("inspection", &inspection),
        ("cached Current after inspection", &current),
        ("another photograph", &other),
        ("cached Current after another photograph", &current),
    ] {
        if !settle(&mut navigator, frame, &context) {
            failures.push(format!(
                "{label}: {}",
                navigator.smoke_state(Some(frame), mapping)
            ));
        }
    }
    drop(navigator);

    // A completed obsolete reply must not replace the currently requested image.
    let mut navigator = Navigator::new(rs.clone(), context.clone(), worker.cache.clone());
    assert!(settle(&mut navigator, &current, &context));
    let (late, controlled) = mpsc::channel();
    let original_replies = std::mem::replace(&mut navigator.replies, controlled);
    let current_id = navigator.image(&current, mapping).id;
    for frame in [&older_current, &camera, &inspection, &other] {
        let key = Key::new(frame, mapping);
        let tile = texture(
            &rs,
            tile_extent(key.extent),
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        viewport::prepare_preview(
            &rs,
            &foveonic::priority::Gate::default(),
            frame.texture.texture(),
            key.space,
            &tile,
            mapping,
            None,
            None,
        );
        late.send(Tile {
            key,
            texture: tile,
            memory: None,
        })
        .unwrap();
        navigator.update(Some(&current), mapping, false, &context);
        assert!(
            navigator.ready(&current, mapping),
            "obsolete reply replaced cached Current"
        );
        assert_eq!(
            navigator.image(&current, mapping).id,
            current_id,
            "obsolete reply replaced the retained Current texture"
        );
    }
    drop(original_replies);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    drop(rs);
}

/// Merrill Medium stores half the rows, so its texture is half as tall as the
/// photograph it shows. The navigator must keep the photograph's shape, both
/// for the finished image and while framing.
#[test]
#[ignore = "gpu originals"]
fn navigator_keeps_the_photograph_shape_of_merrill_medium() {
    let rs = state();
    let context = egui::Context::default();
    let worker = test_worker(&rs, &context);
    let medium = pinned("dp3-merrill-medium.x3f");
    let mut failures = Vec::new();
    // While framing, a quarter turn makes the stored rows run across the tile.
    let turned = Recipe {
        rotation: foveonic::rotation::Rotation {
            turns: 1,
            degrees: 0.,
        },
        ..Default::default()
    };
    for (revision, framing_preview, settings) in [(1, false, Recipe::default()), (2, true, turned)]
    {
        let frame = deliver(
            &worker,
            PreviewRequest {
                detail: false,
                framing_preview,
                calibration: None,
                rendition: Rendition::Current,
                id: RequestId(revision),
                path: medium.clone(),
                settings: foveonic::render::RenderRequest {
                    recipe: settings.clone(),
                    parameters: foveonic::render::RenderParameters {
                        processing_quality: ProcessingQuality::Speed,
                        ..Default::default()
                    },
                },
                preview_scale: Scale::new(8).unwrap(),
                output: "final".into(),
                comparison: false,
            },
        );
        let [width, height] = frame.display_extent(false);
        let aspect = |[w, h]: [u32; 2]| w as f32 / h as f32;
        let photograph = aspect([width, height]);
        let stored = aspect(
            settings
                .rotation
                .oriented_extent(frame.texture.description().extent),
        );
        assert!(
            (stored / photograph - 1.).abs() > 0.25,
            "the fixture no longer stores fewer rows than the photograph has"
        );
        let mut navigator = Navigator::new(rs.clone(), context.clone(), worker.cache.clone());
        assert!(settle(&mut navigator, &frame, &context));
        let tile = navigator.displayed.as_ref().unwrap().0.texture.size();
        if (aspect([tile.width, tile.height]) / photograph - 1.).abs() > 0.01 {
            failures.push(format!(
                "framing {framing_preview}: photograph {width}x{height}, tile {}x{}",
                tile.width, tile.height
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    drop(rs);
}

/// The first Speed image is followed by finer renders of the same photograph.
/// The navigator keeps showing its tile until the finer one is ready, even
/// while processing holds navigator work back.
#[test]
#[ignore = "gpu originals"]
fn navigator_keeps_its_tile_while_finer_renders_of_the_first_load_arrive() {
    let rs = state();
    let context = egui::Context::default();
    let worker = test_worker(&rs, &context);
    let path = pinned("merrill-hazy-coast.x3f");
    let request = |revision, scale, processing_quality| PreviewRequest {
        detail: false,
        framing_preview: false,
        calibration: None,
        rendition: Rendition::Current,
        id: RequestId(revision),
        path: path.clone(),
        settings: foveonic::render::RenderRequest {
            parameters: foveonic::render::RenderParameters {
                processing_quality,
                ..Default::default()
            },
            ..Default::default()
        },
        preview_scale: Scale::new(scale).unwrap(),
        output: "final".into(),
        comparison: false,
    };
    let mapping = viewport::Mapping::normal(-1);
    let first = deliver(&worker, request(1, 8, ProcessingQuality::Speed));
    let mut navigator = Navigator::new(rs.clone(), context.clone(), worker.cache.clone());
    assert!(settle(&mut navigator, &first, &context));
    let mut blank = Vec::new();
    for (revision, scale, quality) in [
        (2, 4, ProcessingQuality::Speed),
        (3, 1, ProcessingQuality::Quality),
    ] {
        let finer = deliver(&worker, request(revision, scale, quality));
        navigator.update(Some(&finer), mapping, true, &context);
        if navigator.image(&finer, mapping).id.is_none() {
            blank.push(format!(
                "revision {revision}: {}",
                navigator.smoke_state(Some(&finer), mapping)
            ));
        }
    }
    assert!(blank.is_empty(), "{}", blank.join("\n"));
    drop(navigator);
    drop(rs);
}

/// Until a photograph's new tile is ready, the navigator keeps its last tile of
/// that photograph, in that tile's shape. A newly opened photograph has none,
/// so the viewport shows its preview, and another photograph's tile never shows.
#[test]
#[ignore = "gpu originals"]
fn navigator_keeps_the_last_tile_of_the_photograph_until_its_replacement_is_ready() {
    let rs = state();
    let context = egui::Context::default();
    let worker = test_worker(&rs, &context);
    let path = pinned("blue-parking-sign.x3f");
    let other_path = pinned("merrill-hazy-coast.x3f");
    let request = |path: &Path, revision, output: &str, settings: Recipe| PreviewRequest {
        detail: false,
        framing_preview: false,
        calibration: None,
        rendition: Rendition::Current,
        id: RequestId(revision),
        path: path.to_owned(),
        settings: foveonic::render::RenderRequest {
            recipe: settings,
            parameters: foveonic::render::RenderParameters {
                processing_quality: ProcessingQuality::Speed,
                ..Default::default()
            },
        },
        preview_scale: Scale::new(8).unwrap(),
        output: output.into(),
        comparison: false,
    };
    let mapping = viewport::Mapping::normal(-1);
    let mut navigator = Navigator::new(rs.clone(), context.clone(), worker.cache.clone());
    let first = deliver(&worker, request(&path, 1, "final", Recipe::default()));
    navigator.update(Some(&first), mapping, true, &context);
    assert!(
        navigator.image(&first, mapping).id.is_none(),
        "a newly opened photograph has no tile yet"
    );
    assert!(settle(&mut navigator, &first, &context));
    let mut previous = navigator.image(&first, mapping);
    let cropped = Recipe {
        crop: foveonic::crop::Crop {
            bounds: [0., 0., 0.5, 1.],
            ..Default::default()
        },
        ..Default::default()
    };
    // A channel view only changes how the same image is drawn.
    let channel = viewport::Mapping::normal(0);
    let mut frame = first;
    for (step, render, mapping) in [
        (
            "inspection",
            Some((2, "sensor.layers", Recipe::default())),
            mapping,
        ),
        ("channel", None, channel),
        ("crop", Some((3, "final", cropped)), mapping),
    ] {
        if let Some((revision, output, settings)) = render {
            frame = deliver(&worker, request(&path, revision, output, settings));
        }
        navigator.update(Some(&frame), mapping, true, &context);
        let held = navigator.image(&frame, mapping);
        assert_eq!(held.id, previous.id, "{step}: the last tile stays");
        assert_eq!(held.extent, previous.extent, "{step}: in its own shape");
        assert!(settle_with(&mut navigator, &frame, mapping, &context));
        let replaced = navigator.image(&frame, mapping);
        assert_ne!(replaced.id, previous.id, "{step}: the new tile replaces it");
        assert_eq!(replaced.extent, frame.display_extent(false));
        previous = replaced;
    }
    assert!(
        previous.extent[0] < previous.extent[1],
        "the crop narrowed the tile"
    );
    let other = deliver(&worker, request(&other_path, 4, "final", Recipe::default()));
    navigator.update(Some(&other), mapping, true, &context);
    assert!(
        navigator.image(&other, mapping).id.is_none(),
        "another photograph never shows this one's tile"
    );
    drop(navigator);
    drop(rs);
}
