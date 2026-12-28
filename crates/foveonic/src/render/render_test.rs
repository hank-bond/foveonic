//! Checks control preparation, retained GPU image lifetimes, scratch branches, and texture/export consumers.

use super::*;
use crate::color_space::ColorSpace;
use crate::gpu::shader;
use crate::nodes::finish::reference_saturation::Prepared as Saturation;
use crate::{graph::DataType, image::View, nodes::sensor::calibration, source::Metadata};

#[test]
#[ignore = "gpu"]
fn color_conversion_preserves_signed_calibrated_layers_and_headroom() {
    let engine = Engine::test_executor();
    let original = [
        -0.25_f32, 2., 1., 0.5, -0.5, 3., 1., 0., -1., 0., 0.25, 0.75, 2., 1., 0., -2., -1., -0.5,
    ];
    let mut input = image(&engine, &original);
    input.description.space = Space::CalibratedLayers;
    let matrix = [[1., 2., 3., 0.], [0., 1., -1., 0.], [2., 0., 1., 0.]];
    {
        let mut graph = Graph::default();
        let root = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CalibratedLayers,
                }
                .into(),
                &[],
            )
            .unwrap();
        let color = graph
            .add(
                Operation::Color(crate::nodes::color::matrix::Prepared {
                    params: calibration::ColorParams {
                        source: [99, 99, 0, 0],
                        matrix,
                    },
                    rectangle: None,
                    space: ColorSpace::Srgb,
                }),
                &[root],
            )
            .unwrap();
        let outputs = engine
            .run_graph(
                Input::Rendered(&input),
                &graph,
                &[root, color],
                &mut Profile::default(),
                &mut crate::interactive::Execution::default(),
            )
            .unwrap();
        assert_eq!(
            outputs[0].description.unwrap().space,
            Space::CalibratedLayers
        );
        assert_eq!(
            outputs[1].description.unwrap().space,
            Space::LinearRgb(ColorSpace::Srgb)
        );
        let layers = engine.gpu.readback(&outputs[0].buffer).unwrap();
        for (actual, source) in bytemuck::cast_slice::<u8, f32>(&layers)
            .iter()
            .zip(original)
        {
            assert_eq!(*actual, source);
        }
        let rgb = engine.gpu.readback(&outputs[1].buffer).unwrap();
        for (actual, source) in bytemuck::cast_slice::<u8, f32>(&rgb)
            .as_chunks::<3>()
            .0
            .iter()
            .zip(original.as_chunks::<3>().0.iter())
        {
            for (c, row) in matrix.iter().enumerate() {
                let expected = (0..3).map(|k| row[k] * source[k]).sum::<f32>();
                assert!((actual[c] - expected).abs() < 0.000001);
            }
        }
    }
    {
        // A rectangle of the three-by-two input: the right two columns of its second row.
        let mut graph = Graph::default();
        let root = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CalibratedLayers,
                }
                .into(),
                &[],
            )
            .unwrap();
        let color = graph
            .add(
                Operation::Color(crate::nodes::color::matrix::Prepared {
                    params: calibration::ColorParams {
                        source: [99, 99, 0, 0],
                        matrix,
                    },
                    rectangle: Some([1, 1, 3, 2]),
                    space: ColorSpace::Srgb,
                }),
                &[root],
            )
            .unwrap();
        let outputs = engine
            .run_graph(
                Input::Rendered(&input),
                &graph,
                &[color],
                &mut Profile::default(),
                &mut crate::interactive::Execution::default(),
            )
            .unwrap();
        assert_eq!(outputs[0].description.unwrap().extent, [2, 1]);
        let rgb = engine.gpu.readback(&outputs[0].buffer).unwrap();
        let rgb = bytemuck::cast_slice::<u8, f32>(&rgb);
        assert_eq!(rgb.len(), 2 * 3);
        for (index, pixel) in [4, 5].into_iter().enumerate() {
            let source = &original[pixel * 3..pixel * 3 + 3];
            for (c, row) in matrix.iter().enumerate() {
                let expected = (0..3).map(|k| row[k] * source[k]).sum::<f32>();
                assert!((rgb[index * 3 + c] - expected).abs() < 0.000001);
            }
        }
        // A rectangle past either edge of the input, or an inverted one, is refused.
        for rectangle in [[1, 0, 4, 2], [0, 1, 3, 3], [3, 0, 1, 2]] {
            let mut graph = Graph::default();
            let root = graph
                .add(
                    crate::graph::boundary::RenderedInput {
                        data: DataType::CalibratedLayers,
                    }
                    .into(),
                    &[],
                )
                .unwrap();
            let color = graph
                .add(
                    Operation::Color(crate::nodes::color::matrix::Prepared {
                        params: calibration::ColorParams {
                            source: [99, 99, 0, 0],
                            matrix,
                        },
                        rectangle: Some(rectangle),
                        space: ColorSpace::Srgb,
                    }),
                    &[root],
                )
                .unwrap();
            assert!(
                engine
                    .run_graph(
                        Input::Rendered(&input),
                        &graph,
                        &[color],
                        &mut Profile::default(),
                        &mut crate::interactive::Execution::default(),
                    )
                    .is_err(),
                "{rectangle:?}"
            );
        }
    }
    assert_eq!(
        engine.gpu.readback(&input.buffer).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&original)
    );
}

