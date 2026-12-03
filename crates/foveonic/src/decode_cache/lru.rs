//! Applies the shared disk budget while favoring nearby selection records and display previews.

use super::{previews, Identity};
use crate::source::Result;
use std::{
    cmp::Reverse,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) type Entry = (PathBuf, u64, SystemTime);

// Lower priorities survive longer. Prefer a photo's selection record over its preview.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EntryKind {
    Metadata,
    Preview,
}
type Priority = (usize, EntryKind);

/// Whether the entry is gone. Another instance may have removed it first, which
/// is the outcome wanted. One file that cannot be removed must not stop the pass.
fn evict(entry: &Entry, reason: &'static str, budget: u64) -> bool {
    match fs::remove_file(&entry.0) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    crate::diagnostics::event(
        crate::diagnostics::Category::Cache,
        "cache.disk.evicted",
        |fields| {
            fields.str("entry", &entry.0.to_string_lossy());
            fields.str("reason", reason);
            fields.u64("bytes", entry.1);
            fields.u64("budget_bytes", budget);
        },
    );
    true
}

pub(super) fn prune(root: &Path, budget: u64, nearby: &[PathBuf]) -> Result<Vec<Entry>> {
    remove_decoded_samples(root);
    let entries = entries(root)?;
    let remove = evictions(entries, budget, &priorities(root, nearby)?);
    let mut retained = Vec::new();
    for (entry, remove) in remove {
        crate::priority::checkpoint_or_cancel()?;
        // An entry that could not be removed still occupies the disk.
        if !(remove && evict(&entry, "disk_budget", budget)) {
            retained.push(entry);
        }
    }
    Ok(retained)
}

/// Consider the incoming file before evicting anything. A distant insertion must
/// be skipped when fitting it would evict a closer photo. Replacements count once.
pub(super) fn reserve(
    root: &Path,
    destination: &Path,
    bytes: u64,
    budget: u64,
    nearby: &[PathBuf],
) -> Result<bool> {
    if bytes > budget {
        crate::diagnostics::event(
            crate::diagnostics::Category::Cache,
            "cache.disk.admission_rejected",
            |fields| {
                fields.str("entry", &destination.to_string_lossy());
                fields.str("reason", "entry_exceeds_budget");
                fields.u64("bytes", bytes);
                fields.u64("budget_bytes", budget);
            },
        );
        return Ok(false);
    }
    let mut entries = entries(root)?;
    entries.retain(|entry| entry.0 != destination);
    entries.push((destination.to_owned(), bytes, SystemTime::now()));
    let remove = evictions(entries, budget, &priorities(root, nearby)?);
    if remove
        .iter()
        .any(|(entry, evict)| entry.0 == destination && *evict)
    {
        crate::diagnostics::event(
            crate::diagnostics::Category::Cache,
            "cache.disk.admission_rejected",
            |fields| {
                fields.str("entry", &destination.to_string_lossy());
                fields.str("reason", "protect_nearer_photos");
                fields.u64("bytes", bytes);
                fields.u64("budget_bytes", budget);
            },
        );
        return Ok(false);
    }
    // Without every planned removal the new entry would exceed the budget.
    let mut room = true;
    for (entry, remove) in remove {
        crate::priority::checkpoint_or_cancel()?;
        if remove {
            room &= evict(&entry, "disk_admission", budget);
        }
    }
    Ok(room)
}

/// Earlier versions stored decoded sensor samples here. Photos are now always
/// decoded from their originals, so those entries are only removed.
fn remove_decoded_samples(root: &Path) {
    let Ok(listing) = fs::read_dir(root) else {
        return;
    };
    for entry in listing.flatten() {
        if entry.path().extension().is_some_and(|s| s == "decode") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn entries(root: &Path) -> Result<Vec<Entry>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    Ok(fs::read_dir(root)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|s| s == "preview" || s == "metadata")
            {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            Some((path, metadata.len(), metadata.modified().ok()?))
        })
        .collect())
}

fn priorities(root: &Path, nearby: &[PathBuf]) -> Result<HashMap<PathBuf, Priority>> {
    let mut priorities = HashMap::new();
    for (rank, path) in nearby.iter().enumerate() {
        crate::priority::checkpoint_or_cancel()?;
        if let Ok(identity) = Identity::read(path) {
            priorities.insert(
                root.join(identity.name()).with_extension("metadata"),
                (rank, EntryKind::Metadata),
            );
        }
        if let Ok(location) = previews::location(root, path) {
            priorities.insert(location, (rank, EntryKind::Preview));
        }
    }
    Ok(priorities)
}

fn evictions(
    mut entries: Vec<Entry>,
    budget: u64,
    priorities: &HashMap<PathBuf, Priority>,
) -> Vec<(Entry, bool)> {
    // Unrelated entries retain ordinary LRU order. Within the current window,
    // evict distant photos before closer ones, even when those are older.
    entries.sort_by_key(|entry| {
        (
            Reverse(
                priorities
                    .get(&entry.0)
                    .copied()
                    .unwrap_or((usize::MAX, EntryKind::Preview)),
            ),
            entry.2,
        )
    });
    let mut total: u64 = entries.iter().map(|entry| entry.1).sum();
    entries
        .into_iter()
        .map(|entry| {
            let evict = total > budget;
            if evict {
                total -= entry.1;
            }
            (entry, evict)
        })
        .collect()
}

#[cfg(test)]
#[path = "lru_test.rs"]
mod tests;
