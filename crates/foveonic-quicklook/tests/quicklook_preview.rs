//! Checks Quick Look previews and thumbnails against tracked original photographs.

use foveonic::color_space::TiffColorSpace;
use foveonic::render::EncodedImage;
use std::path::PathBuf;

fn photograph(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").expect("FOVEONIC_FIXTURE_DIR"))
        .join(name)
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn merrill_high_previews_render_at_half_size() {
    // Default settings, not this machine's saved ones.
    let image = foveonic_quicklook::render_preview_with(
        &photograph("blue-parking-sign.x3f"),
        &Default::default(),
    )
    .unwrap();
    let [width, height] = image.extent;
    assert_eq!(width.max(height), 2352);
    assert_eq!(width.min(height), 1568);
    assert_eq!(
        image.samples.len(),
        width as usize * height as usize * EncodedImage::BYTES_PER_PIXEL
    );
    assert!(matches!(
        image.color_space,
        TiffColorSpace::Srgb | TiffColorSpace::AdobeRgb
    ));
    // A real photograph has both dark and bright samples, not a blank buffer.
    let red = image
        .samples
        .as_chunks::<{ EncodedImage::BYTES_PER_PIXEL }>()
        .0
        .iter()
        .map(|pixel| u16::from_le_bytes([pixel[0], pixel[1]]));
    let (low, high) = red.fold((u16::MAX, 0), |(low, high), v| (low.min(v), high.max(v)));
    assert!(high - low > u16::MAX / 4, "{low}..{high}");
}

/// How far apart the color channels are on average, as a measure of saturation.
fn channel_spread(image: &EncodedImage) -> f64 {
    let pixels = image
        .samples
        .as_chunks::<{ EncodedImage::BYTES_PER_PIXEL }>()
        .0;
    let spread = pixels.iter().map(|pixel| {
        let channel = |index: usize| u16::from_le_bytes([pixel[index * 2], pixel[index * 2 + 1]]);
        let channels = [channel(0), channel(1), channel(2)];
        f64::from(channels.iter().max().unwrap() - channels.iter().min().unwrap())
    });
    spread.sum::<f64>() / pixels.len() as f64
}

/// The packaged Finder preview check writes this file as the application's
/// settings. It must keep choosing a preset without color as the settings format changes.
#[test]
fn the_release_check_settings_choose_a_merrill_preset_without_color() {
    use foveonic::render::EditScope;
    use foveonic::shared_settings::{PreviewRecipe, SharedSettings};
    use foveonic::source::ProcessingFamily;
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/finder-preview-without-color.json");
    let shared = SharedSettings::load(&path);
    let PreviewRecipe::Preset(name) = shared.preview_choice(ProcessingFamily::Merrill) else {
        panic!("the file does not read as settings, or chooses no preset that exists");
    };
    let (_, preset) = shared
        .editor
        .choices(ProcessingFamily::Merrill, EditScope::All)
        .find(|(_, preset)| preset.name == name)
        .unwrap();
    assert_eq!(preset.settings.saturation, 0.);
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn previews_follow_the_applications_size_and_recipe_choices() {
    use foveonic::render::{camera_settings, EditScope, Settings};
    use foveonic::shared_settings::{PreviewRecipe, PreviewResolution, SharedSettings};
    use foveonic::source::{ProcessingFamily, Source};
    let path = photograph("blue-parking-sign.x3f");
    let mut shared = SharedSettings::default();
    let camera = foveonic_quicklook::render_preview_with(&path, &shared).unwrap();
    assert_eq!(
        camera.extent.iter().max(),
        Some(&2352),
        "reduced by default"
    );

    let metadata = Source::open(&path).unwrap().metadata;
    let muted = Settings {
        saturation: 0.,
        ..camera_settings(&metadata.record, None).unwrap()
    };
    shared
        .editor
        .save(ProcessingFamily::Merrill, EditScope::All, "Muted", &muted)
        .unwrap();
    shared.finder_preview.recipes.insert(
        ProcessingFamily::Merrill,
        PreviewRecipe::Preset("Muted".into()),
    );
    let preset = foveonic_quicklook::render_preview_with(&path, &shared).unwrap();
    assert_eq!(preset.extent, camera.extent);
    assert!(
        channel_spread(&preset) < channel_spread(&camera) / 4.,
        "the preset removes color: {} against {}",
        channel_spread(&preset),
        channel_spread(&camera)
    );

    // Another family's choice does not reach a Merrill photograph.
    let recipes = &mut shared.finder_preview.recipes;
    let choice = recipes.remove(&ProcessingFamily::Merrill).unwrap();
    recipes.insert(ProcessingFamily::Quattro, choice);
    let other = foveonic_quicklook::render_preview_with(&path, &shared).unwrap();
    assert!(
        other.samples == camera.samples,
        "a Quattro choice changed a Merrill preview"
    );

    shared.finder_preview.resolution = PreviewResolution::Full;
    let full = foveonic_quicklook::render_preview_with(&path, &shared).unwrap();
    assert_eq!(full.extent.iter().max(), Some(&4704));
    assert_eq!(full.extent.iter().min(), Some(&3136));
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn thumbnails_are_upright_and_fit_the_request() {
    // Stored sideways: the full-size JPEG is 4704x3136 with a 90 degree rotation.
    let merrill = photograph("blue-parking-sign.x3f");
    for side in [128, 512] {
        let image = foveonic_quicklook::render_thumbnail(&merrill, side).unwrap();
        let [width, height] = image.extent;
        assert_eq!(height, side, "{side}");
        assert!(width < height, "portrait once upright: {width}x{height}");
        assert_eq!(
            image.samples.len(),
            width as usize * height as usize * EncodedImage::BYTES_PER_PIXEL
        );
    }
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn thumbnails_never_use_a_differently_framed_camera_jpeg() {
    // DP0's full-size JPEG is cropped to 4:3. Only its small image shows the Raw's 3:2.
    let image = foveonic_quicklook::render_thumbnail(&photograph("dp0-quattro.x3f"), 1024).unwrap();
    assert_eq!(image.extent, [160, 106]);
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn a_failed_render_falls_back_to_the_upright_embedded_image() {
    let path = photograph("blue-parking-sign.x3f");
    let image = foveonic_quicklook::or_embedded(&path, || Err("render failed".into())).unwrap();
    assert_eq!(image.extent[1], 2048);
    assert!(image.extent[0] < image.extent[1]);
    let panicked = foveonic_quicklook::or_embedded(&path, || panic!("GPU validation")).unwrap();
    assert_eq!(panicked.extent, image.extent);
    let missing = photograph("missing.x3f");
    let error = foveonic_quicklook::or_embedded(&missing, || Err("render failed".into()));
    assert_eq!(error.err().unwrap().to_string(), "render failed");
}

fn capture(name: &str) -> foveonic_quicklook::FoveonicCapture {
    let path = std::ffi::CString::new(photograph(name).to_str().unwrap()).unwrap();
    let mut capture = std::mem::MaybeUninit::uninit();
    let mut error = [0; 256];
    let read = unsafe {
        foveonic_quicklook::foveonic_ql_capture(
            path.as_ptr(),
            capture.as_mut_ptr(),
            error.as_mut_ptr(),
            error.len(),
        )
    };
    assert!(read, "{name}");
    unsafe { capture.assume_init() }
}

fn text(field: &[std::ffi::c_char]) -> String {
    unsafe { std::ffi::CStr::from_ptr(field.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn spotlight_capture_details_come_from_the_shared_capture_facts() {
    let merrill = capture("blue-parking-sign.x3f");
    assert_eq!(text(&merrill.model), "SIGMA DP2 Merrill");
    assert_eq!(text(&merrill.lens), "30mm F2.8");
    assert_eq!(merrill.exposure_seconds, 0.01);
    assert_eq!(merrill.f_number, 3.2);
    assert_eq!(merrill.iso, 200);
    assert_eq!(merrill.focal_length, 30.);
    assert_eq!((merrill.exposure_program, merrill.metering), (3, 5));
    assert_eq!(text(&merrill.taken), "2026:09:30 18:11:58");
    assert_eq!([merrill.width, merrill.height], [3136, 4704], "upright");
    let quattro = capture("dp2-quattro.x3f");
    assert_eq!(text(&quattro.make), "SIGMA");
    assert!(text(&quattro.model).contains("dp2 Quattro"));
    assert_eq!(quattro.iso, 100);
    assert_eq!(quattro.f_number, 2.8);
    assert!((quattro.exposure_seconds - 1. / 60.).abs() < 1e-6);
    assert_eq!(
        text(&quattro.taken).len(),
        19,
        "dated from the camera's EXIF"
    );
}