#[test]
#[ignore = "gpu originals"]
fn original_result_outlives_source_and_another_render() {
    let path = crate::test_originals().join("merrill-hazy-coast.x3f");
    let engine = Engine::new().unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.output_size = Some([64, 96]);
    let retained = {
        let source = Source::open(&path).unwrap();
        let mut histogram_profile = Profile::new(crate::profile::Mode::Gpu);
        let artifacts = engine
            .render_artifacts(
                &source,
                &RenderRequest::new("", ""),
                &["black.histogram"],
                &mut histogram_profile,
            )
            .unwrap();
        assert_eq!(artifacts.len(), 1);
        let crate::inspection::Content::Table { columns, values } = &artifacts[0].content else {
            panic!("expected histogram");
        };
        assert_eq!(*columns, 4096);
        assert_eq!(values.len(), 12288);
        assert!(!histogram_profile
            .host
            .iter()
            .any(|t| t.stage == "submit calibration" || t.stage == "prepare tone curve"));
        assert!(!histogram_profile
            .gpu
            .iter()
            .any(|t| t.stage == shader::sensor::black::MEAN_PASS.label()));
        engine
            .render_artifacts(
                &source,
                &RenderRequest::new("Sunlight", ""),
                &["calibration.layers"],
                &mut Profile::default(),
            )
            .unwrap();
        assert!(engine
            .render(
                &source,
                &RenderRequest::new("unavailable", "unavailable"),
                &mut Profile::default()
            )
            .is_err());
        let mut multi_profile = Profile::new(crate::profile::Mode::Gpu);
        let roots = engine
            .render_artifacts(
                &source,
                &settings,
                &["calibration.layers", "final"],
                &mut multi_profile,
            )
            .unwrap();
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].name, "calibration.layers");
        engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap()
    };
    assert!(!retained.source_metadata().matrices.is_empty());
    let root = std::env::temp_dir().join(format!(
        "foveonic-retained-{}-{}",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    engine
        .write_tiff(
            &retained,
            &root.join("before.tiff"),
            &mut Profile::default(),
        )
        .unwrap();
    settings.recipe.exposure = 1.;
    let another = {
        let source = Source::open(&path).unwrap();
        engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap()
    };
    engine
        .write_tiff(
            &another,
            &root.join("another.tiff"),
            &mut Profile::default(),
        )
        .unwrap();
    engine
        .write_tiff(&retained, &root.join("after.tiff"), &mut Profile::default())
        .unwrap();
    assert_eq!(
        std::fs::read(root.join("before.tiff")).unwrap(),
        std::fs::read(root.join("after.tiff")).unwrap()
    );
    assert_ne!(
        std::fs::read(root.join("before.tiff")).unwrap(),
        std::fs::read(root.join("another.tiff")).unwrap()
    );
}

#[test]
#[ignore = "gpu"]
fn scalar_fields_preserve_geometry_and_values_without_rgb_storage() {
    let engine = Engine::test_executor();
    let mut scalar = image(&engine, &[0.; 18]);
    scalar.buffer = engine
        .gpu
        .test_context()
        .upload("Scalar fixture", &[-10_f32, -0.25, 0.5, -0.1, 0.75, 1.5])
        .unwrap();
    scalar.description.layout = Layout::Scalar32Float;
    scalar.description.space = Space::ScalarField;
    assert_eq!(scalar.description.byte_len(), 24);
    let mut graph = Graph::default();
    let input = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::ScalarField,
            }
            .into(),
            &[],
        )
        .unwrap();
    let imported = engine
        .run_graph(
            Input::Rendered(&scalar),
            &graph,
            &[input],
            &mut Profile::default(),
            &mut crate::interactive::Execution::default(),
        )
        .unwrap();
    assert_eq!(imported[0].description, Some(scalar.description));
    let texture = engine
        .view_texture(&scalar, None, &mut Profile::default())
        .unwrap();
    assert_eq!(texture.description().space, Space::ScalarField);
    let bytes = engine
        .gpu
        .readback_texture(texture.texture(), [2, 2], 256)
        .unwrap();
    for (i, value) in [0.75_f32, -0.25, 1.5, 0.5].iter().enumerate() {
        let offset = (i / 2) * 256 + (i % 2) * 16;
        assert_eq!(
            bytemuck::cast_slice::<u8, f32>(&bytes[offset..offset + 16]),
            &[*value, *value, *value, 1.]
        );
    }
}

/// IEEE half to f32, for reading back display textures without a dependency.
fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1. } else { 1. };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1. + fraction / 1024.) * 2f32.powi(exponent - 15),
    }
}

