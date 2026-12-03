//! Keeps selection metadata and display previews in a bounded temporary disk LRU.

use crate::priority::{Gate, Priority};
mod lru;
mod window;
use lru::prune;
mod previews;
mod selection;
pub use selection::Selection;
mod worker;
use crate::source::{FileIdentity as Identity, LoadStage, ProcessingFamily, Result, Source};
pub use previews::MAX_SIDE as PREVIEW_MAX_SIDE;
use serde::{Deserialize, Serialize};
use std::{
    collections::{hash_map::DefaultHasher, BTreeMap, HashMap, HashSet, VecDeque},
    fs::File,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{atomic::AtomicU64, mpsc, Arc, Mutex},
    time::SystemTime,
};

const NAMESPACE: &str = "foveonic-decoded-v1";
pub const DEFAULT_BUDGET: u64 = 10_000_000_000;
const DEFAULT_PREFETCH_BEHIND: usize = 3;
const DEFAULT_PREFETCH_AHEAD: usize = 7;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Recency is best effort. A readable cache entry remains useful if it cannot be updated.
fn mark_used(path: &Path) {
    let _ = File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::now()));
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub max_bytes: u64,
    /// Browser neighbors whose selection records and embedded previews are read
    /// ahead around the current photo. Nothing is decoded ahead.
    pub prefetch_behind: usize,
    pub prefetch_ahead: usize,
    /// Whether a camera family's photos use the disk cache, where the owner
    /// has chosen. A family without a choice follows its own default,
    /// so one added later is not read as switched off.
    pub family_choices: BTreeMap<ProcessingFamily, bool>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_bytes: DEFAULT_BUDGET,
            prefetch_behind: DEFAULT_PREFETCH_BEHIND,
            prefetch_ahead: DEFAULT_PREFETCH_AHEAD,
            family_choices: BTreeMap::new(),
        }
    }
}
impl Settings {
    pub fn permits(&self, family: ProcessingFamily) -> bool {
        self.enabled && self.max_bytes > 0 && self.caches(family)
    }

    /// Whether this family's photos use the disk cache.
    pub fn caches(&self, family: ProcessingFamily) -> bool {
        self.family_choices
            .get(&family)
            .copied()
            .unwrap_or_else(|| crate::render::family(family).disk_cache_default())
    }
}

/// Directory readiness is reported independently of the active render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryState {
    Disabled,
    Unavailable,
    Queued,
    Ready,
    Uncached,
}

#[derive(Clone, Default, Debug)]
pub struct Status {
    pub bytes: u64,
    pub entries: usize,
    pub writing: bool,
    pub prefetching: Vec<PathBuf>,
    pub ready: HashSet<PathBuf>,
    pub files: Arc<HashMap<PathBuf, EntryState>>,
}

impl Identity {
    /// The file stem a photo's entries share. The full identity is checked in
    /// each entry, so a hash collision is a disposable miss and can never
    /// select another photograph.
    fn name(&self) -> String {
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        format!("{:016x}", hash.finish())
    }
}

struct Control {
    settings: Settings,
    photo_defaults: crate::render::RecipeDefaults,
    noise_calibration: Option<String>,
    clear: bool,
    watched: Vec<PathBuf>,
    selected: Option<PathBuf>,
    nearby: Vec<PathBuf>,
    queue: VecDeque<PathBuf>,
    stores: HashSet<PathBuf>,
    generation: u64,
    preview: Option<previews::PendingPreview>,
    identities: HashMap<PathBuf, Identity>,
    summaries: HashMap<PathBuf, (Identity, crate::source::MetadataSummary)>,
    recipes: HashMap<PathBuf, crate::render::Settings>,
    recipe_updates: BTreeMap<PathBuf, crate::render::Settings>,
}
impl Control {
    fn restart_prefetch(&mut self) {
        self.nearby = window::around(
            &self.watched,
            self.selected.as_deref(),
            self.settings.prefetch_behind,
            self.settings.prefetch_ahead,
        );
        // The display decodes the selected photo, which also writes its entry.
        self.queue = self.nearby.iter().skip(1).cloned().collect();
        self.generation += 1;
    }
}
enum Command {
    Maintain,
    Store {
        path: PathBuf,
        identity: Identity,
        record: Box<crate::source::MetadataSummary>,
    },
}

