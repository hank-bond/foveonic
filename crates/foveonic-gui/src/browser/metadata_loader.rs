//! Loads browser capture metadata and folder ratings off-thread and coalesces independent rating saves.

use super::query::Entry;
use eframe::egui;
use foveonic::diagnostics as trace;
use foveonic::platform::sync::{mpsc, Condvar, Mutex};
use foveonic::{
    disk_cache::Cache,
    priority::{Demand, Gate, Priority},
    review::{self, Rating},
};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

/// One read already spreads its calibration decoding over the decode pool, so
/// a 1,000-photo folder gained nothing past four readers.
const BACKGROUND_READERS: usize = 4;

struct Request {
    generation: u64,
    path: PathBuf,
}
#[derive(Default)]
struct State {
    generation: u64,
    queue: VecDeque<PathBuf>,
    /// Background reads in progress.
    active: usize,
    /// Held while the folder pass has work, so lower tiers, such as cache writes, wait for it.
    demand: Option<Demand>,
    /// Photos the app needs now, read without yielding to rendering.
    needed: VecDeque<PathBuf>,
    saves: BTreeMap<PathBuf, Rating>,
    /// A rating write is in progress.
    saving: bool,
    stop: bool,
}
impl State {
    fn reserve(&mut self, gate: Option<&Arc<Gate>>) {
        if self.queue.is_empty() && self.active == 0 {
            self.demand = None;
        } else if self.demand.is_none() {
            self.demand = gate.map(|gate| gate.demand(Priority::Summary));
        }
    }
}
/// One listing's ratings by folder, shared by every reader so that a save
/// reaches them all.
#[derive(Default)]
struct Folders {
    generation: u64,
    ratings: HashMap<PathBuf, Result<BTreeMap<PathBuf, Rating>, String>>,
}
type Slot = (Mutex<State>, Condvar);
pub(super) enum Reply {
    Loaded {
        generation: u64,
        path: PathBuf,
        entry: Box<Entry>,
        error: Option<String>,
    },
    Saved {
        ratings: BTreeMap<PathBuf, Rating>,
        error: Option<String>,
    },
}
pub(super) struct Loader {
    state: Arc<Slot>,
    gate: Option<Arc<Gate>>,
    replies: mpsc::Receiver<Reply>,
    /// The needed lane's replies, received before the background lane's.
    needed_replies: mpsc::Receiver<Reply>,
    threads: Vec<foveonic::platform::thread::JoinHandle<()>>,
}
impl Loader {
    pub fn new(ctx: egui::Context, cache: Option<Arc<Cache>>) -> Self {
        let state = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let folders = Arc::new(Mutex::new(Folders::default()));
        let gate = cache.as_ref().map(|cache| cache.priority().clone());
        let (sender, replies) = mpsc::channel();
        let (needed_sender, needed_replies) = mpsc::channel();
        let mut threads: Vec<_> = (0..BACKGROUND_READERS)
            .map(|reader| {
                let (slot, folders, cache) = (state.clone(), folders.clone(), cache.clone());
                let (gate, sender, ctx) = (gate.clone(), sender.clone(), ctx.clone());
                foveonic::platform::thread::Builder::new()
                    .name(format!("browser-metadata-{reader}"))
                    .spawn(move || {
                        while let Some(reply) =
                            background(&slot, &folders, cache.as_deref(), gate.as_ref())
                        {
                            if sender.send(reply).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                        }
                    })
                    .expect("start browser-metadata thread")
            })
            .collect();
        // One thread writes ratings, so the later of two saves for a photo wins.
        // It takes no tier: a rating is written while rendering holds demand.
        let (slot, shared, ratings_ctx) = (state.clone(), folders.clone(), ctx.clone());
        let ratings = foveonic::platform::thread::Builder::new()
            .name("browser-ratings".into())
            .spawn(move || {
                while let Some(reply) = save_next(&slot, &shared) {
                    if sender.send(reply).is_err() {
                        break;
                    }
                    ratings_ctx.request_repaint();
                }
            });
        threads.push(ratings.expect("start browser-ratings thread"));
        let slot = state.clone();
        let builder =
            foveonic::platform::thread::Builder::new().name("browser-metadata-needed".into());
        let needed = builder.spawn(move || {
            loop {
                let request = {
                    let mut state = slot.0.lock().unwrap();
                    while state.needed.is_empty() && !state.stop {
                        state = slot.1.wait(state).unwrap();
                    }
                    if state.stop {
                        break;
                    }
                    Request {
                        generation: state.generation,
                        path: state.needed.pop_front().unwrap(),
                    }
                };
                let _context = trace::enabled().then(|| {
                    trace::enter(crate::timing::context_for(
                        0,
                        request.generation,
                        &request.path,
                        "browser_metadata_needed",
                    ))
                });
                // Planning waits for these, and selection holds viewport demand, so
                // waiting for that demand to end would never finish.
                let Some(reply) = read_entry(&request, cache.as_deref(), &folders, &slot) else {
                    continue;
                };
                if needed_sender.send(reply).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        threads.push(needed.expect("start browser-metadata-needed thread"));
        Self {
            state,
            gate,
            replies,
            needed_replies,
            threads,
        }
    }

    /// Read these photos' capture metadata next, without yielding to rendering.
    pub fn need(&self, paths: &[PathBuf]) {
        let mut state = self.state.0.lock().unwrap();
        let mut added = false;
        for path in paths {
            if !state.needed.contains(path) {
                state.queue.retain(|queued| queued != path);
                state.needed.push_back(path.clone());
                added = true;
            }
        }
        state.reserve(self.gate.as_ref());
        if added {
            self.state.1.notify_all();
        }
    }
    pub fn replace(&self, files: &[PathBuf]) -> u64 {
        let mut state = self.state.0.lock().unwrap();
        state.generation += 1;
        state.queue = files.iter().cloned().collect();
        state.needed.clear();
        state.reserve(self.gate.as_ref());
        self.state.1.notify_all();
        state.generation
    }
    pub fn visible(&self, visible: &[PathBuf]) {
        let mut state = self.state.0.lock().unwrap();
        let mut promoted = Vec::new();
        state.queue.retain(|path| {
            if visible.contains(path) {
                promoted.push(path.clone());
                false
            } else {
                true
            }
        });
        for path in promoted.into_iter().rev() {
            state.queue.push_front(path);
        }
    }
    pub fn save(&self, paths: &[PathBuf], rating: Rating) {
        let mut state = self.state.0.lock().unwrap();
        state
            .saves
            .extend(paths.iter().cloned().map(|path| (path, rating)));
        drop(state);
        self.state.1.notify_all();
    }
    pub fn receive(&self) -> impl Iterator<Item = Reply> + '_ {
        self.needed_replies
            .try_iter()
            .chain(self.replies.try_iter())
    }
}
impl Drop for Loader {
    fn drop(&mut self) {
        let mut state = self.state.0.lock().unwrap();
        state.stop = true;
        state.queue.clear();
        state.needed.clear();
        state.generation += 1;
        self.state.1.notify_all();
        drop(state);
        // Flush requested rating writes just as the editing writer flushes edits.
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Write the next folder's requested ratings. `None` when the loader stops,
/// after every requested write.
fn save_next(slot: &Slot, folders: &Mutex<Folders>) -> Option<Reply> {
    let mut state = slot.0.lock().unwrap();
    while state.saves.is_empty() && !state.stop {
        state = slot.1.wait(state).unwrap();
    }
    let (path, rating) = state.saves.pop_first()?;
    let folder = path.parent().unwrap_or(Path::new(".")).to_owned();
    let neighbors: Vec<_> = state
        .saves
        .keys()
        .filter(|path| path.parent() == Some(folder.as_path()))
        .cloned()
        .collect();
    let mut ratings = BTreeMap::from([(path, rating)]);
    for path in neighbors {
        ratings.insert(path.clone(), state.saves.remove(&path).unwrap());
    }
    state.saving = true;
    drop(state);
    let reply = save_ratings(&folder, ratings, folders);
    slot.0.lock().unwrap().saving = false;
    slot.1.notify_all();
    Some(reply)
}

/// The folder pass's next reply. `None` when the loader stops.
fn background(
    slot: &Slot,
    folders: &Mutex<Folders>,
    cache: Option<&Cache>,
    gate: Option<&Arc<Gate>>,
) -> Option<Reply> {
    loop {
        let request = {
            let mut state = slot.0.lock().unwrap();
            // A read waits for requested rating writes, so it never loads the
            // ratings they are about to replace.
            while !state.stop && (state.queue.is_empty() || !state.saves.is_empty() || state.saving)
            {
                state = slot.1.wait(state).unwrap();
            }
            if state.stop {
                return None;
            }
            let path = state.queue.pop_front().unwrap();
            state.active += 1;
            Request {
                generation: state.generation,
                path,
            }
        };
        let _context = trace::enabled().then(|| {
            trace::enter(crate::timing::context_for(
                0,
                request.generation,
                &request.path,
                "browser_metadata",
            ))
        });
        let _job = trace::scope_with(trace::Category::Cpu, "browser.metadata_job", |fields| {
            fields
                .str("source", &request.path.to_string_lossy())
                .u64("generation", request.generation);
        });
        let read = || read_entry(&request, cache, folders, slot);
        let reply = match gate {
            Some(gate) => gate.run(Priority::Summary, read),
            None => read(),
        };
        let mut state = slot.0.lock().unwrap();
        state.active -= 1;
        state.reserve(gate);
        drop(state);
        if reply.is_some() {
            return reply;
        }
    }
}

fn save_ratings(
    folder: &Path,
    ratings: BTreeMap<PathBuf, Rating>,
    folders: &Mutex<Folders>,
) -> Reply {
    let _context = trace::enabled().then(|| {
        trace::enter(trace::Context {
            task: 0,
            revision: 0,
            photo: 0,
            purpose: "browser_ratings",
            node: None,
        })
    });
    let _save = trace::scope_with(trace::Category::Io, "browser.ratings_save", |fields| {
        fields
            .str("folder", &folder.to_string_lossy())
            .u64("photos", ratings.len() as u64);
    });
    let changes = ratings
        .iter()
        .map(|(path, rating)| (PathBuf::from(path.file_name().unwrap_or_default()), *rating))
        .collect();
    let error = review::save_many(folder, &changes).err().map(|error| {
        foveonic::support::report_error(
            "ratings.save",
            error.as_ref(),
            foveonic::support::OperationContext {
                destination: Some(folder.to_string_lossy().into_owned()),
                settings: Some(serde_json::json!({"changes":changes.iter().map(|(path,rating)|serde_json::json!({"photo":crate::support::path(path),"rating":rating})).collect::<Vec<_>>()})),
                ..Default::default()
            },
        );
        error.to_string()
    });
    trace::event(trace::Category::Io, "browser.ratings_result", |fields| {
        fields.bool("success", error.is_none());
    });
    if let Some(error) = &error {
        eprintln!("Cannot save ratings for {}: {error}", folder.display());
    }
    folders.lock().unwrap().ratings.remove(folder);
    Reply::Saved { ratings, error }
}

/// Read one photo's capture metadata, file size and rating. `None` when a newer
/// folder listing superseded the request.
fn read_entry(
    request: &Request,
    cache: Option<&Cache>,
    folders: &Mutex<Folders>,
    slot: &Slot,
) -> Option<Reply> {
    if slot.0.lock().unwrap().generation != request.generation {
        trace::event(
            trace::Category::Coordinator,
            "browser.metadata_superseded",
            |_| {},
        );
        return None;
    }
    let _read = trace::scope(trace::Category::Cpu, "browser.metadata_read");
    let folder = request.path.parent().unwrap_or(Path::new(""));
    let (rating, error) = {
        let mut folders = folders.lock().unwrap();
        if folders.generation < request.generation {
            folders.generation = request.generation;
            folders.ratings.clear();
        }
        let ratings = folders.ratings.entry(folder.to_owned()).or_insert_with(|| {
            review::load(folder).map_err(|error| {
                foveonic::support::report_error(
                    "ratings.load",
                    error.as_ref(),
                    foveonic::support::OperationContext {
                        source: Some(folder.to_string_lossy().into_owned()),
                        ..Default::default()
                    },
                );
                error.to_string()
            })
        });
        let name = Path::new(request.path.file_name().unwrap_or_default());
        match ratings {
            Ok(ratings) => (ratings.get(name).copied().unwrap_or_default(), None),
            Err(error) => (Rating::default(), Some(error.clone())),
        }
    };
    // A photo whose metadata cannot be read is listed without it and renders
    // at full size.
    let summary = cache
        .map_or_else(
            || foveonic::render::read_summary(&request.path),
            |cache| cache.metadata_summary(&request.path),
        )
        .inspect_err(|error| {
            foveonic::support::report_error(
                "capture.metadata",
                error.as_ref(),
                foveonic::support::OperationContext {
                    source: Some(request.path.to_string_lossy().into_owned()),
                    ..Default::default()
                },
            );
        })
        .ok();
    // The identity the summary just checked holds the length, so it is not read again.
    let bytes = match cache.and_then(|cache| cache.source_origin(&request.path)) {
        Some(foveonic::source::SourceOrigin::File(identity)) => Some(identity.length()),
        _ => foveonic::platform::files::metadata(&request.path)
            .ok()
            .map(|metadata| metadata.length),
    };
    Some(Reply::Loaded {
        generation: request.generation,
        path: request.path.clone(),
        entry: Box::new(Entry::new(summary, bytes, rating)),
        error,
    })
}

impl super::Browser {
    pub fn metadata_ready(&self) -> bool {
        self.metadata_loaded.len() == self.files.len()
    }
    pub(super) fn receive_metadata(&mut self, ctx: &egui::Context) {
        const REPLIES_PER_FRAME: usize = 16;
        let replies: Vec<_> = self
            .metadata_loader
            .receive()
            .take(REPLIES_PER_FRAME)
            .collect();
        let received = !replies.is_empty();
        for reply in replies {
            match reply {
                Reply::Loaded {
                    generation,
                    path,
                    mut entry,
                    error,
                } if generation == self.metadata_generation
                    && self.file_order.contains_key(&path) =>
                {
                    if let Some(old) = self.records.get(&path) {
                        entry.extent = old.extent;
                    }
                    if let Some(rating) = self.rating_changes.get(&path) {
                        entry.rating = *rating;
                    }
                    if let Some(error) = error {
                        self.rating_errors.insert(path.clone(), error);
                    }
                    self.metadata_loaded.insert(path.clone());
                    self.records.insert(path, *entry);
                    self.query_dirty = true;
                }
                Reply::Saved { ratings, error } => {
                    for (path, rating) in ratings {
                        if self
                            .rating_changes
                            .get(&path)
                            .is_some_and(|current| *current != rating)
                        {
                            continue;
                        }
                        if let Some(error) = &error {
                            self.rating_errors.insert(path, error.clone());
                        } else {
                            self.rating_errors.remove(&path);
                        }
                    }
                }
                _ => (),
            }
        }
        if received {
            ctx.request_repaint();
        }
    }
    pub(super) fn apply_query(&mut self) {
        if self.query_dirty || self.sort != self.applied_sort {
            self.list_columns = None;
            self.invalidate_organizer();
            self.query_dirty = false;
            // Metadata arrivals cannot change a filename sort. Avoid reordering
            // the viewport's selection as each thumbnail acquires metadata.
            if self.sort != self.applied_sort || self.sort.field != super::query::Field::Name {
                super::query::sort(&mut self.files, &self.records, self.sort);
                self.reindex_files();
                self.invalidate_selection();
            }
            self.applied_sort = self.sort;
            self.refresh_filter();
        }
    }
    pub fn rating(&self, path: &Path) -> Rating {
        self.rating_changes
            .get(path)
            .copied()
            .or_else(|| self.records.get(path).map(|e| e.rating))
            .unwrap_or_default()
    }
    pub fn changed_rating(&self, path: &Path) -> Option<Rating> {
        self.rating_changes.get(path).copied()
    }
    pub(super) fn rate(&mut self, targets: &[PathBuf], rating: Rating) {
        for path in targets {
            self.records.entry(path.clone()).or_default().rating = rating;
            self.rating_changes.insert(path.clone(), rating);
        }
        if !self.import_mode && std::env::var_os("FOVEONIC_GUI_SMOKE_DIR").is_none() {
            self.metadata_loader.save(targets, rating);
        }
        self.query_dirty = true;
    }
}

#[cfg(test)]
#[path = "metadata_loader_test.rs"]
mod tests;
