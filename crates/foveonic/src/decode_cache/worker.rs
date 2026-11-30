//! Schedules bounded cache writes, selection prefetch, and readiness scans behind foreground work.

use super::{
    prepare_decoded, previews, prune, publish_decoded, read_header, read_stored_header, ready,
    store_checked, Command, Control, EntryState, Identity, Settings, Status, NAMESPACE,
};
use crate::diagnostics::{self as diag, Category};
use crate::priority::{self, Gate};
use crate::source::{ProcessingFamily, Result};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex, MutexGuard, TryLockError},
    time::{Duration, Instant},
};

// Wake often enough to notice folder/policy changes without spinning while idle.
const WORK_POLL_INTERVAL: Duration = Duration::from_millis(100);
// External source changes and eviction need no per-frame filesystem scan.
const READINESS_SCAN_INTERVAL: Duration = Duration::from_secs(2);
// One source may wait while another is being written. Extra insertions are disposable.
const PENDING_WRITES: usize = 1;
// Reading and retaining full photos costs much more memory than a CPU worker.
// Three photos can feed nine independent planes to the shared host pool.
const ADMITTED_PHOTOS: usize = 3;

fn photo_workers(cpu_workers: usize) -> usize {
    cpu_workers.min(ADMITTED_PHOTOS)
}

#[cfg(test)]
#[test]
fn photo_admission_stays_bounded_as_host_cpu_capacity_grows() {
    for (workers, photos) in [(1, 1), (2, 2), (3, 3), (8, 3), (64, 3)] {
        assert_eq!(photo_workers(workers), photos);
    }
}

