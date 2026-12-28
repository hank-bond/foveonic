//! Checks shared by every family's patch gate: what a patch shows, and that it follows an authored rotation.

use crate::{
    image::{RenderedImage, Shown},
    inspection::Content,
    profile::Profile,
    render::{Engine, NativePhoto, RenderRequest},
    source::Source,
};
use std::sync::Arc;

/// What a tile draws: the view texture's bytes and their row pitch.
pub(super) fn shown(engine: &Engine, image: &(impl Shown + ?Sized)) -> (Vec<u8>, usize) {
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

/// The whole linear base of `settings`, which picks read, placed as `place`
/// places the whole view a patch is compared with.
pub(super) fn whole_linear(
    engine: &Engine,
    source: &Source,
    settings: &RenderRequest,
    place: impl Fn(&RenderedImage) -> RenderedImage,
) -> RenderedImage {
    let artifact = engine
        .render_artifacts(source, settings, &["linear.base"], &mut Profile::default())
        .unwrap()
        .remove(0);
    place(&artifact.content.into_image().expect("a whole linear base"))
}

/// White balance and Color Range picks on a patch of the linear base read
/// what the whole render's picks read at the same place, also at the
/// patch's edges, and refuse the same places. `settings` requests the
/// patch, `shown` is its rectangle of `whole`'s view.
pub(super) fn assert_picks_match(
    engine: &Engine,
    session: &mut NativePhoto,
    settings: &RenderRequest,
    whole: &RenderedImage,
    shown: [u32; 4],
    label: &str,
) {
    let artifacts = engine
        .render_native_photo(
            session,
            settings,
            &["linear.base"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap();
    let Content::Patch(patch) = &artifacts[0].content else {
        panic!("{label}: expected a patch of the linear base")
    };
    let extent = [shown[2] - shown[0], shown[3] - shown[1]];
    assert_eq!(patch.view().extent, extent, "{label}: linear base patch");
    let [w, h] = whole.view().extent;
    for uv in [[0., 0.], [0.37, 0.61], [0.999, 0.998]] {
        let at = |axis: usize| {
            (shown[axis] as f32 + uv[axis] * extent[axis] as f32) / [w, h][axis] as f32
        };
        let at = [at(0), at(1)];
        assert_eq!(
            engine
                .pick_white_balance(patch, uv)
                .map_err(|e| e.to_string()),
            engine
                .pick_white_balance(whole, at)
                .map_err(|e| e.to_string()),
            "{label}: white balance pick at {uv:?}"
        );
        assert_eq!(
            engine
                .pick_color_range(patch, uv)
                .map_err(|e| e.to_string()),
            engine
                .pick_color_range(whole, at)
                .map_err(|e| e.to_string()),
            "{label}: Color Range pick at {uv:?}"
        );
    }
}

/// An authored rotation renders a patch of the rotated view: quarter turns,
/// and fine rotation, whose view maps each sample through the whole view's
/// affine map, with and without an authored crop.
pub(super) fn assert_patches_follow_an_authored_rotation(cases: &[(&str, u8, f64, [f64; 4])]) {
    let root = crate::test_originals();
    let engine = Engine::test_executor();
    for &(name, turns, degrees, crop) in cases {
        let source = Arc::new(Source::open(root.join(name)).unwrap());
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.detail.sharpening.camera_amount = Some(0.75);
        settings.recipe.rotation.turns = turns;
        settings.recipe.rotation.degrees = degrees;
        settings.recipe.crop.bounds = crop;
        crate::render::family_of(&source.metadata)
            .unwrap()
            .normalize(&mut settings.recipe);
        let whole = engine
            .render(&source, &settings, &mut Profile::default())
            .unwrap();
        // Quarter turns place a patch on the whole view before the authored
        // crop; fine rotation on the whole view as it is shown.
        let whole = if degrees == 0. {
            whole.without_crop()
        } else {
            whole
        };
        let (expected, expected_pitch) = shown(&engine, &whole);
        let linear = whole_linear(&engine, &source, &settings, |image| {
            if degrees == 0. {
                image.without_crop()
            } else {
                image.clone()
            }
        });
        let [w, h] = whole.view().extent;
        // Patches are placed in the rotated frame, offset by the crop's window.
        let window = if degrees == 0. {
            [0; 4]
        } else {
            settings.recipe.crop.pixels(
                settings
                    .recipe
                    .rotation
                    .extent(whole.uncropped_view().extent),
            )
        };
        let mut session = NativePhoto::new(source.clone());
        for at in [[w / 2 - 120, h / 2 - 90], [0, 0], [w - 160, h - 140]] {
            let size = [241, 183].map(|v: u32| v.min(w.min(h) / 2));
            let rect = [
                window[0] + at[0],
                window[1] + at[1],
                window[0] + (at[0] + size[0]).min(w),
                window[1] + (at[1] + size[1]).min(h),
            ];
            let label = format!("{name}, turns {turns}, degrees {degrees}, patch {rect:?}");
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
            let [pw, ph] = patch.description().extent;
            let [ww, wh] = whole.description().extent;
            assert!(
                pw * ph < ww * wh,
                "{label}: the patch rendered the whole frame"
            );
            let (actual, pitch) = shown(&engine, patch);
            for y in 0..extent[1] as usize {
                let row = &actual[y * pitch..][..extent[0] as usize * 16];
                let start = (y + at[1] as usize) * expected_pitch + at[0] as usize * 16;
                assert!(
                    row == &expected[start..start + extent[0] as usize * 16],
                    "{label}, row {y}"
                );
            }
            let shown_rect = [at[0], at[1], at[0] + extent[0], at[1] + extent[1]];
            assert_eq!(
                engine
                    .scopes(patch, None, &mut Profile::default())
                    .unwrap()
                    .counts,
                engine
                    .scopes(&whole, Some(shown_rect), &mut Profile::default())
                    .unwrap()
                    .counts,
                "{label}: scopes"
            );
            let origin = patch.view().sampling.map_or([0; 2], |s| s.origin);
            for uv in [[0., 0.], [0.37, 0.61], [0.999, 0.998]] {
                let at = |axis: usize| {
                    (shown_rect[axis] as f32 + uv[axis] * extent[axis] as f32) / [w, h][axis] as f32
                };
                let [x, y] = patch.0.pixel_at_uv(uv).unwrap();
                assert_eq!(
                    [x + origin[0], y + origin[1]],
                    whole.pixel_at_uv([at(0), at(1)]).unwrap(),
                    "{label}: pick at {uv:?}"
                );
            }
            assert_picks_match(
                &engine,
                &mut session,
                &settings,
                &linear,
                shown_rect,
                &label,
            );
        }
    }
}
