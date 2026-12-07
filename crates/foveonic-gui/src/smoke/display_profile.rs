//! Applies a wide-gamut profile in the display check, through the Display profile setting, as the host's monitor profile and across the test monitor's Advanced Color modes, and asserts that the window's colors shift only where the host does not convert.

use eframe::egui;
use std::{path::Path, sync::Arc};

/// The display check's steps for the Display profile, after `gamut-monitor-again`,
/// then for the same profile assigned to the monitor through the host, then
/// with the Display profile set while the test monitor's Advanced Color modes
/// switch.
pub(super) const STEPS: [&str; 9] = [
    "profile-adobe",
    "profile-settings",
    "profile-cleared",
    "monitor-profile",
    "monitor-profile-removed",
    "color-mode-wcg",
    "color-mode-sdr",
    "color-mode-hdr",
    "color-mode-restored",
];
/// The steps after which the host changed and the window's focus leaves and
/// returns.
const HOST_STEPS: [&str; 6] = [
    "monitor-profile",
    "monitor-profile-removed",
    "color-mode-wcg",
    "color-mode-sdr",
    "color-mode-hdr",
    "color-mode-restored",
];
/// The screenshot the profile steps compare with: Monitor gamut, no profile.
pub(super) const BASELINE: &str = "gamut-monitor-again";
const PROFILE_FILE: &str = "display-profile-adobe-rgb.icc";
/// Converting to Adobe RGB lowers sRGB device saturation well past this.
const CONVERTED_CHROMA_RATIO: f64 = 0.95;
/// Unconverted screenshots of the same view match within this.
const UNCHANGED_CHROMA_RATIO: f64 = 0.01;

/// Makes the change that `step` names: to the settings, or to the host.
/// Native-only smoke support writes its own test profile.
#[allow(clippy::disallowed_methods)]
pub(super) fn apply(
    step: &str,
    window: &eframe::Frame,
    directory: &Path,
    preferences: &mut crate::preferences::Preferences,
    settings_open: &mut bool,
    host: &mut HostChanges,
) {
    host.apply(step, window);
    let test_profile = || {
        let path = directory.join(PROFILE_FILE);
        std::fs::create_dir_all(directory).unwrap();
        std::fs::write(&path, adobe_rgb()).unwrap();
        Some(path)
    };
    match step {
        "profile-adobe" => preferences.display_profile = test_profile(),
        "profile-settings" => *settings_open = true,
        "profile-cleared" => {
            *settings_open = false;
            preferences.display_profile = None;
        }
        // The Display profile stays set while the test monitor's modes switch.
        "color-mode-wcg" if host.test_monitor.is_some() => {
            preferences.display_profile = test_profile()
        }
        "color-mode-restored" => preferences.display_profile = None,
        _ => (),
    }
}

/// What the display check changed on the host, and the focus change after
/// each change, which is the event a person's change in the system's color
/// settings brings.
#[derive(Default)]
pub(super) struct HostChanges {
    monitor_profile: Option<super::monitor_profile::Assignment>,
    test_monitor: Option<super::test_monitor::TestMonitor>,
    refocus: Refocus,
}

/// The window's reported focus leaves for one frame and returns, without
/// moving the owner's real focus, which test desktops may not hand back.
#[derive(Clone, Copy, Debug, Default)]
enum Refocus {
    Leaving,
    Returning,
    #[default]
    Returned,
}

impl HostChanges {
    fn apply(&mut self, step: &str, window: &eframe::Frame) {
        match step {
            "gamut-monitor" => self.test_monitor = super::test_monitor::TestMonitor::place(window),
            "monitor-profile" => {
                self.monitor_profile = super::monitor_profile::Assignment::assign(
                    window,
                    &adobe_rgb(),
                )
                .map(|assigned| {
                    assigned
                        .unwrap_or_else(|error| panic!("assigning the monitor profile: {error}"))
                });
            }
            "monitor-profile-removed" => {
                if let Some(assignment) = self.monitor_profile.take() {
                    assignment
                        .remove()
                        .unwrap_or_else(|error| panic!("removing the monitor profile: {error}"));
                }
            }
            _ => {
                if let Some(monitor) = &mut self.test_monitor {
                    monitor.apply(step);
                }
            }
        }
        if HOST_STEPS.contains(&step) {
            self.refocus = Refocus::Leaving;
        }
    }

    /// Each display step waits until the window is on the test monitor.
    pub(super) fn placed(&self, window: &eframe::Frame) -> bool {
        self.test_monitor
            .as_ref()
            .is_none_or(|monitor| monitor.holds(window))
    }

