//! Keeps each photo's latest edits saved without making rendering wait for disk access.

use crate::multi_edit_runtime::Kept;
use eframe::egui;
use foveonic::diagnostics as trace;
use foveonic::platform::{
    sync::{mpsc, Condvar, Mutex},
    thread::JoinHandle,
};
use foveonic::{
    render::{
        controls::{self, Entries, Skipped},
        Recipe, RecipeDefaults,
    },
    sidecar,
};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(test)]
#[path = "sidecars_test.rs"]
mod tests;

/// Entries from another photo for a photo whose settings are not loaded,
/// with its current settings when the session holds them.
struct Unloaded {
    path: PathBuf,
    entries: Entries,
    current: Option<Recipe>,
    defaults: RecipeDefaults,
}

#[derive(Default)]
struct Pending {
    saves: BTreeMap<PathBuf, Recipe>,
    unloaded: VecDeque<Unloaded>,
    resolve: VecDeque<(u64, PathBuf)>,
    stop: bool,
}
enum Reply {
    Saved(PathBuf, Recipe, Result<(), String>),
    Applied(PathBuf, Recipe, Vec<Skipped>),
    Resolved(u64, PathBuf, Option<Recipe>, Option<String>),
}
/// Whether a drag may still be changing settings, so their files should
/// wait. A window that lost focus may never see the button released, so it
/// is not editing.
pub fn edit_in_progress(input: &egui::InputState) -> bool {
    input.pointer.any_down() && input.focused
}

pub struct Resolved {
    pub path: PathBuf,
    pub settings: Recipe,
}
/// What a resolution found for a photo: settings the session holds, or the
/// recipe its file holds, if any, still to be opened for the photo.
enum Found {
    Open(Recipe),
    Recipe(Option<Recipe>),
}
/// A photo's saved recipe, if it has one, with a warning when the recipe
/// could not be used. A malformed recipe opens with defaults and the next
/// edit replaces it. A recipe file that cannot be read also opens with
/// defaults, but saving will not replace it.
fn restore(path: &std::path::Path, enabled: bool) -> (Option<Recipe>, Option<String>) {
    let _restore = trace::scope_with(trace::Category::Cpu, "sidecars.restore", |fields| {
        fields
            .str("source", &path.to_string_lossy())
            .bool("sidecar_enabled", enabled);
    });
    let report = |error: &(dyn std::error::Error + 'static)| {
        foveonic::support::report_error(
            "sidecar.load",
            error,
            foveonic::support::OperationContext {
                source: Some(path.to_string_lossy().into_owned()),
                phase: Some("restore edits".into()),
                ..Default::default()
            },
        );
    };
    let (saved, warning) = if !enabled {
        (None, None)
    } else {
        match sidecar::load(path) {
            Ok(sidecar::Saved::Malformed(error)) => {
                report(error.as_ref());
                (
                    None,
                    Some(format!("Recipe malformed or from a newer version; opened with defaults, and the next edit replaces it: {error}")),
                )
            }
            Ok(saved) => (saved.recipe(), None),
            Err(error) => {
                report(error.as_ref());
                (
                    None,
                    Some(format!(
                        "Recipe unreadable; opened with defaults, and edits are not saved over it: {error}"
                    )),
                )
            }
        }
    };
    (saved, warning)
}

/// A photo's settings: its saved recipe's controls for the photo's family,
/// or its family defaults when it has none, over its camera's defaults. A
/// photo whose summary cannot be read has no family and opens with its
/// recipe as saved, or with the engine's defaults.
fn open(
    path: &std::path::Path,
    saved: Option<Recipe>,
    defaults: &RecipeDefaults,
    record: Option<&foveonic::source::MetadataSummary>,
) -> Recipe {
    match record.map(|record| defaults.open(saved.as_ref(), record)) {
        Some(Ok((settings, skipped))) => {
            log_kept(path, skipped);
            settings
        }
        _ => saved.unwrap_or_default(),
    }
}

/// Record in the support log the values a photo did not take as it opened.
/// Opening says nothing about these, so only the log does.
fn log_kept(path: &std::path::Path, skipped: Vec<Skipped>) {
    let kept: Vec<_> = skipped
        .into_iter()
        .map(|skip| (path.to_owned(), skip))
        .collect();
    if let Some(message) = crate::multi_edit_runtime::kept_message(&kept) {
        foveonic::support::event(
            foveonic::support::Level::Info,
            "recipe.kept_at_open",
            &message,
            serde_json::json!({"source": path.to_string_lossy()}),
        );
    }
}

