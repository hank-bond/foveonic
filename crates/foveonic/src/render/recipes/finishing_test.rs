//! Checks shared editing across original camera families, caches and export boundaries.
use super::*;
use crate::gpu::shader;
use crate::render::Engine;
use crate::{
    profile::Profile,
    render::{NativePhoto, PhotographicMethod, Rendering, Scale},
    source::{ProcessingFamily, Source},
};
use std::sync::Arc;

#[test]
fn saturation_inspection_requires_an_active_stage() {
    use crate::{color_space::ColorSpace, graph::Graph};
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.photographic.saturation_method = Method::Reference;
    let mut graph = Graph::default();
    let space = ColorSpace::Srgb;
    let input = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::ToneMappedRgb(space),
            }
            .into(),
            &[],
        )
        .unwrap();
    let neutral = super::super::saturation(&mut graph, input, space, &settings).unwrap();
    assert_eq!(neutral, input);
    assert!(!super::super::requested(&graph, &["saturation.rgb"]));

    settings.recipe.saturation = 1.5;
    let active = super::super::saturation(&mut graph, input, space, &settings).unwrap();
    assert_eq!(graph.outputs[active].name, "saturation.rgb");
    assert_eq!(graph.outputs[active].data, DataType::ToneMappedRgb(space));
}

#[test]
fn tone_selection_bypasses_inactive_controls_without_overwriting_them() {
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.tone.shadows = 0.4;
    settings.recipe.tone.highlights = -0.3;
    settings.recipe.tonal_ranges.shadows = 0.6;
    settings.recipe.photographic.local_contrast = 0.2;
    settings.recipe.photographic.brightness = 0.3;
    for method in [Method::Reference, Method::Universal, Method::Reference] {
        settings.recipe.photographic.tone_method = method;
        let saved = settings.clone();
        let effective = settings.active_tone_settings();
        if method == Method::Reference {
            assert!(effective.recipe.tonal_ranges.is_neutral());
            assert_eq!(effective.recipe.photographic.local_contrast, 0.);
            assert_eq!(effective.recipe.photographic.brightness, 0.);
            assert_eq!(effective.recipe.tone, settings.recipe.tone);
        } else {
            assert_eq!(effective.recipe.tone.shadows, 0.);
            assert_eq!(effective.recipe.tone.highlights, 0.);
            assert_eq!(effective.recipe.tonal_ranges, settings.recipe.tonal_ranges);
            assert_eq!(effective.recipe.photographic.local_contrast, 0.2);
            assert_eq!(effective.recipe.photographic.brightness, 0.3);
        }
        assert_eq!(settings, saved);
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_tone_method_ignores_inactive_edits_in_the_rendered_result() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        for method in [Method::Reference, Method::Universal] {
            settings.recipe.photographic.tone_method = method;
            let baseline = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            let mut hidden = settings.clone();
            if method == Method::Reference {
                hidden.recipe.tonal_ranges.shadows = 0.7;
                hidden.recipe.photographic.local_contrast = 0.8;
            } else {
                hidden.recipe.tone.shadows = 0.7;
                hidden.recipe.tone.highlights = -0.6;
            }
            let image = engine
                .render(&source, &hidden, &mut Profile::default())
                .unwrap();
            assert!(
                engine.readback_image(&baseline).unwrap() == engine.readback_image(&image).unwrap(),
                "hidden controls affected {rendering:?} {method:?}"
            );
        }
    }
}

fn session_image(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
    profile: &mut Profile,
) -> crate::image::RenderedImage {
    let mut artifacts = engine
        .render_native_photo(session, settings, &["final"], || false, profile)
        .unwrap()
        .unwrap();
    let image = Box::new(artifacts.remove(0).content.into_image().expect("image"));
    *image
}

