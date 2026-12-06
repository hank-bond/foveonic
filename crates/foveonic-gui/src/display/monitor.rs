//! Evaluates, in one-shot background tasks, whether the host converts the window to its monitor profile and which profile the app converts to otherwise.

use super::Profile;
use foveonic::platform::sync::mpsc;
use std::{io::Read, path::PathBuf, sync::Arc};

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
    /// The monitor's size and the window's scale, as bits. A change usually
    /// means the display configuration changed.
    pub display: [u32; 3],
}

/// Asks the host about one monitor. It runs on a task, never in frame code.
pub type Host = Arc<dyn Fn(isize) -> Option<HostAnswer> + Send + Sync>;

/// Starts an evaluation when its inputs change or an event asks for one, such
/// as the window regaining focus after the person changed display settings.
/// One task runs at a time. Between tasks nothing runs.
pub struct Evaluator {
    host: Host,
    context: eframe::egui::Context,
    /// The inputs of the last task started.
    evaluated: Option<Inputs>,
    /// An event asked for an evaluation while a task was running.
    requested: bool,
    running: Option<mpsc::Receiver<(Evaluation, Cache)>>,
    /// Held here between tasks and lent to each.
    cache: Cache,
}

impl Evaluator {
    pub fn new(host: Host, context: eframe::egui::Context) -> Self {
        Self {
            host,
            context,
            evaluated: None,
            requested: false,
            running: None,
            cache: None,
        }
    }

    /// Starts a task when needed and returns the answer of one that finished.
    pub fn refresh(
        &mut self,
        inputs: Inputs,
        requested: bool,
    ) -> std::io::Result<Option<Evaluation>> {
        self.requested |= requested;
        let finished = match &self.running {
            Some(received) => match received.try_recv() {
                Ok((evaluation, cache)) => {
                    self.cache = cache;
                    self.running = None;
                    Some(evaluation)
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.running = None;
                    None
                }
            },
            None => None,
        };
        // An answer for inputs that have since changed is stale.
        let current = self.evaluated.as_ref() == Some(&inputs);
        if self.requested || !current {
            self.start(inputs)?;
        }
        Ok(finished.filter(|_| current))
    }

    fn start(&mut self, inputs: Inputs) -> std::io::Result<()> {
        let (sender, received) = mpsc::channel();
        let (host, context) = (self.host.clone(), self.context.clone());
        let (task_inputs, mut cache) = (inputs.clone(), self.cache.take());
        foveonic::platform::thread::Builder::new()
            .name("display-profile".into())
            .spawn(move || {
                let evaluation = evaluate(&task_inputs, host(task_inputs.monitor), &mut cache);
                // The receiver is gone only when the app is closing.
                let _ = sender.send((evaluation, cache));
                context.request_repaint();
            })?;
        self.running = Some(received);
        self.evaluated = Some(inputs);
        self.requested = false;
        Ok(())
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
        Inputs {
            manual,
            monitor: 0,
            display: [0; 3],
        }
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

    /// Refreshes until the running task answers.
    fn answer_of(evaluator: &mut Evaluator, inputs: &Inputs) -> Evaluation {
        let deadline = web_time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(evaluation) = evaluator.refresh(inputs.clone(), false).unwrap() {
                return evaluation;
            }
            assert!(
                web_time::Instant::now() < deadline,
                "the evaluation never finished"
            );
            foveonic::platform::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn evaluations_run_only_for_changed_inputs_and_events() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("display.icc");
        std::fs::write(&path, super::super::profile::tests::adobe_rgb()).unwrap();
        let queries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = queries.clone();
        let host: Host = Arc::new(move |_| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            answer(false, None)
        });
        let count = || queries.load(std::sync::atomic::Ordering::SeqCst);
        let mut evaluator = Evaluator::new(host, Default::default());
        let start = inputs(None);
        assert!(answer_of(&mut evaluator, &start).convert_to.is_none());
        assert_eq!(count(), 1, "app start evaluates once");
        assert!(evaluator.refresh(start.clone(), false).unwrap().is_none());
        assert_eq!(count(), 1, "unchanged inputs start nothing");

        let chosen = inputs(Some(path));
        let first = answer_of(&mut evaluator, &chosen).convert_to.unwrap();
        assert_eq!(count(), 2, "a changed setting evaluates");
        evaluator.refresh(chosen.clone(), true).unwrap();
        let again = answer_of(&mut evaluator, &chosen).convert_to.unwrap();
        assert_eq!(count(), 3, "regaining focus evaluates");
        assert!(
            Arc::ptr_eq(&first, &again),
            "an unchanged profile keeps its LUT"
        );

        let moved = Inputs {
            monitor: 1,
            ..chosen.clone()
        };
        answer_of(&mut evaluator, &moved);
        assert_eq!(count(), 4, "another monitor evaluates");
        let reconfigured = Inputs {
            display: [1; 3],
            ..moved.clone()
        };
        answer_of(&mut evaluator, &reconfigured);
        assert_eq!(count(), 5, "a display configuration change evaluates");
    }

    #[test]
    fn an_answer_for_changed_inputs_is_dropped() {
        let (release, wait) = mpsc::channel::<()>();
        let wait = foveonic::platform::sync::Mutex::new(wait);
        // Each answer names its monitor, so a stale one is recognizable.
        let host: Host = Arc::new(move |monitor| {
            // The first task waits until the inputs have changed.
            if monitor == 0 {
                let _ = wait.lock().unwrap().recv();
            }
            Some(HostAnswer {
                system_converts: false,
                sdr_white: 1.,
                profile: Err(format!("monitor {monitor}")),
            })
        });
        let mut evaluator = Evaluator::new(host, Default::default());
        let first = inputs(None);
        assert!(evaluator.refresh(first.clone(), false).unwrap().is_none());
        let moved = Inputs {
            monitor: 1,
            ..first
        };
        release.send(()).unwrap();
        let answered = answer_of(&mut evaluator, &moved);
        assert_eq!(answered.error.as_deref(), Some("monitor 1"));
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
