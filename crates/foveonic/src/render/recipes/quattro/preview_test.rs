//! Checks Quattro working grids, native correction histories and source-free preview edits.

use super::*;
use crate::{
    profile::Profile,
    render::{Rendering, Scale},
};

#[test]
#[ignore = "gpu originals"]
fn camera_sharpening_nodes_and_inspection_follow_the_effective_amount() {
    use super::super::{RecipeInput, RequestedOutputs};
    use crate::render::{camera_settings_with, Sharpening, UniversalSharpening};
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let record = &source.metadata.record;
    let engine = Engine::test_executor();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        for (amount, enabled, universal, expected) in [
            (None, true, false, 2.),
            (Some(0.), true, false, 0.),
            (Some(1.), true, false, 1.),
            (Some(2.), true, false, 2.),
            (Some(3.), true, false, 3.),
            (Some(4.), true, false, 4.),
            (Some(4.), false, false, 0.),
            (Some(4.), true, true, 0.),
            (Some(4.), false, true, 0.),
        ] {
            let entries = [
                ("/rendering".into(), serde_json::json!(rendering)),
                (
                    Sharpening::CAMERA_AMOUNT.id.into(),
                    serde_json::json!(amount),
                ),
                (Sharpening::ENABLED.id.into(), serde_json::json!(enabled)),
                (
                    Sharpening::METHOD.id.into(),
                    serde_json::json!(if universal { "universal" } else { "reference" }),
                ),
                (
                    UniversalSharpening::AMOUNT.id.into(),
                    serde_json::json!(0.75),
                ),
            ]
            .into();
            let (recipe, skipped) = camera_settings_with(&entries, record).unwrap();
            assert!(skipped.is_empty());
            let mut settings = recipe.into_request();
            settings.parameters.working_scale = Scale::new(4).unwrap();
            let (prepared, _) = engine
                .prepare_recipe(
                    RecipeInput::Original(&source),
                    &settings,
                    RequestedOutputs::Photographic(&["final"]),
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap();
            let has = |name| prepared.built.graph.outputs.iter().any(|o| o.name == name);
            assert_eq!(has("sharpen.rgb"), expected > 0.);
            assert_eq!(
                has("color-sharpen.rgb"),
                rendering == Rendering::Color && expected > 2.
            );
            let images =
                crate::inspection::image_outputs(&settings, record.family, Some(&source.metadata));
            assert_eq!(
                images.iter().any(|image| image.name == "sharpen.rgb"),
                expected > 0.
            );
            assert_eq!(has("linear.sharpen"), universal && enabled);
            assert_eq!(
                images.iter().any(|image| image.name == "linear.sharpen"),
                universal && enabled
            );
            assert_eq!(settings.recipe.detail.sharpening.camera_amount, amount);
        }
    }
}

fn preview_divisors(default: &[u32]) -> Vec<u32> {
    let Some(selected) = std::env::var("SMALL_PREVIEW_SCALES").ok() else {
        return default.to_vec();
    };
    let divisors: Vec<u32> = selected.split(',').map(|v| v.parse().unwrap()).collect();
    assert!(!divisors.is_empty());
    divisors
}

