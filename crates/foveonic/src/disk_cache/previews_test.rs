//! Checks preview recipe invalidation, stale handoffs, bounded persistence, and shared eviction.

use super::super::prune;
use super::*;
use web_time::{Duration, Instant, UNIX_EPOCH};

struct Fixture {
    root: PathBuf,
    source: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "foveonic-preview-cache-test-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("photo.x3f");
        fs::write(&source, b"immutable source identity").unwrap();
        Self { root, source }
    }
    fn write(&self, rendered: bool, color: [u8; 3]) -> PendingPreview {
        let preview = Preview {
            color_space: crate::color_space::TiffColorSpace::AdobeRgb,
            rgb: color.map(|v| u16::from(v) * 257).repeat(16 * 8),
            extent: [16, 8],
            native_extent: [6000, 3000],
            rotation: 90,
        };
        PendingPreview {
            path: self.source.clone(),
            header: PreviewHeader {
                key: Key::read(&self.source).unwrap(),
                family: ProcessingFamily::Quattro,
                extent: preview.extent,
                native_extent: preview.native_extent,
                rotation: preview.rotation,
                color_space: preview.color_space,
                rendered,
                checksum: 0,
            },
            preview,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn preview_reuse_updates_recency_and_keeps_read_only_entries_usable() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.control.lock().unwrap().settings = Settings::default();
    let write = fixture.write(true, [100; 3]);
    let key = write.header.key.clone();
    write_checked(cache.directory(), write, &Settings::default(), &|| true).unwrap();
    let path = key.location(cache.directory());
    let original = fs::read(&path).unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1))
        .unwrap();
    assert!(cache.preview(&fixture.source).is_some());
    assert!(fs::metadata(&path).unwrap().modified().unwrap() > UNIX_EPOCH + Duration::from_secs(1));
    assert_eq!(fs::read(&path).unwrap(), original);

    let permissions = fs::metadata(&path).unwrap().permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    let loaded = cache.preview(&fixture.source);
    fs::set_permissions(&path, permissions).unwrap();
    assert!(loaded.is_some());
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn preview_storage_policy_avoids_unused_handoffs_and_source_access() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [8, 6],
        [("CAMMODEL".into(), "SIGMA dp0 Quattro".into())].into(),
    )
    .calibrated(crate::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        ..Default::default()
    });
    let mut settings = crate::render::Settings::new("Sunlight", "Standard");
    let preview = fixture.write(true, [100; 3]).preview;
    fs::remove_file(&fixture.source).unwrap();
    assert!(!cache.permits_preview_storage(&settings));
    // Disabled storage must not inspect a source just to reject its preview.
    cache
        .save_preview(&fixture.source, &settings, &metadata, preview, None)
        .unwrap();
    cache.control.lock().unwrap().settings = Settings::default();
    assert!(cache.permits_preview_storage(&settings));
    settings.photographic.tone_method = crate::render::PhotographicMethod::Universal;
    settings.photographic.base_response = crate::render::BaseResponse::Natural;
    assert!(!cache.permits_preview_storage(&settings));
    assert!(cache.control.lock().unwrap().preview.is_none());
}