#[test]
#[ignore = "gpu originals"]
fn gpu_adaptive_regions_use_whole_analysis_and_match_whole_pixels() {
    use crate::render::BaseResponse;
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
    settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
    for response in [BaseResponse::Natural, BaseResponse::Strong] {
        settings.recipe.photographic.base_response = response;
        assert!(settings.regional_preview_available(&source.metadata));
        let mut session = NativePhoto::new(source.clone());
        for edit in 0..2 {
            settings.recipe.exposure = edit as f32 * 0.35;
            settings.recipe.photographic.local_contrast = edit as f32 * 0.2;
            settings.recipe.tonal_ranges.shadows = edit as f32 * 0.15;
            settings.parameters.preview_region = None;
            let full = engine
                .render_samples(&source, &settings, &mut Profile::default())
                .unwrap();
            let full_bytes = engine.readback_image(&full).unwrap();
            let [w, h] = full.uncropped_view().extent;
            for [x, y] in [[0, 0], [w / 2 + 3, h / 2 + 5], [w - 321, h - 239]] {
                let rect = [x, y, x + 321, y + 239];
                settings.parameters.preview_region = Some(rect);
                let region =
                    session_image(&engine, &mut session, &settings, &mut Profile::default());
                assert_eq!(
                    region.settings.parameters.preview_region,
                    Some(rect),
                    "Whole fallback"
                );
                assert_eq!(region.view().extent, [321, 239]);
                let [l, t, r, b] = region.view().crop;
                let crop_extent = if region.view().rotation.is_multiple_of(180) {
                    [r - l, b - t]
                } else {
                    [b - t, r - l]
                };
                assert_eq!(crop_extent, [321, 239]);
                assert!(
                    region.description().extent != full.description().extent,
                    "Whole backing buffer"
                );
                let bytes = engine.readback_image(&region).unwrap();
                let mut maximum = 0_f32;
                for yy in 0..239 {
                    for xx in 0..321 {
                        for (a, b) in view_pixel(&region, &bytes, xx, yy)
                            .into_iter()
                            .zip(view_pixel(&full, &full_bytes, x + xx, y + yy))
                        {
                            assert!(a.is_finite() && b.is_finite());
                            maximum = maximum.max((a - b).abs());
                        }
                    }
                }
                eprintln!("adaptive {response:?} edit {edit} rect {rect:?}: max {maximum}");
                assert!(maximum < 0.0001, "adaptive regional mismatch: {maximum}");
            }
        }
    }
}
#[test]
#[ignore = "gpu originals"]
fn gpu_shared_finishing_original_color_mono_cache_and_dng() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        if settings.recipe.white_balance.is_empty() {
            settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        }
        if settings.recipe.color_mode.is_empty() {
            settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        }
        settings.recipe.rendering = rendering;
        settings.validate_for_camera(&source.metadata).unwrap();
        let reference = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        let baseline = engine.readback_image(&reference).unwrap();
        drop(reference);
        // Universal neutral tone retains the camera appearance exactly.
        let mut neutral = settings.clone();
        neutral.recipe.photographic.tone_method = PhotographicMethod::Universal;
        let image = engine
            .render(&source, &neutral, &mut Profile::default())
            .unwrap();
        assert!(
            engine.readback_image(&image).unwrap() == baseline,
            "neutral universal tone"
        );
        drop(image);
        drop(baseline);
        let dng = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        let dng_bytes = engine.readback_image(&dng).unwrap();
        drop(dng);
        settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
        settings.recipe.tone.contrast = 0.4;
        settings.recipe.saturation = 1.3;
        settings.recipe.tonal_ranges.shadows = 0.3;
        settings.recipe.tonal_ranges.highlights = -0.25;
        settings.recipe.photographic.local_contrast = 0.3;
        settings.recipe.detail.sharpening.method = PhotographicMethod::Universal;
        settings.recipe.detail.sharpening.universal.amount = 0.6;
        if rendering == Rendering::Monochrome {
            settings.recipe.photographic.color_editor =
                crate::render::ColorEditorControls::from_lightness([
                    0.3,
                    (0.3 + 0.1) * 0.5,
                    0.1,
                    -0.2,
                    0.,
                    -0.4,
                    (-0.4 + 0.) * 0.5,
                    0.,
                ]);
        }
        settings.validate_for_camera(&source.metadata).unwrap();
        let mut session = NativePhoto::new(source.clone());
        let image = session_image(&engine, &mut session, &settings, &mut Profile::default());
        let first = engine.readback_image(&image).unwrap();
        drop(image);
        assert!(bytemuck::cast_slice::<u8, f32>(&first)
            .iter()
            .all(|v| v.is_finite()));
        let fresh = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert!(
            engine.readback_image(&fresh).unwrap() == first,
            "initial cache/fresh"
        );
        drop(fresh);
        drop(first);
        settings.recipe.detail.sharpening.universal.amount = 0.8;
        let image = session_image(&engine, &mut session, &settings, &mut Profile::default());
        let cached = engine.readback_image(&image).unwrap();
        drop(image);
        let fresh = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert!(
            engine.readback_image(&fresh).unwrap() == cached,
            "edited cache/fresh"
        );
        drop(fresh);
        drop(cached);
        if rendering == Rendering::Monochrome {
            settings.recipe.photographic.color_editor.bands[0].lightness = 0.5;
            let mut profile = Profile::new(crate::profile::Mode::Wall);
            let image = session_image(&engine, &mut session, &settings, &mut profile);
            drop(image);
            assert!(
                !profile.host.iter().any(|t| t.stage == "submit calibration"),
                "guide should be cached: {:?}",
                profile.host
            );
        }
        // Neutral spatial edits preserve the established technical DNG base.
        let ordinary = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        settings.recipe.tone = ordinary.recipe.tone;
        settings.recipe.saturation = ordinary.recipe.saturation;
        settings.recipe.tonal_ranges = ordinary.recipe.tonal_ranges;
        settings.recipe.photographic.color_editor = Default::default();
        settings.recipe.photographic.local_contrast = 0.;
        settings.recipe.detail.sharpening = ordinary.recipe.detail.sharpening;
        let dng = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        assert!(
            engine.readback_image(&dng).unwrap() == dng_bytes,
            "DNG boundary"
        );
        drop(dng);
        settings.parameters.working_scale = Scale::new(2).unwrap();
        let image = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert!(engine.readback_image(&image).is_ok());
    }
}