#[test]
#[ignore = "gpu"]
fn display_textures_hold_the_same_view_in_half_floats() {
    let engine = Engine::test_executor();
    let pixels: Vec<f32> = (0..18).map(|i| i as f32 * 0.37 - 1.2).collect();
    let photo = image(&engine, &pixels);
    let full = engine
        .view_texture(&photo, None, &mut Profile::default())
        .unwrap();
    let half = engine
        .display_texture(&photo, None, &mut Profile::default())
        .unwrap();
    assert_eq!(half.description().layout, Layout::Rgba16FloatTexture);
    assert_eq!(half.description().extent, full.description().extent);
    let [width, height] = full.description().extent;
    let full = engine
        .gpu
        .readback_texture(full.texture(), [width, height], 256)
        .unwrap();
    let half = engine
        .gpu
        .readback_texture(half.texture(), [width, height], 256)
        .unwrap();
    for y in 0..height as usize {
        for x in 0..width as usize * 4 {
            let at = y * 256 + x * 4;
            let expected = f32::from_le_bytes(full[at..at + 4].try_into().unwrap());
            let bits = u16::from_le_bytes([half[y * 256 + x * 2], half[y * 256 + x * 2 + 1]]);
            let actual = half_to_f32(bits);
            // Metal truncates when storing half floats, so allow a whole step.
            assert!(
                (actual - expected).abs() <= expected.abs() / 1024. + 2f32.powi(-24),
                "({x}, {y}): {actual} against {expected}"
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn current_buffer_scopes_track_signed_values_and_oriented_columns() {
    let engine = Engine::test_executor();
    let mut buffer = image(
        &engine,
        &[
            0., 0., 0., -0.25, 0.5, 1.5, 0., 1., 0.25, 0., 0., 0., 0.75, 0.25, 0.5, 1., -0.5, 2.,
        ],
    );
    let scopes = engine
        .scopes(&buffer, None, &mut Profile::default())
        .unwrap();
    assert_eq!(scopes.samples, [2, 2]);
    for c in 0..3 {
        assert_eq!(scopes.histogram(c).iter().sum::<u32>(), 4);
        assert_eq!(
            scopes.density(c).iter().sum::<u32>(),
            4 * crate::scopes::DENSITY_SCALE
        );
    }
    assert_eq!(scopes.outside(0), [1, 0, 0]);
    assert_eq!(scopes.outside(1), [1, 0, 0]);
    assert_eq!(scopes.outside(2), [0, 2, 0]);
    // The left sample column is centred at x=63.5, with red=.75 at y=63.75.
    assert_eq!(scopes.density(0)[63 * 256 + 63], 32);
    assert_eq!(scopes.density(0)[64 * 256 + 63], 96);
    // Two zero/clipped red samples share the right column's two neighboring cells.
    assert_eq!(scopes.density(0)[255 * 256 + 191], 256);
    assert_eq!(scopes.density(0)[255 * 256 + 192], 256);
    buffer.settings.recipe.exposure = 3.; // analysis follows the stored samples
    let repeat = engine
        .scopes(&buffer, None, &mut Profile::default())
        .unwrap();
    assert_eq!(scopes.counts, repeat.counts);
    buffer.buffer = engine
        .gpu
        .test_context()
        .upload(
            "Sensor scope fixture",
            &[
                0_f32, 0., 0., 0., 2047.5, 4095., 4095., 0., 2047.5, 0., 0., 0., 1023.75, 4095.,
                0., 2047.5, 1023.75, 4095.,
            ],
        )
        .unwrap();
    buffer.description.space = Space::SensorLayers;
    let sensor = engine
        .scopes(&buffer, None, &mut Profile::default())
        .unwrap();
    for bin in [0, 64, 128, 255] {
        assert_eq!(sensor.histogram(0)[bin], 1);
    }
    assert_eq!(sensor.outside(0), [0, 0, 0]);
    buffer.buffer = engine
        .gpu
        .test_context()
        .upload("RGB luminance fixture", &[1_f32, 0., 0.].repeat(6))
        .unwrap();
    for (space, bin) in [
        (ColorSpace::Srgb, 54),
        (ColorSpace::AdobeRgb, 76),
        (ColorSpace::ProPhotoRgb, 73),
    ] {
        buffer.description.space = Space::ToneMappedRgb(space);
        let rgb = engine
            .scopes(&buffer, None, &mut Profile::default())
            .unwrap();
        assert_eq!(rgb.histogram(3)[bin], 4);
    }
    buffer.buffer = engine
        .gpu
        .test_context()
        .upload(
            "Camera-code RGB scope fixture",
            &[4095_f32, 0., 0.].repeat(6),
        )
        .unwrap();
    for (space, bin) in [
        (ColorSpace::Srgb, 54),
        (ColorSpace::AdobeRgb, 76),
        (ColorSpace::ProPhotoRgb, 73),
    ] {
        buffer.description.space = Space::LinearRgb(space);
        let rgb = engine
            .scopes(&buffer, None, &mut Profile::default())
            .unwrap();
        assert_eq!(rgb.histogram(0)[255], 4);
        assert_eq!(rgb.histogram(3)[bin], 4);
        assert_eq!(rgb.outside(0), [0, 0, 0]);
    }
    buffer.buffer = engine
        .gpu
        .test_context()
        .upload(
            "Scalar scope fixture",
            &[-10_f32, -0.25, 0.5, -0.1, 0.75, 1.5],
        )
        .unwrap();
    buffer.description.layout = Layout::Scalar32Float;
    buffer.description.space = Space::ScalarField;
    let scalar = engine
        .scopes(&buffer, None, &mut Profile::default())
        .unwrap();
    assert_eq!(scalar.channels(), 1);
    assert_eq!(scalar.outside(0), [1, 1, 0]);
    buffer.buffer = engine
        .gpu
        .test_context()
        .upload(
            "Signed detail scope fixture",
            &[-2000_f32, -1000., 0., 999., 1000., 2000.],
        )
        .unwrap();
    buffer.description.space = Space::SignedDetail;
    let detail = engine
        .scopes(&buffer, None, &mut Profile::default())
        .unwrap();
    assert_eq!(detail.channels(), 1);
    assert_eq!(detail.outside(0), [0, 1, 0]);
    assert_eq!(detail.histogram(0)[0], 1);
    assert_eq!(detail.histogram(0)[128], 1);
    assert_eq!(detail.histogram(0)[255], 2);
    // Compare the signed code range before normalization, including values
    // immediately adjacent to both exactly representable endpoints.
    for (value, outside, bin) in [
        (f32::from_bits((-1000_f32).to_bits() + 1), [4, 0, 0], 0),
        (-1000., [0, 0, 0], 0),
        (f32::from_bits((-1000_f32).to_bits() - 1), [0, 0, 0], 0),
        (f32::from_bits(1000_f32.to_bits() - 1), [0, 0, 0], 255),
        (1000., [0, 0, 0], 255),
        (f32::from_bits(1000_f32.to_bits() + 1), [0, 4, 0], 255),
    ] {
        buffer.buffer = engine
            .gpu
            .test_context()
            .upload("Signed scope endpoint fixture", &[value; 6])
            .unwrap();
        let endpoint = engine
            .scopes(&buffer, None, &mut Profile::default())
            .unwrap();
        for channel in 0..4 {
            assert_eq!(
                endpoint.outside(channel),
                outside,
                "value={value}, channel={channel}"
            );
            assert_eq!(endpoint.histogram(channel)[bin], 4);
            assert_eq!(
                endpoint.density(channel).iter().sum::<u32>(),
                4 * crate::scopes::DENSITY_SCALE
            );
        }
    }
    buffer.buffer = engine
        .gpu
        .test_context()
        .upload(
            "Luminance ratio scope fixture",
            &[0_f32, 0., 1., 0., 2., 3.],
        )
        .unwrap();
    buffer.description.space = Space::LuminanceRatio;
    let ratio = engine
        .scopes(&buffer, None, &mut Profile::default())
        .unwrap();
    assert_eq!(ratio.channels(), 1);
    assert_eq!(ratio.outside(0), [0, 1, 0]);
    assert_eq!(ratio.histogram(0)[0], 1);
    assert_eq!(ratio.histogram(0)[128], 1);
    assert_eq!(ratio.histogram(0)[255], 2);
}

#[test]
#[ignore = "gpu"]
fn viewport_scopes_use_oriented_region_and_crop_relative_columns() {
    let engine = Engine::test_executor();
    let mut buffer = image(
        &engine,
        &[
            0., 0., 0., 0.125, 0.125, 0.125, 0.25, 0.25, 0.25, 0., 0., 0., 0.375, 0.375, 0.375,
            0.5, 0.5, 0.5,
        ],
    );
    // Rotation changes which source pixel occupies the top-left of the logical crop.
    for (rotation, value) in [(0, 0.125_f32), (90, 0.375), (180, 0.5), (270, 0.25)] {
        buffer.view.rotation = rotation;
        let scopes = engine
            .scopes(&buffer, Some([0, 0, 1, 1]), &mut Profile::default())
            .unwrap();
        assert_eq!(scopes.samples, [1, 1]);
        let bin = (value * 255.).round() as usize;
        assert_eq!(scopes.histogram(0)[bin], 1);
        assert_eq!(
            scopes.density(0).iter().sum::<u32>(),
            crate::scopes::DENSITY_SCALE
        );
        // A one-pixel region lands at the waveform centre, without snapping its level.
        for x in [127, 128] {
            assert_eq!(
                (0..256)
                    .map(|y| scopes.density(0)[y * 256 + x])
                    .sum::<u32>(),
                crate::scopes::DENSITY_SCALE / 2
            );
        }
        let vertical_weight = scopes
            .density(0)
            .iter()
            .enumerate()
            .map(|(i, weight)| (i / 256) as f64 * f64::from(*weight))
            .sum::<f64>();
        assert!(
            (vertical_weight / f64::from(crate::scopes::DENSITY_SCALE)
                - f64::from((1. - value) * 255.))
            .abs()
                < 0.01
        );
        assert_eq!(scopes.histogram(0).iter().sum::<u32>(), 1);
    }
    buffer.view.rotation = 90;
    let whole = engine
        .scopes(&buffer, None, &mut Profile::default())
        .unwrap();
    let fitted = engine
        .scopes(&buffer, Some([0, 0, 2, 2]), &mut Profile::default())
        .unwrap();
    assert_eq!(whole.counts, fitted.counts);
    let column = engine
        .scopes(&buffer, Some([1, 0, 2, 2]), &mut Profile::default())
        .unwrap();
    assert_eq!(column.samples, [1, 2]);
    assert_eq!(column.histogram(0).iter().sum::<u32>(), 2);
    assert_eq!(column.histogram(0)[32], 1);
    assert_eq!(column.histogram(0)[64], 1);
    for region in [[0, 0, 0, 1], [0, 1, 1, 1], [0, 0, 3, 2], [2, 0, 1, 1]] {
        assert!(engine
            .scopes(&buffer, Some(region), &mut Profile::default())
            .is_err());
    }
    // A resized output still maps region coordinates through the logical view.
    buffer.view.extent = [1024, 1024];
    let resized = engine
        .scopes(&buffer, Some([0, 0, 512, 1024]), &mut Profile::default())
        .unwrap();
    assert_eq!(resized.samples, [256, 512]);
    assert_eq!(resized.histogram(0).iter().sum::<u32>(), 256 * 512);
    assert_eq!(resized.outside(0), [0, 0, 0]);
}

#[test]
#[ignore = "gpu"]
fn interpolated_waveforms_conserve_weight_reduce_column_beats_and_track_sub_bin_levels() {
    let engine = Engine::test_executor();
    let scale = crate::scopes::DENSITY_SCALE;
    let mut buffer = image(&engine, &[0.5; 18]);
    for width in [341, 490, 512] {
        buffer.buffer = engine
            .gpu
            .test_context()
            .upload("Flat waveform fixture", &vec![0.5_f32; width as usize * 3])
            .unwrap();
        buffer.description.extent = [width, 1];
        buffer.view = View {
            sampling: None,
            crop: [0, 0, width, 1],
            rotation: 0,
            extent: [width, 1],
        };
        let data = engine
            .scopes(&buffer, None, &mut Profile::default())
            .unwrap();
        for channel in 0..4 {
            assert_eq!(data.histogram(channel).iter().sum::<u32>(), width);
            assert_eq!(data.density(channel).iter().sum::<u32>(), width * scale);
        }
        let columns: Vec<u32> = (0..256)
            .map(|x| (0..256).map(|y| data.density(0)[y * 256 + x]).sum())
            .collect();
        // Hard placement alternates between one and two samples per column here.
        assert!(columns.iter().max().unwrap() - columns.iter().min().unwrap() <= scale / 4);
        assert_eq!(
            data.density(0)[127 * 256..129 * 256].iter().sum::<u32>(),
            width * scale
        );

        buffer.buffer = engine
            .gpu
            .test_context()
            .upload(
                "Sub-bin waveform fixture",
                &vec![0.5001_f32; width as usize * 3],
            )
            .unwrap();
        let shifted = engine
            .scopes(&buffer, None, &mut Profile::default())
            .unwrap();
        assert_eq!(data.histogram(0), shifted.histogram(0));
        assert_ne!(data.density(0), shifted.density(0));
        assert_eq!(shifted.density(0).iter().sum::<u32>(), width * scale);
        for (value, outside) in [(-0.1_f32, [width, 0, 0]), (1.1, [0, width, 0])] {
            buffer.buffer = engine
                .gpu
                .test_context()
                .upload(
                    "Waveform boundary fixture",
                    &vec![value; width as usize * 3],
                )
                .unwrap();
            let clipped = engine
                .scopes(&buffer, None, &mut Profile::default())
                .unwrap();
            assert_eq!(clipped.outside(0), outside);
            assert_eq!(clipped.density(0).iter().sum::<u32>(), width * scale);
        }
    }
}

fn image(engine: &Engine, pixels: &[f32]) -> RenderedImage {
    RenderedImage {
        buffer: engine
            .gpu
            .test_context()
            .upload("Retained fixture", pixels)
            .unwrap(),
        description: Description {
            linear_white: 4095,
            view_baked: false,
            extent: [3, 2],
            layout: Layout::Rgb32Float,
            space: Space::ToneMappedRgb(ColorSpace::Srgb),
        },
        view: View {
            sampling: None,
            crop: [1, 0, 3, 2],
            rotation: 90,
            extent: [2, 2],
        },
        // Original source geometry differs deliberately: pointwise nodes must use resource extents.
        metadata: Arc::new({
            let mut metadata = Metadata::synthetic(
                crate::source::ProcessingFamily::Merrill,
                [30, 20],
                Default::default(),
            );
            metadata.record.extent.orientation = 90;
            metadata
        }),
        settings: RenderRequest::new("Sunlight", "Standard"),
        dehaze_basis: None,
        owner: engine.owner.clone(),
        regional: None,
    }
}

#[test]
#[ignore = "gpu"]
fn retained_results_survive_storage_recycling() {
    // Large enough for the recycler to keep its storage as spare.
    const EXTENT: [u32; 2] = [320, 300];
    let engine = Engine::new().unwrap();
    let original: Vec<f32> = (0..EXTENT[0] * EXTENT[1] * 3)
        .map(|index| (index % 251) as f32 / 251.)
        .collect();
    let small = image(&engine, &[0.; 18]);
    let input = RenderedImage {
        buffer: engine
            .gpu
            .test_context()
            .upload("Retained fixture", &original)
            .unwrap(),
        description: Description {
            extent: EXTENT,
            ..small.description
        },
        view: View {
            sampling: None,
            crop: [0, 0, EXTENT[0], EXTENT[1]],
            rotation: 0,
            extent: EXTENT,
        },
        ..small
    };
    let mut graph = Graph::default();
    let root = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::ToneMappedRgb(ColorSpace::Srgb),
            }
            .into(),
            &[],
        )
        .unwrap();
    let mut scaled = |factor, input| {
        graph
            .add(
                Operation::Saturation(Saturation::scale_rgb(factor)),
                &[input],
            )
            .unwrap()
    };
    let a = scaled(2., root);
    let b = scaled(3., a);
    let c = scaled(0.5, b);
    let run = |roots: &[usize]| {
        engine
            .run_graph(
                Input::Rendered(&input),
                &graph,
                roots,
                &mut Profile::default(),
                &mut crate::interactive::Execution::default(),
            )
            .unwrap()
    };
    let retained = run(&[a]).pop().unwrap();
    let doubled = engine.gpu.readback(&retained.buffer).unwrap();
    let before = engine.gpu_activity().reused_bytes;
    // The second render releases its own doubled image before the last node allocates.
    let latest = run(&[c]).pop().unwrap();
    assert!(engine.gpu_activity().reused_bytes > before);
    assert_eq!(engine.gpu.readback(&retained.buffer).unwrap(), doubled);
    let latest = engine.gpu.readback(&latest.buffer).unwrap();
    for (actual, expected) in bytemuck::cast_slice::<u8, f32>(&latest)
        .iter()
        .zip(&original)
    {
        assert!((actual - expected * 3.).abs() < 1e-6);
    }
}

#[test]
#[ignore = "gpu"]
fn gpu_retained_results_survive_later_renders_and_feed_texture_and_export() {
    let engine = Engine::new().unwrap();
    let original = [
        [0_f32, 0., 0.],
        [-0.1, 0.2, 1.5],
        [0.5, 0.6, 0.7],
        [0.1, 0.3, 0.5],
        [0.25, 0.5, 0.75],
        [1., 1., 1.],
    ]
    .concat();
    let input = image(&engine, &original);
    let mut graph = Graph::default();
    let root = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::ToneMappedRgb(ColorSpace::Srgb),
            }
            .into(),
            &[],
        )
        .unwrap();
    let a = graph
        .add(Operation::Saturation(Saturation::scale_rgb(2.)), &[root])
        .unwrap();
    let b = graph
        .add(Operation::Saturation(Saturation::scale_rgb(3.)), &[a])
        .unwrap();
    let c = graph
        .add(Operation::Saturation(Saturation::scale_rgb(0.5)), &[b])
        .unwrap();
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    // Retain two roots while later nodes execute, preserving a while c is written.
    let mut outputs = engine
        .run_graph(
            Input::Rendered(&input),
            &graph,
            &[a, c],
            &mut profile,
            &mut crate::interactive::Execution::default(),
        )
        .unwrap();
    let _other = outputs.pop().unwrap();
    let retained = outputs.pop().unwrap();
    let a_bytes = engine.gpu.readback(&retained.buffer).unwrap();
    for (actual, expected) in bytemuck::cast_slice::<u8, f32>(&a_bytes)
        .iter()
        .zip(&original)
    {
        assert!((actual - expected * 2.).abs() < 1e-6);
    }
    let latest = engine
        .run_graph(
            Input::Rendered(&input),
            &graph,
            &[c],
            &mut profile,
            &mut crate::interactive::Execution::default(),
        )
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        engine.gpu.readback(&input.buffer).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&original)
    );
    assert_eq!(engine.gpu.readback(&retained.buffer).unwrap(), a_bytes);
    let latest_bytes = engine.gpu.readback(&latest.buffer).unwrap();
    for (actual, expected) in bytemuck::cast_slice::<u8, f32>(&latest_bytes)
        .iter()
        .zip(&original)
    {
        assert!((actual - expected * 3.).abs() < 1e-6);
    }
    if engine
        .device()
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY)
    {
        assert!(!profile.gpu.is_empty());
    }

    let texture = engine
        .view_texture(&input, None, &mut Profile::default())
        .unwrap();
    assert_eq!(texture.description().extent, [2, 2]);
    assert_eq!(texture.description().space, input.description.space);
    let bytes = engine
        .gpu
        .readback_texture(texture.texture(), [2, 2], 256)
        .unwrap();
    let floats = bytemuck::cast_slice::<u8, f32>(&bytes);
    for (index, source) in [4, 1, 5, 2].into_iter().enumerate() {
        let offset = (index / 2) * 64 + (index % 2) * 4;
        assert_eq!(
            &floats[offset..offset + 3],
            &original[source * 3..source * 3 + 3]
        );
        assert_eq!(floats[offset + 3], 1.);
    }
    let resized = engine
        .view_texture(&input, Some([1, 3]), &mut Profile::default())
        .unwrap();
    assert_eq!(resized.description().extent, [1, 3]);
    assert_eq!(input.view.extent, [2, 2]);
    assert!(engine
        .view_texture(&input, Some([0, 3]), &mut Profile::default())
        .is_err());

    let path = std::env::temp_dir().join(format!(
        "foveonic-resource-{}-{}.tiff",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    engine
        .write_tiff(&input, &path, &mut Profile::default())
        .unwrap();
    let mut decoder = tiff::decoder::Decoder::new(std::fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(decoder.dimensions().unwrap(), (2, 2));
    assert!(engine
        .write_tiff(&input, &path, &mut Profile::default())
        .is_err());
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        engine.gpu.readback(&input.buffer).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&original)
    );
    let shared = Engine::from_device(
        engine.device().clone(),
        engine.queue().clone(),
        "shared fixture device".into(),
    )
    .unwrap();
    assert!(shared
        .view_texture(&input, None, &mut Profile::default())
        .is_err());
}

