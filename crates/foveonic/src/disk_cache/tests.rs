//! Checks selection records, source identity checked at use, and LRU eviction.

use super::*;
use crate::source::{Metadata, MetadataSummary};
use std::{fs, sync::atomic::Ordering};
use web_time::{Duration, Instant};

#[test]
fn background_work_waiting_behind_an_export_gives_up_when_cancelled() {
    let fixture = Fixture::new();
    let cache = Arc::new(Cache::at(fixture.root.join("cancel")));
    let export = cache.priority().demand(crate::priority::Priority::Export);
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let waiting = {
        let (cache, cancelled) = (cache.clone(), cancelled.clone());
        crate::platform::thread::spawn(move || {
            cache.background_unless(&|| cancelled.load(Ordering::Acquire), || {
                panic!("work must not start behind the export")
            })
        })
    };
    crate::platform::thread::sleep(Duration::from_millis(50));
    cancelled.store(true, Ordering::Release);
    assert!(waiting.join().unwrap().is_none());
    drop(export);
}

#[test]
fn speculative_executor_never_waits_for_foreground_on_its_own_thread() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("speculation"));
    let foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    assert!(cache
        .priority()
        .speculate(|_| panic!("foreground must win"))
        .is_none());
    drop(foreground);
    assert_eq!(
        cache.priority().speculate(|cancel| {
            assert!(!cancel());
            let foreground = cache.priority().demand(crate::priority::Priority::Viewport);
            assert!(cancel());
            drop(foreground);
            assert!(
                cancel(),
                "completed foreground work still interrupts the attempt"
            );
            7
        }),
        Some(7)
    );
    assert_eq!(cache.priority().speculate(|cancel| !cancel()), Some(true));
}

#[test]
fn diagnostic_namespace_is_confined_to_temporary_cache_storage() {
    let root = PathBuf::from("temporary-cache");
    assert_eq!(diagnostic_root(root.clone(), None).unwrap(), root);
    assert_eq!(
        diagnostic_root(root.clone(), Some(std::ffi::OsStr::new("scenario-123"))).unwrap(),
        root.join("diagnostics/scenario-123")
    );
    for invalid in [
        "",
        ".",
        "..",
        "../other",
        "/absolute",
        "folder/name",
        "with space",
    ] {
        assert!(diagnostic_root(root.clone(), Some(std::ffi::OsStr::new(invalid))).is_err());
    }
}

