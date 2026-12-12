//! Checks batch output naming under both conflict policies and the checks an export plan makes before rendering.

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

/// A choice the camera does not offer would fail partway through the render,
/// so planning refuses it, naming the field and camera. The app and the
/// command line both plan before rendering.
#[test]
fn a_choice_the_camera_does_not_offer_is_refused_before_rendering() {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    )
    .calibrated(crate::source::Calibration::offering(
        &["Sunlight", "Shade"],
        &["Standard", "Vivid"],
    ));
    let source = Arc::new(Source {
        origin: Default::default(),
        metadata: Arc::new(metadata),
        pixels: vec![0.; 3].into(),
        storage: crate::source::SourceStorage::InterleavedRgb,
        camf: vec![],
        timings: vec![],
    });
    let folder = tempfile::tempdir().unwrap();
    let output = Output {
        path: folder.path().join("photo.jpg"),
        format: Format::Jpeg,
        encoding: Default::default(),
        tiff_color_space: None,
        conflict: ConflictPolicy::Rename,
        sections: Default::default(),
    };
    let plan = |white_balance: &str| {
        let recipe = Settings::new(white_balance, "Standard");
        Export::plan(&recipe, source.clone(), Path::new("photo.x3f"), &output)
    };
    assert_eq!(
        plan("AutoLSP").err().unwrap().to_string(),
        "white balance AutoLSP is not available on the SIGMA DP2 Merrill"
    );
    plan("Shade").unwrap();
}