pub(super) fn start(
    root: PathBuf,
    control: Arc<Mutex<Control>>,
    status: Arc<Mutex<Status>>,
    gate: Arc<Gate>,
) -> mpsc::SyncSender<Command> {
    let (writer, receiver) = mpsc::sync_channel(PENDING_WRITES);
    let worker = move || {
        // Shared CPU workers also serve foreground loads. Create them before
        // this I/O actor lowers its inherited Linux scheduling priority.
        let pool = crate::decode_pool::shared();
        priority::lower_priority();
        priority::with_context(gate.context(priority::Priority::Speculative), || {
            let mut initialized = false;
            let mut last_scan = Instant::now();
            let mut families = HashMap::new();
            loop {
                let work_ready = {
                    let state = control.lock().unwrap();
                    gate.ready(priority::Priority::Speculative)
                        && state.settings.enabled
                        && state.settings.max_bytes > 0
                        && !state.queue.is_empty()
                };
                // A queued neighborhood needs no idle poll delay between worker groups.
                let wait = if work_ready {
                    Duration::ZERO
                } else {
                    WORK_POLL_INTERVAL
                };
                let command = match receiver.recv_timeout(wait) {
                    Ok(command) => Some(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let (settings, clear, nearby, generation) = {
                    let mut state = control.lock().unwrap();
                    (
                        state.settings.clone(),
                        std::mem::take(&mut state.clear),
                        state.nearby.clone(),
                        state.generation,
                    )
                };
                if !initialized {
                    if let Some(parent) = root
                        .parent()
                        .filter(|p| p.file_name().is_some_and(|n| n == NAMESPACE))
                    {
                        if let Ok(entries) = fs::read_dir(parent) {
                            for entry in entries.flatten().filter(|e| e.path() != root) {
                                let _ = fs::remove_dir_all(entry.path());
                            }
                        }
                    }
                    initialized = true;
                }
                let maintenance = command.is_some() || clear;
                if clear {
                    let _ = fs::remove_dir_all(&root);
                }
                if let Some(Command::Store {
                    path,
                    identity,
                    source,
                    original,
                }) = command
                {
                    let _context = photo_context(&path, generation, "decode-store");
                    let _store =
                        diag::scope_with(Category::Cache, "cache.writer.store", |fields| {
                            fields.str("source", &path.to_string_lossy());
                            fields.u64("generation", generation);
                        });
                    if !clear
                        && source
                            .metadata
                            .processing_family()
                            .is_ok_and(|f| settings.permits(f))
                    {
                        status.lock().unwrap().writing = true;
                        let stored = store_checked(
                            &root,
                            &path,
                            identity.clone(),
                            &source,
                            settings.max_bytes,
                            &nearby,
                            || {
                                let state = control.lock().unwrap();
                                !state.clear
                                    && state.generation == generation
                                    && source
                                        .metadata
                                        .processing_family()
                                        .is_ok_and(|f| state.settings.permits(f))
                                    && state.settings.max_bytes == settings.max_bytes
                            },
                        );
                        diag::event(Category::Cache, "cache.writer.decoded", |fields| {
                            fields.str("source", &path.to_string_lossy());
                            fields.u64("generation", generation);
                            fields.str(
                                "outcome",
                                match &stored {
                                    Ok(true) => "published",
                                    Ok(false) => "not-published",
                                    Err(_) => "failed",
                                },
                            );
                        });
                        if stored.is_ok_and(|written| written) {
                            control.lock().unwrap().rejected.remove(&identity);
                        }
                        let current = || {
                            let state = control.lock().unwrap();
                            !state.clear
                                && state.generation == generation
                                && state.settings == settings
                        };
                        // Read before the calls: `current` takes this lock as well.
                        let keep_original = control.lock().unwrap().keeps_original(&path);
                        if keep_original {
                            // An import without it reads the source instead.
                            let _ = super::original::keep(
                                &root,
                                &path,
                                &identity,
                                Some(&original),
                                &settings,
                                &nearby,
                                &current,
                            );
                        }
                        let selection = super::selection::prepare(
                            &root,
                            &path,
                            &identity,
                            &source.metadata,
                            &original,
                            &settings,
                            &nearby,
                            &current,
                        );
                        photo_outcome(&path, generation, "cache.writer.selection", &selection);
                        publish_ready(&root, &path, &settings, &control, &status, generation);
                        status.lock().unwrap().writing = false;
                    } else {
                        diag::event(Category::Cache, "cache.writer.skipped", |fields| {
                            fields.str("source", &path.to_string_lossy());
                            fields.u64("generation", generation);
                            fields.str("reason", "cleared-or-policy");
                        });
                    }
                    control.lock().unwrap().stores.remove(&path);
                }
                if gate.ready(priority::Priority::Speculative) && !clear {
                    loop {
                        priority::checkpoint();
                        let update = {
                            let mut state = control.lock().unwrap();
                            state.recipe_updates.pop_first().and_then(|(path, recipe)| {
                                state
                                    .identities
                                    .get(&path)
                                    .cloned()
                                    .map(|identity| (identity, recipe))
                            })
                        };
                        let Some((identity, recipe)) = update else {
                            break;
                        };
                        let _ = super::selection::update_recipe(
                            &root,
                            &identity,
                            Some(recipe),
                            &settings,
                            &nearby,
                            &|| {
                                let state = control.lock().unwrap();
                                !state.clear && state.generation == generation
                            },
                        );
                    }
                    let preview = control.lock().unwrap().preview.take();
                    if let Some(preview) = preview {
                        let _ = previews::store(&root, preview, &control);
                    }
                }
                let (generation, prefetch_settings, nearby, queued) = {
                    let state = control.lock().unwrap();
                    (
                        state.generation,
                        state.settings.clone(),
                        state.nearby.clone(),
                        !state.queue.is_empty(),
                    )
                };
                let prefetched = gate.ready(priority::Priority::Speculative)
                    && prefetch_settings.enabled
                    && prefetch_settings.max_bytes > 0
                    && queued;
                if prefetched {
                    if let Ok(pool) = &pool {
                        priority::interruptible(gate.clone(), || {
                            prefetch_pass(
                                &root,
                                &control,
                                &status,
                                pool,
                                &prefetch_settings,
                                &nearby,
                                generation,
                            );
                        });
                    } else {
                        // Cache preparation is optional if native workers cannot be created.
                        let mut state = control.lock().unwrap();
                        if state.generation == generation {
                            state.queue.clear();
                        }
                    }
                }
                if maintenance
                    || prefetched
                    || (gate.ready(priority::Priority::Speculative)
                        && last_scan.elapsed() >= READINESS_SCAN_INTERVAL)
                {
                    // A scan must not keep the actor on an obsolete folder walk
                    // after selection changes or foreground work interrupts it.
                    let refreshed = priority::interruptible(gate.clone(), || {
                        refresh(&root, &control, &status, &mut families)
                    });
                    if refreshed.is_ok() {
                        last_scan = Instant::now();
                    }
                }
            }
        });
    };
    std::thread::Builder::new()
        .name("decode-cache".into())
        .spawn(worker)
        .expect("create decode cache worker");
    writer
}

/// Photo coordinators keep a bounded number of compressed inputs in flight.
/// All sensor layers use the same FIFO pool, and completed photos free their
/// coordinator immediately. There is no group completion barrier between photos.
fn prefetch_pass(
    root: &Path,
    control: &Mutex<Control>,
    status: &Mutex<Status>,
    pool: &Arc<crate::decode_pool::Pool>,
    settings: &Settings,
    nearby: &[PathBuf],
    generation: u64,
) {
    let publication = Mutex::new(());
    let order = Arc::new(crate::decode_pool::Order::default());
    let scheduling = priority::context();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..photo_workers(pool.threads()))
            .map(|_| {
                let publication = &publication;
                let order = &order;
                let scheduling = scheduling.clone();
                scope.spawn(move || {
                    priority::with_context(scheduling, || loop {
                        if priority::checkpoint_or_cancel().is_err() {
                            break;
                        }
                        let next = {
                            let mut current = control.lock().unwrap();
                            if current.generation != generation || current.clear {
                                break;
                            }
                            current.queue.pop_front().map(|path| (path, order.issue()))
                        };
                        let Some((path, turn)) = next else {
                            break;
                        };
                        let _context = photo_context(&path, generation, "decode-prefetch");
                        let _photo =
                            diag::scope_with(Category::Cache, "cache.prefetch.photo", |fields| {
                                fields.str("source", &path.to_string_lossy());
                                fields.u64("generation", generation);
                            });
                        status.lock().unwrap().prefetching.push(path.clone());
                        let result = priority::decoder(
                            crate::decode_pool::Task {
                                pool: pool.clone(),
                                turn,
                            },
                            || {
                                prefetch(
                                    root,
                                    &path,
                                    settings,
                                    nearby,
                                    publication,
                                    control,
                                    || {
                                        let current = control.lock().unwrap();
                                        current.generation == generation && !current.clear
                                    },
                                    || {
                                        publish_ready(
                                            root, &path, settings, control, status, generation,
                                        )
                                    },
                                )
                            },
                        );
                        photo_outcome(&path, generation, "cache.prefetch.finished", &result);
                        let mut current = control.lock().unwrap();
                        if current.generation == generation
                            && !current.clear
                            && result
                                .as_ref()
                                .is_err_and(|e| e.is::<priority::Interrupted>())
                        {
                            // Several coordinators can unwind in any order. Restore only
                            // unfinished paths, in the current neighborhood's priority order.
                            let mut pending: HashSet<_> = current.queue.iter().cloned().collect();
                            pending.insert(path.clone());
                            current.queue = nearby
                                .iter()
                                .filter(|p| pending.contains(*p))
                                .cloned()
                                .collect();
                        }
                        status.lock().unwrap().prefetching.retain(|p| p != &path);
                    })
                })
            })
            .collect();
        for worker in workers {
            let _ = worker.join();
        }
    });
    status.lock().unwrap().prefetching.clear();
}

