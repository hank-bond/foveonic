//! Schedules bounded cache writes and eviction behind foreground work.

use super::{previews, prune, Command, Control, Identity, Settings, Watched, NAMESPACE};
use crate::diagnostics::{self as diag, Category};
use crate::platform::sync::{mpsc, Mutex};
use crate::priority::{self, Gate};
use crate::source::MetadataSummary;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

// Wake often enough to store a preview that waited for foreground work.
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
        crate::platform::thread::lower_priority();
        priority::with_context(gate.context(priority::Priority::Speculative), || {
            remove_earlier_boots(&root);
            loop {
                let command = match receiver.recv_timeout(WORK_POLL_INTERVAL) {
                    Ok(command) => Some(command),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let (settings, clear) = {
                    let mut state = control.lock().unwrap();
                    (state.settings.clone(), std::mem::take(&mut state.clear))
                };
                if clear {
                    let _ = fs::remove_dir_all(&root);
                }
                let maintenance = command.is_some() || clear;
                if let Some(Command::Store {
                    path,
                    identity,
                    record,
                }) = command
                {
                    if clear || !settings.active() {
                        diag::event(Category::Cache, "cache.writer.skipped", |fields| {
                            fields.str("source", &path.to_string_lossy());
                            fields.str("reason", "cleared-or-policy");
                        });
                    } else {
                        store(
                            &root, &path, &identity, &record, &settings, &control, &status,
                        );
                    }
                }
                if gate.ready(priority::Priority::Speculative) && !clear {
                    let preview = control.lock().unwrap().preview.take();
                    if let Some(preview) = preview {
                        let _ = previews::store(&root, preview, &control);
                    }
                }
                if maintenance {
                    let entries =
                        priority::interruptible(gate.clone(), || prune(&root, settings.max_bytes));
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
    crate::platform::thread::Builder::new()
        .name("disk-cache".into())
        .spawn(worker)
        .expect("create disk cache worker");
    writer
}

fn remove_earlier_boots(root: &Path) {
    let Some(parent) = root
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == NAMESPACE))
    else {
        return;
    };
    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten().filter(|e| e.path() != root) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Write an opened photo's record and embedded previews, unless its complete
/// entry is already there, in which case opening it counts as a use.
fn store(
    root: &Path,
    path: &Path,
    identity: &Identity,
    record: &MetadataSummary,
    settings: &Settings,
    control: &Mutex<Control>,
    status: &Watched,
) {
    let _context = diag::enabled().then(|| {
        diag::enter(diag::Context {
            // Background cache jobs have no foreground coordinator TaskId.
            task: 0,
            revision: 0,
            photo: diag::photo_id(path),
            purpose: "selection-store",
            node: None,
        })
    });
    let _store = diag::scope_with(Category::Cache, "cache.writer.store", |fields| {
        fields.str("source", &path.to_string_lossy());
    });
    let entry = root.join(identity.name());
    let preview = entry.with_extension("preview");
    let complete = super::selection::read(root, identity, settings)
        .is_ok_and(|s| s.thumbnail.is_none() || preview.is_file());
    if complete {
        super::mark_used(&entry.with_extension("metadata"));
        super::mark_used(&preview);
        return;
    }
    status.update(|status| status.writing = true);
    let current = || {
        let state = control.lock().unwrap();
        !state.clear && state.settings == *settings
    };
    let result = super::selection::prepare(root, path, identity, record, settings, &current);
    diag::event(Category::Cache, "cache.writer.selection", |fields| {
        fields.str("source", &path.to_string_lossy());
        fields.str(
            "outcome",
            match &result {
                Ok(_) => "completed",
                Err(error) if error.is::<priority::Interrupted>() => "interrupted",
                Err(_) => "failed",
            },
        );
    });
    status.update(|status| status.writing = false);
}
