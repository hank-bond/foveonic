//! Checks working-grid framing through exposure and reconstruction edits.

use crate::{
    inspection::Content,
    profile::Profile,
    render::{Engine, NativePhoto, Rendering, Scale, Settings},
    source::Source,
};

#[test]
fn prepared_recipe_retains_both_settings_and_the_entire_authored_graph() {
    let mut graph = crate::graph::Graph::default();
    let final_id = graph.add(crate::graph::Operation::Source, &[]).unwrap();
    let mut retained = crate::recipe::RetainedBytes::default();
    graph.account(&mut retained).unwrap();
    let graph_bytes = retained.bytes();
    let mut settings = Settings::new("Daylight", "Standard");
    let mut requested = Settings::new("Auto", "Neutral");
    settings.white_balance.reserve(41);
    requested.color_mode.reserve(67);
    let strings = settings.white_balance.capacity()
        + settings.color_mode.capacity()
        + requested.white_balance.capacity()
        + requested.color_mode.capacity();
    let prepared = super::PreparedRecipe {
        built: super::BuiltRecipe {
            graph,
            final_id,
            params: bytemuck::Zeroable::zeroed(),
            rgb_to_native: [[0.; 3]; 2],
            rgb_extent: [1; 2],
            rgb_bounds: [0, 0, 1, 1],
        },
        settings,
        requested,
        regional: None,
    };
    let mut retained = crate::recipe::RetainedBytes::default();
    assert_eq!(prepared.account(&mut retained), Some(()));
    assert_eq!(retained.bytes(), graph_bytes + strings);
}

#[test]
#[ignore = "requires GPU and SMALL_PREVIEW_X3F, optional SMALL_PREVIEW_OUT"]
fn small_overview_keeps_framing_through_exposure_and_reconstruction_edits() {
    let source = Source::open(std::env::var_os("SMALL_PREVIEW_X3F").unwrap()).unwrap();
    let metadata = source.metadata.clone();
    let cap = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = Settings::new(
        cap.default_white_balance(&source.metadata).unwrap(),
        cap.default_color_mode(&source.metadata).unwrap(),
    );
    settings.reconstruction = Some(crate::noise::Controls::default());
    settings.rendering = Rendering::Color;
    let mut session = NativePhoto::new(source);
    let engine = Engine::test_executor();
    let output = std::env::var_os("SMALL_PREVIEW_OUT").map(std::path::PathBuf::from);
    if let Some(path) = &output {
        std::fs::create_dir(path).unwrap();
    }
    for quality in [
        Scale::NATIVE,
        Scale::new(2).unwrap(),
        Scale::new(4).unwrap(),
        Scale::new(8).unwrap(),
    ] {
        settings.parameters.working_scale = quality;
        for (exposure, chroma) in [(0., 0), (0.75, 0), (0.75, 2)] {
            settings.exposure = exposure;
            settings.reconstruction.as_mut().unwrap().chroma = chroma;
            let artifact = engine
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
            let Content::Image(image) = artifact.content else {
                panic!("expected image")
            };
            assert_eq!(artifact.settings.parameters.working_scale, quality);
            assert_eq!(image.view().extent, reduced_extent(&metadata, quality));
            let texture = engine
                .view_texture(&image, None, &mut Profile::default())
                .unwrap();
            engine
                .device()
                .poll(wgpu::PollType::Wait)
                .expect("GPU polling failed");
            assert_eq!(texture.description().extent, image.view().extent);
            if exposure == 0.75 && chroma == 0 {
                if let Some(path) = &output {
                    engine
                        .write_tiff(
                            &image,
                            &path.join(format!("{quality:?}.tiff")),
                            &mut Profile::default(),
                        )
                        .unwrap();
                }
            }
        }
    }
}

