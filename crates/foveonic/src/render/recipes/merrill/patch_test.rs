//! Checks that a Merrill patch equals the same part of the whole view across edits, sizes and orientations.

use crate::{
    image::RenderedImage,
    inspection::Content,
    profile::Profile,
    render::{BaseResponse, Engine, NativePhoto, PhotographicMethod, Rendering, Settings},
    source::Source,
};
use std::sync::Arc;

/// What a tile draws: the view texture's bytes and their row pitch.
fn shown(engine: &Engine, image: &RenderedImage) -> (Vec<u8>, usize) {
    let extent = image.view().extent;
    let texture = engine
        .view_texture(image, None, &mut Profile::default())
        .unwrap();
    let pitch = (extent[0] * 16).div_ceil(256) * 256;
    let bytes = engine
        .gpu
        .readback_texture(texture.texture(), extent, pitch)
        .unwrap();
    (bytes, pitch as usize)
}

/// Every edit whose operations read a neighbourhood after the patch's cut,
/// one at a time so a failure names its operation.
fn edits() -> Vec<(&'static str, Settings)> {
    let plain = || {
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.sharpen_amount = Some(0.75);
        settings
    };
    let edit = |name, change: fn(&mut Settings)| {
        let mut settings = plain();
        change(&mut settings);
        (name, settings)
    };
    vec![
        ("plain", plain()),
        edit("noise", |s| s.reconstruction = Some(Default::default())),
        edit("local contrast", |s| {
            s.tone_enabled = true;
            s.photographic.local_contrast = 0.4;
        }),
        edit("universal sharpening", |s| {
            s.sharpening_enabled = true;
            s.photographic.sharpening.method = PhotographicMethod::Universal;
            s.photographic.sharpening.amount = 1.;
            s.photographic.sharpening.radius = 2.;
        }),
        edit("colour editor", |s| {
            s.color_editor_enabled = true;
            s.photographic.color_editor.bands[0].lightness = 0.5;
            s.photographic.color_editor.bands[3].saturation = 0.4;
        }),
        edit("shadows", |s| s.neutralize_shadows.strength = 0.8),
        edit("adaptive tone", |s| {
            s.tone_enabled = true;
            s.photographic.tone_method = PhotographicMethod::Universal;
            s.photographic.base_response = BaseResponse::Natural;
        }),
        edit("tonal ranges", |s| {
            s.tone_enabled = true;
            s.tonal_ranges.whites = -1.;
            s.tonal_ranges.shadows = 0.4;
        }),
        edit("dehaze", |s| s.dehaze.amount = 35.),
        edit("monochrome", |s| {
            s.rendering = Rendering::Monochrome;
            s.monochrome.noise = 2;
            s.monochrome.texture.fine = 1.5;
            s.monochrome.texture.coarse = 0.5;
            s.monochrome.texture.fine_size = 2.;
            s.monochrome.texture.coarse_size = 2.;
        }),
        edit("authored crop", |s| s.crop.bounds = [0.1, 0.15, 0.85, 0.9]),
    ]
}

