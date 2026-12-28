//! Checks batch naming, source protection and publication failures.

use super::*;
use std::fs;

#[test]
fn output_failure_and_collision_leave_no_partial_output() {
    let destination = tempfile::tempdir().unwrap();
    let path = destination.path().join("image.dng");
    assert!(write_output(&path, ConflictPolicy::Rename, |temporary| {
        fs::write(temporary, b"partial")?;
        Err("failed render".into())
    })
    .is_err());
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 0);
    write_output(&path, ConflictPolicy::Rename, |temporary| {
        fs::write(temporary, b"complete")?;
        Ok(())
    })
    .unwrap();
    assert!(write_output(&path, ConflictPolicy::Rename, |temporary| {
        fs::write(temporary, b"replacement")?;
        Ok(())
    })
    .is_err());
    assert_eq!(fs::read(path).unwrap(), b"complete");
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
}

#[test]
fn publication_reports_preserve_os_causes_and_the_first_failure_boundary() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("photo.tiff");
    fs::write(&destination, b"previous complete image").unwrap();
    let error = write_output(&destination, ConflictPolicy::Overwrite, |temporary| {
        fs::write(temporary, b"partial image")?;
        Err(std::io::Error::from_raw_os_error(5).into())
    })
    .unwrap_err();
    let report = &error
        .downcast_ref::<crate::support::ReportedError>()
        .unwrap()
        .report;
    assert_eq!(report.operation.component.as_deref(), Some("output"));
    assert_eq!(report.operation.phase.as_deref(), Some("encode-output"));
    assert_eq!(
        report.operation.destination.as_deref(),
        destination.to_str()
    );
    assert!(report.causes.iter().any(|cause| cause.os_code == Some(5)));
    assert!(!report.backtrace.is_empty());
    let first = report.clone();
    let outer = crate::support::reported_error("test.export", error, Default::default());
    let outer = &outer
        .downcast_ref::<crate::support::ReportedError>()
        .unwrap()
        .report;
    assert!(std::sync::Arc::ptr_eq(&first, outer));
    assert_eq!(fs::read(&destination).unwrap(), b"previous complete image");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);

    let error = write_output(&destination, ConflictPolicy::Overwrite, |_| Ok(())).unwrap_err();
    let report = &error
        .downcast_ref::<crate::support::ReportedError>()
        .unwrap()
        .report;
    assert_eq!(report.operation.phase.as_deref(), Some("sync-output"));
    assert!(report
        .causes
        .iter()
        .any(|cause| cause.io_kind.as_deref() == Some("NotFound")));
    assert_eq!(fs::read(&destination).unwrap(), b"previous complete image");
}

#[test]
fn overwrite_publishes_only_complete_outputs_and_preserves_the_previous_file_on_failure() {
    let destination = tempfile::tempdir().unwrap();
    let path = destination.path().join("image.dng");
    fs::write(&path, b"previous render").unwrap();
    assert!(write_output(&path, ConflictPolicy::Overwrite, |temporary| {
        fs::write(temporary, b"incomplete render")?;
        Err("render failed".into())
    })
    .is_err());
    assert_eq!(fs::read(&path).unwrap(), b"previous render");
    write_output(&path, ConflictPolicy::Overwrite, |temporary| {
        fs::write(temporary, b"finished render")?;
        assert_eq!(fs::read(&path)?, b"previous render");
        Ok(())
    })
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"finished render");
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
}

#[test]
fn overwrite_reuses_old_outputs_but_never_a_source_or_another_plan() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let first = PathBuf::from("a/roll.01.X3F");
    let second = PathBuf::from("b/ROLL.01.x3f");
    let previous = folder.path().join("roll.01.tiff");
    fs::write(&previous, b"old render")?;
    let mut batch = Reservations::new([&first, &second])?;
    assert!(batch.exact(&first).is_err());
    let mut plan = |source: &Path| {
        batch.plan(
            source,
            folder.path(),
            Some(Format::Tiff),
            None,
            ConflictPolicy::Overwrite,
            Ok,
        )
    };
    assert_eq!(plan(&first)?.output.unwrap().0, previous);
    assert_eq!(
        plan(&second)?.output.unwrap().0,
        folder.path().join("ROLL.01-1.tiff")
    );
    Ok(())
}