#[test]
#[ignore = "gpu originals"]
fn pattern_conditioning_runs_only_when_it_blends() {
    let dir = crate::test_originals();
    let engine = Engine::new().unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.noise.enabled = true;
    for (file, blends) in [
        ("blue-parking-sign.x3f", false),
        ("rocks-and-tree-shadows.x3f", true),
    ] {
        let source = Source::open(dir.join(file)).unwrap();
        let parameters =
            crate::noise::prepare(&source.metadata, "Sunlight", Default::default()).unwrap();
        let pattern = crate::noise::pattern_parameters(&source.metadata, parameters).unwrap();
        assert_eq!(pattern.blends(), blends, "{file}");
        for divisor in [1, 2] {
            settings.parameters.working_scale = Scale::new(divisor).unwrap();
            let mut profile = Profile::new(crate::profile::Mode::Gpu);
            engine.render(&source, &settings, &mut profile).unwrap();
            let ran = |stage: &str| profile.gpu.iter().any(|t| t.stage == stage);
            assert!(
                ran(shader::color::noise_luminance::RATIO.label())
                    && ran(shader::color::texture::MIX_TEXTURE.label()),
                "{file} at 1/{divisor}"
            );
            assert_eq!(
                profile
                    .gpu
                    .iter()
                    .any(|t| t.stage.starts_with("color::pattern::")),
                blends,
                "{file} at 1/{divisor}"
            );
        }
    }
    // Inspecting the conditioned ratio runs the node without changing a zero-blend image.
    let source = Source::open(dir.join("blue-parking-sign.x3f")).unwrap();
    settings.parameters.working_scale = Scale::NATIVE;
    // Only the widest detail supports reach the tile margins the node still permutes.
    let texture = &mut settings.recipe.detail.restoration.texture;
    (texture.fine, texture.coarse) = (3., 3.);
    (texture.fine_size, texture.coarse_size) = (2., 2.);
    let image = |names: &[&str], pattern: bool| {
        let mut profile = Profile::new(crate::profile::Mode::Gpu);
        let mut artifacts = engine
            .render_artifacts(&source, &settings, names, &mut profile)
            .unwrap();
        assert!(profile
            .gpu
            .iter()
            .any(|t| t.stage == shader::color::texture::MIX_TEXTURE.label()));
        assert_eq!(
            profile
                .gpu
                .iter()
                .any(|t| t.stage.starts_with("color::pattern::")),
            pattern
        );
        let crate::inspection::Content::Image(image) = artifacts.pop().unwrap().content else {
            panic!("expected an image")
        };
        engine.readback_image(&image).unwrap()
    };
    assert!(image(&["color.rgb"], false) == image(&["detail.ratio", "color.rgb"], true));
}