// Diagnostic-only readbacks of the actual reduced graph, not native inspection outputs.
fn extreme_graph_probe(
    engine: &Engine,
    source: &Source,
    settings: &RenderRequest,
    cache: Option<&mut crate::interactive::Cache>,
) -> crate::source::Result<()> {
    let recipe = Quattro.build(
        engine,
        super::super::RecipeInput::Original(source),
        settings,
        &["final"],
        &mut Profile::default(),
        &mut Execution::default(),
    )?;
    let execution = Execution {
        cache,
        ..Default::default()
    };
    let mut targets = Vec::new();
    let mut retained = Vec::new();
    for (id, output) in recipe.graph.outputs.iter().enumerate() {
        let name = output.cache_name();
        if let Some(value) = execution.cached(&name) {
            if value.buffer.size() <= 4 * 1024 * 1024 {
                targets.push(id);
                retained.push(Some((
                    engine.gpu.readback(&value.buffer)?,
                    execution.can_reuse(&recipe.graph, id),
                )));
            }
        } else if execution.cache.is_none()
            && recipe.graph.session_outputs.contains(&id)
            && (name.contains("sensor-rgb-grid")
                || name.contains("sensor-clipping-grid")
                || name.contains("working-grid"))
        {
            targets.push(id);
            retained.push(None);
        }
    }
    eprintln!("extreme graph probe: {} reduced checkpoints", targets.len());
    let values = engine.run_graph(
        crate::render::execute::Input::Source(source),
        &recipe.graph,
        &targets,
        &mut Profile::default(),
        &mut Execution::default(),
    )?;
    for ((id, old), fresh) in targets.into_iter().zip(retained).zip(values) {
        let name = recipe.graph.outputs[id].cache_name();
        let bytes = engine.gpu.readback(&fresh.buffer)?;
        let words: &[f32] = bytemuck::cast_slice(&bytes);
        let finite = words.iter().filter(|v| v.is_finite()).count();
        let min = words
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .fold(f32::INFINITY, f32::min);
        let max = words
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .fold(f32::NEG_INFINITY, f32::max);
        let old_bytes = old.as_ref().map(|(old, _)| old.len());
        let graph_identity_retained = old.as_ref().map(|(_, valid)| *valid);
        let changed = old.as_ref().map(|(old, _)| {
            old.iter().zip(&bytes).filter(|(a, b)| a != b).count() + old.len().abs_diff(bytes.len())
        });
        eprintln!(
            "extreme graph output {name}: type={:?} retained_bytes={old_bytes:?} fresh_bytes={} graph_identity_retained={graph_identity_retained:?} changed_bytes={changed:?} raw_f32_finite={finite}/{} raw_f32_min={min:?} raw_f32_max={max:?}",
            recipe.graph.outputs[id].data,
            bytes.len(),
            words.len()
        );
    }
    Ok(())
}