#[test]
fn import_uses_one_suffix_and_a_failed_plan_leaves_every_name_free() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let destination = folder.path();
    let originals = destination.join("x3f");
    fs::create_dir(&originals)?;
    fs::write(destination.join("image.tiff"), b"old render")?;
    crate::sidecar::save(
        &originals.join("image-1.x3f"),
        &crate::render::Recipe::default(),
    )?;
    let source = PathBuf::from("card/image.x3f");
    let mut batch = Reservations::new([&source])?;
    let mut plan = |accept| {
        batch.plan(
            &source,
            destination,
            Some(Format::Tiff),
            Some(&originals),
            ConflictPolicy::Rename,
            |files| {
                if accept {
                    Ok(files)
                } else {
                    Err("bad recipe".into())
                }
            },
        )
    };
    assert!(plan(false).is_err());
    let files = plan(true)?;
    let copy = files.copy.unwrap();
    assert_eq!(copy.original, originals.join("image-2.x3f"));
    assert_eq!(copy.sidecar, crate::sidecar::path(&copy.original));
    assert_eq!(files.output.unwrap().0, destination.join("image-2.tiff"));
    let next = batch.plan(
        &source,
        destination,
        None,
        Some(&originals),
        ConflictPolicy::Rename,
        Ok,
    )?;
    assert_eq!(next.copy.unwrap().original, originals.join("image.x3f"));
    let retry = batch.plan(
        &source,
        destination,
        Some(Format::Tiff),
        Some(&originals),
        ConflictPolicy::Rename,
        Ok,
    )?;
    assert_eq!(retry.copy.unwrap().original, originals.join("image-3.x3f"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_output_folders_cannot_replace_originals_or_their_sidecars() -> Result<()> {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir()?;
    let source = root.path().join("card");
    fs::create_dir(&source)?;
    let photo = source.join("image.x3f");
    fs::write(&photo, b"original")?;
    crate::sidecar::save(&photo, &crate::render::Recipe::default())?;
    let link = root.path().join("link");
    symlink(&source, &link)?;
    let mut batch = Reservations::new([&photo])?;
    assert!(batch.exact(&link.join("image.x3f")).is_err());
    let export = root.path().join("out");
    let originals = export.join("x3f");
    fs::create_dir_all(&originals)?;
    symlink(source.join("foveonic"), originals.join("foveonic"))?;
    let files = batch.plan(
        Path::new("other/image.x3f"),
        &export,
        Some(Format::Tiff),
        Some(&originals),
        ConflictPolicy::Overwrite,
        Ok,
    )?;
    assert_eq!(files.copy.unwrap().original, originals.join("image-1.x3f"));
    assert_eq!(files.output.unwrap().0, export.join("image-1.tiff"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_import_cannot_create_edits_for_an_unpicked_photo_through_a_link() -> Result<()> {
    let root = tempfile::tempdir()?;
    let source = root.path().join("card");
    let destination = root.path().join("out");
    fs::create_dir_all(source.join("foveonic"))?;
    fs::create_dir(&destination)?;
    std::os::unix::fs::symlink(source.join("foveonic"), destination.join("foveonic"))?;
    let unpicked = source.join("same.x3f");
    fs::write(&unpicked, b"original")?;
    let mut batch = Reservations::new([&unpicked])?;
    let files = batch.plan(
        Path::new("other/same.x3f"),
        &destination,
        None,
        Some(&destination),
        ConflictPolicy::Overwrite,
        Ok,
    )?;
    assert_eq!(files.copy.unwrap().original, destination.join("same-1.x3f"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_explicit_output_cannot_replace_a_linked_input() -> Result<()> {
    let root = tempfile::tempdir()?;
    let original = root.path().join("photo.x3f");
    let link = root.path().join("link.x3f");
    fs::write(&original, b"original")?;
    std::os::unix::fs::symlink(&original, &link)?;
    let mut batch = Reservations::new([&link])?;
    assert!(batch.exact(&original).is_err());
    assert!(batch.exact(&link).is_err());
    Ok(())
}

#[test]
fn reserving_sources_does_not_require_a_writable_sidecar_area() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let source = folder.path().join("photo.x3f");
    fs::write(&source, b"original")?;
    fs::write(folder.path().join("foveonic"), b"unrelated file")?;
    let mut batch = Reservations::new([&source])?;
    assert!(batch.exact(&source).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_missing_link_target_cannot_be_assumed_to_be_an_independent_folder() -> Result<()> {
    let root = tempfile::tempdir()?;
    let link = root.path().join("link");
    std::os::unix::fs::symlink(root.path().join("missing"), &link)?;
    assert!(resolve_folder(&link.join("edits")).is_err());
    Ok(())
}