#[test]
#[ignore = "gpu originals"]
fn noise_inspections_match_standalone_requests_alongside_the_edit_input() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.working_scale = Scale::new(4).unwrap();
    settings.recipe.noise.enabled = true;
    let render = |names: &[&str]| {
        engine
            .render_artifacts(&source, &settings, names, &mut Profile::default())
            .unwrap()
    };
    let names = [
        "finish.base",
        "noise.edges",
        "noise.layers",
        "column.layers",
        "detail.raw-ratio",
    ];
    let joint = render(&names);
    assert_eq!(joint.len(), names.len());
    for (name, artifact) in names.into_iter().zip(joint) {
        let single = render(&[name]);
        assert_eq!(artifact.name, single[0].name);
        let actual = artifact.content.image().unwrap();
        let expected = single[0].content.image().unwrap();
        assert_eq!(actual.description(), expected.description());
        assert_eq!(actual.view(), expected.view());
        assert!(engine.readback_image(actual).unwrap() == engine.readback_image(expected).unwrap());
    }
}

#[test]
#[ignore = "gpu originals"]
fn reconstruction_inspection_is_selective_and_retains_signed_detail() {
    let dir = crate::test_originals();
    let source = Source::open(dir.join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    let mut settings = RenderRequest::new("Sunlight", "");
    settings.recipe.noise.enabled = true;
    for name in [
        "noise.tiles",
        "noise.edge-tiles",
        "noise.pattern-seed-tiles",
        "column.tiles",
        "detail.raw-ratio-tiles",
        "detail.ratio-tiles",
    ] {
        let before = engine.gpu.activity();
        // Request Pattern so its packed output exists even with blending disabled.
        let error = engine
            .render_artifacts(
                &source,
                &settings,
                &[name, "detail.ratio"],
                &mut Profile::default(),
            )
            .err()
            .expect("packed tiles cannot be inspected directly");
        assert_eq!(error.to_string(), "unsupported diagnostic output", "{name}");
        let work = engine.gpu.activity().since(before);
        assert_eq!((work.dispatches, work.readback_bytes), (0, 0));
    }
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    let mut artifacts = engine
        .render_artifacts(&source, &settings, &["noise.edges"], &mut profile)
        .unwrap();
    assert!(!profile.host.iter().any(|t| t.stage == "prepare color mode"));
    assert!(!profile
        .gpu
        .iter()
        .any(|t| t.stage == shader::color::noise_base::LOCAL_MEAN.label()
            || t.stage.starts_with("color::noise_column::")));
    assert!(!profile
        .host
        .iter()
        .any(|t| matches!(t.stage, "prepare column cuts" | "prepare pattern recipe")));
    assert!(!profile
        .gpu
        .iter()
        .any(|t| t.stage.starts_with("color::pattern::")));
    let crate::inspection::Content::Image(edge) = artifacts.remove(0).content else {
        panic!("expected an image")
    };
    assert_eq!(edge.description.space, Space::ScalarField);
    assert_eq!(edge.description.layout, Layout::Scalar32Float);
    let before = engine.gpu.readback(&edge.buffer).unwrap();
    profile = Profile::new(crate::profile::Mode::Gpu);
    let mut columns = engine
        .render_artifacts(&source, &settings, &["column.layers"], &mut profile)
        .unwrap();
    assert!(profile
        .gpu
        .iter()
        .any(|t| t.stage == shader::color::noise_column::CORRECT.label()));
    assert!(!profile.gpu.iter().any(|t| [
        shader::color::noise_base::BILATERAL,
        shader::color::noise_base::LOCAL_MEAN,
        shader::color::noise_luminance::LUMINANCE,
        shader::color::texture::MIX_TEXTURE,
        shader::finish::tone::MAIN
    ]
    .iter()
    .any(|k| k.label() == t.stage)));
    assert!(!profile.host.iter().any(|t| t.stage == "prepare color mode"));
    let crate::inspection::Content::Image(column) = columns.remove(0).content else {
        panic!("expected conditioned layers")
    };
    assert_eq!(column.description.space, Space::CalibratedLayers);
    let column_before = engine.gpu.readback(&column.buffer).unwrap();
    profile = Profile::new(crate::profile::Mode::Gpu);
    let raw = engine
        .render_artifacts(&source, &settings, &["detail.raw-ratio"], &mut profile)
        .unwrap();
    assert!(!profile
        .host
        .iter()
        .any(|t| t.stage == "prepare pattern recipe"));
    assert!(!profile
        .gpu
        .iter()
        .any(|t| t.stage.starts_with("color::pattern::")
            || t.stage == shader::color::texture::MIX_TEXTURE.label()));
    assert!(profile.gpu.windows(2).any(|pair| {
        pair[0].stage == shader::color::noise_luminance::RATIO.label()
            && pair[1].stage == shader::color::noise_stitch::STITCH.label()
    }));
    drop(raw);
    profile = Profile::new(crate::profile::Mode::Gpu);
    let mask = engine
        .render_artifacts(&source, &settings, &["pattern.mask"], &mut profile)
        .unwrap();
    assert!(profile
        .gpu
        .iter()
        .any(|t| t.stage == shader::color::pattern::MASK.label()));
    assert!(!profile.gpu.iter().any(|t| [
        shader::color::pattern::HORIZONTAL,
        shader::color::pattern::VERTICAL,
        shader::color::pattern::BLEND,
        shader::color::texture::MIX_TEXTURE,
        shader::finish::tone::MAIN
    ]
    .iter()
    .any(|k| k.label() == t.stage)));
    drop(mask);
    profile = Profile::new(crate::profile::Mode::Gpu);
    let artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["noise.layers", "detail.ratio"],
            &mut profile,
        )
        .unwrap();
    assert!(!profile.host.iter().any(|t| t.stage == "prepare color mode"));
    assert!(!profile
        .gpu
        .iter()
        .any(|t| t.stage == shader::color::texture::MIX_TEXTURE.label()));
    assert_eq!(artifacts.len(), 2);
    for artifact in &artifacts {
        assert_eq!(artifact.settings.recipe, settings.recipe);
        let crate::inspection::Content::Image(image) = &artifact.content else {
            panic!("expected an image")
        };
        assert_eq!(
            image.description.space,
            if artifact.name == "detail.ratio" {
                Space::LuminanceRatio
            } else {
                Space::CalibratedLayers
            }
        );
    }
    drop(artifacts);
    settings.recipe.color_mode = "Standard".into();
    profile = Profile::new(crate::profile::Mode::Gpu);
    let mut artifacts = engine
        .render_artifacts(&source, &settings, &["detail.signal"], &mut profile)
        .unwrap();
    assert!(profile
        .gpu
        .iter()
        .any(|t| t.stage == shader::color::texture::MIX_TEXTURE.label()));
    assert!(profile
        .gpu
        .iter()
        .any(|t| t.stage == shader::finish::sharp_signal::SIGNAL.label()));
    assert!(!profile
        .gpu
        .iter()
        .any(|t| t.stage == shader::finish::tone::MAIN.label()));
    let crate::inspection::Content::Image(signal) = artifacts.remove(0).content else {
        panic!("expected an image")
    };
    assert_eq!(signal.description.space, Space::SignedDetail);
    assert_eq!(signal.description.layout, Layout::Scalar32Float);
    let samples = engine.gpu.readback(&signal.buffer).unwrap();
    let samples = bytemuck::cast_slice::<u8, f32>(&samples);
    assert!(samples.iter().all(|v| v.is_finite()));
    assert!(samples.iter().any(|v| *v < 0.) && samples.iter().any(|v| *v > 0.));
    let scopes = engine
        .scopes(&signal, None, &mut Profile::default())
        .unwrap();
    assert_eq!(scopes.channels(), 1);
    assert_eq!(
        scopes.histogram(0).iter().sum::<u32>(),
        scopes.samples[0] * scopes.samples[1]
    );
    let texture = engine
        .view_texture(&signal, Some([64, 96]), &mut Profile::default())
        .unwrap();
    assert_eq!(texture.description().space, Space::SignedDetail);
    drop(source);
    assert_eq!(engine.gpu.readback(&edge.buffer).unwrap(), before);
    assert_eq!(signal.settings.recipe, settings.recipe);
    assert!(
        engine.gpu.readback(&column.buffer).unwrap() == column_before,
        "retained conditioned layers changed"
    );
}

