//! Checks source-free recipe cuts, full-option outputs and bounded ownership.

use super::*;

/// What one fixture photograph's preparation stays within: the 8 MiB repair
/// target plus the 64 MiB the store once allowed, which these fixtures always met.
const FIXTURE_PREPARATION_BYTES: usize = 72 * 1024 * 1024;

fn rendered(outcome: PhotoRender) -> crate::image::RenderedImage {
    let PhotoRender::Rendered(mut artifacts) = outcome else {
        panic!("expected source-free image");
    };
    let image = Box::new(
        artifacts
            .pop()
            .unwrap()
            .content
            .into_image()
            .expect("image"),
    );
    *image
}

fn full_option_cases(
    base: &RenderRequest,
    family: &dyn crate::render::Family,
) -> Vec<(&'static str, RenderRequest)> {
    let mut cases = vec![("reset", base.clone())];
    let mut s = base.clone();
    s.recipe.photographic.base_response = super::super::BaseResponse::Natural;
    s.recipe.photographic.tone_method = super::super::PhotographicMethod::Universal;
    assert!(s.adaptive_tone_active());
    cases.push(("adaptive", s));
    let mut s = base.clone();
    s.recipe.dehaze.amount = 0.5;
    s.recipe.dehaze.shadow = None;
    s.parameters.dehaze_estimate = true;
    cases.push(("auto-haze", s));
    let mut s = base.clone();
    s.recipe.dehaze.amount = 0.5;
    s.recipe.dehaze.shadow = Some([0.35; 3]);
    cases.push(("manual-haze", s));
    let mut s = base.clone();
    s.recipe.photographic.color_editor.master.hue = 0.3;
    s.recipe.photographic.color_editor.bands[0].lightness = 0.2;
    cases.push(("color-editor", s));
    let mut s = base.clone();
    s.recipe
        .photographic
        .color_editor
        .advanced
        .push(super::super::AdvancedColorRange {
            width: 360.,
            adjustment: crate::nodes::finish::color_editor::Adjustment {
                lightness: -0.3,
                ..Default::default()
            },
            ..Default::default()
        });
    cases.push(("advanced-color", s));
    let mut s = base.clone();
    s.recipe.tonal_ranges.shadows = 0.3;
    s.recipe.tonal_ranges.highlights = -0.4;
    s.recipe.photographic.local_contrast = 0.2;
    s.recipe.photographic.sharpening.method = super::super::PhotographicMethod::Universal;
    s.recipe.photographic.sharpening.amount = 0.6;
    cases.push(("spatial-finishing", s));
    let mut s = base.clone();
    s.recipe.reconstruction.get_or_insert_with(Default::default);
    s.recipe.merrill_banding.enabled = true;
    s.recipe.merrill_banding.method = super::super::MerrillBandingMethod::Directional;
    assert!(s.directional_banding_selected());
    cases.push(("directional", s));
    let mut s = base.clone();
    s.recipe.reconstruction.get_or_insert_with(Default::default);
    s.recipe.merrill_noise_method = super::super::MerrillNoiseMethod::MultiscaleRowsAndColumns;
    assert!(s.multiscale_noise_selected());
    cases.push(("multiscale", s.clone()));
    s.recipe.rendering = super::super::Rendering::Monochrome;
    cases.push(("mono-multiscale", s));
    let mut s = base.clone();
    s.recipe.reconstruction.get_or_insert_with(Default::default);
    s.recipe.merrill_noise_method = super::super::MerrillNoiseMethod::MultiscaleRows;
    cases.push(("multiscale-rows", s));
    let mut s = base.clone();
    s.recipe.rendering = super::super::Rendering::Monochrome;
    s.recipe.monochrome.texture.fine = 0.5;
    cases.push(("monochrome", s));
    let mut s = cases[1].1.clone();
    s.recipe.dehaze = cases[2].1.recipe.dehaze;
    s.parameters.dehaze_estimate = true;
    s.recipe.photographic.color_editor = cases[4].1.recipe.photographic.color_editor;
    s.recipe.photographic.color_editor.advanced =
        cases[5].1.recipe.photographic.color_editor.advanced;
    s.recipe.tonal_ranges = cases[6].1.recipe.tonal_ranges;
    s.recipe.photographic.local_contrast = 0.2;
    s.recipe.photographic.sharpening = cases[6].1.recipe.photographic.sharpening;
    cases.push(("combined", s.clone()));
    s.recipe.rendering = super::super::Rendering::Monochrome;
    s.recipe.monochrome.texture.fine = 0.5;
    cases.push(("mono-combined", s));
    let mut strong = cases[1].1.clone();
    strong.recipe.photographic.base_response = super::super::BaseResponse::Strong;
    assert!(strong.adaptive_tone_active());
    cases.push(("adaptive-strong", strong));
    let mut reconstruction = base.clone();
    reconstruction
        .recipe
        .reconstruction
        .get_or_insert_with(Default::default);
    cases.push(("reconstruction", reconstruction));
    let mut all = cases
        .iter()
        .find(|(name, _)| *name == "combined")
        .unwrap()
        .1
        .clone();
    all.recipe.photographic.base_response = super::super::BaseResponse::Strong;
    all.recipe
        .reconstruction
        .get_or_insert_with(Default::default);
    all.recipe.merrill_banding.enabled = true;
    all.recipe.merrill_banding.method = super::super::MerrillBandingMethod::Directional;
    all.recipe.merrill_noise_method = super::super::MerrillNoiseMethod::MultiscaleRows;
    assert!(
        all.adaptive_tone_active()
            && all.directional_banding_selected()
            && all.multiscale_noise_selected()
    );
    cases.push(("full-combined", all));
    let mut compact = base.clone();
    compact.recipe.merrill_speckles = super::super::MerrillSpeckleControls {
        method: super::super::MerrillSpeckleMethod::Compact,
        threshold: 0.2,
        size: 7,
    };
    cases.push(("compact-speckles", compact));
    let mut mono_directional = base.clone();
    mono_directional.recipe.rendering = super::super::Rendering::Monochrome;
    mono_directional
        .recipe
        .reconstruction
        .get_or_insert_with(Default::default);
    mono_directional.recipe.merrill_banding.method =
        super::super::MerrillBandingMethod::Directional;
    cases.push(("mono-directional", mono_directional));
    for (name, approach) in [
        (
            "highlight-local",
            super::super::ColorFieldApproach::LocalGradient,
        ),
        (
            "highlight-global",
            super::super::ColorFieldApproach::Faithful,
        ),
    ] {
        let mut s = base.clone();
        s.recipe.highlight_mode = super::super::HighlightMode::ColorField;
        s.recipe.color_field.approach = approach;
        cases.push((name, s.clone()));
        let mut multiscale = s.clone();
        multiscale
            .recipe
            .reconstruction
            .get_or_insert_with(Default::default);
        multiscale.recipe.merrill_noise_method = super::super::MerrillNoiseMethod::MultiscaleRows;
        cases.push((
            match approach {
                super::super::ColorFieldApproach::LocalGradient => "multiscale-highlight-local",
                super::super::ColorFieldApproach::Faithful => "multiscale-highlight-global",
            },
            multiscale.clone(),
        ));
        multiscale.recipe.merrill_banding.enabled = true;
        multiscale.recipe.merrill_banding.method = super::super::MerrillBandingMethod::Directional;
        cases.push((
            match approach {
                super::super::ColorFieldApproach::LocalGradient => "directional-highlight-local",
                super::super::ColorFieldApproach::Faithful => "directional-highlight-global",
            },
            multiscale,
        ));
        s.recipe.merrill_speckles.method = super::super::MerrillSpeckleMethod::Compact;
        cases.push((
            match approach {
                super::super::ColorFieldApproach::LocalGradient => "highlight-local-compact",
                super::super::ColorFieldApproach::Faithful => "highlight-global-compact",
            },
            s,
        ));
    }
    let mut applicable = Vec::new();
    for (name, mut settings) in cases {
        family.normalize(&mut settings.recipe);
        if !applicable.iter().any(|(_, previous)| *previous == settings) {
            applicable.push((name, settings));
        }
    }
    applicable
}

