//! Checks mixed-resolution sensor inspection, selective execution, and immutable retained planes.

use super::*;
use crate::{
    image::{Layout, Space},
    source::{Metadata, ProcessingFamily, Source, SourceStorage},
};

pub(super) fn source() -> Source {
    Source {
        origin: Default::default(),
        storage: SourceStorage::PackedRgbBluePhases,
        metadata: Arc::new({
            let mut metadata = Metadata::synthetic(
                crate::source::ProcessingFamily::Quattro,
                [6, 4],
                [("CAMMODEL".into(), "SIGMA dp2 Quattro".into())].into(),
            )
            .calibrated(crate::source::Calibration {
                processing_version: Some([3, 1, 2, 0]),
                ..Default::default()
            });
            metadata.record.extent.orientation = 90;
            metadata
        }),
        pixels: (0..6)
            .flat_map(|i| [2100. + i as f32, 2200., 2300., 2400., 2500., 2600.])
            .collect::<Vec<_>>()
            .into(),
        camf: vec![],
        timings: vec![],
    }
}

fn supported_source() -> Source {
    let mut source = source();
    let metadata = Arc::make_mut(&mut source.metadata);
    metadata.record.extent.stored[0] = 5888;
    metadata.record.extent.stored[1] = 3672;
    metadata.calibration.matrices.insert(
        "CAMERAID".into(),
        crate::source::Matrix {
            encoding: crate::source::MatrixEncoding::Float32,
            representation: "f64",
            dimensions: vec![1],
            values: vec![81.],
        },
    );
    source.pixels = (0..metadata.width() * metadata.height() / 4)
        .flat_map(|i| [2100. + (i % 6) as f32, 2200., 2300., 2400., 2500., 2600.])
        .collect::<Vec<_>>()
        .into();
    source
}

#[test]
fn raw_catalogue_does_not_require_calibration_fields() {
    let mut source = source();
    let m = Arc::make_mut(&mut source.metadata);
    m.calibration.processing_version = Some([4, 0, 0, 0]);
    assert_eq!(m.record.family, ProcessingFamily::Quattro);
    let settings = RenderRequest::new("", "");
    assert_eq!(
        crate::inspection::output_names(&settings, m.record.family, Some(m)),
        ["sensor.rgb", "sensor.blue"]
    );
}