fn view_pixel(image: &crate::image::RenderedImage, bytes: &[u8], x: u32, y: u32) -> [f32; 3] {
    let view = image.view();
    let [l, t, r, b] = view.crop;
    let [x, y] = match view.rotation {
        0 => [l + x, t + y],
        90 => [l + y, b - 1 - x],
        180 => [r - 1 - x, b - 1 - y],
        270 => [r - 1 - y, t + x],
        _ => panic!("rotation"),
    };
    let offset = ((y * image.description().extent[0] + x) * 3) as usize;
    bytemuck::cast_slice::<u8, f32>(bytes)[offset..offset + 3]
        .try_into()
        .unwrap()
}

/// Accepted differences, in tone-mapped units from 0 to 1, between a Speed
/// patch and the Speed whole render of the same pixels. On four maintained
/// photographs the largest observed means were 0.0011 inside the frame and
/// 0.019 at a corner, and the largest single difference was 0.054 on a
/// specular highlight. Corners differ most because the two guides see
/// different amounts of sensor border.
const SPEED_INTERIOR_MEAN_DIFFERENCE: f64 = 0.002;
const SPEED_CORNER_MEAN_DIFFERENCE: f64 = 0.03;
const SPEED_MAXIMUM_DIFFERENCE: f32 = 0.1;