#[test]
#[ignore = "gpu originals"]
fn full_option_dependency_cuts_release_source_and_match_fresh() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let original = Source::open(&path).unwrap();
    let family = super::super::family_of(&original.metadata).unwrap();
    let mut base = family
        .editing_defaults(&original.metadata.record, super::super::Rendering::Color)
        .unwrap()
        .into_request();
    base.recipe.white_balance = family.default_white_balance(&original.metadata).unwrap();
    base.recipe.color_mode = family.default_color_mode(&original.metadata);
    drop(original);
    let engine = Engine::test_executor();
    let scales = std::env::var("SMALL_PREVIEW_SCALES").unwrap_or_else(|_| "2,4,8,16,64".into());
    let selected = std::env::var("SMALL_PREVIEW_CASE").ok();
    let mut exercised = 0;
    for divisor in scales.split(',').map(|s| s.parse::<u32>().unwrap()) {
        base.parameters.working_scale = Scale::new(divisor).unwrap();
        for (name, mut settings) in full_option_cases(&base, family) {
            if selected.as_ref().is_some_and(|selected| selected != name) {
                continue;
            }
            exercised += 1;
            let original = Arc::new(Source::open(&path).unwrap());
            let weak = Arc::downgrade(&original);
            let ReducedPreparation::Prepared(mut session) = engine
                .prepare_reduced_photo(original, &settings, || false, &mut Profile::default())
                .unwrap()
            else {
                panic!("preparation {name} at{divisor}");
            };
            assert!(
                weak.upgrade().is_none(),
                "source retained {name} at{divisor}"
            );
            // Earlier cases' preparations expire with their metadata, so only
            // this photograph's remain.
            assert!(engine.cached_preparation_bytes() < FIXTURE_PREPARATION_BYTES);
            for edit in 0..5 {
                if edit == 1 {
                    settings.recipe.exposure += 0.35;
                }
                if edit == 2 {
                    settings.recipe.white_balance_bias.warmth = 0.2;
                }
                if edit == 3
                    && session.metadata().record.family == crate::source::ProcessingFamily::Merrill
                {
                    if let Some(controls) = &mut settings.recipe.reconstruction {
                        controls.chroma = 4;
                        controls.luminance = 4;
                        controls.texture.fine = 0.5;
                    }
                }
                if edit == 4
                    && session.metadata().record.family == crate::source::ProcessingFamily::Merrill
                {
                    if settings.recipe.highlight_mode == super::super::HighlightMode::Classic {
                        settings.recipe.highlight_threshold_ev = Some(-1.);
                    } else {
                        settings.recipe.color_field.selectivity = 0.8;
                    }
                }
                let mut artifacts = match engine
                    .render_reduced_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                {
                    PhotoRender::Rendered(artifacts) => artifacts,
                    _ => panic!("source-free render {name} scale{divisor} edit{edit}"),
                };
                let artifact = artifacts.pop().unwrap();
                let verifier = engine.executor(crate::priority::Priority::Viewport);
                let mut expected = verifier
                    .render_artifacts(
                        &Source::open(&path).unwrap(),
                        &settings,
                        &["final"],
                        &mut Profile::default(),
                    )
                    .unwrap();
                let expected = expected.pop().unwrap();
                assert_eq!(
                    artifact.dehaze_estimate.map(|v| v.map(f32::to_bits)),
                    expected.dehaze_estimate.map(|v| v.map(f32::to_bits)),
                    "analysis {name} scale{divisor} edit{edit}"
                );
                let image = Box::new(artifact.content.into_image().expect("image"));
                let fresh = Box::new(expected.content.into_image().expect("image"));
                assert_eq!(
                    image.settings.parameters.working_scale, settings.parameters.working_scale,
                    "actual scale {name} scale{divisor}"
                );
                assert_eq!(
                    image.description(),
                    fresh.description(),
                    "geometry {name} scale{divisor}"
                );
                assert_eq!(image.view(), fresh.view(), "view {name} scale{divisor}");
                assert_eq!(
                    engine.readback_image(&image).unwrap(),
                    verifier.readback_image(&fresh).unwrap(),
                    "pixels {name} scale{divisor} edit{edit}"
                );
            }
            if session.metadata().record.family == crate::source::ProcessingFamily::Merrill {
                if settings.directional_banding_selected()
                    && settings.recipe.merrill_noise_method
                        == super::super::MerrillNoiseMethod::MultiscaleRows
                {
                    let mut changed = settings.clone();
                    changed.recipe.merrill_noise_method =
                        super::super::MerrillNoiseMethod::Reference;
                    assert!(
                        matches!(
                            engine
                                .render_reduced_photo(
                                    &mut session,
                                    &changed,
                                    &["final"],
                                    || false,
                                    &mut Profile::default()
                                )
                                .unwrap(),
                            PhotoRender::Rendered(_)
                        ),
                        "resized-only filter change {name} scale{divisor}"
                    );
                }
                let mut changed = settings.clone();
                // Noise-method changes can now affect only resized filtering
                // when Directional already supplies the same shield inputs.
                // White balance still changes native calibration and shielding.
                changed.recipe.white_balance = if settings.recipe.white_balance == "Incandescent" {
                    "Sunlight"
                } else {
                    "Incandescent"
                }
                .into();
                let before = engine.gpu_activity();
                assert!(
                    matches!(
                        engine
                            .render_reduced_photo(
                                &mut session,
                                &changed,
                                &["final"],
                                || false,
                                &mut Profile::default()
                            )
                            .unwrap(),
                        PhotoRender::NeedsOriginal(NeedsOriginal::UpstreamChanged)
                    ),
                    "real native dependency change {name} scale{divisor}"
                );
                assert_eq!(
                    engine.gpu_activity().dispatches,
                    before.dispatches,
                    "source preflight precedes numerical dispatch"
                );
            }
            assert!(matches!(
                engine
                    .render_reduced_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || true,
                        &mut Profile::default()
                    )
                    .unwrap(),
                PhotoRender::Superseded
            ));
            assert!(matches!(
                engine
                    .executor(crate::priority::Priority::Viewport)
                    .render_reduced_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default()
                    )
                    .unwrap(),
                PhotoRender::NeedsOriginal(NeedsOriginal::EngineChanged)
            ));
            eprintln!("exact source-free {name} scale{divisor}");
        }
    }
    assert!(exercised > 0, "no applicable option cases selected");
}