fn publish_ready(
    root: &Path,
    path: &Path,
    settings: &Settings,
    control: &Mutex<Control>,
    status: &Mutex<Status>,
    generation: u64,
) {
    let _scope = diag::scope_with(Category::Cache, "cache.ready.publish", |fields| {
        fields.str("source", &path.to_string_lossy());
        fields.u64("generation", generation);
    });
    let identity = match Identity::read(path) {
        Ok(i) => i,
        Err(_) => {
            ready_outcome(path, generation, "identity-unavailable");
            return;
        }
    };
    if !complete_identity(root, &identity, settings) {
        ready_outcome(path, generation, "incomplete");
        return;
    }
    let mut current = control.lock().unwrap();
    if current.generation == generation && !current.clear && !current.rejected.contains(&identity) {
        current.identities.insert(path.to_owned(), identity);
        let mut status = status.lock().unwrap();
        status.ready.insert(path.to_owned());
        Arc::make_mut(&mut status.files).insert(path.to_owned(), EntryState::Ready);
        ready_outcome(path, generation, "published");
    } else {
        ready_outcome(path, generation, "superseded-or-rejected");
    }
}

fn photo_context(
    path: &Path,
    generation: u64,
    purpose: &'static str,
) -> Option<diag::ContextGuard> {
    diag::enabled().then(|| {
        diag::enter(diag::Context {
            // Background cache jobs have no foreground coordinator TaskId.
            task: 0,
            revision: generation,
            photo: diag::photo_id(path),
            purpose,
            node: None,
        })
    })
}
fn photo_outcome<T>(path: &Path, generation: u64, event: &'static str, result: &Result<T>) {
    diag::event(Category::Cache, event, |fields| {
        fields.str("source", &path.to_string_lossy());
        fields.u64("generation", generation);
        fields.str(
            "outcome",
            match result {
                Ok(_) => "completed",
                Err(error) if error.is::<priority::Interrupted>() => "interrupted",
                Err(_) => "failed",
            },
        );
    });
}
fn ready_outcome(path: &Path, generation: u64, outcome: &'static str) {
    diag::event(Category::Cache, "cache.ready.outcome", |fields| {
        fields.str("source", &path.to_string_lossy());
        fields.u64("generation", generation);
        fields.str("outcome", outcome);
    });
}

