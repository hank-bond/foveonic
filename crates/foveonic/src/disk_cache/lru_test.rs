//! Checks least-recently-used eviction, prospective insertion, and the shared hard disk budget.

use super::*;
use crate::source::FileIdentity as Identity;
use web_time::{Duration, UNIX_EPOCH};

fn source(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    fs::write(&path, b"original identity").unwrap();
    path
}
fn selection_path(root: &Path, source: &Path) -> PathBuf {
    root.join(Identity::read(source).unwrap().name())
        .with_extension("metadata")
}
fn selection(root: &Path, source: &Path, bytes: usize, age: u64) -> PathBuf {
    entry(selection_path(root, source), bytes, age)
}
fn entry(path: PathBuf, bytes: usize, age: u64) -> PathBuf {
    fs::write(&path, vec![0; bytes]).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(age))
        .unwrap();
    path
}

#[test]
fn eviction_removes_the_least_recently_used_entries_whatever_their_kind() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let oldest = selection(&root, &source(folder.path(), "oldest.x3f"), 6, 1);
    let preview = entry(root.join("photo.preview"), 6, 2);
    let newest = selection(&root, &source(folder.path(), "newest.x3f"), 6, 3);
    let retained = prune(&root, 6).unwrap();
    assert_eq!(retained.len(), 1);
    assert!(!oldest.exists() && !preview.exists());
    assert!(newest.exists());
}

#[test]
fn an_incoming_entry_evicts_older_ones_but_never_itself() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let old = selection(&root, &source(folder.path(), "old.x3f"), 6, 1);
    // A clock set back since this entry was used must not cost the incoming one its place.
    let future = selection(
        &root,
        &source(folder.path(), "future.x3f"),
        6,
        u32::MAX.into(),
    );
    let incoming = selection_path(&root, &source(folder.path(), "incoming.x3f"));
    assert!(reserve(&root, &incoming, 6, 12).unwrap());
    assert!(!old.exists());
    assert!(future.exists());
    assert!(
        !reserve(&root, &incoming, 13, 12).unwrap(),
        "over the whole budget"
    );
    assert!(future.exists());
}

#[test]
fn a_replacement_counts_once() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let entry = selection(&root, &source(folder.path(), "photo.x3f"), 100, 1);
    assert!(reserve(&root, &entry, 100, 100).unwrap());
    assert!(entry.exists());
}

fn directory_bytes(root: &Path) -> u64 {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum()
}

/// A long run of insertions of varied sizes, as browsing many folders makes them.
/// The directory must stay within the budget after every one, and what eviction
/// counts must be what the directory holds.
#[test]
fn many_insertions_keep_the_directory_within_budget_and_match_the_count() {
    const BUDGET: u64 = 1000;
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let mut state = 5_u64;
    let mut admitted = 0;
    for index in 0..60_u64 {
        // A fixed sequence keeps failures reproducible.
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        // Some entries are larger than the whole budget and must be refused.
        let bytes = 50 + (state >> 33) % 1100;
        let photo = source(folder.path(), &format!("{index}.x3f"));
        let incoming = selection_path(&root, &photo);
        if reserve(&root, &incoming, bytes, BUDGET).unwrap() {
            selection(&root, &photo, bytes as usize, index + 1);
            admitted += 1;
        } else {
            assert!(bytes > BUDGET, "only an entry over the budget is refused");
        }
        assert!(directory_bytes(&root) <= BUDGET, "after insertion {index}");
        let counted: u64 = prune(&root, BUDGET).unwrap().iter().map(|e| e.1).sum();
        assert_eq!(counted, directory_bytes(&root), "after insertion {index}");
    }
    assert!(admitted > 30, "the sequence must exercise eviction");
    // A launch with a smaller budget, or none, trims what an earlier one left.
    prune(&root, BUDGET / 4).unwrap();
    assert!(directory_bytes(&root) <= BUDGET / 4);
    assert!(prune(&root, 0).unwrap().is_empty());
    assert_eq!(directory_bytes(&root), 0);
}

#[test]
fn eviction_continues_past_an_entry_it_cannot_remove() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    // An entry that is listed but cannot be removed, and takes room, so the room
    // depends on it leaving. On Unix a directory with an entry's name cannot be
    // removed as a file; it holds a file because an empty directory has length 0
    // on some filesystems (btrfs). Windows reports every directory as length 0,
    // and removes read-only files, but refuses to delete a file held open
    // without delete sharing.
    let stuck = root.join("stuck.metadata");
    #[cfg(not(windows))]
    {
        fs::create_dir(&stuck).unwrap();
        fs::write(stuck.join("content"), b"").unwrap();
    }
    #[cfg(windows)]
    let _held = {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_AND_WRITE: u32 = 0x1 | 0x2;
        fs::write(&stuck, [0u8; 64]).unwrap();
        fs::OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_AND_WRITE)
            .open(&stuck)
            .unwrap()
    };
    assert!(fs::metadata(&stuck).unwrap().len() > 0);
    let older = selection(&root, &source(folder.path(), "older.x3f"), 6, 2);
    let newer = selection(&root, &source(folder.path(), "newer.x3f"), 6, 3);
    let budget = fs::metadata(&stuck).unwrap().len() + 6;
    let retained = prune(&root, budget).unwrap();
    assert!(stuck.exists());
    assert!(
        retained.iter().any(|entry| entry.0 == stuck),
        "it still occupies the disk"
    );
    assert!(
        !older.exists() || !newer.exists(),
        "eviction went on to the next entry"
    );
    // Room that depends on the stuck entry leaving cannot be promised.
    let incoming = selection_path(&root, &source(folder.path(), "next.x3f"));
    assert!(!reserve(&root, &incoming, budget, budget).unwrap());
}
