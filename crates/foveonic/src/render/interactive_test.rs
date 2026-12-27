//! Verifies exact interactive checkpoint reuse, invalidation, retained ownership and safe cancellation.

use super::*;
use crate::gpu::shader;
use std::{cell::Cell, path::PathBuf};

// Exact assertions deliberately summarize failures instead of dumping full
// photographic byte vectors. They do not rerender or change GPU scheduling.
fn assert_same_pixels(label: &str, actual: &[u8], expected: &[u8]) {
    assert_eq!(actual.len(), expected.len(), "{label}: readback lengths");
    assert_eq!(actual.len() % 4, 0, "{label}: float storage alignment");
    if actual == expected {
        return;
    }
    let mut count = 0;
    let mut largest = 0_f32;
    let mut first = None;
    for (i, (a, b)) in actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .enumerate()
    {
        if a != b {
            let a = f32::from_le_bytes(*a);
            let b = f32::from_le_bytes(*b);
            first.get_or_insert((i, a, b));
            largest = largest.max((a - b).abs());
            count += 1;
        }
    }
    panic!(
        "{label}: {count} differing float components, max absolute difference={largest}, first={first:?}"
    );
}

#[test]
#[ignore = "gpu originals"]
fn white_balance_patch_samples_linear_input_and_rejects_invalid_samples() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::test_executor();
    let settings = RenderRequest::new("Sunlight", "Standard");
    let mut artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["linear.base"],
            &mut Profile::default(),
        )
        .unwrap();
    let mut guide = Box::new(artifacts.remove(0).content.into_image().expect("image"));
    let original = engine.readback_image(&guide).unwrap();
    let retained = guide.clone();
    guide.description.extent = [12, 10];
    guide.view.crop = [1, 1, 11, 9];
    let white = guide.description.linear_white as f32;
    for rgb in [
        [0.4, 0.3, 0.2],
        [1.; 3],
        [1.6, 0.8, 2.2],
        [0.; 3],
        [f32::NAN; 3],
        [f32::INFINITY; 3],
    ] {
        let pixels: Vec<_> = (0..120).flat_map(|_| rgb.map(|v| v * white)).collect();
        guide.buffer = engine
            .gpu
            .test_context()
            .upload("white balance test patch", &pixels)
            .unwrap();
        for rotation in [0, 90, 180, 270] {
            guide.view.rotation = rotation;
            let picked = engine.pick_white_balance(&guide, [0.5, 0.5]);
            if rgb[0].is_finite() && rgb[0] > 0. {
                let controls = picked.unwrap();
                assert!(controls.neutral.is_some());
                let space = match guide.description.space {
                    crate::image::Space::LinearRgb(space) => space,
                    _ => panic!("linear"),
                };
                let rows = controls.rows(space);
                let output: [f32; 3] =
                    std::array::from_fn(|r| (0..3).map(|c| rows[r][c] * rgb[c]).sum());
                assert!(
                    (output[0] - output[1]).abs() < 1e-5 && (output[2] - output[1]).abs() < 1e-5
                );
            } else {
                assert!(picked.is_err());
            }
        }
    }
    assert_eq!(engine.readback_image(&retained).unwrap(), original);
}

#[test]
#[ignore = "gpu originals"]
fn bright_neutral_patches_above_nominal_white_remain_sampleable() {
    let dir = crate::test_originals();
    let engine = Engine::test_executor();
    for (file, preset) in [
        ("blue-parking-sign.x3f", "Incandescent"),
        ("sd10.x3f", "Sunlight"),
    ] {
        let source = Source::open(dir.join(file)).unwrap();
        let settings = RenderRequest::new(preset, "Standard");
        let mut artifacts = engine
            .render_artifacts(
                &source,
                &settings,
                &["linear.base"],
                &mut Profile::default(),
            )
            .unwrap();
        let guide = Box::new(artifacts.remove(0).content.into_image().expect("image"));
        let bytes = engine.readback_image(&guide).unwrap();
        let pixels: &[[f32; 3]] = bytemuck::cast_slice(&bytes);
        let view = guide.view();
        let width = guide.description().extent[0] as usize;
        let white = guide.description().linear_white as f32;
        let mut candidate = None;
        'scan: for y in 1..40 {
            for x in 1..40 {
                let uv = [x as f32 / 40., y as f32 / 40.];
                let [px, py] = view.pixel_at_uv(uv).unwrap();
                if px < view.crop[0] + 2
                    || py < view.crop[1] + 2
                    || px + 2 >= view.crop[2]
                    || py + 2 >= view.crop[3]
                {
                    continue;
                }
                let usable = (py - 2..=py + 2).all(|row| {
                    (px - 2..=px + 2).all(|col| {
                        let rgb = pixels[row as usize * width + col as usize];
                        let lo = rgb.into_iter().fold(f32::INFINITY, f32::min);
                        let hi = rgb.into_iter().fold(0_f32, f32::max);
                        rgb.iter().all(|v| v.is_finite()) && lo > hi * 0.15 && hi >= white * 0.98
                    })
                });
                if usable {
                    candidate = Some(uv);
                    break 'scan;
                }
            }
        }
        let uv = candidate
            .expect("fixture must contain a bright patch rejected by the old nominal-white cutoff");
        engine
            .pick_white_balance(&guide, uv)
            .unwrap_or_else(|e| panic!("{file} {preset} at {uv:?}: {e}"));
        eprintln!("{file} {preset}: usable highlight at {uv:?}");
    }
}

