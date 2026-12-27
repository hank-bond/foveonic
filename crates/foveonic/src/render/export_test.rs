//! Checks destination color encoding, shadow preservation, automatic/manual sharpening equivalence and that only whole renders reach exports.

use super::*;
use crate::image::ColorSpace;

struct Directory(std::path::PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "foveonic-export-{}-{}",
            std::process::id(),
            web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "gpu"]
fn saved_rotation_agrees_between_preview_export_and_picker_coordinates() {
    let engine = Engine::test_executor();
    let directory = Directory::new();
    let pixels: Vec<f32> = (0..24)
        .flat_map(|y| {
            (0..32).flat_map(move |x| [0.2 + x as f32 * 0.01, 0.25 + y as f32 * 0.01, 0.3])
        })
        .collect();
    let mut image = RenderedImage {
        buffer: engine
            .gpu
            .test_context()
            .upload("Rotation ramp", &pixels)
            .unwrap(),
        description: Description {
            linear_white: 4095,
            view_baked: false,
            extent: [32, 24],
            layout: Layout::Rgb32Float,
            space: Space::ToneMappedRgb(ColorSpace::Srgb),
        },
        view: crate::image::View {
            sampling: None,
            crop: [0, 0, 32, 24],
            rotation: 0,
            extent: [32, 24],
        },
        metadata: Arc::new(crate::source::Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [32, 24],
            Default::default(),
        )),
        settings: RenderRequest::new("Sunlight", "Standard"),
        dehaze_basis: None,
        owner: engine.owner.clone(),
        regional: None,
    };
    for turns in 0..4 {
        for degrees in [0., 13., -17.] {
            image.settings.recipe.rotation = crate::rotation::Rotation { turns, degrees };
            image.settings.recipe.crop.bounds = [0.1, 0.1, 0.9, 0.9];
            let params = image.params();
            let extent = [params.output[0], params.output[1]];
            let texture = engine
                .view_texture(&image, None, &mut Profile::default())
                .unwrap();
            let pitch = (extent[0] * 16).div_ceil(256) * 256;
            let preview = engine
                .gpu
                .readback_texture(texture.texture(), extent, pitch)
                .unwrap();
            let preview: &[f32] = bytemuck::cast_slice(&preview);
            let path = directory.0.join(format!("rotation-{turns}-{degrees}.tiff"));
            assert_eq!(
                engine
                    .write_tiff(&image, &path, &mut Profile::default())
                    .unwrap(),
                extent
            );
            let mut decoder =
                tiff::decoder::Decoder::new(std::fs::File::open(path).unwrap()).unwrap();
            let tiff::decoder::DecodingResult::U16(encoded) = decoder.read_image().unwrap() else {
                panic!("RGB16");
            };
            for y in [extent[1] / 4, extent[1] / 2, extent[1] * 3 / 4] {
                for x in [extent[0] / 4, extent[0] / 2, extent[0] * 3 / 4] {
                    let uv = [
                        (x as f32 + 0.5) / extent[0] as f32,
                        (y as f32 + 0.5) / extent[1] as f32,
                    ];
                    let physical = image.pixel_at_uv(uv).unwrap();
                    let expected = if degrees == 0. {
                        pixels[(physical[1] * 32 + physical[0]) as usize * 3..][..3].to_vec()
                    } else {
                        let q: [f32; 2] = std::array::from_fn(|i| {
                            params.mapping[i][0] * uv[0]
                                + params.mapping[i][1] * uv[1]
                                + params.mapping[i][2]
                        });
                        assert!(
                            (q[0] - physical[0] as f32).abs() <= 0.501
                                && (q[1] - physical[1] as f32).abs() <= 0.501
                        );
                        vec![0.2 + q[0] * 0.01, 0.25 + q[1] * 0.01, 0.3]
                    };
                    for c in 0..3 {
                        let actual = preview[(y * pitch / 4 + x * 4) as usize + c];
                        assert!(
                            (actual - expected[c]).abs() < 1e-5,
                            "preview {turns} {degrees} {x},{y} c{c}: {actual} vs {}",
                            expected[c]
                        );
                        let v = f32::from(encoded[((y * extent[0] + x) * 3) as usize + c]) / 65535.;
                        let linear = if v <= 0.04045 {
                            v / 12.92
                        } else {
                            ((v + 0.055) / 1.055).powf(2.4)
                        };
                        assert!(
                            (linear - expected[c]).abs() < 0.003,
                            "export {turns} {degrees} {x},{y} c{c}: {linear} vs {}",
                            expected[c]
                        );
                    }
                }
            }
            // Navigator-sized preparation must use the whole rotated view too.
            let small = engine
                .view_texture(&image, Some([8, 8]), &mut Profile::default())
                .unwrap();
            assert_eq!(small.description().extent, [8, 8]);
        }
    }
    assert_eq!(
        engine.readback_image(&image).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&pixels)
    );
}

