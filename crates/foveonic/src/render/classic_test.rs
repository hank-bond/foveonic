//! Exercises complete Classic originals through inspection, retained sessions, and common TIFF export.

use super::*;
use crate::{inspection::Content, source::Source};

#[test]
#[ignore = "gpu originals"]
fn classic_original_inspection_session_and_tiff() {
    let source = Source::open(crate::test_originals().join("sd9.x3f")).unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.reconstruction = Some(Default::default());
    settings.parameters.tiff_color_space = Some(TiffColorSpace::Srgb);
    // The recovered neutral request adds one unit of signed root-space detail.
    settings.recipe.sharpen_amount = Some(1.);
    let engine = Engine::test_executor();
    let mut profile = Profile::default();
    let names = [
        "calibration.layers",
        "repair.layers",
        "highlight.layers",
        "despeckle.layers",
        "chroma.small-layers",
        "chroma.layers",
        "color.codes",
        "color.corrected-layers",
        "reconstruction.codes",
        "root.rgb",
        "detail.signal",
        "final",
    ];
    let artifacts = engine
        .render_artifacts(&source, &settings, &names, &mut profile)
        .unwrap();
    assert_eq!(artifacts.len(), names.len());
    for artifact in &artifacts {
        let Content::Image(image) = &artifact.content else {
            panic!("expected image")
        };
        let data = engine.readback_image(image).unwrap();
        let pixels = bytemuck::cast_slice::<u8, f32>(&data);
        assert!(
            pixels.iter().all(|v| v.is_finite()),
            "{} contains nonfinite pixels",
            artifact.name
        );
    }
    drop(artifacts);
    let mut session = NativePhoto::new(source);
    let first = engine
        .render_native_photo(&mut session, &settings, &["final"], || false, &mut profile)
        .unwrap()
        .unwrap()
        .pop()
        .unwrap();
    let Content::Image(first) = first.content else {
        panic!("expected image")
    };
    let first_bytes = engine.readback_image(&first).unwrap();
    let activity = engine.gpu_activity();
    settings.recipe.exposure = 0.5;
    let second = engine
        .render_native_photo(&mut session, &settings, &["final"], || false, &mut profile)
        .unwrap()
        .unwrap()
        .pop()
        .unwrap();
    let Content::Image(second) = second.content else {
        panic!("expected image")
    };
    assert_ne!(first_bytes, engine.readback_image(&second).unwrap());
    assert_eq!(first_bytes, engine.readback_image(&first).unwrap());
    assert!(
        engine.gpu_activity().upload_bytes - activity.upload_bytes < 10_000_000,
        "tone edit reuploaded original or reconstruction data"
    );
    let path = std::env::temp_dir().join(format!(
        "foveonic-classic-{}-{}.tiff",
        std::process::id(),
        SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    engine.write_tiff(&first, &path, &mut profile).unwrap();
    let mut tiff =
        tiff::decoder::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
            .unwrap();
    assert_eq!(
        tiff.dimensions().unwrap(),
        (first.view.extent[0], first.view.extent[1])
    );
    assert!(engine.write_tiff(&first, &path, &mut profile).is_err());
    std::fs::remove_file(path).unwrap();
}

use web_time::SystemTime;

#[test]
#[ignore = "gpu originals"]
fn classic_calibration_inspection_defers_color_selection() {
    let mut source = Source::open(crate::test_originals().join("dp1s.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut profile = Profile::default();
    // As Shot names the recorded mode; only the final image needs a usable one.
    for (mode, final_renders) in [(crate::render::AS_SHOT, true), ("unavailable", false)] {
        let settings = RenderRequest::new("Sunlight", mode);
        let artifacts = engine
            .render_artifacts(&source, &settings, &["calibration.layers"], &mut profile)
            .unwrap();
        assert_eq!(artifacts.len(), 1);
        assert_eq!(
            engine
                .render_artifacts(&source, &settings, &["final"], &mut profile)
                .is_ok(),
            final_renders,
            "{mode}"
        );
    }
    let metadata = std::sync::Arc::make_mut(&mut source.metadata);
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
    metadata.redescribe();
    for mode in ["", "unavailable", "Standard"] {
        let settings = RenderRequest::new("Sunlight", mode);
        let artifacts = engine
            .render_artifacts(&source, &settings, &["calibration.layers"], &mut profile)
            .unwrap();
        assert_eq!(artifacts.len(), 1);
        assert!(engine
            .render_artifacts(&source, &settings, &["final"], &mut profile)
            .is_err());
    }
}

#[test]
#[ignore = "gpu originals"]
fn classic_gain_inspection_stops_before_root_detail() {
    use crate::source::{Matrix, MatrixEncoding};

    let mut source = Source::open(crate::test_originals().join("sd9.x3f")).unwrap();
    // Only RootDetail reads this scalar. The gain must remain inspectable.
    let metadata = std::sync::Arc::make_mut(&mut source.metadata);
    metadata.calibration.matrices.insert(
        "GreenWeight".into(),
        Matrix {
            encoding: MatrixEncoding::Float32,
            representation: "native",
            dimensions: vec![2],
            values: vec![0., 1.],
        },
    );
    metadata.redescribe();
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.reconstruction = None;
    for divisor in [1, 4] {
        settings.parameters.working_scale = Scale::new(divisor).unwrap();
        let gained = engine
            .render_artifacts(
                &source,
                &settings,
                &["color.codes", "color.gained-codes"],
                &mut Profile::default(),
            )
            .unwrap();
        let codes = gained[0].content.image().unwrap();
        let output = gained[1].content.image().unwrap();
        assert_eq!(gained[1].name, "color.gained-codes");
        assert_eq!(output.description().extent, codes.description().extent);
        assert_eq!(
            output.settings().parameters.working_scale,
            settings.parameters.working_scale
        );
    }
    settings.parameters.working_scale = Scale::NATIVE;
    let error = engine
        .render_artifacts(&source, &settings, &["root.rgb"], &mut Profile::default())
        .err()
        .expect("expected invalid GreenWeight");
    assert!(error.to_string().contains("GreenWeight"), "{error}");
}

#[test]
#[ignore = "gpu originals"]
fn classic_low_iso_filter_toggle_preserves_photographic_and_dng_brightness() {
    let source = Source::open(crate::test_originals().join("sd9.x3f")).unwrap();
    assert!(
        source.metadata.scalar("CaptureISO").unwrap() < 400.,
        "use a low-ISO original for the fixed-point reconstruction bypass regression"
    );
    let engine = Engine::test_executor();
    let mut means = Vec::new();
    for enabled in [false, true] {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.reconstruction = enabled.then(Default::default);
        settings.recipe.sharpen_amount = Some(0.);
        let mut profile = Profile::default();
        let photograph = engine
            .render_artifacts(&source, &settings, &["final"], &mut profile)
            .unwrap();
        let Content::Image(photo) = &photograph[0].content else {
            panic!("expected image")
        };
        let dng = engine
            .render_dng_base(&source, &settings, &mut profile)
            .unwrap();
        let mean = |image: &crate::image::RenderedImage| {
            let data = engine.readback_image(image).unwrap();
            let values = bytemuck::cast_slice::<u8, f32>(&data);
            values.iter().map(|v| f64::from(*v)).sum::<f64>() / values.len() as f64
        };
        means.push([mean(photo), mean(&dng)]);
    }
    for (i, domain) in ["photographic linear RGB", "DNG linear codes"]
        .into_iter()
        .enumerate()
    {
        let stops = (means[1][i] / means[0][i]).log2();
        eprintln!(
            "{domain}: off {}, on {}, change {stops} stops",
            means[0][i], means[1][i]
        );
        // Spatial filtering can change averages slightly. It must not drop the
        // camera normalization or digital gain at either export boundary.
        assert!(
            stops.abs() < 0.1,
            "{domain} brightness changes by {stops} stops"
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn classic_monochrome_original_renders_and_ignores_color_wb() {
    let source = Source::open(crate::test_originals().join("sd9.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Auto", "Standard");
    settings.recipe.rendering = Rendering::Monochrome;
    settings.recipe.reconstruction = Some(Default::default());
    settings.recipe.sharpen_amount = Some(1.);
    settings.parameters.tiff_color_space = Some(TiffColorSpace::Srgb);
    let high_iso = source.metadata.scalar("CaptureISO").unwrap() >= 400.;
    let codes_name = if high_iso {
        "reconstruction.codes"
    } else {
        "color.codes"
    };
    let all_names = crate::inspection::output_names(
        &settings,
        source.metadata.record.family,
        Some(&source.metadata),
    );
    assert!(!all_names.contains(&"red-detail.layers"));
    assert!(!all_names.contains(&"highlight.layers"));
    assert!(!all_names.contains(&"chroma.layers"));
    assert!(!all_names.contains(&"color.gained-codes"));
    let artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &[codes_name, "final"],
            &mut Profile::default(),
        )
        .unwrap();
    let Content::Image(codes) = &artifacts[0].content else {
        panic!("expected codes")
    };
    let Content::Image(photo) = &artifacts[1].content else {
        panic!("expected photograph")
    };
    let codes = engine.readback_image(codes).unwrap();
    let photograph = engine.readback_image(photo).unwrap();
    for image in [&codes, &photograph] {
        assert!(bytemuck::cast_slice::<u8, f32>(image)
            .iter()
            .all(|x| x.is_finite()));
    }
    settings.recipe.white_balance = "Incandescent".into();
    let again = engine
        .render_artifacts(&source, &settings, &["final"], &mut Profile::default())
        .unwrap();
    let Content::Image(again) = &again[0].content else {
        panic!("expected photograph")
    };
    assert_eq!(
        photograph,
        engine.readback_image(again).unwrap(),
        "ordinary WB must be inactive"
    );
}
#[test]
#[ignore = "gpu originals"]
fn synthetic_classic_reduced_grids_preserve_declared_photograph_shape() {
    let original = crate::source::Source::open(crate::test_originals().join("sd9.x3f")).unwrap();
    let engine = Engine::test_executor();
    let exports = tempfile::tempdir().unwrap();
    let model = original.metadata.record.properties["CAMMODEL"].trim();
    let early = matches!(model, "SIGMA SD9" | "SIGMA SD10");
    assert!(early || matches!(model, "SIGMA SD14" | "SIGMA SD15"));
    for (mode, divisor, photo) in [
        ("MED", 1, if early { [1512, 1008] } else { [1776, 1184] }),
        ("LOW", 2, if early { [1134, 756] } else { [1296, 864] }),
    ] {
        let mut metadata = (*original.metadata).clone();
        metadata.record.extent.stored[0] = metadata.width().div_ceil(divisor) as u32;
        metadata.record.extent.stored[1] = metadata.height().div_ceil(2) as u32;
        for name in [
            "KeepImageArea",
            "ActiveImageArea",
            "DarkShieldTop",
            "DarkShieldBottom",
        ] {
            if let Some(matrix) = metadata.calibration.matrices.get_mut(name) {
                for (axis, value) in matrix.values.iter_mut().enumerate() {
                    *value = (*value
                        / if axis.is_multiple_of(2) {
                            divisor as f64
                        } else {
                            2.
                        })
                    .floor();
                }
            }
        }
        if let Some(matrix) = metadata.calibration.matrices.get_mut("DarkShieldColRange") {
            for value in &mut matrix.values {
                *value = (*value / divisor as f64).floor();
            }
        }
        metadata
            .record
            .properties
            .insert("RESOLUTION".into(), mode.into());
        let metadata = metadata.reread(Some(photo)).unwrap();
        let mut pixels = Vec::with_capacity(metadata.width() * metadata.height() * 3);
        for y in (0..original.metadata.height()).step_by(2) {
            for x in (0..original.metadata.width()).step_by(divisor) {
                let i = (y * original.metadata.width() + x) * 3;
                pixels.extend_from_slice(&original.samples()[i..i + 3]);
            }
        }
        let source = std::sync::Arc::new(crate::source::Source {
            metadata: std::sync::Arc::new(metadata),
            pixels: pixels.into(),
            storage: crate::source::SourceStorage::InterleavedRgb,
            camf: original.camf.clone(),
            timings: vec![],
            origin: Default::default(),
        });
        source.validate().unwrap();
        let cap = crate::render::family_of(&source.metadata).unwrap();
        let mut settings = RenderRequest::new(
            cap.default_white_balance(&source.metadata).unwrap(),
            cap.default_color_mode(&source.metadata),
        );
        for rendering in [Rendering::Color, Rendering::Monochrome] {
            settings.recipe.rendering = rendering;
            let image = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            assert_eq!(image.view().extent, source.metadata.record.extent.shown());
            let bytes = engine.readback_image(&image).unwrap();
            assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
                .iter()
                .all(|v| v.is_finite()));
            let expected = image.view().extent;
            let tiff = exports.path().join(format!("{mode}-{rendering:?}.tiff"));
            let dng = exports.path().join(format!("{mode}-{rendering:?}.dng"));
            assert_eq!(
                engine
                    .write_tiff(&image, &tiff, &mut Profile::default())
                    .unwrap(),
                expected
            );
            crate::export::write_for_test(&engine, &source, &settings, &dng).unwrap();
        }
    }
}