#[test]
fn user_defaults_invalidate_only_unsaved_rendered_previews_and_protect_them_from_late_jpegs() {
    let fixture = Fixture::new();
    let root = fixture.root.join("cache");
    let record = crate::source::MetadataSummary::new(
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
        Default::default(),
    )
    .unwrap();
    let mut defaults = crate::render::RecipeDefaults::default();
    let recipe = crate::render::Settings {
        exposure: 0.5,
        ..Default::default()
    };
    defaults.set(
        ProcessingFamily::Merrill,
        crate::render::EditScope::All,
        &recipe,
    );
    let fingerprint = default_key(&defaults, &record, true).unwrap();
    assert!(fingerprint.is_some());
    assert!(default_key(&defaults, &record, false).unwrap().is_none());
    let mut write = fixture.write(true, [110, 150, 210]);
    write.header.key.default_recipe = fingerprint;
    let key = write.header.key.clone();
    write_checked(&root, write, &Settings::default(), &|| true).unwrap();
    let destination = key.location(&root);
    assert!(read(&destination, &key, &Settings::default()).is_ok());
    let bytes = fs::read(&destination).unwrap();
    write_checked(
        &root,
        fixture.write(false, [10, 20, 30]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    let mut changed = key;
    changed.default_recipe = None;
    assert!(read(&destination, &changed, &Settings::default()).is_err());
    fs::remove_file(&destination).unwrap();
    write_checked(
        &root,
        fixture.write(false, [10, 20, 30]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    changed.default_recipe = Some(vec![1, 2, 3]);
    assert!(read(&destination, &changed, &Settings::default()).is_ok());
}

#[test]
fn preview_storage_retains_sixteen_bit_samples_and_each_declared_gamut() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.control.lock().unwrap().settings = Settings::default();
    for space in crate::color_space::TiffColorSpace::ALL {
        let mut write = fixture.write(true, [0; 3]);
        write.preview.rgb = (0..16 * 8 * 3).map(|v| (v * 131) as u16).collect();
        write.preview.color_space = space;
        write.header.color_space = space;
        let expected = write.preview.clone();
        write_checked(cache.directory(), write, &Settings::default(), &|| true).unwrap();
        let actual = cache.preview(&fixture.source).unwrap();
        assert_eq!(actual.rgb, expected.rgb);
        assert_eq!(actual.color_space, space);
    }
}

#[test]
fn separately_prepared_preview_keeps_container_bytes_and_revalidates_publication() {
    let fixture = Fixture::new();
    let direct = fixture.root.join("direct");
    let deferred = fixture.root.join("deferred");
    let settings = Settings::default();
    let key = Key::read(&fixture.source).unwrap();
    write_checked(
        &direct,
        fixture.write(true, [41, 83, 157]),
        &settings,
        &|| true,
    )
    .unwrap();
    let prepared = crate::decode_pool::cpu(|| prepare(fixture.write(true, [41, 83, 157]))).unwrap();
    assert!(!deferred.exists());
    publish(&deferred, prepared, &settings, &|| true).unwrap();
    assert_eq!(
        fs::read(key.location(&direct)).unwrap(),
        fs::read(key.location(&deferred)).unwrap()
    );

    let cancelled = fixture.root.join("cancelled");
    let prepared = crate::decode_pool::cpu(|| prepare(fixture.write(true, [1, 2, 3]))).unwrap();
    publish(&cancelled, prepared, &settings, &|| false).unwrap();
    assert!(!cancelled.exists());
    let prepared = crate::decode_pool::cpu(|| prepare(fixture.write(true, [1, 2, 3]))).unwrap();
    let too_small = Settings {
        max_bytes: 1,
        ..settings.clone()
    };
    publish(&cancelled, prepared, &too_small, &|| true).unwrap();
    assert!(!cancelled.exists());
    let prepared = crate::decode_pool::cpu(|| prepare(fixture.write(true, [1, 2, 3]))).unwrap();
    sidecar::save(
        &fixture.source,
        &crate::render::Settings {
            exposure: 0.5,
            ..Default::default()
        },
    )
    .unwrap();
    publish(&cancelled, prepared, &settings, &|| true).unwrap();
    assert!(
        !cancelled.exists(),
        "recipe changes must invalidate prepared preview bytes"
    );
}

#[test]
fn preview_reuses_only_the_same_source_and_recipe_and_obeys_policy() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.control.lock().unwrap().settings = Settings::default();
    let key = Key::read(&fixture.source).unwrap();
    write_checked(
        cache.directory(),
        fixture.write(true, [20, 80, 140]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    let preview = cache.preview(&fixture.source).unwrap();
    assert_eq!(preview.extent, [16, 8]);
    assert_eq!(preview.native_extent, [6000, 3000]);
    assert_eq!(preview.rotation, 90);
    assert!(preview.rgb.as_chunks::<3>().0.iter().all(|p| p
        .iter()
        .zip([20 * 257, 80 * 257, 140 * 257])
        .all(|(a, b)| a.abs_diff(b) == 0)));
    cache.control.lock().unwrap().settings.enabled = false;
    assert!(cache.preview(&fixture.source).is_none());
    cache.control.lock().unwrap().settings.enabled = true;
    let other = fixture.root.join("copy.x3f");
    fs::copy(&fixture.source, &other).unwrap();
    assert!(cache.preview(&other).is_none());
    sidecar::save(
        &fixture.source,
        &crate::render::Settings::new("Sunlight", "Standard"),
    )
    .unwrap();
    assert!(cache.preview(&fixture.source).is_none());
    fs::remove_file(sidecar::path(&fixture.source)).unwrap();
    assert!(cache.preview(&fixture.source).is_some());
    let destination = key.location(cache.directory());
    let mut bytes = fs::read(&destination).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&destination, bytes).unwrap();
    assert!(cache.preview(&fixture.source).is_none());
    write_checked(
        cache.directory(),
        fixture.write(true, [30, 90, 150]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    fs::write(&fixture.source, b"changed source").unwrap();
    assert!(cache.preview(&fixture.source).is_none());
}

/// The selection record does not stand in for the sidecar, so a recipe saved
/// by another editor stops an older preview at its next use.
#[test]
fn an_outside_recipe_edit_stops_an_older_preview_beside_a_selection_record() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.control.lock().unwrap().settings = Settings::default();
    write_checked(
        cache.directory(),
        fixture.write(false, [20, 80, 140]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    let record = Metadata::synthetic(
        ProcessingFamily::Quattro,
        [8, 6],
        [("CAMMODEL".into(), "SIGMA dp0 Quattro".into())].into(),
    )
    .record;
    super::super::selection::prepare(
        cache.directory(),
        &fixture.source,
        &Identity::read(&fixture.source).unwrap(),
        &record,
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    assert!(cache.selection(&fixture.source).is_some());
    assert!(cache.preview(&fixture.source).is_some());
    sidecar::save(
        &fixture.source,
        &crate::render::Settings::new("Shade", "Vivid"),
    )
    .unwrap();
    assert!(cache.selection(&fixture.source).is_some());
    assert!(cache.preview(&fixture.source).is_none());
}

#[test]
fn late_embedded_and_stale_recipe_jobs_cannot_replace_rendered_previews() {
    let fixture = Fixture::new();
    let root = fixture.root.join("cache");
    let key = Key::read(&fixture.source).unwrap();
    write_checked(
        &root,
        fixture.write(true, [100, 150, 200]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    let bytes = fs::read(key.location(&root)).unwrap();
    write_checked(
        &root,
        fixture.write(false, [10, 20, 30]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    assert_eq!(fs::read(key.location(&root)).unwrap(), bytes);
    let stale = fixture.write(true, [200, 50, 10]);
    sidecar::save(
        &fixture.source,
        &crate::render::Settings::new("Shade", "Vivid"),
    )
    .unwrap();
    write_checked(&root, stale, &Settings::default(), &|| true).unwrap();
    assert_eq!(fs::read(key.location(&root)).unwrap(), bytes);
}

#[test]
fn previews_share_the_selection_budget_and_clear_policy() {
    let fixture = Fixture::new();
    let root = fixture.root.join("cache");
    write_checked(
        &root,
        fixture.write(true, [100; 3]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    let key = Key::read(&fixture.source).unwrap();
    let bytes = fs::metadata(key.location(&root)).unwrap().len();
    let selection = root.join("old.metadata");
    fs::write(&selection, vec![0; 1000]).unwrap();
    File::options()
        .write(true)
        .open(&selection)
        .unwrap()
        .set_modified(UNIX_EPOCH)
        .unwrap();
    let settings = Settings {
        max_bytes: bytes + 100,
        ..Settings::default()
    };
    write_checked(&root, fixture.write(true, [120; 3]), &settings, &|| true).unwrap();
    assert!(!selection.exists());
    assert!(key.location(&root).exists());
    assert!(
        prune(&root, settings.max_bytes)
            .unwrap()
            .iter()
            .map(|e| e.1)
            .sum::<u64>()
            <= settings.max_bytes
    );
    assert!(prune(&root, 0).unwrap().is_empty());
    assert!(!key.location(&root).exists());
}

#[test]
fn rendered_handoff_rejects_settings_that_are_newer_or_older_than_the_recipe() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.control.lock().unwrap().settings = Settings::default();
    let activity = cache.priority().demand(crate::priority::Priority::Viewport);
    let settings = crate::render::Settings::new("Sunlight", "Standard");
    sidecar::save(&fixture.source, &settings).unwrap();
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [8, 6],
        [
            ("CAMMODEL".into(), "SIGMA dp0 Quattro".into()),
            ("COLORSPACE".into(), "AdobeRGB".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        ..Default::default()
    });
    metadata.record.extent.orientation = 90;
    let mut edited = settings.clone();
    edited.exposure = 1.;
    cache
        .save_preview(
            &fixture.source,
            &edited,
            &metadata,
            fixture.write(true, [100; 3]).preview,
            None,
        )
        .unwrap();
    assert!(cache.control.lock().unwrap().preview.is_none());
    cache
        .save_preview(
            &fixture.source,
            &settings,
            &metadata,
            fixture.write(true, [100; 3]).preview,
            None,
        )
        .unwrap();
    assert!(cache.control.lock().unwrap().preview.take().is_some());
    drop(activity);
    cache
        .save_preview(
            &fixture.source,
            &settings,
            &metadata,
            fixture.write(true, [80, 120, 160]).preview,
            None,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while cache.preview(&fixture.source).is_none() {
        assert!(
            Instant::now() < deadline,
            "asynchronous preview insertion did not complete"
        );
        crate::platform::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        cache
            .preview(&fixture.source)
            .unwrap()
            .rgb
            .as_chunks::<3>()
            .0
            .iter()
            .all(|p| p
                .iter()
                .zip([80 * 257, 120 * 257, 160 * 257])
                .all(|(a, b)| a.abs_diff(b) <= 2)),
        "rendered previews must retain their own declaration without another camera conversion"
    );
    let destination = Key::read(&fixture.source)
        .unwrap()
        .location(cache.directory());
    cache.clear();
    // Clearing is a separate asynchronous job with its own completion deadline.
    let deadline = Instant::now() + Duration::from_secs(5);
    while destination.exists() {
        assert!(
            Instant::now() < deadline,
            "clear retained the preview companion"
        );
        crate::platform::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR and MERRILL_X3F"]
fn original_large_previews_keep_orientation_and_skip_cropped_camera_jpegs() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.control.lock().unwrap().settings = Settings::default();
    let root = PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let merrill = PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
        .join("blue-parking-sign.x3f");
    for (path, family, available) in [
        (
            root.join("dp0-quattro.x3f"),
            ProcessingFamily::Quattro,
            false,
        ),
        (
            root.join("dp2-quattro.x3f"),
            ProcessingFamily::Quattro,
            true,
        ),
        (merrill, ProcessingFamily::Merrill, true),
    ] {
        let thumbnail = crate::preview::read(&path).unwrap();
        embedded(
            cache.directory(),
            &path,
            family,
            &Settings::default(),
            &|| true,
        )
        .unwrap();
        let preview = cache.preview(&path);
        assert_eq!(preview.is_some(), available, "{}", path.display());
        if let Some(preview) = preview {
            assert_eq!(preview.rotation, thumbnail.rotation);
            assert!(preview.extent.iter().all(|n| *n <= MAX_SIDE));
            assert_eq!(preview.extent.into_iter().max(), Some(MAX_SIDE));
            assert_eq!(preview.native_extent, thumbnail.native_extent);
            assert!(read(
                &Key::read(&path).unwrap().location(cache.directory()),
                &Key::read(&path).unwrap(),
                &Settings::default()
            )
            .is_ok_and(|(h, _)| !h.rendered));
        }
    }
}

#[test]
fn calibration_identity_invalidates_rendered_previews_but_keeps_embedded_previews() {
    let fixture = Fixture::new();
    let root = fixture.root.join("cache");
    let mut write = fixture.write(true, [40, 80, 120]);
    write.header.key.calibration = Some("user-one".into());
    let key = write.header.key.clone();
    write_checked(&root, write, &Settings::default(), &|| true).unwrap();
    assert!(read(&key.location(&root), &key, &Settings::default()).is_ok());
    let mut different = key.clone();
    for calibration in [None, Some("user-two".into())] {
        different.calibration = calibration;
        assert!(read(&key.location(&root), &different, &Settings::default()).is_err());
    }
    fs::remove_file(key.location(&root)).unwrap();
    write_checked(
        &root,
        fixture.write(false, [40, 80, 120]),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    assert!(read(&key.location(&root), &key, &Settings::default()).is_ok());
}

#[test]
fn obsolete_processing_previews_are_rejected() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    let write = fixture.write(true, [20, 80, 140]);
    let key = write.header.key.clone();
    write_checked(cache.directory(), write, &Settings::default(), &|| true).unwrap();
    let destination = key.location(cache.directory());
    let current = fs::read(&destination).unwrap();
    for old in [b"FOVPRE11", b"FOVPRE12", b"FOVPRE13"] {
        let mut bytes = current.clone();
        bytes[..old.len()].copy_from_slice(old);
        fs::write(&destination, bytes).unwrap();
        assert!(read(&destination, &key, &Settings::default()).is_err());
    }
    fs::write(&destination, current).unwrap();
    assert!(read(&destination, &key, &Settings::default()).is_ok());
}