#[test]
#[ignore = "gpu"]
fn saved_crop_exports_the_same_oriented_pixels_without_changing_the_working_image() {
    let engine = Engine::test_executor();
    let directory = Directory::new();
    let pixels: Vec<f32> = (0..8 * 6 * 3).map(|i| (i + 1) as f32 / 160.).collect();
    let mut image = RenderedImage {
        buffer: engine
            .gpu
            .test_context()
            .upload("Crop fixture", &pixels)
            .unwrap(),
        description: Description {
            linear_white: 4095,
            view_baked: false,
            extent: [8, 6],
            layout: Layout::Rgb32Float,
            space: Space::ToneMappedRgb(ColorSpace::Srgb),
        },
        view: crate::image::View {
            sampling: None,
            crop: [1, 1, 7, 5],
            rotation: 0,
            extent: [6, 4],
        },
        metadata: Arc::new(crate::source::Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [8, 6],
            Default::default(),
        )),
        settings: RenderRequest::new("Sunlight", "Standard"),
        dehaze_basis: None,
        owner: engine.owner.clone(),
        regional: None,
    };
    let read = |image: &RenderedImage, name: &str| {
        let path = directory.0.join(name);
        engine
            .write_tiff(image, &path, &mut Default::default())
            .unwrap();
        let mut decoder = tiff::decoder::Decoder::new(std::fs::File::open(path).unwrap()).unwrap();
        let extent = decoder.dimensions().unwrap();
        let tiff::decoder::DecodingResult::U16(pixels) = decoder.read_image().unwrap() else {
            panic!("RGB16")
        };
        (extent, pixels)
    };
    for rotation in [0, 90, 180, 270] {
        image.view.rotation = rotation;
        image.view.extent = if rotation % 180 == 0 { [6, 4] } else { [4, 6] };
        image.settings.recipe.crop = Default::default();
        let ((width, _), full) = read(&image, &format!("full-{rotation}.tiff"));
        image.settings.recipe.crop.bounds = [0.25, 0.25, 0.75, 0.75];
        let [l, t, r, b] = image.settings.recipe.crop.pixels(image.view.extent);
        let (extent, cropped) = read(&image, &format!("cropped-{rotation}.tiff"));
        assert_eq!(extent, (r - l, b - t));
        let expected: Vec<u16> = (t..b)
            .flat_map(|y| {
                full[((y * width + l) * 3) as usize..((y * width + r) * 3) as usize]
                    .iter()
                    .copied()
            })
            .collect();
        assert_eq!(cropped, expected, "rotation {rotation}");
        assert_eq!(
            engine
                .view_texture(&image, None, &mut Default::default())
                .unwrap()
                .description()
                .extent,
            [r - l, b - t]
        );
        image.settings.parameters.output_size = Some([12, 8]);
        assert_eq!(read(&image, &format!("resized-{rotation}.tiff")).0, (12, 8));
        assert_eq!(
            image.without_crop().settings.recipe.crop,
            Default::default()
        );
        image.settings.parameters.output_size = None;
        assert_eq!(
            engine.readback_image(&image).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&pixels)
        );
    }
}

