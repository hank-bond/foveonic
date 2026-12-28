//! Checks Classic calibration and color preparation from metadata.

use super::*;

#[test]
fn inverse_preserves_nondiagonal_camera_matrix() {
    let matrix = [0.7, 0.1, 0.2, 0.2, 0.8, 0.1, 0.1, 0.2, 0.9];
    let product = multiply(matrix, inverse(matrix).unwrap());
    for (i, v) in product.iter().enumerate() {
        assert!((v - if i / 3 == i % 3 { 1. } else { 0. }).abs() < 1e-12);
    }
    assert!(inverse([0.; 9]).is_err());
}

#[test]
#[ignore = "originals"]
fn calibration_preparation_defers_color_metadata() {
    let source = crate::source::Source::open(crate::test_originals().join("dp1s.x3f")).unwrap();
    let original = prepare(&source.metadata, "Sunlight").unwrap();
    let mut metadata = (*source.metadata).clone();
    metadata.calibration.lists.remove("ColorModeCompensations");
    metadata
        .calibration
        .lists
        .remove("ColorModeContrastCompensations");
    metadata
        .calibration
        .matrices
        .get_mut("ColorDQCamRGB")
        .unwrap()
        .values
        .truncate(1);
    let without_appearance = prepare(&metadata, "Sunlight").unwrap();
    assert_eq!(
        bytemuck::bytes_of(&original.correction.params),
        bytemuck::bytes_of(&without_appearance.correction.params)
    );
    assert_eq!(
        original.correction.knots,
        without_appearance.correction.knots
    );
    for mode in ["", "unavailable"] {
        assert!(prepare_color(&metadata, &without_appearance.color, mode).is_err());
    }
    assert!(
        prepare_color(&metadata, &without_appearance.color, "Standard").is_err(),
        "malformed color noise must be validated at the color stage"
    );
}

#[test]
fn kept_sensor_origin_and_rotation_define_visible_extent() {
    use crate::source::{Matrix, MatrixEncoding, Metadata};
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [2304, 1531],
        Default::default(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [
            ("KeepImageArea", [0., 4., 2303., 1534.]),
            ("ActiveImageArea", [18., 12., 2285., 1523.]),
        ]
        .into_iter()
        .map(|(name, values)| {
            (
                name.into(),
                Matrix {
                    encoding: MatrixEncoding::Int32,
                    representation: "native",
                    dimensions: vec![4],
                    values: values.to_vec(),
                },
            )
        })
        .collect(),
        ..Default::default()
    })
    .reread(None)
    .unwrap();
    let output = geometry(&metadata).unwrap();
    assert_eq!(output.crop, [18, 8, 2286, 1520]);
    assert_eq!(&output.output[..2], &[2268, 1512]);
    metadata.record.extent.orientation = 90;
    assert_eq!(&geometry(&metadata).unwrap().output[..2], &[1512, 2268]);
    metadata = metadata.reread(Some([1512, 1008])).unwrap();
    let output = geometry(&metadata).unwrap();
    assert_eq!(output.crop, [18, 8, 2286, 1520]);
    assert_eq!(&output.output[..2], &[1008, 1512]);
    metadata
        .calibration
        .matrices
        .get_mut("ActiveImageArea")
        .unwrap()
        .values[3] = 1540.;
    assert!(metadata.reread(None).is_err());
}

#[test]
fn sd10_matched_green_filter_is_reduced_before_quadratic_fallback() {
    use crate::source::{Matrix, MatrixEncoding};
    let matrix = |values: Vec<f64>| Matrix {
        encoding: MatrixEncoding::Float32,
        representation: "native",
        dimensions: vec![values.len()],
        values,
    };
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [2304, 1531],
        [("CAMMODEL".into(), "SIGMA SD10".into())].into(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [("ColumnFilter".into(), matrix(vec![0.8]))].into(),
        ..Default::default()
    });
    let expected = [0.8, 0.8 * 0.94, 0.8];
    assert_eq!(
        prepare_column_filters(&metadata).unwrap(),
        (expected, expected)
    );
    metadata
        .calibration
        .matrices
        .insert("ColumnFilterRGB".into(), matrix(vec![0.8, 0.7, 0.6]));
    assert_eq!(
        prepare_column_filters(&metadata).unwrap(),
        ([0.8, 0.7, 0.6], [0.8, 0.7, 0.6])
    );
    metadata
        .calibration
        .matrices
        .insert("ColumnFilterRGB".into(), matrix(vec![0.8; 3]));
    metadata
        .calibration
        .matrices
        .insert("ColumnFilterSquareRGB".into(), matrix(vec![0.1; 3]));
    assert_eq!(
        prepare_column_filters(&metadata).unwrap(),
        (expected, [0.1; 3])
    );
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA SD9".into());
    assert_eq!(
        prepare_column_filters(&metadata).unwrap(),
        ([0.8; 3], [0.1; 3])
    );
}

