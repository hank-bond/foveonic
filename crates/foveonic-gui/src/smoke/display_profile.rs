//! Applies a wide-gamut profile in the display check, through the Display profile setting, as the host's monitor profile and across the test monitor's Advanced Color modes, and asserts that the window's colors shift only where the host does not convert.

use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// The display check's steps for the Display profile, after `gamut-monitor-again`,
/// then for the same profile assigned to the monitor through the host, then
/// with the Display profile set while the test monitor's Advanced Color modes
/// switch, then for host changes left as a killed run leaves them.
pub(super) const STEPS: [&str; 12] = [
    "profile-adobe",
    "profile-settings",
    "profile-cleared",
    "monitor-profile",
    "monitor-profile-removed",
    "color-mode-wcg",
    "color-mode-sdr",
    "color-mode-hdr",
    "color-mode-hdr-cleared",
    "color-mode-restored",
    "host-abandoned",
    "host-recovered",
];
/// The steps after which the host changed and the window's focus leaves and
/// returns.
const HOST_STEPS: [&str; 8] = [
    "monitor-profile",
    "monitor-profile-removed",
    "color-mode-wcg",
    "color-mode-sdr",
    "color-mode-hdr",
    "color-mode-restored",
    "host-abandoned",
    "host-recovered",
];
/// The screenshot the profile steps compare with: Monitor gamut, no profile.
pub(super) const BASELINE: &str = "gamut-monitor-again";
const PROFILE_FILE: &str = "display-profile-adobe-rgb.icc";
/// Converting to Adobe RGB lowers sRGB device saturation well past this.
const CONVERTED_CHROMA_RATIO: f64 = 0.95;
/// Unconverted screenshots of the same view match within this.
const UNCHANGED_CHROMA_RATIO: f64 = 0.01;
/// Captures of what the monitor shows match within this across modes. Each
/// mode quantizes differently, but converting twice drops saturation by more
/// than a quarter.
const DESKTOP_UNCHANGED_CHROMA_RATIO: f64 = 0.03;

/// Where the check records a host change until it is put back. The record
/// lasts as long as the change, so the next run finds what a killed run left
/// although test runners give each run its own home and temporary folder: a
/// WCS association stays with the Windows user, and an X11 root property with
/// the session. macOS changes nothing on the host. Without
/// `XDG_RUNTIME_DIR` the record falls back to the run's temporary folder,
/// and a killed run's X11 change is not put back.
pub(super) fn record_file(name: &str) -> PathBuf {
    #[cfg(windows)]
    let folder = eframe::storage_dir(crate::preferences::APP_ID);
    #[cfg(not(windows))]
    let folder = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|runtime| Path::new(&runtime).join(crate::preferences::APP_ID));
    folder.unwrap_or_else(std::env::temp_dir).join(name)
}

/// Native-only smoke support writes its own files.
#[allow(clippy::disallowed_methods)]
pub(super) fn write_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, contents))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Makes the change that `step` names: to the settings, or to the host.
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
        write_file(&path, &adobe_rgb()).unwrap();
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
        "color-mode-hdr-cleared" | "color-mode-restored" => preferences.display_profile = None,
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
    /// What `host-abandoned` left, as a killed run would.
    abandoned: Option<Abandoned>,
    /// What the last recovery put back.
    recovered: Vec<&'static str>,
}