#[test]
#[ignore = "gpu"]
fn tiff_destinations_convert_pixels_match_profiles_and_preserve_working_image() {
    let engine = Engine::test_executor();
    let directory = Directory::new();
    let pixels = [
        [0_f32; 3],
        [1.; 3],
        [0.25; 3],
        [0.0001; 3],
        [0.001953125; 3],
        [0.004; 3],
        [1., 0., 0.],
        [0., 0., 1.],
        [-0.1, 0.2, 1.3],
        [0.1, 0.3, 0.7],
    ]
    .concat();
    let metadata = Arc::new(crate::source::Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [10, 1],
        Default::default(),
    ));
    let encode = |value: f64, destination| {
        let value = value.clamp(0., 1.);
        let encoded = match destination {
            TiffColorSpace::Srgb if value <= 0.0031308 => value * 12.92,
            TiffColorSpace::Srgb => 1.055 * value.powf(1. / 2.4) - 0.055,
            TiffColorSpace::AdobeRgb => value.powf(1. / 2.2),
            TiffColorSpace::ProPhotoRgb if value < 1. / 512. => value * 16.,
            TiffColorSpace::ProPhotoRgb => value.powf(1. / 1.8),
        };
        (encoded * 65535. + 0.5).floor() as u16
    };
    for source in [
        ColorSpace::Srgb,
        ColorSpace::AdobeRgb,
        ColorSpace::ProPhotoRgb,
    ] {
        let mut image = RenderedImage {
            buffer: engine
                .gpu
                .test_context()
                .upload("Destination fixture", &pixels)
                .unwrap(),
            description: Description {
                linear_white: 4095,
                view_baked: false,
                extent: [10, 1],
                layout: Layout::Rgb32Float,
                space: Space::ToneMappedRgb(source),
            },
            view: crate::image::View {
                sampling: None,
                crop: [0, 0, 10, 1],
                rotation: 0,
                extent: [10, 1],
            },
            metadata: metadata.clone(),
            settings: RenderRequest::new("Sunlight", "Standard"),
            dehaze_basis: None,
            owner: engine.owner.clone(),
            regional: None,
        };
        let texture = engine
            .view_texture(&image, None, &mut Profile::default())
            .unwrap();
        let preview_before = engine
            .gpu
            .readback_texture(texture.texture(), [10, 1], 256)
            .unwrap();
        let mut identity_bytes = None;
        let mut distinct = Vec::new();
        for (index, destination) in [
            None,
            Some(TiffColorSpace::Srgb),
            Some(TiffColorSpace::AdobeRgb),
            Some(TiffColorSpace::ProPhotoRgb),
        ]
        .into_iter()
        .enumerate()
        {
            image.settings.parameters.tiff_color_space = destination;
            let resolved = destination.unwrap_or(TiffColorSpace::Srgb);
            let path = directory.0.join(format!("{source:?}-{index}.tiff"));
            engine
                .write_tiff(&image, &path, &mut Profile::default())
                .unwrap();
            let bytes = std::fs::read(&path).unwrap();
            if destination.is_none() {
                identity_bytes = Some(bytes.clone());
            }
            if destination == Some(TiffColorSpace::Srgb) {
                assert_eq!(Some(&bytes), identity_bytes.as_ref());
            }
            let mut decoder = tiff::decoder::Decoder::new(std::io::Cursor::new(bytes)).unwrap();
            assert_eq!(
                decoder
                    .get_tag_u8_vec(tiff::tags::Tag::Unknown(34675))
                    .unwrap(),
                resolved.profile()
            );
            let tiff::decoder::DecodingResult::U16(actual) = decoder.read_image().unwrap() else {
                panic!("expected RGB16");
            };
            let transform = resolved.transform(source);
            for (p, rgb) in pixels.as_chunks::<3>().0.iter().enumerate() {
                for c in 0..3 {
                    let converted: f64 = (0..3)
                        .map(|k| f64::from(transform[c][k]) * f64::from(rgb[k]))
                        .sum();
                    let expected = encode(converted, resolved);
                    assert!(
                        actual[p * 3 + c].abs_diff(expected) <= 2,
                        "{source:?} to {resolved:?} pixel {p} component {c}: {} vs {expected}",
                        actual[p * 3 + c]
                    );
                }
            }
            distinct.push(actual);
            assert_eq!(
                engine.readback_image(&image).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&pixels)
            );
            assert_eq!(image.description.space, Space::ToneMappedRgb(source));
        }
        assert_ne!(distinct[1], distinct[2]);
        assert_ne!(distinct[2], distinct[3]);
        let texture = engine
            .view_texture(&image, None, &mut Profile::default())
            .unwrap();
        assert_eq!(
            engine
                .gpu
                .readback_texture(texture.texture(), [10, 1], 256)
                .unwrap(),
            preview_before
        );
        image.settings.recipe.rendering = Rendering::Monochrome;
        image.view.crop = [0, 0, 6, 1];
        image.view.extent = [6, 1];
        for destination in TiffColorSpace::ALL {
            image.settings.parameters.tiff_color_space = Some(destination);
            let path = directory
                .0
                .join(format!("mono-{source:?}-{destination:?}.tiff"));
            engine
                .write_tiff(&image, &path, &mut Profile::default())
                .unwrap();
            let mut decoder =
                tiff::decoder::Decoder::new(std::fs::File::open(path).unwrap()).unwrap();
            let tiff::decoder::DecodingResult::U16(actual) = decoder.read_image().unwrap() else {
                panic!("expected RGB16");
            };
            for (p, rgb) in actual.as_chunks::<3>().0.iter().enumerate() {
                assert_eq!(rgb[0], rgb[1]);
                assert_eq!(rgb[1], rgb[2]);
                assert!(rgb[0].abs_diff(encode(f64::from(pixels[p * 3]), destination)) <= 2);
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn zero_auto_strength_keeps_signed_rgb_and_headroom_unchanged() {
    let engine = Engine::test_executor();
    let pixels = [-10_f32, 0.5, 40000.].repeat(25);
    let image = RenderedImage {
        buffer: engine
            .gpu
            .test_context()
            .upload("Zero sharpening fixture", &pixels)
            .unwrap(),
        description: Description {
            linear_white: 4095,
            view_baked: false,
            extent: [5, 5],
            layout: Layout::Rgb32Float,
            space: Space::LinearRgb(ColorSpace::Srgb),
        },
        view: crate::image::View {
            sampling: None,
            crop: [0, 0, 5, 5],
            rotation: 0,
            extent: [5, 5],
        },
        metadata: Arc::new(crate::source::Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [5, 5],
            Default::default(),
        )),
        settings: RenderRequest::new("Sunlight", "Standard"),
        dehaze_basis: None,
        owner: engine.owner.clone(),
        regional: None,
    };
    let mut graph = Graph::default();
    let input = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: image.description.space.into(),
            }
            .into(),
            &[],
        )
        .unwrap();
    let signal = graph
        .add(
            Operation::SharpSignal(crate::nodes::finish::sharpen::SharpSignal {
                space: ColorSpace::Srgb,
                scale: 1.,
            }),
            &[input],
        )
        .unwrap();
    let color = graph
        .add(
            Operation::Sharpen(crate::nodes::finish::sharpen::Color {
                amount: 0.,
                space: ColorSpace::Srgb,
            }),
            &[input, signal],
        )
        .unwrap();
    let mono = graph
        .add(
            Operation::MonoSharpen(crate::nodes::finish::sharpen::Monochrome {
                amount: 0.,
                space: ColorSpace::Srgb,
            }),
            &[input, signal],
        )
        .unwrap();
    let outputs = engine
        .run_graph(
            Input::Rendered(&image),
            &graph,
            &[color, mono],
            &mut Profile::default(),
            &mut crate::interactive::Execution::default(),
        )
        .unwrap();
    for output in outputs {
        assert_eq!(
            engine.gpu.readback(&output.buffer).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&pixels)
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn auto_sharpen_matches_manual_for_color_mono_cached_and_dng_recipes() {
    let directory = crate::test_originals();
    let engine = Engine::test_executor();
    let mut session =
        NativePhoto::new(Source::open(directory.join("blue-parking-sign.x3f")).unwrap());
    let render = |session: &mut NativePhoto, settings: &RenderRequest| {
        let artifact = engine
            .render_native_photo(
                session,
                settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap()
            .pop()
            .unwrap();
        let image = Box::new(artifact.content.into_image().expect("image"));
        *image
    };
    for route in 0..3 {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.output_size = Some([64, 96]);
        settings.recipe.sharpen_amount = None;
        if route == 1 {
            settings.recipe.reconstruction = Some(Default::default());
        }
        if route == 2 {
            settings.recipe.rendering = Rendering::Monochrome;
        }
        for choice in [0, 2, 4] {
            if let Some(controls) = &mut settings.recipe.reconstruction {
                controls.luminance = choice;
            }
            settings.recipe.monochrome.noise = choice;
            let amount = settings
                .recipe
                .effective_sharpen_amount(&session.source.metadata)
                .unwrap();
            assert!(amount.is_finite() && amount >= 0.);
            let automatic = render(&mut session, &settings);
            let before = engine.readback_image(&automatic).unwrap();
            let mut manual = settings.clone();
            manual.recipe.sharpen_amount = Some(amount);
            let matched = render(&mut session, &manual);
            assert!(
                engine.readback_image(&matched).unwrap() == before,
                "Auto/manual differ route {route} preset {choice}"
            );
            drop(matched);
            settings.parameters.tiff_color_space = Some(TiffColorSpace::ProPhotoRgb);
            let export_choice = render(&mut session, &settings);
            assert!(
                engine.readback_image(&export_choice).unwrap() == before,
                "TIFF setting changed working pixels"
            );
            assert_eq!(
                export_choice.settings().parameters.tiff_color_space,
                settings.parameters.tiff_color_space
            );
            drop(export_choice);
            let fresh = engine
                .render(&session.source, &settings, &mut Profile::default())
                .unwrap();
            assert!(
                engine.readback_image(&fresh).unwrap() == before,
                "cached/fresh Auto differ"
            );
            drop(fresh);
            manual.recipe.sharpen_amount = Some(0.);
            let _off = render(&mut session, &manual);
            assert!(
                engine.readback_image(&automatic).unwrap() == before,
                "retained Auto was overwritten"
            );
        }
        let base = engine
            .render_dng_base(&session.source, &settings, &mut Profile::default())
            .unwrap();
        let before = engine.readback_image(&base).unwrap();
        let mut manual = settings.clone();
        manual.recipe.sharpen_amount = Some(
            settings
                .recipe
                .effective_sharpen_amount(&session.source.metadata)
                .unwrap(),
        );
        manual.parameters.tiff_color_space = Some(TiffColorSpace::Srgb);
        let matched = engine
            .render_dng_base(&session.source, &manual, &mut Profile::default())
            .unwrap();
        assert!(
            engine.readback_image(&matched).unwrap() == before,
            "DNG Auto/manual or export isolation failed route {route}"
        );
    }
}

#[test]
#[ignore = "gpu"]
fn jxl_native_prophoto_encodes_shadows_with_its_declared_gamma() {
    use crate::output::{EncodingOptions, Format};
    let engine = Engine::test_executor();
    let directory = Directory::new();
    let metadata = Arc::new(crate::source::Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [64, 64],
        Default::default(),
    ));
    for (i, linear) in [1. / 4096., 1. / 1024., 1. / 512., 1. / 256., 0.18_f32]
        .into_iter()
        .enumerate()
    {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.tiff_color_space = Some(TiffColorSpace::ProPhotoRgb);
        let image = RenderedImage {
            buffer: engine
                .gpu
                .test_context()
                .upload("ProPhoto shadow", &vec![linear; 64 * 64 * 3])
                .unwrap(),
            description: Description {
                linear_white: 4095,
                view_baked: false,
                extent: [64, 64],
                layout: Layout::Rgb32Float,
                space: Space::ToneMappedRgb(ColorSpace::ProPhotoRgb),
            },
            view: crate::image::View {
                sampling: None,
                crop: [0, 0, 64, 64],
                rotation: 0,
                extent: [64, 64],
            },
            metadata: metadata.clone(),
            settings,
            dehaze_basis: None,
            owner: engine.owner.clone(),
            regional: None,
        };
        for (name, lossless, quality) in [
            ("lossy", false, 99),
            ("lossless", true, 90),
            ("maximum", false, 100),
        ] {
            let path = directory.0.join(format!("{i}-{name}.jxl"));
            engine
                .write_image(
                    &image,
                    &path,
                    Format::Jxl,
                    EncodingOptions {
                        jxl_lossless: lossless,
                        jxl_quality: quality,
                        jxl_effort: 1,
                        ..Default::default()
                    },
                    &mut Default::default(),
                )
                .unwrap();
            let decoded = crate::output::decode_jxl(&std::fs::read(path).unwrap());
            let native = !lossless && quality < 100;
            assert_eq!(decoded.color.is_some(), native);
            let encoded = if !native && linear < 1. / 512. {
                f64::from(linear) * 16.
            } else {
                f64::from(linear).powf(1. / 1.8)
            };
            let expected = (encoded * 65535.).round() as u16;
            let tolerance = if native { 40 } else { 2 };
            for value in decoded.pixels {
                assert!(
                    value.abs_diff(expected) <= tolerance,
                    "linear {linear} {name}: got {value}, expected {expected}"
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn regional_rotation_samples_match_the_whole_composed_view() {
    let engine = Engine::test_executor();
    let pixels: Vec<f32> = (0..24)
        .flat_map(|y| {
            (0..32).flat_map(move |x| [(x % 2) as f32, (y % 2) as f32, ((x + y) % 2) as f32])
        })
        .collect();
    let metadata = Arc::new(crate::source::Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [32, 24],
        Default::default(),
    ));
    for camera_rotation in [0, 90, 180, 270] {
        let camera = if camera_rotation % 180 == 0 {
            [32, 24]
        } else {
            [24, 32]
        };
        let mut whole = RenderedImage {
            buffer: engine
                .gpu
                .test_context()
                .upload("Rotation whole", &pixels)
                .unwrap(),
            description: Description::new([32, 24], Space::ToneMappedRgb(ColorSpace::Srgb)),
            view: crate::image::View {
                sampling: None,
                crop: [0, 0, 32, 24],
                rotation: camera_rotation,
                extent: camera,
            },
            metadata: metadata.clone(),
            settings: RenderRequest::new("Sunlight", "Standard"),
            dehaze_basis: None,
            owner: engine.owner.clone(),
            regional: None,
        };
        for turns in 0..4 {
            for degrees in [-27., 0., 19.] {
                whole.settings.recipe.rotation = crate::rotation::Rotation { turns, degrees };
                whole.settings.recipe.crop.bounds = [0.12, 0.18, 0.88, 0.93];
                let window = whole
                    .settings
                    .recipe
                    .crop
                    .pixels(whole.settings.recipe.rotation.extent(camera));
                let width = (window[2] - window[0] - 2).min(13) | 1;
                let height = (window[3] - window[1] - 2).min(9) | 1;
                let width = width.min(window[2] - window[0] - 1);
                let height = height.min(window[3] - window[1] - 1);
                let rect = [
                    window[0] + 1,
                    window[1] + 1,
                    window[0] + 1 + width,
                    window[1] + 1 + height,
                ];
                let region = whole
                    .settings
                    .recipe
                    .rotation
                    .regional(camera, whole.settings.recipe.crop, rect)
                    .unwrap();
                let [l, t, r, b] = region.camera;
                let [pl, pt, pr, pb] = match camera_rotation {
                    90 => [t, 24 - r, b, 24 - l],
                    180 => [32 - r, 24 - b, 32 - l, 24 - t],
                    270 => [32 - b, l, 32 - t, r],
                    _ => [l, t, r, b],
                };
                // The patch stores its camera rectangle and a margin of the
                // whole image, and keeps the whole view's sampling.
                let [sl, st] = [pl.saturating_sub(2), pt.saturating_sub(3)];
                let [sr, sb] = [(pr + 2).min(32), (pb + 3).min(24)];
                let storage = [sr - sl, sb - st];
                let mut data = Vec::new();
                for y in st..sb {
                    data.extend_from_slice(
                        &pixels[((y * 32 + sl) * 3) as usize..((y * 32 + sr) * 3) as usize],
                    );
                }
                let mut detail = whole.clone();
                detail.buffer = engine
                    .gpu
                    .test_context()
                    .upload("Rotation region", &data)
                    .unwrap();
                detail.description =
                    Description::new(storage, Space::ToneMappedRgb(ColorSpace::Srgb));
                detail.view = crate::image::View {
                    sampling: Some(crate::image::Sampling {
                        crop: [0, 0, 32, 24],
                        extent: camera,
                        offset: [0; 2],
                        origin: [sl, st],
                    }),
                    crop: [pl - sl, pt - st, pr - sl, pb - st],
                    rotation: camera_rotation,
                    extent: [r - l, b - t],
                };
                detail.settings.parameters.preview_region = Some(rect);
                detail.regional = Some(region);
                let read = |image: &RenderedImage| {
                    let extent = image.view().extent;
                    let texture = engine
                        .view_texture(image, None, &mut Profile::default())
                        .unwrap();
                    let pitch = (extent[0] * 16).div_ceil(256) * 256;
                    (
                        engine
                            .gpu
                            .readback_texture(texture.texture(), extent, pitch)
                            .unwrap(),
                        pitch as usize,
                    )
                };
                let (full, full_pitch) = read(&whole);
                let (tile, tile_pitch) = read(&detail);
                if degrees == 0. {
                    let expected = engine
                        .scopes(
                            &whole,
                            Some([
                                rect[0] - window[0],
                                rect[1] - window[1],
                                rect[2] - window[0],
                                rect[3] - window[1],
                            ]),
                            &mut Profile::default(),
                        )
                        .unwrap();
                    let actual = engine
                        .scopes(&detail, None, &mut Profile::default())
                        .unwrap();
                    assert_eq!(actual.samples, expected.samples);
                    for channel in 0..3 {
                        assert_eq!(actual.histogram(channel), expected.histogram(channel));
                    }
                }
                for y in 0..region.extent[1] as usize {
                    for x in 0..region.extent[0] as usize {
                        let a = (y + (rect[1] - window[1]) as usize) * full_pitch
                            + (x + (rect[0] - window[0]) as usize) * 16;
                        let b = y * tile_pitch + x * 16;
                        for channel in 0..3 {
                            let sample = |bytes: &[u8], offset| {
                                f32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap())
                            };
                            let error = (sample(&full, a + channel * 4)
                                - sample(&tile, b + channel * 4))
                            .abs();
                            assert!(error.is_finite());
                            if degrees == 0. {
                                assert_eq!(error, 0., "quarter turn changed native sampling");
                            }
                            assert!(error < 0.00002, "camera {camera_rotation}, turn {turns}, angle {degrees}, pixel {x},{y}: {error}");
                        }
                    }
                }
            }
        }
    }
}

/// A render of a rectangle is a patch, its own type, for every camera
/// family that renders rectangles: it can be shown but never reaches an
/// export, which takes a whole render. Classic renders the whole frame for a
/// rectangle, and that stays a whole image.
#[test]
#[ignore = "gpu originals"]
fn every_family_renders_a_rectangle_as_a_patch() {
    use crate::inspection::Content;
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    for (name, rectangles) in [
        ("blue-parking-sign.x3f", true),
        ("dp2-quattro.x3f", true),
        ("sd14.x3f", false),
    ] {
        let source = std::sync::Arc::new(Source::open(root.join(name)).unwrap());
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        crate::render::family_of(&source.metadata)
            .unwrap()
            .normalize(&mut settings.recipe);
        let mut session = NativePhoto::new(source.clone());
        for region in [None, Some([64, 48, 320, 240])] {
            settings.parameters.preview_region = region;
            assert_eq!(
                settings.regional_preview_available(&source.metadata),
                rectangles,
                "{name}"
            );
            let artifacts = engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
            let patch = matches!(artifacts[0].content, Content::Patch(_));
            assert_eq!(patch, rectangles && region.is_some(), "{name}, {region:?}");
            assert!(artifacts[0].content.shown().is_some(), "{name}");
        }
        // The whole-render entry point never returns a patch.
        assert_eq!(
            engine
                .render(&source, &settings, &mut Profile::default())
                .is_err(),
            rectangles,
            "{name}"
        );
    }
}