struct Store {
    pending: Arc<(Mutex<Pending>, Condvar)>,
    replies: mpsc::Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
}
impl Store {
    fn new(ctx: egui::Context, enabled: bool, cache: Arc<foveonic::disk_cache::Cache>) -> Self {
        let pending = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let slot = pending.clone();
        let (sender, replies) = mpsc::channel();
        let builder = foveonic::platform::thread::Builder::new().name("sidecars".into());
        let thread = builder.spawn(move || loop {
            enum Job {
                // Boxed so the queue's job stays small beside resolutions.
                Save(PathBuf, Box<Recipe>),
                Apply(Box<Unloaded>),
                Resolve(u64, PathBuf),
            }
            let job = {
                let (lock, wake) = &*slot;
                let mut state = lock.lock().unwrap();
                while state.saves.is_empty()
                    && state.unloaded.is_empty()
                    && state.resolve.is_empty()
                    && !state.stop
                {
                    state = wake.wait(state).unwrap();
                }
                if let Some((path, settings)) = state.saves.pop_first() {
                    Job::Save(path, Box::new(settings))
                } else if let Some(unloaded) = state.unloaded.pop_front() {
                    Job::Apply(Box::new(unloaded))
                } else if let Some((generation, path)) = state.resolve.pop_front() {
                    Job::Resolve(generation, path)
                } else {
                    break;
                }
            };
            let reply = match job {
                Job::Apply(unloaded) => {
                    let Unloaded {
                        path,
                        entries,
                        current,
                        defaults,
                    } = *unloaded;
                    let record = cache.metadata_summary(&path).ok();
                    let current = current.unwrap_or_else(|| {
                        open(&path, restore(&path, enabled).0, &defaults, record.as_ref())
                    });
                    // A photo whose summary cannot be read has no family to
                    // take entries for, so it keeps its settings.
                    let (settings, kept) = match &record {
                        Some(record) => controls::apply(&entries, &current, record),
                        None => (current, Vec::new()),
                    };
                    Reply::Applied(path, settings, kept)
                }
                Job::Resolve(generation, path) => {
                    let _context = trace::enabled().then(|| {
                        trace::enter(crate::timing::context_for(
                            0,
                            generation,
                            &path,
                            "sidecar_resolve",
                        ))
                    });
                    let _job =
                        trace::scope_with(trace::Category::Cpu, "sidecars.resolve_job", |fields| {
                            fields
                                .u64("generation", generation)
                                .str("source", &path.to_string_lossy());
                        });
                    let (saved, warning) = restore(&path, enabled);
                    Reply::Resolved(generation, path, saved, warning)
                }
                Job::Save(path, settings) => {
                    let _context = trace::enabled().then(|| {
                        trace::enter(crate::timing::context_for(0, 0, &path, "sidecar_save"))
                    });
                    let _job =
                        trace::scope_with(trace::Category::Io, "sidecars.save_job", |fields| {
                            fields.str("source", &path.to_string_lossy());
                        });
                    let result = sidecar::save(&path, &settings).map_err(|error| {
                        foveonic::support::report_error(
                            "sidecar.save",
                            error.as_ref(),
                            foveonic::support::OperationContext {
                                source: Some(path.to_string_lossy().into_owned()),
                                phase: Some("save edits".into()),
                                settings: Some(serde_json::to_value(&settings).unwrap_or_default()),
                                ..Default::default()
                            },
                        );
                        error.to_string()
                    });
                    trace::event(trace::Category::Io, "sidecars.save_result", |fields| {
                        fields.bool("success", result.is_ok());
                    });
                    if let Err(error) = &result {
                        eprintln!("Cannot save edits for {}: {error}", path.display());
                    }
                    Reply::Saved(path, *settings, result)
                }
            };
            let _ = sender.send(reply);
            ctx.request_repaint();
        });
        let thread = thread.expect("start sidecars thread");
        Self {
            pending,
            replies,
            thread: Some(thread),
        }
    }
    fn save(&self, path: PathBuf, settings: Recipe) {
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap().saves.insert(path, settings);
        wake.notify_one();
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        let (lock, wake) = &*self.pending;
        let mut state = lock.lock().unwrap();
        state.resolve.clear();
        state.stop = true;
        wake.notify_one();
        drop(state);
        // Changing photos does not cancel unsaved edits. Finish requested writes
        // on shutdown so the latest settings are not lost when the window closes.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct Session {
    defaults: RecipeDefaults,
    store: Store,
    enabled: bool,
    unsaved: BTreeMap<PathBuf, Recipe>,
    /// Photos whose unsaved edit waits for `commit` before it is written.
    held: BTreeSet<PathBuf>,
    errors: BTreeMap<PathBuf, String>,
    memory_only: bool,
    requested: BTreeMap<PathBuf, Recipe>,
    resolve_generation: u64,
    resolved: Vec<(PathBuf, Found)>,
    /// Entries for each photo that the writer has not applied yet, the first
    /// on the writer and the rest waiting to be applied over its result. The
    /// photo's settings wait for them all.
    applying: BTreeMap<PathBuf, VecDeque<Entries>>,
    applied: BTreeSet<PathBuf>,
    /// Values kept by the edits that wait for these, reported with them.
    kept: Vec<Kept>,
}
impl Session {
    pub fn new(ctx: egui::Context, enabled: bool, cache: Arc<foveonic::disk_cache::Cache>) -> Self {
        Self {
            defaults: Default::default(),
            store: Store::new(ctx, enabled, cache),
            enabled,
            unsaved: BTreeMap::new(),
            held: BTreeSet::new(),
            errors: BTreeMap::new(),
            memory_only: false,
            requested: BTreeMap::new(),
            resolve_generation: 0,
            resolved: Vec::new(),
            applying: BTreeMap::new(),
            applied: BTreeSet::new(),
            kept: Vec::new(),
        }
    }
    pub fn defaults(&self) -> &RecipeDefaults {
        &self.defaults
    }
    pub fn set_defaults(&mut self, defaults: &RecipeDefaults) {
        self.defaults = defaults.clone();
    }