/// Foreground insertion allows one selection write and one pending photo. A
/// full queue drops cache insertion, never an image request.
pub struct Cache {
    root: PathBuf,
    control: Arc<Mutex<Control>>,
    status: Arc<Mutex<Status>>,
    writer: mpsc::SyncSender<Command>,
    gate: Arc<Gate>,
}
impl Default for Cache {
    fn default() -> Self {
        Self::new()
    }
}
impl Cache {
    /// Start inactive. The application supplies its persistent policy with `configure`.
    pub fn new() -> Self {
        Self::sharing(Arc::new(Gate::default()))
    }
    /// A cache whose work follows `gate`. The app gives it the gate of the
    /// GPU device, so decoding, rendering and display motion share one order.
    pub fn sharing(gate: Arc<Gate>) -> Self {
        let root = std::env::temp_dir().join(NAMESPACE).join(boot_key());
        let namespace = std::env::var_os("FOVEONIC_DIAGNOSTICS_CACHE_NAMESPACE");
        Self::at_sharing(
            diagnostic_root(root, namespace.as_deref())
                .expect("invalid diagnostic cache namespace"),
            gate,
        )
    }
    #[cfg(test)]
    fn at(root: PathBuf) -> Self {
        Self::at_sharing(root, Arc::new(Gate::default()))
    }
    fn at_sharing(root: PathBuf, gate: Arc<Gate>) -> Self {
        let control = Arc::new(Mutex::new(Control {
            photo_defaults: Default::default(),
            noise_calibration: None,
            settings: Settings {
                enabled: false,
                ..Settings::default()
            },
            clear: false,
            watched: Vec::new(),
            selected: None,
            nearby: Vec::new(),
            queue: VecDeque::new(),
            stores: HashSet::new(),
            generation: 0,
            preview: None,
            identities: HashMap::new(),
            summaries: HashMap::new(),
            recipes: HashMap::new(),
            recipe_updates: BTreeMap::new(),
        }));
        let status = Arc::new(Mutex::new(Status::default()));
        let writer = worker::start(root.clone(), control.clone(), status.clone(), gate.clone());
        Self {
            root,
            control,
            status,
            writer,
            gate,
        }
    }
    pub fn configure(&self, settings: Settings) {
        let mut state = self.control.lock().unwrap();
        state.settings = settings;
        state.identities.clear();
        state.restart_prefetch();
        self.gate.interrupt_speculative();
        drop(state);
        let mut status = self.status.lock().unwrap();
        status.ready.clear();
        status.files = Arc::new(HashMap::new());
        drop(status);
        let _ = self.writer.try_send(Command::Maintain);
    }
    pub fn clear(&self) {
        let mut state = self.control.lock().unwrap();
        state.clear = true;
        state.identities.clear();
        state.recipes.clear();
        state.recipe_updates.clear();
        state.preview = None;
        state.queue.clear();
        state.stores.clear();
        state.generation += 1;
        self.gate.interrupt_speculative();
        drop(state);
        let mut status = self.status.lock().unwrap();
        status.ready.clear();
        for state in Arc::make_mut(&mut status.files).values_mut() {
            if matches!(state, EntryState::Ready | EntryState::Queued) {
                *state = EntryState::Uncached;
            }
        }
        drop(status);
        let _ = self.writer.try_send(Command::Maintain);
    }

    /// Unedited previews follow the application recipe without changing saved edits or RAW identities.
    /// The settings and family defaults last configured.
    pub fn configuration(&self) -> (Settings, crate::render::RecipeDefaults) {
        let state = self.control.lock().unwrap();
        (state.settings.clone(), state.photo_defaults.clone())
    }
    pub fn configure_photo_defaults(&self, defaults: &crate::render::RecipeDefaults) {
        self.control.lock().unwrap().photo_defaults = defaults.clone();
    }
    /// Preview samples are specific to the selected calibration. RAW bundles remain shared.
    pub fn configure_noise_calibration(&self, signature: Option<String>) {
        let mut control = self.control.lock().unwrap();
        control.noise_calibration = signature;
        control.preview = None;
    }

