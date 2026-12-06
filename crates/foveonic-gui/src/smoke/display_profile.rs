//! Applies a wide-gamut Display profile in the display check and asserts that the window's colors shift only where the host does not convert.

use eframe::egui;
use std::{path::Path, sync::Arc};

/// The display check's steps for the Display profile, after `gamut-monitor-again`.
pub(super) const STEPS: [&str; 3] = ["profile-adobe", "profile-settings", "profile-cleared"];
/// The screenshot the profile steps compare with: Monitor gamut, no profile.
pub(super) const BASELINE: &str = "gamut-monitor-again";
const PROFILE_FILE: &str = "display-profile-adobe-rgb.icc";
/// Converting to Adobe RGB lowers sRGB device saturation well past this.
const CONVERTED_CHROMA_RATIO: f64 = 0.95;
/// Unconverted screenshots of the same view match within this.
const UNCHANGED_CHROMA_RATIO: f64 = 0.01;

/// Native-only smoke support writes its own test profile.
#[allow(clippy::disallowed_methods)]
pub(super) fn apply(
    step: &str,
    directory: &Path,
    preferences: &mut crate::preferences::Preferences,
    settings_open: &mut bool,
) {
    match step {
        "profile-adobe" => {
            let path = directory.join(PROFILE_FILE);
            std::fs::create_dir_all(directory).unwrap();
            std::fs::write(&path, adobe_rgb()).unwrap();
            preferences.display_profile = Some(path);
        }
        "profile-settings" => *settings_open = true,
        "profile-cleared" => {
            *settings_open = false;
            preferences.display_profile = None;
        }
        _ => unreachable!("not a profile step"),
    }
}

fn adobe_rgb() -> Vec<u8> {
    moxcms::ColorProfile::new_adobe_rgb().encode().unwrap()
}

/// The test profile's description, read once rather than building its LUT
/// in every readiness check.
fn test_description() -> &'static str {
    static DESCRIPTION: foveonic::platform::sync::OnceLock<String> =
        foveonic::platform::sync::OnceLock::new();
    DESCRIPTION.get_or_init(|| {
        crate::display::Profile::from_icc(&adobe_rgb())
            .unwrap()
            .description
    })
}

fn applies_test_profile(status: &crate::display::Status) -> bool {
    status
        .presentation
        .convert_to
        .as_ref()
        .is_some_and(|profile| profile.description == test_description())
}

/// The watcher answers off the UI thread, so a step waits for its answer.
pub(super) fn ready(step: &str, status: &crate::display::Status) -> bool {
    status.system_converts
        || match step {
            "profile-adobe" | "profile-settings" => applies_test_profile(status),
            _ => !applies_test_profile(status),
        }
}

/// The screenshot without the setting, and whether anything converted it.
pub(super) struct Baseline {
    image: Arc<egui::ColorImage>,
    unconverted: bool,
}

impl Baseline {
    pub(super) fn new(image: Arc<egui::ColorImage>, status: &crate::display::Status) -> Self {
        Self {
            image,
            unconverted: !status.system_converts && status.presentation.convert_to.is_none(),
        }
    }
}

/// Compares mean channel spread with the baseline screenshot. The final pass
/// converts only where the host does not. A host profile already applied in
/// the baseline makes the expected shift unknown, so only the record remains.
pub(super) fn check(
    step: &str,
    status: &crate::display::Status,
    image: &egui::ColorImage,
    baseline: &Baseline,
) -> serde_json::Value {
    assert!(
        status.error.is_none(),
        "display profile: {:?}",
        status.error
    );
    let ratio = chroma(image) / chroma(&baseline.image);
    let unchanged = (ratio - 1.).abs() < UNCHANGED_CHROMA_RATIO;
    match step {
        "profile-adobe" if status.system_converts => {
            assert!(
                unchanged,
                "{step} changed saturation to {ratio} of the baseline"
            )
        }
        "profile-adobe" if baseline.unconverted => assert!(
            ratio < CONVERTED_CHROMA_RATIO,
            "the Adobe RGB profile left saturation at {ratio} of the baseline"
        ),
        "profile-cleared" => {
            assert!(
                unchanged,
                "{step} changed saturation to {ratio} of the baseline"
            )
        }
        _ => (),
    }
    serde_json::json!({"system_converts": status.system_converts,
        "profile": status.presentation.convert_to.as_ref().map(|p| &p.description),
        "surface_format": format!("{:?}", status.presentation.format),
        "color_space": format!("{:?}", status.presentation.color_space),
        "baseline_unconverted": baseline.unconverted,
        "chroma_ratio": ratio})
}

/// Mean difference between each pixel's largest and smallest channel.
fn chroma(image: &egui::ColorImage) -> f64 {
    let total: u64 = image
        .pixels
        .iter()
        .map(|pixel| {
            let [r, g, b, _] = pixel.to_array();
            u64::from(r.max(g).max(b) - r.min(g).min(b))
        })
        .sum();
    total as f64 / image.pixels.len() as f64
}