    /// Import review retains requested edits until another folder is opened.
    /// Ordinary-folder edits already recorded are still saved.
    pub fn set_memory_only(&mut self, enabled: bool) {
        self.memory_only = enabled;
        // The new folder can scan an older sidecar before a pending Browse save lands.
        // Keep that live recipe even after the save is acknowledged.
        self.requested.clone_from(&self.unsaved);
        self.resolve_settings(&[]);
    }

    /// Batch submission uses the latest controls even after an asynchronous save finishes.
    pub fn requested_settings(&self, path: &std::path::Path) -> Option<&Recipe> {
        self.requested.get(path)
    }

    /// Resolve one replaceable editing subset on the existing background recipe owner.
    pub fn resolve_settings(&mut self, paths: &[PathBuf]) {
        self.resolve_generation += 1;
        self.resolved.clear();
        let mut pending = VecDeque::new();
        for path in paths {
            if let Some(settings) = self.requested_settings(path).cloned() {
                self.resolved.push((path.clone(), Found::Open(settings)));
            } else {
                pending.push_back((self.resolve_generation, path.clone()));
            }
        }
        let (lock, wake) = &*self.store.pending;
        lock.lock().unwrap().resolve = pending;
        wake.notify_one();
    }
    /// Record entries from another photo for a photo whose settings are not
    /// loaded, once the writer applies them to the photo's current settings.
    /// Its settings wait for that.
    pub fn apply_unloaded(&mut self, path: PathBuf, entries: Entries) {
        let queued = self.applying.entry(path.clone()).or_default();
        queued.push_back(entries);
        if queued.len() == 1 {
            self.send_unloaded(path);
        }
    }
    fn send_unloaded(&mut self, path: PathBuf) {
        let entries = self.applying[&path].front().unwrap().clone();
        let unloaded = Unloaded {
            current: self.requested_settings(&path).cloned(),
            path,
            entries,
            defaults: self.defaults.clone(),
        };
        let (lock, wake) = &*self.store.pending;
        lock.lock().unwrap().unloaded.push_back(unloaded);
        wake.notify_one();
    }
    /// A recipe can be used as soon as its last queued edit has been applied,
    /// even if its sidecar has not been saved yet.
    pub fn applying_to(&self, path: &std::path::Path) -> bool {
        self.applying.contains_key(path)
    }
    /// Whether the writer is still applying entries to any photo.
    pub fn applying(&self) -> bool {
        !self.applying.is_empty()
    }
    /// Report these kept choices with the entries now queued.
    pub fn report_with_applied(&mut self, kept: Vec<Kept>) {
        self.kept.extend(kept);
    }
    /// The photos given entries since the last call, with the choices
    /// kept, once every queued set is applied so they are
    /// reported together.
    pub fn take_applied(&mut self) -> (BTreeSet<PathBuf>, Vec<Kept>) {
        if self.applying() {
            return Default::default();
        }
        (
            std::mem::take(&mut self.applied),
            std::mem::take(&mut self.kept),
        )
    }
    /// Resolved settings for the photos `ready` accepts, with any edit recorded
    /// since a read finished in place of what it read. A read recipe opens
    /// with the summary `record` gives, which the caller has already read,
    /// so the writer never reads it again. The rest wait, as do photos whose
    /// entries the writer is still applying.
    pub fn take_resolved<'a>(
        &mut self,
        ready: impl Fn(&std::path::Path) -> bool,
        record: impl Fn(&std::path::Path) -> Option<&'a foveonic::source::MetadataSummary>,
    ) -> Vec<Resolved> {
        let (taken, waiting) = std::mem::take(&mut self.resolved)
            .into_iter()
            .partition::<Vec<_>, _>(|(path, _)| !self.applying_to(path) && ready(path));
        self.resolved = waiting;
        taken
            .into_iter()
            .map(|(path, found)| {
                let settings = match (self.requested_settings(&path), found) {
                    (Some(settings), _) => settings.clone(),
                    (None, Found::Open(settings)) => settings,
                    (None, Found::Recipe(saved)) => {
                        open(&path, saved, &self.defaults, record(&path))
                    }
                };
                Resolved { path, settings }
            })
            .collect()
    }

