//! Checks that a Merrill patch equals the same part of the whole view across edits, sizes and orientations.

use super::super::patch_test::{
    assert_patches_follow_an_authored_rotation, assert_picks_match, shown, whole_linear,
};
use crate::{
    image::Shown,
    inspection::Content,
    profile::Profile,
    render::{BaseResponse, Engine, NativePhoto, PhotographicMethod, RenderRequest, Rendering},
    source::Source,
};
use std::sync::Arc;

/// Every edit whose operations read a neighbourhood after the patch's cut,
/// one at a time so a failure names its operation.
fn edits() -> Vec<(&'static str, RenderRequest)> {
    let plain = || {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.detail.sharpening.camera_amount = Some(0.75);
        settings
    };
    let edit = |name, change: fn(&mut RenderRequest)| {
        let mut settings = plain();
        change(&mut settings);
        (name, settings)
    };
    vec![
        ("plain", plain()),
        edit("noise", |s| {
            s.recipe.noise.chroma = 4;
            s.recipe.noise.color_luminance = 4;
        }),
        edit("local contrast", |s| {
            s.recipe.tone_enabled = true;
            s.recipe.photographic.tone_method = PhotographicMethod::Universal;
            s.recipe.photographic.local_contrast = 0.4;
        }),
        edit("universal sharpening", |s| {
            s.recipe.detail.sharpening.enabled = true;
            s.recipe.detail.sharpening.method = PhotographicMethod::Universal;
            s.recipe.detail.sharpening.universal.amount = 1.;
            s.recipe.detail.sharpening.universal.radius = 2.;
        }),
        edit("colour editor", |s| {
            s.recipe.color_editor_enabled = true;
            s.recipe.photographic.color_editor.bands[0].lightness = 0.5;
            s.recipe.photographic.color_editor.bands[3].saturation = 0.4;
        }),
        edit("shadows", |s| {
            s.recipe.noise.neutralize_shadows.strength = 0.8
        }),
        edit("adaptive tone", |s| {
            s.recipe.tone_enabled = true;
            s.recipe.photographic.tone_method = PhotographicMethod::Universal;
            s.recipe.photographic.base_response = BaseResponse::Natural;
        }),
        edit("tonal ranges", |s| {
            s.recipe.tone_enabled = true;
            s.recipe.photographic.tone_method = PhotographicMethod::Universal;
            s.recipe.tonal_ranges.whites = -1.;
            s.recipe.tonal_ranges.shadows = 0.4;
        }),
        edit("dehaze", |s| s.recipe.dehaze.amount = 35.),
        edit("monochrome", |s| {
            s.recipe.rendering = Rendering::Monochrome;
            s.recipe.noise.monochrome_luminance = 2;
            s.recipe.detail.restoration.texture.fine = 1.5;
            s.recipe.detail.restoration.texture.coarse = 0.5;
            s.recipe.detail.restoration.texture.fine_size = 2.;
            s.recipe.detail.restoration.texture.coarse_size = 2.;
        }),
        edit("authored crop", |s| {
            s.recipe.crop.bounds = [0.1, 0.15, 0.85, 0.9]
        }),
    ]
}

fn assert_patches_match(name: &str, rotations: &[u32], edits: &[(&'static str, RenderRequest)]) {
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    for &rotation in rotations {
        let mut source = Source::open(root.join(name)).unwrap();
        Arc::make_mut(&mut source.metadata)
            .record
            .extent
            .orientation = rotation;
        let source = Arc::new(source);
        let mut plain = None;
        for (edit, settings) in edits {
            let mut settings = settings.clone();
            crate::render::family_of(&source.metadata)
                .unwrap()
                .normalize(&mut settings.recipe);
            assert!(
                settings.regional_preview_available(&source.metadata),
                "{edit}"
            );
            let whole = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            // An edit the recipe drops would leave this gate testing nothing.
            let (view, _) = shown(&engine, &whole);
            match &plain {
                None => plain = Some(view),
                Some(plain) => assert!(*plain != view, "{name}: {edit} changes nothing"),
            }
            // A patch is placed on the camera view, before the authored crop.
            let (expected, expected_pitch) = shown(&engine, &whole.without_crop());
            let linear = whole_linear(&engine, &source, &settings, |image| image.without_crop());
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
                let Content::Patch(patch) = &artifacts[0].content else {
                    panic!("expected a patch")
                };
                let extent = [rect[2] - rect[0], rect[3] - rect[1]];
                assert_eq!(patch.view().extent, extent);
                // A patch processes its own rectangle, not the whole frame. How
                // much it processes follows its support rules; whether a radius is
                // larger than needed is reported by the per-operation reach
                // test, since only an understated radius changes samples.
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
                    let [x, y] = patch.0.pixel_at_uv(uv).unwrap();
                    assert_eq!(
                        [x + origin[0], y + origin[1]],
                        uncropped.pixel_at_uv([at(0), at(1)]).unwrap(),
                        "{name}, rotation {rotation}, {edit}, patch {rect:?}: pick at {uv:?}"
                    );
                }
                assert_picks_match(
                    &engine,
                    &mut session,
                    &settings,
                    &linear,
                    rect,
                    &format!("{name}, rotation {rotation}, {edit}, patch {rect:?}"),
                );
            }
            settings.parameters.preview_region = None;
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn high_resolution_patches_equal_the_whole_view_for_every_neighbourhood_edit() {
    assert_patches_match("blue-parking-sign.x3f", &[0, 90], &edits());
    assert_patches_match("blue-parking-sign.x3f", &[180, 270], &edits()[..1]);
}

#[test]
#[ignore = "gpu originals"]
fn medium_resolution_patches_equal_the_whole_view_for_every_neighbourhood_edit() {
    assert_patches_match("dp3-merrill-medium.x3f", &[0, 90, 180, 270], &edits()[..2]);
    assert_patches_match("dp3-merrill-medium.x3f", &[0], &edits());
}

#[test]
#[ignore = "gpu originals"]
fn low_resolution_patches_equal_the_whole_view_for_every_neighbourhood_edit() {
    assert_patches_match("dp3-merrill-low.x3f", &[0, 270], &edits());
}

/// An authored rotation renders a patch of the rotated view: quarter turns,
/// and fine rotation, whose view maps each sample through the whole view's
/// affine map, with and without an authored crop.
#[test]
#[ignore = "gpu originals"]
fn patches_follow_an_authored_rotation() {
    let cropped = [0.1, 0.15, 0.85, 0.9];
    let full = crate::crop::Crop::default().bounds;
    assert_patches_follow_an_authored_rotation(&[
        ("blue-parking-sign.x3f", 1, 0., full),
        ("blue-parking-sign.x3f", 3, 0., full),
        ("blue-parking-sign.x3f", 0, 3., full),
        ("blue-parking-sign.x3f", 1, -7., cropped),
        ("dp3-merrill-medium.x3f", 1, 0., full),
        ("dp3-merrill-medium.x3f", 2, 0., full),
        ("dp3-merrill-medium.x3f", 0, -4., cropped),
        ("dp3-merrill-medium.x3f", 3, 11., full),
        ("dp3-merrill-low.x3f", 1, 6., full),
    ]);
}
