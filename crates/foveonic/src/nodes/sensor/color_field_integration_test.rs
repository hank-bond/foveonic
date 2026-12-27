//! Checks color-field cache dependencies, retained images, and the DNG technical route on a public original.
use super::*;
use crate::{
    image::RenderedImage,
    inspection::Content,
    profile::Profile,
    render::{Engine, NativePhoto, RenderRequest, RepairThreshold},
    source::Source,
};

/// A public Merrill original with clipped highlights for the color field to recover.
fn highlight_photo() -> std::path::PathBuf {
    crate::test_originals().join("sunlit-red-flower.x3f")
}

fn session_layers(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
    profile: &mut Profile,
) -> RenderedImage {
    let mut result = engine
        .render_native_photo(session, settings, &["highlight.layers"], || false, profile)
        .unwrap()
        .unwrap();
    match result.pop().unwrap().content {
        Content::Image(image) => *image,
        _ => panic!("image expected"),
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_color_field_cutoff_updates_cached_layers_and_output_without_mutating_retained_images() {
    let path = highlight_photo();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.highlight_mode = HighlightMode::ColorField;
    let engine = Engine::new().unwrap();
    let images = |artifacts: Vec<crate::inspection::Artifact>| -> Vec<RenderedImage> {
        artifacts
            .into_iter()
            .map(|a| match a.content {
                Content::Image(image) => *image,
                _ => panic!("image expected"),
            })
            .collect()
    };
    let maximum = |a: &[u8], b: &[u8]| -> f32 {
        assert_eq!(a.len(), b.len());
        bytemuck::cast_slice::<u8, f32>(a)
            .iter()
            .zip(bytemuck::cast_slice::<u8, f32>(b))
            .map(|(a, b)| (a - b).abs())
            .fold(0_f32, f32::max)
    };
    let requested = ["highlight.layers", "final"];
    for approach in [Approach::Faithful, Approach::LocalGradient] {
        settings.recipe.color_field = Controls {
            approach,
            ..Controls::default()
        };
        let mut session = NativePhoto::new(Source::open(&path).unwrap());
        let retained = images(
            engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &requested,
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap(),
        );
        let baseline: Vec<_> = retained
            .iter()
            .map(|image| engine.readback_image(image).unwrap())
            .collect();
        for selectivity in [0.25, 0.5, 1., 0.] {
            settings.recipe.color_field.selectivity = selectivity;
            let mut profile = Profile::new(crate::profile::Mode::Wall);
            let cached = images(
                engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &requested,
                        || false,
                        &mut profile,
                    )
                    .unwrap()
                    .unwrap(),
            );
            assert!(
                !profile.host.iter().any(|t| matches!(
                    t.stage,
                    "upload sensor" | "submit calibration" | "submit repair"
                )),
                "cutoff must reuse unchanged sensor inputs"
            );
            let fresh = images(
                engine
                    .render_artifacts(
                        session.source(),
                        &settings,
                        &requested,
                        &mut Profile::default(),
                    )
                    .unwrap(),
            );
            for (i, bound) in [0.5, 2e-4].into_iter().enumerate() {
                let a = engine.readback_image(&cached[i]).unwrap();
                let b = engine.readback_image(&fresh[i]).unwrap();
                let delta = maximum(&a, &b);
                eprintln!(
                    "selectivity {approach:?} {selectivity:?} output {i}: fresh/cached {delta}"
                );
                assert!(delta <= bound, "fresh/cached divergence: {delta}");
                assert!(
                    a == b,
                    "stable row ordering must also make cached/fresh samples exact"
                );
                if selectivity > 0. {
                    assert!(
                        maximum(&a, &baseline[i]) > bound,
                        "cutoff must affect both layer and Output views"
                    );
                } else {
                    assert!(
                        maximum(&a, &baseline[i]) <= bound,
                        "Zero must restore the original baseline"
                    );
                }
                assert_eq!(
                    engine.readback_image(&retained[i]).unwrap(),
                    baseline[i],
                    "retained image changed"
                );
            }
        }
        // Classic and the independent enable switch do not consume the amount.
        for (mode, enabled) in [
            (HighlightMode::Classic, true),
            (HighlightMode::ColorField, false),
        ] {
            settings.recipe.highlight_mode = mode;
            settings.recipe.highlight_restoration = enabled;
            // Disabled correction has no highlight.layers artifact.
            let requested = ["final"];
            settings.recipe.color_field.selectivity = 0.;
            let before = images(
                engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &requested,
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap(),
            );
            settings.recipe.color_field.selectivity = 1.;
            let after = images(
                engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &requested,
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap(),
            );
            for (a, b) in before.iter().zip(&after) {
                assert_eq!(
                    engine.readback_image(a).unwrap(),
                    engine.readback_image(b).unwrap()
                );
            }
        }
        settings.recipe.highlight_mode = HighlightMode::ColorField;
        settings.recipe.highlight_restoration = true;
    }
}

#[test]
#[ignore = "gpu originals"]
fn gpu_color_field_session_and_dng_preserve_chosen_controls_and_owned_images() {
    let path = highlight_photo();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.highlight_mode = HighlightMode::ColorField;
    let engine = Engine::new().unwrap();
    let mut session = NativePhoto::new(Source::open(&path).unwrap());
    let retained = session_layers(&engine, &mut session, &settings, &mut Profile::default());
    let retained_bytes = engine.readback_image(&retained).unwrap();
    for step in 0..9 {
        match step {
            0 => settings.recipe.color_field.selectivity = 0.25,
            1 => settings.recipe.color_field.selectivity = 0.5,
            2 => settings.recipe.color_field.selectivity = 1.,
            3 => settings.recipe.color_field.selectivity = 0.,
            4 => settings.recipe.color_field.approach = Approach::LocalGradient,
            5 => settings.recipe.color_field.approach = Approach::Faithful,
            6 => settings.recipe.repair = Some(RepairThreshold::Manual(8)),
            7 => settings.recipe.repair = None,
            _ => settings.recipe.repair = Some(RepairThreshold::Camera),
        }
        let mut profile = Profile::new(crate::profile::Mode::Wall);
        let cached = session_layers(&engine, &mut session, &settings, &mut profile);
        if step == 1 {
            assert!(
                !profile.host.iter().any(|t| matches!(
                    t.stage,
                    "upload sensor" | "submit calibration" | "submit repair"
                )),
                "donation edits should reuse the unchanged source/repair prefix"
            );
        }
        let mut fresh = engine
            .render_artifacts(
                session.source(),
                &settings,
                &["highlight.layers"],
                &mut Profile::default(),
            )
            .unwrap();
        let Content::Image(fresh) = fresh.pop().unwrap().content else {
            panic!("image expected")
        };
        let a = engine.readback_image(&cached).unwrap();
        let b = engine.readback_image(&fresh).unwrap();
        // Parallel floating reductions are not required to be bit-identical.
        // Existing stock equality tests remain strict and are not changed here.
        let maximum = bytemuck::cast_slice::<u8, f32>(&a)
            .iter()
            .zip(bytemuck::cast_slice::<u8, f32>(&b))
            .map(|(a, b)| (a - b).abs())
            .fold(0_f32, f32::max);
        eprintln!("color-field cached/fresh step {step}: max {maximum} calibrated codes");
        assert!(
            maximum <= 0.5,
            "cached/fresh color-field divergence: {maximum}"
        );
        assert_eq!(
            engine.readback_image(&retained).unwrap(),
            retained_bytes,
            "retained highlight image changed"
        );
    }
    settings.recipe.color_field = Controls {
        selectivity: 0.5,
        ..Controls::default()
    };
    let base = crate::dng::prepare_base(
        &engine,
        session.source(),
        &settings,
        &mut Profile::default(),
    )
    .unwrap();
    assert_eq!(
        base.settings().recipe.highlight_mode,
        HighlightMode::ColorField
    );
    assert_eq!(base.settings().recipe.color_field.selectivity, 0.5);
    assert!(
        bytemuck::cast_slice::<u8, f32>(&engine.readback_image(&base).unwrap())
            .iter()
            .all(|v| v.is_finite())
    );
    drop(base);
    let destination = std::env::temp_dir().join(format!(
        "foveonic-color-field-{}-{}.dng",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    crate::export::write_for_test(&engine, &session.source, &settings, &destination).unwrap();
    assert!(std::fs::metadata(&destination).unwrap().len() > 80_000_000);
    let mut file = std::fs::File::open(&destination).unwrap();
    let mut header = [0_u8; 4];
    std::io::Read::read_exact(&mut file, &mut header).unwrap();
    assert_eq!(header, [b'I', b'I', 42, 0]);
    std::fs::remove_file(destination).unwrap();
}
