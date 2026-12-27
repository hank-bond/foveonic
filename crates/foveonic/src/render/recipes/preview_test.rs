//! Checks working-grid framing through exposure and reconstruction edits.

use crate::{
    profile::Profile,
    render::{Engine, NativePhoto, RenderRequest, Rendering, Scale},
    source::Source,
};

#[test]
fn prepared_recipe_retains_both_settings_and_the_entire_authored_graph() {
    let mut graph = crate::graph::Graph::default();
    let final_id = graph
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    let mut retained = crate::recipe::RetainedBytes::default();
    graph.account(&mut retained).unwrap();
    let graph_bytes = retained.bytes();
    let mut settings = RenderRequest::new("Daylight", "Standard");
    let mut requested = RenderRequest::new("Auto", "Neutral");
    settings.recipe.white_balance.reserve(41);
    requested.recipe.color_mode.reserve(67);
    let strings = settings.recipe.white_balance.capacity()
        + settings.recipe.color_mode.capacity()
        + requested.recipe.white_balance.capacity()
        + requested.recipe.color_mode.capacity();
    let prepared = super::PreparedRecipe {
        built: super::BuiltRecipe {
            sampling: None,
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
#[ignore = "gpu originals"]
fn small_overview_keeps_framing_through_exposure_and_reconstruction_edits() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let metadata = source.metadata.clone();
    let cap = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = RenderRequest::new(
        cap.default_white_balance(&source.metadata).unwrap(),
        cap.default_color_mode(&source.metadata),
    );
    settings.recipe.reconstruction = Some(crate::noise::Controls::default());
    settings.recipe.rendering = Rendering::Color;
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
            settings.recipe.exposure = exposure;
            settings.recipe.reconstruction.as_mut().unwrap().chroma = chroma;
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
            let image = Box::new(artifact.content.into_image().expect("image"));
            assert_eq!(artifact.settings.parameters.working_scale, quality);
            assert_eq!(image.view().extent, reduced_extent(&metadata, quality));
            let texture = engine
                .view_texture(&image, None, &mut Profile::default())
                .unwrap();
            engine
                .device()
                .poll(wgpu::PollType::wait_indefinitely())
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

const DELIVERY_ORIGINALS: [&str; 3] = ["dp2-quattro.x3f", "blue-parking-sign.x3f", "sd15.x3f"];

fn delivery_recipe(name: &str) -> (Source, RenderRequest) {
    let source = Source::open(crate::test_originals().join(name)).unwrap();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = RenderRequest::new(
        family.default_white_balance(&source.metadata).unwrap(),
        family.default_color_mode(&source.metadata),
    );
    family.normalize(&mut settings.recipe);
    settings.parameters.working_scale = Scale::new(4).unwrap();
    (source, settings)
}

#[test]
#[ignore = "gpu originals"]
fn delivery_size_preserves_the_edited_grid_and_resizes_only_at_encoding() {
    let engine = Engine::test_executor();
    for name in DELIVERY_ORIGINALS {
        let (source, mut settings) = delivery_recipe(name);
        settings.recipe.photographic.tone_method = crate::render::PhotographicMethod::Universal;
        settings.recipe.photographic.local_contrast = 0.35;

        let mut profile = Profile::default();
        let mut whole = engine.render(&source, &settings, &mut profile).unwrap();
        let size = [511, 337];
        settings.parameters.output_size = Some(size);
        let sized = engine.render(&source, &settings, &mut profile).unwrap();
        assert_eq!(sized.description(), whole.description(), "{name}");
        assert_eq!(sized.uncropped_view(), whole.uncropped_view(), "{name}");
        assert_eq!(sized.view().extent, size, "{name}");
        assert!(
            engine.readback_image(&sized).unwrap() == engine.readback_image(&whole).unwrap(),
            "delivery size changed the working pixels for {name}"
        );

        // Applying the same request to the completed photograph must give identical output.
        whole.settings.parameters.output_size = Some(size);
        let expected = engine.encode_image(&whole, &mut profile).unwrap();
        let delivered = engine.encode_image(&sized, &mut profile).unwrap();
        assert_eq!(delivered.extent, size, "{name}");
        assert!(delivered.samples == expected.samples, "{name}");
    }
}

#[test]
#[ignore = "gpu originals"]
fn whole_photo_delivery_preserves_photographic_cache_versions() {
    let engine = Engine::test_executor();
    for name in DELIVERY_ORIGINALS {
        let (source, mut settings) = delivery_recipe(name);
        let mut session = NativePhoto::new(source);
        let mut cache_id = None;
        let mut versions = |settings: &RenderRequest| {
            let artifacts = engine
                .render_native_photo(
                    &mut session,
                    settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
            let image = artifacts[0].content.image().unwrap();
            let expected = settings.recipe.rotation.view(
                image.uncropped_view(),
                settings.recipe.crop,
                settings.parameters.output_size,
            );
            assert_eq!(image.view(), expected, "{name} framing");
            assert_eq!(
                image.settings().parameters.tiff_color_space,
                settings.parameters.tiff_color_space,
                "{name} destination"
            );

            // Version numbers restart if the entire cache is replaced.
            let id = session.cache.diagnostic_id();
            assert_eq!(*cache_id.get_or_insert(id), id, "{name} cache replaced");
            // Named versions describe the current graph even for evicted buffers.
            session
                .checkpoints()
                .versions
                .into_iter()
                .flat_map(|v| v.names.into_iter().map(move |name| (name, v.version)))
                .collect::<std::collections::BTreeMap<_, _>>()
        };

        let original = versions(&settings);
        let mut cropped = settings.clone();
        cropped.recipe.crop.bounds = [0.1, 0.2, 0.8, 0.9];
        assert_eq!(versions(&cropped), original, "{name} crop");
        let mut rotated = settings.clone();
        rotated.recipe.rotation.turns = 1;
        assert_eq!(versions(&rotated), original, "{name} rotation");
        rotated.recipe.rotation.degrees = 2.;
        assert_eq!(versions(&rotated), original, "{name} straightening");
        let mut sized = settings.clone();
        sized.parameters.output_size = Some([511, 337]);
        assert_eq!(versions(&sized), original, "{name} size");
        let mut converted = settings.clone();
        converted.parameters.tiff_color_space = Some(crate::render::TiffColorSpace::ProPhotoRgb);
        assert_eq!(versions(&converted), original, "{name} destination");

        settings.recipe.exposure += 0.5;
        assert_ne!(versions(&settings), original, "{name} exposure");
    }
}

#[test]
#[ignore = "gpu originals"]
fn explicit_delivery_size_uses_the_whole_photo_even_with_a_detail_request() {
    let source = Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let mut settings = RenderRequest::new(
        family.default_white_balance(&source.metadata).unwrap(),
        family.default_color_mode(&source.metadata),
    );
    family.normalize(&mut settings.recipe);
    settings.parameters.preview_region = Some([100, 100, 420, 340]);
    let size = [678, 452];
    settings.parameters.output_size = Some(size);
    let image = Engine::test_executor()
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    assert!(image.settings().parameters.preview_region.is_none());
    assert_eq!(image.view().extent, size);
}

#[test]
#[ignore = "gpu originals"]
fn working_scale_survives_output_views_monochrome_and_inspection() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let cap = crate::render::family_of(&source.metadata).unwrap();
    let base = RenderRequest::new(
        cap.default_white_balance(&source.metadata).unwrap(),
        cap.default_color_mode(&source.metadata),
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
                settings.recipe.rendering = Rendering::Monochrome;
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
#[ignore = "gpu originals"]
fn scaled_color_guides_match_fresh_edits_and_native_inspection_remains_explicit() {
    use crate::{nodes::finish::advanced_color, source::ProcessingFamily};
    use std::sync::Arc;

    let directory = crate::test_originals();
    let engine = Engine::test_executor();
    let verifier = engine.executor(crate::priority::Priority::Viewport);
    for (name, family) in [
        ("blue-parking-sign.x3f", ProcessingFamily::Merrill),
        ("dp1s.x3f", ProcessingFamily::Classic),
        ("dp2-quattro.x3f", ProcessingFamily::Quattro),
    ] {
        let source = Arc::new(Source::open(directory.join(name)).unwrap());
        assert_eq!(source.metadata.record.family, family);
        let cap = crate::render::family_of(&source.metadata).unwrap();
        let mut base = cap
            .editing_defaults(&source.metadata.record, Rendering::Color)
            .unwrap()
            .into_request();
        base.recipe.white_balance = cap.default_white_balance(&source.metadata).unwrap();
        base.recipe.color_mode = cap.default_color_mode(&source.metadata);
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
            let neutral = Box::new(neutral.content.into_image().expect("image"));
            let neutral_bytes = engine.readback_image(&neutral).unwrap();
            for advanced in [false, true] {
                for saturation in [-0.3, 0.4] {
                    let mut settings = base.clone();
                    if advanced {
                        settings.recipe.photographic.color_editor.advanced.push(
                            advanced_color::Range {
                                width: 360.,
                                adjustment: crate::nodes::finish::color_editor::Adjustment {
                                    saturation,
                                    ..Default::default()
                                },
                                ..Default::default()
                            },
                        );
                    } else {
                        settings.recipe.photographic.color_editor.master.saturation = saturation;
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
                    let image = Box::new(artifact.content.into_image().expect("image"));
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
            let image = Box::new(inspection.content.into_image().expect("image"));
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
            let native = Box::new(native.content.into_image().expect("image"));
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
    let window = match metadata.record.family {
        ProcessingFamily::Classic => {
            return metadata.record.extent.shown().map(|side| side / d);
        }
        ProcessingFamily::Merrill | ProcessingFamily::Quattro => metadata.record.extent.window,
    };
    let [left, top, right, bottom] = scale.snap(window);
    let cells = [(right - left) / d, (bottom - top) / d];
    if matches!(metadata.record.extent.orientation % 360, 90 | 270) {
        [cells[1], cells[0]]
    } else {
        cells
    }
}
