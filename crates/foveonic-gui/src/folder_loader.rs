//! Discovers folder snapshots away from the UI and publishes only the newest request.

use crate::preferences::FolderMode;
use eframe::egui;
use foveonic::diagnostics as trace;
use foveonic::platform::{
    sync::{Condvar, Mutex},
    thread,
};
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

pub struct Discovery {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
    pub selected: Option<PathBuf>,
    pub canonical: Option<PathBuf>,
}

pub fn discover(path: &Path) -> std::io::Result<Discovery> {
    let _scope = trace::scope_with(trace::Category::Io, "folder.discover", |fields| {
        fields.str("path", &path.to_string_lossy());
    });
    let info = foveonic::platform::files::metadata(path)?;
    let (is_folder, is_file) = (info.is_folder, info.is_file);
    let (folder, selected) = if is_folder {
        (path.to_owned(), None)
    } else if is_file {
        (
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_owned(),
            Some(path.to_owned()),
        )
    } else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a file or folder",
        ));
    };
    let files = crate::browser::folders::discover(&folder)?;
    let canonical = foveonic::platform::files::canonicalize(&folder).ok();
    Ok(Discovery {
        folder,
        files,
        selected,
        canonical,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Fixed(FolderMode),
    Explicit {
        previous_folder: Option<PathBuf>,
        previous_mode: FolderMode,
    },
}
impl Mode {
    fn resolve(&self, canonical: Option<&Path>) -> FolderMode {
        match self {
            Self::Fixed(mode) => *mode,
            Self::Explicit {
                previous_folder,
                previous_mode,
            } => {
                if canonical.is_some_and(|folder| {
                    previous_folder
                        .as_ref()
                        .is_some_and(|root| folder.starts_with(root))
                }) {
                    *previous_mode
                } else {
                    FolderMode::Browse
                }
            }
        }
    }
}
#[derive(Clone)]
struct Request {
    generation: u64,
    path: PathBuf,
    mode: Mode,
}
pub struct Ready {
    pub path: PathBuf,
    pub earlier: Vec<PathBuf>,
    pub result: std::io::Result<(Discovery, FolderMode)>,
}
#[derive(Default)]
struct State {
    current: u64,
    pending: Option<Request>,
    ready: Option<Ready>,
    stop: bool,
    loading: bool,
}
pub struct Loader {
    state: Arc<(Mutex<State>, Condvar)>,
}
impl Loader {
    pub fn new(context: egui::Context, sidecars_enabled: bool) -> Self {
        Self::with_reader(
            context,
            sidecars_enabled && crate::host::UPGRADE_SIDECARS,
            discover,
        )
    }
    fn with_reader(
        context: egui::Context,
        check_sidecars: bool,
        read: impl Fn(&Path) -> std::io::Result<Discovery> + Send + 'static,
    ) -> Self {
        let state = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker = state.clone();
        let builder = thread::Builder::new().name("folder-loader".into());
        let spawned = builder.spawn(move || loop {
            let request = {
                let mut state = worker.0.lock().unwrap();
                while !state.stop && state.pending.is_none() {
                    state = worker.1.wait(state).unwrap();
                }
                if state.stop {
                    return;
                }
                state.pending.take().unwrap()
            };
            let _context = trace::enabled().then(|| {
                trace::enter(trace::Context {
                    task: 0,
                    revision: request.generation,
                    photo: 0,
                    purpose: "folder_scan",
                    node: None,
                })
            });
            let _scan = trace::scope_with(trace::Category::Cpu, "folder.scan_job", |fields| {
                fields
                    .str("path", &request.path.to_string_lossy())
                    .u64("generation", request.generation);
            });
            let result = read(&request.path).map(|discovery| {
                let mode = request.mode.resolve(discovery.canonical.as_deref());
                (discovery, mode)
            });
            let earlier = match &result {
                Ok((discovery, FolderMode::Browse)) if check_sidecars => discovery
                    .files
                    .iter()
                    .filter(|path| foveonic::sidecar::has_earlier(path))
                    .cloned()
                    .collect(),
                _ => Vec::new(),
            };
            if let Err(error) = &result {
                foveonic::support::report_error(
                    "folder.scan",
                    error,
                    foveonic::support::OperationContext {
                        component: Some("folder loader".into()),
                        source: Some(request.path.to_string_lossy().into_owned()),
                        revision: Some(request.generation.to_string()),
                        phase: Some("discover files".into()),
                        ..Default::default()
                    },
                );
            }
            let mut state = worker.0.lock().unwrap();
            if state.stop {
                return;
            }
            trace::event(
                trace::Category::Coordinator,
                "folder.scan_result",
                |fields| {
                    fields.str(
                        "outcome",
                        if request.generation != state.current {
                            "superseded"
                        } else if result.is_ok() {
                            "ready"
                        } else {
                            "failed"
                        },
                    );
                    if let Ok((discovery, _)) = &result {
                        fields.u64("files", discovery.files.len() as u64);
                    }
                },
            );
            if request.generation == state.current {
                state.ready = Some(Ready {
                    path: request.path,
                    earlier,
                    result,
                });
                context.request_repaint();
            }
        });
        spawned.expect("start folder-loader thread");
        Self { state }
    }
    pub fn request(&self, path: PathBuf, mode: Mode) {
        let mut state = self.state.0.lock().unwrap();
        state.current = state.current.wrapping_add(1);
        state.pending = Some(Request {
            generation: state.current,
            path,
            mode,
        });
        state.ready = None;
        state.loading = true;
        trace::event(
            trace::Category::Coordinator,
            "folder.scan_requested",
            |fields| {
                fields.u64("generation", state.current).str(
                    "path",
                    &state.pending.as_ref().unwrap().path.to_string_lossy(),
                );
            },
        );
        self.state.1.notify_one();
    }
    pub fn receive(&self) -> Option<Ready> {
        let mut state = self.state.0.lock().unwrap();
        let ready = state.ready.take();
        if ready.is_some() {
            state.loading = false;
        }
        ready
    }
    pub fn loading(&self) -> bool {
        self.state.0.lock().unwrap().loading
    }
}
impl Drop for Loader {
    fn drop(&mut self) {
        let mut state = self.state.0.lock().unwrap();
        state.stop = true;
        self.state.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use foveonic::platform::sync::mpsc;
    use std::time::Duration;
    use web_time::Instant;

    fn snapshot(path: &Path) -> Discovery {
        Discovery {
            folder: path.to_owned(),
            files: vec![path.join("image.x3f")],
            selected: None,
            canonical: Some(path.to_owned()),
        }
    }
    fn receive(loader: &Loader) -> Ready {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(ready) = loader.receive() {
                return ready;
            }
            assert!(Instant::now() < deadline, "folder loader did not reply");
            thread::yield_now();
        }
    }
    // Windows opens a folder handle, and sets its time, only with backup semantics.
    #[cfg(any(macos, linux))]
    #[test]
    fn a_folder_modified_before_1970_opens() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("image.x3f"), b"").unwrap();
        let before_1970 = std::time::UNIX_EPOCH - Duration::from_secs(1);
        std::fs::File::open(folder.path())
            .unwrap()
            .set_modified(before_1970)
            .unwrap();
        let discovery = discover(folder.path()).unwrap();
        assert_eq!(discovery.files, [folder.path().join("image.x3f")]);
    }
    #[test]
    fn latest_request_replaces_pending_and_discards_running_result() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let loader = Loader::with_reader(egui::Context::default(), false, move |path| {
            if path == Path::new("old") {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
            }
            Ok(snapshot(path))
        });
        loader.request("old".into(), Mode::Fixed(FolderMode::Browse));
        started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        loader.request("middle".into(), Mode::Fixed(FolderMode::Browse));
        loader.request("new".into(), Mode::Fixed(FolderMode::Import));
        release_tx.send(()).unwrap();
        let ready = receive(&loader);
        assert_eq!(ready.path, Path::new("new"));
        let (discovery, mode) = ready.result.unwrap();
        assert_eq!(discovery.folder, Path::new("new"));
        assert_eq!(mode, FolderMode::Import);
        assert!(loader.receive().is_none());
    }
    #[test]
    fn failed_request_returns_error_without_publishing_a_snapshot() {
        let loader = Loader::with_reader(egui::Context::default(), false, |_| {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
        });
        loader.request("missing".into(), Mode::Fixed(FolderMode::Import));
        let ready = receive(&loader);
        assert_eq!(ready.path, Path::new("missing"));
        assert_eq!(
            ready.result.err().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
    }
    #[test]
    fn explicit_file_uses_containing_folder_and_inherits_saved_mode() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("card");
        std::fs::create_dir(&nested).unwrap();
        let file = nested.join("photo.x3f");
        std::fs::write(&file, []).unwrap();
        let discovery = discover(&file).unwrap();
        let mode = Mode::Explicit {
            previous_folder: Some(std::fs::canonicalize(dir.path()).unwrap()),
            previous_mode: FolderMode::Import,
        };
        assert_eq!(discovery.folder, nested);
        assert_eq!(discovery.selected.as_deref(), Some(file.as_path()));
        assert_eq!(
            mode.resolve(discovery.canonical.as_deref()),
            FolderMode::Import
        );
        assert_eq!(
            mode.resolve(Some(Path::new("/unrelated"))),
            FolderMode::Browse
        );
    }
    #[test]
    #[ignore = "originals"]
    fn folder_switch_keeps_queued_pastes_under_their_original_write_policy() {
        use FolderMode::{Browse, Import};
        for (from, to) in [
            (Import, Browse),
            (Browse, Import),
            (Import, Import),
            (Browse, Browse),
        ] {
            let old = tempfile::tempdir().unwrap();
            let next = tempfile::tempdir().unwrap();
            let photo = old.path().join("photo.x3f");
            std::fs::copy(
                foveonic::test_originals().join("blue-parking-sign.x3f"),
                &photo,
            )
            .unwrap();
            let context = egui::Context::default();
            let mut edits = crate::sidecars::Session::new(
                context.clone(),
                true,
                Arc::new(foveonic::disk_cache::Cache::new()),
            );
            edits.set_memory_only(from == Import);
            let mut editor = crate::multi_edit_runtime::TestEditor {
                photos: Default::default(),
                session: edits,
            };
            for exposure in [0.4, 1.7] {
                editor.paste_exposure(&photo, exposure);
            }
            let mut edits = editor.session;
            let loader = Loader::new(context, true);
            let target = if from == to { old.path() } else { next.path() };
            loader.request(target.to_owned(), Mode::Fixed(to));
            let deadline = Instant::now() + Duration::from_secs(10);
            // Let discovery finish before delivering the first paste reply.
            while loader.state.0.lock().unwrap().ready.is_none() {
                assert!(Instant::now() < deadline, "folder discovery timed out");
                thread::yield_now();
            }
            assert!(crate::next_folder(&loader, &mut editor.photos, &mut edits).is_none());
            let opened = loop {
                edits.receive();
                if let Some(ready) = crate::next_folder(&loader, &mut editor.photos, &mut edits) {
                    break ready;
                }
                assert!(Instant::now() < deadline, "folder stayed blocked");
                thread::yield_now();
            };
            assert_eq!(opened.path, target);
            assert_eq!(opened.result.unwrap().1, to);
            assert_eq!(
                edits.requested_settings(&photo).map(|r| r.exposure),
                (from == Browse).then_some(1.7),
                "{from:?} to {to:?}"
            );

            drop(edits);
            if from == Import {
                assert!(!foveonic::sidecar::path(&photo).exists());
            } else {
                let saved = foveonic::sidecar::load(&photo).unwrap();
                assert_eq!(saved.recipe().unwrap().exposure, 1.7);
            }
        }
    }
    #[test]
    fn applying_failed_discovery_preserves_open_browser_until_success() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old");
        let new = root.path().join("new");
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(&new).unwrap();
        let old_file = old.join("old.x3f");
        let new_file = new.join("new.x3f");
        std::fs::write(&old_file, []).unwrap();
        std::fs::write(&new_file, []).unwrap();
        let mut browser = crate::browser::Browser::new(egui::Context::default());
        browser.open(&old_file).unwrap();
        browser.import_mode = true;
        browser
            .marks
            .insert(old_file.clone(), crate::browser::Mark::Pick);
        browser.refresh_filter();
        let fail = Ready {
            earlier: Vec::new(),
            path: root.path().join("missing"),
            result: Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing")),
        };
        assert!(browser.finish_open(fail).is_err());
        assert_eq!(browser.root.as_deref(), Some(old.as_path()));
        assert_eq!(browser.files, vec![old_file.clone()]);
        assert!(browser.import_mode);
        assert_eq!(browser.mark(&old_file), crate::browser::Mark::Pick);
        assert_eq!(browser.review_counts(), (1, 0));
        let success = Ready {
            earlier: Vec::new(),
            path: new_file.clone(),
            result: Ok((discover(&new_file).unwrap(), FolderMode::Browse)),
        };
        let (selected, mode, _) = browser.finish_open(success).unwrap();
        assert_eq!(selected, Some(new_file));
        assert_eq!(mode, FolderMode::Browse);
        assert_eq!(browser.root.as_deref(), Some(new.as_path()));
        assert!(browser.marks.is_empty());
    }
}