    /// Collect finished resolutions, applied entries and saves. An older resolution is ignored.
    pub fn receive(&mut self) {
        while let Ok(reply) = self.store.replies.try_recv() {
            self.handle(reply);
        }
    }
    fn handle(&mut self, reply: Reply) {
        match reply {
            Reply::Resolved(generation, path, saved, warning)
                if generation == self.resolve_generation =>
            {
                if let Some(warning) = warning {
                    self.errors.insert(path.clone(), warning);
                } else if !self.unsaved.contains_key(&path) {
                    self.errors.remove(&path);
                }
                trace::event(
                    trace::Category::Coordinator,
                    "sidecars.resolve_received",
                    |fields| {
                        fields
                            .u64("generation", generation)
                            .str("source", &path.to_string_lossy());
                    },
                );
                self.resolved.push((path, Found::Recipe(saved)));
            }
            Reply::Applied(path, settings, kept) => {
                self.apply(path.clone(), settings);
                self.applied.insert(path.clone());
                self.kept
                    .extend(kept.into_iter().map(|skip| (path.clone(), skip)));
                let queued = self.applying.get_mut(&path).unwrap();
                queued.pop_front();
                if queued.is_empty() {
                    self.applying.remove(&path);
                } else {
                    // The next entries apply over this one's result.
                    self.send_unloaded(path);
                }
            }
            Reply::Saved(path, settings, result) if self.unsaved.get(&path) == Some(&settings) => {
                match result {
                    Ok(()) => {
                        self.unsaved.remove(&path);
                        if self.errors.remove(&path).is_some() {
                            foveonic::support::event(
                                foveonic::support::Level::Info,
                                "sidecar.recovered",
                                "Edits were saved after an earlier failure",
                                serde_json::json!({"source":crate::support::path(&path)}),
                            );
                        }
                    }
                    Err(error) => {
                        self.errors
                            .insert(path, format!("Edits are not saved: {error}"));
                    }
                }
            }
            _ => {}
        }
    }
    /// Record a photo's edited settings. `commit` saves them.
    pub fn apply(&mut self, path: PathBuf, settings: Recipe) {
        if self.requested.get(&path) == Some(&settings) {
            return;
        }
        self.requested.insert(path.clone(), settings.clone());
        if self.enabled && !self.memory_only {
            self.unsaved.insert(path.clone(), settings);
            self.held.insert(path);
        }
    }
    /// Call once a frame. Recorded edits are saved through the coalescing
    /// writer as soon as `editing` says no drag is still changing them, so a
    /// drag writes each photo's recipe once.
    pub fn commit(&mut self, editing: bool) {
        if editing {
            return;
        }
        for path in std::mem::take(&mut self.held) {
            if let Some(settings) = self.unsaved.get(&path) {
                self.store.save(path, settings.clone());
            }
        }
    }
    pub fn warning(&self) -> Option<String> {
        self.warnings().next()
    }
    pub fn warnings(&self) -> impl Iterator<Item = String> + '_ {
        self.errors
            .iter()
            .map(|(path, error)| format!("{}: {error}", path.display()))
    }
    pub fn can_retry(&self) -> bool {
        self.errors
            .keys()
            .any(|path| self.unsaved.contains_key(path))
    }
    pub fn retry(&mut self) {
        for path in self.errors.keys() {
            if let Some(settings) = self.unsaved.get(path) {
                self.store.save(path.clone(), settings.clone());
            }
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // Entries still being applied are saved like any other edit, though
        // applying them may read originals while the app closes.
        while !self.applying.is_empty() {
            let Ok(reply) = self.store.replies.recv() else {
                break;
            };
            self.handle(reply);
        }
        self.commit(false);
    }
}