#[test]
#[ignore = "gpu"]
fn planes_keep_their_extents_and_retained_siblings() {
    let engine = Engine::test_executor();
    let settings = RenderRequest::new("", "");
    let mut session = NativePhoto::new(supported_source());
    let mut retained = Vec::new();
    // Begin with a side output. Later requests must preserve earlier snapshots.
    for name in [
        "sensor.blue",
        "sensor.rgb",
        "extraction.blue",
        "extraction.rgb",
        "sensor.blue",
    ] {
        let artifacts = engine
            .render_native_photo(
                &mut session,
                &settings,
                &[name],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        let image = artifacts[0].content.image().expect("image");
        let blue = name.ends_with("blue");
        let corrected = name.starts_with("extraction.");
        let extent = if blue { [5888, 3672] } else { [2944, 1836] };
        assert_eq!(image.description().extent, extent);
        assert_eq!(
            image.description().layout,
            if blue {
                Layout::Scalar32Float
            } else {
                Layout::Rgb32Float
            }
        );
        assert_eq!(
            image.description().space,
            match (blue, corrected) {
                (false, false) => Space::SensorRgb,
                (true, false) => Space::SensorBlue,
                (false, true) => Space::CorrectedSensorRgb,
                (true, true) => Space::CorrectedSensorBlue,
            }
        );
        assert_eq!(image.view().crop, [0, 0, extent[0], extent[1]]);
        assert_eq!(image.view().extent, [extent[1], extent[0]]);
        let bytes = engine.readback_image(image).unwrap();
        let values: &[f32] = bytemuck::cast_slice(&bytes);
        assert_eq!(
            values[0],
            if blue {
                if corrected {
                    252.
                } else {
                    2300.
                }
            } else if corrected {
                52.
            } else {
                2100.
            }
        );
        let scopes = engine.scopes(image, None, &mut Profile::default()).unwrap();
        assert_eq!(scopes.channels(), if blue { 1 } else { 3 });
        assert_eq!(scopes.samples, [319, 512]);
        assert_eq!(scopes.histogram(0).iter().sum::<u32>(), 319 * 512);
        assert_eq!(scopes.outside(0), [0, 0, 0]);
        retained.push((image.clone(), bytes));
        for (prior, expected) in &retained {
            assert_eq!(&engine.readback_image(prior).unwrap(), expected);
        }
    }
    let mixed = engine
        .render_native_photo(
            &mut session,
            &settings,
            &["sensor.blue", "extraction.rgb"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(mixed.len(), 2);
    assert!(engine
        .render(session.source(), &settings, &mut Profile::default())
        .is_err());

    // Earlier requests must stop before unrelated calibration preparation.
    let mut uncalibrated = supported_source();
    Arc::make_mut(&mut uncalibrated.metadata)
        .calibration
        .matrices
        .insert(
            "RawOffset".into(),
            crate::source::Matrix {
                encoding: crate::source::MatrixEncoding::Float32,
                representation: "f64",
                dimensions: vec![1],
                values: vec![f64::NAN],
            },
        );
    assert!(engine
        .render_artifacts(
            &uncalibrated,
            &settings,
            &["sensor.rgb", "sensor.blue"],
            &mut Profile::default(),
        )
        .is_ok());
    assert!(engine
        .render_artifacts(
            &uncalibrated,
            &settings,
            &["extraction.rgb"],
            &mut Profile::default(),
        )
        .is_err());
}

#[test]
#[ignore = "gpu"]
fn phase_cell_upload_rejects_transposed_dimensions_with_the_same_byte_count() {
    use crate::graph::Graph;
    let engine = Engine::test_executor();
    let source = source();
    let mut graph = Graph::default();
    let cells = graph
        .add(
            crate::graph::boundary::SourcePhaseCells { extent: [2, 3] }.into(),
            &[],
        )
        .unwrap();
    let result = engine.run_graph(
        super::execute::Input::Source(&source),
        &graph,
        &[cells],
        &mut Profile::default(),
        &mut Default::default(),
    );
    let error = result.err().expect("transposed grid accepted");
    assert!(
        error
            .to_string()
            .contains("source storage does not match graph input"),
        "{error}"
    );
}

#[test]
#[ignore = "gpu"]
fn retained_cells_and_rgb_keep_the_color_grid_after_source_release() {
    use super::execute::Input;
    use crate::{
        graph::{DataType, Graph},
        interactive::{Cache, Execution},
        nodes::sensor::phase_extraction,
    };

    let engine = Engine::test_executor();
    for keep_cells in [true, false] {
        let source = source();
        let mut graph = Graph::default();
        let cells = graph
            .add(
                crate::graph::boundary::SourcePhaseCells { extent: [3, 2] }.into(),
                &[],
            )
            .unwrap();
        let params = phase_extraction::Params::new(3, 2).unwrap();
        let pair = graph
            .connect(params, "", |p| Ok([p.input.from(cells)]))
            .unwrap();
        let rgb = pair.id(&pair.ports.rgb).unwrap().index();
        let alias = graph
            .add(
                crate::graph::boundary::ImageAlias {
                    data: DataType::SensorRgb,
                    output: "alias",
                    dehaze_basis: None,
                }
                .into(),
                &[rgb],
            )
            .unwrap();
        let keep = if keep_cells { cells } else { rgb };
        graph.retain_for_session(keep);
        let mut cache = Cache::default();
        let mut execution = Execution {
            cache: Some(&mut cache),
            ..Default::default()
        };
        execution.plan(&graph, &[rgb]).unwrap();
        let fresh = engine
            .run_graph(
                Input::Source(&source),
                &graph,
                &[rgb],
                &mut Profile::default(),
                &mut execution,
            )
            .unwrap();
        let metadata = source.metadata.clone();
        drop(source);

        let context = Input::Metadata(&metadata);
        execution.plan(&graph, &[alias]).unwrap();
        let traversal = engine
            .start_graph(
                context,
                &graph,
                &[alias],
                &mut Profile::default(),
                &mut execution,
                None,
            )
            .unwrap();
        let plan = traversal.allocation_plan(&graph, context).unwrap();
        assert_eq!(
            plan[graph.outputs[alias].producer].input_extent,
            Some([3, 2])
        );
        drop(traversal);
        let values = engine
            .run_graph(
                context,
                &graph,
                &[alias],
                &mut Profile::default(),
                &mut execution,
            )
            .unwrap();
        assert_eq!(values[0].description.unwrap().extent, [3, 2]);
        assert_eq!(
            engine.gpu.readback(&values[0].buffer).unwrap(),
            engine.gpu.readback(&fresh[0].buffer).unwrap()
        );
        assert_eq!(
            values[0].buffer.shares_storage(&fresh[0].buffer),
            !keep_cells
        );
    }
}

/// The memory plan sizes each output as the render does. The blue plane has
/// twice the colour grid's width and height, and the nodes reading it keep it.
#[test]
#[ignore = "gpu"]
fn blue_plane_outputs_are_planned_at_their_rendered_size() {
    // Earlier renders on a shared device can teach the planner the capacity
    // of an oversized recycled buffer. Check the declared sizes on a fresh device.
    let engine = Engine::new().unwrap();
    let source = supported_source();
    let input = recipes::RecipeInput::Original(&source);
    let settings = RenderRequest::new("", "");
    let names = ["sensor.blue", "extraction.blue", "phase-gain.blue"];
    let mut planned = Vec::new();
    let mut rendered = Vec::new();
    for name in names {
        let (mut profile, mut execution) = (Profile::default(), Default::default());
        let (mut prepared, plan) = engine
            .prepare_recipe(
                input,
                &settings,
                recipes::RequestedOutputs::Photographic(&[name]),
                &mut profile,
                &mut execution,
            )
            .unwrap();
        plan.plan_regions(
            &prepared.settings,
            input,
            &mut prepared.built,
            &mut profile,
            &mut execution,
        )
        .unwrap();
        let graph = &prepared.built.graph;
        let traversal = engine
            .start_graph(
                input.context(),
                graph,
                &plan.roots,
                &mut profile,
                &mut execution,
                None,
            )
            .unwrap();
        let costs = traversal.allocation_plan(graph, input.context()).unwrap();
        let producer = graph.outputs[plan.roots[0]].producer;
        if name == "sensor.blue" {
            assert_eq!(
                costs[producer].released_bytes,
                (source.pixels.len() * size_of::<f32>()) as u64,
                "last read of the uploaded phase cells"
            );
        }
        planned.push(costs[producer].allocation.output_bytes);
        let artifacts = engine
            .render_artifacts(&source, &settings, &[name], &mut Profile::default())
            .unwrap();
        let bytes = engine.readback_image(artifacts[0].content.image().unwrap());
        rendered.push(bytes.unwrap().len() as u64);
    }
    assert_eq!(planned, rendered, "{names:?}");
}

#[test]
#[ignore = "gpu originals"]
fn original_quattro_planes_have_independent_geometry() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let settings = RenderRequest::new("", "");
    let directory = std::env::var_os("QUATTRO_RESOURCE_DIRECTORY");
    let engine = if let Some(directory) = &directory {
        Engine::test_executor()
            .with_calibration_resources(directory)
            .unwrap()
    } else {
        Engine::test_executor()
    };
    let names = crate::inspection::output_names(
        &settings,
        source.metadata.record.family,
        Some(&source.metadata),
    );
    for name in names.into_iter().filter(|name| {
        name.starts_with("sensor.") || name.starts_with("extraction.") || directory.is_some()
    }) {
        let result = engine
            .render_artifacts(&source, &settings, &[name], &mut Profile::default())
            .unwrap();
        let image = result[0].content.image().expect("image");
        let extent = source.storage_extent().map(|v| v as u32);
        assert_eq!(
            image.description().extent,
            if name.ends_with("blue") {
                extent.map(|v| v * 2)
            } else if name == "hlp.scratch" {
                [(extent[0] - 1) / 16, (extent[1] - 1) / 4]
            } else {
                extent
            }
        );
        let bytes = engine.readback_image(image).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
            .iter()
            .all(|v| v.is_finite()));
    }
}

#[test]
#[ignore = "gpu originals"]
fn complete_color_photograph_and_tiff() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    let mut session = NativePhoto::new(source);
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    let results = engine
        .render_native_photo(
            &mut session,
            &RenderRequest::new("Sunlight", "Standard"),
            &["final", "sharpen.rgb"],
            || false,
            &mut profile,
        )
        .unwrap()
        .unwrap();
    let image = results[0].content.image().expect("image");
    assert_eq!(
        image.description().space,
        Space::ToneMappedRgb(crate::color_space::ColorSpace::Srgb)
    );
    assert_eq!(image.view().rotation, 0);
    let working = results[1].content.image().expect("image");
    let area = session
        .source
        .metadata
        .fixed::<4>("ActiveImageArea")
        .unwrap();
    assert_eq!(
        working.view().crop,
        [
            area[0] as u32,
            area[1] as u32,
            area[2] as u32 + 1,
            area[3] as u32 + 1
        ]
    );
    let mut expected_extent = [
        (area[2] - area[0] + 1.) as u32,
        (area[3] - area[1] + 1.) as u32,
    ];
    if matches!(session.source.metadata.record.extent.orientation, 90 | 270) {
        expected_extent.swap(0, 1);
    }
    assert_eq!(
        image.view().crop,
        [0, 0, expected_extent[0], expected_extent[1]]
    );
    assert_eq!(
        working.view().rotation,
        session.source.metadata.record.extent.orientation
    );
    assert!(!working.description().view_baked);
    assert!(image.description().view_baked);
    let bytes = engine.readback_image(image).unwrap();
    let values: &[f32] = bytemuck::cast_slice(&bytes);
    assert!(values
        .iter()
        .all(|v| v.is_finite() && (0. ..=1.).contains(v)));
    assert!(values.iter().any(|v| *v > 0.5));
    assert!(values.iter().any(|v| *v < 0.01));
    let directory = tempfile::tempdir().unwrap();
    let extent = engine
        .write_tiff(
            image,
            &directory.path().join("photograph.tiff"),
            &mut profile,
        )
        .unwrap();
    assert_eq!(extent, expected_extent);
    eprintln!("Quattro photograph {extent:?}: GPU {:?}", profile.gpu);
}