#[test]
fn repair_keeps_the_record_order_and_origin_after_the_exposure_cutoff() {
    use crate::graph::contract::NodeIdentity;
    use crate::source::{Matrix, MatrixEncoding};

    let mut metadata = synthetic_metadata();
    for (name, values) in [
        ("KeepImageArea", vec![2., 4., 33., 35.]),
        ("BadPixels", vec![33., 27., 14.]),
        ("BPBadness", vec![83., 79., 80.]),
        ("CaptureShutter", vec![6_000_000.]),
    ] {
        metadata.calibration.matrices.insert(
            name.into(),
            Matrix {
                encoding: MatrixEncoding::Int32,
                representation: "native",
                dimensions: vec![values.len()],
                values,
            },
        );
    }
    // At six seconds the default cutoff is 79. Equality is excluded.
    let prepared = prepare_signed_repair(&metadata).unwrap();
    let expected = signed_repair::Defects::new([32, 32], [-2, -4], vec![33, 14]).unwrap();
    assert_eq!(
        prepared.node_key("repair.layers"),
        expected.node_key("repair.layers")
    );
    for (origin, records) in [([0, -4], vec![33, 14]), ([-2, -4], vec![14, 33])] {
        let changed = signed_repair::Defects::new([32, 32], origin, records).unwrap();
        assert_ne!(
            prepared.node_key("repair.layers"),
            changed.node_key("repair.layers")
        );
    }
}

#[test]
fn despeckle_compares_recorded_exposure_in_microseconds() {
    use crate::recipe::NodeParameters;
    use crate::source::{Matrix, MatrixEncoding};
    for (model, units) in [
        ("SIGMA SD9", 1.),
        ("SIGMA SD10", 1.),
        ("SIGMA SD14", 1_000_000.),
    ] {
        for (seconds, old) in [(0.15, false), (0.2, true)] {
            let mut metadata = Metadata::synthetic(
                crate::source::ProcessingFamily::from_camera_model(model).unwrap(),
                [16, 16],
                [("CAMMODEL".into(), model.into())].into(),
            )
            .calibrated(crate::source::Calibration {
                matrices: [(
                    "CaptureShutter".into(),
                    Matrix {
                        dimensions: vec![1],
                        representation: "native",
                        values: vec![seconds * units],
                        encoding: MatrixEncoding::Float32,
                    },
                )]
                .into(),
                ..Default::default()
            });
            let expected = signed_repair::Despeckle::new([16, 16], old);
            assert!(
                prepare_despeckle(&metadata).unwrap().parameter_key() == expected.parameter_key(),
                "{model} {seconds}"
            );
            // Stage2's recorded request exposure takes precedence over capture metadata.
            metadata
                .record
                .properties
                .insert("EXPTIME".into(), "250000".into());
            assert!(
                prepare_despeckle(&metadata).unwrap().parameter_key()
                    == signed_repair::Despeckle::new([16, 16], true).parameter_key()
            );
        }
    }
}

#[test]
fn direct_matrix_preserves_gain_without_reconstruction() {
    let camera = [0.3, 0.6, 0.3, 0.3, 0.6, 0.3, 0.3, 0.6, 0.3];
    let (unit, green) = transform(32, 32, camera, [4.; 3], 1., MatrixScale::UnitGreen).unwrap();
    let (direct, direct_green) =
        transform(32, 32, camera, [4.; 3], 1., MatrixScale::PreserveGain).unwrap();
    assert_eq!(
        unit.output_scale,
        crate::nodes::sensor::fixed_point::CodeScale::Normalized
    );
    assert_eq!(
        direct.output_scale,
        crate::nodes::sensor::fixed_point::CodeScale::Ready
    );
    assert_eq!(green, direct_green);
    assert_eq!(unit.tables, direct.tables);
    let sum = |p: &Transform| p.params.matrix[1][..3].iter().sum::<i32>() as f32 / Q14_SCALE as f32;
    assert!((sum(&unit) - 1.).abs() < 0.0002);
    assert!((sum(&direct) - green).abs() < 0.0002);
    let (digital, _) = transform(32, 32, camera, [4.; 3], 2., MatrixScale::PreserveGain).unwrap();
    let value = digital.params.matrix[1][..3].iter().sum::<i32>() as f32
        / (1u32 << digital.params.source[3]) as f32;
    assert!((value - green * 2.).abs() < 0.0004);
}

