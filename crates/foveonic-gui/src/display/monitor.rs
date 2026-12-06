//! Re-evaluates, off the UI thread, whether the host converts the window to its monitor profile and which profile the app converts to otherwise.

use super::Profile;
use foveonic::platform::sync::{mpsc, Mutex};
use std::{io::Read, path::PathBuf, sync::Arc, time::Duration};

/// How often host color settings are read again. Windows and X11 do not
/// notify the app when the user changes them.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// What the host says about the window's monitor.
pub struct HostAnswer {
    pub system_converts: bool,
    /// The scRGB value of SDR white. It exceeds 1 only under Windows HDR.
    pub sdr_white: f32,
    /// The profile the host assigns the monitor, by source name and bytes.
    pub profile: Result<Option<(String, Vec<u8>)>, String>,
}

impl HostAnswer {
    #[cfg(any(windows, linux))]
    pub fn failed(error: &str) -> Self {
        Self {
            system_converts: false,
            sdr_white: 1.,
            profile: Err(error.into()),
        }
    }
}

/// The current answer for the window.
#[derive(Clone, Debug)]
pub struct Evaluation {
    pub system_converts: bool,
    pub sdr_white: f32,
    pub convert_to: Option<Arc<Profile>>,
    /// Why a chosen or reported profile is not applied.
    pub error: Option<String>,
}

impl Default for Evaluation {
    fn default() -> Self {
        Self {
            system_converts: false,
            sdr_white: 1.,
            convert_to: None,
            error: None,
        }
    }
}

impl PartialEq for Evaluation {
    fn eq(&self, other: &Self) -> bool {
        same_profile(&self.convert_to, &other.convert_to)
            && self.system_converts == other.system_converts
            && self.sdr_white == other.sdr_white
            && self.error == other.error
    }
}

