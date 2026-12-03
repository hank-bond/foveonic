//! Schedules bounded cache writes, read-ahead and eviction behind foreground work.

use super::{
    previews, prune, Command, Control, Identity, Settings, Watched, NAMESPACE, OLD_NAMESPACE,
};
use crate::diagnostics::{self as diag, Category};
use crate::priority::{self, Gate};
use crate::source::Result;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

// Wake often enough to notice folder/policy changes without spinning while idle.
const WORK_POLL_INTERVAL: Duration = Duration::from_millis(100);
// One photo may wait while another photo's selection is being written.
// Extra insertions are disposable.
const PENDING_WRITES: usize = 1;

pub(super) fn start(
    root: PathBuf,
    control: Arc<Mutex<Control>>,
    status: Arc<Watched>,
    gate: Arc<Gate>,
) -> mpsc::SyncSender<Command> {
    let (writer, receiver) = mpsc::sync_channel(PENDING_WRITES);
    let worker = move || {
        // Shared CPU workers also serve foreground loads. Create them before
        // this I/O actor lowers its inherited Linux scheduling priority.
        let _ = crate::decode_pool::shared();
        priority::lower_priority();
        priority::with_context(gate.context(priority::Priority::Speculative), || {
            let mut initialized = false;
            loop {
                let work_ready = {
                    let state = control.lock().unwrap();
                    gate.ready(priority::Priority::Speculative)
                        && state.settings.enabled
                        && state.settings.max_bytes > 0
                        && !state.queue.is_empty()
                };
                // A queued neighborhood needs no idle poll delay between photos.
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
                        if let Some(temporary) = parent.parent() {
                            let _ = fs::remove_dir_all(temporary.join(OLD_NAMESPACE));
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
                    record,
                }) = command
                {
                    let _context = photo_context(&path, generation, "selection-store");
                    let _store =
                        diag::scope_with(Category::Cache, "cache.writer.store", |fields| {
                            fields.str("source", &path.to_string_lossy());
                            fields.u64("generation", generation);
                        });
                    if !clear && settings.active() {
                        status.update(|status| status.writing = true);
                        let current = || {
                            let state = control.lock().unwrap();
                            !state.clear
                                && state.generation == generation
                                && state.settings == settings
                        };
                        let selection = super::selection::prepare(
                            &root, &path, &identity, &record, &settings, &nearby, &current,
                        );
                        photo_outcome(&path, generation, "cache.writer.selection", &selection);
                        match &selection {
                            Ok(()) => {
                                remember(&root, &path, identity, &settings, &control, generation)
                            }
                            Err(error) if !error.is::<priority::Interrupted>() => {
                                control.lock().unwrap().identities.remove(&path);
                            }
                            Err(_) => {}
                        }
                        status.update(|status| status.writing = false);
                    } else {
                        diag::event(Category::Cache, "cache.writer.skipped", |fields| {
                            fields.str("source", &path.to_string_lossy());
                            fields.u64("generation", generation);
                            fields.str("reason", "cleared-or-policy");
                        });
                    }
                }
                if gate.ready(priority::Priority::Speculative) && !clear {
                    loop {
                        priority::checkpoint();
                        let update = {
                            let mut state = control.lock().unwrap();
                            let first = state.recipe_updates.first_key_value();
                            let first = first.map(|(path, recipe)| (path.clone(), recipe.clone()));
                            first.and_then(|(path, recipe)| {
                                let identity = state.identities.get(&path).cloned();
                                if identity.is_none() {
                                    // Without a trusted entry there is no record to update.
                                    state.recipe_updates.remove(&path);
                                }
                                identity.map(|identity| (path, identity, recipe))
                            })
                        };
                        let Some((path, identity, recipe)) = update else {
                            if control.lock().unwrap().recipe_updates.is_empty() {
                                break;
                            }
                            continue;
                        };
                        let _ = super::selection::update_recipe(
                            &root,
                            &identity,
                            Some(recipe.clone()),
                            &settings,
                            &nearby,
                            &|| {
                                let state = control.lock().unwrap();
                                !state.clear && state.generation == generation
                            },
                        );
                        // A newer save stays pending. This one is in the record, or,
                        // if it could not be written, in the sidecar that reading
                        // ahead copies from.
                        let mut state = control.lock().unwrap();
                        if state.recipe_updates.get(&path) == Some(&recipe) {
                            state.recipe_updates.remove(&path);
                        }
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
                    priority::interruptible(gate.clone(), || {
                        prefetch_pass(
                            &root,
                            &control,
                            &status,
                            &prefetch_settings,
                            &nearby,
                            generation,
                        );
                    });
                }
                if maintenance || prefetched {
                    let entries = priority::interruptible(gate.clone(), || {
                        prune(&root, settings.max_bytes, &nearby)
                    });
                    if let Ok(entries) = entries {
                        status.update(|status| {
                            status.entries = entries
                                .iter()
                                .filter(|e| e.0.extension().is_some_and(|s| s == "metadata"))
                                .count();
                            status.bytes = entries.iter().map(|e| e.1).sum();
                        });
                    }
                }
            }
        });
    };
    std::thread::Builder::new()
        .name("disk-cache".into())
        .spawn(worker)
        .expect("create disk cache worker");
    writer
}

