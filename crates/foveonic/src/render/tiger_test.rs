//! Checks Tiger's complete recipe, channel masks, supported looks and immutable session results.

use super::*;
use crate::source::Source;
use std::hash::{Hash, Hasher};

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hash);
    hash.finish()
}

#[test]
#[ignore = "requires GPU and TIGER_X3F original"]
fn original_tiger_modes_masks_and_retained_results() {
    let source = Source::open(
        std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
            .join("sd-quattro-h.x3f"),
    )
    .unwrap();
    let family = crate::render::family_of(&source.metadata).unwrap();
    assert!(family.editing_available(Some(&source.metadata)));
    assert!(recipes::quattro::fast_available(&source.metadata));
    let modes = source.metadata.record.offers.color_modes.clone();
    assert_eq!(modes.len(), 10);
    let source_hash = fingerprint(bytemuck::cast_slice(source.samples().as_ref()));
    let engine = Engine::test_executor();
    let mut session = NativePhoto::new(source);
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.parameters.output_size = Some([600, 400]);
    let results = engine
        .render_native_photo(
            &mut session,
            &settings,
            &["final", "highlight-restoration.recovery-mask"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    let retained = results[0].content.image().expect("image");
    assert_eq!(retained.view().extent, [600, 400]);
    let original = engine.readback_image(retained).unwrap();
    let mask = results[1].content.image().expect("image");
    assert_eq!(mask.description().extent, [3328, 2240]);
    assert_eq!(mask.view().crop, [0, 0, 3328, 2240]);
    assert_eq!(mask.view().extent, [3328, 2240]);
    let mask_bytes = engine.readback_image(mask).unwrap();
    assert!(bytemuck::cast_slice::<u8, f32>(&mask_bytes)
        .iter()
        .all(|&value| value == 0. || value == 1.));
    let texture = engine
        .view_texture(mask, Some([208, 140]), &mut Profile::default())
        .unwrap();
    assert_eq!(texture.description().space, crate::image::Space::SensorMask);
    assert_eq!(texture.description().extent, [208, 140]);
    for mode in &modes {
        settings.color_mode = mode.to_string();
        let image = engine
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
        let image = Box::new(image.content.into_image().expect("image"));
        let bytes = engine.readback_image(&image).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
            .iter()
            .all(|v| v.is_finite() && (0. ..=1.).contains(v)));
        if mode == "Standard" {
            assert_eq!(bytes, original);
        }
    }
    assert_eq!(engine.readback_image(retained).unwrap(), original);
    assert_eq!(engine.readback_image(mask).unwrap(), mask_bytes);
    assert_eq!(
        fingerprint(bytemuck::cast_slice(session.source().samples().as_ref())),
        source_hash
    );
}

fn session_image(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &Settings,
    profile: &mut Profile,
) -> RenderedImage {
    let artifact = engine
        .render_native_photo(session, settings, &["final"], || false, profile)
        .unwrap()
        .unwrap()
        .pop()
        .unwrap();
    let image = Box::new(artifact.content.into_image().expect("image"));
    *image
}

#[test]
#[ignore = "requires GPU and TIGER_X3F original"]
fn tiger_fast_edits_and_regional_full_preserve_geometry_samples_and_reuse() {
    let engine = Engine::test_executor();
    for rotation in [0, 90] {
        let mut source = Source::open(
            std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
                .join("sd-quattro-h.x3f"),
        )
        .unwrap();
        Arc::make_mut(&mut source.metadata)
            .record
            .extent
            .orientation = rotation;
        let source_hash = fingerprint(bytemuck::cast_slice(source.samples().as_ref()));
        let mut session = NativePhoto::new(source);
        let mut settings = Settings::new(
            "Sunlight",
            if rotation == 0 {
                "Standard"
            } else {
                "Portrait"
            },
        );
        settings.highlight_amount = Some(0.4);
        let full = engine
            .render(session.source(), &settings, &mut Profile::default())
            .unwrap();
        let [width, height] = full.view().extent;
        let expected = engine.readback_image(&full).unwrap();
        drop(full);
        let warm_native = session_image(&engine, &mut session, &settings, &mut Profile::default());
        assert_eq!(engine.readback_image(&warm_native).unwrap(), expected);
        drop(warm_native);

        settings.parameters.working_scale = Scale::new(2).unwrap();
        let started = Instant::now();
        let fast = session_image(&engine, &mut session, &settings, &mut Profile::default());
        let fast_bytes = engine.readback_image(&fast).unwrap();
        eprintln!(
            "Tiger {rotation}° first Fast including readback: {:?}",
            started.elapsed()
        );
        assert_eq!(fast.view().extent, [width / 2, height / 2]);
        assert!(bytemuck::cast_slice::<u8, f32>(&fast_bytes)
            .iter()
            .all(|v| v.is_finite() && (0. ..=1.).contains(v)));
        let fresh = engine
            .render(session.source(), &settings, &mut Profile::default())
            .unwrap();
        assert_eq!(engine.readback_image(&fresh).unwrap(), fast_bytes);
        drop(fresh);
        let fast_hash = fingerprint(&fast_bytes);
        drop(fast_bytes);
        let mut edited = settings.clone();
        edited.exposure = 0.3;
        edited.reconstruction = Some(crate::noise::Controls {
            chroma: 1,
            luminance: 4,
            detail: 0.25,
            ..crate::render::family(crate::source::ProcessingFamily::Quattro)
                .default_noise_controls()
        });
        let cached = session_image(&engine, &mut session, &edited, &mut Profile::default());
        let fresh = engine
            .render(session.source(), &edited, &mut Profile::default())
            .unwrap();
        assert_eq!(
            engine.readback_image(&cached).unwrap(),
            engine.readback_image(&fresh).unwrap()
        );
        assert_ne!(
            fingerprint(&engine.readback_image(&cached).unwrap()),
            fast_hash
        );
        drop((cached, fresh));

        let restored = session_image(&engine, &mut session, &settings, &mut Profile::default());
        assert_eq!(
            fingerprint(&engine.readback_image(&restored).unwrap()),
            fast_hash
        );
        drop(restored);

        // The Fast image shares native highlight restoration. Its later native
        // stages replaced the warm render's, so the first tile rebuilds them
        // once and the tiles after it reuse them.
        assert!(
            session.checkpoints().entries.iter().any(|entry| {
                entry.working_scale == 1 && entry.role == "highlight-restoration.rgb"
            }),
            "native highlight restoration was not retained before detail"
        );
        settings.parameters.working_scale = Scale::NATIVE;
        let tiles = [[0, 0], [width / 2, height / 2], [width - 480, height - 320]];
        for (index, [x, y]) in tiles.into_iter().enumerate() {
            settings.parameters.preview_region = Some([x, y, x + 480, y + 320]);
            let started = Instant::now();
            let mut profile = Profile::new(crate::profile::Mode::Wall);
            let tile = session_image(&engine, &mut session, &settings, &mut profile);
            let reused = [
                "restore directional highlights",
                "filter RGB at two scales",
                "apply adaptive raw color",
            ];
            for stage in &reused[..if index == 0 { 1 } else { reused.len() }] {
                assert!(
                    !profile.host.iter().any(|timing| timing.stage == *stage),
                    "detail repeated {stage}"
                );
            }
            let bytes = engine.readback_image(&tile).unwrap();
            assert_eq!(tile.view().extent, [480, 320]);
            // The patch is stored on its planned rectangle and shows its crop of it.
            let [left, top, ..] = tile.view().crop.map(|v| v as usize);
            let stored = tile.description().extent[0] as usize;
            for row in 0..320 {
                let at = ((top + row) * stored + left) * 12;
                let start = (((y as usize + row) * width as usize + x as usize) * 3) * 4;
                assert_eq!(
                    &bytes[at..at + 480 * 12],
                    &expected[start..start + 480 * 12],
                    "Tiger regional Full differs at {x},{y}, rotation {rotation}"
                );
            }
            eprintln!(
                "Tiger {rotation}° Full tile {x},{y} including readback: {:?}",
                started.elapsed()
            );
        }
        settings.parameters.preview_region = None;
        let before = engine.gpu_activity();
        let mut profile = Profile::new(crate::profile::Mode::Wall);
        let completed = session_image(&engine, &mut session, &settings, &mut profile);
        let activity = engine.gpu_activity().since(before);
        assert!(
            activity.upload_bytes
                < crate::gpu::sensor_upload_bytes(&session.source().pixels).unwrap(),
            "continuation uploaded original again"
        );
        for stage in [
            "extract sensor phases",
            "restore directional highlights",
            "filter RGB at two scales",
            "apply adaptive raw color",
        ] {
            assert!(
                !profile.host.iter().any(|timing| timing.stage == stage),
                "continuation repeated {stage}"
            );
        }
        assert_eq!(engine.readback_image(&completed).unwrap(), expected);
        assert_eq!(
            fingerprint(&engine.readback_image(&fast).unwrap()),
            fast_hash
        );
        assert_eq!(
            fingerprint(bytemuck::cast_slice(session.source().samples().as_ref())),
            source_hash
        );
    }
}
