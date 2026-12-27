//! Runs frozen processing batches, source scans and destination probes off-thread while yielding to interactive rendering; import-history matching never waits for rendering.

use eframe::egui;
use foveonic::diagnostics as trace;
use foveonic::export;
use foveonic::output::Format;
use foveonic::platform::sync::{Condvar, Mutex};
use foveonic::priority::Priority;
use foveonic::support::{self, Level, OperationContext};
use foveonic::{
    disk_cache::Cache,
    importing::{self, Disposition, History, Identity, Record},
    profile::Profile,
    render::Recipe,
    source::Result,
    source::Source,
};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use web_time::Instant;

#[derive(Clone)]
pub struct Photo {
    pub path: PathBuf,
    pub identity: Identity,
    pub recipe: Recipe,
    pub rating: foveonic::review::Rating,
}
/// Identity/history remains usable even when a photo's editing recipe is unreadable.
pub struct SourceInfo {
    pub identity: Identity,
    pub settings: std::result::Result<Recipe, String>,
    pub rating: foveonic::review::Rating,
}
pub struct Scan {
    pub defaults: foveonic::render::RecipeDefaults,
    pub generation: u64,
    pub destination: Option<PathBuf>,
    pub files: Vec<PathBuf>,
}
/// Import history for a scan, published before its settings so handled files hide at once.
pub struct Recorded {
    pub generation: u64,
    // Counted before reading history, and imports save history before counting,
    // so these completions are already in it.
    pub completed_imports: usize,
    pub dispositions: HashMap<PathBuf, Disposition>,
    pub errors: Vec<String>,
}
pub struct Scanned {
    pub generation: u64,
    pub sources: HashMap<PathBuf, SourceInfo>,
    pub errors: Vec<String>,
}
struct Lookup {
    generation: u64,
    destination: PathBuf,
    files: Vec<PathBuf>,
}
#[derive(Default)]
struct Lookups {
    next: Option<Lookup>,
    stop: bool,
}
pub struct Batch {
    pub calibration: Option<Arc<foveonic::noise_calibration::Calibration>>,
    pub destination: PathBuf,
    pub photos: Vec<Photo>,
    pub operation: Operation,
    pub output: Output,
}
pub struct Output {
    pub formats: Vec<Format>,
    pub parameters: foveonic::render::RenderParameters,
    pub options: export::OutputOptions,
}
impl Output {
    /// The file this batch writes at `path` in `format`.
    fn file(&self, path: PathBuf, format: Format) -> export::Output {
        export::Output {
            path,
            format,
            options: self.options,
        }
    }
}
pub enum Operation {
    Browse,
    Import { decisions: Vec<Decision> },
}
pub struct Decision {
    pub path: PathBuf,
    pub identity: Identity,
    pub hidden: bool,
}
#[derive(Clone, Default)]
pub struct Progress {
    pub destination: Option<PathBuf>,
    pub running: bool,
    pub total: usize,
    pub completed: usize,
    pub imported: Vec<PathBuf>,
    pub decisions_saved: bool,
    pub errors: Vec<String>,
    pub operations: Vec<String>,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Summary {
    pub running: bool,
    pub total: usize,
    pub completed: usize,
}
impl Progress {
    fn summary(&self) -> Summary {
        Summary {
            running: self.running,
            total: self.total,
            completed: self.completed,
        }
    }
}
#[derive(Default)]
struct Pending {
    scan: Option<Scan>,
    batch: Option<Batch>,
    directory: Option<PathBuf>,
    stop: bool,
}
pub struct Worker {
    pending: Arc<(Mutex<Pending>, Condvar)>,
    progress: Arc<Mutex<Progress>>,
    lookups: Arc<(Mutex<Lookups>, Condvar)>,
    recorded: Arc<Mutex<Option<Recorded>>>,
    scans: Arc<Mutex<Option<Scanned>>>,
    directory: Arc<Mutex<Option<(PathBuf, bool)>>>,
    thread: Option<foveonic::platform::thread::JoinHandle<()>>,
}
impl Worker {
    /// Exports render on the render thread through `exports`, as Export
    /// jobs beside the photo view's work.
    pub fn new(
        exports: crate::rendering::worker::Exports,
        cache: Arc<Cache>,
        context: egui::Context,
    ) -> Self {
        let pending = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let progress = Arc::new(Mutex::new(Progress::default()));
        let slot = pending.clone();
        let status = progress.clone();
        let scans = Arc::new(Mutex::new(None));
        let scanned = scans.clone();
        let lookups = Arc::new((Mutex::new(Lookups::default()), Condvar::new()));
        let recorded = Arc::new(Mutex::new(None));
        start_history_lookups(
            lookups.clone(),
            recorded.clone(),
            progress.clone(),
            context.clone(),
        );
        let directory = Arc::new(Mutex::new(None));
        let checked_directory = directory.clone();
        let builder = foveonic::platform::thread::Builder::new().name("batch".into());
        let spawned = builder.spawn(move || {
            let mut unavailable_directory = None;
            // A newer scan replaces this one; closing the app ends it, so it is
            // checked before waiting for a turn as well as after.
            let abandoned = || {
                let state = slot.0.lock().unwrap();
                state.stop || state.scan.is_some()
            };
            loop {
                let (scan, batch, directory) = {
                    let mut state = slot.0.lock().unwrap();
                    while !state.stop
                        && state.scan.is_none()
                        && state.batch.is_none()
                        && state.directory.is_none()
                    {
                        state = slot.1.wait(state).unwrap();
                    }
                    if state.stop {
                        break;
                    }
                    let batch = state.batch.take();
                    let scan = if batch.is_none() {
                        state.scan.take()
                    } else {
                        None
                    };
                    let directory = if batch.is_none() && scan.is_none() {
                        state.directory.take()
                    } else {
                        None
                    };
                    (scan, batch, directory)
                };
                if let Some(path) = directory {
                    let _context = trace::enabled().then(|| {
                        trace::enter(trace::Context {
                            task: 0,
                            revision: 0,
                            photo: 0,
                            purpose: "destination_probe",
                            node: None,
                        })
                    });
                    let _probe = trace::scope_with(
                        trace::Category::Io,
                        "batch.destination_probe",
                        |fields| {
                            fields.str("path", &path.to_string_lossy());
                        },
                    );
                    let available = match foveonic::platform::files::metadata(&path) {
                        Ok(metadata) => {
                            if metadata.is_folder {
                                unavailable_directory = None;
                                true
                            } else {
                                if unavailable_directory.as_ref() != Some(&(path.clone(), None)) {
                                    support::event(
                                        Level::Warning,
                                        "import.destination_unavailable",
                                        "Destination is not a folder",
                                        serde_json::json!({"destination":path.to_string_lossy()}),
                                    );
                                }
                                unavailable_directory = Some((path.clone(), None));
                                false
                            }
                        }
                        Err(error) => {
                            let failure = (path.clone(), Some(error.kind()));
                            if unavailable_directory.as_ref() != Some(&failure) {
                                if error.kind() == std::io::ErrorKind::NotFound {
                                    support::event(
                                        Level::Warning,
                                        "import.destination_unavailable",
                                        "Destination folder does not exist",
                                        serde_json::json!({"destination":path.to_string_lossy()}),
                                    );
                                } else {
                                    support::report_error(
                                        "import.destination_probe",
                                        &error,
                                        OperationContext {
                                            component: Some("import".into()),
                                            phase: Some("inspect-destination".into()),
                                            destination: Some(path.to_string_lossy().into_owned()),
                                            ..Default::default()
                                        },
                                    );
                                }
                            }
                            unavailable_directory = Some(failure);
                            false
                        }
                    };
                    *checked_directory.lock().unwrap() = Some((path, available));
                }
                if let Some(scan) = scan {
                    let result = cache.background(|| {
                        read_settings(&scan, &cache, || {
                            abandoned() || {
                                cache.background(|| ());
                                abandoned()
                            }
                        })
                    });
                    // A stale scan can be discarded. Batch completion never waits for UI receipt.
                    if result.is_some() {
                        *scanned.lock().unwrap() = result;
                    }
                }
                if let Some(batch) = batch {
                    let _demand = cache.priority().demand(Priority::Export);
                    cache.priority().run(Priority::Export, || {
                        run_batch(&exports, batch, &status, &context, || {
                            let (stop, scan) = {
                                let mut state = slot.0.lock().unwrap();
                                (state.stop, state.scan.take())
                            };
                            if let Some(scan) = scan {
                                let result = read_settings(&scan, &cache, || {
                                    abandoned() || {
                                        cache.priority().run(Priority::Export, || ());
                                        abandoned()
                                    }
                                });
                                if result.is_some() {
                                    *scanned.lock().unwrap() = result;
                                }
                                context.request_repaint();
                            }
                            stop
                        })
                    });
                    status.lock().unwrap().running = false;
                }
                context.request_repaint();
            }
        });
        let thread = spawned
            .inspect_err(|error| {
                support::report_error(
                    "batch.spawn",
                    error,
                    OperationContext {
                        component: Some("batch".into()),
                        phase: Some("spawn-worker".into()),
                        ..Default::default()
                    },
                );
            })
            .expect("start batch thread");
        Self {
            pending,
            progress,
            lookups,
            recorded,
            scans,
            directory,
            thread: Some(thread),
        }
    }
    pub fn scan(&self, scan: Scan) {
        if let Some(destination) = &scan.destination {
            self.lookups.0.lock().unwrap().next = Some(Lookup {
                generation: scan.generation,
                destination: destination.clone(),
                files: scan.files.clone(),
            });
            self.lookups.1.notify_one();
        }
        self.pending.0.lock().unwrap().scan = Some(scan);
        self.pending.1.notify_one();
    }
    pub fn receive_history(&self) -> Option<Recorded> {
        self.recorded.lock().unwrap().take()
    }
    pub fn receive_scan(&self) -> Option<Scanned> {
        self.scans.lock().unwrap().take()
    }
    pub fn check_directory(&self, path: PathBuf) {
        self.pending.0.lock().unwrap().directory = Some(path);
        self.pending.1.notify_one();
    }
    pub fn receive_directory(&self) -> Option<(PathBuf, bool)> {
        self.directory.lock().unwrap().take()
    }
    pub fn submit(&self, batch: Batch) -> bool {
        let mut progress = self.progress.lock().unwrap();
        if progress.running {
            return false;
        }
        *progress = Progress {
            destination: Some(batch.destination.clone()),
            running: true,
            total: batch.photos.len(),
            ..Default::default()
        };
        self.pending.0.lock().unwrap().batch = Some(batch);
        self.pending.1.notify_one();
        true
    }
    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }
    pub fn summary(&self) -> Summary {
        self.progress.lock().unwrap().summary()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        {
            let mut state = self.pending.0.lock().unwrap();
            state.stop = true;
            state.scan = None;
            state.batch = None;
            state.directory = None;
            self.pending.1.notify_one();
        }
        self.lookups.0.lock().unwrap().stop = true;
        self.lookups.1.notify_one();
        // Wait for the thread, so no export answer arrives after the app
        // has gone. A running export is cancelled.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// History matching gets its own thread so it never queues behind a settings pass
/// paused by rendering.
fn start_history_lookups(
    lookups: Arc<(Mutex<Lookups>, Condvar)>,
    recorded: Arc<Mutex<Option<Recorded>>>,
    progress: Arc<Mutex<Progress>>,
    context: egui::Context,
) {
    foveonic::platform::thread::Builder::new()
        .name("import-history".into())
        .spawn(move || loop {
            let lookup = {
                let mut state = lookups.0.lock().unwrap();
                while !state.stop && state.next.is_none() {
                    state = lookups.1.wait(state).unwrap();
                }
                if state.stop {
                    break;
                }
                state.next.take().unwrap()
            };
            let completed = progress.lock().unwrap().imported.len();
            *recorded.lock().unwrap() = Some(read_history(&lookup, completed));
            context.request_repaint();
        })
        .expect("start import history thread");
}

/// Matching uses filesystem metadata only, so it never waits for rendering.
fn read_history(lookup: &Lookup, completed_imports: usize) -> Recorded {
    let _context = trace::enabled().then(|| {
        trace::enter(trace::Context {
            task: 0,
            revision: lookup.generation,
            photo: 0,
            purpose: "import_scan",
            node: None,
        })
    });
    let _scan = trace::scope_with(trace::Category::Io, "batch.scan_history", |fields| {
        fields
            .u64("generation", lookup.generation)
            .u64("files", lookup.files.len() as u64)
            .str("destination", &lookup.destination.to_string_lossy());
    });
    let mut recorded = Recorded {
        generation: lookup.generation,
        completed_imports,
        dispositions: HashMap::new(),
        errors: Vec::new(),
    };
    let history = match History::load(&lookup.destination) {
        Ok(history) => history,
        Err(error) => {
            support::report_error(
                "import.scan_history",
                error.as_ref(),
                OperationContext {
                    component: Some("import-scan".into()),
                    phase: Some("load-history".into()),
                    destination: Some(
                        History::path(&lookup.destination)
                            .to_string_lossy()
                            .into_owned(),
                    ),
                    revision: Some(lookup.generation.to_string()),
                    ..Default::default()
                },
            );
            recorded.errors.push(error.to_string());
            return recorded;
        }
    };
    for path in &lookup.files {
        // The settings pass reports unreadable files.
        let Ok(identity) = Identity::read(path) else {
            continue;
        };
        if let Some(disposition) = history.disposition(&lookup.destination, &identity) {
            recorded
                .dispositions
                .insert(path.clone(), disposition.clone());
        }
    }
    recorded
}

/// Settings read the card and may decode, so this pass yields at each photo and
/// returns `None` once a newer scan is waiting.
fn read_settings(scan: &Scan, cache: &Cache, superseded: impl Fn() -> bool) -> Option<Scanned> {
    let _context = trace::enabled().then(|| {
        trace::enter(trace::Context {
            task: 0,
            revision: scan.generation,
            photo: 0,
            purpose: "import_scan",
            node: None,
        })
    });
    let _scan = trace::scope_with(trace::Category::Cpu, "batch.scan", |fields| {
        fields
            .u64("generation", scan.generation)
            .u64("files", scan.files.len() as u64);
    });
    let mut result = Scanned {
        generation: scan.generation,
        sources: HashMap::new(),
        errors: Vec::new(),
    };
    let mut ratings = HashMap::new();
    for path in scan.files.iter().cloned() {
        let _context = trace::enabled().then(|| {
            trace::enter(crate::timing::context_for(
                0,
                scan.generation,
                &path,
                "import_scan",
            ))
        });
        let _photo = trace::scope_with(trace::Category::Cpu, "batch.scan_photo", |fields| {
            fields.str("source", &path.to_string_lossy());
        });
        if superseded() {
            return None;
        }
        let identity = match Identity::read(&path) {
            Ok(identity) => identity,
            Err(error) => {
                scan_failure(
                    "read-source-identity",
                    &path,
                    scan.generation,
                    error.as_ref(),
                );
                result.errors.push(format!("{}: {error}", path.display()));
                continue;
            }
        };
        let settings = (|| -> Result<Recipe> {
            let saved = foveonic::sidecar::load(&path)?;
            if let foveonic::sidecar::Saved::Malformed(error) = &saved {
                scan_failure(
                    "load-editing-settings-using-defaults",
                    &path,
                    scan.generation,
                    error.as_ref(),
                );
                result.errors.push(format!("{}: {error}", path.display()));
            }
            match saved.recipe() {
                Some(settings) => Ok(settings),
                None => Ok(scan.defaults.open(None, &cache.metadata_summary(&path)?)?.0),
            }
        })()
        .map_err(|error| {
            scan_failure(
                "load-editing-settings",
                &path,
                scan.generation,
                error.as_ref(),
            );
            error.to_string()
        });
        if let Err(error) = &settings {
            result.errors.push(format!("{}: {error}", path.display()));
        }
        let folder = path.parent().unwrap_or(std::path::Path::new(""));
        let stored =
            ratings.entry(folder.to_owned()).or_insert_with(|| {
                match foveonic::review::load(folder) {
                    Ok(ratings) => ratings,
                    Err(error) => {
                        scan_failure(
                            "load-ratings-using-defaults",
                            &foveonic::review::path(folder),
                            scan.generation,
                            error.as_ref(),
                        );
                        result.errors.push(format!(
                            "{}: {error}",
                            foveonic::review::path(folder).display()
                        ));
                        Default::default()
                    }
                }
            });
        let rating = stored
            .get(std::path::Path::new(path.file_name().unwrap_or_default()))
            .copied()
            .unwrap_or_default();
        result.sources.insert(
            path,
            SourceInfo {
                identity,
                settings,
                rating,
            },
        );
    }
    Some(result)
}

fn apply_decisions(history: &mut History, destination: &std::path::Path, decisions: Vec<Decision>) {
    for decision in decisions {
        if decision.hidden {
            // Already imported photos are concealable without discarding
            // the durable link to their copied original.
            if !matches!(
                history.disposition(destination, &decision.identity),
                Some(Disposition::Imported { .. })
            ) {
                history.set(Record {
                    identity: decision.identity,
                    source: decision.path.to_string_lossy().into_owned(),
                    disposition: Disposition::Hidden,
                });
            }
        } else if matches!(
            history.disposition(destination, &decision.identity),
            Some(Disposition::Hidden)
        ) {
            history.forget(&decision.identity);
        }
    }
}

/// How many photos a batch keeps open. Each holds its decoded original until
/// its exports finish, so this bounds a batch's memory, while the next photo
/// opens as the current one renders.
const PHOTOS_OPEN: usize = 2;
/// How often a batch waiting for its exports checks whether it should stop.
const STOP_CHECK: std::time::Duration = std::time::Duration::from_millis(100);

/// Plan every photo, reserving its output names, then submit each photo's
/// exports to the render thread once its original is open and publish each
/// export as it finishes. Stopping submits nothing more and cancels the
/// exports already submitted.
fn run_batch(
    exports: &crate::rendering::worker::Exports,
    batch: Batch,
    progress: &Mutex<Progress>,
    context: &egui::Context,
    stop: impl Fn() -> bool,
) {
    let _batch = trace::scope_with(trace::Category::Cpu, "batch.run", |fields| {
        fields
            .u64("photos", batch.photos.len() as u64)
            .str("destination", &batch.destination.to_string_lossy());
    });
    let setup_context = OperationContext {
        component: Some("batch".into()),
        phase: Some("prepare-batch".into()),
        destination: Some(batch.destination.to_string_lossy().into_owned()),
        settings: Some(
            serde_json::json!({"photos":batch.photos.len(),"formats":batch.output.formats.iter().map(|f|f.extension()).collect::<Vec<_>>(),"conflict":batch.output.options.conflict}),
        ),
        ..Default::default()
    };
    let result = (|| -> Result<()> {
        foveonic::platform::files::create_dir_all(&batch.destination)?;
        let mut history = match batch.operation {
            Operation::Browse => None,
            Operation::Import { decisions } => {
                let mut history = History::load(&batch.destination)?;
                apply_decisions(&mut history, &batch.destination, decisions);
                history.save(&batch.destination)?;
                progress.lock().unwrap().decisions_saved = true;
                Some(history)
            }
        };
        let import = history.is_some();
        let mut settle = |photo: &mut PhotoExport| {
            let result = photo.finish(|original| {
                let Some(history) = &mut history else {
                    return Ok(());
                };
                // Record imports only after all requested files finish.
                let mut updated = history.clone();
                updated.set(Record {
                    identity: photo.photo.identity.clone(),
                    source: photo.photo.path.to_string_lossy().into_owned(),
                    disposition: Disposition::Imported {
                        original: original.to_owned(),
                    },
                });
                updated.save(&batch.destination)?;
                *history = updated;
                Ok(())
            });
            photo.settled(progress, result);
            context.request_repaint();
        };
        let mut reserved: importing::Reserved =
            batch.photos.iter().map(|photo| &photo.path).collect();
        let mut photos = Vec::new();
        for photo in &batch.photos {
            // Each plan reads the photo's header, which adds up on a card.
            if stop() {
                break;
            }
            let mut planned = PhotoExport::new(photo, &batch.destination, &batch.output, import);
            if planned.plan(&mut reserved) {
                photos.push(planned);
            } else {
                settle(&mut planned);
            }
        }
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (reply, answers) = foveonic::platform::sync::mpsc::channel();
        let (mut next, mut open, mut stopping) = (0, 0, false);
        loop {
            if !stopping && stop() {
                stopping = true;
                exports.cancel(&cancelled);
            }
            while !stopping && open < PHOTOS_OPEN && next < photos.len() {
                let photo = next;
                next += 1;
                let reply = reply.clone();
                let submitted = photos[photo].start(
                    exports,
                    &batch.calibration,
                    &cancelled,
                    move |export, result| drop(reply.send((photo, export, result))),
                );
                if submitted {
                    open += 1;
                } else {
                    settle(&mut photos[photo]);
                }
            }
            if open == 0 && (stopping || next == photos.len()) {
                break;
            }
            if let Ok((photo, export, encoded)) = answers.recv_timeout(STOP_CHECK) {
                if photos[photo].publish(export, encoded) {
                    open -= 1;
                    settle(&mut photos[photo]);
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        support::report_error("batch.prepare", error.as_ref(), setup_context);
        progress.lock().unwrap().errors.push(error.to_string());
    }
}

/// One photo of a batch: the exports planned for it and what is written so far.
struct PhotoExport<'a> {
    photo: &'a Photo,
    destination: &'a std::path::Path,
    output: &'a Output,
    /// Where its exports read the original: the photo itself, or its imported copy.
    original: PathBuf,
    /// Whether the photo is imported: copied with its sidecar and rating
    /// before its exports render from the copy.
    import: bool,
    exports: Vec<Arc<export::Export>>,
    unanswered: usize,
    operation_id: String,
    phase: &'static str,
    published: Vec<PathBuf>,
    /// The first failure. The photo's other files still finish.
    error: Option<Box<dyn std::error::Error + Send + Sync>>,
    /// When the photo started, while timing is recorded.
    started: Option<Instant>,
}

impl<'a> PhotoExport<'a> {
    fn new(
        photo: &'a Photo,
        destination: &'a std::path::Path,
        output: &'a Output,
        import: bool,
    ) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let kind = if import {
            "import_photo"
        } else {
            "export_photo"
        };
        Self {
            photo,
            destination,
            output,
            original: photo.path.clone(),
            import,
            exports: Vec::new(),
            unanswered: 0,
            operation_id: format!("{kind}-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            phase: "plan",
            published: Vec::new(),
            error: None,
            started: None,
        }
    }

    /// The trace context the photo's work is recorded in.
    fn trace(&self) -> Option<impl Drop> {
        trace::enabled().then(|| {
            let purpose = if self.import {
                "batch_import"
            } else {
                "batch_export"
            };
            trace::enter(crate::timing::context_for(0, 0, &self.photo.path, purpose))
        })
    }

    /// Choose and reserve every file the photo will write, and plan its
    /// exports. Returns false when planning failed.
    fn plan(&mut self, reserved: &mut importing::Reserved) -> bool {
        let result = self.plan_outputs(reserved);
        self.succeeded(result).is_some()
    }

    fn plan_outputs(&mut self, reserved: &mut importing::Reserved) -> Result<()> {
        let formats = &self.output.formats;
        let conflict = self.output.options.conflict;
        let mut outputs = Vec::new();
        if self.import {
            let originals = if formats.is_empty() {
                self.destination.to_owned()
            } else {
                self.destination.join("x3f")
            };
            let extensions: Vec<_> = formats.iter().map(|format| format.extension()).collect();
            self.phase = "choose-import-paths";
            let name = importing::available_name(
                &self.photo.path,
                &originals,
                self.destination,
                &extensions,
                conflict,
                reserved,
            )?;
            self.original = originals.join(&name);
            for &format in formats {
                let path = self
                    .destination
                    .join(&name)
                    .with_extension(format.extension());
                outputs.push((path, format));
            }
        } else {
            self.phase = "choose-output-path";
            for &format in formats {
                let path = export::output_path(
                    &self.photo.path,
                    self.destination,
                    format,
                    conflict,
                    reserved,
                )?;
                outputs.push((path, format));
            }
        }
        if !outputs.is_empty() {
            self.phase = "plan-export";
            let metadata = foveonic::render::read_metadata(&self.photo.path)?;
            // A sidecar the editor never opened exports as the editor would
            // open it, so the batch never refuses what the editor shows. The
            // photo has settings, so no defaults apply.
            let (recipe, _) = foveonic::render::RecipeDefaults::default()
                .open(Some(&self.photo.recipe), &metadata.record)?;
            for (path, format) in &outputs {
                let file = self.output.file(path.clone(), *format);
                let export = export::Export::plan(
                    &recipe,
                    &self.output.parameters,
                    &metadata,
                    &self.original,
                    &file,
                )?;
                self.exports.push(Arc::new(export));
            }
        }
        // A photo that failed planning writes nothing, so its names stay free.
        if self.import {
            reserved.insert(&self.original);
            reserved.insert(&foveonic::sidecar::path(&self.original));
        }
        for (path, _) in &outputs {
            reserved.insert(path);
        }
        Ok(())
    }

    /// Copy an import's original, sidecar and rating, open the original and
    /// submit the photo's exports, each answering through `answer` with its
    /// index. Returns whether any export was submitted.
    fn start(
        &mut self,
        exports: &crate::rendering::worker::Exports,
        calibration: &Option<Arc<foveonic::noise_calibration::Calibration>>,
        cancelled: &Arc<std::sync::atomic::AtomicBool>,
        answer: impl Fn(usize, crate::rendering::worker::ExportResult) + Clone + Send + 'static,
    ) -> bool {
        let _context = self.trace();
        self.started = crate::timing::enabled().then(Instant::now);
        support::event(
            Level::Info,
            "operation.started",
            "Photo operation started",
            serde_json::json!({"operation":self.context()}),
        );
        let result = self.copy().and_then(|()| {
            if self.exports.is_empty() {
                return Ok(None);
            }
            // Decode the completed local copy of an import rather than the card.
            self.phase = "open-source";
            let source = Arc::new(Source::open(&self.original)?);
            let copied = self.import.then_some(self.original.as_path());
            source_loaded(&self.photo.path, &source, copied);
            Ok(Some(source))
        });
        let Some(Some(source)) = self.succeeded(result) else {
            return false;
        };
        self.phase = "write-output";
        for (index, export) in self.exports.iter().enumerate() {
            let answer = answer.clone();
            exports.render(
                export.clone(),
                source.clone(),
                calibration.clone(),
                cancelled.clone(),
                move |result| answer(index, result),
            );
        }
        self.unanswered = self.exports.len();
        true
    }

    // Import copies are unavailable in the browser build.
    #[allow(clippy::disallowed_methods)]
    fn copy(&mut self) -> Result<()> {
        if !self.import {
            return Ok(());
        }
        let sidecar = foveonic::sidecar::path(&self.original);
        let (photo, original, conflict) = (
            self.photo,
            self.original.clone(),
            self.output.options.conflict,
        );
        self.phase = "create-original-directory";
        fs::create_dir_all(original.parent().ok_or("original has no parent")?)?;
        self.phase = "copy-original";
        importing::copy_original(&photo.path, &original, &photo.identity, conflict)?;
        self.published.push(original.clone());
        published_artifact(&self.operation_id, &photo.path, &original, "original");
        self.phase = "write-sidecar";
        let recipe = foveonic::sidecar::encode(&photo.recipe)?;
        fs::create_dir_all(sidecar.parent().ok_or("sidecar has no parent")?)?;
        importing::write_output(&sidecar, conflict, |temporary| {
            fs::write(temporary, &recipe)?;
            Ok(())
        })?;
        self.published.push(sidecar.clone());
        published_artifact(&self.operation_id, &photo.path, &sidecar, "sidecar");
        self.phase = "save-rating";
        foveonic::review::save(&original, photo.rating)?;
        support::event(
            Level::Info,
            "import.rating_saved",
            "Imported photo rating saved",
            serde_json::json!({"operation_id":self.operation_id,"source":photo.path.to_string_lossy(),
                "rating_file":foveonic::review::path(original.parent().unwrap_or(self.destination)).to_string_lossy(),"rating":photo.rating}),
        );
        Ok(())
    }

    /// Write one export's result. Returns whether it was the photo's last.
    fn publish(&mut self, index: usize, encoded: crate::rendering::worker::ExportResult) -> bool {
        let _context = self.trace();
        let export = &self.exports[index];
        let output = export.output();
        let result = export.publish(encoded, &mut Profile::new(crate::timing::mode()));
        if let Some(started) = self.started {
            crate::timing::emit("export", || {
                serde_json::json!({
                    "frontend":"batch","source":self.photo.path,"destination":output.path,
                    "format":output.format.extension(),"settings":self.photo.recipe,
                    "completed_ms":started.elapsed().as_secs_f64()*1000.,
                    "status":if result.is_ok(){"complete"}else{"error"},
                })
            });
        }
        let path = output.path.clone();
        if self.succeeded(result).is_some() {
            self.published.push(path);
        }
        self.unanswered -= 1;
        self.unanswered == 0
    }

    /// Keep the first failure. Returns the value on success.
    fn succeeded<T>(&mut self, result: Result<T>) -> Option<T> {
        result
            .map_err(|error| _ = self.error.get_or_insert(error))
            .ok()
    }

    /// Finish the photo once nothing more is written for it: an import's
    /// files are complete, so `commit` records it with the copy's path in
    /// the destination. Reports the photo's result.
    fn finish(&mut self, commit: impl FnOnce(&std::path::Path) -> Result<()>) -> Result<()> {
        let result = match self.error.take() {
            Some(error) => Err(error),
            None if self.import => (|| {
                let relative = self.original.strip_prefix(self.destination)?.to_owned();
                self.phase = "save-import-history";
                commit(&relative)?;
                self.published.push(History::path(self.destination));
                Ok(())
            })(),
            None => Ok(()),
        };
        match result {
            Ok(()) => {
                support::event(
                    Level::Info,
                    "operation.completed",
                    "Photo operation completed",
                    serde_json::json!({"operation":self.context()}),
                );
                Ok(())
            }
            Err(error) => Err(support::reported_error(
                "batch.photo",
                error,
                self.context(),
            )),
        }
    }

    /// Count the finished photo in the batch's progress.
    fn settled(&self, progress: &Mutex<Progress>, result: Result<()>) {
        let _context = self.trace();
        if let Some(started) = self.started {
            trace::elapsed_interval(
                trace::Category::Cpu,
                "batch.photo",
                started,
                Instant::now(),
                |fields| {
                    fields.str("source", &self.photo.path.to_string_lossy());
                },
            );
            crate::timing::emit("batch_photo", || {
                serde_json::json!({
                    "source":self.photo.path,"destination":self.destination,
                    "operation":if self.import{"import"}else{"browse"},
                    "completed_ms":started.elapsed().as_secs_f64()*1000.,
                    "status":if result.is_ok(){"complete"}else{"error"},
                    "error":result.as_ref().err().map(ToString::to_string),
                })
            });
        }
        let mut status = progress.lock().unwrap();
        status.completed += 1;
        match result {
            Ok(()) if self.import => {
                status.imported.push(self.photo.path.clone());
                status
                    .operations
                    .push(format!("Imported: {}", self.original.display()));
                for export in &self.exports {
                    let output = export.output();
                    status.operations.push(format!(
                        "Saved {}: {}",
                        output.format.label(),
                        output.path.display()
                    ));
                }
            }
            Ok(()) => {
                for export in &self.exports {
                    status
                        .operations
                        .push(format!("Saved: {}", export.output().path.display()));
                }
            }
            Err(error) => status
                .errors
                .push(format!("{}: {error}", self.photo.path.display())),
        }
    }

    fn context(&self) -> OperationContext {
        photo_context(
            &self.operation_id,
            self.photo,
            self.destination,
            self.output,
            self.phase,
            &self.published,
        )
    }
}

fn photo_context(
    id: &str,
    photo: &Photo,
    destination: &std::path::Path,
    output: &Output,
    phase: &str,
    published: &[PathBuf],
) -> OperationContext {
    OperationContext {
        operation_id: Some(id.into()),
        component: Some("batch".into()),
        phase: Some(phase.into()),
        source: Some(photo.path.to_string_lossy().into_owned()),
        destination: Some(destination.to_string_lossy().into_owned()),
        settings: Some(
            serde_json::json!({"frozen_recipe":support::settings_snapshot_from_parts(&photo.recipe, &output.parameters),"source_identity":photo.identity,"rating":photo.rating,
            "formats":output.formats.iter().map(|format|format.extension()).collect::<Vec<_>>(),
            "encoding":output.options.encoding,"conflict":output.options.conflict,"sections":output.parameters.processing_sections,"tiff_color_space":output.parameters.tiff_color_space,
            "published":published.iter().map(|path|path.to_string_lossy()).collect::<Vec<_>>(),
            "history_committed":phase=="save-import-history" && published.last().is_some_and(|p|*p==History::path(destination))}),
        ),
        ..Default::default()
    }
}

fn published_artifact(id: &str, source: &std::path::Path, path: &std::path::Path, kind: &str) {
    support::event(
        Level::Info,
        "artifact.published",
        "Import artifact saved",
        serde_json::json!({"operation_id":id,"source":source.to_string_lossy(),"destination":path.to_string_lossy(),"kind":kind}),
    );
}

fn scan_failure(
    phase: &str,
    path: &std::path::Path,
    generation: u64,
    error: &(dyn std::error::Error + 'static),
) {
    support::report_error(
        "import.scan",
        error,
        OperationContext {
            component: Some("import-scan".into()),
            phase: Some(phase.into()),
            source: Some(path.to_string_lossy().into_owned()),
            revision: Some(generation.to_string()),
            ..Default::default()
        },
    );
}

fn source_loaded(
    path: &std::path::Path,
    source: &foveonic::source::Source,
    copied: Option<&std::path::Path>,
) {
    support::event(
        Level::Info,
        "batch.source_ready",
        "Batch source opened",
        serde_json::json!({
            "source":path.to_string_lossy(),
            "camera":source.metadata.record.properties.get("CAMMODEL"),
            "input":if copied.is_some(){"copied-original"}else{"original"},
            "read_from":copied.unwrap_or(path).to_string_lossy(),
            "extent":[source.metadata.width(),source.metadata.height()],
        }),
    );
    if crate::timing::enabled() {
        crate::timing::emit("source_load", || {
            serde_json::json!({
                "frontend":"batch","source":path,"timings":source.load_timings(),
                "camera":source.metadata.record.properties.get("CAMMODEL"),
                "input":if copied.is_some(){"copied-original"}else{"original"},
                "read_from":copied.unwrap_or(path),
                "extent":[source.metadata.width(),source.metadata.height()],
            })
        });
    }
}

#[cfg(test)]
#[path = "batch_test.rs"]
mod tests;