#[test]
#[ignore = "requires GPU and SMALL_PREVIEW_X3F"]
fn working_scale_survives_output_views_monochrome_and_inspection() {
    let source = Source::open(std::env::var_os("SMALL_PREVIEW_X3F").unwrap()).unwrap();
    let cap = crate::render::family_of(&source.metadata).unwrap();
    let base = Settings::new(
        cap.default_white_balance(&source.metadata).unwrap(),
        cap.default_color_mode(&source.metadata).unwrap(),
    );
    let mut session = NativePhoto::new(source);
    let engine = Engine::test_executor();
    for case in 0..4 {
        let mut settings = base.clone();
        settings.parameters.working_scale = Scale::new(4).unwrap();
        let names = match case {
            0 => {
                settings.parameters.output_size = Some([64, 96]);
                &["final"][..]
            }
            1 => {
                settings.parameters.preview_region = Some([100, 100, 164, 196]);
                &["final"][..]
            }
            2 => {
                settings.rendering = Rendering::Monochrome;
                &["final"][..]
            }
            _ => &["linear.base"][..],
        };
        let artifacts = engine
            .render_native_photo(
                &mut session,
                &settings,
                names,
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap();
        assert!(!artifacts.is_empty());
        assert!(
            artifacts
                .iter()
                .all(|a| a.settings.parameters.working_scale == settings.parameters.working_scale),
            "case {case}"
        );
    }
}

#[test]
#[ignore = "requires GPU and FOVEONIC_FIXTURE_DIR originals"]
fn scaled_color_guides_match_fresh_edits_and_native_inspection_remains_explicit() {
    use crate::{nodes::finish::advanced_color, source::ProcessingFamily};
    use std::{path::PathBuf, sync::Arc};

    let directory = PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let engine = Engine::test_executor();
    let verifier = engine.executor();
    for (name, family) in [
        ("blue-parking-sign.x3f", ProcessingFamily::Merrill),
        ("dp1s.x3f", ProcessingFamily::Classic),
        ("dp2-quattro.x3f", ProcessingFamily::Quattro),
    ] {
        let source = Arc::new(Source::open(directory.join(name)).unwrap());
        assert_eq!(source.metadata.processing_family().unwrap(), family);
        let cap = crate::render::family_of(&source.metadata).unwrap();
        let mut base = cap
            .editing_defaults(&source.metadata, Rendering::Color)
            .unwrap();
        base.white_balance = cap.default_white_balance(&source.metadata).unwrap();
        base.color_mode = cap.default_color_mode(&source.metadata).unwrap();
        let mut session = NativePhoto::new(source.clone());
        for quality in [Scale::new(4).unwrap(), Scale::new(8).unwrap()] {
            base.parameters.working_scale = quality;
            let neutral = engine
                .render_native_photo(
                    &mut session,
                    &base,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap()
                .pop()
                .unwrap();
            let Content::Image(neutral) = neutral.content else {
                panic!("expected image")
            };
            let neutral_bytes = engine.readback_image(&neutral).unwrap();
            for advanced in [false, true] {
                for saturation in [-0.3, 0.4] {
                    let mut settings = base.clone();
                    if advanced {
                        settings
                            .photographic
                            .color_editor
                            .advanced
                            .push(advanced_color::Range {
                                width: 360.,
                                adjustment: crate::nodes::finish::color_editor::Adjustment {
                                    saturation,
                                    ..Default::default()
                                },
                                ..Default::default()
                            });
                    } else {
                        settings.photographic.color_editor.master.saturation = saturation;
                    }
                    let artifact = engine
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
                    assert_eq!(artifact.settings.parameters.working_scale, quality);
                    let Content::Image(image) = artifact.content else {
                        panic!("expected image")
                    };
                    assert_eq!(
                        image.view().extent,
                        reduced_extent(&source.metadata, quality)
                    );
                    let fresh = verifier
                        .render(&source, &settings, &mut Profile::default())
                        .unwrap();
                    assert_eq!(image.description(), fresh.description());
                    assert_eq!(image.view(), fresh.view());
                    let actual = engine.readback_image(&image).unwrap();
                    assert!(
                        actual == verifier.readback_image(&fresh).unwrap(),
                        "{name} {quality:?} advanced={advanced} saturation={saturation}"
                    );
                    assert!(
                        actual != neutral_bytes,
                        "active color edit must change {name}"
                    );
                }
            }
            let inspection = engine
                .render_native_photo(
                    &mut session,
                    &base,
                    &["linear.base"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap()
                .pop()
                .unwrap();
            assert_eq!(inspection.settings.parameters.working_scale, quality);
            let Content::Image(image) = inspection.content else {
                panic!("expected image")
            };
            let mut native_request = base.clone();
            native_request.parameters.working_scale = Scale::NATIVE;
            let native = verifier
                .render_artifacts(
                    &source,
                    &native_request,
                    &["linear.base"],
                    &mut Profile::default(),
                )
                .unwrap()
                .pop()
                .unwrap();
            assert_eq!(native.settings.parameters.working_scale, Scale::NATIVE);
            let Content::Image(native) = native.content else {
                panic!("expected image")
            };
            assert!(native.description().extent[0] > image.description().extent[0]);
            eprintln!("{name} {quality:?}: cached/fresh color edits exact, explicit native inspection preserved");
        }
    }
}

/// The size of a reduced photograph: the whole cells of its window, turned
/// as the camera was held. Classic counts cells from the photograph's first
/// sample; Merrill and Quattro from the stored sensor's, so a photograph that
/// starts inside a cell gives that cell up.
pub(super) fn reduced_extent(metadata: &crate::source::Metadata, scale: Scale) -> [u32; 2] {
    use crate::source::ProcessingFamily;
    let d = scale.divisor();
    let window = match metadata.processing_family().unwrap() {
        ProcessingFamily::Classic => {
            return super::native_extent(metadata).unwrap().map(|side| side / d);
        }
        ProcessingFamily::Merrill => crate::nodes::sensor::merrill_areas::window(metadata).unwrap(),
        ProcessingFamily::Quattro => {
            crate::nodes::sensor::calibration::encode(
                metadata,
                crate::color_space::ColorSpace::Srgb,
            )
            .unwrap()
            .crop
        }
    };
    let [left, top, right, bottom] = scale.snap(window);
    let cells = [(right - left) / d, (bottom - top) / d];
    if matches!(metadata.rotation % 360, 90 | 270) {
        [cells[1], cells[0]]
    } else {
        cells
    }
}
