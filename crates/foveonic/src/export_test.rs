//! Checks batch output naming under both conflict policies.

use super::*;

#[test]
fn repeated_processing_uses_free_output_names() {
    let folder = tempfile::tempdir().unwrap();
    let source = Path::new("card/photo.x3f");
    for name in ["photo.dng", "photo-1.dng"] {
        let output = output_path(
            source,
            folder.path(),
            Format::Dng,
            ConflictPolicy::Rename,
            &Reserved::default(),
        )
        .unwrap();
        assert_eq!(output, folder.path().join(name));
        std::fs::write(output, b"existing output").unwrap();
    }
    assert_eq!(
        output_path(
            source,
            folder.path(),
            Format::Tiff,
            ConflictPolicy::Rename,
            &Reserved::default()
        )
        .unwrap(),
        folder.path().join("photo.tiff")
    );
    assert_eq!(
        std::fs::read(folder.path().join("photo.dng")).unwrap(),
        b"existing output"
    );
}

#[test]
fn overwrite_reuses_existing_names_but_never_collides_with_another_photo_in_the_batch() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("photo.dng");
    std::fs::write(&path, b"previous render").unwrap();
    let source = Path::new("folder/photo.x3f");
    assert_eq!(
        output_path(
            source,
            folder.path(),
            Format::Dng,
            ConflictPolicy::Overwrite,
            &Reserved::default()
        )
        .unwrap(),
        path
    );
    let reserved = [&path].into_iter().collect();
    assert_eq!(
        output_path(
            source,
            folder.path(),
            Format::Dng,
            ConflictPolicy::Overwrite,
            &reserved
        )
        .unwrap(),
        folder.path().join("photo-1.dng")
    );
}

#[test]
fn sources_that_differ_only_by_case_get_distinct_names() {
    let folder = tempfile::tempdir().unwrap();
    let first = output_path(
        Path::new("one/IMG.X3F"),
        folder.path(),
        Format::Tiff,
        ConflictPolicy::Overwrite,
        &Reserved::default(),
    )
    .unwrap();
    let second = output_path(
        Path::new("two/img.x3f"),
        folder.path(),
        Format::Tiff,
        ConflictPolicy::Overwrite,
        &[&first].into_iter().collect(),
    )
    .unwrap();
    assert_eq!(first, folder.path().join("IMG.tiff"));
    assert_eq!(second, folder.path().join("img-1.tiff"));
}