/// Read the neighborhood's selection records and embedded previews one photo
/// at a time, in neighborhood order. Nothing is decoded.
fn prefetch_pass(
    root: &Path,
    control: &Mutex<Control>,
    status: &Watched,
    settings: &Settings,
    nearby: &[PathBuf],
    generation: u64,
) {
    while priority::checkpoint_or_cancel().is_ok() {
        let next = {
            let mut current = control.lock().unwrap();
            if current.generation != generation || current.clear {
                break;
            }
            current.queue.pop_front()
        };
        let Some(path) = next else {
            break;
        };
        let _context = photo_context(&path, generation, "selection-prefetch");
        let _photo = diag::scope_with(Category::Cache, "cache.prefetch.photo", |fields| {
            fields.str("source", &path.to_string_lossy());
            fields.u64("generation", generation);
        });
        status.update(|status| status.prefetching.push(path.clone()));
        let current = || {
            let current = control.lock().unwrap();
            current.generation == generation && !current.clear
        };
        let result = prefetch(root, &path, settings, nearby, &current);
        photo_outcome(&path, generation, "cache.prefetch.finished", &result);
        match &result {
            Ok(Some(identity)) => {
                remember(root, &path, identity.clone(), settings, control, generation)
            }
            // A changed or unreadable source must not keep serving its old entry.
            Err(error) if !error.is::<priority::Interrupted>() => {
                control.lock().unwrap().identities.remove(&path);
            }
            _ => {}
        }
        if current()
            && result
                .as_ref()
                .is_err_and(|e| e.is::<priority::Interrupted>())
        {
            // Retry the interrupted photo first once foreground work finishes.
            control.lock().unwrap().queue.push_front(path.clone());
        }
        status.update(|status| status.prefetching.retain(|p| p != &path));
    }
    status.update(|status| status.prefetching.clear());
}

/// Trust this identity for the photo's entry, which was just written or
/// found complete, so selection and previews need not stat the source.
fn remember(
    root: &Path,
    path: &Path,
    identity: Identity,
    settings: &Settings,
    control: &Mutex<Control>,
    generation: u64,
) {
    if !complete_identity(root, &identity, settings) {
        return;
    }
    let mut current = control.lock().unwrap();
    if current.generation == generation && !current.clear {
        current.identities.insert(path.to_owned(), identity);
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
/// The identity of the photo's complete entry, read now or already there.
fn prefetch(
    root: &Path,
    path: &Path,
    settings: &Settings,
    nearby: &[PathBuf],
    current: &impl Fn() -> bool,
) -> Result<Option<Identity>> {
    crate::priority::checkpoint_or_cancel()?;
    if !current() {
        diag::event(Category::Cache, "cache.prefetch.skipped", |fields| {
            fields.str("source", &path.to_string_lossy());
            fields.str("reason", "superseded");
        });
        return Ok(None);
    }
    let identity = Identity::read(path)?;
    if complete_identity(root, &identity, settings) {
        diag::event(Category::Cache, "cache.prefetch.reused", |fields| {
            fields.str("source", &path.to_string_lossy());
        });
        // An editor elsewhere may have changed the sidecar since the entry was written.
        if let Ok(recipe) = super::selection::recorded_recipe(path) {
            let _ =
                super::selection::update_recipe(root, &identity, recipe, settings, nearby, current);
        }
        return Ok(Some(identity));
    }
    let record = crate::render::read_summary(path)?;
    crate::priority::checkpoint_or_cancel()?;
    // Publication checks the source still has the identity read above.
    let selection = super::selection::prepare_assets(path, &identity, &record)?;
    crate::priority::checkpoint_or_cancel()?;
    let _scope = diag::scope_with(Category::Cache, "cache.prefetch.publish", |fields| {
        fields.str("source", &path.to_string_lossy());
    });
    super::selection::publish(root, path, selection, settings, nearby, current)?;
    Ok(Some(identity))
}

fn complete_identity(root: &Path, identity: &Identity, settings: &Settings) -> bool {
    super::selection::read(root, identity, settings).is_ok_and(|s| {
        s.thumbnail.is_none()
            || root
                .join(identity.name())
                .with_extension("preview")
                .is_file()
    })
}