#[test]
#[ignore = "gpu originals"]
fn shared_working_set_orders_native_reduced_and_speculative_owners() {
    use crate::render::{NativePhoto, PhotoKey, Purpose, Resolution, WorkingSet};
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let source = Arc::new(Source::open(&path).unwrap());
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.working_scale = Scale::new(8).unwrap();
    let ReducedPreparation::Prepared(session) = engine
        .prepare_reduced_photo(source.clone(), &settings, || false, &mut Profile::default())
        .unwrap()
    else {
        panic!("preparation")
    };
    let mut working = WorkingSet::new();
    let reduced = PhotoKey {
        photo: 1,
        resolution: Resolution::Reduced,
    };
    let edited = PhotoKey {
        photo: 2,
        resolution: Resolution::Native,
    };
    let speculative = PhotoKey {
        photo: 3,
        resolution: Resolution::Native,
    };
    working
        .insert_reduced(1, session, &engine, Purpose::Edit)
        .unwrap();
    working
        .insert_native(2, NativePhoto::new(source.clone()), &engine, Purpose::Edit)
        .unwrap();
    working
        .insert_native(
            3,
            NativePhoto::new(source.clone()),
            &engine,
            Purpose::Speculative,
        )
        .unwrap();
    let first_native = working
        .with_native(2, |session| {
            engine.render_native_photo(
                session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
        })
        .unwrap()
        .flatten()
        .unwrap()
        .remove(0);
    let first_native = Box::new(first_native.content.into_image().expect("image"));
    assert!(working.record_use(reduced, Purpose::Edit).is_some());
    assert!(working.record_use(edited, Purpose::Edit).is_some());
    assert!(working.contains(reduced));
    let image = rendered(
        working
            .render_reduced(
                &engine,
                1,
                &settings,
                Purpose::Speculative,
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap(),
    );
    assert_eq!(working.evict_least_recent(), Some(speculative));
    assert_eq!(working.evict_least_recent(), Some(reduced));
    assert!(working.contains(edited));
    let replay = working
        .with_native(2, |session| {
            engine.render_native_photo(
                session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
        })
        .unwrap()
        .flatten()
        .unwrap()
        .remove(0);
    let replay = Box::new(replay.content.into_image().expect("image"));
    assert_eq!(
        engine.readback_image(&first_native).unwrap(),
        engine.readback_image(&replay).unwrap()
    );
    assert!(
        !engine.readback_image(&image).unwrap().is_empty(),
        "eviction preserves delivered pixels"
    );
    working.set_eviction_protected([edited]);
    assert_eq!(
        working.evict_least_recent(),
        None,
        "an eviction-protected photo is never evicted"
    );
    assert!(working.contains(edited));
}

#[test]
#[ignore = "gpu originals"]
fn eviction_protected_reduced_photo_keeps_its_sensor_data_under_pressure() {
    use crate::render::{MemoryReservation, PhotoKey, Purpose, Resolution, WorkingSet};
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let weak = Arc::downgrade(&source);
    let engine = Engine::test_executor();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.working_scale = Scale::new(2).unwrap();
    let ReducedPreparation::Prepared(session) = engine
        .prepare_reduced_photo(source, &settings, || false, &mut Profile::default())
        .unwrap()
    else {
        panic!("preparation")
    };
    assert!(
        weak.upgrade().is_none(),
        "source-free preparation must release decoded input"
    );
    let resources = session.resources();
    assert_eq!(
        resources.metadata_bytes
            + resources.owner_bytes
            + resources.cache_structure_bytes
            + resources.parameter_payload_bytes
            + resources.preparation_bytes,
        session.retained_cpu_bytes()
    );
    let sensor_data: Vec<_> = session.cache.sensor_data_buffers().cloned().collect();
    let mut working = WorkingSet::new();
    working
        .insert_reduced(7, session, &engine, Purpose::Edit)
        .unwrap();
    working.set_eviction_protected([PhotoKey {
        photo: 7,
        resolution: Resolution::Reduced,
    }]);
    let key = PhotoKey {
        photo: 7,
        resolution: Resolution::Reduced,
    };
    for exposure in [0., 0.2, 0.4] {
        settings.recipe.exposure = exposure;
        let image = rendered(
            working
                .render_reduced(
                    &engine,
                    7,
                    &settings,
                    Purpose::Edit,
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap(),
        );
        assert_eq!(
            image.settings.parameters.working_scale,
            settings.parameters.working_scale
        );
        let trim = engine.trim_memory(&mut working, 1, &MemoryReservation::default());
        assert!(trim.over_target_bytes > 0);
        assert!(working.contains(key));
        assert!(
            sensor_data.iter().all(|old| working
                .reduced(7)
                .unwrap()
                .cache
                .sensor_data_buffers()
                .any(|new| old.shares_storage(new))),
            "an eviction-protected photo keeps its sensor data under pressure"
        );
    }
    // An eviction-protected photo stays even when nothing fits.
    let trim = engine.trim_memory(&mut working, 0, &MemoryReservation::default());
    assert!(trim.evicted_photos.is_empty());
    assert!(working.contains(key));
}

#[test]
#[ignore = "gpu originals"]
fn verified_reload_preserves_main_sensor_data_and_rejects_other_origins_before_mutation() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let original = Arc::new(Source::open(&path).unwrap());
    let weak = Arc::downgrade(&original);
    let engine = Engine::test_executor();
    let family = super::super::family_of(&original.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&original.metadata.record, super::super::Rendering::Color)
        .unwrap()
        .into_request();
    settings.recipe.white_balance = family.default_white_balance(&original.metadata).unwrap();
    settings.recipe.color_mode = family.default_color_mode(&original.metadata);
    settings.parameters.working_scale = Scale::new(8).unwrap();
    settings
        .recipe
        .reconstruction
        .get_or_insert_with(Default::default)
        .banding = 4;
    let ReducedPreparation::Prepared(mut session) = engine
        .prepare_reduced_photo(original, &settings, || false, &mut Profile::default())
        .unwrap()
    else {
        panic!("preparation");
    };
    assert!(weak.upgrade().is_none());
    let _main = rendered(
        engine
            .render_reduced_photo(
                &mut session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap(),
    );
    let main_buffers: Vec<_> = session.cache.sensor_data_buffers().cloned().collect();
    assert!(!main_buffers.is_empty());
    let old_metadata = session.metadata().clone();
    let old_bytes = session.cached_bytes();
    let mut unrelated = Source::open(&path).unwrap();
    unrelated.origin = SourceOrigin::default();
    assert!(engine
        .refresh_reduced_photo(
            &mut session,
            &unrelated,
            &settings,
            || false,
            &mut Profile::default()
        )
        .is_err());
    assert_eq!(session.cached_bytes(), old_bytes);
    assert!(Arc::ptr_eq(session.metadata(), &old_metadata));
    drop(unrelated);
    settings.recipe.photographic.color_editor.master.hue = 0.3;
    let changed = engine
        .render_reduced_photo(
            &mut session,
            &settings,
            &["final"],
            || false,
            &mut Profile::default(),
        )
        .unwrap();
    assert!(
        matches!(
            changed,
            PhotoRender::Rendered(_) | PhotoRender::NeedsOriginal(NeedsOriginal::UpstreamChanged)
        ),
        "a new guide uses the retained cut or requests its actually missing native dependencies"
    );
    let reload = Arc::new(Source::open(&path).unwrap());
    let reload_weak = Arc::downgrade(&reload);
    assert_eq!(&session.origin, reload.origin());
    assert!(!Arc::ptr_eq(session.metadata(), &reload.metadata));
    assert!(engine
        .refresh_reduced_photo(
            &mut session,
            &reload,
            &settings,
            || false,
            &mut Profile::default()
        )
        .unwrap()
        .is_some());
    assert!(
        main_buffers
            .iter()
            .all(|old| session.buffers().any(|new| old.shares_storage(new))),
        "partial refresh preserves every existing valid main cut"
    );
    drop(reload);
    assert!(reload_weak.upgrade().is_none());
    let image = rendered(
        engine
            .render_reduced_photo(
                &mut session,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap(),
    );
    let verifier = engine.executor(crate::priority::Priority::Viewport);
    let fresh = verifier
        .render(
            &Source::open(&path).unwrap(),
            &settings,
            &mut Profile::default(),
        )
        .unwrap();
    assert_eq!(
        engine.readback_image(&image).unwrap(),
        verifier.readback_image(&fresh).unwrap()
    );
}

#[test]
#[ignore = "gpu originals"]
fn per_output_scale_and_reduced_roi_hint_match_whole_grid() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let source = Arc::new(Source::open(&path).unwrap());
    let weak = Arc::downgrade(&source);
    let family = super::super::family_of(&source.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&source.metadata.record, super::super::Rendering::Color)
        .unwrap()
        .into_request();
    settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
    settings.recipe.color_mode = family.default_color_mode(&source.metadata);
    settings.parameters.working_scale = Scale::new(8).unwrap();
    settings.recipe.photographic.color_editor.master.lightness = 0.2;
    let mut region = settings.clone();
    region.parameters.preview_region = Some([100, 100, 300, 300]);
    let engine = Engine::test_executor();
    let native_names: &[&str] = match source.metadata.record.family {
        crate::source::ProcessingFamily::Merrill | crate::source::ProcessingFamily::Classic => {
            &["sensor.layers", "calibration.layers"]
        }
        crate::source::ProcessingFamily::Quattro => &[
            "sensor.rgb",
            "sensor.blue",
            "extraction.rgb",
            "extraction.blue",
        ],
    };
    let mut names = native_names.to_vec();
    names.extend(["linear.base", "final"]);
    let mut artifacts = engine
        .render_artifacts(&source, &region, &names, &mut Profile::default())
        .unwrap();
    let artifact = artifacts.pop().unwrap();
    assert_eq!(
        artifact.settings.parameters.working_scale,
        settings.parameters.working_scale
    );
    assert!(
        artifact.settings.parameters.preview_region.is_none(),
        "reduced ROI hint reports whole-grid coverage"
    );
    let linear = artifacts.pop().unwrap();
    let expected_linear = engine
        .render_artifacts(
            &source,
            &settings,
            &["linear.base"],
            &mut Profile::default(),
        )
        .unwrap()
        .pop()
        .unwrap();
    let (
        crate::inspection::Content::Image(linear),
        crate::inspection::Content::Image(expected_linear),
    ) = (linear.content, expected_linear.content)
    else {
        panic!("linear images")
    };
    assert_eq!(
        linear.settings.parameters.working_scale,
        settings.parameters.working_scale
    );
    assert_eq!(
        linear.view(),
        expected_linear.view(),
        "working-grid framing is independent of later camera framing"
    );
    assert_eq!(
        engine.readback_image(&linear).unwrap(),
        engine.readback_image(&expected_linear).unwrap()
    );
    let mut native_settings = settings.clone();
    native_settings.parameters.working_scale = Scale::NATIVE;
    let native_expected = engine
        .render_artifacts(
            &source,
            &native_settings,
            native_names,
            &mut Profile::default(),
        )
        .unwrap();
    for (native, expected) in artifacts.into_iter().zip(native_expected) {
        assert_eq!(
            native.settings.parameters.working_scale,
            Scale::NATIVE,
            "{} reports its own grid",
            native.name
        );
        let (
            crate::inspection::Content::Image(native),
            crate::inspection::Content::Image(expected),
        ) = (native.content, expected.content)
        else {
            panic!("native images")
        };
        assert_eq!(native.description(), expected.description());
        assert_eq!(
            native.uncropped_view(),
            expected.uncropped_view(),
            "native output cannot inherit the small final frame"
        );
        assert_eq!(native.view(), expected.view());
        assert_eq!(
            engine.readback_image(&native).unwrap(),
            engine.readback_image(&expected).unwrap()
        );
    }
    let image = Box::new(artifact.content.into_image().expect("image"));
    let expected = engine
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    assert_eq!(
        engine.readback_image(&image).unwrap(),
        engine.readback_image(&expected).unwrap()
    );
    let mut cropped_native = native_settings;
    cropped_native.recipe.crop.bounds = [0.1, 0.1, 0.9, 0.9];
    let mut mixed_region = cropped_native.clone();
    mixed_region.parameters.preview_region = Some([100, 100, 300, 300]);
    let mixed = engine
        .render_artifacts(&source, &mixed_region, &names, &mut Profile::default())
        .unwrap()
        .pop()
        .unwrap();
    assert!(
        mixed.settings.parameters.preview_region.is_none(),
        "a whole mixed-output graph cannot claim regional coverage"
    );
    let mixed = Box::new(mixed.content.into_image().expect("image"));
    let whole = engine
        .render(&source, &cropped_native, &mut Profile::default())
        .unwrap();
    assert_eq!(
        mixed.view(),
        whole.view(),
        "ignored Native ROI must not suppress the saved crop"
    );
    assert_eq!(
        engine.readback_image(&mixed).unwrap(),
        engine.readback_image(&whole).unwrap()
    );
    let ReducedPreparation::Prepared(mut session) = engine
        .prepare_reduced_photo(source, &region, || false, &mut Profile::default())
        .unwrap()
    else {
        panic!("ROI execution hint must not exclude source-free ownership");
    };
    assert!(weak.upgrade().is_none());
    let retained = rendered(
        engine
            .render_reduced_photo(
                &mut session,
                &region,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap(),
    );
    assert_eq!(
        retained.settings.parameters.working_scale,
        settings.parameters.working_scale
    );
    assert!(retained.settings.parameters.preview_region.is_none());
    assert_eq!(
        engine.readback_image(&retained).unwrap(),
        engine.readback_image(&expected).unwrap()
    );
}

#[test]
#[ignore = "gpu originals"]
fn every_camera_white_balance_matches_source_free_and_fresh_at_native_and_reduced_scales() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let original = Source::open(&path).unwrap();
    let family = super::super::family_of(&original.metadata).unwrap();
    let mut settings = family
        .editing_defaults(&original.metadata.record, super::super::Rendering::Color)
        .unwrap()
        .into_request();
    settings.recipe.color_mode = family.default_color_mode(&original.metadata);
    let choices = original.metadata.record.offers.white_balances.clone();
    assert!(!choices.is_empty());
    drop(original);
    let engine = Engine::test_executor();
    let scales = std::env::var("WHITE_BALANCE_SCALES").unwrap_or_else(|_| "1,2,8,64".into());
    for divisor in scales.split(',').map(|s| s.parse::<u32>().unwrap()) {
        settings.parameters.working_scale = Scale::new(divisor).unwrap();
        for white_balance in &choices {
            settings.recipe.white_balance = white_balance.clone();
            let source = Arc::new(Source::open(&path).unwrap());
            let weak = Arc::downgrade(&source);
            let ReducedPreparation::Prepared(mut session) = engine
                .prepare_reduced_photo(source, &settings, || false, &mut Profile::default())
                .unwrap_or_else(|error| {
                    panic!("white balance {white_balance} scale{divisor}: {error}")
                })
            else {
                panic!("superseded");
            };
            assert!(weak.upgrade().is_none());
            engine.clear_preparation();
            let image = rendered(
                engine
                    .render_reduced_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap_or_else(|error| {
                        panic!("source-free white balance {white_balance} scale{divisor}: {error}")
                    }),
            );
            assert_eq!(
                image.settings.parameters.working_scale,
                settings.parameters.working_scale
            );
            let verifier = engine.executor(crate::priority::Priority::Viewport);
            let fresh = verifier
                .render(
                    &Source::open(&path).unwrap(),
                    &settings,
                    &mut Profile::default(),
                )
                .unwrap_or_else(|error| {
                    panic!("native source white balance {white_balance} scale{divisor}: {error}")
                });
            assert_eq!(
                engine.readback_image(&image).unwrap(),
                verifier.readback_image(&fresh).unwrap(),
                "white balance {white_balance} scale{divisor}"
            );
            eprintln!("exact source-free white balance {white_balance} scale{divisor}");
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn reduced_as_shot_renders_the_recorded_presets() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let metadata = Source::open(&path).unwrap().metadata.clone();
    let mut as_shot = crate::render::camera_settings(&metadata.record, None)
        .unwrap()
        .into_request();
    as_shot.parameters.working_scale = Scale::new(4).unwrap();
    let named = crate::render::RenderRequest {
        recipe: as_shot.recipe.with_camera_choices(&metadata).into_owned(),
        parameters: as_shot.parameters.clone(),
    };
    assert_ne!(as_shot, named, "fixture must record its choices");
    let engine = Engine::test_executor();
    let render = |settings: &RenderRequest| {
        let source = Arc::new(Source::open(&path).unwrap());
        let ReducedPreparation::Prepared(mut session) = engine
            .prepare_reduced_photo(source, settings, || false, &mut Profile::default())
            .unwrap()
        else {
            panic!("reduced preparation");
        };
        let image = rendered(
            engine
                .render_reduced_photo(
                    &mut session,
                    settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap(),
        );
        engine.readback_image(&image).unwrap()
    };
    assert_eq!(render(&as_shot), render(&named));
}
