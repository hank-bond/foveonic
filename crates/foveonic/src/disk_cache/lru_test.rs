//! Checks neighborhood retention, prospective insertion, and the shared hard disk budget.

use super::*;
use std::time::{Duration, UNIX_EPOCH};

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
    let path = selection_path(root, source);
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
fn old_nearby_data_survives_newer_unrelated_entries() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let selected = source(folder.path(), "selected.x3f");
    let neighbor = source(folder.path(), "neighbor.x3f");
    let unrelated = source(folder.path(), "unrelated.x3f");
    let selected_entry = selection(&root, &selected, 6, 1);
    let unrelated_entry = selection(&root, &unrelated, 6, 100);
    let incoming = selection_path(&root, &neighbor);
    let nearby = [selected, neighbor];
    assert!(reserve(&root, &incoming, 6, 12, &nearby).unwrap());
    assert!(selected_entry.exists());
    assert!(!unrelated_entry.exists());
    fs::write(&incoming, [0; 6]).unwrap();
    let retained = prune(&root, 12, &nearby).unwrap();
    assert_eq!(retained.len(), 2);
    assert_eq!(retained.iter().map(|e| e.1).sum::<u64>(), 12);
}

#[test]
fn rejected_far_insertion_does_not_evict_any_existing_data() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let selected = source(folder.path(), "selected.x3f");
    let neighbor = source(folder.path(), "neighbor.x3f");
    let far = source(folder.path(), "far.x3f");
    let unrelated = source(folder.path(), "unrelated.x3f");
    let selected_entry = selection(&root, &selected, 6, 1);
    let neighbor_entry = selection(&root, &neighbor, 6, 2);
    let unrelated_entry = selection(&root, &unrelated, 2, 3);
    let incoming = selection_path(&root, &far);
    assert!(!reserve(&root, &incoming, 6, 14, &[selected, neighbor, far]).unwrap());
    assert!(selected_entry.exists());
    assert!(neighbor_entry.exists());
    assert!(unrelated_entry.exists());
    assert!(!incoming.exists());
}

#[test]
fn shared_budget_keeps_a_selection_before_its_preview_and_counts_replacements_once() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let selected = source(folder.path(), "selected.x3f");
    let raw = selection(&root, &selected, 100, 1);
    let preview = previews::location(&root, &selected).unwrap();
    assert!(!reserve(&root, &preview, 10, 100, std::slice::from_ref(&selected)).unwrap());
    assert!(raw.exists());
    fs::remove_file(&raw).unwrap();
    fs::write(&preview, [0; 10]).unwrap();
    assert!(reserve(&root, &raw, 100, 100, std::slice::from_ref(&selected)).unwrap());
    assert!(!preview.exists());
    fs::write(&raw, [0; 100]).unwrap();
    assert!(reserve(&root, &raw, 100, 100, &[selected]).unwrap());
    assert!(raw.exists());
}

#[test]
fn complete_nearby_bundles_take_priority_over_a_distant_one() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let selected = source(folder.path(), "selected.x3f");
    let distant = source(folder.path(), "distant.x3f");
    let record = selection(&root, &selected, 100, 1);
    let preview = previews::location(&root, &selected).unwrap();
    fs::write(&preview, [0; 5]).unwrap();
    let incoming = selection_path(&root, &distant);
    let nearby = [selected, distant];
    assert!(!reserve(&root, &incoming, 100, 105, &nearby).unwrap());
    assert!(record.exists() && preview.exists());
    let retained = prune(&root, 100, &nearby).unwrap();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].0, record);
    assert!(!preview.exists());
}

#[test]
fn smaller_budget_evicts_farther_neighbors_and_selection_changes_release_old_preferences() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("cache");
    fs::create_dir(&root).unwrap();
    let selected = source(folder.path(), "selected.x3f");
    let neighbor = source(folder.path(), "neighbor.x3f");
    let far = source(folder.path(), "far.x3f");
    let selected_entry = selection(&root, &selected, 6, 1);
    let neighbor_entry = selection(&root, &neighbor, 6, 2);
    let far_entry = selection(&root, &far, 6, 3);
    let retained = prune(&root, 12, &[selected, neighbor.clone(), far]).unwrap();
    assert_eq!(retained.len(), 2);
    assert!(selected_entry.exists());
    assert!(neighbor_entry.exists());
    assert!(!far_entry.exists());
    prune(&root, 6, &[neighbor]).unwrap();
    assert!(!selected_entry.exists());
    assert!(neighbor_entry.exists());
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
        if reserve(&root, &incoming, bytes, BUDGET, &[]).unwrap() {
            selection(&root, &photo, bytes as usize, index + 1);
            admitted += 1;
        } else {
            assert!(bytes > BUDGET, "only an entry over the budget is refused");
        }
        assert!(directory_bytes(&root) <= BUDGET, "after insertion {index}");
        let counted: u64 = prune(&root, BUDGET, &[]).unwrap().iter().map(|e| e.1).sum();
        assert_eq!(counted, directory_bytes(&root), "after insertion {index}");
    }
    assert!(admitted > 30, "the sequence must exercise eviction");
    // A launch with a smaller budget, or none, trims what an earlier one left.
    prune(&root, BUDGET / 4, &[]).unwrap();
    assert!(directory_bytes(&root) <= BUDGET / 4);
    assert!(prune(&root, 0, &[]).unwrap().is_empty());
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
    let retained = prune(&root, budget, &[]).unwrap();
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
    assert!(!reserve(&root, &incoming, budget, budget, &[]).unwrap());
}