#[test]
fn color_dq_follows_color_noise_independently_of_detail() {
    let mut request = RenderRequest::new("Sunlight", "Standard");
    request.recipe.detail.restoration.texture.fine = 1.75;
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        request.recipe.rendering = rendering;
        for noise in [true, false] {
            request.recipe.noise.enabled = noise;
            for batch in [true, false] {
                request.parameters.processing_sections.noise = batch;
                let active = request.processing_settings(crate::source::ProcessingFamily::Merrill);
                assert_eq!(
                    active.recipe.color_dq_selected(),
                    noise && batch && rendering == Rendering::Color
                );
                assert_eq!(request.recipe.noise.enabled, noise);
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn automatic_color_dq_matches_native_gain_and_bypass_preserves_source() {
    let dir = crate::test_originals();
    let source = Source::open(dir.join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    let mut s = RenderRequest::new("Sunlight", "Standard");
    s.recipe.noise.enabled = true;
    s.parameters.processing_sections.corrections = false;
    s.recipe.highlight_restoration = false;
    s.recipe.noise.speckles.enabled = false;
    s.recipe.noise.banding.row_correction = false;
    let recipe = crate::noise::couplings(
        &source.metadata,
        &s.recipe.white_balance,
        s.recipe.sensor_noise_controls(),
    )
    .unwrap();
    let gain = crate::noise::processing_gain(&source.metadata)
        .unwrap()
        .1
        .min(recipe.color_dq_limit);
    let color_dq_dispatches = |profile: &Profile| {
        profile
            .nodes
            .iter()
            .filter(|node| node.operation == "ColorDq" && node.executed)
            .map(|node| node.activity.as_ref().unwrap().dispatches)
            .sum::<u64>()
    };
    let mut profile = Profile::new(crate::profile::Mode::Wall);
    let auto = engine
        .render_artifacts(&source, &s, &["color-dq.rgb"], &mut profile)
        .unwrap();
    assert_eq!(color_dq_dispatches(&profile), 1);
    let crate::inspection::Content::Image(auto) = &auto[0].content else {
        panic!()
    };
    // The inspected stage lies on the image frame and shows the photograph from it.
    let frame = crate::nodes::sensor::merrill_areas::frame(&source.metadata).unwrap();
    let window = source.metadata.record.extent.window;
    assert_eq!(
        auto.description.extent,
        [frame[2] - frame[0], frame[3] - frame[1]]
    );
    assert_eq!(
        auto.view().crop,
        std::array::from_fn(|edge| window[edge] - frame[edge % 2])
    );
    let before = engine.gpu.readback(&auto.buffer).unwrap();
    let Space::LinearRgb(space) = auto.description.space else {
        panic!("expected linear color")
    };
    let expected = crate::graph::Operation::ColorDq(
        crate::nodes::color::color_dq::prepare(
            space,
            source.metadata.fixed("ColorDQCamRGB").unwrap(),
            gain,
        )
        .unwrap(),
    );
    let built = recipes::build_camera(
        &engine,
        recipes::RecipeInput::Original(&source),
        &s,
        &["color-dq.rgb"],
        &mut Profile::default(),
        &mut crate::interactive::Execution::default(),
    )
    .unwrap();
    let output = built
        .graph
        .outputs
        .iter()
        .find(|o| o.name == "color-dq.rgb")
        .unwrap();
    assert_eq!(
        built.graph.nodes[output.producer]
            .operation
            .key(output.name),
        expected.key(output.name)
    );
    s.parameters.processing_sections.noise = false;
    s.recipe.detail.restoration.texture.fine = 1.75;
    let mut profile = Profile::new(crate::profile::Mode::Wall);
    engine
        .render_artifacts(&source, &s, &["reconstruction.rgb"], &mut profile)
        .unwrap();
    assert_eq!(color_dq_dispatches(&profile), 0);
    assert!(
        engine.gpu.readback(&auto.buffer).unwrap() == before,
        "Noise bypass changed retained auto image"
    );
}

#[test]
#[ignore = "gpu originals"]
fn merrill_auto_sharpens_and_explicit_zero_skips_signal() {
    let dir = crate::test_originals();
    let source = Source::open(dir.join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    let sharpens = |profile: &Profile| {
        profile
            .gpu
            .iter()
            .any(|t| t.stage == shader::finish::sharp_signal::SIGNAL.label())
    };
    // Auto follows the original and sharpens.
    assert!(
        settings
            .recipe
            .effective_sharpen_amount(&source.metadata)
            .unwrap()
            > 0.
    );
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    engine.render(&source, &settings, &mut profile).unwrap();
    assert!(sharpens(&profile));
    settings.recipe.detail.sharpening.camera_amount = Some(0.);
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    engine.render(&source, &settings, &mut profile).unwrap();
    assert!(!sharpens(&profile));
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut manual = settings.clone();
        manual.recipe.rendering = rendering;
        for names in [&["sharpen.rgb"][..], &["finish.base", "sharpen.rgb"]] {
            assert!(
                engine
                    .render_artifacts(&source, &manual, names, &mut Profile::default())
                    .is_err(),
                "{rendering:?} {names:?}"
            );
        }
        let detail = engine.render_artifacts(
            &source,
            &manual,
            &["finish.base", "detail.signal"],
            &mut Profile::default(),
        );
        assert_eq!(detail.is_ok(), rendering == Rendering::Monochrome);
    }
    let artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["detail.signal", "final"],
            &mut Profile::default(),
        )
        .unwrap();
    assert_eq!(artifacts[0].name, "detail.signal");
    assert_eq!(artifacts.len(), 2);
}

#[test]
#[ignore = "gpu originals"]
fn native_sharpen_is_before_tone_reuses_signed_signal_and_keeps_inputs_immutable() {
    let dir = crate::test_originals();
    let source = Source::open(dir.join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    for reconstruction in [false, true] {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.detail.sharpening.camera_amount = Some(0.75);
        settings.recipe.noise.enabled = reconstruction;
        let root = if reconstruction {
            "reconstruction.rgb"
        } else {
            "color.rgb"
        };
        let mut profile = Profile::new(crate::profile::Mode::Gpu);
        let mut artifacts = engine
            .render_artifacts(
                &source,
                &settings,
                &[root, "detail.signal", "sharpen.rgb"],
                &mut profile,
            )
            .unwrap();
        assert!(!profile.host.iter().any(|t| t.stage == "prepare tone curve"));
        assert!(!profile
            .gpu
            .iter()
            .any(|t| t.stage == shader::finish::tone::MAIN.label()));
        let crate::inspection::Content::Image(sharp) = artifacts.pop().unwrap().content else {
            panic!()
        };
        let crate::inspection::Content::Image(signal) = artifacts.pop().unwrap().content else {
            panic!()
        };
        let crate::inspection::Content::Image(input) = artifacts.pop().unwrap().content else {
            panic!()
        };
        assert_eq!(sharp.description.space, input.description.space);
        assert!(matches!(sharp.description.space, Space::LinearRgb(_)));
        assert_eq!(signal.description.space, Space::SignedDetail);
        let before = engine.gpu.readback(&input.buffer).unwrap();
        let signal_before = engine.gpu.readback(&signal.buffer).unwrap();
        settings.recipe.detail.sharpening.camera_amount = Some(1.5);
        let stronger = engine
            .render_artifacts(
                &source,
                &settings,
                &["sharpen.rgb"],
                &mut Profile::default(),
            )
            .unwrap();
        let crate::inspection::Content::Image(stronger) = &stronger[0].content else {
            panic!()
        };
        let bytes = engine.gpu.readback(&stronger.buffer).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
            .iter()
            .all(|v| v.is_finite()));
        assert!(
            engine.gpu.readback(&input.buffer).unwrap() == before,
            "sharp processing changed earlier RGB"
        );
        assert!(
            engine.gpu.readback(&signal.buffer).unwrap() == signal_before,
            "sharp processing changed retained signed signal"
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn camera_repair_follows_batch_corrections_and_sensor_inspection_skips_selection() {
    let engine = Engine::test_executor();
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let mut source = Source::open(path).unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    let read = |settings: &RenderRequest, name: &str| {
        let artifact = engine
            .render_artifacts(&source, settings, &[name], &mut Profile::default())
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(artifact.settings.recipe, settings.recipe);
        let crate::inspection::Content::Image(image) = artifact.content else {
            panic!()
        };
        engine.gpu.readback(&image.buffer).unwrap()
    };
    let automatic = read(&settings, "repair.layers");
    settings.parameters.processing_sections.corrections = false;
    assert!(read(&settings, "calibration.layers") != automatic);
    assert!(engine
        .render_artifacts(
            &source,
            &settings,
            &["repair.layers"],
            &mut Profile::default()
        )
        .is_err());
    settings.parameters.processing_sections.corrections = true;
    assert!(read(&settings, "repair.layers") == automatic);
    drop(automatic);
    std::sync::Arc::make_mut(&mut source.metadata)
        .calibration
        .matrices
        .remove("BadnessTable");
    assert!(engine
        .render_artifacts(
            &source,
            &settings,
            &["sensor.layers"],
            &mut Profile::default()
        )
        .is_ok());
    assert!(engine
        .render_artifacts(
            &source,
            &settings,
            &["repair.layers"],
            &mut Profile::default()
        )
        .is_err());
}

#[test]
#[ignore = "gpu originals"]
fn reconstruction_originals_stay_finite_across_noise_choices() {
    let dir = crate::test_originals();
    let engine = Engine::test_executor();
    for file in [
        "blue-parking-sign",
        "glossy-leaves-and-buds",
        "rocks-and-tree-shadows",
        "sunlit-red-flower",
        "turquoise-still-life",
        "yellow-flowers-and-stroller",
    ] {
        let source = Source::open(dir.join(format!("{file}.x3f"))).unwrap();
        for choice in 0..=4 {
            let mut settings = RenderRequest::new("Sunlight", "Standard");
            settings.recipe.noise.chroma = choice;
            settings.recipe.noise.color_luminance = (choice + 2) % 5;
            settings.recipe.detail.restoration.texture.fine = if choice == 0 { 0. } else { 1. };
            let mut artifacts = engine
                .render_artifacts(
                    &source,
                    &settings,
                    &["reconstruction.rgb"],
                    &mut Profile::default(),
                )
                .unwrap();
            let crate::inspection::Content::Image(image) = artifacts.remove(0).content else {
                panic!("expected an image")
            };
            let bytes = engine.gpu.readback(&image.buffer).unwrap();
            let samples = bytemuck::cast_slice::<u8, f32>(&bytes);
            assert!(
                samples.iter().all(|v| v.is_finite()),
                "{file}, choice {choice}"
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn color_pick_uses_cropped_rotated_guide_coordinates_and_small_readback() {
    let engine = Engine::test_executor();
    let pixels: Vec<f32> = (0..12)
        .flat_map(|y| {
            (0..16).flat_map(move |x| match (x < 8, y < 6) {
                (true, true) => [1., 0.1, 0.1],
                (false, true) => [0.1, 1., 0.1],
                (true, false) => [0.1, 0.1, 1.],
                (false, false) => [1., 0.6, 0.1],
            })
        })
        .collect();
    let mut guide = image(&engine, &pixels);
    guide.description.extent = [16, 12];
    guide.description.space = Space::LinearRgb(ColorSpace::Srgb);
    guide.description.linear_white = 1;
    guide.view = View {
        sampling: None,
        crop: [2, 2, 14, 10],
        rotation: 0,
        extent: [12, 8],
    };
    let corners = [[0.25, 0.25], [0.75, 0.25], [0.25, 0.75], [0.75, 0.75]];
    let expected = corners.map(|uv| engine.pick_color_range(&guide, uv).unwrap());
    assert_ne!(expected[0], expected[1]);
    for (rotation, indices) in [
        (0, [0, 1, 2, 3]),
        (90, [2, 0, 3, 1]),
        (180, [3, 2, 1, 0]),
        (270, [1, 3, 0, 2]),
    ] {
        guide.view.rotation = rotation;
        guide.view.extent = if rotation % 180 == 0 {
            [12, 8]
        } else {
            [8, 12]
        };
        for (uv, index) in corners.into_iter().zip(indices) {
            let before = engine.gpu_activity();
            assert_eq!(
                engine.pick_color_range(&guide, uv).unwrap(),
                expected[index]
            );
            assert_eq!(engine.gpu_activity().since(before).readback_bytes, 48);
        }
    }
    assert!(engine.pick_color_range(&guide, [-0.1, 0.5]).is_err());
    assert!(engine.pick_color_range(&guide, [f32::NAN, 0.5]).is_err());
}

/// Each camera renders every choice it offers, and a choice another camera
/// names but it does not offer is kept out before rendering.
#[test]
#[ignore = "gpu originals"]
fn every_offered_choice_renders_and_another_cameras_is_kept_out() {
    let directory = crate::test_originals();
    let sources = ["blue-parking-sign", "sd-quattro", "sd14"]
        .map(|name| crate::source::Source::open(directory.join(format!("{name}.x3f"))).unwrap());
    let named = |id: &str| -> std::collections::BTreeSet<String> {
        sources
            .iter()
            .flat_map(|source| controls::camera_options(id, &source.metadata.record))
            .map(str::to_owned)
            .collect()
    };
    let engine = Engine::test_executor();
    for source in &sources {
        let record = &source.metadata.record;
        let camera = camera_settings(record, Some(Rendering::Color)).unwrap();
        let scale = Scale::new(8).unwrap();
        let mut rendered = Vec::new();
        for id in ["/white_balance", "/color_mode"] {
            for option in named(id) {
                let entries = [(id.to_owned(), serde_json::json!(option))].into();
                let (settings, skipped) = controls::apply(&entries, &camera, record);
                let offered = controls::camera_options(id, record).contains(&option.as_str());
                assert_eq!(skipped.is_empty(), offered, "{:?} {option}", record.family);
                if rendered.contains(&settings) {
                    continue;
                }
                let mut request = settings.clone().into_request();
                request.parameters.working_scale = scale;
                if let Err(error) = engine.render(source, &request, &mut Profile::default()) {
                    panic!("{:?} {option}: {error}", record.family);
                }
                rendered.push(settings);
            }
        }
    }
}