#[test]
fn column_banding_changes_have_a_distinct_parameter_identity() {
    let settings = RenderRequest {
        recipe: crate::render::Recipe {
            reconstruction: Some(Default::default()),
            ..Default::default()
        },
        ..Default::default()
    };
    for banding in 0..=4 {
        let mut edited = settings.clone();
        edited.recipe.reconstruction.as_mut().unwrap().banding = banding;
        assert_eq!(
            settings.changed_parameters(&edited),
            if banding == 2 {
                vec![]
            } else {
                vec!["banding-noise"]
            }
        );
        assert_eq!(settings.recipe.row_correction, edited.recipe.row_correction);
    }
}

#[test]
fn recovery_threshold_changes_have_a_distinct_parameter_identity() {
    let automatic = RenderRequest::default();
    for value in [Some(0.), Some(1.), Some(-2.), Some(2.)] {
        let manual = RenderRequest {
            recipe: crate::render::Recipe {
                highlight_threshold_ev: value,
                ..automatic.recipe.clone()
            },
            ..Default::default()
        };
        assert_eq!(
            automatic.changed_parameters(&manual),
            vec!["highlight-threshold"]
        );
        assert_eq!(
            manual.changed_parameters(&automatic),
            vec!["highlight-threshold"]
        );
    }
    assert!(automatic.changed_parameters(&automatic).is_empty());
}

#[test]
#[ignore = "gpu originals"]
fn recovery_threshold_edits_match_fresh_outputs_and_keep_retained_images() {
    let dir = crate::test_originals();
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(Source::open(dir.join("sunlit-red-flower.x3f")).unwrap());
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.output_size = Some([313, 470]);
    for reconstruction in [false, true] {
        settings.recipe.reconstruction = reconstruction.then(Default::default);
        settings.recipe.highlight_threshold_ev = None;
        settings.recipe.highlight_restoration = true;
        let retained = session_image(&engine, &mut session, &settings);
        let before = engine.readback_image(&retained).unwrap();
        let mut changed = false;
        for ev in [Some(0.), Some(1.), Some(-2.), Some(2.), None] {
            settings.recipe.highlight_threshold_ev = ev;
            let cached = session_image(&engine, &mut session, &settings);
            let actual = engine.readback_image(&cached).unwrap();
            let fresh = engine
                .render(&session.source, &settings, &mut Profile::default())
                .unwrap();
            assert_same_pixels(
                "recovery threshold cached/fresh",
                &actual,
                &engine.readback_image(&fresh).unwrap(),
            );
            if ev.is_none() || ev == Some(0.) {
                assert_same_pixels("Auto/manual zero", &actual, &before);
            } else {
                changed |= actual != before;
            }
        }
        assert!(changed, "threshold did not change the red-flower render");
        settings.recipe.highlight_restoration = false;
        settings.recipe.highlight_threshold_ev = Some(1.);
        let off = session_image(&engine, &mut session, &settings);
        settings.recipe.highlight_threshold_ev = Some(-1.);
        let still_off = session_image(&engine, &mut session, &settings);
        assert_same_pixels(
            "disabled threshold",
            &engine.readback_image(&off).unwrap(),
            &engine.readback_image(&still_off).unwrap(),
        );
        settings.recipe.highlight_restoration = true;
        let on = session_image(&engine, &mut session, &settings);
        let fresh = engine
            .render(&session.source, &settings, &mut Profile::default())
            .unwrap();
        assert_same_pixels(
            "re-enabled recovery",
            &engine.readback_image(&on).unwrap(),
            &engine.readback_image(&fresh).unwrap(),
        );
        assert_same_pixels(
            "retained Auto",
            &engine.readback_image(&retained).unwrap(),
            &before,
        );
    }
}

fn session_image(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
) -> RenderedImage {
    session_image_profiled(engine, session, settings, &mut Profile::default())
}

fn session_image_profiled(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
    profile: &mut Profile,
) -> RenderedImage {
    let mut artifacts = engine
        .render_native_photo(session, settings, &["final"], || false, profile)
        .unwrap()
        .unwrap();
    artifacts
        .pop()
        .unwrap()
        .content
        .into_image()
        .expect("image expected")
}

