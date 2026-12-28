//! Checks pre-curve spatial edits, matching DNG gains, bypasses and cached editing on originals.

use crate::{
    image::Space,
    inspection::Content,
    profile::{Mode, Profile},
    render::{Engine, NativePhoto, PhotographicMethod, RenderRequest, Rendering, Scale},
    source::Source,
};
use std::sync::Arc;

#[test]
#[ignore = "gpu originals"]
fn original_dehaze_swatch_reports_auto_at_zero_and_freezes_without_an_image_change() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    for policy in [
        crate::render::ProcessingQuality::Quality,
        crate::render::ProcessingQuality::Speed,
    ] {
        for rendering in [Rendering::Color, Rendering::Monochrome] {
            let mut settings = family
                .editing_defaults(&source.metadata.record, rendering)
                .unwrap()
                .into_request();
            settings.parameters.processing_quality = policy;
            settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
            settings.recipe.color_mode = family.default_color_mode(&source.metadata);
            let neutral = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            let neutral = engine.readback_image(&neutral).unwrap();
            settings.parameters.dehaze_estimate = true;
            let mut session = NativePhoto::new(source.clone());
            let mut automatic_pixels = None;
            let mut color = None;
            for (amount, manual) in [(0., false), (35., false), (35., true), (0., false)] {
                settings.recipe.dehaze.amount = amount;
                settings.recipe.dehaze.shadow = if manual { color } else { None };
                let mut artifacts = engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap();
                let artifact = artifacts.pop().unwrap();
                if manual {
                    assert!(
                        artifact.dehaze_estimate.is_none(),
                        "manual color must not request color estimation"
                    );
                } else {
                    let estimate = artifact
                        .dehaze_estimate
                        .expect("fixture needs an automatic haze color");
                    if let Some(expected) = color {
                        assert_eq!(estimate, expected);
                    }
                    color = Some(estimate);
                }
                let image = Box::new(artifact.content.into_image().expect("image"));
                let pixels = engine.readback_image(&image).unwrap();
                if amount == 0. {
                    assert!(
                        pixels == neutral,
                        "showing Auto must preserve zero output exactly"
                    );
                } else if manual {
                    assert!(
                        Some(pixels) == automatic_pixels,
                        "freezing Auto must preserve the image exactly"
                    );
                } else {
                    automatic_pixels = Some(pixels);
                }
            }
        }
    }
}

/// Largest haze color difference, in linear sRGB, between a pooled analysis
/// and the camera's build of the same grid.
const SPEED_HAZE_DIFFERENCE: f32 = 0.01;