fn assert_patches_match(name: &str, rotations: &[u32], edits: &[(&'static str, Settings)]) {
    let root = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let engine = Engine::test_executor();
    for &rotation in rotations {
        let mut source = Source::open(root.join(name)).unwrap();
        Arc::make_mut(&mut source.metadata)
            .record
            .extent
            .orientation = rotation;
        let source = Arc::new(source);
        for (edit, settings) in edits {
            let mut settings = settings.clone();
            crate::render::family_of(&source.metadata)
                .unwrap()
                .normalize(&mut settings);
            assert!(
                settings.regional_preview_available(&source.metadata),
                "{edit}"
            );
            let whole = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            // A patch is placed on the camera view, before the authored crop.
            let (expected, expected_pitch) = shown(&engine, &whole.without_crop());
            let [w, h] = whole.uncropped_view().extent;
            let mut session = NativePhoto::new(source.clone());
            // A central patch crosses tile seams; corners meet the frame.
            for rect in [
                [w / 2 - 150, h / 2 - 110, w / 2 + 151, h / 2 + 113],
                [0, 0, 200, 220],
                [w - 233, h - 171, w, h],
            ] {
                settings.parameters.preview_region = Some(rect);
                let artifacts = engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap();
                let Content::Image(patch) = &artifacts[0].content else {
                    panic!("expected a patch")
                };
                let extent = [rect[2] - rect[0], rect[3] - rect[1]];
                assert_eq!(patch.view().extent, extent);
                // A patch processes its own rectangle, not the whole frame.
                let [pw, ph] = patch.description().extent;
                let [ww, wh] = whole.description().extent;
                assert!(
                    pw * ph < ww * wh,
                    "{name}, {edit}: the patch rendered the whole frame"
                );
                let (actual, pitch) = shown(&engine, patch);
                for y in 0..extent[1] as usize {
                    let row = &actual[y * pitch..][..extent[0] as usize * 16];
                    let start = (y + rect[1] as usize) * expected_pitch + rect[0] as usize * 16;
                    assert!(
                        row == &expected[start..start + extent[0] as usize * 16],
                        "{name}, rotation {rotation}, {edit}, patch {rect:?}, row {y}"
                    );
                }
                // Scopes and pickers read a patch where the whole view does.
                let uncropped = whole.without_crop();
                assert_eq!(
                    engine
                        .scopes(patch, None, &mut Profile::default())
                        .unwrap()
                        .counts,
                    engine
                        .scopes(&uncropped, Some(rect), &mut Profile::default())
                        .unwrap()
                        .counts,
                    "{name}, rotation {rotation}, {edit}, patch {rect:?}: scopes"
                );
                let origin = patch.view().sampling.unwrap().origin;
                for uv in [[0., 0.], [0.37, 0.61], [0.999, 0.998]] {
                    let at = |axis: usize| {
                        (rect[axis] as f32 + uv[axis] * extent[axis] as f32) / [w, h][axis] as f32
                    };
                    let [x, y] = patch.pixel_at_uv(uv).unwrap();
                    assert_eq!(
                        [x + origin[0], y + origin[1]],
                        uncropped.pixel_at_uv([at(0), at(1)]).unwrap(),
                        "{name}, rotation {rotation}, {edit}, patch {rect:?}: pick at {uv:?}"
                    );
                }
            }
            settings.parameters.preview_region = None;
        }
    }
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn high_resolution_patches_equal_the_whole_view_for_every_neighbourhood_edit() {
    assert_patches_match("blue-parking-sign.x3f", &[0, 90], &edits());
    assert_patches_match("blue-parking-sign.x3f", &[180, 270], &edits()[..1]);
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn medium_resolution_patches_equal_the_whole_view_for_every_neighbourhood_edit() {
    assert_patches_match("dp3-merrill-medium.x3f", &[0, 90, 180, 270], &edits()[..2]);
    assert_patches_match("dp3-merrill-medium.x3f", &[0], &edits());
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn low_resolution_patches_equal_the_whole_view_for_every_neighbourhood_edit() {
    assert_patches_match("dp3-merrill-low.x3f", &[0, 270], &edits());
}

/// Fine authored rotation of a resampled photograph is an open gap: it
/// renders the whole frame rather than a patch.
#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn fine_rotation_of_a_medium_patch_still_renders_the_whole_frame() {
    let root = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let source = Source::open(root.join("dp3-merrill-medium.x3f")).unwrap();
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.rotation.turns = 1;
    assert!(settings.regional_preview_available(&source.metadata));
    settings.rotation.degrees = 7.;
    assert!(!settings.regional_preview_available(&source.metadata));
}

/// A quarter turn of the composition renders a patch of the turned view.
#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn patches_follow_an_authored_quarter_turn() {
    let root = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let engine = Engine::test_executor();
    for (name, turns) in [
        ("blue-parking-sign.x3f", 1),
        ("blue-parking-sign.x3f", 3),
        ("dp3-merrill-medium.x3f", 1),
        ("dp3-merrill-medium.x3f", 2),
    ] {
        let source = Arc::new(Source::open(root.join(name)).unwrap());
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.sharpen_amount = Some(0.75);
        settings.rotation.turns = turns;
        let whole = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        let (expected, expected_pitch) = shown(&engine, &whole);
        let [w, h] = whole.view().extent;
        let mut session = NativePhoto::new(source.clone());
        for rect in [
            [w / 2 - 120, h / 2 - 90, w / 2 + 121, h / 2 + 93],
            [0, 0, 160, 140],
        ] {
            settings.parameters.preview_region = Some(rect);
            let artifacts = engine
                .render_native_photo(
                    &mut session,
                    &settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap();
            let Content::Image(patch) = &artifacts[0].content else {
                panic!("expected a patch")
            };
            let extent = [rect[2] - rect[0], rect[3] - rect[1]];
            assert_eq!(patch.view().extent, extent);
            let (actual, pitch) = shown(&engine, patch);
            for y in 0..extent[1] as usize {
                let row = &actual[y * pitch..][..extent[0] as usize * 16];
                let start = (y + rect[1] as usize) * expected_pitch + rect[0] as usize * 16;
                assert!(
                    row == &expected[start..start + extent[0] as usize * 16],
                    "{name}, turns {turns}, patch {rect:?}, row {y}"
                );
            }
        }
    }
}