#[test]
#[ignore = "gpu originals"]
fn synthetic_low_grid_renders_without_high_blue_storage() {
    let mut source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    assert_eq!(source.storage(), SourceStorage::PackedRgbBluePhases);
    let pixels: Vec<f32> = source
        .samples()
        .as_chunks::<6>()
        .0
        .iter()
        .flat_map(|v| [v[0], v[1], ((v[2] + v[3]) + v[4] + v[5]) * 0.25])
        .collect();
    source.pixels = pixels.into();
    source.origin = Default::default();
    source.storage = SourceStorage::InterleavedRgb;
    let metadata = std::sync::Arc::make_mut(&mut source.metadata);
    metadata.record.extent.stored[0] /= 2;
    metadata.record.extent.stored[1] /= 2;
    for name in [
        "ActiveImageArea",
        "KeepImageArea",
        "DarkShieldTop",
        "DarkShieldBottom",
        "DarkShieldColRange",
    ] {
        if let Some(matrix) = metadata.calibration.matrices.get_mut(name) {
            for value in &mut matrix.values {
                *value = (*value / 2.).floor();
            }
        }
    }
    let active = metadata.fixed::<4>("ActiveImageArea").unwrap();
    *metadata = metadata
        .reread(Some([
            (active[2] - active[0] + 1.) as u32,
            (active[3] - active[1] + 1.) as u32,
        ]))
        .unwrap();
    metadata
        .record
        .properties
        .insert("RESOLUTION".into(), "LOW".into());
    source.validate().unwrap();
    let source = std::sync::Arc::new(source);
    let original = source.samples().to_vec();
    let engine = Engine::test_executor();
    let exports = tempfile::tempdir().unwrap();
    let mut settings = RenderRequest::new("Auto", "Standard");
    let mut controls = controls::default_noise_controls();
    controls.luminance = 2;
    settings.recipe.set_layer_controls(controls);
    let blue = Quattro
        .build(
            &engine,
            super::super::RecipeInput::Original(&source),
            &settings,
            &["blue-channel.codes"],
            &mut Profile::default(),
            &mut Execution::default(),
        )
        .unwrap();
    assert_eq!(blue.graph.outputs[blue.final_id].name, "blue-channel.codes");
    assert!(matches!(
        blue.graph.nodes.last().unwrap().operation,
        Operation::ExtractBlue(_)
    ));
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        settings.recipe.rendering = rendering;
        settings.recipe.noise.monochrome_luminance = 2;
        let image = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(image.view().extent, source.metadata.record.extent.shown());
        let bytes = engine.readback_image(&image).unwrap();
        let pixels: &[f32] = bytemuck::cast_slice(&bytes);
        assert!(pixels.iter().all(|v| v.is_finite()));
        assert!(pixels.iter().any(|v| *v > 0.));
        if rendering == Rendering::Color {
            for composed in [false, true] {
                let mut detail = settings.clone();
                if composed {
                    detail.recipe.crop.bounds = [0.1, 0.2, 0.9, 0.8];
                    detail.recipe.rotation.degrees = 17.;
                    detail.parameters.output_size = Some([700, 1050]);
                }
                let baseline = if composed {
                    engine
                        .render(&source, &detail, &mut Profile::default())
                        .unwrap()
                } else {
                    image.clone()
                };
                detail.parameters.preview_region = Some([32, 32, 160, 160]);
                assert!(!detail.regional_preview_available(&source.metadata));
                let whole = engine
                    .render_samples(&source, &detail, &mut Profile::default())
                    .unwrap();
                assert_eq!(whole.view(), baseline.view());
                assert_eq!(whole.params().mapping, baseline.params().mapping);
                assert_eq!(whole.settings().parameters.preview_region, None);
                assert_eq!(
                    engine.readback_image(&whole).unwrap(),
                    engine.readback_image(&baseline).unwrap()
                );
            }
        }
        for divisor in preview_divisors(&[2, 4, 8, 16, 64, 1 << 31]) {
            let mut reduced = settings.clone();
            reduced.parameters.working_scale = Scale::new(divisor).unwrap();
            reduced.parameters.preview_region = None;
            let native = source.metadata.record.extent.shown();
            let result = engine.render_samples(&source, &reduced, &mut Profile::default());
            if native.iter().any(|side| *side / 2 < divisor) {
                // No whole cell is certain to lie inside the photograph.
                if let Err(error) = &result {
                    assert!(error.to_string().contains("no whole cell"));
                    continue;
                }
            }
            let result = result.unwrap();
            assert_eq!(
                result.description().extent,
                super::super::preview_tests::reduced_extent(
                    &source.metadata,
                    reduced.parameters.working_scale
                )
            );
            let bytes = engine.readback_image(&result).unwrap();
            let pixels: &[f32] = bytemuck::cast_slice(&bytes);
            assert!(pixels.iter().all(|v| v.is_finite()));
            if !pixels.iter().any(|v| *v > 0.)
                && std::env::var_os("FOVEONIC_QUATTRO_EXTREME_PROBE").is_some()
            {
                extreme_graph_probe(&engine, &source, &reduced, None).unwrap();
            }
            assert!(
                pixels.iter().any(|v| *v > 0.),
                "{rendering:?} LOW divisor {divisor} has no positive output"
            );
        }
        let tiff = exports.path().join(format!("{rendering:?}.tiff"));
        let dng = exports.path().join(format!("{rendering:?}.dng"));
        let expected = image.view().extent;
        assert_eq!(
            engine
                .write_tiff(&image, &tiff, &mut Profile::default())
                .unwrap(),
            expected
        );
        crate::export::write_for_test(&engine, &source, &settings, &dng).unwrap();
    }
    assert_eq!(source.samples(), original);
}