    /// Replace speculative work with a bounded neighborhood of the selected photo.
    /// Paths follow visible browser order and may include an active concealed photo.
    /// Repeating the same request must not restart a completed or cleared pass.
    pub fn prefetch_window(&self, paths: Vec<PathBuf>, selected: Option<PathBuf>) {
        let mut state = self.control.lock().unwrap();
        if state.watched == paths && state.selected == selected {
            return;
        }
        let order_changed = state.watched != paths;
        state.watched = paths;
        // A filter hides rows without closing their folder, and a hidden
        // photo's summary is not read again. Summaries go with their folder.
        let Control {
            watched, summaries, ..
        } = &mut *state;
        let folders: HashSet<_> = watched.iter().filter_map(|path| path.parent()).collect();
        if !folders.is_empty() {
            summaries.retain(|path, _| path.parent().is_some_and(|f| folders.contains(f)));
        }
        state.selected = selected;
        state.restart_prefetch();
        self.gate.interrupt_speculative();
        drop(state);
        if order_changed {
            let mut status = self.status.lock().unwrap();
            status.ready.clear();
            status.files = Arc::new(HashMap::new());
        }
        let _ = self.writer.try_send(Command::Maintain);
    }
    /// The app-wide priority gate shared by decoding, file I/O and rendering.
    pub fn priority(&self) -> &Arc<Gate> {
        &self.gate
    }
    /// Run optional work at Speculative priority on a dedicated thread with lowered OS priority.
    pub fn background<T>(&self, work: impl FnOnce() -> T) -> T {
        crate::priority::lower_priority();
        self.gate.run(Priority::Speculative, work)
    }
    /// Like `background`, but give up while waiting for higher tiers once `cancel` is true.
    pub fn background_unless<T>(
        &self,
        cancel: &dyn Fn() -> bool,
        work: impl FnOnce() -> T,
    ) -> Option<T> {
        crate::priority::lower_priority();
        self.gate.when_ready(Priority::Speculative, cancel, work)
    }
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
    pub fn directory(&self) -> &Path {
        &self.root
    }

    /// Size from the background-verified identity, without statting the source card.
    pub fn source_bytes(&self, path: &Path) -> Option<u64> {
        self.control
            .lock()
            .unwrap()
            .identities
            .get(path)
            .map(|identity| identity.length)
    }

    /// Derive import identity from the verified snapshot without statting the card.
    pub fn import_identity(&self, path: &Path) -> Option<crate::importing::Identity> {
        let identity = self.control.lock().unwrap().identities.get(path).cloned()?;
        Some(crate::importing::Identity::from_snapshot(
            path,
            identity.length,
            identity.modified_seconds,
            identity.modified_nanos,
        ))
    }

    /// The already verified source snapshot; this never probes the original file.
    pub fn source_origin(&self, path: &Path) -> Option<crate::source::SourceOrigin> {
        self.control
            .lock()
            .unwrap()
            .identities
            .get(path)
            .cloned()
            .map(crate::source::SourceOrigin::File)
    }

    /// A photograph's metadata summary, from its verified selection record
    /// when present, so selection and editing defaults do not seek through the card again.
    pub fn metadata_summary(&self, path: &Path) -> Result<crate::source::MetadataSummary> {
        let identity = self
            .control
            .lock()
            .unwrap()
            .identities
            .get(path)
            .cloned()
            .or_else(|| Identity::read(path).ok());
        if let Some(identity) = identity.as_ref() {
            if let Some(cached) = self.memoized_summary(path, identity) {
                return Ok(cached);
            }
        }
        let cached = self.selection(path).map(|selection| selection.record);
        let summary = match (cached, identity.as_ref()) {
            (Some(summary), _) => summary,
            (None, Some(identity)) => self.refresh_summary(path, identity)?,
            (None, None) => crate::render::read_summary(path)?,
        };
        if let Some(identity) = identity {
            self.remember_summary(path, identity, &summary);
        }
        Ok(summary)
    }