struct Fixture {
    root: PathBuf,
    source: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "foveonic-cache-test-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("photo.x3f");
        fs::write(&source, b"identity fixture").unwrap();
        Self { root, source }
    }
    /// A capture summary turned a quarter, as cached records hold them.
    fn record(&self) -> MetadataSummary {
        let mut record = Metadata::synthetic(
            crate::source::ProcessingFamily::Quattro,
            [8, 6],
            [("CAMMODEL".into(), "SIGMA dp0 Quattro".into())].into(),
        )
        .record;
        record.extent.orientation = 90;
        record
    }
    fn ready_cache(&self) -> (Cache, crate::priority::Demand, Identity) {
        let cache = Cache::at(self.root.join("cache"));
        let foreground = cache.priority().demand(crate::priority::Priority::Viewport);
        let identity = Identity::read(&self.source).unwrap();
        let settings = Settings::default();
        super::selection::prepare(
            &cache.root,
            &self.source,
            &identity,
            &self.record(),
            &settings,
            &|| true,
        )
        .unwrap();
        cache.control.lock().unwrap().settings = settings;
        (cache, foreground, identity)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn obsolete_decode_thread_and_read_ahead_preferences_still_load() {
    let legacy: Settings = serde_json::from_str(
        r#"{"enabled":true,"max_bytes":10000000000,"decode_threads":1,"prefetch_behind":2,"prefetch_ahead":5}"#,
    )
    .unwrap();
    assert_eq!(legacy, Settings::default());
    let saved = serde_json::to_value(legacy).unwrap();
    for retired in ["decode_threads", "prefetch_behind", "prefetch_ahead"] {
        assert!(saved.get(retired).is_none(), "{retired}");
    }
}

#[test]
fn defaults_cache_every_family_with_ten_decimal_gigabytes_and_ignore_family_switches() {
    let settings = Settings::default();
    assert_eq!(settings.max_bytes, 10_000_000_000);
    assert!(settings.active());
    let retired: Settings = serde_json::from_str(
        r#"{"max_bytes":5,"family_choices":{"Classic":false},"classic":false}"#,
    )
    .unwrap();
    assert_eq!(retired.max_bytes, 5);
    assert!(serde_json::to_value(retired)
        .unwrap()
        .get("family_choices")
        .is_none());
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn an_opened_photo_entry_serves_after_an_identity_check_and_stops_when_the_original_goes() {
    let fixture = Fixture::new();
    let original = PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
        .join("blue-parking-sign.x3f");
    fs::copy(original, &fixture.source).unwrap();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.configure(Settings::default());
    crate::source::watch_decodes(std::slice::from_ref(&fixture.source));
    let source = cache.open(&fixture.source, |_| {}).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while cache.selection(&fixture.source).is_none() {
        assert!(Instant::now() < deadline, "opening wrote no entry");
        crate::platform::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(crate::source::decodes(&fixture.source), Some(1));
    let _foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    let selection = cache.selection(&fixture.source).unwrap();
    assert_eq!(selection.record, source.metadata.record);
    assert!(selection.thumbnail.is_some());
    assert!(cache.preview(&fixture.source).is_some());
    assert_eq!(
        cache.metadata_summary(&fixture.source).unwrap(),
        selection.record
    );
    assert_eq!(crate::source::decodes(&fixture.source), Some(1));
    fs::rename(&fixture.source, fixture.root.join("removed.x3f")).unwrap();
    assert!(cache.selection(&fixture.source).is_none());
    assert!(cache.preview(&fixture.source).is_none());
    assert!(cache.source_origin(&fixture.source).is_none());
}

#[test]
fn a_prepared_selection_defers_publication_and_rechecks_recipe_policy_and_budget() {
    let fixture = Fixture::new();
    let root = fixture.root.join("prepared");
    let record = fixture.record();
    let identity = Identity::read(&fixture.source).unwrap();
    let prepare_selection =
        || super::selection::prepare_assets(&fixture.source, &identity, &record).unwrap();
    let selection = prepare_selection();
    assert!(!root.exists(), "CPU preparation must not publish files");
    super::selection::publish(
        &root,
        &fixture.source,
        selection,
        &Settings::default(),
        &|| false,
    )
    .unwrap();
    assert!(
        !root.exists(),
        "cancelled or over-budget preparation must not publish"
    );

    let stale = prepare_selection();
    let recipe = crate::render::Settings {
        exposure: 0.5,
        ..Default::default()
    };
    crate::sidecar::save(&fixture.source, &recipe).unwrap();
    assert!(super::selection::publish(
        &root,
        &fixture.source,
        stale,
        &Settings::default(),
        &|| true
    )
    .is_err());
    assert!(
        !root.exists(),
        "a stale recipe must be rejected before publication"
    );

    // No record fits in one byte.
    let too_small = Settings {
        max_bytes: 1,
        ..Default::default()
    };
    assert!(super::selection::publish(
        &root,
        &fixture.source,
        prepare_selection(),
        &too_small,
        &|| true
    )
    .is_err());
    assert!(!root.exists());

    super::selection::publish(
        &root,
        &fixture.source,
        prepare_selection(),
        &Settings::default(),
        &|| true,
    )
    .unwrap();
    assert!(super::selection::read(&root, &identity, &Settings::default()).is_ok());
}

#[test]
fn sidecar_change_during_publication_rejects_prepared_selection() {
    let fixture = Fixture::new();
    let root = fixture.root.join("cache");
    fs::create_dir_all(&root).unwrap();
    let record = fixture.record();
    let identity = Identity::read(&fixture.source).unwrap();
    let prepared = super::selection::prepare_assets(&fixture.source, &identity, &record).unwrap();
    let changed = std::cell::Cell::new(false);
    let updated = crate::render::Settings {
        exposure: 0.75,
        ..Default::default()
    };
    let current = || {
        let writing = fs::read_dir(&root).unwrap().flatten().any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "writing")
        });
        if writing && !changed.replace(true) {
            crate::sidecar::save(&fixture.source, &updated).unwrap();
        }
        true
    };
    assert!(super::selection::publish(
        &root,
        &fixture.source,
        prepared,
        &Settings::default(),
        &current
    )
    .is_err());
    assert!(
        changed.get(),
        "the sidecar must change while a companion file is being written"
    );
    assert!(
        !root
            .join(identity.name())
            .with_extension("metadata")
            .exists(),
        "a stale selection record must not be published"
    );
}

#[test]
fn background_writes_obey_budget_changes_disable_and_clear() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.configure(Settings::default());
    let identity = Identity::read(&fixture.source).unwrap();
    let path = cache.root.join(identity.name()).with_extension("metadata");
    cache
        .writer
        .send(Command::Store {
            path: fixture.source.clone(),
            identity,
            record: Box::new(fixture.record()),
        })
        .unwrap();
    let wait_for = |done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(
                Instant::now() < deadline,
                "background cache work did not settle"
            );
            crate::platform::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait_for(&|| path.exists());
    cache.configure(Settings {
        enabled: false,
        ..Settings::default()
    });
    assert!(
        cache.open(&fixture.source, |_| {}).is_err(),
        "disabled cache must attempt original decoding"
    );
    assert!(path.exists());
    cache.configure(Settings {
        max_bytes: 0,
        ..Settings::default()
    });
    wait_for(&|| !path.exists() && cache.status().bytes == 0);
    fs::create_dir_all(&cache.root).unwrap();
    fs::write(&path, b"disposable entry").unwrap();
    cache.clear();
    wait_for(&|| !path.exists());
}