    /// Where the focus change is and whether the window is placed, for a
    /// stalled step's report.
    pub(super) fn state(&self, window: &eframe::Frame) -> serde_json::Value {
        serde_json::json!({"refocus": format!("{:?}", self.refocus),
            "placed": self.placed(window)})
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

    /// Whether the step's profile reaches the screen: the app's or the
    /// host's, where the host converts. `None` for a step that is only
    /// recorded.
    fn applies(&self, step: &str) -> Option<bool> {
        match step {
            "profile-adobe" => Some(true),
            "monitor-profile" => Some(self.monitor_profile.is_some()),
            "profile-cleared" | "monitor-profile-removed" | "color-mode-restored" => Some(false),
            "color-mode-wcg" | "color-mode-sdr" | "color-mode-hdr" => {
                Some(self.test_monitor.is_some())
            }
            _ => None,
        }
    }

    /// Whether Windows converts in the step's Advanced Color mode.
    fn system_converts(&self, step: &str) -> Option<bool> {
        self.test_monitor.as_ref()?;
        match step {
            "color-mode-wcg" | "color-mode-hdr" => Some(true),
            "color-mode-sdr" | "color-mode-restored" => Some(false),
            _ => None,
        }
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
/// step that changed the host first waits for the focus change that starts
/// the evaluation. Each mode step changes whether Windows converts, so its
/// answer is told apart from the previous step's.
pub(super) fn ready(step: &str, status: &crate::display::Status, host: &HostChanges) -> bool {
    if !matches!(host.refocus, Refocus::Returned) {
        return false;
    }
    match host.system_converts(step) {
        Some(true) => status.system_converts,
        Some(false) => {
            !status.system_converts && Some(applies_test_profile(status)) == host.applies(step)
        }
        None => {
            status.system_converts
                || applies_test_profile(status)
                    == (step == "profile-settings" || host.applies(step) == Some(true))
        }
    }
}

/// The screenshot without the setting, whether anything converted it, and
/// the setting's own saturation ratio, for the later steps that set it again.
pub(super) struct Baseline {
    image: Arc<egui::ColorImage>,
    unconverted: bool,
    setting_ratio: Option<f64>,
}

impl Baseline {
    pub(super) fn new(image: Arc<egui::ColorImage>, status: &crate::display::Status) -> Self {
        Self {
            image,
            unconverted: !status.system_converts && status.presentation.convert_to.is_none(),
            setting_ratio: None,
        }
    }
}

/// Compares mean channel spread with the baseline screenshot. The final pass
/// converts only where the host does not. A host profile already applied in
/// the baseline makes the expected shift unknown, so only the record remains.
/// Where the host reports no monitor profile, the monitor steps change nothing.
/// The SDR mode step matches the setting's own step, whatever the baseline.
pub(super) fn check(
    step: &str,
    status: &crate::display::Status,
    image: &egui::ColorImage,
    baseline: &mut Baseline,
    host: &HostChanges,
) -> serde_json::Value {
    assert!(
        status.error.is_none(),
        "display profile: {:?}",
        status.error
    );
    let ratio = chroma(image) / chroma(&baseline.image);
    let unchanged = (ratio - 1.).abs() < UNCHANGED_CHROMA_RATIO;
    // The settings step's screenshot shows the settings window, so it is only
    // recorded. In HDR the screenshot holds the app's scRGB, scaled to the
    // user's SDR white, so only the absence of the app's own conversion is
    // asserted there.
    if host.system_converts(step) == Some(true) {
        assert!(
            status.presentation.convert_to.is_none(),
            "{step}: the app converts while Windows does"
        );
    }
    if step == "profile-adobe" {
        baseline.setting_ratio = Some(ratio);
    }
    match host.applies(step) {
        Some(_) if step == "color-mode-hdr" && status.system_converts => (),
        // The test monitor carries the system's default sRGB profile, which
        // the baseline converts to, so saturation drops as on a monitor
        // without one, and as in the setting's own step.
        Some(true) if step == "color-mode-sdr" => {
            let setting = baseline
                .setting_ratio
                .expect("the Display profile step ran");
            assert!(
                ratio < CONVERTED_CHROMA_RATIO && (ratio - setting).abs() < UNCHANGED_CHROMA_RATIO,
                "{step} left saturation at {ratio} of the baseline; the setting's step at {setting}"
            )
        }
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
        "monitor_assignment": host.monitor_profile.as_ref().map(|_| super::monitor_profile::METHOD),
        "test_monitor": host.test_monitor.as_ref().map(|monitor| monitor.name()),
        "sdr_white": status.presentation.sdr_white,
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
