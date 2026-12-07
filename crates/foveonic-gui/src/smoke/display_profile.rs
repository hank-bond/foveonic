//! Applies a wide-gamut profile in the display check, through the Display profile setting and then as the host's monitor profile, and asserts that the window's colors shift only where the host does not convert.

use eframe::egui;
use std::{path::Path, sync::Arc};

/// The display check's steps for the Display profile, after `gamut-monitor-again`,
/// then for the same profile assigned to the monitor through the host.
pub(super) const STEPS: [&str; 5] = [
    "profile-adobe",
    "profile-settings",
    "profile-cleared",
    "monitor-profile",
    "monitor-profile-removed",
];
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

/// The monitor profile assigned through the host, and the focus change after
/// each assignment change, which is the event a person's change in the
/// system's color settings brings.
pub(super) struct MonitorCheck {
    assignment: Option<super::monitor_profile::Assignment>,
    refocus: Refocus,
}

/// The window's reported focus leaves for one frame and returns, without
/// moving the owner's real focus, which test desktops may not hand back.
#[derive(Clone, Copy, Debug)]
enum Refocus {
    Leaving,
    Returning,
    Returned,
}

impl MonitorCheck {
    /// Assigns the test profile to the window's monitor. `None` where the
    /// host reports no monitor profile to the app.
    pub(super) fn assign(window: &eframe::Frame) -> Option<Self> {
        let assignment = super::monitor_profile::Assignment::assign(window, &adobe_rgb())?
            .unwrap_or_else(|error| panic!("assigning the monitor profile: {error}"));
        Some(Self {
            assignment: Some(assignment),
            refocus: Refocus::Leaving,
        })
    }

    pub(super) fn remove(&mut self) {
        if let Some(assignment) = self.assignment.take() {
            assignment
                .remove()
                .unwrap_or_else(|error| panic!("removing the monitor profile: {error}"));
        }
        self.refocus = Refocus::Leaving;
    }

    /// Where the focus change is, for a stalled step's report.
    pub(super) fn state(&self) -> String {
        format!("{:?}", self.refocus)
    }

    /// Reports the focus change in the frame's input, one step per frame.
    pub(super) fn prepare_input(&mut self, input: &mut egui::RawInput) {
        let focused = match self.refocus {
            Refocus::Leaving => false,
            Refocus::Returning => true,
            Refocus::Returned => return,
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .focused = Some(focused);
        self.refocus = if focused {
            Refocus::Returned
        } else {
            Refocus::Returning
        };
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

/// Evaluations answer off the UI thread, so a step waits for the answer. A
/// monitor step first waits for the focus change that starts the evaluation.
pub(super) fn ready(
    step: &str,
    status: &crate::display::Status,
    monitor: Option<&MonitorCheck>,
) -> bool {
    if matches!(step, "monitor-profile" | "monitor-profile-removed") {
        match monitor {
            None => return true,
            Some(monitor) if !matches!(monitor.refocus, Refocus::Returned) => return false,
            Some(_) => (),
        }
    }
    status.system_converts
        || match step {
            "profile-adobe" | "profile-settings" | "monitor-profile" => {
                applies_test_profile(status)
            }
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
/// Where the host reports no monitor profile, the monitor steps change nothing.
pub(super) fn check(
    step: &str,
    status: &crate::display::Status,
    image: &egui::ColorImage,
    baseline: &Baseline,
    monitor: Option<&MonitorCheck>,
) -> serde_json::Value {
    assert!(
        status.error.is_none(),
        "display profile: {:?}",
        status.error
    );
    let ratio = chroma(image) / chroma(&baseline.image);
    let unchanged = (ratio - 1.).abs() < UNCHANGED_CHROMA_RATIO;
    // Whether the step applies the test profile. The settings step's
    // screenshot shows the settings window, so it is only recorded.
    let applies = match step {
        "profile-adobe" => Some(true),
        "monitor-profile" => Some(monitor.is_some()),
        "profile-cleared" | "monitor-profile-removed" => Some(false),
        _ => None,
    };
    match applies {
        Some(applies) if status.system_converts || !applies => assert!(
            unchanged,
            "{step} changed saturation to {ratio} of the baseline"
        ),
        Some(_) if baseline.unconverted => assert!(
            ratio < CONVERTED_CHROMA_RATIO,
            "{step} left saturation at {ratio} of the baseline"
        ),
        _ => (),
    }
    serde_json::json!({"system_converts": status.system_converts,
        "profile": status.presentation.convert_to.as_ref().map(|p| &p.description),
        "surface_format": format!("{:?}", status.presentation.format),
        "color_space": format!("{:?}", status.presentation.color_space),
        "baseline_unconverted": baseline.unconverted,
        "monitor_assignment": monitor.map(|_| super::monitor_profile::METHOD),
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