#[derive(Clone, Copy)]
struct Abandoned {
    /// A monitor profile was left assigned.
    profile: bool,
    /// The test monitor was left in HDR.
    hdr: bool,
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

const RECOVERED_PROFILE: &str = "monitor profile";
const RECOVERED_MODES: &str = "test monitor modes";

/// What a step expects of the evaluation and of the screenshots.
struct Expectation {
    /// The app converts to the test profile.
    app_converts: bool,
    /// Whether Windows converts, where the step expects it to or not.
    system_converts: Option<bool>,
    screenshot: Shift,
    /// What the test monitor shows, where there is one.
    desktop: Option<Shift>,
}

#[derive(Clone, Copy, PartialEq)]
enum Shift {
    Unchanged,
    /// Less saturated than the baseline, where nothing converted that.
    Converted,
    /// As the Display profile step's own screenshot.
    AsSetting,
    /// Only recorded: the settings window covers the view, or in HDR the
    /// screenshot holds scRGB scaled to SDR white.
    Recorded,
}

impl HostChanges {
    fn apply(&mut self, step: &str, window: &eframe::Frame) {
        match step {
            "gamut-monitor" => {
                if self.recover() {
                    self.refocus = Refocus::Leaving;
                }
                self.test_monitor = super::test_monitor::TestMonitor::find();
            }
            "monitor-profile" => self.monitor_profile = assign(window),
            "monitor-profile-removed" => {
                if let Some(assignment) = self.monitor_profile.take() {
                    assignment
                        .remove()
                        .unwrap_or_else(|error| panic!("removing the monitor profile: {error}"));
                }
            }
            // Leaves the host as a killed run would: nothing is dropped.
            "host-abandoned" => {
                let assignment = assign(window);
                let hdr = if let Some(mut monitor) = self.test_monitor.take() {
                    monitor.apply("color-mode-hdr");
                    std::mem::forget(monitor);
                    true
                } else {
                    false
                };
                self.abandoned = Some(Abandoned {
                    profile: assignment.is_some(),
                    hdr,
                });
                std::mem::forget(assignment);
            }
            // Starts again as the next run does.
            "host-recovered" => {
                self.recover();
                if self.abandoned.is_some_and(|abandoned| abandoned.hdr) {
                    self.test_monitor = super::test_monitor::TestMonitor::find();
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

    /// Puts back what an earlier run left. Whether there was anything.
    fn recover(&mut self) -> bool {
        self.recovered.clear();
        let recovered = |result: Result<bool, String>| {
            result.unwrap_or_else(|error| panic!("putting back an earlier run's change: {error}"))
        };
        if recovered(super::monitor_profile::recover()) {
            self.recovered.push(RECOVERED_PROFILE);
        }
        if recovered(super::test_monitor::recover()) {
            self.recovered.push(RECOVERED_MODES);
        }
        !self.recovered.is_empty()
    }

    /// Where the focus change is, for a stalled step's report.
    pub(super) fn state(&self) -> serde_json::Value {
        serde_json::json!({"refocus": format!("{:?}", self.refocus)})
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

    /// The test monitor's steps change nothing without one.
    fn expectation(&self, step: &str) -> Option<Expectation> {
        use Shift::*;
        let unchanged = Expectation {
            app_converts: false,
            system_converts: None,
            screenshot: Unchanged,
            desktop: None,
        };
        let converted = |app_converts| Expectation {
            app_converts,
            screenshot: if app_converts { Converted } else { Unchanged },
            ..unchanged
        };
        let switched = |system_converts: bool, screenshot: Shift, desktop| Expectation {
            app_converts: !system_converts && screenshot == AsSetting,
            system_converts: Some(system_converts),
            screenshot,
            desktop,
        };
        let monitor = self.test_monitor.is_some();
        Some(match step {
            "profile-adobe" => converted(true),
            "profile-settings" => Expectation {
                screenshot: Recorded,
                ..converted(true)
            },
            "profile-cleared" | "monitor-profile-removed" => unchanged,
            "monitor-profile" => converted(self.monitor_profile.is_some()),
            "color-mode-wcg" if monitor => switched(true, Unchanged, Some(Unchanged)),
            "color-mode-sdr" if monitor => switched(false, AsSetting, Some(Converted)),
            "color-mode-hdr" | "color-mode-hdr-cleared" if monitor => {
                switched(true, Recorded, Some(Unchanged))
            }
            "color-mode-restored" if monitor => switched(false, Unchanged, None),
            "host-abandoned" => match self.abandoned.expect("host-abandoned changed the host") {
                Abandoned { hdr: true, .. } => switched(true, Recorded, None),
                Abandoned { profile, .. } => converted(profile),
            },
            "host-recovered" if self.abandoned.expect("host-abandoned ran").hdr => {
                switched(false, Unchanged, None)
            }
            "color-mode-wcg"
            | "color-mode-sdr"
            | "color-mode-hdr"
            | "color-mode-hdr-cleared"
            | "color-mode-restored"
            | "host-recovered" => unchanged,
            _ => return None,
        })
    }
}

fn assign(window: &eframe::Frame) -> Option<super::monitor_profile::Assignment> {
    super::monitor_profile::Assignment::assign(window, &adobe_rgb()).map(|assigned| {
        assigned.unwrap_or_else(|error| panic!("assigning the monitor profile: {error}"))
    })
}

/// moxcms stamps the time of encoding into the header. Zeroed, the profile is
/// the same file from every build, so a host's test output can keep a copy
/// exported from it, as media-box's does, and see whether it is current. It
/// writes no profile ID that covers the date.
const ICC_HEADER_DATE_TIME: std::ops::Range<usize> = 24..36;

/// moxcms writes Bradford's cone matrix as the profile's chromatic adaptation,
/// so a host that undoes the adaptation, as KWin does, would read other
/// primaries. The profile carries the D65 to D50 adaptation instead.
fn adobe_rgb() -> Vec<u8> {
    let mut profile = moxcms::ColorProfile::new_adobe_rgb();
    profile.chromatic_adaptation = Some(moxcms::adaption_matrix_d(
        moxcms::WHITE_POINT_D65.to_xyz(),
        moxcms::WHITE_POINT_D50.to_xyz(),
    ));
    let mut encoded = profile.encode().unwrap();
    encoded[ICC_HEADER_DATE_TIME].fill(0);
    encoded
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

fn applies_test_profile(evaluation: &crate::display::Evaluation) -> bool {
    evaluation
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
    let Some(expected) = host.expectation(step) else {
        return true;
    };
    let Some(evaluation) = &status.evaluation else {
        return false;
    };
    let applied = applies_test_profile(evaluation) == expected.app_converts;
    match expected.system_converts {
        Some(true) => evaluation.system_converts == Some(true),
        Some(false) => evaluation.system_converts == Some(false) && applied,
        None => evaluation.system_converts == Some(true) || applied,
    }
}

/// What later steps compare with: the screenshot without the setting and
/// whether anything converted it, what the test monitor showed then, and the
/// results of steps that later ones repeat.
pub(super) struct Comparison {
    image: Arc<egui::ColorImage>,
    unconverted: bool,
    desktop: Option<f64>,
    setting_ratio: Option<f64>,
    hdr_desktop: Option<f64>,
}

impl Comparison {
    pub(super) fn new(
        image: Arc<egui::ColorImage>,
        status: &crate::display::Status,
        host: &HostChanges,
        window: &eframe::Frame,
    ) -> Self {
        Self {
            image,
            unconverted: status.converts_nothing(),
            desktop: host.test_monitor.as_ref().map(|monitor| {
                let evaluation = status
                    .evaluation
                    .as_ref()
                    .expect("the host answered before the baseline");
                chroma(&monitor.capture(window, evaluation.sdr_white))
            }),
            setting_ratio: None,
            hdr_desktop: None,
        }
    }
}

/// Compares mean channel spread with the baseline screenshot, and on a test
/// monitor what the monitor shows with what it showed then. The final pass
/// converts only where the host does not. A host profile already applied in
/// the baseline makes the expected shift unknown, so only the record remains.
pub(super) fn check(
    step: &str,
    status: &crate::display::Status,
    image: &egui::ColorImage,
    comparison: &mut Comparison,
    host: &HostChanges,
    window: &eframe::Frame,
) -> serde_json::Value {
    let evaluation = status
        .evaluation
        .as_ref()
        .expect("the host answered before the check");
    // A host that cannot say which profile the monitor has reports why.
    assert!(
        evaluation.error.is_none() || status.profile_unknown(),
        "display profile: {:?}",
        evaluation.error
    );
    // The maintained Wayland host's test output carries the test profile,
    // which KWin converts every window to. Its compositor and driver offer the
    // floating window the app describes itself.
    #[cfg(linux)]
    if !crate::display::is_x11(window).expect("the window's handle") {
        let presentation = &status.presentation;
        assert!(
            presentation.format == eframe::wgpu::TextureFormat::Rgba16Float
                && presentation.color_space == eframe::wgpu::SurfaceColorSpace::PassThrough,
            "{step}: Wayland presented {presentation:?} rather than the described floating window"
        );
        assert!(
            evaluation.system_converts == Some(true) && !status.profile_unknown(),
            "{step}: Wayland answered {:?} rather than that the compositor converts",
            evaluation.system_converts
        );
    }
    let expected = host
        .expectation(step)
        .expect("a display profile step has an expectation");
    if expected.system_converts == Some(true) {
        assert!(
            evaluation.convert_to.is_none(),
            "{step}: the app converts while Windows does"
        );
    }
    let ratio = chroma(image) / chroma(&comparison.image);
    if step == "profile-adobe" {
        comparison.setting_ratio = Some(ratio);
    }
    assert_shift(
        step,
        "screenshot",
        expected.screenshot,
        ratio,
        comparison.unconverted,
        comparison,
        UNCHANGED_CHROMA_RATIO,
    );
    let desktop_ratio = expected.desktop.map(|shift| {
        let monitor = host.test_monitor.as_ref().expect("a test monitor step");
        let shown = chroma(&monitor.capture(window, evaluation.sdr_white));
        let desktop_ratio = shown
            / comparison
                .desktop
                .expect("the baseline captured the monitor");
        // Windows presents the baseline unconverted.
        assert_shift(
            step,
            "monitor",
            shift,
            desktop_ratio,
            true,
            comparison,
            DESKTOP_UNCHANGED_CHROMA_RATIO,
        );
        match (step, comparison.hdr_desktop) {
            ("color-mode-hdr", _) => comparison.hdr_desktop = Some(shown),
            ("color-mode-hdr-cleared", Some(hdr)) => assert!(
                (shown / hdr - 1.).abs() < UNCHANGED_CHROMA_RATIO,
                "{step}: the monitor shows {shown}, with the Display profile {hdr}"
            ),
            _ => (),
        }
        desktop_ratio
    });
    if let (Some(abandoned), "host-recovered") = (host.abandoned, step) {
        let left: Vec<_> = [
            (abandoned.profile, RECOVERED_PROFILE),
            (abandoned.hdr, RECOVERED_MODES),
        ]
        .into_iter()
        .filter_map(|(left, change)| left.then_some(change))
        .collect();
        assert_eq!(host.recovered, left, "{step}: what was put back");
        // The test monitor found again keeps a record of its own.
        assert!(
            !super::monitor_profile::pending()
                && super::test_monitor::pending() == host.test_monitor.is_some(),
            "{step}: a record of an unrestored change remains"
        );
    }
    serde_json::json!({"system_converts": evaluation.system_converts,
        "profile": evaluation.convert_to.as_ref().map(|p| &p.description),
        "surface_format": format!("{:?}", status.presentation.format),
        "color_space": format!("{:?}", status.presentation.color_space),
        "baseline_unconverted": comparison.unconverted,
        "monitor_assignment": host.monitor_profile.as_ref().map(|_| super::monitor_profile::METHOD),
        "test_monitor": host.test_monitor.as_ref().map(|monitor| monitor.name()),
        "window_monitor": crate::host::monitor::current(window),
        "recovered": host.recovered,
        "sdr_white": evaluation.sdr_white,
        "chroma_ratio": ratio,
        "desktop_chroma_ratio": desktop_ratio})
}

fn assert_shift(
    step: &str,
    what: &str,
    shift: Shift,
    ratio: f64,
    baseline_unconverted: bool,
    comparison: &Comparison,
    unchanged: f64,
) {
    match shift {
        Shift::Unchanged => assert!(
            (ratio - 1.).abs() < unchanged,
            "{step}: the {what} changed saturation to {ratio} of the baseline"
        ),
        Shift::Converted if baseline_unconverted => assert!(
            ratio < CONVERTED_CHROMA_RATIO,
            "{step}: the {what} left saturation at {ratio} of the baseline"
        ),
        Shift::AsSetting => {
            let setting = comparison
                .setting_ratio
                .expect("the Display profile step ran");
            assert!(
                ratio < CONVERTED_CHROMA_RATIO && (ratio - setting).abs() < unchanged,
                "{step}: the {what} left saturation at {ratio}; the setting's step at {setting}"
            )
        }
        Shift::Converted | Shift::Recorded => (),
    }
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

#[cfg(test)]
#[path = "display_profile_test.rs"]
mod tests;
