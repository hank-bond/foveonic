//! Applies the shared disk budget to selection records and display previews in least-recently-used order.

use crate::source::Result;
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) type Entry = (PathBuf, u64, SystemTime);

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

pub(super) fn prune(root: &Path, budget: u64) -> Result<Vec<Entry>> {
    let remove = evictions(entries(root)?, budget);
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

/// Make room for the incoming file, evicting older entries but never the
/// incoming one. Replacements count once.
pub(super) fn reserve(root: &Path, destination: &Path, bytes: u64, budget: u64) -> Result<bool> {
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
    // Last, so it is never evicted, whatever the clock says of the others.
    entries.push((destination.to_owned(), bytes, SystemTime::now()));
    let remove = evictions(entries, budget);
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

/// The cache's entries, least recently used first.
fn entries(root: &Path) -> Result<Vec<Entry>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<Entry> = fs::read_dir(root)?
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
        .collect();
    entries.sort_by_key(|entry| entry.2);
    Ok(entries)
}

/// Evict from the front until the rest fit the budget.
fn evictions(entries: Vec<Entry>, budget: u64) -> Vec<(Entry, bool)> {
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