#[test]
#[ignore = "gpu originals"]
fn a_repair_copies_its_input_only_for_an_owner_the_profile_names() {
    use crate::profile::{CopyReason, Mode};
    let dir = crate::test_originals();
    let engine = Engine::test_executor();
    let source = Source::open(dir.join("blue-parking-sign.x3f")).unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.working_scale = crate::render::Scale::new(4).unwrap();
    // Nothing else holds the calibrated sensor in a one-off render.
    let mut profile = Profile::new(Mode::Wall);
    let fresh = engine.render(&source, &settings, &mut profile).unwrap();
    assert!(
        profile.copies.is_empty(),
        "a one-off render repairs in place: {:?}",
        profile.copies
    );
    // Asking for the calibrated sensor as an output gives it a second owner.
    let mut session = NativePhoto::new(source);
    let mut profile = Profile::new(Mode::Wall);
    let mut artifacts = engine
        .render_native_photo(
            &mut session,
            &settings,
            &["calibration.layers", "final"],
            || false,
            &mut profile,
        )
        .unwrap()
        .unwrap();
    assert!(
        matches!(
            profile.copies.as_slice(),
            [copy] if copy.reason == CopyReason::Requested && copy.bytes > 0
        ),
        "the requested output forces one named copy: {:?}",
        profile.copies
    );
    let cached = Box::new(
        artifacts
            .pop()
            .unwrap()
            .content
            .into_image()
            .expect("image"),
    );
    assert_same_pixels(
        "copied repair",
        &engine.gpu.readback(&cached.buffer).unwrap(),
        &engine.gpu.readback(&fresh.buffer).unwrap(),
    );
}

#[test]
#[ignore = "gpu originals"]
fn merrill_sharpen_session_matches_fresh_for_auto_and_explicit_off() {
    let dir = crate::test_originals();
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(Source::open(dir.join("blue-parking-sign.x3f")).unwrap());
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    let fresh = |settings: &RenderRequest| {
        let image = engine
            .render(&session.source, settings, &mut Profile::default())
            .unwrap();
        engine.readback_image(&image).unwrap()
    };
    let auto = fresh(&settings);
    settings.recipe.sharpen_amount = Some(0.);
    let off = fresh(&settings);
    assert_ne!(auto, off, "Auto follows the original and sharpens");
    settings.recipe.sharpen_amount = None;
    for _ in 0..2 {
        let image = session_image(&engine, &mut session, &settings);
        assert_same_pixels(
            "Auto session/fresh",
            &engine.readback_image(&image).unwrap(),
            &auto,
        );
    }
    settings.recipe.sharpen_amount = Some(0.);
    let image = session_image(&engine, &mut session, &settings);
    assert_same_pixels(
        "explicit off session/fresh",
        &engine.readback_image(&image).unwrap(),
        &off,
    );
}