#[test]
#[ignore = "gpu originals"]
fn interchangeable_native_phase_correction_precedes_reduced_reconstruction() {
    let source = Source::open(crate::test_originals().join("sd-quattro.x3f")).unwrap();
    assert!(calibration::is_interchangeable(&source.metadata));
    let engine = Engine::test_executor();
    let cap = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = cap
        .editing_defaults(&source.metadata.record, Rendering::Color)
        .unwrap()
        .into_request();
    settings.recipe.white_balance = cap.default_white_balance(&source.metadata).unwrap();
    settings.recipe.color_mode = cap.default_color_mode(&source.metadata);
    let mut expected = None;
    for quality in [Scale::NATIVE, Scale::new(2).unwrap()] {
        settings.parameters.working_scale = quality;
        let mut profile = Profile::default();
        let mut execution = Execution::default();
        let mut recipe = Quattro
            .build(
                &engine,
                super::super::RecipeInput::Original(&source),
                &settings,
                &["final"],
                &mut profile,
                &mut execution,
            )
            .unwrap();
        let phase = recipe
            .graph
            .outputs
            .iter()
            .position(|o| o.name == "phase-detection.blue")
            .expect("every grid needs native blue-plane sensor correction");
        let reconstruct = recipe
            .graph
            .nodes
            .iter()
            .find(|n| matches!(n.operation, Operation::BlueGuidedReconstruct(_)))
            .unwrap();
        // Follow the blue history specifically, so an orphan correction node
        // cannot satisfy this check while reconstruction uses uncorrected blue.
        let mut pending = vec![reconstruct.inputs[3]];
        let mut reaches_correction = false;
        while let Some(id) = pending.pop() {
            if id == phase {
                reaches_correction = true;
                break;
            }
            pending.extend(&recipe.graph.nodes[recipe.graph.outputs[id].producer].inputs);
        }
        assert!(
            reaches_correction,
            "{quality:?} must reconstruct corrected blue"
        );
        let mut artifacts = {
            let input = crate::render::recipes::RecipeInput::Original(&source);
            let plan = crate::render::artifacts::ArtifactPlan::resolve(
                input.context().extent(),
                &mut recipe,
                &["phase-detection.blue", "extraction.blue"],
                &settings,
            )
            .unwrap();
            plan.plan_regions(&settings, input, &mut recipe, &mut profile, &mut execution)
                .unwrap();
            let values = engine
                .run_graph(
                    input.context(),
                    &recipe.graph,
                    &plan.roots,
                    &mut profile,
                    &mut execution,
                )
                .unwrap();
            engine.package_artifacts(input, &settings, &recipe.graph, plan, values)
        }
        .unwrap();
        let raw = Box::new(
            artifacts
                .pop()
                .unwrap()
                .content
                .into_image()
                .expect("image"),
        );
        let corrected = Box::new(
            artifacts
                .pop()
                .unwrap()
                .content
                .into_image()
                .expect("image"),
        );
        assert_eq!(
            corrected.description().extent,
            source.metadata.record.extent.stored
        );
        let pixels = engine.readback_image(&corrected).unwrap();
        let raw = engine.readback_image(&raw).unwrap();
        assert!(pixels != raw, "fixture must exercise the sparse correction");
        if let Some(expected) = &expected {
            assert!(
                pixels == *expected,
                "{quality:?} must use exactly the Full native correction"
            );
        } else {
            expected = Some(pixels);
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn small_color_grids_preserve_native_histories_and_requested_controls() {
    let source =
        std::sync::Arc::new(Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap());
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Auto", "Standard");
    settings
        .recipe
        .set_layer_controls(controls::default_noise_controls());
    let mut native = None;
    for divisor in preview_divisors(&[1, 2, 4, 8, 16, 64, 1 << 31]) {
        let quality = Scale::new(divisor).unwrap();
        eprintln!(
            "Checking HIGH {:?} color histories and retained edits",
            quality
        );
        settings.parameters.working_scale = quality;
        let recipe = Quattro.build(
            &engine,
            super::super::RecipeInput::Original(&source),
            &settings,
            &["final"],
            &mut Profile::default(),
            &mut Execution::default(),
        );
        let photograph = source.metadata.record.extent.shown();
        if photograph.iter().any(|side| *side / 2 < divisor) {
            // No whole cell is certain to lie inside the photograph.
            if let Err(error) = &recipe {
                assert!(error.to_string().contains("no whole cell"));
                continue;
            }
        }
        let recipe = recipe.unwrap();
        let restored = recipe
            .graph
            .outputs
            .iter()
            .position(|o| o.name == "highlight-restoration.rgb")
            .unwrap();
        let blue = recipe
            .graph
            .outputs
            .iter()
            .position(|o| o.name == "blue-mismatch.blue")
            .or_else(|| {
                recipe
                    .graph
                    .outputs
                    .iter()
                    .position(|o| o.name == "luma-clusters.blue")
            })
            .unwrap();
        let mask = recipe
            .graph
            .outputs
            .iter()
            .position(|o| o.name == "highlight-restoration.mask")
            .unwrap();
        let values = engine
            .run_graph(
                crate::render::execute::Input::Source(&source),
                &recipe.graph,
                &[restored, blue, mask],
                &mut Profile::default(),
                &mut crate::interactive::Execution::default(),
            )
            .unwrap();
        let histories: Vec<_> = values
            .into_iter()
            .map(|value| engine.gpu.readback(&value.buffer).unwrap())
            .collect();
        if let Some(native) = &native {
            assert!(
                &histories == native,
                "{quality:?} must preserve native RGB, blue and highlight histories"
            );
        } else {
            native = Some(histories);
        }
        let extent = color_grid(&source.metadata, quality).unwrap().extent;
        let sector = recipe
            .graph
            .outputs
            .iter()
            .position(|o| o.name == "sector-color.rgb")
            .unwrap();
        let resolved = recipe.graph.extents(source.metadata.record.extent.stored)[sector];
        assert_eq!(resolved, extent);
        let bytes = recipe.graph.outputs[sector].data.byte_len(resolved);
        assert_eq!(
            bytes,
            Some(u64::from(extent[0]) * u64::from(extent[1]) * 12)
        );
        if quality == Scale::NATIVE {
            continue;
        }
        let blue_extent = output_grid(&source.metadata, quality).unwrap().extent;
        let pools: Vec<_> = recipe
            .graph
            .nodes
            .iter()
            .filter_map(|node| {
                if let Operation::PoolSignal(p) = &node.operation {
                    Some(p.grid())
                } else {
                    None
                }
            })
            .collect();
        let same_size = same_resolution(&source.metadata, quality);
        assert_eq!(
            pools.len(),
            if quality.divisor() >= 4 {
                1
            } else {
                2 + usize::from(!same_size) + usize::from(tiger::supported(&source.metadata))
            }
        );
        assert_eq!(pools[0].output_extent(), extent);
        if same_size {
            assert_eq!(extent, blue_extent);
            if quality.divisor() < 4 {
                assert_eq!(pools[1].output_extent(), extent);
            }
        } else {
            assert_eq!(pools[1].output_extent(), blue_extent);
            assert_eq!(pools[2].output_extent(), extent);
        }
        assert!(pools.iter().all(|pool| pool.working_scale() == quality));
        for node in &recipe.graph.nodes {
            match &node.operation {
                Operation::TwoScaleNoise(p) => assert_eq!(p.extent(), extent),
                Operation::RawColorBlend(p) => assert_eq!(p.extent(), extent),
                Operation::BlueGuidedReconstruct(p) => {
                    assert_eq!(p.extent(), extent);
                    assert_eq!(p.blue_extent(), blue_extent);
                    assert_eq!(p.output_extent(), blue_extent);
                    assert_eq!(p.doubles_output(), !same_size);
                }
                _ => {}
            }
        }
        let image = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(image.settings().parameters.working_scale, quality);
        assert_eq!(image.source_metadata().width(), source.metadata.width());
        assert_eq!(image.source_metadata().height(), source.metadata.height());
        assert_eq!(
            image.description().extent,
            super::super::preview_tests::reduced_extent(&source.metadata, quality)
        );
        assert_eq!(image.view().extent, image.description().extent);
        let bytes = engine.readback_image(&image).unwrap();
        let pixels: &[f32] = bytemuck::cast_slice(&bytes);
        assert!(pixels.iter().all(|v| v.is_finite()));
        if !pixels.iter().any(|v| *v > 0.)
            && std::env::var_os("FOVEONIC_QUATTRO_EXTREME_PROBE").is_some()
        {
            extreme_graph_probe(&engine, &source, &settings, None).unwrap();
        }
        assert!(pixels.iter().any(|v| *v > 0.));
        let mut edited = settings.clone();
        edited.recipe.noise.chroma = 4;
        edited.recipe.noise.color_luminance = 4;
        edited.recipe.detail.restoration.color_smooth_crisp = 0.;
        edited.recipe.exposure = 0.25;
        let mut session = crate::interactive::NativePhoto::new(source.clone());
        let warm = engine
            .render_native_photo(
                &mut session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap()
            .pop()
            .unwrap();
        let warm = Box::new(warm.content.into_image().expect("image"));
        assert!(engine.readback_image(&warm).unwrap() == bytes);
        let warm = engine
            .render_native_photo(
                &mut session,
                &edited,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap()
            .pop()
            .unwrap();
        let warm = Box::new(warm.content.into_image().expect("image"));
        let fresh = engine
            .render(&source, &edited, &mut Profile::default())
            .unwrap();
        let edited_bytes = engine.readback_image(&fresh).unwrap();
        let retained_bytes = engine.readback_image(&warm).unwrap();
        let difference = bytemuck::cast_slice::<u8, f32>(&retained_bytes)
            .iter()
            .zip(bytemuck::cast_slice::<u8, f32>(&edited_bytes))
            .map(|(a, b)| (a - b).abs())
            .fold(0_f32, f32::max);
        if retained_bytes != edited_bytes
            && std::env::var_os("FOVEONIC_QUATTRO_EXTREME_PROBE").is_some()
        {
            extreme_graph_probe(&engine, &source, &edited, Some(&mut session.cache)).unwrap();
        }
        assert!(
            retained_bytes == edited_bytes,
            "{quality:?} retained/fresh maximum difference {difference}"
        );
        assert!(edited_bytes != bytes);
        assert!(engine.readback_image(&image).unwrap() == bytes);
    }
}

#[test]
#[ignore = "gpu originals"]
fn finishing_requests_expose_only_the_raw_color_result() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Auto", "Standard");
    settings.parameters.working_scale = Scale::new(4).unwrap();
    let inspect = |name: &str| {
        engine.render_artifacts(
            &source,
            &settings,
            &["finish.base", name],
            &mut Profile::default(),
        )
    };
    let artifacts = inspect("raw-color.rgb").unwrap();
    assert_eq!(artifacts[1].name, "raw-color.rgb");
    for name in ["raw-color.neutralized", "raw-color.response"] {
        assert!(
            inspect(name).is_err(),
            "exposed private raw color buffer {name}"
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn small_composition_preserves_native_metadata_and_full_inspection() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let engine = Engine::test_executor();
    for quality in [Scale::new(4).unwrap(), Scale::new(8).unwrap()] {
        let mut settings = RenderRequest::new("Auto", "Standard");
        settings.parameters.working_scale = quality;
        let image = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        settings.recipe.crop.bounds = [0.1, 0.15, 0.9, 0.85];
        settings.recipe.rotation.turns = 1;
        settings.recipe.rotation.degrees = 7.;
        let composed = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(composed.settings().parameters.working_scale, quality);
        assert_eq!(composed.source_metadata().width(), source.metadata.width());
        assert_eq!(
            composed.source_metadata().height(),
            source.metadata.height()
        );
        assert_eq!(composed.uncropped_view(), image.uncropped_view());
        assert!(
            engine.readback_image(&composed).unwrap() == engine.readback_image(&image).unwrap()
        );
        assert!(composed.view().extent[0] < image.view().extent[1]);
        assert!(composed.view().extent[1] < image.view().extent[0]);
        let artifact = engine
            .render_artifacts(
                &source,
                &settings,
                &["highlight-restoration.rgb"],
                &mut Profile::default(),
            )
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(artifact.settings.parameters.working_scale, Scale::NATIVE);
        let native = Box::new(artifact.content.into_image().expect("image"));
        assert_eq!(
            native.description().extent,
            calibration::color_extent(&source.metadata).unwrap()
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn first_small_edits_restart_from_corrected_pools_without_native_gpu_retention() {
    let source =
        std::sync::Arc::new(Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap());
    let engine = Engine::test_executor();
    let native_cell_bytes = crate::gpu::sensor_upload_bytes(&source.pixels).unwrap();
    for quality in [Scale::new(4).unwrap(), Scale::new(8).unwrap()] {
        for (noise_edit, combined_edit) in [(false, false), (true, false), (true, true)] {
            let mut settings = RenderRequest::new("Auto", "Standard");
            settings.parameters.working_scale = quality;
            settings
                .recipe
                .set_layer_controls(controls::default_noise_controls());
            // Equal-resolution Draft retains more reduced color samples than
            // the doubled route. Several working histories can exceed one
            // native source in aggregate without retaining a native image.
            let extent = output_grid(&source.metadata, quality).unwrap().extent;
            // Recovery evidence packs two RGBA records per working cell.
            let largest_working_image = u64::from(extent[0]) * u64::from(extent[1]) * 32;
            let recipe = Quattro
                .build(
                    &engine,
                    crate::render::recipes::RecipeInput::Original(&source),
                    &settings,
                    &["final"],
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap();
            let required = recipe.graph.required(&[recipe.final_id]).unwrap();
            for node in &recipe.graph.nodes {
                if !node.outputs.iter().any(|id| required[*id]) {
                    continue;
                }
                match &node.operation {
                    Operation::RgbDespeckle(p) => assert_eq!(p.extent(), extent),
                    Operation::HighlightRestoration(p) => {
                        assert_eq!(p.extent(), extent);
                        assert!(p.requires_evidence());
                        assert_eq!(node.inputs.len(), 3);
                    }
                    _ => {}
                }
            }
            let mut session = crate::interactive::NativePhoto::new(source.clone());
            let mut initial_profile = Profile::new(crate::profile::Mode::Wall);
            let initial = engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &["final"],
                    || false,
                    &mut initial_profile,
                )
                .unwrap()
                .unwrap()
                .pop()
                .unwrap();
            let initial = Box::new(initial.content.into_image().expect("image"));
            let initial_bytes = engine.readback_image(&initial).unwrap();
            assert!(initial_profile.nodes.iter().any(|n| n.executed));
            if let Some(sparse) = initial_profile
                .nodes
                .iter()
                .find(|n| n.executed && n.operation == "SparseRepair")
            {
                assert_eq!(
                    sparse.activity.unwrap().dispatches,
                    7,
                    "an RGB-only preview must not run the HIGH blue finishing passes"
                );
            }
            assert!(
                initial_profile.nodes.iter().all(|n| !n.executed
                    || !matches!(
                        n.operation,
                        "DirectionalBlueRepair"
                            | "DarkOffsetBlueRepair"
                            | "GeneralBlueRepair"
                            | "BluePattern"
                            | "BlueDespeckle"
                            | "LumaClusters"
                            | "BlueMismatch"
                    )),
                "equal-resolution previews must not execute the separate HIGH blue chain"
            );
            assert!(
                session
                    .cache
                    .buffers()
                    .all(|buffer| buffer.size() <= largest_working_image),
                "initial small preparation must not retain native cells"
            );
            if noise_edit {
                settings.recipe.noise.chroma = 4;
            } else {
                settings.recipe.exposure = 0.25;
            }
            if combined_edit {
                settings.recipe.noise.color_luminance = 4;
                settings.recipe.detail.restoration.color_smooth_crisp = 0.;
                settings.recipe.exposure = 0.25;
            }
            let mut profile = Profile::new(crate::profile::Mode::Wall);
            let before = engine.gpu_activity();
            let edited = engine
                .render_native_photo(&mut session, &settings, &["final"], || false, &mut profile)
                .unwrap()
                .unwrap()
                .pop()
                .unwrap();
            let activity = engine.gpu_activity().since(before);
            let edited = Box::new(edited.content.into_image().expect("image"));
            let noise = profile
                .nodes
                .iter()
                .position(|n| n.operation == "TwoScaleNoise")
                .unwrap();
            assert!(
                profile.nodes[..noise].iter().all(|n| !n.executed),
                "native correction and pooling must be cached on the first edit"
            );
            assert_eq!(profile.nodes[noise].executed, noise_edit);
            assert!(
                session
                    .cache
                    .buffers()
                    .all(|buffer| buffer.size() <= largest_working_image),
                "a small restart must not retain the native cells"
            );
            assert!(activity.upload_bytes < native_cell_bytes);
            let fresh = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            assert!(
                engine.readback_image(&edited).unwrap() == engine.readback_image(&fresh).unwrap()
            );
            assert!(engine.readback_image(&initial).unwrap() == initial_bytes);
            eprintln!("{quality:?} noise_edit={noise_edit} GPU cache={} native_cells={native_cell_bytes} uploads={} dispatches={}", session.cached_bytes(), activity.upload_bytes, activity.dispatches);
        }
    }
}

#[test]
fn component_grids_keep_native_metadata_and_cover_every_sensor_scale() {
    use crate::source::{Matrix, MatrixEncoding, Metadata};
    for (model, camera, native, major) in [
        ("SIGMA dp2 Quattro", 81., [5888, 3672], 3),
        ("SIGMA sd Quattro", 40., [5888, 3776], 3),
        ("SIGMA sd Quattro H", 41., [6656, 4480], 4),
    ] {
        for low in [false, true] {
            let sensor = native.map(|v| if low { v / 2 } else { v });
            let metadata = Metadata::synthetic(
                crate::source::ProcessingFamily::from_camera_model(model).unwrap(),
                sensor.map(|side| side as u32),
                [("CAMMODEL".into(), model.into())].into(),
            )
            .calibrated(crate::source::Calibration {
                processing_version: Some([major, 0, 0, 0]),
                matrices: [(
                    "CAMERAID".into(),
                    Matrix {
                        encoding: MatrixEncoding::Float32,
                        representation: "f64",
                        dimensions: vec![1],
                        values: vec![camera],
                    },
                )]
                .into(),
                ..Default::default()
            });
            assert_eq!(metadata.is_quattro_low(), low);
            let native_color = calibration::color_extent(&metadata).unwrap();
            for exponent in 0..=31 {
                let divisor = 1_u32 << exponent;
                let scale = Scale::new(divisor).unwrap();
                let color = color_grid(&metadata, scale).unwrap();
                let output = output_grid(&metadata, scale).unwrap();
                assert_eq!(color.native, native_color);
                assert_eq!(
                    color.logical,
                    color_scale(&metadata, scale).extent(native_color)
                );
                assert_eq!(output.logical, scale.extent(sensor.map(|v| v as u32)));
                if scale.is_native() {
                    assert_eq!(color.extent, native_color);
                    assert_eq!(color.origin, [0, 0]);
                    assert_eq!(output.extent, sensor.map(|v| v as u32));
                } else {
                    assert!(color.extent.iter().all(|v| v.is_multiple_of(4)));
                    let support = region::CAMERA_SUPPORT.div_ceil(divisor).max(64);
                    assert!(output.origin[0] >= region::CAMERA_SUPPORT.div_ceil(divisor));
                    assert!(output
                        .extent
                        .iter()
                        .zip(output.origin)
                        .zip(output.logical)
                        .all(|((&extent, origin), logical)| extent >= logical + origin * 2));
                    assert_eq!(
                        color.origin,
                        [support
                            / if same_resolution(&metadata, scale) {
                                1
                            } else {
                                2
                            }; 2]
                    );
                }
                assert_eq!(
                    output.extent,
                    color
                        .extent
                        .map(|v| v * if same_resolution(&metadata, scale) {
                            1
                        } else {
                            2
                        })
                );
                assert_eq!(
                    output.origin,
                    color
                        .origin
                        .map(|v| v * if same_resolution(&metadata, scale) {
                            1
                        } else {
                            2
                        })
                );
                assert_eq!(
                    [metadata.width(), metadata.height()],
                    sensor.map(|side| side as usize)
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn tiger_half_scale_pools_coverage_and_recovery_flags_by_their_own_rules() {
    use crate::nodes::sensor::pool::Signal;
    let source = Source::open(crate::test_originals().join("sd-quattro-h.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Auto", "Standard");
    settings.parameters.working_scale = Scale::new(2).unwrap();
    settings
        .recipe
        .set_layer_controls(controls::default_noise_controls());
    let recipe = Quattro
        .build(
            &engine,
            super::super::RecipeInput::Original(&source),
            &settings,
            &["final"],
            &mut Profile::default(),
            &mut Execution::default(),
        )
        .unwrap();
    let graph = &recipe.graph;
    let reduction = |input: &str| {
        graph.nodes.iter().find_map(|node| match &node.operation {
            Operation::PoolSignal(p) if graph.outputs[node.inputs[0]].name == input => {
                Some(p.grid().signal())
            }
            _ => None,
        })
    };
    assert!(matches!(
        reduction("highlight-restoration.mask"),
        Some(Signal::Mask)
    ));
    assert!(matches!(
        reduction("highlight-restoration.recovery-flags"),
        Some(Signal::Flags)
    ));
}
