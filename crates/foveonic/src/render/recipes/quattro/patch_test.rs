//! Checks that a Quattro patch equals the same part of the whole view across shared edits.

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

/// Every shared edit whose operations read a neighbourhood after the crop,
/// one at a time so a failure names its operation. Shadow neutralization is
/// Merrill's own control, so a Quattro recipe never has it.
fn edits() -> Vec<(&'static str, RenderRequest)> {
    let edit = |name, change: fn(&mut RenderRequest)| {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        change(&mut settings);
        (name, settings)
    };
    vec![
        edit("plain", |_| {}),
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
        edit("monochrome", |s| s.recipe.rendering = Rendering::Monochrome),
    ]
}

/// A Quattro patch equals the same part of the whole view for every shared
/// edit, each of which changes the view, and processes less than the whole
/// photograph.
#[test]
#[ignore = "excluded: reads dp3-quattro-iso800.x3f, which has no pinned identity or public origin"]
fn high_resolution_patches_equal_the_whole_view_for_every_shared_edit() {
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    for name in ["dp2-quattro.x3f", "dp3-quattro-iso800.x3f"] {
        let source = Arc::new(Source::open(root.join(name)).unwrap());
        let mut plain = None;
        for (edit, settings) in edits() {
            let mut settings = settings;
            crate::render::family_of(&source.metadata)
                .unwrap()
                .normalize(&mut settings.recipe);
            assert!(settings.regional_preview_available(&source.metadata));
            let whole = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            let (expected, expected_pitch) = shown(&engine, &whole);
            let linear = whole_linear(&engine, &source, &settings, Clone::clone);
            // An edit the recipe drops would leave this gate testing nothing.
            match &plain {
                None => plain = Some(expected.clone()),
                Some(plain) => assert!(*plain != expected, "{name}: {edit} changes nothing"),
            }
            let [w, h] = whole.view().extent;
            let mut session = NativePhoto::new(source.clone());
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
                // The patch inputs, which the crop produces before the shared
                // edits, are planned to cover the patch and less than the
                // whole photograph.
                let graph = engine
                    .prepare_recipe(
                        super::super::RecipeInput::Original(&source),
                        &settings,
                        super::super::RequestedOutputs::Photographic(&["final"]),
                        &mut Profile::default(),
                        &mut crate::interactive::Execution::default(),
                    )
                    .unwrap()
                    .0
                    .built
                    .graph;
                let extents = graph.extents(source.storage_extent().map(|v| v as u32));
                assert!(!graph.patch_inputs.is_empty());
                for &id in &graph.patch_inputs {
                    let [pw, ph] = extents[id];
                    assert!(
                        pw >= rect[2] - rect[0] && ph >= rect[3] - rect[1] && pw * ph < w * h,
                        "{name}, {edit}, patch {rect:?}: planned {:?}",
                        extents[id]
                    );
                }
                let Content::Patch(patch) = &artifacts[0].content else {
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
                        "{name}, {edit}, patch {rect:?}, row {y}"
                    );
                }
                assert_picks_match(
                    &engine,
                    &mut session,
                    &settings,
                    &linear,
                    rect,
                    &format!("{name}, {edit}, patch {rect:?}"),
                );
            }
        }
    }
}

/// An authored rotation renders a patch of the rotated view, on a landscape
/// and a portrait Quattro, whose recipe bakes the camera orientation.
#[test]
#[ignore = "excluded: reads dp3-quattro-iso800.x3f, which has no pinned identity or public origin"]
fn patches_follow_an_authored_rotation() {
    let cropped = [0.1, 0.15, 0.85, 0.9];
    let full = crate::crop::Crop::default().bounds;
    assert_patches_follow_an_authored_rotation(&[
        ("dp2-quattro.x3f", 1, 0., full),
        ("dp2-quattro.x3f", 2, 0., full),
        ("dp2-quattro.x3f", 0, 3., full),
        ("dp2-quattro.x3f", 1, -7., cropped),
        ("dp3-quattro-iso800.x3f", 3, 0., full),
        ("dp3-quattro-iso800.x3f", 0, -4., cropped),
    ]);
}
