//! Keeps selection metadata and display previews in a bounded temporary disk LRU.

use crate::priority::{Gate, Priority};
mod lru;
use lru::prune;
mod previews;
mod selection;
pub use selection::Selection;
mod worker;
use crate::platform::sync::{mpsc, Mutex};
use crate::source::{FileIdentity as Identity, LoadStage, Result, Source, SourceOrigin};
pub use previews::MAX_SIDE as PREVIEW_MAX_SIDE;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs::File;
use std::hash::Hash;
use std::hash::Hasher;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::SystemTime;

const NAMESPACE: &str = "foveonic-disk-cache-v1";
pub const DEFAULT_BUDGET: u64 = 10_000_000_000;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Recency is best effort. A readable cache entry remains useful if it cannot be updated.
fn mark_used(path: &Path) {
    let _ = File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::now()));
}

/// Saved fields this version no longer has, such as the read-ahead counts,
/// are ignored when loading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub max_bytes: u64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: available(),
            max_bytes: DEFAULT_BUDGET,
        }
    }
}
/// Only a photo opened for display contributes a browsing record.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OpenFor {
    Display,
    Export,
}

/// Whether the build has a temporary directory to keep a disk cache in.
/// Without one the cache starts disabled and offers no control.
pub fn available() -> bool {
    crate::platform::files::temporary_directory().is_some()
}

impl Settings {
    /// Whether the cache keeps and serves entries, for every camera family.
    pub fn active(&self) -> bool {
        self.active_where(available())
    }
    /// Settings saved before a build lost its temporary directory may still
    /// enable the cache, so availability decides as well.
    fn active_where(&self, available: bool) -> bool {
        available && self.enabled && self.max_bytes > 0
    }
}

#[derive(Clone, Default, Debug)]
pub struct Status {
    pub bytes: u64,
    pub entries: usize,
    pub writing: bool,
}

/// The status and whoever wants to hear that it changed.
#[derive(Default)]
struct Watched {
    status: Mutex<Status>,
    changed: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}
