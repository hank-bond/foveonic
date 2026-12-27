//! Checks Quattro DNG separation of appearance and technical controls and monochrome mixing.

use super::*;
use crate::{dng, image::Space, source::Source};

fn original() -> Source {
    Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap()
}

fn controls(source: &Source) -> RenderRequest {
    let mut settings = RenderRequest::default();
    crate::render::family_of(&source.metadata)
        .unwrap()
        .apply_capture_defaults(&mut settings.recipe, &source.metadata.record)
        .unwrap();
    settings.recipe.white_balance = "Sunlight".into();
    settings.recipe.color_mode = "Standard".into();
    settings.recipe.exposure = 0.;
    settings.recipe.tone = ToneControls::default();
    settings.recipe.saturation = 1.;
    settings.recipe.sharpen_amount = Some(0.);
    settings
}

fn samples(
    engine: &Engine,
    source: &Source,
    settings: &RenderRequest,
) -> (crate::image::RenderedImage, Vec<u8>) {
    let image = dng::prepare_base(engine, source, settings, &mut Default::default()).unwrap();
    let bytes = engine.gpu.readback(image.buffer()).unwrap();
    (image, bytes)
}

#[test]
#[ignore = "gpu originals"]
fn quattro_dng_base_separates_appearance_and_preserves_technical_controls() {
    let source = original();
    let engine = Engine::test_executor();
    let settings = controls(&source);
    let (base, expected) = samples(&engine, &source, &settings);
    assert_eq!(base.description().space, Space::LinearCodeRgb);
    assert!(base.description().view_baked);
    let params = crate::nodes::sensor::calibration::encode(
        &source.metadata.record.extent,
        crate::color_space::ColorSpace::Srgb,
    );
    let extent = [params.output[0], params.output[1]];
    assert_eq!(base.description().extent, extent);
    assert_eq!(base.view().extent, extent);
    assert_eq!(base.view().crop, [0, 0, extent[0], extent[1]]);
    assert_eq!(base.view().rotation, 0);
    assert_eq!(expected.len(), extent[0] as usize * extent[1] as usize * 12);
    assert!(Arc::ptr_eq(&base.metadata, &source.metadata));

    let mut look = settings.clone();
    look.recipe.color_mode = "Vivid".into();
    look.recipe.exposure = 0.75;
    look.recipe.tone = ToneControls {
        contrast: 0.3,
        shadows: 0.4,
        highlights: -0.3,
    };
    look.recipe.saturation = 0.5;
    assert_eq!(samples(&engine, &source, &look).1, expected);
    let original_profile = dng::appearance::Prepared::new(&source.metadata, &settings).unwrap();
    let edited_profile = dng::appearance::Prepared::new(&source.metadata, &look).unwrap();
    let original_packed = engine
        .encode_dng_base(&base, &original_profile, &mut Default::default())
        .unwrap();
    let edited_packed = engine
        .encode_dng_base(&base, &edited_profile, &mut Default::default())
        .unwrap();
    assert_eq!(original_packed, edited_packed);
    drop((original_packed, edited_packed));

    let mut wb = settings.clone();
    wb.recipe.white_balance = "Incandescent".into();
    assert_ne!(samples(&engine, &source, &wb).1, expected);
    let mut noise = settings.clone();
    let mut noise_controls = noise.recipe.reconstruction.unwrap_or_else(|| {
        crate::render::family(crate::source::ProcessingFamily::Quattro).default_noise_controls()
    });
    noise_controls.chroma = 0;
    noise_controls.luminance = 0;
    noise.recipe.reconstruction = Some(noise_controls);
    assert_ne!(samples(&engine, &source, &noise).1, expected);
    let mut smooth = settings.clone();
    let mut smooth_controls = smooth.recipe.reconstruction.unwrap_or_else(|| {
        crate::render::family(crate::source::ProcessingFamily::Quattro).default_noise_controls()
    });
    smooth_controls.color_smooth_crisp = 0.;
    smooth.recipe.reconstruction = Some(smooth_controls);
    assert_ne!(samples(&engine, &source, &smooth).1, expected);
    let mut sharp = settings.clone();
    sharp.recipe.sharpen_amount = Some(1.);
    assert_ne!(samples(&engine, &source, &sharp).1, expected);
    assert_eq!(engine.gpu.readback(base.buffer()).unwrap(), expected);

    let prepared = dng::appearance::Prepared::new(&source.metadata, &settings).unwrap();
    let other = Engine::test_executor();
    assert_eq!(
        other
            .encode_dng_base(&base, &prepared, &mut Default::default())
            .unwrap_err()
            .to_string(),
        "image belongs to another engine"
    );

    let values: &[f32] = bytemuck::cast_slice(&expected);
    let report = serde_json::json!({
        "camera": source.metadata.record.properties.get("CAMMODEL"),
        "extent": extent,
        "source_rotation": source.metadata.record.extent.orientation,
        "components": values.len(),
        "nominal_white": 16384,
        "minimum": values.iter().copied().fold(f32::INFINITY, f32::min),
        "maximum": values.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        "zero_components": values.iter().filter(|v| **v == 0.).count(),
        "above_nominal_white": values.iter().filter(|v| **v > 16384.).count(),
        "at_unsigned_limit": values.iter().filter(|v| **v >= 65534.).count(),
    });
    assert!(values
        .iter()
        .all(|v| v.is_finite() && (0. ..=65535.).contains(v)));
    eprintln!("{report}");
    if let Some(path) = std::env::var_os("QUATTRO_DNG_REPORT") {
        std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
}

#[test]
#[ignore = "gpu originals"]
fn quattro_monochrome_dng_freezes_mix_and_defers_inactive_appearance() {
    let source = original();
    let engine = Engine::test_executor();
    let mut settings = controls(&source);
    settings.recipe.rendering = Rendering::Monochrome;
    let frozen_mix = settings.recipe.monochrome.mix;
    let (base, expected) = samples(&engine, &source, &settings);
    assert_eq!(base.settings().recipe.monochrome.mix, frozen_mix);
    let values: &[f32] = bytemuck::cast_slice(&expected);
    assert!(values
        .as_chunks::<3>()
        .0
        .iter()
        .all(|v| v[0] == v[1] && v[1] == v[2]));
    let mut look = settings.clone();
    look.recipe.white_balance = "Incandescent".into();
    look.recipe.color_mode = "Vivid".into();
    look.recipe.exposure = -0.5;
    look.recipe.tone = ToneControls {
        contrast: 0.3,
        shadows: 0.4,
        highlights: -0.3,
    };
    assert_eq!(samples(&engine, &source, &look).1, expected);
    let original_profile = dng::appearance::Prepared::new(&source.metadata, &settings).unwrap();
    let edited_profile = dng::appearance::Prepared::new(&source.metadata, &look).unwrap();
    assert_eq!(
        engine
            .encode_dng_base(&base, &original_profile, &mut Default::default())
            .unwrap(),
        engine
            .encode_dng_base(&base, &edited_profile, &mut Default::default())
            .unwrap()
    );
    let mut mix = settings.clone();
    mix.recipe.monochrome.mix = [0., 0., 1.];
    assert_ne!(samples(&engine, &source, &mix).1, expected);
    let mut noise = settings.clone();
    noise.recipe.monochrome.noise = 0;
    assert_ne!(samples(&engine, &source, &noise).1, expected);
    let mut smooth = settings.clone();
    smooth.recipe.monochrome_smooth_crisp = Some(0.);
    assert_ne!(samples(&engine, &source, &smooth).1, expected);
    let mut sharp = settings.clone();
    sharp.recipe.sharpen_amount = Some(1.);
    assert_ne!(samples(&engine, &source, &sharp).1, expected);
    assert_eq!(engine.gpu.readback(base.buffer()).unwrap(), expected);
    assert_eq!(base.settings().recipe.monochrome.mix, frozen_mix);
}

#[test]
#[ignore = "gpu originals"]
fn quattro_dng_bakes_edits_on_the_already_cropped_grid() {
    let source = original();
    let engine = Engine::test_executor();
    let mut plain = controls(&source);
    plain.recipe.photographic.tone_method = PhotographicMethod::Universal;
    let (base, original) = samples(&engine, &source, &plain);
    let mut gain = plain.clone();
    gain.recipe.tonal_ranges.shadows = 0.5;
    let mut color = plain;
    color.recipe.color_editor_enabled = true;
    color.recipe.photographic.color_editor.master.hue = 0.3;
    for edit in [gain, color] {
        let (image, pixels) = samples(&engine, &source, &edit);
        assert_eq!(image.view(), base.view());
        assert_eq!(image.description(), base.description());
        assert!(pixels != original);
        assert!(bytemuck::cast_slice::<_, f32>(&pixels)
            .iter()
            .all(|sample| sample.is_finite()));
        dng::encode(
            &engine,
            &source,
            &edit.for_export(),
            &image,
            &mut Default::default(),
        )
        .unwrap();
    }
}