#[test]
fn disabled_fir_keeps_native_coefficients_and_marks_direct_output() {
    use crate::{
        nodes::sensor::fixed_point::CodeScale,
        source::{Matrix, MatrixEncoding},
    };
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [32, 32],
        Default::default(),
    );
    let input = ColorInput {
        monochrome: false,
        camera: [0.7, 0.1, 0.2, 0.2, 0.8, 0.1, 0.1, 0.2, 0.9],
        final_gain: [1.; 3],
        relative_gain: [1.; 3],
        ratio: 1.,
        digital_gain: 1.,
        extent: [32, 32],
        statistics_factor: 1.,
        alternate_matrix: None,
    };
    let reconstructed = prepare_unselected_color(&metadata, &input).unwrap();
    metadata.calibration.matrices.insert(
        "FIR_DisableStep".into(),
        Matrix {
            encoding: MatrixEncoding::Int32,
            representation: "native",
            dimensions: vec![1],
            values: vec![1.],
        },
    );
    let direct = prepare_unselected_color(&metadata, &input).unwrap();
    assert_eq!(reconstructed.transform.output_scale, CodeScale::Normalized);
    assert_eq!(direct.transform.output_scale, CodeScale::Ready);
    assert_eq!(
        direct.transform.params.matrix,
        reconstructed.transform.params.matrix
    );
    assert_eq!(direct.transform.tables, reconstructed.transform.tables);
    let settings = RenderRequest::new("Sunlight", "Standard");
    assert!(!super::super::route::Route::new(&metadata, &settings)
        .restore_gain()
        .unwrap());
}

#[test]
fn monochrome_fallback_builds_rank_one_flash_mixture() {
    use crate::source::{Matrix, MatrixEncoding};
    let flash = [0.7, 0.1, 0.2, 0.2, 0.8, 0.1, 0.1, 0.2, 0.9];
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [32, 32],
        Default::default(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [(
            "CamToXYZ_Flash".into(),
            Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "native",
                dimensions: vec![3, 3],
                values: flash.to_vec(),
            },
        )]
        .into(),
        ..Default::default()
    });
    let camera = monochrome_camera(&metadata).unwrap();
    assert_eq!(&camera[..3], &camera[3..6]);
    assert_eq!(&camera[..3], &camera[6..]);
    assert_eq!(camera[0], camera[2]);
    assert_eq!(camera[1], camera[0] * 2.);
    let white = response(flash).unwrap();
    let maximum = white.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let expected = flash
        .iter()
        .enumerate()
        .map(|(i, v)| v * white[i % 3] / maximum)
        .sum::<f64>()
        / 9.;
    assert!((camera[0] - expected).abs() < 1e-15);
}

#[test]
fn monochrome_chroma_keeps_only_doubled_small_support() {
    use crate::graph::contract::NodeIdentity;
    use crate::source::{Matrix, MatrixEncoding};
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [32, 32],
        [("ISO".into(), "100".into())].into(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [
            ("CCMatrix_Flag", vec![1.]),
            ("ChromaBlur", vec![1.]),
            ("ChromaDQ", vec![4.; 3]),
        ]
        .into_iter()
        .map(|(name, values)| {
            (
                name.into(),
                Matrix {
                    encoding: MatrixEncoding::Float32,
                    representation: "native",
                    dimensions: vec![values.len()],
                    values,
                },
            )
        })
        .collect(),
        ..Default::default()
    });
    let color = prepare_chroma(&metadata, [1.; 3], false, crate::render::Scale::NATIVE).unwrap();
    let mono = prepare_chroma(&metadata, [1.; 3], true, crate::render::Scale::NATIVE).unwrap();
    assert_eq!(color.len(), 2);
    assert_eq!(mono.len(), 1);
    let expected =
        chroma::Tapered::new([32, 32], [16.; 3], [0.8; 3], 0, 3, Support::Binomial3).unwrap();
    assert_eq!(mono[0].node_key(""), expected.node_key(""));
    let mut recursive_metadata = metadata.clone();
    recursive_metadata
        .calibration
        .matrices
        .get_mut("ChromaBlur")
        .unwrap()
        .values[0] = 101.;
    for level in 0..32 {
        let scale = crate::render::Scale::new(1 << level).unwrap();
        let std = f64::from(crate::nodes::sensor::pool::independent_noise_std(scale));
        let mono = prepare_chroma(&metadata, [1.; 3], true, scale).unwrap();
        let expected =
            chroma::Tapered::new([32, 32], [16. * std; 3], [0.8; 3], 0, 3, Support::Binomial3)
                .unwrap();
        assert_eq!(
            mono[0].node_key(""),
            expected.node_key(""),
            "mono amplitude at divisor{}",
            scale.divisor()
        );
        let recursive = prepare_recursive_chroma(&recursive_metadata, [1.; 3], scale).unwrap();
        let expected =
            chroma::Recursive::new([32, 32], [(2_f64 / 3.) * 4. * 0.5 * std; 3], [0.8; 3], 0, 3)
                .unwrap();
        assert_eq!(
            recursive.node_key(""),
            expected.node_key(""),
            "recursive amplitude at divisor{}",
            scale.divisor()
        );
    }
}

