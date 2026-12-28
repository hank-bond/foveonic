//! Checks import copies, compact history, metadata matching, permissions and protected destinations.

use super::*;
use std::time::UNIX_EPOCH;

#[test]
fn copy_preserves_samples_and_mtime_without_touching_source_or_existing_destination() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let input = source.path().join("IMG0001.x3f");
    let output = destination.path().join("IMG0001.x3f");
    fs::write(&input, b"original camera bytes").unwrap();
    let time = UNIX_EPOCH + web_time::Duration::from_secs(123456);
    File::options()
        .write(true)
        .open(&input)
        .unwrap()
        .set_modified(time)
        .unwrap();
    let identity = Identity::read(&input).unwrap();
    copy_original(&input, &output, &identity, ConflictPolicy::Rename).unwrap();
    assert_eq!(fs::read(&output).unwrap(), b"original camera bytes");
    assert_eq!(fs::metadata(&output).unwrap().modified().unwrap(), time);
    assert_eq!(fs::read_dir(source.path()).unwrap().count(), 1);
    assert!(copy_original(&input, &output, &identity, ConflictPolicy::Rename).is_err());
    assert_eq!(fs::read(&output).unwrap(), b"original camera bytes");
    fs::write(&output, b"old imported bytes").unwrap();
    copy_original(&input, &output, &identity, ConflictPolicy::Overwrite).unwrap();
    assert_eq!(fs::read(&output).unwrap(), b"original camera bytes");
    assert_eq!(fs::metadata(&output).unwrap().modified().unwrap(), time);
    fs::write(&input, b"changed").unwrap();
    assert!(copy_original(
        &input,
        &destination.path().join("changed.x3f"),
        &identity,
        ConflictPolicy::Rename
    )
    .is_err());
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
}

#[test]
fn history_retains_one_current_decision_and_recognizes_a_different_mount_path() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let path = source.path().join("IMG0001.x3f");
    fs::write(&path, b"original").unwrap();
    let identity = Identity::read(&path).unwrap();
    let mut history = History::default();
    history.set(Record {
        identity: identity.clone(),
        source: path.display().to_string(),
        disposition: Disposition::Hidden,
    });
    history.save(destination.path()).unwrap();
    let mut history = History::load(destination.path()).unwrap();
    assert!(matches!(
        history.disposition(destination.path(), &identity),
        Some(Disposition::Hidden)
    ));
    let other_mount = tempfile::tempdir().unwrap();
    copy_original(
        &path,
        &other_mount.path().join("IMG0001.x3f"),
        &identity,
        ConflictPolicy::Rename,
    )
    .unwrap();
    assert_eq!(
        Identity::read(&other_mount.path().join("IMG0001.x3f")).unwrap(),
        identity
    );
    let original = PathBuf::from("IMG0001.x3f");
    copy_original(
        &path,
        &destination.path().join(&original),
        &identity,
        ConflictPolicy::Rename,
    )
    .unwrap();
    history.set(Record {
        identity: identity.clone(),
        source: path.display().to_string(),
        disposition: Disposition::Imported {
            original: original.clone(),
        },
    });
    assert_eq!(history.records.len(), 1);
    history.save(destination.path()).unwrap();
    assert!(matches!(
        History::load(destination.path())
            .unwrap()
            .disposition(destination.path(), &identity),
        Some(Disposition::Imported { .. })
    ));
    fs::remove_file(destination.path().join(original)).unwrap();
    assert!(history.disposition(destination.path(), &identity).is_none());
}

#[cfg(any(macos, linux))]
#[test]
fn copies_and_outputs_get_ordinary_permissions_and_replacements_keep_the_old_ones() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let input = source.path().join("IMG0001.x3f");
    fs::write(&input, b"original camera bytes").unwrap();
    let ordinary = mode(&input);
    let identity = Identity::read(&input).unwrap();
    let original = destination.path().join("IMG0001.x3f");
    copy_original(&input, &original, &identity, ConflictPolicy::Rename).unwrap();
    assert_eq!(mode(&original), ordinary);
    let output = destination.path().join("IMG0001.tiff");
    fs::write(&output, b"previous render").unwrap();
    for path in [&original, &output] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o640)).unwrap();
    }
    copy_original(&input, &original, &identity, ConflictPolicy::Overwrite).unwrap();
    crate::files::write_output(&output, ConflictPolicy::Overwrite, |temporary| {
        fs::write(temporary, b"finished render")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(mode(&original), 0o640);
    assert_eq!(mode(&output), 0o640);
}

#[test]
fn replacing_an_import_retires_the_previous_identitys_claim_to_that_path() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first.x3f");
    let second = directory.path().join("second.x3f");
    fs::write(&first, b"first original").unwrap();
    fs::write(&second, b"second original").unwrap();
    let old_identity = Identity::read(&first).unwrap();
    let new_identity = Identity::read(&second).unwrap();
    let original = PathBuf::from("imported.x3f");
    fs::write(directory.path().join(&original), b"second original").unwrap();
    let mut history = History::default();
    for (identity, source) in [
        (old_identity.clone(), first),
        (new_identity.clone(), second),
    ] {
        history.set(Record {
            identity,
            source: source.display().to_string(),
            disposition: Disposition::Imported {
                original: original.clone(),
            },
        });
    }
    assert!(history
        .disposition(directory.path(), &old_identity)
        .is_none());
    assert!(matches!(
        history.disposition(directory.path(), &new_identity),
        Some(Disposition::Imported { .. })
    ));
}

#[test]
fn malformed_history_is_not_replaced_or_interpreted_as_empty() {
    let directory = tempfile::tempdir().unwrap();
    let path = History::path(directory.path());
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(&path, br#"{"version":99,"records":[]}"#).unwrap();
    assert!(History::load(directory.path()).is_err());
    assert_eq!(fs::read(&path).unwrap(), br#"{"version":99,"records":[]}"#);
}