    fn memoized_summary(
        &self,
        path: &Path,
        identity: &Identity,
    ) -> Option<crate::source::MetadataSummary> {
        self.control
            .lock()
            .unwrap()
            .summaries
            .get(path)
            .filter(|(old, _)| old == identity)
            .map(|(_, summary)| summary.clone())
    }

    fn remember_summary(
        &self,
        path: &Path,
        identity: Identity,
        summary: &crate::source::MetadataSummary,
    ) {
        self.control
            .lock()
            .unwrap()
            .summaries
            .insert(path.to_owned(), (identity, summary.clone()));
    }

    fn refresh_summary(
        &self,
        path: &Path,
        identity: &Identity,
    ) -> Result<crate::source::MetadataSummary> {
        if Identity::read(path)? != *identity {
            return Err("source changed before reading capture metadata".into());
        }
        let summary = crate::render::read_summary(path)?;
        if Identity::read(path)? != *identity {
            return Err("source changed while reading capture metadata".into());
        }
        self.remember_summary(path, identity.clone(), &summary);
        Ok(summary)
    }

    /// Decode a photograph from its original. Where the cache admits its family
    /// and holds no complete entry for it, its selection record and embedded
    /// previews are written in the background. Reading ahead skips the
    /// selected photo, so this is how the photo on display gets its entry.
    pub fn open(&self, path: &Path, progress: impl Fn(LoadStage)) -> Result<Arc<Source>> {
        let enabled = self.control.lock().unwrap().settings.enabled;
        let identity = enabled.then(|| Identity::read(path).ok()).flatten();
        let source = Source::open_with_progress(path, progress)?;
        let source = Arc::new(source);
        let Some(identity) = identity else {
            return Ok(source);
        };
        let mut control = self.control.lock().unwrap();
        if control.settings.permits(source.metadata.record.family)
            && control.identities.get(path) != Some(&identity)
        {
            control.stores.insert(path.to_owned());
            let store = Command::Store {
                path: path.to_owned(),
                identity,
                record: Box::new(source.metadata.record.clone()),
            };
            if self.writer.try_send(store).is_ok() {
                let mut status = self.status.lock().unwrap();
                if !status.ready.contains(path) {
                    Arc::make_mut(&mut status.files).insert(path.to_owned(), EntryState::Queued);
                }
            } else {
                control.stores.remove(path);
                // The writer is busy, so read the shown photo's entry like a neighbour's.
                if control.nearby.iter().any(|near| near == path) {
                    control.queue.push_front(path.to_owned());
                }
            }
        }
        Ok(source)
    }
}

/// Diagnostic suites may isolate disposable entries while retaining the ordinary
/// cache implementation and its temporary-storage policy.
fn diagnostic_root(root: PathBuf, namespace: Option<&std::ffi::OsStr>) -> Result<PathBuf> {
    let Some(namespace) = namespace else {
        return Ok(root);
    };
    let name = namespace
        .to_str()
        .ok_or("diagnostic cache namespace must be ASCII")?;
    if name.is_empty()
        || name.len() > 96
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(
            "diagnostic cache namespace must contain 1..96 ASCII letters, digits, '-' or '_'"
                .into(),
        );
    }
    Ok(root.join("diagnostics").join(name))
}

fn boot_key() -> String {
    #[cfg(target_os = "macos")]
    let boot = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.boottime"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| out.stdout);
    #[cfg(target_os = "linux")]
    let boot = fs::read("/proc/sys/kernel/random/boot_id").ok();
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let boot = format!("{}-{:?}", std::process::id(), SystemTime::now()).into_bytes();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let boot = boot
        .unwrap_or_else(|| format!("{}-{:?}", std::process::id(), SystemTime::now()).into_bytes());
    let mut key = DefaultHasher::new();
    boot.hash(&mut key);
    format!("{:016x}", key.finish())
}

#[cfg(test)]
pub(crate) mod tests;