fn synthetic_metadata() -> Metadata {
    use crate::source::{Matrix, MatrixEncoding, PropertyList};
    Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [32, 32],
        [("ISO".into(), "100".into())].into(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [(
            "VividContrast".into(),
            Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "native",
                dimensions: vec![1],
                values: vec![f64::from(0.3_f32)],
            },
        )]
        .into(),
        lists: [(
            "ColorModeContrastCompensations".into(),
            PropertyList::new(vec![("Vivid".into(), "VividContrast".into())]).unwrap(),
        )]
        .into(),
        ..Default::default()
    })
}

#[test]
fn selected_mode_contrast_uses_shared_photographic_response() {
    let metadata = synthetic_metadata();
    for rendering in [
        crate::render::Rendering::Color,
        crate::render::Rendering::Monochrome,
    ] {
        let mut settings = RenderRequest::new("Sunlight", "Vivid");
        settings.recipe.detail.sharpening.camera_amount = Some(1.);
        settings.recipe.rendering = rendering;
        let selected = appearance::prepare_photographic(&metadata, &settings).unwrap();
        settings.recipe.color_mode = "Standard".into();
        settings.recipe.tone.contrast = f64::from(0.3_f32);
        let adjusted = appearance::prepare_photographic(&metadata, &settings).unwrap();
        assert_eq!(selected, adjusted);
    }
}

#[test]
#[ignore = "gpu"]
fn adaptive_basis_is_one_entry_per_photo_whatever_the_sharpening() {
    let metadata = std::sync::Arc::new(synthetic_metadata());
    let engine = crate::render::Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Vivid");
    settings.recipe.detail.sharpening.camera_amount = Some(0.5);
    let basis = cached_adaptive_basis(&engine, &metadata, &settings).unwrap();
    let bytes = engine.cached_preparation_bytes();
    settings.recipe.detail.sharpening.camera_amount = Some(1.5);
    settings.recipe.exposure = 0.5;
    settings.recipe.tone.contrast = 0.3;
    let again = cached_adaptive_basis(&engine, &metadata, &settings).unwrap();
    assert!(basis.shares_storage(&again));
    assert_eq!(engine.cached_preparation_bytes(), bytes);
    // The basis is the response it samples.
    settings.recipe.exposure = 0.;
    settings.recipe.tone = Default::default();
    let response = appearance::prepare_photographic(&metadata, &settings).unwrap();
    let unit = crate::nodes::finish::signed_response::SIGNAL_CODE_UNIT;
    let expected = crate::render::recipes::linear_edits::response_curve(|code| {
        response.evaluate_linear([code / unit; 3])[1]
    });
    assert_eq!(&*basis, expected.as_slice());
}

#[test]
#[ignore = "gpu"]
fn sharpening_reuses_the_prepared_linear_response() {
    let metadata = std::sync::Arc::new(synthetic_metadata());
    let engine = crate::render::Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Vivid");
    settings.recipe.detail.sharpening.camera_amount = Some(0.5);
    let a = appearance::cached_photographic(&engine, &metadata, &settings).unwrap();
    let before = engine.cached_preparation_bytes();
    settings.recipe.detail.sharpening.camera_amount = Some(1.5);
    let b = appearance::cached_photographic(&engine, &metadata, &settings).unwrap();
    assert_eq!(engine.cached_preparation_bytes(), before);
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    settings.recipe.exposure = 0.3;
    let c = appearance::cached_photographic(&engine, &metadata, &settings).unwrap();
    assert_ne!(b.evaluate_linear([0.18; 3]), c.evaluate_linear([0.18; 3]));
}

#[test]
#[ignore = "gpu originals"]
fn sd9_fused_response_accepts_maximum_camera_sharpening() {
    let source = crate::source::Source::open(crate::test_originals().join("sd9.x3f")).unwrap();
    let mut settings = crate::render::RenderRequest::new("Sunlight", "Standard");
    settings.recipe.noise.enabled = true;
    settings.recipe.detail.sharpening.camera_amount = Some(4.);
    settings.validate_values().unwrap();
    settings.validate_for_camera(&source.metadata).unwrap();
    let engine = crate::render::Engine::test_executor();
    let result = super::super::compose(
        &engine,
        super::super::RecipeInput::Original(&source),
        &settings,
        &["final"],
        &mut crate::profile::Profile::default(),
        &mut crate::interactive::Execution::default(),
        false,
    );
    result.expect("fused response accepts maximum sharpening");
}