#[test]
#[ignore = "gpu originals"]
fn active_inputs_match_fresh_outputs_and_keep_retained_images_immutable() {
    let dir = crate::test_originals();
    let engine = Engine::test_executor();
    for name in [
        "blue-parking-sign",
        "glossy-leaves-and-buds",
        "rocks-and-tree-shadows",
        "sunlit-red-flower",
        "turquoise-still-life",
        "yellow-flowers-and-stroller",
    ] {
        let mut session = NativePhoto::new(Source::open(dir.join(format!("{name}.x3f"))).unwrap());
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.reconstruction = Some(Default::default());
        settings.recipe.exposure = 0.5;
        settings.recipe.tone.contrast = 0.25;
        settings.recipe.tone.shadows = 0.1;
        settings.recipe.tone.highlights = -0.2;
        settings.recipe.saturation = 1.2;
        settings.recipe.sharpen_amount = Some(0.75);
        settings.parameters.output_size = Some(
            if session.metadata().record.extent.orientation % 180 == 90 {
                [800, 1200]
            } else {
                [1200, 800]
            },
        );
        let retained = session_image(&engine, &mut session, &settings);
        let before = engine.gpu.readback(&retained.buffer).unwrap();
        let fresh = engine
            .render(&session.source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(retained.description(), fresh.description(), "cold {name}");
        assert_eq!(retained.view(), fresh.view(), "cold {name}");
        assert_eq!(retained.settings(), fresh.settings(), "cold {name}");
        assert_same_pixels(
            &format!("cold {name}"),
            &before,
            &engine.gpu.readback(&fresh.buffer).unwrap(),
        );
        drop(fresh);
        if let Some(goldens) = std::env::var_os("FOVEONIC_PERFORMANCE_GOLDENS") {
            assert_same_pixels(
                &format!("retained performance golden {name}"),
                &before,
                &std::fs::read(PathBuf::from(goldens).join(format!("{name}.f32"))).unwrap(),
            );
        }
        let warm = session_image(&engine, &mut session, &settings);
        let exports = PathBuf::from(
            std::env::var_os("FOVEONIC_INTERACTION_EVIDENCE").unwrap_or_else(|| {
                std::env::temp_dir()
                    .join(format!("foveonic-cache-{}", std::process::id()))
                    .into()
            }),
        );
        std::fs::create_dir_all(&exports).unwrap();
        let cold_tiff = exports.join(format!("{name}-cold.tiff"));
        let warm_tiff = exports.join(format!("{name}-warm.tiff"));
        engine
            .write_tiff(&retained, &cold_tiff, &mut Profile::default())
            .unwrap();
        engine
            .write_tiff(&warm, &warm_tiff, &mut Profile::default())
            .unwrap();
        assert_eq!(
            std::fs::read(cold_tiff).unwrap(),
            std::fs::read(warm_tiff).unwrap()
        );
        drop(warm);
        for step in 0..15 {
            match step {
                0..=4 => {
                    settings
                        .recipe
                        .reconstruction
                        .as_mut()
                        .unwrap()
                        .texture
                        .fine = step as f32 * 0.4
                }
                5 => settings.recipe.exposure = 0.7,
                6 => settings.recipe.tone.shadows = 0.2,
                7 => settings.recipe.saturation = 0.8,
                8 => settings.recipe.sharpen_amount = Some(0.),
                9 => settings.recipe.sharpen_amount = Some(0.6),
                10 => settings.recipe.reconstruction = None,
                11 => settings.recipe.white_balance = "Overcast".into(),
                12 => {
                    settings.recipe.repair = None;
                    settings.recipe.despeckle = false;
                    settings.recipe.row_correction = false;
                    settings.recipe.highlight_restoration = false;
                }
                13 => {
                    settings.recipe.reconstruction = Some(Default::default());
                    settings.recipe.color_dq_gain = Some(0.);
                }
                14 => {
                    settings.recipe.white_balance = session.metadata().lists["WhiteBalanceGains"]
                        .names()
                        .into_iter()
                        .find(|name| *name != "Sunlight")
                        .unwrap()
                        .to_string()
                }
                _ => unreachable!(),
            }
            // Detail edits need all of their unchanged inputs ready. Switching edit
            // groups may need one render to prepare a different set of inputs.
            let activity = engine.gpu_activity();
            let mut profile = Profile::new(crate::profile::Mode::Wall);
            let cached = session_image_profiled(&engine, &mut session, &settings, &mut profile);
            let delta = engine.gpu_activity().since(activity);
            if step < 5 {
                let repeated: Vec<_> = profile
                    .host
                    .iter()
                    .filter(|timing| {
                        matches!(
                            timing.stage,
                            "upload sensor"
                                | "submit black"
                                | "submit calibration"
                                | "submit repair"
                                | "submit despeckle"
                                | "submit highlight restoration"
                                | "submit original saturation density"
                                | "complete color-field highlights"
                                | "submit row banding correction"
                                | "prepare reduced whole-image noise context"
                                | "submit reference noise base"
                                | "submit reference column conditioning"
                                | "pack sensor tiles"
                                | "submit reference luminance ratio"
                                | "submit reference pattern conditioning"
                        )
                    })
                    .map(|timing| timing.stage)
                    .collect();
                assert!(
                    repeated.is_empty(),
                    "Fine edit repeated unchanged inputs {name} {step}: {repeated:?}, {delta:?}"
                );
                assert!(
                    profile
                        .host
                        .iter()
                        .any(|timing| timing.stage == "submit texture restoration"),
                    "Fine edit must execute texture restoration {name} {step}"
                );
            }
            let actual = engine.gpu.readback(&cached.buffer).unwrap();
            let fresh = engine
                .render(&session.source, &settings, &mut Profile::default())
                .unwrap();
            let expected = engine.gpu.readback(&fresh.buffer).unwrap();
            assert_eq!(
                cached.description(),
                fresh.description(),
                "{name} step {step}"
            );
            assert_eq!(cached.view(), fresh.view(), "{name} step {step}");
            assert_eq!(cached.settings(), fresh.settings(), "{name} step {step}");
            assert_same_pixels(&format!("{name} step {step}"), &actual, &expected);
        }
        assert_same_pixels(
            &format!("retained {name}"),
            &engine.gpu.readback(&retained.buffer).unwrap(),
            &before,
        );
        // Cancel after some stage/preparation checks, then safely resume using any valid checkpoints.
        let checks = Cell::new(0);
        let cancelled = engine
            .render_native_photo(
                &mut session,
                &settings,
                &["final"],
                || {
                    checks.set(checks.get() + 1);
                    checks.get() > 25
                },
                &mut Profile::default(),
            )
            .unwrap();
        assert!(cancelled.is_none());
        let resumed = session_image(&engine, &mut session, &settings);
        let fresh = engine
            .render(&session.source, &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(resumed.description(), fresh.description(), "resumed {name}");
        assert_eq!(resumed.view(), fresh.view(), "resumed {name}");
        assert_eq!(resumed.settings(), fresh.settings(), "resumed {name}");
        assert_same_pixels(
            &format!("resumed {name}"),
            &engine.gpu.readback(&resumed.buffer).unwrap(),
            &engine.gpu.readback(&fresh.buffer).unwrap(),
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn noise_and_texture_inputs_match_fresh_outputs() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(Source::open(path).unwrap());
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.reconstruction = Some(Default::default());
    settings.recipe.sharpen_amount = Some(0.75);
    let retained = session_image(&engine, &mut session, &settings);
    let original = engine.gpu.readback(&retained.buffer).unwrap();
    let mut cases = Vec::new();
    for choice in [0, 1, 3, 4] {
        let mut chroma = settings.clone();
        chroma.recipe.reconstruction.as_mut().unwrap().chroma = choice;
        cases.push((format!("chroma-{choice}"), chroma));
        let mut luma = settings.clone();
        luma.recipe.reconstruction.as_mut().unwrap().luminance = choice;
        cases.push((format!("luma-{choice}"), luma));
        let mut banding = settings.clone();
        banding.recipe.reconstruction.as_mut().unwrap().banding = choice;
        cases.push((format!("banding-{choice}"), banding));
    }
    for amount in [0.25, 1.75] {
        let mut changed = settings.clone();
        changed
            .recipe
            .reconstruction
            .as_mut()
            .unwrap()
            .texture
            .coarse = amount;
        cases.push((format!("coarse-{amount}"), changed));
    }
    for (label, settings) in cases {
        for movement in 0..2 {
            let mut edited = settings.clone();
            if movement == 1 {
                edited.recipe.reconstruction.as_mut().unwrap().texture.fine = 1.4;
            }
            let cached = session_image(&engine, &mut session, &edited);
            let bytes = engine.gpu.readback(&cached.buffer).unwrap();
            let fresh = engine
                .render(&session.source, &edited, &mut Profile::default())
                .unwrap();
            assert_same_pixels(
                &format!("{label} movement={movement}"),
                &bytes,
                &engine.gpu.readback(&fresh.buffer).unwrap(),
            );
        }
    }
    assert_same_pixels(
        "retained noise/texture input",
        &original,
        &engine.gpu.readback(&retained.buffer).unwrap(),
    );
}

#[test]
#[ignore = "gpu originals"]
fn sessions_bind_inputs_to_engine_and_selective_roots() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let mut session = NativePhoto::new(Source::open(path).unwrap());
    let settings = RenderRequest::new("Sunlight", "Standard");
    let first = Engine::test_executor();
    let retained = session_image(&first, &mut session, &settings);
    let original = first.gpu.readback(&retained.buffer).unwrap();
    let second = Engine::test_executor();
    let rebound = session_image(&second, &mut session, &settings);
    assert_same_pixels(
        "engine rebound",
        &original,
        &second.gpu.readback(&rebound.buffer).unwrap(),
    );
    assert!(second
        .view_texture(&retained, None, &mut Profile::default())
        .is_err());
    let cancelled = second
        .render_native_photo(
            &mut session,
            &settings,
            &["sensor.layers"],
            || true,
            &mut Profile::default(),
        )
        .unwrap();
    assert!(cancelled.is_none());
    let before = second.gpu_activity();
    let artifacts = second
        .render_native_photo(
            &mut session,
            &settings,
            &["sensor.layers"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(artifacts[0].name, "sensor.layers");
    // Uploading the sensor layers widens their 16-bit codes in one dispatch.
    assert_eq!(second.gpu_activity().since(before).dispatches, 1);
    let mut changed = settings.clone();
    changed.recipe.reconstruction = Some(Default::default());
    let before = second.gpu_activity();
    let cancelled = second
        .render_native_photo(
            &mut session,
            &changed,
            &["final"],
            || second.gpu_activity().since(before).dispatches >= 4,
            &mut Profile::default(),
        )
        .unwrap();
    assert!(cancelled.is_none());
    assert!(second.gpu_activity().since(before).dispatches >= 4);
    let resumed = session_image(&second, &mut session, &changed);
    let fresh = second
        .render(&session.source, &changed, &mut Profile::default())
        .unwrap();
    assert_same_pixels(
        "engine rebound resumed",
        &second.gpu.readback(&resumed.buffer).unwrap(),
        &second.gpu.readback(&fresh.buffer).unwrap(),
    );
}

#[test]
#[ignore = "gpu originals"]
fn exposure_edits_reuse_both_smart_grids_and_match_fresh() {
    let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    let mut session = NativePhoto::new(source);
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.reconstruction = Some(Default::default());
    let retained = session_image(&engine, &mut session, &settings);
    let retained_pixels = engine.readback_image(&retained).unwrap();
    let [width, height] = retained.description().extent;
    let region = Some([width / 4, height / 4, width / 2, height / 2]);
    // Smart initializes Fast, a native detail tile, and then whole Full. Each
    // subsequent exposure edit must reuse both native finishing boundaries.
    settings.parameters.working_scale = Scale::new(2).unwrap();
    session_image(&engine, &mut session, &settings);
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.preview_region = region;
    session_image(&engine, &mut session, &settings);
    settings.parameters.preview_region = None;
    session_image(&engine, &mut session, &settings);
    for (exposure, rect) in [(0.5, region), (0.5, None), (0.75, region), (0.75, None)] {
        settings.recipe.exposure = exposure;
        settings.parameters.preview_region = rect;
        let mut profile = Profile::new(crate::profile::Mode::Gpu);
        let results = engine
            .render_native_photo(&mut session, &settings, &["final"], || false, &mut profile)
            .unwrap()
            .unwrap();
        let cached = results[0].content.image().expect("image");
        engine
            .device()
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
        assert_eq!(
            profile.gpu.len(),
            1,
            "warm slice/Full exposure should dispatch only its photographic response: {:?}",
            profile.gpu
        );
        let actual = engine.readback_image(cached).unwrap();
        let fresh = engine
            .render_samples(&session.source, &settings, &mut Profile::default())
            .unwrap();
        assert_same_pixels(
            "first/repeated exposure cached/fresh",
            &actual,
            &engine.readback_image(&fresh).unwrap(),
        );
        assert_eq!(engine.readback_image(&retained).unwrap(), retained_pixels);
    }
    // A cancelled reconstruction edit in one grid must not poison either
    // grid's generations. Resuming both must use the new noise settings.
    settings.recipe.reconstruction.as_mut().unwrap().chroma = 4;
    settings.parameters.preview_region = region;
    let before = engine.gpu_activity();
    assert!(engine
        .render_native_photo(
            &mut session,
            &settings,
            &["final"],
            || engine.gpu_activity().since(before).dispatches >= 2,
            &mut Profile::default(),
        )
        .unwrap()
        .is_none());
    for rect in [region, None] {
        settings.parameters.preview_region = rect;
        let cached = session_image(&engine, &mut session, &settings);
        let fresh = engine
            .render_samples(&session.source, &settings, &mut Profile::default())
            .unwrap();
        assert_same_pixels(
            "resumed noise edit across Smart grids",
            &engine.readback_image(&cached).unwrap(),
            &engine.readback_image(&fresh).unwrap(),
        );
    }
    assert_eq!(engine.readback_image(&retained).unwrap(), retained_pixels);
}

#[test]
#[ignore = "gpu originals"]
fn texture_edits_reuse_filtering_and_match_fresh_images() {
    let path = crate::test_originals().join("blue-parking-sign.x3f");
    let source = std::sync::Arc::new(Source::open(path).unwrap());
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(source.clone());
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    let c = crate::noise::Controls::default();
    settings.recipe.reconstruction = Some(c);
    let base = crate::noise::prepare(&source.metadata, "Sunlight", c).unwrap();
    let pattern = crate::noise::pattern_parameters(&source.metadata, base)
        .unwrap()
        .key();
    for choice in 0..=4 {
        let selected = crate::noise::Controls {
            chroma: choice,
            luminance: 4 - choice,
            ..c
        };
        let parameters = crate::noise::prepare(&source.metadata, "Sunlight", selected).unwrap();
        assert_eq!(bytemuck::bytes_of(&parameters), bytemuck::bytes_of(&base));
        assert!(
            crate::noise::pattern_parameters(&source.metadata, parameters)
                .unwrap()
                .key()
                == pattern
        );
    }
    let retained = session_image(&engine, &mut session, &settings);
    let retained_bytes = engine.readback_image(&retained).unwrap();
    for (fine, coarse, chroma, luma, fine_size, coarse_size) in [
        (1., 0.25, 2, 2, 1., 1.),
        (1., 0.25, 2, 2, 0.83, 1.37),
        (1., 0.25, 2, 2, 2., 2.),
        (0., 0., 4, 4, 1., 1.),
        (1., 1., 0, 0, 1., 1.),
    ] {
        let c = settings.recipe.reconstruction.as_mut().unwrap();
        c.texture.fine = fine;
        c.texture.coarse = coarse;
        c.texture.fine_size = fine_size;
        c.texture.coarse_size = coarse_size;
        c.chroma = chroma;
        c.luminance = luma;
        let mut profile = Profile::new(crate::profile::Mode::Wall);
        let mut result = engine
            .render_native_photo(&mut session, &settings, &["final"], || false, &mut profile)
            .unwrap()
            .unwrap();
        let cached = Box::new(result.pop().unwrap().content.into_image().expect("image"));
        engine
            .device()
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
        assert!(!profile.host.iter().any(|p| matches!(
            p.stage,
            "submit reference noise base"
                | "submit reference column conditioning"
                | "submit reference luminance ratio"
                | "submit reference pattern conditioning"
        )));
        let bytes = engine.readback_image(&cached).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
            .iter()
            .all(|v| v.is_finite()));
        let fresh = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_same_pixels(
            "texture cached/fresh",
            &bytes,
            &engine.readback_image(&fresh).unwrap(),
        );
    }
    let names = ["texture.change"];
    let mut mask_profile = Profile::new(crate::profile::Mode::Wall);
    let artifacts = engine
        .render_native_photo(&mut session, &settings, &names, || false, &mut mask_profile)
        .unwrap()
        .unwrap();
    assert_eq!(artifacts.len(), names.len());
    assert!(!mask_profile.host.iter().any(|p| p.stage == "submit color"));
    for artifact in artifacts {
        let image = Box::new(artifact.content.into_image().expect("image"));
        assert_eq!(image.description.space, crate::image::Space::LuminanceRatio);
        // Reconstruction's outputs lie on the image frame and show the
        // photograph from its place inside it.
        let frame = crate::nodes::sensor::merrill_areas::frame(&source.metadata).unwrap();
        let window = source.metadata.record.extent.window;
        assert_eq!(
            image.description.extent,
            [frame[2] - frame[0], frame[3] - frame[1]]
        );
        assert_eq!(
            image.view().crop,
            std::array::from_fn(|edge| window[edge] - frame[edge % 2])
        );
        let bytes = engine.readback_image(&image).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
            .iter()
            .all(|v| v.is_finite()));
        if artifact.name == "texture.change" {
            assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
                .iter()
                .all(|v| *v == 1.));
        }
    }
    settings.recipe.rendering = crate::render::Rendering::Monochrome;
    let mono_auto = settings
        .recipe
        .effective_sharpen_amount(&source.metadata)
        .unwrap();
    settings
        .recipe
        .reconstruction
        .as_mut()
        .unwrap()
        .texture
        .fine = 0.4;
    assert_eq!(
        settings
            .recipe
            .effective_sharpen_amount(&source.metadata)
            .unwrap(),
        mono_auto
    );
    assert_same_pixels(
        "immutable prior texture image",
        &retained_bytes,
        &engine.readback_image(&retained).unwrap(),
    );
}

#[test]
#[ignore = "gpu originals"]
fn repair_preparation_is_shared_from_the_engine_store_and_matches_fresh() {
    use crate::{nodes::sensor::camera_repair, render::Keep, render::RepairThreshold as Threshold};
    let dir = crate::test_originals();
    let source = Arc::new(Source::open(dir.join("blue-parking-sign.x3f")).unwrap());
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(source.clone());
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    let early = engine
        .render_native_photo(
            &mut session,
            &settings,
            &["sensor.layers"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    drop(early);
    let retained = session_image(&engine, &mut session, &settings);
    let retained_pixels = engine.readback_image(&retained).unwrap();
    // The camera threshold's repair is the store's, not the session's.
    engine
        .prepared::<camera_repair::Prepared>(
            &source.metadata,
            crate::render::recipes::merrill::repair::key(Threshold::Camera),
            Keep::Recent,
            || panic!("the render stored its repair"),
        )
        .unwrap();
    assert_eq!(session.resources().preparation_bytes, 0);
    for threshold in [
        Some(Threshold::Camera),
        Some(Threshold::Manual(0)),
        None,
        Some(Threshold::Manual(15)),
        Some(Threshold::Camera),
    ] {
        settings.recipe.repair = threshold;
        let cached = session_image(&engine, &mut session, &settings);
        let fresh = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        assert_same_pixels(
            "repair setting",
            &engine.readback_image(&cached).unwrap(),
            &engine.readback_image(&fresh).unwrap(),
        );
    }
    assert_same_pixels(
        "retained before edits",
        &engine.readback_image(&retained).unwrap(),
        &retained_pixels,
    );

    let other = Arc::new(Source::open(dir.join("turquoise-still-life.x3f")).unwrap());
    let mut other_session = NativePhoto::new(other.clone());
    let cached = session_image(&engine, &mut other_session, &settings);
    let fresh = engine
        .render(&other, &settings, &mut Profile::default())
        .unwrap();
    assert_same_pixels(
        "different source",
        &engine.readback_image(&cached).unwrap(),
        &engine.readback_image(&fresh).unwrap(),
    );
    drop((cached, fresh, other_session));

    let second = Engine::test_executor();
    let rerender = session_image(&second, &mut session, &settings);
    let second_fresh = second
        .render(&source, &settings, &mut Profile::default())
        .unwrap();
    assert_same_pixels(
        "different engine",
        &second.readback_image(&rerender).unwrap(),
        &second.readback_image(&second_fresh).unwrap(),
    );
    assert_same_pixels(
        "retained first engine",
        &engine.readback_image(&retained).unwrap(),
        &retained_pixels,
    );
}

/// One original of each family.
const FAMILY_ORIGINALS: [&str; 3] = ["blue-parking-sign", "dp1", "dp2-quattro"];

/// An edit that reaches the tone equalizer, sharpening, local contrast,
/// dehaze, adaptive tone and the resize, shifted by `exposure`.
fn edited_for_display(source: &Source, exposure: f32) -> RenderRequest {
    let record = &source.metadata.record;
    let mut settings = crate::render::camera_settings(record, None)
        .unwrap()
        .into_request();
    {
        let recipe = &mut settings.recipe;
        recipe.exposure = exposure;
        recipe.tone.contrast = 0.25;
        recipe.tone.shadows = 0.1;
        recipe.tone.highlights = -0.2;
        recipe.saturation = 1.2;
        recipe.tonal_ranges.shadows = 0.5;
        recipe.tonal_ranges.highlights = -0.3;
        recipe.photographic.base_response = crate::render::BaseResponse::Natural;
        recipe.photographic.tone_method = crate::render::PhotographicMethod::Universal;
        recipe.photographic.local_contrast = 0.5;
        recipe.photographic.sharpening.amount = 0.6;
        recipe.dehaze.amount = 0.4;
        recipe.dehaze.shadow = Some([0.3; 3]);
        settings.parameters.output_size = Some(if record.extent.orientation % 180 == 90 {
            [800, 1200]
        } else {
            [1200, 800]
        });
    }
    settings
}

/// Outputs that every pixel is written to are taken from the pool without
/// being cleared. A render that reuses storage another render left full must
/// equal one whose storage is all new.
#[test]
#[ignore = "gpu originals"]
fn a_render_on_reused_storage_matches_one_on_new_storage() {
    let dir = crate::test_originals();
    for name in FAMILY_ORIGINALS {
        let source = Source::open(dir.join(format!("{name}.x3f"))).unwrap();
        let settings = edited_for_display(&source, 0.4);
        let render = |engine: &Engine, settings: &RenderRequest| {
            let image = engine
                .render(&source, settings, &mut Profile::default())
                .unwrap();
            engine.readback_image(&image).unwrap()
        };
        let expected = render(&Engine::new().unwrap(), &settings);
        let engine = Engine::new().unwrap();
        // Another edit of the same photo leaves storage of the same sizes
        // holding a different image.
        render(&engine, &edited_for_display(&source, -1.5));
        let reused = engine.gpu.activity().reused_bytes;
        let actual = render(&engine, &settings);
        assert!(
            engine.gpu.activity().reused_bytes > reused,
            "{name} reused no storage"
        );
        assert_same_pixels(name, &actual, &expected);
    }
}

/// The most shader invocations one submission may make for each stored
/// sample of the photo. The largest today widens the sensor codes: one
/// invocation for each of a sample's three layers, rounded up to whole
/// workgroups. So a submission is at most one operation over every layer of
/// the photo, never several operations queued together. This bounds the work
/// a frame can queue behind. It does not bound time, and one such submission
/// is far more than a slice of a frame.
const MOST_INVOCATIONS_PER_STORED_SAMPLE_IN_ONE_SUBMISSION: u64 = 4;

/// Kernels an edited render of any family dispatches. Seeing them shows the
/// observation recorded the render.
const EXPECTED_KERNELS: [&str; 4] = [
    shader::sensor::sensor_widen::SENSOR_WIDEN.label(),
    shader::finish::photographic::tone::PHOTOGRAPHIC_TONE.label(),
    shader::finish::dehaze::DEHAZE_APPLY.label(),
    shader::finish::photographic::local_contrast::LOCAL_APPLY.label(),
];

#[test]
#[ignore = "gpu originals"]
fn one_submission_is_at_most_one_operation_over_the_photo() {
    let dir = crate::test_originals();
    for name in FAMILY_ORIGINALS {
        let engine = Engine::new().unwrap();
        let source = Source::open(dir.join(format!("{name}.x3f"))).unwrap();
        engine
            .render(
                &source,
                &edited_for_display(&source, 0.4),
                &mut Profile::default(),
            )
            .unwrap();
        let observed = engine.gpu.observed();
        let kernels = observed.kernels();
        for expected in EXPECTED_KERNELS {
            assert!(
                kernels.contains(expected),
                "{name} did not record {expected}"
            );
        }
        let [width, height] = source.metadata.record.extent.stored;
        let samples = u64::from(width) * u64::from(height);
        let largest = observed.largest_submission();
        assert!(largest.invocations > 0, "{name} recorded no submission");
        assert!(
            largest.invocations <= MOST_INVOCATIONS_PER_STORED_SAMPLE_IN_ONE_SUBMISSION * samples,
            "{name}: {largest:?} over {samples} stored samples"
        );
    }
}