#[test]
#[ignore = "gpu originals"]
fn original_dehaze_shares_whole_frame_analysis_with_fast_and_regional_correction() {
    use crate::interactive::Execution;
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&source.metadata.record, Rendering::Color)
        .unwrap()
        .into_request();
    settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    settings.recipe.color_mode = family.default_color_mode(&source.metadata);
    settings.recipe.dehaze.amount = 35.;
    settings.recipe.dehaze.shadow = None;
    assert!(settings.regional_preview_available(&source.metadata));
    for policy in [
        crate::render::ProcessingQuality::Quality,
        crate::render::ProcessingQuality::Speed,
    ] {
        settings.parameters.processing_quality = policy;
        let mut full_extent = None;
        let mut whole_frame_analysis = std::collections::HashMap::new();
        let mut fast_pixels = None;
        for (quality, region) in [
            (Scale::NATIVE, None),
            (Scale::new(2).unwrap(), None),
            (Scale::NATIVE, Some([10, 10, 200, 200])),
        ] {
            settings.parameters.working_scale = quality;
            settings.parameters.preview_region = region;
            let mut profile = Profile::default();
            let mut execution = Execution::default();
            let mut built = super::super::build_camera(
                &engine,
                crate::render::recipes::RecipeInput::Original(&source),
                &settings,
                &["final"],
                &mut profile,
                &mut execution,
            )
            .unwrap();
            let mut artifacts = {
                let input = crate::render::recipes::RecipeInput::Original(&source);
                let plan = crate::render::artifacts::ArtifactPlan::resolve(
                    input.context().extent(),
                    &mut built,
                    &["dehaze.analysis", "final"],
                    &settings,
                )
                .unwrap();
                plan.plan_regions(&settings, input, &mut built, &mut profile, &mut execution)
                    .unwrap();
                let values = engine
                    .run_graph(
                        input.context(),
                        &built.graph,
                        &plan.roots,
                        &mut profile,
                        &mut execution,
                    )
                    .unwrap();
                engine.package_artifacts(input, &settings, &built.graph, plan, values)
            }
            .unwrap();
            let image = Box::new(
                artifacts
                    .pop()
                    .unwrap()
                    .content
                    .into_image()
                    .expect("image"),
            );
            let Content::Table { values, .. } = artifacts.pop().unwrap().content else {
                panic!("analysis")
            };
            assert!(values[3] > 0., "fixture needs an Auto estimate");
            let analysis_scale = policy.guide_scale(quality);
            // A whole render pools its own image to a coarser analysis grid,
            // where a patch builds that grid from the camera.
            let pooled = region.is_none() && analysis_scale != quality;
            if let Some(expected) = whole_frame_analysis.get(&(analysis_scale, pooled)) {
                assert_eq!(&values, expected, "{policy:?} {quality:?} {region:?}");
            } else {
                whole_frame_analysis.insert((analysis_scale, pooled), values);
            }
            let extent = image.view().extent;
            if quality.is_reduced() {
                assert_eq!(Some(extent.map(|v| v * 2)), full_extent);
            } else if region.is_some() {
                assert_eq!(extent, [190, 190]);
            } else {
                full_extent = Some(extent);
            }
            let bytes = engine.readback_image(&image).unwrap();
            assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
                .iter()
                .all(|v| v.is_finite()));
            if quality == Scale::new(2).unwrap() {
                fast_pixels = Some(bytes);
            }
        }
        let pooled_scale = policy.guide_scale(Scale::NATIVE);
        if let Some(pooled) = whole_frame_analysis.get(&(pooled_scale, true)) {
            let camera = &whole_frame_analysis[&(pooled_scale, false)];
            for (pooled, camera) in pooled[..3].iter().zip(&camera[..3]) {
                assert!(
                    (pooled - camera).abs() < SPEED_HAZE_DIFFERENCE,
                    "{policy:?}"
                );
            }
        } else {
            assert_eq!(policy, crate::render::ProcessingQuality::Quality);
        }
        let mut session = NativePhoto::new(source.clone());
        settings.parameters.working_scale = Scale::new(2).unwrap();
        settings.parameters.preview_region = None;
        for amount in [35., 45., 35.] {
            settings.recipe.dehaze.amount = amount;
            let mut profile = Profile::new(Mode::Wall);
            let mut artifacts = engine
                .render_native_photo(&mut session, &settings, &["final"], || false, &mut profile)
                .unwrap()
                .unwrap();
            let image = Box::new(
                artifacts
                    .pop()
                    .unwrap()
                    .content
                    .into_image()
                    .expect("image"),
            );
            let actual = engine.readback_image(&image).unwrap();
            assert_eq!(actual == *fast_pixels.as_ref().unwrap(), amount == 35.);
            if amount == 45. {
                assert!(!profile
                    .host
                    .iter()
                    .any(|t| t.stage == "estimate haze color"));
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_dehaze_matches_cached_edits_dng_and_full_preview() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        settings.recipe.dehaze.amount = 35.;
        let started = web_time::Instant::now();
        let mut session = NativePhoto::new(source.clone());
        let mut artifacts = engine
            .render_native_photo(
                &mut session,
                &settings,
                &["dehaze.input", "linear.edits"],
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        let after = Box::new(
            artifacts
                .pop()
                .unwrap()
                .content
                .into_image()
                .expect("image"),
        );
        let before = Box::new(
            artifacts
                .pop()
                .unwrap()
                .content
                .into_image()
                .expect("image"),
        );
        let white = f64::from(after.description().linear_white);
        let expected = engine.readback_image(&after).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&expected)
            .iter()
            .all(|v| v.is_finite()));
        assert!(
            engine.readback_image(&before).unwrap() != expected,
            "Auto must correct the original fixture"
        );
        let picked = (1..10)
            .flat_map(|y| (1..10).map(move |x| [x as f32 / 10., y as f32 / 10.]))
            .find_map(|uv| engine.pick_haze_color(&before, uv).ok())
            .expect("fixture needs at least one usable haze-color patch");
        assert!(picked
            .iter()
            .all(|v| v.is_finite() && (0. ..=1.).contains(v)));
        drop(after);
        drop(before);
        let native_ms = started.elapsed().as_secs_f64() * 1000.;
        let stats = super::super::estimated_white_balance(
            &engine,
            &source,
            &settings,
            &mut Profile::default(),
        )
        .unwrap();
        let appearance =
            super::super::prepare_dng_appearance(&source.metadata, &settings, stats).unwrap();
        let inverse = if settings.recipe.is_monochrome() {
            appearance.technical_from_monochrome().unwrap()
        } else {
            appearance.technical_from_native().unwrap()
        }
        .inverse()
        .unwrap();
        let dng = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        let bytes = engine.readback_image(&dng).unwrap();
        drop(dng);
        let actual: &[[f32; 3]] = bytemuck::cast_slice(&bytes);
        let target: &[[f32; 3]] = bytemuck::cast_slice(&expected);
        for i in (0..target.len()).step_by(97) {
            let rgb = inverse.apply(actual[i].map(f64::from));
            for c in 0..3 {
                assert!(
                    (rgb[c] * white - f64::from(target[i][c])).abs()
                        < 0.03 + f64::from(target[i][c].abs()) * 0.00003,
                    "{rendering:?} at {i}: {rgb:?} != {:?}",
                    target[i]
                );
            }
            if settings.recipe.is_monochrome() {
                assert_eq!(target[i][0], target[i][1]);
                assert_eq!(target[i][1], target[i][2]);
            }
        }
        drop(bytes);
        drop(session);
        drop(expected);
        // Quality analysis follows the working grid. Seed Half independently
        // so this section tests amount-only reuse, without also changing scale.
        settings.parameters.working_scale = Scale::new(2).unwrap();
        let mut session = NativePhoto::new(source.clone());
        let mut profile = Profile::new(Mode::Wall);
        let mut artifacts = engine
            .render_native_photo(
                &mut session,
                &settings,
                &["linear.edits"],
                || false,
                &mut profile,
            )
            .unwrap()
            .unwrap();
        let image = Box::new(artifacts.remove(0).content.into_image().expect("image"));
        let expected = engine.readback_image(&image).unwrap();
        drop(image);
        assert!(profile
            .host
            .iter()
            .any(|t| t.stage == "estimate haze color"));
        let mut warm_ms = 0.;
        for amount in [45., 35.] {
            settings.recipe.dehaze.amount = amount;
            let start = web_time::Instant::now();
            let mut profile = Profile::new(Mode::Wall);
            let mut artifacts = engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &["linear.edits"],
                    || false,
                    &mut profile,
                )
                .unwrap()
                .unwrap();
            let image = Box::new(artifacts.remove(0).content.into_image().expect("image"));
            let cached = engine.readback_image(&image).unwrap();
            if amount == 35. {
                assert!(
                    cached == expected,
                    "cached output must match the fresh result"
                );
            } else {
                assert!(cached != expected, "Amount must change the output");
            }
            warm_ms = start.elapsed().as_secs_f64() * 1000.;
            assert!(
                !profile
                    .host
                    .iter()
                    .any(|t| t.stage == "estimate haze color"),
                "Amount changes must reuse the estimate"
            );
        }
        eprintln!(
            "{rendering:?}: Native Dehaze/pick {native_ms:.1} ms, Half amount/readback {warm_ms:.1} ms"
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_selected_lightness_match_dng_and_cached_color_and_monochrome() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        settings.recipe.photographic.color_editor.advanced.push(
            crate::render::AdvancedColorRange {
                width: 360.,
                adjustment: crate::nodes::finish::color_editor::Adjustment {
                    lightness: -0.3,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        settings.recipe.exposure = -0.5;
        let mut artifacts = engine
            .render_artifacts(
                &source,
                &settings,
                &["linear.edits"],
                &mut Profile::default(),
            )
            .unwrap();
        let reference = Box::new(artifacts.remove(0).content.into_image().expect("image"));
        let white = reference.description().linear_white as f64;
        let expected = engine.readback_image(&reference).unwrap();
        drop(reference);
        let image = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        let actual = engine.readback_image(&image).unwrap();
        drop(image);
        settings.parameters.color_range_preview = None;
        let statistics = super::super::estimated_white_balance(
            &engine,
            &source,
            &settings,
            &mut Profile::default(),
        )
        .unwrap();
        let appearance =
            super::super::prepare_dng_appearance(&source.metadata, &settings, statistics).unwrap();
        let reverse = if settings.recipe.is_monochrome() {
            appearance.technical_from_monochrome().unwrap()
        } else {
            appearance.technical_from_native().unwrap()
        };
        let forward = reverse.inverse().unwrap();
        let expected_values: &[[f32; 3]] = bytemuck::cast_slice(&expected);
        let actual_values: &[[f32; 3]] = bytemuck::cast_slice(&actual);
        assert_eq!(expected_values.len(), actual_values.len());
        for i in (0..expected_values.len()).step_by(13) {
            let projected = forward.apply(actual_values[i].map(f64::from));
            for c in 0..3 {
                let target = f64::from(expected_values[i][c]);
                assert!(
                    (projected[c] * white - target).abs() < 0.03 + target.abs() * 0.00002,
                    "{rendering:?} pixel {i}: {projected:?} vs {:?}",
                    expected_values[i]
                );
            }
            if settings.recipe.is_monochrome() {
                assert_eq!(expected_values[i][0], expected_values[i][1]);
                assert_eq!(expected_values[i][1], expected_values[i][2]);
                assert_eq!(actual_values[i][0], actual_values[i][1]);
                assert_eq!(actual_values[i][1], actual_values[i][2]);
            }
        }
        let mut session = NativePhoto::new(source.clone());
        for enabled in [true, false, true] {
            settings.recipe.photographic.color_editor.advanced.ranges[0].enabled = enabled;
            let mut result = engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &["linear.edits"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
            let image = Box::new(result.remove(0).content.into_image().expect("image"));
            let cached = engine.readback_image(&image).unwrap();
            if enabled {
                assert_eq!(cached, expected);
            } else {
                assert_ne!(cached, expected);
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_spatial_edits_bake_same_gain_into_dng_and_keep_appearance_separate() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let family = crate::render::family_of(&source.metadata).unwrap();
    let engine = Engine::test_executor();
    let saved = std::env::var_os("FOVEONIC_EDIT_RECIPE")
        .map(|p| crate::sidecar::decode(&std::fs::read(p).unwrap()).unwrap());
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut s = saved
            .clone()
            .map(crate::render::Recipe::into_request)
            .unwrap_or_else(|| {
                family
                    .editing_defaults(&source.metadata.record, rendering)
                    .unwrap()
                    .into_request()
            });
        s.recipe.rendering = rendering;
        if s.recipe.white_balance.is_empty() {
            s.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        }
        if s.recipe.color_mode.is_empty() {
            s.recipe.color_mode = family.default_color_mode(&source.metadata);
        }
        s.recipe.photographic.tone_method = PhotographicMethod::Universal;
        s.recipe.photographic.color_editor = crate::render::ColorEditorControls::from_lightness([
            0.06,
            (0.06 + 0.87) * 0.5,
            0.87,
            0.,
            0.,
            0.,
            (0. + 0.) * 0.5,
            0.,
        ]);
        s.recipe.tonal_ranges = crate::render::TonalRanges {
            blacks: 0.22,
            shadows: -0.5,
            highlights: -1.,
            whites: -0.63,
        };
        s.recipe.detail.sharpening.method = PhotographicMethod::Universal;
        s.recipe.detail.sharpening.universal.amount = 0.;
        s.recipe.photographic.brightness = 0.25;
        let mut neutral = s.clone();
        neutral.recipe.photographic.brightness = 0.;
        neutral.recipe.tonal_ranges = Default::default();
        neutral.recipe.photographic.local_contrast = 0.;
        neutral.recipe.photographic.color_editor = Default::default();
        let plain = engine
            .render_dng_base(&source, &neutral, &mut Profile::default())
            .unwrap();
        let native_extent = plain.description().extent;
        let plain_bytes = engine.readback_image(&plain).unwrap();
        drop(plain);
        for amount in [0.21, 1., -1.] {
            s.recipe.photographic.local_contrast = amount;
            s.recipe.detail.sharpening.universal.amount = 0.8;
            let mut a = engine
                .render_artifacts(
                    &source,
                    &s,
                    &["linear.edits-input", "linear.edits"],
                    &mut Profile::default(),
                )
                .unwrap();
            let mut buffers = Vec::new();
            for image in a.drain(..) {
                let image = Box::new(image.content.into_image().expect("image"));
                assert!(matches!(image.description().space, Space::LinearRgb(_)));
                let white = match family.id() {
                    crate::source::ProcessingFamily::Merrill => 4095,
                    crate::source::ProcessingFamily::Classic => 4096,
                    crate::source::ProcessingFamily::Quattro => 16384,
                };
                assert_eq!(image.description().linear_white, white);
                buffers.push(engine.readback_image(&image).unwrap());
            }
            let before: &[[f32; 3]] = bytemuck::cast_slice(&buffers[0]);
            let after: &[[f32; 3]] = bytemuck::cast_slice(&buffers[1]);
            let baked = engine
                .render_dng_base(&source, &s, &mut Profile::default())
                .unwrap();
            let bytes = engine.readback_image(&baked).unwrap();
            drop(baked);
            assert!(
                bytes != plain_bytes,
                "active spatial edits must change DNG samples"
            );
            let actual: &[[f32; 3]] = bytemuck::cast_slice(&bytes);
            let original: &[[f32; 3]] = bytemuck::cast_slice(&plain_bytes);
            for i in (0..actual.len()).step_by(11) {
                let anchor = (0..3)
                    .max_by(|a, b| before[i][*a].abs().total_cmp(&before[i][*b].abs()))
                    .unwrap();
                let gain = if before[i][anchor] != 0. {
                    after[i][anchor] / before[i][anchor]
                } else {
                    1.
                };
                for c in 0..3 {
                    let expected = original[i][c] * gain;
                    assert!(actual[i][c].is_finite());
                    assert!(
                        (actual[i][c] - expected).abs() < 0.02 + expected.abs() * 0.000002,
                        "{rendering:?} amount {amount}, pixel {i}: {} vs {expected}",
                        actual[i][c]
                    );
                }
            }
        }
        let mut hidden = s.clone();
        hidden.recipe.tone_enabled = false;
        hidden.recipe.color_editor_enabled = false;
        hidden.recipe.detail.sharpening.enabled = false;
        let bypass = engine
            .render_dng_base(&source, &hidden, &mut Profile::default())
            .unwrap();
        assert_eq!(
            engine.readback_image(&bypass).unwrap(),
            plain_bytes,
            "tone bypass changes baked samples"
        );
        drop(bypass);
        s.parameters.working_scale = Scale::new(2).unwrap();
        s.parameters.preview_region = Some([10, 10, 200, 200]);
        let full = engine
            .render_dng_base(&source, &s, &mut Profile::default())
            .unwrap();
        assert_eq!(full.description().extent, native_extent);
        engine.readback_image(&full).unwrap();
        drop(full);
        s.parameters.working_scale = Scale::NATIVE;
        s.parameters.preview_region = None;
        let mut session = NativePhoto::new(source.clone());
        let render = |session: &mut NativePhoto, s: &RenderRequest, p: &mut Profile| {
            let mut a = engine
                .render_native_photo(session, s, &["final"], || false, p)
                .unwrap()
                .unwrap();
            Box::new(a.remove(0).content.into_image().expect("image"))
        };
        let _ = render(&mut session, &s, &mut Profile::default());
        s.recipe.photographic.local_contrast = 0.31;
        let mut p = Profile::new(Mode::Wall);
        let cached = render(&mut session, &s, &mut p);
        assert!(
            !p.host.iter().any(|t| matches!(
                t.stage,
                "upload sensor phase cells"
                    | "filter channel noise"
                    | "submit calibration"
                    | "submit reference noise base"
                    | "submit tonal brightness mask"
            )),
            "Local Contrast edit rebuilt unchanged processing: {:?}",
            p.host
        );
        let fresh = engine.render(&source, &s, &mut Profile::default()).unwrap();
        assert_eq!(
            engine.readback_image(&cached).unwrap(),
            engine.readback_image(&fresh).unwrap()
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_output_sections_bypass_edits_without_changing_authored_settings() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let engine = Engine::test_executor();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
        settings.recipe.photographic.saturation_method =
            crate::render::PhotographicMethod::Universal;
        settings.recipe.photographic.brightness = 0.4;
        settings.recipe.photographic.perceptual.saturation = 0.2;
        settings.recipe.photographic.color_editor.bands[0].lightness = 0.4;
        settings.recipe.tonal_ranges.shadows = 0.3;
        settings.recipe.photographic.local_contrast = 0.2;
        settings.recipe.detail.sharpening.method = PhotographicMethod::Universal;
        settings.recipe.detail.sharpening.universal.amount = 0.6;
        let authored = serde_json::to_vec(&settings.recipe).unwrap();
        let mut explicit = settings.clone();
        explicit.recipe.tone_enabled = false;
        explicit.recipe.saturation_enabled = false;
        explicit.recipe.detail.sharpening.enabled = false;
        let expected_image = engine
            .render_dng_base(&source, &explicit, &mut Profile::default())
            .unwrap();
        let native_extent = expected_image.view().extent;
        let expected = engine.readback_image(&expected_image).unwrap();
        drop(expected_image);
        settings.parameters.processing_sections.tone = false;
        settings.parameters.processing_sections.saturation = false;
        settings.parameters.processing_sections.sharpening = false;
        let output = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(engine.readback_image(&output).unwrap(), expected);
        drop(output);
        for sections in [
            crate::render::ProcessingSections {
                noise: false,
                ..Default::default()
            },
            crate::render::ProcessingSections {
                detail: false,
                ..Default::default()
            },
            crate::render::ProcessingSections {
                corrections: false,
                ..Default::default()
            },
        ] {
            settings.parameters.processing_sections = sections;
            let output = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap_or_else(|error| panic!("{rendering:?} {sections:?}: {error}"));
            let bytes = engine.readback_image(&output).unwrap();
            assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
                .iter()
                .all(|v| v.is_finite()));
            drop(output);
            drop(bytes);
            let output = engine
                .render_dng_base(&source, &settings, &mut Profile::default())
                .unwrap();
            assert_eq!(output.view().extent, native_extent);
            let bytes = engine.readback_image(&output).unwrap();
            assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
                .iter()
                .all(|v| v.is_finite()));
        }
        assert_eq!(serde_json::to_vec(&settings.recipe).unwrap(), authored);
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_perceptual_neutral_and_cached_edits_keep_reconstruction_unchanged() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let family = crate::render::family_of(&source.metadata).unwrap();
    let engine = Engine::test_executor();
    let mut s = family
        .editing_defaults(&source.metadata.record, Rendering::Color)
        .unwrap()
        .into_request();
    s.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    s.recipe.color_mode = family.default_color_mode(&source.metadata);
    s.recipe.photographic.tone_method = PhotographicMethod::Reference;
    let baseline = engine.render(&source, &s, &mut Profile::default()).unwrap();
    let expected = engine.readback_image(&baseline).unwrap();
    drop(baseline);
    s.recipe.photographic.saturation_method = crate::render::PhotographicMethod::Universal;
    let neutral = engine.render(&source, &s, &mut Profile::default()).unwrap();
    assert_eq!(engine.readback_image(&neutral).unwrap(), expected);
    drop(neutral);
    drop(expected);
    s.recipe.tonal_ranges.shadows = 0.3;
    s.recipe.tonal_ranges.highlights = -0.4;
    s.recipe.photographic.brightness = 0.3;
    s.recipe.photographic.perceptual.saturation = 0.15;
    s.recipe.photographic.perceptual.contrast = -0.3;
    let mut session = NativePhoto::new(source.clone());
    let _ = engine
        .render_native_photo(
            &mut session,
            &s,
            &["final"],
            || false,
            &mut Profile::default(),
        )
        .unwrap();
    s.recipe.photographic.perceptual.contrast = 0.4;
    s.recipe.prevent_color_clipping = false;
    s.recipe.photographic.perceptual.saturation = 2.;
    s.recipe.photographic.color_editor.master.saturation = 2.;
    let mut range = crate::render::AdvancedColorRange {
        width: 360.,
        ..Default::default()
    };
    range.adjustment.saturation = 2.;
    s.recipe.photographic.color_editor.advanced.push(range);
    let mut profile = Profile::new(Mode::Wall);
    let mut cached = engine
        .render_native_photo(&mut session, &s, &["final"], || false, &mut profile)
        .unwrap()
        .unwrap();
    assert!(
        !profile.host.iter().any(|t| matches!(
            t.stage,
            "upload sensor phase cells" | "submit calibration" | "submit reference noise base"
        )),
        "grading edit rebuilt reconstruction: {:?}",
        profile.host
    );
    let cached = Box::new(cached.remove(0).content.into_image().expect("image"));
    let expected = engine.readback_image(&cached).unwrap();
    drop(cached);
    let fresh = engine.render(&source, &s, &mut Profile::default()).unwrap();
    assert_eq!(engine.readback_image(&fresh).unwrap(), expected);
}

#[test]
#[ignore = "gpu"]
fn scope_normalization_follows_declared_linear_white() {
    use crate::image::{Description, RenderedImage, Space, View};
    let engine = Engine::test_executor();
    let space = crate::color_space::ColorSpace::Srgb;
    let levels = [0.08_f32, 0.21, 0.53, 0.82];
    let mut expected = None;
    for white in [4095, 4096, 16384] {
        let values: Vec<f32> = levels.iter().flat_map(|v| [v * white as f32; 3]).collect();
        let mut description = Description::new([4, 1], Space::LinearRgb(space));
        description.linear_white = white;
        let image = RenderedImage {
            buffer: engine
                .gpu
                .test_context()
                .upload("Synthetic linear codes", &values)
                .unwrap(),
            description,
            view: View {
                sampling: None,
                crop: [0, 0, 4, 1],
                rotation: 0,
                extent: [4, 1],
            },
            metadata: Arc::new(crate::source::Metadata::synthetic(
                crate::source::ProcessingFamily::Merrill,
                [4, 1],
                Default::default(),
            )),
            settings: RenderRequest::default(),
            dehaze_basis: None,
            owner: engine.owner.clone(),
            regional: None,
        };
        let scopes = crate::scopes::analyze(
            &engine.gpu.test_context(),
            &image,
            None,
            &mut Profile::default(),
        )
        .unwrap();
        assert_eq!(scopes.linear_white, white);
        if let Some(expected) = &expected {
            assert_eq!(&scopes.counts, expected);
        } else {
            expected = Some(scopes.counts);
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_reference_sharpening_bypass_matches_neutral_universal() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let engine = Engine::test_executor();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        settings.recipe.detail.sharpening.camera_amount = Some(1.3);
        settings.recipe.detail.sharpening.enabled = false;
        let image = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        let baseline = engine.readback_image(&image).unwrap();
        drop(image);
        settings.recipe.detail.sharpening.enabled = true;
        settings.recipe.detail.sharpening.method = PhotographicMethod::Universal;
        settings.recipe.detail.sharpening.universal.amount = 0.;
        let image = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(engine.readback_image(&image).unwrap(), baseline);
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_hsl_dng_reprojects_to_the_same_pre_curve_rgb() {
    check_chromatic_dng_reprojection(false, true);
}

#[test]
#[ignore = "gpu originals"]
fn original_perceptual_dng_reprojects_to_the_same_pre_curve_rgb() {
    check_chromatic_dng_reprojection(true, true);
}

#[test]
#[ignore = "gpu originals"]
fn original_unlocked_saturation_dng_reprojects_global_basic_and_advanced() {
    check_chromatic_dng_reprojection(false, false);
    check_chromatic_dng_reprojection(true, false);
}

fn check_chromatic_dng_reprojection(perceptual: bool, prevent: bool) {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&source.metadata.record, Rendering::Color)
        .unwrap()
        .into_request();
    if settings.recipe.white_balance.is_empty() {
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    }
    if settings.recipe.color_mode.is_empty() {
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
    }
    settings.recipe.photographic.color_editor.master.hue = 0.3;
    settings.recipe.white_balance_bias = crate::render::WhiteBalanceBias {
        neutral: None,
        warmth: 0.35,
        tint: -0.2,
    };
    settings.recipe.photographic.color_editor.master.saturation = -0.2;
    settings.recipe.prevent_color_clipping = prevent;
    if !prevent {
        settings.recipe.photographic.color_editor.master.saturation = 2.;
        let mut range = crate::render::AdvancedColorRange {
            width: 360.,
            ..Default::default()
        };
        range.adjustment.saturation = 2.;
        settings
            .recipe
            .photographic
            .color_editor
            .advanced
            .push(range);
    }
    settings.recipe.photographic.color_editor.bands[0].lightness = 0.1;
    // Exercise Universal saturation independently of the Tone method.
    settings.recipe.photographic.tone_method = if perceptual {
        PhotographicMethod::Reference
    } else {
        PhotographicMethod::Universal
    };
    if perceptual {
        settings.recipe.photographic.saturation_method =
            crate::render::PhotographicMethod::Universal;
        settings.recipe.photographic.brightness = 0.2;
        settings.recipe.photographic.perceptual.saturation = if prevent { 0.3 } else { 2. };
        settings.recipe.photographic.perceptual.contrast = -0.4;
        settings.recipe.tonal_ranges.highlights = -0.5;
        settings.recipe.photographic.perceptual.bands[0].saturation = -0.2;
    }
    settings.recipe.tonal_ranges.shadows = 0.2;
    settings.recipe.photographic.local_contrast = 0.2;
    settings.recipe.detail.sharpening.method = PhotographicMethod::Universal;
    settings.recipe.detail.sharpening.universal.amount = 0.3;
    let mut artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["linear.edits"],
            &mut Profile::default(),
        )
        .unwrap();
    let reference = Box::new(artifacts.remove(0).content.into_image().expect("image"));
    let white = reference.description().linear_white as f64;
    let expected = engine.readback_image(&reference).unwrap();
    drop(reference);
    let result = engine
        .render_dng_base(&source, &settings, &mut Profile::default())
        .unwrap();
    let extent = result.description().extent;
    let actual = engine.readback_image(&result).unwrap();
    drop(result);
    let statistics =
        super::super::estimated_white_balance(&engine, &source, &settings, &mut Profile::default())
            .unwrap();
    let appearance =
        super::super::prepare_dng_appearance(&source.metadata, &settings, statistics).unwrap();
    let project = appearance
        .technical_from_native()
        .unwrap()
        .inverse()
        .unwrap();
    let expected: &[[f32; 3]] = bytemuck::cast_slice(&expected);
    let actual: &[[f32; 3]] = bytemuck::cast_slice(&actual);
    assert_eq!(expected.len(), actual.len());
    for i in (0..actual.len()).step_by(13) {
        let projected = project.apply(actual[i].map(f64::from));
        for c in 0..3 {
            let value = projected[c] * white;
            let target = f64::from(expected[i][c]);
            assert!(value.is_finite());
            assert!(
                (value - target).abs() < 0.02 + target.abs() * 0.00001,
                "pixel {i} c{c}: {value} vs {target}"
            );
        }
    }
    settings.parameters.working_scale = Scale::new(2).unwrap();
    settings.parameters.preview_region = Some([10, 10, 320, 240]);
    settings.parameters.output_size = Some([120, 80]);
    let native = engine
        .render_dng_base(&source, &settings, &mut Profile::default())
        .unwrap();
    assert_eq!(native.description().extent, extent);
    assert_eq!(
        engine.readback_image(&native).unwrap(),
        bytemuck::cast_slice::<[f32; 3], u8>(actual)
    );
}

#[test]
#[ignore = "gpu originals"]
fn original_color_editor_bypass_is_independent_in_photos_and_dng() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&source.metadata.record, Rendering::Color)
        .unwrap()
        .into_request();
    if settings.recipe.white_balance.is_empty() {
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    }
    if settings.recipe.color_mode.is_empty() {
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
    }
    settings.recipe.tone_enabled = false;
    settings.recipe.photographic.color_editor.master.hue = 0.4;
    settings.recipe.photographic.color_editor.master.saturation = -0.2;
    settings.recipe.photographic.color_editor.bands[0].lightness = 0.2;
    let authored = settings.recipe.photographic.color_editor;
    for dng in [false, true] {
        let render = |s: &RenderRequest| {
            let mut profile = Profile::new(Mode::Wall);
            let image = if dng {
                engine.render_dng_base(&source, s, &mut profile)
            } else {
                engine.render(&source, s, &mut profile)
            }
            .unwrap();
            (engine.readback_image(&image).unwrap(), profile)
        };
        let mut neutral = settings.clone();
        neutral.recipe.photographic.color_editor = Default::default();
        let expected = render(&neutral).0;
        let mut disabled = settings.clone();
        disabled.recipe.color_editor_enabled = false;
        let (off, profile) = render(&disabled);
        assert_eq!(off, expected);
        assert!(!profile
            .host
            .iter()
            .any(|t| t.stage == "submit linear Color Editor"));
        assert_ne!(
            render(&settings).0,
            expected,
            "Tone bypass must leave Color Editor active"
        );
        let mut excluded = settings.clone();
        excluded.parameters.processing_sections.color_editor = false;
        assert_eq!(render(&excluded).0, expected);
        assert_eq!(disabled.recipe.photographic.color_editor, authored);
        assert_eq!(excluded.recipe.photographic.color_editor, authored);
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_white_balance_bias_keeps_technical_dng_samples_and_changes_editable_neutral() {
    for custom in [false, true] {
        check_white_balance_dng(custom);
    }
}

fn check_white_balance_dng(custom: bool) {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&source.metadata.record, Rendering::Color)
        .unwrap()
        .into_request();
    settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    settings.recipe.color_mode = family.default_color_mode(&source.metadata);
    let original = engine
        .render_dng_base(&source, &settings, &mut Profile::default())
        .unwrap();
    let samples = engine.readback_image(&original).unwrap();
    drop(original);
    let stats =
        super::super::estimated_white_balance(&engine, &source, &settings, &mut Profile::default())
            .unwrap();
    let original =
        super::super::prepare_dng_appearance(&source.metadata, &settings, stats).unwrap();
    let baseline = engine
        .render_artifacts(
            &source,
            &settings,
            &["linear.edits"],
            &mut Profile::default(),
        )
        .unwrap()
        .remove(0);
    let baseline = Box::new(baseline.content.into_image().expect("image"));
    let baseline_space = match baseline.description().space {
        crate::image::Space::LinearRgb(space) => space,
        _ => panic!("linear RGB"),
    };
    let baseline_pixels = engine.readback_image(&baseline).unwrap();
    drop(baseline);
    settings.recipe.white_balance_bias = crate::render::WhiteBalanceBias {
        neutral: custom.then_some([1.1, 1., 0.7]),
        warmth: 0.35,
        tint: -0.2,
    };
    let biased = engine
        .render_dng_base(&source, &settings, &mut Profile::default())
        .unwrap();
    assert_eq!(engine.readback_image(&biased).unwrap(), samples);
    drop(biased);
    let stats =
        super::super::estimated_white_balance(&engine, &source, &settings, &mut Profile::default())
            .unwrap();
    let appearance =
        super::super::prepare_dng_appearance(&source.metadata, &settings, stats).unwrap();
    assert_ne!(appearance.neutral, original.neutral);
    assert_eq!(appearance.mapping.0, original.mapping.0);
    assert_eq!(appearance.forward.0, original.forward.0);
    let rendered = engine
        .render_artifacts(
            &source,
            &settings,
            &["linear.edits"],
            &mut Profile::default(),
        )
        .unwrap()
        .remove(0);
    let rendered = Box::new(rendered.content.into_image().expect("image"));
    let expected = engine.readback_image(&rendered).unwrap();
    let project = appearance
        .technical_from_native()
        .unwrap()
        .inverse()
        .unwrap();
    let technical: &[[f32; 3]] = bytemuck::cast_slice(&samples);
    let expected: &[[f32; 3]] = bytemuck::cast_slice(&expected);
    let baseline_pixels: &[[f32; 3]] = bytemuck::cast_slice(&baseline_pixels);
    let bias =
        crate::dng::appearance::Matrix(settings.recipe.white_balance_bias.matrix(baseline_space));
    let original_project = original.technical_from_native().unwrap().inverse().unwrap();
    assert_eq!(technical.len(), expected.len());
    for i in (0..technical.len()).step_by(97) {
        let actual = project.apply(technical[i].map(f64::from));
        let native = bias.apply(original_project.apply(technical[i].map(f64::from)));
        let filtered = bias.apply(baseline_pixels[i].map(f64::from));
        for c in 0..3 {
            assert!((actual[c] - native[c]).abs() < 1e-9 + native[c].abs() * 1e-10);
            let expected = f64::from(expected[i][c]);
            assert!(
                (filtered[c] - expected).abs() < 0.02 + expected.abs() * 0.00001,
                "{i} c{c}: {} vs {expected}",
                filtered[c]
            );
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_advanced_color_builds_full_fast_and_regional_previews() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&source.metadata.record, Rendering::Color)
        .unwrap()
        .into_request();
    settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    settings.recipe.color_mode = family.default_color_mode(&source.metadata);
    settings
        .recipe
        .photographic
        .color_editor
        .advanced
        .push(crate::render::AdvancedColorRange {
            width: 360.,
            adjustment: crate::nodes::finish::color_editor::Adjustment {
                lightness: -0.3,
                ..Default::default()
            },
            ..Default::default()
        });
    let engine = Engine::test_executor();
    for (quality, region) in [
        (Scale::NATIVE, None),
        (Scale::new(2).unwrap(), None),
        (Scale::NATIVE, Some([10, 10, 200, 200])),
    ] {
        if region.is_some() && !settings.regional_preview_available(&source.metadata) {
            continue;
        }
        settings.parameters.working_scale = quality;
        settings.parameters.preview_region = region;
        let image = engine
            .render_samples(&source, &settings, &mut Profile::default())
            .unwrap();
        let bytes = engine.readback_image(&image).unwrap();
        let pixels: &[f32] = bytemuck::cast_slice(&bytes);
        assert!(!pixels.is_empty());
        assert!(
            pixels.iter().all(|v| v.is_finite()),
            "{quality:?} {region:?}"
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_auto_exposure_matches_manual_preview_cache_and_dng_appearance() {
    use crate::render::AutoExposureCompensation::{Both, Bracket, Dial};
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let compensation = crate::source::CaptureExposureCompensation::from_properties(
        &source.metadata.record.properties,
    );
    for (rendering, method, choice) in [
        (Rendering::Color, PhotographicMethod::Reference, Both),
        (Rendering::Color, PhotographicMethod::Universal, Bracket),
        (Rendering::Monochrome, PhotographicMethod::Reference, Dial),
        (Rendering::Monochrome, PhotographicMethod::Universal, Both),
    ] {
        let mut manual = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        manual.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        manual.recipe.color_mode = family.default_color_mode(&source.metadata);
        manual.recipe.photographic.tone_method = method;
        if method == PhotographicMethod::Universal {
            manual.recipe.photographic.base_response = crate::render::BaseResponse::Natural;
        }
        manual.recipe.exposure = choice.inverse(compensation).unwrap();
        manual.parameters.output_size = Some([320, 213]);
        let baseline = engine
            .render(&source, &manual, &mut Profile::default())
            .unwrap();
        let baseline = engine.readback_image(&baseline).unwrap();
        let mut auto = manual.clone();
        auto.recipe.exposure = 2.75;
        auto.recipe.exposure_auto = true;
        auto.recipe.exposure_auto_compensation = choice;
        let mut session = NativePhoto::new(source.clone());
        for _ in 0..2 {
            let mut images = engine
                .render_native_photo(
                    &mut session,
                    &auto,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
            let image = Box::new(images.remove(0).content.into_image().expect("image"));
            assert_eq!(
                baseline,
                engine.readback_image(&image).unwrap(),
                "Auto/manual preview mismatch {rendering:?} {method:?} {choice:?}"
            );
            assert!(image.settings.recipe.exposure_auto);
            assert_eq!(image.settings.recipe.exposure, 2.75);
        }
        let expected = engine
            .render_dng_base(&source, &manual, &mut Profile::default())
            .unwrap();
        let expected = engine.readback_image(&expected).unwrap();
        let actual = engine
            .render_dng_base(&source, &auto, &mut Profile::default())
            .unwrap();
        assert_eq!(
            expected,
            engine.readback_image(&actual).unwrap(),
            "Auto/manual DNG samples mismatch"
        );
        let statistics = super::super::estimated_white_balance(
            &engine,
            &source,
            &manual,
            &mut Profile::default(),
        )
        .unwrap();
        let expected = super::super::prepare_dng_appearance(&source.metadata, &manual, statistics)
            .unwrap()
            .finish(1.)
            .unwrap();
        let actual = super::super::prepare_dng_appearance(&source.metadata, &auto, statistics)
            .unwrap()
            .finish(1.)
            .unwrap();
        assert_eq!(expected.baseline, actual.baseline);
        assert_eq!(expected.curve, actual.curve);
        assert_eq!(expected.look, actual.look);
    }
}

#[test]
fn adaptive_analysis_policy_caps_profile_targets_at_the_working_grid() {
    use crate::{render::BaseResponse, source::ProcessingFamily};
    for (family, natural, strong) in [
        (ProcessingFamily::Classic, 4, 2),
        (ProcessingFamily::Merrill, 8, 4),
        (ProcessingFamily::Quattro, 8, 4),
    ] {
        let thumb = crate::render::family(family).thumb_scale();
        for (profile, target) in [
            (BaseResponse::Natural, natural),
            (BaseResponse::Strong, strong),
        ] {
            for divisor in [1, 2, 4, 8, 16, 64, 1 << 31] {
                let mut settings = RenderRequest::new("Sunlight", "Standard");
                settings.recipe.photographic.base_response = profile;
                settings.parameters.working_scale = Scale::new(divisor).unwrap();
                for processing_quality in [
                    crate::render::ProcessingQuality::Quality,
                    crate::render::ProcessingQuality::Speed,
                ] {
                    settings.parameters.processing_quality = processing_quality;
                    let analysis = super::adaptive_analysis_scale(&settings, thumb).unwrap();
                    let expected =
                        if processing_quality == crate::render::ProcessingQuality::Quality {
                            divisor
                        } else {
                            divisor.max(target)
                        };
                    assert_eq!(analysis.divisor(), expected);
                }
            }
        }
    }
}

/// Largest accepted change in a fitted Speed amount, each from 0 to 1,
/// between renders that pool their analysis image from different grids.
const SPEED_FIT_DIFFERENCE: f32 = 0.1;

#[test]
#[ignore = "gpu originals"]
fn original_adaptive_tone_reuses_profile_analysis_and_replays_every_working_grid() {
    use crate::{
        graph::Operation,
        interactive::Execution,
        nodes::finish::adaptive_tone::{apply_response, fit_scene, Samples},
        render::BaseResponse,
    };
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    for policy in [
        crate::render::ProcessingQuality::Quality,
        crate::render::ProcessingQuality::Speed,
    ] {
        for rendering in [Rendering::Color, Rendering::Monochrome] {
            let mut settings = family
                .editing_defaults(&source.metadata.record, rendering)
                .unwrap()
                .into_request();
            settings.parameters.processing_quality = policy;
            settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
            settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
            settings.recipe.color_mode = family.default_color_mode(&source.metadata);
            for response in [BaseResponse::Natural, BaseResponse::Strong] {
                settings.recipe.photographic.base_response = response;
                let mut qualities: Vec<_> = [1, 2, 4, 8, 16, 64]
                    .into_iter()
                    .map(|divisor| (Scale::new(divisor).unwrap(), None))
                    .collect();
                if settings.regional_preview_available(&source.metadata) {
                    qualities.push((Scale::NATIVE, Some([100, 100, 400, 300])));
                }
                let mut expected = std::collections::HashMap::new();
                for (quality, region) in qualities {
                    settings.parameters.working_scale = quality;
                    settings.parameters.preview_region = region;
                    let mut profile = Profile::default();
                    let mut execution = Execution::default();
                    let mut built = super::super::build_camera(
                        &engine,
                        crate::render::recipes::RecipeInput::Original(&source),
                        &settings,
                        &["final", "base-response.mask", "base-response.analysis-mask"],
                        &mut profile,
                        &mut execution,
                    )
                    .unwrap();
                    let (params, curve) = built
                        .graph
                        .nodes
                        .iter()
                        .find_map(|n| match &n.operation {
                            Operation::AdaptiveTone(node) => {
                                Some((node.params, node.curve.clone()))
                            }
                            _ => None,
                        })
                        .unwrap();
                    let analysis_params = built
                        .graph
                        .nodes
                        .iter()
                        .find_map(|n| match &n.operation {
                            Operation::AdaptiveToneFit(node) => Some(node.analysis),
                            _ => None,
                        })
                        .unwrap();
                    let artifacts = {
                        let input = crate::render::recipes::RecipeInput::Original(&source);
                        let plan = crate::render::artifacts::ArtifactPlan::resolve(
                            input.context().extent(),
                            &mut built,
                            &[
                                "linear.edits-input",
                                "base-response.mask",
                                "base-response.analysis",
                                "base-response.analysis-mask",
                                "base-response.rgb",
                            ],
                            &settings,
                        )
                        .unwrap();
                        plan.plan_regions(
                            &settings,
                            input,
                            &mut built,
                            &mut profile,
                            &mut execution,
                        )
                        .unwrap();
                        let values = engine
                            .run_graph(
                                input.context(),
                                &built.graph,
                                &plan.roots,
                                &mut profile,
                                &mut execution,
                            )
                            .unwrap();
                        engine.package_artifacts(input, &settings, &built.graph, plan, values)
                    }
                    .unwrap();
                    let images: Vec<_> = artifacts
                        .into_iter()
                        .map(|a| Box::new(a.content.into_image().expect("expected image")))
                        .collect();
                    let [input, mask, analysis_rgb, analysis_mask, actual] = images.as_slice()
                    else {
                        panic!("missing inputs")
                    };
                    let expected_scale =
                        super::adaptive_analysis_scale(&settings, family.thumb_scale()).unwrap();
                    assert_eq!(
                        analysis_rgb.settings.parameters.working_scale,
                        expected_scale
                    );
                    assert_eq!(
                        analysis_mask.settings.parameters.working_scale,
                        expected_scale
                    );
                    assert_eq!(input.settings.parameters.working_scale, quality);
                    // A main image on the fit's own grid serves the fit directly,
                    // less any filter halo a reduced camera grid pads it with.
                    if quality == expected_scale && region.is_none() {
                        let [width, height] = analysis_rgb.description.extent;
                        let [main_width, main_height] = input.description.extent;
                        if [width, height] == [main_width, main_height] {
                            assert_eq!(analysis_rgb.buffer.identity(), input.buffer.identity());
                        } else {
                            assert!(
                                quality.is_reduced() && width < main_width && height < main_height
                            );
                        }
                    }
                    let gpu = engine.test_gpu();
                    let bytes = gpu.readback(&analysis_rgb.buffer).unwrap();
                    let guide = gpu.readback(&analysis_mask.buffer).unwrap();
                    let pack = |image: &crate::image::RenderedImage| {
                        let bytes = gpu.readback(&image.buffer).unwrap();
                        let values: &[f32] = bytemuck::cast_slice(&bytes);
                        let [width, height] = image.description.extent;
                        let step = crate::nodes::finish::tone_equalizer::GUIDE_SCALE as usize;
                        let cells: Vec<f32> = (0..height)
                            .step_by(step)
                            .flat_map(|y| {
                                (0..width)
                                    .step_by(step)
                                    .map(move |x| values[(y * width + x) as usize])
                            })
                            .collect();
                        gpu.upload("Inspected brightness cells", &cells).unwrap()
                    };
                    let mask_cells = pack(mask);
                    let analysis_cells = pack(analysis_mask);
                    let fitted = fit_scene(
                        &gpu,
                        Samples {
                            rgb: &analysis_rgb.buffer,
                            mask: &analysis_cells,
                        },
                        &curve,
                        analysis_params,
                    )
                    .unwrap();
                    let replay = apply_response(
                        &gpu,
                        Samples {
                            rgb: &input.buffer,
                            mask: &mask_cells,
                        },
                        &fitted,
                        &curve,
                        params,
                    )
                    .unwrap();
                    assert!(
                        gpu.readback(&replay).unwrap() == gpu.readback(&actual.buffer).unwrap(),
                        "inspection replay changed RGB output"
                    );
                    let fit = gpu.readback(&fitted).unwrap();
                    let sample = (bytes, guide, analysis_params.key(), fit);
                    assert!(bytemuck::cast_slice::<u8, f32>(
                        &gpu.readback(&actual.buffer).unwrap()
                    )
                    .iter()
                    .all(|v| v.is_finite()));
                    let Some((rgb, mask, key, fit)) = expected.get(&expected_scale) else {
                        expected.insert(expected_scale, sample);
                        continue;
                    };
                    if policy == crate::render::ProcessingQuality::Quality {
                        assert!(
                            &sample.0 == rgb,
                            "analysis RGB changed at {quality:?} {region:?}"
                        );
                        assert!(
                            &sample.1 == mask,
                            "analysis guide changed at {quality:?} {region:?}"
                        );
                        assert!(
                            sample.2 == *key,
                            "analysis parameters changed at {quality:?} {region:?}"
                        );
                        assert!(
                            &sample.3 == fit,
                            "fitted amounts changed at {quality:?} {region:?}"
                        );
                    } else {
                        // Speed pools the analysis image from each render's own
                        // grid, so the fits are close but not the same numbers.
                        let amounts = |fit: &[u8]| -> [f32; 3] {
                            bytemuck::cast_slice::<u8, f32>(fit)[..3]
                                .try_into()
                                .unwrap()
                        };
                        for (actual, first) in amounts(&sample.3).into_iter().zip(amounts(fit)) {
                            assert!(
                                (actual - first).abs() < SPEED_FIT_DIFFERENCE,
                                "fitted amount moved from {first} to {actual} at {quality:?} {region:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_reference_saturation_policy_changes_all_families_and_invalidates_cached_output() {
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    for name in ["sunlit-red-flower.x3f", "sd15.x3f", "dp2-quattro.x3f"] {
        let source = Arc::new(Source::open(root.join(name)).unwrap());
        let family = crate::render::family_of(&source.metadata).unwrap();
        let mut settings = family
            .editing_defaults(&source.metadata.record, Rendering::Color)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        settings.recipe.photographic.saturation_method = PhotographicMethod::Reference;
        settings.recipe.saturation = 2.;
        settings.parameters.output_size = Some([400, 400]);
        let mut session = NativePhoto::new(source.clone());
        let mut outputs = Vec::new();
        for protect in [false, true, false] {
            settings.recipe.prevent_color_clipping = protect;
            let mut artifacts = engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
            let image = Box::new(
                artifacts
                    .pop()
                    .unwrap()
                    .content
                    .into_image()
                    .expect("image"),
            );
            outputs.push(engine.readback_image(&image).unwrap());
        }
        assert_ne!(
            outputs[0], outputs[1],
            "{name}: protected Reference must change vivid colors"
        );
        assert_eq!(
            outputs[0], outputs[2],
            "{name}: disabling protection must restore native saturation"
        );
        settings.recipe.prevent_color_clipping = true;
        let fresh = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(
            engine.readback_image(&fresh).unwrap(),
            outputs[1],
            "{name}: cached and fresh policy must agree"
        );
        let protected_profile =
            crate::render::dng_appearance(&source.metadata, &settings, Default::default())
                .unwrap()
                .finish(1.)
                .unwrap();
        settings.recipe.prevent_color_clipping = false;
        let unprotected_profile =
            crate::render::dng_appearance(&source.metadata, &settings, Default::default())
                .unwrap()
                .finish(1.)
                .unwrap();
        assert_ne!(
            protected_profile.look, unprotected_profile.look,
            "{name}: DNG appearance must include saturation protection"
        );
    }
}

#[test]
fn application_guide_mapping_preserves_sensor_phase_and_quarter_turns() {
    use super::guide_mapping;
    let input = [[1., 0., 928.], [0., 1., 112.]];
    // Eightfold pooling with a 16-pixel halo centers cell zero at -124.5.
    let pooled = [[8., 0., -124.5], [0., 8., -124.5]];
    let mapping = guide_mapping(input, pooled).unwrap();
    assert_eq!(
        mapping,
        [[0.125, 0., 131.5625, 0.], [0., 0.125, 29.5625, 0.]]
    );
    // A camera-cropped guide can rotate either axis and use Q16 step values.
    let guide = [[0., 8. + 1. / 65536., 64.], [-8., 0., 1023.]];
    let mapping = guide_mapping(input, guide).unwrap();
    for point in [[0., 0.], [37., 91.], [998., 1002.]] {
        let sample = mapping
            .map(|r| f64::from(r[0]) * point[0] + f64::from(r[1]) * point[1] + f64::from(r[2]));
        let native = guide.map(|r| r[0] * sample[0] + r[1] * sample[1] + r[2]);
        assert!((native[0] - point[0] - 928.).abs() < 0.0002);
        assert!((native[1] - point[1] - 112.).abs() < 0.0002);
    }
    assert!(guide_mapping(input, [[0.; 3]; 2]).is_err());
}

#[test]
fn pooled_frame_keeps_whole_cells_and_centers_them_between_native_pixels() {
    use super::{guide_mapping, pooled_frame};
    // An odd frame: the left cell starts inside the border and the last column is partial.
    let (bounds, to_native) = pooled_frame([5, 8, 31, 23], [[1., 0., 0.], [0., 1., 0.]], 4);
    assert_eq!(bounds, [2, 2, 7, 5]);
    assert_eq!(to_native, [[4., 0., 1.5], [0., 4., 1.5]]);
    // The mapping holds through an offset and a quarter turn.
    for main in [
        [[1., 0., 928.], [0., 1., 112.]],
        [[0., 2., 64.], [-2., 0., 1023.]],
    ] {
        let (_, pooled) = pooled_frame([0, 0, 64, 64], main, 8);
        assert_eq!(
            guide_mapping(main, pooled).unwrap(),
            [[0.125, 0., -0.4375, 0.], [0., 0.125, -0.4375, 0.]]
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn original_dynamic_range_guide_reuses_across_moving_sections() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = if let Some(path) = std::env::var_os("FOVEONIC_FINISH_SETTINGS") {
        serde_json::from_slice::<crate::profile::RenderSettingsSnapshot>(
            &std::fs::read(path).unwrap(),
        )
        .unwrap()
        .into_settings()
    } else {
        family
            .editing_defaults(&source.metadata.record, Rendering::Color)
            .unwrap()
            .into_request()
    };
    if settings.recipe.white_balance.is_empty() {
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    }
    if settings.recipe.color_mode.is_empty() {
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
    }
    settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
    settings.recipe.tonal_ranges.shadows = 0.5;
    settings.recipe.tonal_ranges.highlights = -0.5;
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.output_size = None;
    assert!(settings.regional_preview_available(&source.metadata));
    let extent = source.metadata.record.extent.shown();
    assert!(extent[0] >= 1024 && extent[1] >= 512);
    let origin = [(extent[0] - 1024) / 2, (extent[1] - 512) / 2];
    let engine = Engine::test_executor();
    for policy in [
        crate::render::ProcessingQuality::Quality,
        crate::render::ProcessingQuality::Speed,
    ] {
        settings.parameters.processing_quality = policy;
        for whole_first in [false, true] {
            let mut session = NativePhoto::new(source.clone());
            if whole_first {
                settings.parameters.preview_region = None;
                engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap();
            }
            for step in 0..4 {
                let x = origin[0] + step * 128;
                let region = [x, origin[1], x + 512, origin[1] + 512];
                settings.parameters.preview_region = Some(region);
                let mut profile = Profile::new(Mode::Wall);
                let mut artifacts = engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut profile,
                    )
                    .unwrap()
                    .unwrap();
                let image = Box::new(artifacts.remove(0).content.into_image().expect("image"));
                assert_eq!(image.settings().parameters.preview_region, Some(region));
                let built_guide = profile
                    .host
                    .iter()
                    .any(|timing| timing.stage == "submit tonal brightness mask");
                // A Speed whole render pools its guide from its own pixels,
                // which a patch cannot reuse.
                let shares_whole =
                    whole_first && policy == crate::render::ProcessingQuality::Quality;
                assert_eq!(
                    built_guide,
                    step == 0 && !shares_whole,
                    "Dynamic Range must build its guide once, then reuse it while moving: {:?}",
                    profile.host
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn classic_dng_bakes_a_spatial_edit_into_the_photograph_alone() {
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    // One photograph stored from the sensor's origin and one stored from row four.
    for name in ["sd14.x3f", "sd10.x3f"] {
        let source = Arc::new(Source::open(root.join(name)).unwrap());
        let family = crate::render::family_of(&source.metadata).unwrap();
        assert_eq!(family.id(), crate::source::ProcessingFamily::Classic);
        let mut plain = family
            .editing_defaults(&source.metadata.record, Rendering::Color)
            .unwrap()
            .into_request();
        plain.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        plain.recipe.color_mode = family.default_color_mode(&source.metadata);
        plain.recipe.photographic.tone_method = PhotographicMethod::Universal;
        let mut edited = plain.clone();
        edited.recipe.tonal_ranges.shadows = 0.5;
        let photograph = source.metadata.record.extent.shown();
        let [plain, edited] = [&plain, &edited].map(|settings| {
            let base = engine
                .render_dng_base(&source, settings, &mut Profile::default())
                .unwrap();
            assert_eq!(base.description().extent, photograph, "{name}");
            assert_eq!(
                base.view().crop,
                [0, 0, photograph[0], photograph[1]],
                "{name}"
            );
            engine.readback_image(&base).unwrap()
        });
        assert!(plain != edited, "{name}");
    }
}

/// A guide larger than the main image, on its lattice turned by each quarter
/// turn and at twice the native step, places the main image where every main
/// sample meets the guide sample at the same native position.
#[test]
fn a_colour_guide_window_places_each_sample_on_a_turned_lattice() {
    let native = |map: [[f64; 3]; 2], [x, y]: [u32; 2]| {
        map.map(|[a, b, t]| a * f64::from(x) + b * f64::from(y) + t)
    };
    let main_extent = [10, 7];
    let at = [5, 3];
    for (linear, guide_extent) in [
        ([[1., 0.], [0., 1.]], [40, 30]),
        ([[0., 1.], [-1., 0.]], [30, 40]),
        ([[-1., 0.], [0., -1.]], [40, 30]),
        ([[0., -1.], [1., 0.]], [30, 40]),
        ([[0., 2.], [-2., 0.]], [30, 40]),
    ] {
        let guide = [
            [linear[0][0], linear[0][1], 101.],
            [linear[1][0], linear[1][1], 57.],
        ];
        let [ox, oy] = native(guide, at);
        let main = [
            [linear[0][0], linear[0][1], ox],
            [linear[1][0], linear[1][1], oy],
        ];
        let window = super::grid_window(guide, guide_extent, main, main_extent).unwrap();
        assert_eq!(window, [5, 3, 15, 10], "{linear:?}");
        for y in 0..main_extent[1] {
            for x in 0..main_extent[0] {
                assert_eq!(
                    native(main, [x, y]),
                    native(guide, [window[0] + x, window[1] + y]),
                    "{linear:?}, sample {x}, {y}"
                );
            }
        }
        // Half a guide step apart, or reaching past the guide, there is no window.
        let mut shifted = main;
        shifted[0][2] += 0.5 * (linear[0][0] + linear[0][1]);
        shifted[1][2] += 0.5 * (linear[1][0] + linear[1][1]);
        assert_eq!(
            super::grid_window(guide, guide_extent, shifted, main_extent),
            None
        );
        assert_eq!(super::grid_window(guide, [14, 9], main, main_extent), None);
    }
}

#[test]
#[ignore = "gpu originals"]
fn white_balance_inspection_requires_an_active_bias() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.working_scale = Scale::new(4).unwrap();
    let inspect = |settings: &RenderRequest| {
        engine.render_artifacts(
            &source,
            settings,
            &["white-balance.rgb", "linear.edits-input"],
            &mut Profile::default(),
        )
    };
    settings.recipe.white_balance_bias.warmth = 0.4;
    let pixels = inspect(&settings)
        .unwrap()
        .into_iter()
        .map(|artifact| {
            let image = artifact.content.into_image().unwrap();
            engine.readback_image(&image).unwrap()
        })
        .collect::<Vec<_>>();
    assert!(pixels[0] == pixels[1]);
    settings.recipe.white_balance_bias.warmth = 0.;
    assert!(inspect(&settings).is_err());
}