#[test]
#[ignore = "gpu originals"]
fn photographic_edits_preserve_reconstruction_and_cached_defaults() {
    use std::hash::{Hash, Hasher};
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(source);
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.output_size = Some([678, 452]);
    let mut render = |settings: &RenderRequest| {
        let results = engine
            .render_native_photo(
                &mut session,
                settings,
                &["final", "reconstruction.rgb"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        let final_image = results[0].content.image().expect("image");
        let reconstruction = results[1].content.image().expect("image");
        assert!(final_image.description().view_baked);
        assert_eq!(final_image.view().rotation, 0);
        let bytes = engine.readback_image(reconstruction).unwrap();
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hash);
        (engine.readback_image(final_image).unwrap(), hash.finish())
    };
    let baseline = render(&settings);
    for change in 0..5 {
        let mut edited = settings.clone();
        match change {
            0 => edited.recipe.exposure = 0.3,
            1 => edited.recipe.tone.contrast = 0.5,
            2 => edited.recipe.tone.shadows = 0.5,
            3 => edited.recipe.tone.highlights = -0.5,
            _ => edited.recipe.saturation = 0.,
        }
        let result = render(&edited);
        assert_eq!(
            result.1, baseline.1,
            "photographic edit changed reconstruction"
        );
        assert_ne!(result.0, baseline.0, "photographic edit had no effect");
        let pixels: &[f32] = bytemuck::cast_slice(&result.0);
        assert!(pixels.iter().all(|v| v.is_finite()));
        if change == 4 {
            for rgb in pixels.as_chunks::<3>().0 {
                assert!((rgb[0] - rgb[1]).abs() < 0.000001);
                assert!((rgb[1] - rgb[2]).abs() < 0.000001);
            }
        }
    }
    assert_eq!(
        render(&settings),
        baseline,
        "restoring defaults changed cached output"
    );
}

#[test]
#[ignore = "gpu originals"]
fn selected_recorded_balance_keeps_identity_shading_inspectable() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let balance = source
        .metadata
        .record
        .choices
        .white_balance
        .value
        .clone()
        .unwrap();
    let settings = RenderRequest::new(balance, "Standard");
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(source);
    let results = engine
        .render_native_photo(
            &mut session,
            &settings,
            &[
                "noise.rgb",
                "shading.rgb",
                "noise.source-after",
                "shading.source-after",
            ],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    let bytes: Vec<_> = results
        .iter()
        .map(|artifact| {
            let image = artifact.content.image().expect("image");
            engine.readback_image(image).unwrap()
        })
        .collect();
    assert_eq!(bytes[0], bytes[1]);
    assert_eq!(bytes[2], bytes[3]);
}

#[test]
#[ignore = "gpu originals"]
fn every_camera_white_balance_renders_and_restores_defaults() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let balances = source.metadata.record.offers.white_balances.clone();
    assert!(!balances.is_empty());
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(source);
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.output_size = Some([339, 226]);
    let mut render = |settings: &RenderRequest| {
        let results = engine
            .render_native_photo(
                &mut session,
                settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        let image = results[0].content.image().expect("image");
        let bytes = engine.readback_image(image).unwrap();
        let values: &[f32] = bytemuck::cast_slice(&bytes);
        assert!(
            values
                .iter()
                .all(|v| v.is_finite() && (0. ..=1.).contains(v)),
            "{}",
            settings.recipe.white_balance
        );
        bytes
    };
    let baseline = render(&settings);
    for balance in balances {
        settings.recipe.white_balance = balance;
        let result = render(&settings);
        if settings.recipe.white_balance == "Shade" {
            assert_ne!(result, baseline);
        }
        eprintln!("rendered {}", settings.recipe.white_balance);
    }
    for mode in ["Vivid", "Neutral"] {
        settings.recipe.color_mode = mode.into();
        settings.recipe.white_balance = "Sunlight".into();
        assert_ne!(render(&settings), baseline);
        settings.recipe.white_balance = "Shade".into();
        render(&settings);
        eprintln!("rendered {mode} with Sunlight and Shade");
    }
    settings.recipe.color_mode = "Standard".into();
    settings.recipe.white_balance = "Sunlight".into();
    assert_eq!(render(&settings), baseline);
}

#[test]
#[ignore = "gpu originals"]
fn noise_and_smooth_crisp_keep_factory_corrections_and_exposure_independent() {
    use std::hash::{Hash, Hasher};
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(source);
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.output_size = Some([678, 452]);
    settings.recipe.set_layer_controls(
        crate::render::family(crate::source::ProcessingFamily::Quattro).default_noise_controls(),
    );
    let mut render = |settings: &RenderRequest| {
        let results = engine
            .render_native_photo(
                &mut session,
                settings,
                &["final", "highlight-restoration.rgb", "noise.rgb"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        let bytes: Vec<_> = results
            .iter()
            .map(|artifact| {
                let image = artifact.content.image().expect("image");
                engine.readback_image(image).unwrap()
            })
            .collect();
        let fingerprints: Vec<_> = bytes[1..]
            .iter()
            .map(|bytes| {
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                bytes.hash(&mut hash);
                hash.finish()
            })
            .collect();
        let values: &[f32] = bytemuck::cast_slice(&bytes[0]);
        assert!(values
            .iter()
            .all(|v| v.is_finite() && (0. ..=1.).contains(v)));
        let mean = values.iter().map(|v| f64::from(*v)).sum::<f64>() / values.len() as f64;
        (bytes[0].clone(), fingerprints, mean)
    };
    let baseline_settings = settings.clone();
    let baseline = render(&settings);
    for (luminance, color_smooth_crisp) in [(0, 0.), (2, 1.), (4, 1.)] {
        settings.recipe.set_layer_controls(crate::noise::Controls {
            luminance,
            color_smooth_crisp,
            ..crate::render::family(crate::source::ProcessingFamily::Quattro)
                .default_noise_controls()
        });
        let result = render(&settings);
        assert_eq!(
            result.1[0], baseline.1[0],
            "edit changed factory corrections"
        );
        assert_eq!(
            result.1[1], baseline.1[1],
            "photographic edit changed technical filtering"
        );
        assert_ne!(result.0, baseline.0, "edit had no photographic effect");
        let ratio = result.2 / baseline.2;
        eprintln!(
            "luma {luminance} Smooth/Crisp {color_smooth_crisp}: mean brightness ratio {ratio}"
        );
        assert!(
            (0.9..=1.1).contains(&ratio),
            "noise or Smooth/Crisp changed global brightness"
        );
    }
    for chroma in [0, 4] {
        settings.recipe.set_layer_controls(crate::noise::Controls {
            chroma,
            ..crate::render::family(crate::source::ProcessingFamily::Quattro)
                .default_noise_controls()
        });
        let result = render(&settings);
        assert_eq!(
            result.1[0], baseline.1[0],
            "chroma changed factory corrections"
        );
        assert_ne!(
            result.1[1], baseline.1[1],
            "chroma failed to change the RGB filter"
        );
        assert_ne!(result.0, baseline.0, "chroma had no photographic effect");
        assert!(
            (0.9..=1.1).contains(&(result.2 / baseline.2)),
            "chroma changed exposure"
        );
    }
    settings.recipe.set_layer_controls(
        crate::render::family(crate::source::ProcessingFamily::Quattro).default_noise_controls(),
    );
    settings.recipe.detail.sharpening.camera_amount = Some(3.);
    let sharpened = render(&settings);
    assert_eq!(
        sharpened.1, baseline.1,
        "sharpness changed sensor or noise correction"
    );
    assert_ne!(
        sharpened.0, baseline.0,
        "sharpness had no photographic effect"
    );
    settings = baseline_settings;
    assert_eq!(render(&settings), baseline);
}

#[test]
#[ignore = "gpu originals"]
fn missing_white_balance_uses_the_recorded_file_choice() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let recorded = source
        .metadata
        .record
        .choices
        .white_balance
        .value
        .clone()
        .unwrap();
    let engine = Engine::test_executor();
    let mut automatic = RenderRequest::new("", "Standard");
    automatic.parameters.output_size = Some([678, 452]);
    let mut explicit = automatic.clone();
    explicit.recipe.white_balance = recorded.clone();
    let render = |settings: &RenderRequest| {
        let artifacts = engine
            .render_artifacts(&source, settings, &["final"], &mut Profile::default())
            .unwrap();
        let image = artifacts[0].content.image().expect("image");
        engine.readback_image(image).unwrap()
    };
    assert_eq!(render(&automatic), render(&explicit));
    explicit.recipe.white_balance = "Sunlight".into();
    let manual = render(&explicit);
    assert_eq!(manual, render(&explicit));
    if recorded != "Sunlight" {
        assert_ne!(manual, render(&automatic));
    }
}

#[test]
#[ignore = "gpu"]
fn preparation_can_stop_before_later_calibration() {
    let engine = Engine::test_executor();
    let source = supported_source();
    let checks = std::cell::Cell::new(0);
    let cancel = || {
        checks.set(checks.get() + 1);
        checks.get() >= 2
    };
    let mut session = NativePhoto::new(source);
    let before = engine.gpu_activity();
    let result = engine
        .render_native_photo(
            &mut session,
            &RenderRequest::new("", ""),
            &["extraction.rgb"],
            cancel,
            &mut Profile::default(),
        )
        .expect("stop before unrelated calibration is required");
    assert!(result.is_none());
    assert_eq!(checks.get(), 2);
    assert_eq!(engine.gpu_activity().since(before).dispatches, 0);
}

#[test]
#[ignore = "gpu originals"]
fn original_fast_previews_match_fresh_renders_through_quality_and_edit_changes() {
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    for name in ["dp0-quattro", "dp2-quattro", "sd-quattro"] {
        let mut session = NativePhoto::new(Source::open(root.join(format!("{name}.x3f"))).unwrap());
        let mut full = RenderRequest::new("Sunlight", "Standard");
        let capture = family_of(&session.source().metadata)
            .unwrap()
            .recorded_noise_controls(&session.source().metadata.record)
            .unwrap();
        full.recipe.set_layer_controls(capture);
        // Full must still match the committed complete image on every source.
        let reference = engine
            .render(session.source(), &full, &mut Profile::default())
            .unwrap();
        let full_bytes = engine.readback_image(&reference).unwrap();
        if let Some(goldens) = std::env::var_os("QUATTRO_FULL_GOLDENS") {
            let path = std::path::PathBuf::from(goldens)
                .join(format!("{name}-color-baseline-floats/{name}.f32"));
            assert!(
                full_bytes == std::fs::read(path).unwrap(),
                "Full baseline {name}"
            );
        }
        let native = reference.view().extent;
        drop(reference);
        let mut retained = None;
        let mut retained_bytes = Vec::new();
        for step in 0..6 {
            full.parameters.working_scale = if step == 0 || step == 4 {
                Scale::NATIVE
            } else {
                Scale::new(2).unwrap()
            };
            full.recipe.exposure = if step == 2 || step == 4 { 0.5 } else { 0. };
            full.recipe.set_layer_controls(if step == 3 {
                crate::noise::Controls {
                    chroma: 1,
                    luminance: 4,
                    color_smooth_crisp: 0.25,
                    ..crate::render::family(crate::source::ProcessingFamily::Quattro)
                        .default_noise_controls()
                }
            } else {
                capture
            });
            let cached = engine
                .render_native_photo(
                    &mut session,
                    &full,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap()
                .pop()
                .unwrap();
            let cached = Box::new(cached.content.into_image().expect("image"));
            let fresh = engine
                .render(session.source(), &full, &mut Profile::default())
                .unwrap();
            assert!(
                engine.readback_image(&cached).unwrap() == engine.readback_image(&fresh).unwrap(),
                "cached {name} step {step}"
            );
            assert_eq!(
                cached.view().extent,
                if full.parameters.working_scale == Scale::new(2).unwrap() {
                    native.map(|v| v / 2)
                } else {
                    native
                }
            );
            if step == 1 {
                retained_bytes = engine.readback_image(&cached).unwrap();
                retained = Some(cached.clone());
            }
            if let Some(retained) = &retained {
                assert!(
                    engine.readback_image(retained).unwrap() == retained_bytes,
                    "retained {name}"
                );
            }
        }
        eprintln!(
            "{name}: Full golden, Fast cached edits, quality switches and immutable image passed"
        );
    }
}

#[test]
fn supported_preview_policy_survives_photographic_control_normalization() {
    for processing_quality in [
        crate::render::ProcessingQuality::Quality,
        crate::render::ProcessingQuality::Speed,
    ] {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.working_scale = Scale::new(2).unwrap();
        settings.parameters.processing_quality = processing_quality;
        settings.parameters.preview_region = Some([100, 120, 400, 420]);
        let expected = settings.clone();
        assert!(
            !crate::render::family(crate::source::ProcessingFamily::Quattro)
                .normalize(&mut settings.recipe)
        );
        assert_eq!(settings, expected);
        assert!(recipes::quattro::validate_photographic(&settings).is_ok());
    }
}

#[test]
#[ignore = "gpu originals"]
fn regional_quattro_processing_matches_full_crops_after_fast_overview_and_panning() {
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    use crate::render::{
        PhotographicMethod::{Reference, Universal},
        ProcessingQuality::{Quality, Speed},
    };

    for (name, quality, sharpening) in [
        ("dp0-quattro", Quality, Some(Reference)),
        ("dp2-quattro", Quality, Some(Reference)),
        ("dp2-quattro", Speed, Some(Reference)),
        ("dp2-quattro", Quality, None),
        ("dp2-quattro", Speed, None),
        ("dp2-quattro", Quality, Some(Universal)),
        ("sd-quattro", Quality, Some(Reference)),
    ] {
        let source = std::sync::Arc::new(Source::open(root.join(format!("{name}.x3f"))).unwrap());
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.processing_quality = quality;
        settings.recipe.detail.sharpening.enabled = sharpening.is_some();
        if sharpening == Some(Universal) {
            settings.recipe.detail.sharpening.method = Universal;
            settings.recipe.detail.sharpening.universal.amount = 1.;
        }
        let full = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        let [width, height] = full.view().extent;
        let bytes = engine.readback_image(&full).unwrap();
        let mut session = NativePhoto::new(source);
        settings.parameters.working_scale = Scale::new(2).unwrap();
        engine
            .render_native_photo(
                &mut session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap();
        settings.parameters.working_scale = Scale::NATIVE;
        let center = [width / 2, height / 2];
        let mut positions = vec![[0, 0], center, [width - 480, height - 320]];
        if sharpening != Some(Reference) {
            positions.splice(2..2, [[center[0] + 129, center[1] + 1], center]);
        }
        for (index, [x, y]) in positions.into_iter().enumerate() {
            settings.parameters.preview_region = Some([x, y, x + 480, y + 320]);
            let before = engine.gpu_activity();
            let mut result = engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
            let activity = engine.gpu_activity().since(before);
            if index > 0 {
                assert!(
                    activity.upload_bytes
                        < crate::gpu::sensor_upload_bytes(&session.source().pixels).unwrap(),
                    "pan uploaded the complete original again: {name}"
                );
            }
            let regional = Box::new(result.pop().unwrap().content.into_image().expect("image"));
            assert_eq!(regional.view().extent, [480, 320]);
            assert_eq!(
                regional.settings().parameters.preview_region,
                settings.parameters.preview_region
            );
            // The patch is stored on its planned rectangle and shows its crop of it.
            let stored = engine.readback_image(&regional).unwrap();
            let [left, top, ..] = regional.view().crop.map(|v| v as usize);
            let stride = regional.description().extent[0] as usize * 12;
            let actual: Vec<u8> = (top..top + 320)
                .flat_map(|row| &stored[row * stride + left * 12..][..480 * 12])
                .copied()
                .collect();
            let mut expected = Vec::with_capacity(actual.len());
            for row in y..y + 320 {
                let start = ((row * width + x) * 12) as usize;
                expected.extend_from_slice(&bytes[start..start + 480 * 12]);
            }
            let actual_float: &[f32] = bytemuck::cast_slice(&actual);
            let expected_float: &[f32] = bytemuck::cast_slice(&expected);
            let changed = actual_float
                .iter()
                .zip(expected_float)
                .filter(|(a, b)| a.to_bits() != b.to_bits())
                .count();
            let max = actual_float
                .iter()
                .zip(expected_float)
                .map(|(a, b)| (a - b).abs())
                .fold(0_f32, f32::max);
            eprintln!("{name} {x},{y}: {changed} changed components, maximum {max}");
            assert!(
                actual == expected,
                "regional Full mismatch {name} {quality:?}, sharpening {sharpening:?} at {x},{y}, maximum {max}"
            );
        }
        settings.parameters.preview_region = None;
        let mut completed = engine
            .render_native_photo(
                &mut session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        let completed = Box::new(
            completed
                .pop()
                .unwrap()
                .content
                .into_image()
                .expect("image"),
        );
        assert_eq!(completed.view().extent, [width, height]);
        assert!(
            engine.readback_image(&completed).unwrap() == bytes,
            "whole-frame continuation changed Full samples: {name}"
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn progress_observers_report_real_load_and_render_boundaries_without_changing_pixels() {
    use std::cell::RefCell;
    let loads = RefCell::new(Vec::new());
    let source =
        Source::open_with_progress(crate::test_originals().join("dp2-quattro.x3f"), |stage| {
            loads.borrow_mut().push(stage)
        })
        .unwrap();
    assert_eq!(
        *loads.borrow(),
        [
            crate::source::LoadStage::FileRead,
            crate::source::LoadStage::Decoded
        ]
    );
    let mut session = NativePhoto::new(source);
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    for (quality, exposure) in [
        (Scale::NATIVE, 0.),
        (Scale::new(2).unwrap(), 0.),
        (Scale::new(2).unwrap(), 0.5),
    ] {
        settings.parameters.working_scale = quality;
        settings.recipe.exposure = exposure;
        let stages = RefCell::new(Vec::new());
        let mut artifacts = engine
            .render_native_photo_observed(
                &mut session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
                Some(&|stage| stages.borrow_mut().push(stage)),
            )
            .unwrap()
            .unwrap();
        let observed = Box::new(
            artifacts
                .pop()
                .unwrap()
                .content
                .into_image()
                .expect("image"),
        );
        let fresh = engine
            .render(session.source(), &settings, &mut Profile::default())
            .unwrap();
        assert!(
            engine.readback_image(&observed).unwrap() == engine.readback_image(&fresh).unwrap()
        );
        let stages = stages.into_inner();
        assert_eq!(stages[0], RenderProgress::Prepared);
        let counts: Vec<_> = stages[1..]
            .iter()
            .map(|stage| {
                let RenderProgress::Stage { completed, total } = stage else {
                    panic!("unexpected preparation event")
                };
                (*completed, *total)
            })
            .collect();
        let total = counts.last().unwrap().1;
        if total == 0 {
            assert_eq!(counts, [(0, 0)]);
        } else {
            assert_eq!(counts, (1..=total).map(|i| (i, total)).collect::<Vec<_>>());
        }
        eprintln!("{quality:?} exposure={exposure}: {total} completed stages, pixels unchanged");
    }
}

/// A Quattro recipe bakes the camera orientation, so a portrait photograph's
/// grid is turned against the sensor. The colour editor's guide shares that
/// turned grid, and the edit renders.
#[test]
#[ignore = "excluded: reads dp3-quattro-iso800.x3f, which has no pinned identity or public origin"]
fn the_colour_editor_renders_a_portrait_quattro() {
    let root = crate::test_originals();
    let source = Source::open(root.join("dp3-quattro-iso800.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    crate::render::family_of(&source.metadata)
        .unwrap()
        .normalize(&mut settings.recipe);
    settings.recipe.color_editor_enabled = true;
    settings.recipe.photographic.color_editor.bands[0].lightness = 0.5;
    for scale in [
        crate::render::Scale::NATIVE,
        crate::render::Scale::new(2).unwrap(),
    ] {
        settings.parameters.working_scale = scale;
        engine
            .render(&source, &settings, &mut crate::profile::Profile::default())
            .unwrap_or_else(|error| panic!("scale {scale:?}: {error}"));
    }
}