/// Profiles are the same when they are one build, so the painter keeps its LUT.
pub fn same_profile(a: &Option<Arc<Profile>>, b: &Option<Arc<Profile>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// What the evaluation depends on that the UI thread knows first.
#[derive(Clone, PartialEq)]
pub struct Inputs {
    /// The Display profile setting.
    pub manual: Option<PathBuf>,
    /// The window's monitor, on hosts that answer per monitor.
    pub monitor: isize,
}

pub struct Watcher {
    inputs: Inputs,
    requests: mpsc::Sender<Inputs>,
    latest: Arc<Mutex<Evaluation>>,
}

impl Watcher {
    pub fn start(
        inputs: Inputs,
        context: eframe::egui::Context,
        host: impl FnMut(isize) -> Option<HostAnswer> + Send + 'static,
    ) -> std::io::Result<Self> {
        let (requests, received) = mpsc::channel();
        let latest = Arc::new(Mutex::new(Evaluation::default()));
        let shared = latest.clone();
        let first = inputs.clone();
        foveonic::platform::thread::Builder::new()
            .name("display-profile".into())
            .spawn(move || watch(first, &received, &shared, &context, host))?;
        Ok(Self {
            inputs,
            requests,
            latest,
        })
    }

    /// Passes changed inputs to the watcher and returns its latest answer.
    pub fn refresh(&mut self, inputs: Inputs) -> Evaluation {
        if inputs != self.inputs {
            // The watcher lives as long as the sender, so this cannot fail.
            let _ = self.requests.send(inputs.clone());
            self.inputs = inputs;
        }
        self.latest.lock().unwrap().clone()
    }
}

fn watch(
    mut inputs: Inputs,
    received: &mpsc::Receiver<Inputs>,
    latest: &Mutex<Evaluation>,
    context: &eframe::egui::Context,
    mut host: impl FnMut(isize) -> Option<HostAnswer>,
) {
    let mut cache = None;
    loop {
        let evaluation = evaluate(&inputs, host(inputs.monitor), &mut cache);
        let mut current = latest.lock().unwrap();
        if *current != evaluation {
            *current = evaluation;
            drop(current);
            context.request_repaint();
        }
        match received.recv_timeout(POLL_INTERVAL) {
            Ok(changed) => inputs = changed,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The last profile built and the bytes it was built from, so an unchanged
/// file keeps its profile and the painter keeps its LUT.
type Cache = Option<(Vec<u8>, Arc<Profile>)>;

/// The Display profile setting applies only when the host does not convert,
/// and then takes precedence over the host's profile.
fn evaluate(inputs: &Inputs, host: Option<HostAnswer>, cache: &mut Cache) -> Evaluation {
    let host = host.unwrap_or(HostAnswer {
        system_converts: false,
        sdr_white: 1.,
        profile: Ok(None),
    });
    if host.system_converts {
        return Evaluation {
            system_converts: true,
            sdr_white: host.sdr_white,
            ..Default::default()
        };
    }
    let source = match &inputs.manual {
        Some(path) => read(path).map(|bytes| Some((path.display().to_string(), bytes))),
        None => host.profile,
    };
    let built = source.and_then(|source| {
        source
            .map(|(name, bytes)| match cache {
                Some((cached, profile)) if *cached == bytes => Ok(profile.clone()),
                _ => {
                    let profile = Arc::new(
                        Profile::from_icc(&bytes).map_err(|error| format!("{name}: {error}"))?,
                    );
                    *cache = Some((bytes, profile.clone()));
                    Ok(profile)
                }
            })
            .transpose()
    });
    match built {
        Ok(convert_to) => Evaluation {
            convert_to,
            ..Default::default()
        },
        Err(error) => Evaluation {
            error: Some(error),
            ..Default::default()
        },
    }
}

pub(super) fn read(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    foveonic::platform::files::open(path)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map(|_| bytes)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(system_converts: bool, profile: Option<Vec<u8>>) -> Option<HostAnswer> {
        Some(HostAnswer {
            system_converts,
            sdr_white: 1.,
            profile: Ok(profile.map(|bytes| ("host".into(), bytes))),
        })
    }

    fn inputs(manual: Option<PathBuf>) -> Inputs {
        Inputs { manual, monitor: 0 }
    }

    #[test]
    fn the_setting_applies_only_while_the_host_does_not_convert() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("display.icc");
        std::fs::write(&path, super::super::profile::tests::adobe_rgb()).unwrap();
        let mut cache = None;
        let manual = inputs(Some(path));
        let converted = evaluate(&manual, answer(true, None), &mut cache);
        assert!(converted.system_converts && converted.convert_to.is_none());
        let applied = evaluate(&manual, answer(false, None), &mut cache);
        assert!(!applied.system_converts && applied.convert_to.is_some());
    }

    #[test]
    fn the_setting_takes_precedence_and_an_unchanged_profile_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("display.icc");
        let adobe = super::super::profile::tests::adobe_rgb();
        std::fs::write(&path, &adobe).unwrap();
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        let mut cache = None;
        let first = evaluate(
            &inputs(Some(path.clone())),
            answer(false, Some(srgb.clone())),
            &mut cache,
        );
        let again = evaluate(
            &inputs(Some(path)),
            answer(false, Some(srgb.clone())),
            &mut cache,
        );
        assert_eq!(first, again, "an unchanged file keeps its profile");
        assert!(first.convert_to.unwrap().description.contains("Adobe"));
        let host = evaluate(&inputs(None), answer(false, Some(srgb)), &mut cache);
        assert!(!host.convert_to.unwrap().description.contains("Adobe"));
    }

    #[test]
    fn the_watcher_follows_a_changed_setting_off_the_calling_thread() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("display.icc");
        std::fs::write(&path, super::super::profile::tests::adobe_rgb()).unwrap();
        let mut watcher =
            Watcher::start(inputs(None), Default::default(), |_| answer(false, None)).unwrap();
        let deadline = web_time::Instant::now() + Duration::from_secs(10);
        let changed = inputs(Some(path));
        loop {
            let evaluation = watcher.refresh(changed.clone());
            if evaluation.convert_to.is_some() {
                break;
            }
            assert!(
                web_time::Instant::now() < deadline,
                "the watcher never applied the setting"
            );
            foveonic::platform::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn an_unusable_profile_is_reported_and_not_applied() {
        let mut cache = None;
        let missing = evaluate(
            &inputs(Some("/nonexistent/display.icc".into())),
            None,
            &mut cache,
        );
        assert!(missing.convert_to.is_none() && missing.error.is_some());
        let broken = evaluate(
            &inputs(None),
            answer(false, Some(b"broken".to_vec())),
            &mut cache,
        );
        assert!(broken.convert_to.is_none() && broken.error.is_some());
    }
}