impl Watched {
    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.status.lock().unwrap());
        if let Some(changed) = &*self.changed.lock().unwrap() {
            changed();
        }
    }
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
    preview: Option<previews::PendingPreview>,
    /// Each photo's identity at its last check, independent of disk storage.
    identities: HashMap<PathBuf, Identity>,
    summaries: HashMap<PathBuf, (Identity, crate::source::MetadataSummary)>,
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
    status: Arc<Watched>,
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
        // Without a temporary directory the cache starts disabled and the
        // root is only a name.
        let root = match crate::platform::files::temporary_directory() {
            Some(directory) => directory.join(NAMESPACE).join(boot_key()),
            None => PathBuf::from(NAMESPACE),
        };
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
            preview: None,
            identities: HashMap::new(),
            summaries: HashMap::new(),
        }));
        let status = Arc::new(Watched::default());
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
        drop(state);
        let _ = self.writer.try_send(Command::Maintain);
    }
    pub fn clear(&self) {
        let mut state = self.control.lock().unwrap();
        state.clear = true;
        state.preview = None;
        drop(state);
        let _ = self.writer.try_send(Command::Maintain);
    }

    /// The settings and family defaults last configured.
    pub fn configuration(&self) -> (Settings, crate::render::RecipeDefaults) {
        let state = self.control.lock().unwrap();
        (state.settings.clone(), state.photo_defaults.clone())
    }
    /// Unedited previews follow these defaults. Saved edits and source identities stay unchanged.
    pub fn configure_photo_defaults(&self, defaults: &crate::render::RecipeDefaults) {
        self.control.lock().unwrap().photo_defaults = defaults.clone();
    }
    /// Preview samples are specific to the selected calibration, so a pending preview is dropped.
    pub fn configure_noise_calibration(&self, signature: Option<String>) {
        let mut control = self.control.lock().unwrap();
        control.noise_calibration = signature;
        control.preview = None;
    }

    /// Keep the capture summaries and identities of the opened folder's photos,
    /// hidden ones included, and drop the rest.
    pub fn folder_opened(&self, in_folder: impl Fn(&Path) -> bool) {
        let mut control = self.control.lock().unwrap();
        control.summaries.retain(|path, _| in_folder(path));
        control.identities.retain(|path, _| in_folder(path));
    }

    /// Read the original's identity now, a metadata check that reads none of
    /// its contents. Editing and display use the checked identity even
    /// when reading and writing disk entries is disabled.
    fn check(&self, path: &Path) -> Option<Identity> {
        // Read outside the lock: a racing check may leave the older identity
        // until the next one, which is harmless for an advisory report.
        let identity = Identity::read(path).ok();
        let mut control = self.control.lock().unwrap();
        match &identity {
            Some(identity) => {
                control.identities.insert(path.to_owned(), identity.clone());
            }
            None => {
                control.identities.remove(path);
            }
        }
        identity
    }
    /// The app-wide priority gate shared by decoding, file I/O and rendering.
    pub fn priority(&self) -> &Arc<Gate> {
        &self.gate
    }
    /// Run optional work at Speculative priority on a dedicated thread with lowered OS priority.
    pub fn background<T>(&self, work: impl FnOnce() -> T) -> T {
        crate::platform::thread::lower_priority();
        self.gate.run(Priority::Speculative, work)
    }
    /// Like `background`, but give up while waiting for higher tiers once `cancel` is true.
    pub fn background_unless<T>(
        &self,
        cancel: &dyn Fn() -> bool,
        work: impl FnOnce() -> T,
    ) -> Option<T> {
        crate::platform::thread::lower_priority();
        self.gate.when_ready(Priority::Speculative, cancel, work)
    }
    pub fn status(&self) -> Status {
        self.status.status.lock().unwrap().clone()
    }
    /// Call `changed` whenever the status changes, so a view of it can redraw
    /// then instead of polling.
    pub fn on_status_change(&self, changed: impl Fn() + Send + Sync + 'static) {
        *self.status.changed.lock().unwrap() = Some(Box::new(changed));
    }
    pub fn directory(&self) -> &Path {
        &self.root
    }

    /// The identity the photo's original had at its last check; this never
    /// probes the original file.
    pub fn source_origin(&self, path: &Path) -> Option<crate::source::SourceOrigin> {
        self.control
            .lock()
            .unwrap()
            .identities
            .get(path)
            .cloned()
            .map(crate::source::SourceOrigin::File)
    }

    /// A photograph's metadata summary, from its selection record when present,
    /// so selection and editing defaults do not seek through the card again.
    pub fn metadata_summary(&self, path: &Path) -> Result<crate::source::MetadataSummary> {
        match self.check(path) {
            Some(identity) => self.summary_for(path, &identity),
            None => crate::render::read_summary(path),
        }
    }

    /// The summary of the original with this just-checked identity.
    fn summary_for(
        &self,
        path: &Path,
        identity: &Identity,
    ) -> Result<crate::source::MetadataSummary> {
        if let Some(cached) = self.memoized_summary(path, identity) {
            return Ok(cached);
        }
        let summary = match self.entry(identity) {
            Some(selection) => selection.record,
            None => self.refresh_summary(path, identity)?,
        };
        self.remember_summary(path, identity.clone(), &summary);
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
        let summary = crate::render::read_summary(path)?;
        if Identity::read(path)? != *identity {
            return Err("source changed while reading capture metadata".into());
        }
        Ok(summary)
    }

    /// Report the identity verified by the decoder even for an export. The
    /// next view may otherwise reuse pixels from an earlier file at this path.
    pub fn open(
        &self,
        path: &Path,
        purpose: OpenFor,
        progress: impl Fn(LoadStage),
    ) -> Result<Arc<Source>> {
        let source = Source::open_with_progress(path, progress).inspect_err(|_| {
            // A damaged replacement also invalidates the previous observation.
            self.check(path);
        })?;
        if let SourceOrigin::File(identity) = source.origin() {
            let mut control = self.control.lock().unwrap();
            control.identities.insert(path.to_owned(), identity.clone());
            let store = purpose == OpenFor::Display && control.settings.active();
            drop(control);
            if store {
                // A busy writer drops the entry, never the image.
                let _ = self.writer.try_send(Command::Store {
                    path: path.to_owned(),
                    identity: identity.clone(),
                    record: Box::new(source.metadata.record.clone()),
                });
            }
        }
        Ok(Arc::new(source))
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
    let boot = crate::platform::boot_id()
        .unwrap_or_else(|| format!("{}-{:?}", std::process::id(), SystemTime::now()).into_bytes());
    let mut key = DefaultHasher::new();
    boot.hash(&mut key);
    format!("{:016x}", key.finish())
}

#[cfg(test)]
pub(crate) mod tests;
