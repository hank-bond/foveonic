//! Checks shared tonal edits through fresh, cached, reduced and regional Merrill recipes.

use crate::{
    image::RenderedImage,
    profile::{Mode, Profile},
    render::{Engine, NativePhoto, Scale, Settings},
    source::Source,
};
use std::sync::Arc;

fn session_image(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &Settings,
    profile: &mut Profile,
) -> RenderedImage {
    let mut artifacts = engine
        .render_native_photo(session, settings, &["final"], || false, profile)
        .unwrap()
        .unwrap();
    let image = Box::new(artifacts.remove(0).content.into_image().expect("image"));
    *image
}

#[test]
#[ignore = "requires GPU and FOVEONIC_TONAL_SOURCE pointing to a Merrill X3F"]
fn gpu_tonal_ranges_match_cached_reduced_and_regional_rendering() {
    let source = Arc::new(
        Source::open(
            std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
                .join("blue-parking-sign.x3f"),
        )
        .unwrap(),
    );
    let engine = Engine::test_executor();
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.photographic.tone_method = crate::render::PhotographicMethod::Universal;
    settings.reconstruction = Some(Default::default());
    let mut session = NativePhoto::new(source.clone());
    let baseline = session_image(&engine, &mut session, &settings, &mut Profile::default());
    let baseline_bytes = engine.readback_image(&baseline).unwrap();
    let neutral = engine
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    assert!(engine.readback_image(&neutral).unwrap() == baseline_bytes);
    {
        settings.tonal_ranges.shadows = 0.5;
        settings.tonal_ranges.highlights = -0.5;
        let _ = session_image(&engine, &mut session, &settings, &mut Profile::default());
        settings.tonal_ranges.shadows = 0.6;
        let mut edit_profile = Profile::new(Mode::Wall);
        let cached = session_image(&engine, &mut session, &settings, &mut edit_profile);
        assert!(
            !edit_profile.host.iter().any(|t| matches!(
                t.stage,
                "submit tonal brightness mask"
                    | "submit reference noise base"
                    | "submit calibration"
            )),
            "cached bytes {}: {:?}",
            session.cached_bytes(),
            edit_profile.host
        );
        let fresh = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        let full_bytes = engine.readback_image(&fresh).unwrap();
        assert!(
            engine.readback_image(&cached).unwrap() == full_bytes,
            "cached HDR"
        );
        let rect = [600, 800, 1100, 1300];
        settings.parameters.preview_region = Some(rect);
        let regional = engine
            .render_samples(&source, &settings, &mut Profile::default())
            .unwrap();
        let bytes = engine.readback_image(&regional).unwrap();
        let local: &[f32] = bytemuck::cast_slice(&bytes);
        let pixel = |image: &RenderedImage, x, y| {
            let view = image.view();
            let [x, y] = view
                .pixel_at_uv([
                    (x as f32 + 0.5) / view.extent[0] as f32,
                    (y as f32 + 0.5) / view.extent[1] as f32,
                ])
                .unwrap();
            ((y * image.description().extent[0] + x) * 3) as usize
        };
        assert_eq!(
            regional.view().extent,
            [rect[2] - rect[0], rect[3] - rect[1]]
        );
        let cached_region =
            session_image(&engine, &mut session, &settings, &mut Profile::default());
        assert_eq!(
            bytes,
            engine.readback_image(&cached_region).unwrap(),
            "cached regional HDR"
        );
        // Sections share a reduced whole-photo guide. Check their common native
        // samples rather than requiring the approximation to equal native guidance.
        let shifted_rect = [620, 820, 1120, 1320];
        settings.parameters.preview_region = Some(shifted_rect);
        let shifted = engine
            .render_samples(&source, &settings, &mut Profile::default())
            .unwrap();
        let shifted_bytes = engine.readback_image(&shifted).unwrap();
        let shifted_pixels: &[f32] = bytemuck::cast_slice(&shifted_bytes);
        let mut maximum = 0_f32;
        for y in shifted_rect[1]..rect[3] {
            for x in shifted_rect[0]..rect[2] {
                let a = pixel(&regional, x - rect[0], y - rect[1]);
                let b = pixel(&shifted, x - shifted_rect[0], y - shifted_rect[1]);
                for c in 0..3 {
                    assert!(local[a + c].is_finite() && shifted_pixels[b + c].is_finite());
                    maximum = maximum.max((local[a + c] - shifted_pixels[b + c]).abs());
                }
            }
        }
        assert!(maximum < 0.00001, "overlapping regional HDR: {maximum}");
        settings.parameters.preview_region = None;
        let mut exposure_profile = Profile::new(Mode::Wall);
        settings.exposure = 0.5;
        let _ = session_image(&engine, &mut session, &settings, &mut exposure_profile);
        assert!(!exposure_profile
            .host
            .iter()
            .any(|t| t.stage == "submit tonal brightness mask"));
        settings.exposure = 0.;
        settings.parameters.working_scale = Scale::new(2).unwrap();
        let reduced = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(reduced.view().extent, baseline.view().extent.map(|v| v / 2));
        let cached = session_image(&engine, &mut session, &settings, &mut Profile::default());
        assert!(
            engine.readback_image(&cached).unwrap() == engine.readback_image(&reduced).unwrap()
        );
        settings.parameters.working_scale = Scale::NATIVE;
        settings.tonal_ranges.shadows = 0.;
        settings.tonal_ranges.highlights = 0.;
    }
    assert!(engine.readback_image(&baseline).unwrap() == baseline_bytes);
}

#[test]
#[ignore = "requires GPU and FOVEONIC_TONAL_SOURCE pointing to a Merrill X3F"]
fn gpu_tonal_ranges_keep_monochrome_neutral_and_expose_the_mask() {
    let source = Source::open(
        std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
            .join("blue-parking-sign.x3f"),
    )
    .unwrap();
    let engine = Engine::test_executor();
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.photographic.tone_method = crate::render::PhotographicMethod::Universal;
    settings.rendering = crate::render::Rendering::Monochrome;
    let baseline = engine
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    let expected = engine.readback_image(&baseline).unwrap();
    settings.tonal_ranges.shadows = 0.5;
    let artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["tonal-ranges.mask", "tonal-ranges.rgb", "tone.rgb"],
            &mut Profile::default(),
        )
        .unwrap();
    for artifact in artifacts {
        let image = Box::new(artifact.content.into_image().expect("image"));
        let bytes = engine.readback_image(&image).unwrap();
        let pixels: &[f32] = bytemuck::cast_slice(&bytes);
        assert!(pixels.iter().all(|v| v.is_finite()));
        if artifact.name == "tonal-ranges.mask" {
            assert_eq!(
                image.description().layout,
                crate::image::Layout::Scalar32Float
            );
        } else {
            assert!(pixels
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2]));
        }
    }
    settings.tone_enabled = false;
    let disabled = engine
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    assert!(engine.readback_image(&disabled).unwrap() == expected);
    assert_eq!(settings.tonal_ranges.shadows, 0.5);
}