#[test]
fn an_opened_photo_entry_is_written_once_foreground_work_finishes() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.configure(Settings::default());
    let foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    cache
        .writer
        .send(Command::Store {
            path: fixture.source.clone(),
            identity: Identity::read(&fixture.source).unwrap(),
            record: Box::new(fixture.record()),
        })
        .unwrap();
    crate::platform::thread::sleep(Duration::from_millis(50));
    assert!(
        cache.selection(&fixture.source).is_none(),
        "cache writes wait for foreground work"
    );
    drop(foreground);
    let deadline = Instant::now() + Duration::from_secs(5);
    while cache.selection(&fixture.source).is_none() {
        assert!(Instant::now() < deadline, "the entry was not written");
        crate::platform::thread::sleep(Duration::from_millis(5));
    }
}

/// No list of trusted photos: any photo's entry serves once its original's
/// identity is read again and matches, and each check updates the identity
/// the display compares its images with.
#[test]
fn an_entry_serves_only_while_its_original_keeps_the_identity_it_was_written_under() {
    let fixture = Fixture::new();
    let (cache, _foreground, identity) = fixture.ready_cache();
    assert!(cache.source_origin(&fixture.source).is_none());
    assert!(cache.selection(&fixture.source).is_some());
    let origin = |identity: Identity| Some(crate::source::SourceOrigin::File(identity));
    assert_eq!(cache.source_origin(&fixture.source), origin(identity));
    fs::write(&fixture.source, b"a different original at the same path").unwrap();
    assert!(cache.selection(&fixture.source).is_none());
    assert!(
        cache.metadata_summary(&fixture.source).is_err(),
        "the old record must not stand in for a replaced original"
    );
    let replaced = Identity::read(&fixture.source).unwrap();
    assert_eq!(cache.source_origin(&fixture.source), origin(replaced));
    fs::remove_file(&fixture.source).unwrap();
    assert!(cache.selection(&fixture.source).is_none());
    assert!(cache.source_origin(&fixture.source).is_none());
}

pub(crate) fn small_x3f_with_exif() -> Vec<u8> {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [8, 6],
        [
            ("CAMMODEL".into(), "SIGMA dp0 Quattro".into()),
            ("ISO".into(), "400".into()),
        ]
        .into(),
    );
    let exif = crate::capture_metadata::Capture::new(&metadata)
        .payload(
            [8, 6],
            crate::capture_metadata::ExifOutput::Embedded(crate::color_space::TiffColorSpace::Srgb),
        )
        .unwrap();
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend(((exif.len() + 8) as u16).to_be_bytes());
    jpeg.extend(b"Exif\0\0");
    jpeg.extend(exif);
    let mut image = vec![0; 28];
    image[..4].copy_from_slice(b"SECi");
    image[8..12].copy_from_slice(&2_u32.to_le_bytes());
    image[12..16].copy_from_slice(&18_u32.to_le_bytes());
    image[16..20].copy_from_slice(&8_u32.to_le_bytes());
    image[20..24].copy_from_slice(&6_u32.to_le_bytes());
    image.extend(jpeg);
    let units: Vec<u16> = "CAMMODEL\0SIGMA dp0 Quattro\0".encode_utf16().collect();
    let mut prop = vec![0; 32];
    prop[..4].copy_from_slice(b"SECp");
    prop[4..8].copy_from_slice(&0x20000_u32.to_le_bytes());
    prop[8..12].copy_from_slice(&1_u32.to_le_bytes());
    prop[20..24].copy_from_slice(&(units.len() as u32).to_le_bytes());
    prop[28..32].copy_from_slice(&9_u32.to_le_bytes());
    prop.extend(units.into_iter().flat_map(u16::to_le_bytes));
    let mut file = vec![0_u8; 52];
    file[..4].copy_from_slice(b"FOVb");
    file[4..8].copy_from_slice(&0x20003_u32.to_le_bytes());
    let image_offset = file.len();
    file.extend(&image);
    let prop_offset = file.len();
    file.extend(&prop);
    let directory = file.len();
    file.extend(b"SECd");
    file.extend(0x20000_u32.to_le_bytes());
    file.extend(2_u32.to_le_bytes());
    for (offset, size, kind) in [
        (image_offset, image.len(), *b"IMAG"),
        (prop_offset, prop.len(), *b"PROP"),
    ] {
        file.extend((offset as u32).to_le_bytes());
        file.extend((size as u32).to_le_bytes());
        file.extend(kind);
    }
    file.extend((directory as u32).to_le_bytes());
    file
}