// A completed speculative decode must also unwind while another photo owns
// publication. Blocking on Mutex::lock would retain its buffers during foreground work.
fn publication_lock(publication: &Mutex<()>) -> Result<MutexGuard<'_, ()>> {
    let _scope = diag::scope(Category::Cache, "cache.publication.wait");
    const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(1);
    loop {
        priority::checkpoint_or_cancel()?;
        match publication.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => return Err("cache publication lock poisoned".into()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(LOCK_RETRY_INTERVAL),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prefetch(
    root: &Path,
    path: &Path,
    settings: &Settings,
    nearby: &[PathBuf],
    publication: &Mutex<()>,
    control: &Mutex<Control>,
    current: impl Fn() -> bool,
    published: impl Fn(),
) -> Result<()> {
    crate::priority::checkpoint_or_cancel()?;
    if !current() {
        diag::event(Category::Cache, "cache.prefetch.skipped", |fields| {
            fields.str("source", &path.to_string_lossy());
            fields.str("reason", "superseded");
        });
        return Ok(());
    }
    let identity = Identity::read(path)?;
    let (rejected, keep_original) = {
        let state = control.lock().unwrap();
        (
            state.rejected.contains(&identity),
            state.keeps_original(path),
        )
    };
    // An import without the original reads the source instead, so failing
    // to keep it does not fail the photograph.
    let keep = |read: Option<&[u8]>| {
        if keep_original {
            let _ = super::original::keep(root, path, &identity, read, settings, nearby, &current);
        }
    };
    if !rejected && complete_identity(root, &identity, settings) {
        diag::event(Category::Cache, "cache.prefetch.reused", |fields| {
            fields.str("source", &path.to_string_lossy());
        });
        keep(None);
        published();
        return Ok(());
    }
    let Some((source, original)) =
        crate::x3f::read_cacheable(path, |family| settings.permits(family))?
    else {
        diag::event(Category::Cache, "cache.prefetch.skipped", |fields| {
            fields.str("source", &path.to_string_lossy());
            fields.str("reason", "processing-policy");
        });
        return Ok(());
    };
    source.validate()?;
    keep(Some(&original));
    crate::priority::checkpoint_or_cancel()?;
    let decoded = crate::decode_pool::cpu(|| prepare_decoded(identity.clone(), &source))?;
    let selection = super::selection::prepare_assets(path, &identity, &source.metadata, &original)?;
    crate::priority::checkpoint_or_cancel()?;
    {
        let _scope = diag::scope_with(Category::Cache, "cache.prefetch.publish", |fields| {
            fields.str("source", &path.to_string_lossy());
        });
        let _publication = publication_lock(publication)?;
        if current() && (rejected || !ready(root, path, settings)) {
            let written = publish_decoded(
                root,
                path,
                &source,
                decoded,
                settings.max_bytes,
                nearby,
                &current,
            )?;
            if written {
                control.lock().unwrap().rejected.remove(&identity);
            }
        }
        drop(source);
        super::selection::publish(root, path, selection, settings, nearby, &current)?;
        published();
    }
    Ok(())
}
fn complete_identity(root: &Path, identity: &Identity, settings: &Settings) -> bool {
    let decoded = std::fs::File::open(root.join(identity.name()))
        .ok()
        .is_some_and(|mut file| read_header(&mut file, identity, settings).is_ok());
    decoded
        && super::selection::read(root, identity, settings).is_ok_and(|s| {
            s.thumbnail.is_none()
                || root
                    .join(identity.name())
                    .with_extension("preview")
                    .is_file()
        })
}

/// The family an existing cache entry records, whether or not the settings admit it.
fn stored_family(root: &Path, identity: &Identity) -> Option<ProcessingFamily> {
    let mut file = File::open(root.join(identity.name())).ok()?;
    let header = read_stored_header(&mut file, identity).ok()?;
    ProcessingFamily::from_properties(&header.properties).ok()
}

pub(super) type FamilyCatalog = HashMap<PathBuf, (Identity, Option<ProcessingFamily>)>;

pub(super) fn entry_state(
    root: &Path,
    path: &Path,
    settings: &Settings,
    queued: bool,
    families: &mut FamilyCatalog,
    rejected: &HashSet<Identity>,
) -> EntryState {
    if !settings.enabled || settings.max_bytes == 0 {
        return EntryState::Disabled;
    }
    let identity = match Identity::read(path) {
        Ok(identity) => identity,
        Err(_) => match families.get(path) {
            Some((identity, _)) if complete_identity(root, identity, settings) => identity.clone(),
            _ => return EntryState::Unavailable,
        },
    };
    let family = if let Some((_, family)) = families.get(path).filter(|(old, _)| old == &identity) {
        *family
    } else {
        // A stored entry already names the family. Otherwise read capture
        // properties once per source identity, away from the UI.
        let family = stored_family(root, &identity).or_else(|| {
            let properties = crate::source::read_capture_properties(path).ok()?;
            ProcessingFamily::from_properties(&properties).ok()
        });
        families.insert(path.to_owned(), (identity.clone(), family));
        family
    };
    let Some(family) = family else {
        return EntryState::Unsupported;
    };
    if !settings.permits(family) {
        return EntryState::Disabled;
    }
    if !rejected.contains(&identity) && complete_identity(root, &identity, settings) {
        EntryState::Ready
    } else if queued {
        EntryState::Queued
    } else {
        EntryState::Uncached
    }
}
pub(super) fn refresh(
    root: &Path,
    control: &Mutex<Control>,
    status: &Mutex<Status>,
    families: &mut FamilyCatalog,
) -> Result<()> {
    priority::checkpoint_or_cancel()?;
    let (settings, watched, generation, queued, nearby, known, rejected) = {
        let state = control.lock().unwrap();
        // Newly queued neighbors take precedence over a directory-wide scan.
        // This also handles a replacement arriving just after the prior pass exits.
        if state.settings.enabled && state.settings.max_bytes > 0 && !state.queue.is_empty() {
            return Err(Box::new(priority::Interrupted));
        }
        (
            state.settings.clone(),
            state.watched.clone(),
            state.generation,
            state
                .queue
                .iter()
                .chain(state.stores.iter())
                .cloned()
                .collect::<HashSet<_>>(),
            state.nearby.clone(),
            state.identities.clone(),
            state.rejected.clone(),
        )
    };
    let entries = match prune(root, settings.max_bytes, &nearby) {
        Ok(entries) => entries,
        Err(error) if error.is::<priority::Interrupted>() => return Err(error),
        Err(_) => Vec::new(),
    };
    let watching = watched.iter().cloned().collect::<HashSet<_>>();
    families.retain(|p, _| watching.contains(p));
    for (path, identity) in known {
        priority::checkpoint_or_cancel()?;
        if watching.contains(&path) && !families.contains_key(&path) {
            let family = stored_family(root, &identity);
            families.insert(path, (identity, family));
        }
    }
    let files: HashMap<_, _> = watched
        .into_iter()
        .map(|path| -> Result<_> {
            priority::checkpoint_or_cancel()?;
            let state = entry_state(
                root,
                &path,
                &settings,
                queued.contains(&path),
                families,
                &rejected,
            );
            priority::checkpoint_or_cancel()?;
            if state == EntryState::Ready && Identity::read(&path).is_ok() {
                if let Some((identity, _)) = families.get(&path) {
                    let previous = control.lock().unwrap().recipes.get(&path).cloned();
                    if let Ok(recipe) = super::selection::recorded_recipe(&path) {
                        let updated = super::selection::update_recipe(
                            root,
                            identity,
                            recipe,
                            &settings,
                            &nearby,
                            &|| {
                                let state = control.lock().unwrap();
                                !state.clear && state.generation == generation
                            },
                        );
                        if updated.is_ok() {
                            let mut state = control.lock().unwrap();
                            if state.generation == generation
                                && state.recipes.get(&path) == previous.as_ref()
                            {
                                state.recipes.remove(&path);
                            }
                        }
                    }
                }
            }
            Ok((path, state))
        })
        .collect::<Result<_>>()?;
    let mut ready: HashSet<PathBuf> = files
        .iter()
        .filter(|(_, state)| **state == EntryState::Ready)
        .map(|(p, _)| p.clone())
        .collect();
    let mut identities: HashMap<_, _> = ready
        .iter()
        .filter_map(|p| {
            // Keep the identity whose bundle entry_state verified. Re-reading
            // the source here could attach a replacement file to an older Ready result.
            families.get(p).map(|(i, _)| (p.clone(), i.clone()))
        })
        .collect();
    priority::checkpoint_or_cancel()?;
    let mut state = control.lock().unwrap();
    let mut status = status.lock().unwrap();
    status.entries = entries
        .iter()
        .filter(|e| e.0.extension().is_some_and(|s| s == "decode"))
        .count();
    status.bytes = entries.iter().map(|e| e.1).sum();
    if state.generation == generation && !state.clear {
        let mut files = files;
        // A foreground payload read may have failed after this scan read its header.
        for (path, identity) in &identities {
            if state.rejected.contains(identity) {
                ready.remove(path);
                files.insert(path.clone(), EntryState::Uncached);
            }
        }
        identities.retain(|path, _| ready.contains(path));
        state.identities = identities;
        state.recipes.retain(|p, _| watching.contains(p));
        status.ready = ready;
        status.files = Arc::new(files);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_yields_to_replacement_neighbors_and_cancels_with_the_old_epoch() {
        let folder = tempfile::tempdir().unwrap();
        let cache = super::super::Cache::at(folder.path().join("cache"));
        let foreground = cache.priority().demand(crate::priority::Priority::Viewport);
        cache.configure(Settings::default());
        let first = folder.path().join("first.x3f");
        let second = folder.path().join("second.x3f");
        cache.prefetch_window(vec![first.clone(), second.clone()], Some(first.clone()));
        let mut families = FamilyCatalog::new();
        assert!(
            refresh(&cache.root, &cache.control, &cache.status, &mut families)
                .unwrap_err()
                .is::<priority::Interrupted>()
        );
        assert!(
            families.is_empty(),
            "pending neighbors must run before source scanning"
        );
        priority::interruptible(cache.gate.clone(), || {
            drop(foreground);
            cache.prefetch_window(vec![first, second.clone()], Some(second));
            assert!(
                refresh(&cache.root, &cache.control, &cache.status, &mut families)
                    .unwrap_err()
                    .is::<priority::Interrupted>()
            );
        });
        assert!(
            families.is_empty(),
            "obsolete scans must not inspect replacement sources"
        );
    }

    #[test]
    fn speculative_publication_wait_cancels_while_another_photo_owns_the_lock() {
        let publication = Mutex::new(());
        let _busy = publication.lock().unwrap();
        let gate = Arc::new(Gate::default());
        priority::interruptible(gate.clone(), || {
            let _foreground = gate.demand(crate::priority::Priority::Viewport);
            assert!(publication_lock(&publication)
                .unwrap_err()
                .is::<priority::Interrupted>());
        });
    }
}