#[test]
#[ignore = "gpu originals"]
fn gpu_adaptive_hdr_cold_regions_pan_and_continue_to_whole() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    for policy in [
        crate::render::ProcessingQuality::Quality,
        crate::render::ProcessingQuality::Speed,
    ] {
        for rendering in [Rendering::Color, Rendering::Monochrome] {
            for response in [
                crate::render::BaseResponse::Camera,
                crate::render::BaseResponse::Natural,
            ] {
                let mut settings = family
                    .editing_defaults(&source.metadata.record, rendering)
                    .unwrap()
                    .into_request();
                settings.recipe.white_balance =
                    family.default_white_balance(&source.metadata).unwrap();
                settings.recipe.color_mode = family.default_color_mode(&source.metadata);
                settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
                settings.parameters.processing_quality = policy;
                settings.recipe.photographic.base_response = response;
                settings.recipe.tonal_ranges.blacks = 0.23;
                settings.recipe.tonal_ranges.whites = -1.;
                settings.recipe.exposure = -0.15;
                assert!(settings.regional_preview_available(&source.metadata));

                let whole = engine
                    .render(&source, &settings, &mut Profile::default())
                    .unwrap();
                let whole_bytes = engine.readback_image(&whole).unwrap();
                let [width, height] = whole.view().extent;
                let check_region = |region: &crate::image::RenderedImage, rect: [u32; 4]| {
                    assert_eq!(
                        region.settings().parameters.preview_region,
                        Some(rect),
                        "Whole fallback"
                    );
                    assert_eq!(region.view().extent, [321, 239]);
                    let bytes = engine.readback_image(region).unwrap();
                    let mut maximum = 0_f32;
                    let mut total = 0_f64;
                    for y in 0..239 {
                        for x in 0..321 {
                            for (actual, expected) in view_pixel(region, &bytes, x, y)
                                .into_iter()
                                .zip(view_pixel(&whole, &whole_bytes, x + rect[0], y + rect[1]))
                            {
                                assert!(actual.is_finite() && expected.is_finite());
                                let difference = (actual - expected).abs();
                                maximum = maximum.max(difference);
                                total += f64::from(difference);
                            }
                        }
                    }
                    let mean = total / f64::from(321 * 239 * 3);
                    // A Speed patch builds its whole-photo images from the
                    // camera, while a Speed whole render pools them. They are
                    // close but not the same pixels.
                    let pooled = policy == crate::render::ProcessingQuality::Speed;
                    let corner = rect[0] == 0 || rect[2] == width;
                    let mean_limit = if corner {
                        SPEED_CORNER_MEAN_DIFFERENCE
                    } else {
                        SPEED_INTERIOR_MEAN_DIFFERENCE
                    };
                    assert!(
                        if pooled {
                            mean < mean_limit && maximum < SPEED_MAXIMUM_DIFFERENCE
                        } else {
                            maximum < 0.0001
                        },
                        "Adaptive/HDR {policy:?}/{rendering:?}/{response:?} region {rect:?}: maximum {maximum}, mean {mean}"
                    );
                    bytes
                };

                // This session has no Whole checkpoint. A broader cached result must not
                // conceal missing support on the first regional request.
                let mut session = NativePhoto::new(source.clone());
                let first_rect = [
                    width / 2 + 3,
                    height / 2 + 5,
                    width / 2 + 324,
                    height / 2 + 244,
                ];
                settings.parameters.preview_region = Some(first_rect);
                let first =
                    session_image(&engine, &mut session, &settings, &mut Profile::default());
                let first_bytes = check_region(&first, first_rect);
                for [x, y] in [[0, 0], [width - 321, height - 239]] {
                    let rect = [x, y, x + 321, y + 239];
                    settings.parameters.preview_region = Some(rect);
                    let region =
                        session_image(&engine, &mut session, &settings, &mut Profile::default());
                    check_region(&region, rect);
                }
                settings.parameters.preview_region = None;
                let continuation =
                    session_image(&engine, &mut session, &settings, &mut Profile::default());
                assert_eq!(continuation.view(), whole.view());
                assert!(engine.readback_image(&continuation).unwrap() == whole_bytes);
                settings.parameters.preview_region = Some(first_rect);
                let revisited =
                    session_image(&engine, &mut session, &settings, &mut Profile::default());
                check_region(&revisited, first_rect);
                assert!(engine.readback_image(&first).unwrap() == first_bytes);
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_adaptive_runs_one_fit_per_render_reuses_it_on_pan_and_refits_on_exposure() {
    use crate::profile::Mode;
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let caps = crate::render::family_of(&source.metadata).unwrap();
    for policy in [
        crate::render::ProcessingQuality::Quality,
        crate::render::ProcessingQuality::Speed,
    ] {
        let mut settings = caps
            .editing_defaults(&source.metadata.record, Rendering::Color)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = caps.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = caps.default_color_mode(&source.metadata);
        settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
        settings.recipe.photographic.base_response = crate::render::BaseResponse::Natural;
        settings.parameters.processing_quality = policy;
        // Tonal Ranges builds its own whole-photo branch on a patch. That
        // branch must share the main render's fit rather than add one.
        settings.recipe.tonal_ranges.shadows = 0.3;
        assert!(settings.regional_preview_available(&source.metadata));
        let stages = |settings: &RenderRequest, session: &mut NativePhoto| {
            let mut profile = Profile::new(Mode::Gpu);
            session_image(&engine, session, settings, &mut profile);
            profile.gpu
        };
        let fits = |stages: &[crate::profile::GpuTiming]| {
            stages
                .iter()
                .filter(|t| t.stage == shader::finish::adaptive_tone::HISTOGRAM.label())
                .count()
        };
        let fitted = |stages: &[crate::profile::GpuTiming]| fits(stages) > 0;
        settings.parameters.preview_region = None;
        let whole = stages(&settings, &mut NativePhoto::new(source.clone()));
        assert_eq!(
            fits(&whole),
            1,
            "{policy:?} whole render ran more than one fit"
        );
        let mut session = NativePhoto::new(source.clone());
        settings.parameters.preview_region = Some([400, 300, 721, 539]);
        let first = stages(&settings, &mut session);
        assert_eq!(fits(&first), 1, "{policy:?} patch ran more than one fit");
        let applied = |stages: &[crate::profile::GpuTiming]| {
            stages.iter().any(|t| {
                t.stage == shader::finish::adaptive_gain::MAIN.label()
                    || t.stage == shader::finish::adaptive_gain_same_grid::MAIN.label()
            })
        };

        settings.parameters.preview_region = Some([900, 700, 1221, 939]);
        let pan = stages(&settings, &mut session);
        assert!(applied(&pan), "{policy:?} pan did not apply the response");
        assert!(!fitted(&pan), "{policy:?} pan repeated the scene fit");

        settings.recipe.exposure = -0.2;
        let edit = stages(&settings, &mut session);
        assert!(fitted(&edit), "{policy:?} Exposure did not refit");
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_shared_spatial_finishing_matches_full_and_regional_views() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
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
    settings.recipe.photographic.color_editor =
        crate::render::ColorEditorControls::from_lightness([
            0.2,
            (0.2 + 0.) * 0.5,
            0.,
            -0.1,
            0.,
            0.15,
            (0.15 + 0.) * 0.5,
            0.,
        ]);
    settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
    settings.recipe.photographic.color_editor.master.hue = 0.3;
    settings.recipe.photographic.color_editor.master.saturation = -0.2;
    settings.recipe.photographic.brightness = 0.25;
    settings.recipe.photographic.local_contrast = 0.4;
    settings.recipe.detail.sharpening.method = PhotographicMethod::Universal;
    settings.recipe.detail.sharpening.universal.amount = 0.8;
    settings.recipe.tone.contrast = 0.4;
    settings.recipe.photographic.saturation_method = PhotographicMethod::Universal;
    settings.recipe.photographic.perceptual.saturation = 0.3;
    settings.recipe.photographic.perceptual.contrast = -0.4;
    settings.recipe.photographic.perceptual.bands[0].saturation = -0.2;
    settings.recipe.tonal_ranges.shadows = 0.4;
    settings.recipe.tonal_ranges.highlights = -0.3;
    let full = engine
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    let full_bytes = engine.readback_image(&full).unwrap();
    let [w, h] = full.view().extent;
    let mut session = NativePhoto::new(source.clone());
    settings.parameters.working_scale = Scale::new(2).unwrap();
    let overview = session_image(&engine, &mut session, &settings, &mut Profile::default());
    engine
        .view_texture(&overview, None, &mut Profile::default())
        .unwrap();
    drop(overview);
    settings.parameters.working_scale = Scale::NATIVE;
    for (index, [x, y]) in [[0, 0], [w / 2, h / 2], [w - 320, h - 240]]
        .into_iter()
        .enumerate()
    {
        let rect = [x, y, x + 320, y + 240];
        settings.parameters.preview_region = Some(rect);
        let region = session_image(&engine, &mut session, &settings, &mut Profile::default());
        assert_eq!(region.view().extent, [320, 240]);
        let bytes = engine.readback_image(&region).unwrap();
        let mut maximum = 0_f32;
        let mut sum = 0_f64;
        let mut count = 0;
        for yy in 0..240 {
            for xx in 0..320 {
                for (a, b) in view_pixel(&region, &bytes, xx, yy)
                    .into_iter()
                    .zip(view_pixel(&full, &full_bytes, x + xx, y + yy))
                {
                    let error = (a - b).abs();
                    maximum = maximum.max(error);
                    sum += f64::from(error);
                    count += 1;
                }
            }
        }
        eprintln!(
            "shared region {x},{y}: max {maximum}, mean {}",
            sum / count as f64
        );
        assert!(
            maximum < 0.0001,
            "regional mismatch at {x},{y}: max {maximum}, mean {}",
            sum / count as f64
        );
        if index == 0 {
            settings.parameters.preview_region = None;
            let mut profile = Profile::new(crate::profile::Mode::Wall);
            let continuation = session_image(&engine, &mut session, &settings, &mut profile);
            assert!(
                engine.readback_image(&continuation).unwrap() == full_bytes,
                "Smart whole-frame continuation"
            );
            assert!(
                !profile
                    .host
                    .iter()
                    .any(|t| matches!(t.stage, "submit calibration" | "extract sensor phases")),
                "continuation repeated sensor work: {:?}",
                profile.host
            );
        }
    }
    if source.metadata.record.family == ProcessingFamily::Merrill {
        settings.parameters.preview_region = None;
        settings.recipe.tonal_ranges = Default::default();
        settings.recipe.photographic.local_contrast = 0.;
        let full = engine
            .render_samples(&source, &settings, &mut Profile::default())
            .unwrap();
        let bytes = engine.readback_image(&full).unwrap();
        settings.parameters.preview_region = Some([w / 2, h / 2, w / 2 + 320, h / 2 + 240]);
        let region = engine
            .render_samples(&source, &settings, &mut Profile::default())
            .unwrap();
        let small = engine.readback_image(&region).unwrap();
        assert!(
            region.description().extent[0] < 640 && region.description().extent[1] < 640,
            "sharpen-only viewport reserved excessive support: {:?}",
            region.description().extent
        );
        for y in 0..240 {
            for x in 0..320 {
                assert_eq!(
                    view_pixel(&region, &small, x, y),
                    view_pixel(&full, &bytes, w / 2 + x, h / 2 + y)
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_monochrome_color_editor_regions_match_whole_pixels() {
    // A Monochrome patch keeps more filter context than the color guide's patch.
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let capabilities = crate::render::family_of(&source.metadata).unwrap();
    let mut basic = capabilities
        .editing_defaults(&source.metadata.record, Rendering::Monochrome)
        .unwrap()
        .into_request();
    basic.parameters.processing_quality = crate::render::ProcessingQuality::Quality;
    basic.recipe.color_editor_enabled = true;
    basic.recipe.photographic.color_editor =
        crate::render::ColorEditorControls::from_lightness([0.4, 0., 0., -0.3, 0., 0., 0., 0.]);
    // An Advanced range alone, with no other spatial edit reserving context.
    let mut advanced = basic.clone();
    advanced.recipe.photographic.color_editor = Default::default();
    advanced
        .recipe
        .photographic
        .color_editor
        .advanced
        .push(Default::default());
    advanced.recipe.photographic.color_editor.advanced.ranges[0]
        .adjustment
        .lightness = 0.4;
    advanced.recipe.detail.sharpening.enabled = false;
    for mut settings in [basic, advanced] {
        let full = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        let full_bytes = engine.readback_image(&full).unwrap();
        let [w, h] = full.view().extent;
        for [x, y] in [[0, 0], [w / 2, h / 2], [w - 320, h - 240]] {
            settings.parameters.preview_region = Some([x, y, x + 320, y + 240]);
            let region = engine
                .render_samples(&source, &settings, &mut Profile::default())
                .unwrap();
            let bytes = engine.readback_image(&region).unwrap();
            for yy in 0..240 {
                for xx in 0..320 {
                    assert_eq!(
                        view_pixel(&region, &bytes, xx, yy),
                        view_pixel(&full, &full_bytes, x + xx, y + yy),
                        "Monochrome Color Editor region at {x},{y}"
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_merrill_color_sensitivity_matches_baked_dng_and_keeps_guide_independent() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut canonical_guide = None;
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = family
            .editing_defaults(&source.metadata.record, rendering)
            .unwrap()
            .into_request();
        settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.recipe.color_mode = family.default_color_mode(&source.metadata);
        let plain = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        let plain_bytes = engine.readback_image(&plain).unwrap();
        drop(plain);
        settings.recipe.photographic.color_editor =
            crate::render::ColorEditorControls::from_lightness([
                0.3,
                (0.3 + -0.1) * 0.5,
                -0.1,
                0.1,
                0.,
                -0.2,
                (-0.2 + 0.1) * 0.5,
                0.1,
            ]);
        let names = [
            "color-editor.input",
            "color-editor.rgb",
            "color-editor.guide",
        ];
        let mut artifacts = engine
            .render_artifacts(&source, &settings, &names, &mut Profile::default())
            .unwrap();
        let mut buffers = Vec::new();
        for artifact in artifacts.drain(..) {
            let image = Box::new(artifact.content.into_image().expect("image"));
            buffers.push(engine.readback_image(&image).unwrap());
        }
        if let Some(guide) = &canonical_guide {
            assert!(
                *guide == buffers[2],
                "same classifier in both rendering modes"
            );
        } else {
            canonical_guide = Some(buffers[2].clone());
        }
        let before: &[f32] = bytemuck::cast_slice(&buffers[0]);
        let after: &[f32] = bytemuck::cast_slice(&buffers[1]);
        let baked = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        let baked_bytes = engine.readback_image(&baked).unwrap();
        drop(baked);
        assert!(
            plain_bytes != baked_bytes,
            "DNG must bake active sensitivity"
        );
        let plain: &[f32] = bytemuck::cast_slice(&plain_bytes);
        let baked: &[f32] = bytemuck::cast_slice(&baked_bytes);
        for i in (0..plain.len()).step_by(37) {
            if before[i].abs() > 0.1 {
                let expected = plain[i] * (after[i] / before[i]);
                assert!(
                    (baked[i] - expected).abs() < 0.02 + expected.abs() * 0.000001,
                    "preview/DNG gain at {i}: {} vs {expected}",
                    baked[i]
                );
            }
        }
        let mut session = NativePhoto::new(source.clone());
        let _ = session_image(&engine, &mut session, &settings, &mut Profile::default());
        settings.recipe.photographic.color_editor.bands[0].lightness = 0.5;
        let mut profile = Profile::new(crate::profile::Mode::Wall);
        let cached = session_image(&engine, &mut session, &settings, &mut profile);
        assert!(
            !profile.host.iter().any(|t| matches!(
                t.stage,
                "submit calibration" | "submit reference noise base"
            )),
            "sensitivity edit rebuilt its inputs: {:?}",
            profile.host
        );
        let fresh = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert!(engine.readback_image(&cached).unwrap() == engine.readback_image(&fresh).unwrap());
        drop(cached);
        drop(fresh);
        let active = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        let active_bytes = engine.readback_image(&active).unwrap();
        settings.recipe.tone_enabled = false;
        let tone_bypass = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        assert!(
            active_bytes == engine.readback_image(&tone_bypass).unwrap(),
            "Tone bypass preserves the independent Color Editor"
        );
        settings.recipe.color_editor_enabled = false;
        let bypass = engine
            .render_dng_base(&source, &settings, &mut Profile::default())
            .unwrap();
        assert!(
            plain_bytes == engine.readback_image(&bypass).unwrap(),
            "Color Editor bypass excludes sensitivity from DNG"
        );
        settings.recipe.color_editor_enabled = true;
        if rendering == Rendering::Color {
            settings.recipe.tone_enabled = true;
            settings.parameters.working_scale = Scale::new(2).unwrap();
            let image = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            assert!(
                bytemuck::cast_slice::<u8, f32>(&engine.readback_image(&image).unwrap())
                    .iter()
                    .all(|v| v.is_finite())
            );
            let dng = engine
                .render_dng_base(&source, &settings, &mut Profile::default())
                .unwrap();
            assert_eq!(dng.description().extent, {
                // A Merrill base stores its image frame, not the whole sensor.
                let frame = crate::nodes::sensor::merrill_areas::frame(&source.metadata).unwrap();
                [frame[2] - frame[0], frame[3] - frame[1]]
            });
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_rotated_regions_match_sampled_whole_view() {
    let source =
        Arc::new(Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap());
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
    settings.recipe.crop.bounds = [0.12, 0.17, 0.89, 0.92];
    let mut session = NativePhoto::new(source.clone());
    let read = |image: &crate::image::RenderedImage| {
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
    for (rendering, response) in [
        (Rendering::Color, crate::render::BaseResponse::Camera),
        (Rendering::Color, crate::render::BaseResponse::Natural),
        (Rendering::Monochrome, crate::render::BaseResponse::Natural),
    ] {
        settings.recipe.rendering = rendering;
        settings.recipe.photographic.tone_method = PhotographicMethod::Universal;
        settings.recipe.photographic.base_response = response;
        for rotation in [
            crate::rotation::Rotation {
                turns: 1,
                degrees: 0.,
            },
            crate::rotation::Rotation {
                turns: 2,
                degrees: 17.,
            },
            crate::rotation::Rotation {
                turns: 3,
                degrees: -23.,
            },
        ] {
            settings.recipe.rotation = rotation;
            settings.parameters.preview_region = None;
            assert!(settings.regional_preview_available(&source.metadata));
            let whole = session_image(&engine, &mut session, &settings, &mut Profile::default());
            let camera = whole.uncropped_view().extent;
            let window = settings.recipe.crop.pixels(rotation.extent(camera));
            let width = window[2] - window[0];
            let height = window[3] - window[1];
            let (full, full_pitch) = read(&whole);
            for [x, y] in [[0, 0], [width / 2, height / 2], [width - 128, height - 96]] {
                let rect = [
                    window[0] + x,
                    window[1] + y,
                    window[0] + x + 128,
                    window[1] + y + 96,
                ];
                settings.parameters.preview_region = Some(rect);
                let detail =
                    session_image(&engine, &mut session, &settings, &mut Profile::default());
                assert_eq!(detail.settings().parameters.preview_region, Some(rect));
                assert_eq!(detail.view().extent, [128, 96]);
                let (tile, tile_pitch) = read(&detail);
                let sample = |bytes: &[u8], offset| {
                    f32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap())
                };
                let mut maximum = 0_f32;
                for yy in 0..96_usize {
                    for xx in 0..128_usize {
                        for channel in 0..3 {
                            let a = (yy + y as usize) * full_pitch
                                + (xx + x as usize) * 16
                                + channel * 4;
                            let b = yy * tile_pitch + xx * 16 + channel * 4;
                            let a = sample(&full, a);
                            let b = sample(&tile, b);
                            assert!(a.is_finite() && b.is_finite());
                            maximum = maximum.max((a - b).abs());
                        }
                    }
                }
                // Fine-angle sampling translates an affine map onto a local
                // buffer. Float32 coordinate rounding differs slightly from
                // evaluating that map on the complete photograph.
                let tolerance = if rotation.degrees == 0. {
                    0.0001
                } else {
                    0.0005
                };
                eprintln!("{rendering:?} {response:?} {rotation:?} {rect:?}: max {maximum}");
                assert!(
                    maximum < tolerance,
                    "{rendering:?} {response:?} {rotation:?} {rect:?}: {maximum}"
                );
            }
        }
    }
    settings.parameters.output_size = Some([320, 240]);
    settings.parameters.preview_region = Some([10, 10, 128, 96]);
    assert!(!settings.regional_preview_available(&source.metadata));
    let resized = session_image(&engine, &mut session, &settings, &mut Profile::default());
    assert!(resized.settings().parameters.preview_region.is_none());
    assert_eq!(resized.view().extent, [320, 240]);
}

#[test]
#[ignore = "gpu originals"]
fn final_retains_the_base_for_an_inactive_universal_sharpening_edit() {
    use super::super::{RecipeInput, RequestedOutputs};
    use crate::render::{camera_settings_with, Sharpening, UniversalSharpening};
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    for edit in [
        None,
        Some((Sharpening::METHOD.id, serde_json::json!("universal"))),
        Some((UniversalSharpening::RADIUS.id, serde_json::json!(2.))),
    ] {
        let edited = edit.is_some();
        let entries = edit
            .into_iter()
            .map(|(id, value)| (id.to_owned(), value))
            .collect();
        let (recipe, skipped) = camera_settings_with(&entries, &source.metadata.record).unwrap();
        assert!(skipped.is_empty());
        let (prepared, _) = engine
            .prepare_recipe(
                RecipeInput::Original(&source),
                &recipe.into_request(),
                RequestedOutputs::Photographic(&["final"]),
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        let outputs = &prepared.built.graph.outputs;
        assert_eq!(outputs.iter().any(|o| o.name == "finish.base"), edited);
        assert!(!outputs.iter().any(|o| o.name == "linear.sharpen"));
    }
}

#[test]
#[ignore = "gpu originals"]
fn curve_parameters_follow_edits_independently_of_the_working_grid() {
    use super::super::{build_photographic, RecipeInput};
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let keys = |scale, brightness, contrast, exposure| {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.working_scale = Scale::new(scale).unwrap();
        settings.recipe.photographic.tone_method = Method::Universal;
        settings.recipe.photographic.brightness = brightness;
        settings.recipe.tone.contrast = contrast;
        settings.recipe.exposure = exposure;
        let recipe = build_photographic(
            &engine,
            RecipeInput::Original(&source),
            &settings,
            &settings,
            &["final"],
            &mut Profile::default(),
            &mut Execution::default(),
        )
        .unwrap();
        let key = |name| {
            let output = recipe
                .graph
                .outputs
                .iter()
                .find(|o| o.name == name)
                .unwrap();
            recipe.graph.nodes[output.producer].operation.key(name)
        };
        (
            recipe.rgb_extent,
            key("linear.brightness"),
            key("finish.tone"),
        )
    };
    let (grid, brightness, contrast) = keys(1, 0.25, 0.4, 0.);
    let (smaller, b, c) = keys(4, 0.25, 0.4, 0.);
    assert_ne!(grid, smaller);
    assert_eq!([b == brightness, c == contrast], [true, true]);
    let (_, b, c) = keys(1, 0.5, 0.4, 0.);
    assert!(b != brightness && c == contrast);
    let (_, b, c) = keys(1, 0.25, 0.6, 0.);
    assert!(b == brightness && c != contrast);
    let (_, b, c) = keys(1, 0.25, 0.4, 1.);
    assert!(b != brightness && c == contrast);
}

#[test]
#[ignore = "gpu originals"]
fn spatial_parameters_distinguish_sampling_from_patch_dimensions() {
    use super::super::{RecipeInput, RequestedOutputs};
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let keys = |region, divisor| {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.parameters.preview_region = region;
        settings.parameters.working_scale = Scale::new(divisor).unwrap();
        settings.recipe.photographic.tone_method = Method::Universal;
        settings.recipe.photographic.local_contrast = 0.35;
        settings.recipe.detail.sharpening.method = Method::Universal;
        settings.recipe.detail.sharpening.universal.amount = 0.55;
        settings.recipe.detail.sharpening.universal.radius = 2.;
        settings.recipe.photographic.saturation_method = Method::Universal;
        settings.recipe.photographic.perceptual.saturation = 0.15;
        settings.recipe.photographic.color_editor.master.lightness = 0.2;
        let mut range = crate::render::AdvancedColorRange::default();
        range.adjustment.saturation = 0.5;
        settings
            .recipe
            .photographic
            .color_editor
            .advanced
            .push(range);
        let (prepared, _) = engine
            .prepare_recipe(
                RecipeInput::Original(&source),
                &settings,
                RequestedOutputs::Photographic(&["final"]),
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        let recipe = prepared.built;
        let key = |name| {
            let output = recipe
                .graph
                .outputs
                .iter()
                .find(|o| o.name == name)
                .unwrap();
            recipe.graph.nodes[output.producer].operation.key(name)
        };
        (
            recipe.rgb_extent,
            [
                "linear.local-contrast",
                "linear.sharpen",
                "color-editor.rgb",
                "advanced-color.rgb",
                "perceptual.rgb",
            ]
            .map(key),
        )
    };
    let (whole, original) = keys(None, 1);
    let (patch, cropped) = keys(Some([400, 400, 820, 670]), 1);
    assert_ne!(whole, patch);
    let changes = |keys: [_; 5]| std::array::from_fn(|i| keys[i] != original[i]);
    assert_eq!(changes(cropped), [false; 5]);
    let (_, reduced) = keys(None, 4);
    assert_eq!(changes(reduced), [true, true, true, false, false]);
}