#[test]
fn a_malformed_recipe_is_never_recorded_in_a_cached_selection() {
    let fixture = Fixture::new();
    let recorded = || super::selection::recorded_recipe(&fixture.source);
    assert_eq!(
        recorded().unwrap(),
        None,
        "a missing recipe records defaults"
    );
    fs::create_dir_all(crate::sidecar::path(&fixture.source).parent().unwrap()).unwrap();
    fs::write(crate::sidecar::path(&fixture.source), b"malformed").unwrap();
    assert!(recorded().is_err(), "readers must find and report it");
}

/// The synthetic original cannot be parsed, so a summary can only come from the record.
#[test]
fn a_summary_takes_its_extent_from_the_selection_record() {
    let fixture = Fixture::new();
    let (cache, _foreground, _identity) = fixture.ready_cache();
    let extent = cache.metadata_summary(&fixture.source).unwrap().extent;
    assert_eq!(extent.orientation, 90);
    assert_eq!(extent.window, [0, 0, 8, 6]);
    assert_eq!(extent.shown(), [6, 8]);
}

/// Summaries and identities last while their folder is open, and go when
/// another folder opens, even one without photos.
#[test]
fn a_summary_and_identity_last_while_their_folder_is_open() {
    let fixture = Fixture::new();
    let (cache, _foreground, _identity) = fixture.ready_cache();
    let photo = fixture.source.clone();
    cache.folder_opened(|path| path == photo);
    cache.metadata_summary(&photo).unwrap();
    assert!(cache.source_origin(&photo).is_some());
    cache.folder_opened(|path| path == photo);
    assert!(cache.control.lock().unwrap().summaries.contains_key(&photo));
    assert!(cache.source_origin(&photo).is_some());
    cache.folder_opened(|_| false);
    assert!(cache.control.lock().unwrap().summaries.is_empty());
    assert!(cache.source_origin(&photo).is_none());
}

#[test]
fn startup_removes_the_cache_folders_of_earlier_boots() {
    let temporary = tempfile::tempdir().unwrap();
    let stale_boot = temporary.path().join(NAMESPACE).join("stale-boot");
    fs::create_dir_all(&stale_boot).unwrap();
    let _cache = Cache::at(temporary.path().join(NAMESPACE).join("boot"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while stale_boot.exists() {
        assert!(
            Instant::now() < deadline,
            "earlier boots' cache folders remain"
        );
        crate::platform::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn opening_a_replaced_photo_reports_its_new_identity() {
    let fixture = Fixture::new();
    let (cache, _foreground, _identity) = fixture.ready_cache();
    assert!(cache.selection(&fixture.source).is_some());
    fs::write(&fixture.source, b"a different original at the same path").unwrap();
    // The synthetic original cannot decode, but its identity is read first.
    assert!(cache.open(&fixture.source, |_| {}).is_err());
    assert_eq!(
        cache.source_origin(&fixture.source),
        Some(crate::source::SourceOrigin::File(
            Identity::read(&fixture.source).unwrap()
        ))
    );
    assert!(cache.selection(&fixture.source).is_none());
}

#[test]
fn a_browsed_record_outlives_an_unused_one_under_eviction() {
    let fixture = Fixture::new();
    let (cache, _foreground, browsed) = fixture.ready_cache();
    let other = fixture.root.join("other.x3f");
    fs::write(&other, b"another identity fixture").unwrap();
    let unused = Identity::read(&other).unwrap();
    let record = fixture.record();
    let settings = Settings::default();
    super::selection::prepare(&cache.root, &other, &unused, &record, &settings, &|| true).unwrap();
    let entry = |identity: &Identity| cache.root.join(identity.name()).with_extension("metadata");
    // The browsed record is the older one until it is used.
    for (identity, age) in [(&browsed, 1), (&unused, 2)] {
        File::options()
            .write(true)
            .open(entry(identity))
            .unwrap()
            .set_modified(web_time::UNIX_EPOCH + Duration::from_secs(age))
            .unwrap();
    }
    assert!(cache.selection(&fixture.source).is_some());
    let room_for_one = fs::metadata(entry(&browsed)).unwrap().len();
    prune(&cache.root, room_for_one).unwrap();
    assert!(entry(&browsed).exists());
    assert!(!entry(&unused).exists());
}

#[test]
fn saved_settings_cannot_enable_a_cache_without_a_temporary_directory() {
    let saved: Settings = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
    assert!(saved.active_where(true));
    assert!(!saved.active_where(false));
}
