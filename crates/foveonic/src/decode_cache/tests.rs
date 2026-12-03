//! Checks selection records, source identity, read-ahead without decoding and LRU eviction.

use super::worker::{entry_state, FamilyCatalog};
use super::*;
use crate::source::{Metadata, SourceStorage};
use std::{
    fs,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[test]
fn background_work_waiting_behind_an_export_gives_up_when_cancelled() {
    let fixture = Fixture::new();
    let cache = Arc::new(Cache::at(fixture.root.join("cancel")));
    let export = cache.priority().demand(crate::priority::Priority::Export);
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let waiting = {
        let (cache, cancelled) = (cache.clone(), cancelled.clone());
        std::thread::spawn(move || {
            cache.background_unless(&|| cancelled.load(Ordering::Acquire), || {
                panic!("work must not start behind the export")
            })
        })
    };
    std::thread::sleep(Duration::from_millis(50));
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

/// Camera metadata holding only the photograph's rectangle, the whole 8 by 6 sensor.
fn active_area_camf() -> Vec<u8> {
    let name = b"ActiveImageArea\0";
    let payload = 20 + name.len();
    let data = payload + 24;
    let mut block = vec![0_u8; data];
    block[..4].copy_from_slice(b"CMbM");
    block[20..payload].copy_from_slice(name);
    for (at, value) in [
        (4, 0x20000),
        (8, data + 16),
        (12, 20),
        (16, payload),
        (payload, crate::source::MatrixEncoding::Uint32 as usize),
        (payload + 4, 1),
        (payload + 8, data),
        (payload + 12, 4),
    ] {
        block[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
    }
    block.extend([0_u32, 0, 7, 5].into_iter().flat_map(u32::to_le_bytes));
    block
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
    fn image(&self) -> Source {
        Source {
            origin: Default::default(),
            metadata: Arc::new({
                let mut metadata = Metadata::synthetic(
                    crate::source::ProcessingFamily::Quattro,
                    [8, 6],
                    [("CAMMODEL".into(), "SIGMA dp0 Quattro".into())].into(),
                )
                .calibrated(crate::source::Calibration {
                    processing_version: Some([3, 1, 2, 0]),
                    matrices: crate::x3f::cached_camera_metadata(&active_area_camf())
                        .unwrap()
                        .0,
                    ..Default::default()
                });
                metadata.record.extent.orientation = 90;
                metadata
            }),
            pixels: (0..72).map(|i| i as f32 - 2048.).collect::<Vec<_>>().into(),
            storage: SourceStorage::PackedRgbBluePhases,
            camf: active_area_camf(),
            timings: vec![],
        }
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
            &self.image().metadata.record,
            &fs::read(&self.source).unwrap(),
            &settings,
            &[],
            &|| true,
        )
        .unwrap();
        {
            let mut control = cache.control.lock().unwrap();
            control.settings = settings;
            control.watched = vec![self.source.clone()];
            control
                .identities
                .insert(self.source.clone(), identity.clone());
        }
        {
            let mut status = cache.status.lock().unwrap();
            status.ready.insert(self.source.clone());
            Arc::make_mut(&mut status.files).insert(self.source.clone(), EntryState::Ready);
        }
        (cache, foreground, identity)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn obsolete_decode_thread_preference_does_not_limit_processing_workers() {
    let legacy: Settings =
        serde_json::from_str(r#"{"enabled":true,"max_bytes":10000000000,"decode_threads":1}"#)
            .unwrap();
    assert_eq!(legacy, Settings::default());
    assert!(serde_json::to_value(legacy)
        .unwrap()
        .get("decode_threads")
        .is_none());
}

#[test]
fn family_toggles_default_per_family_and_ignore_the_retired_booleans() {
    let defaults = Settings::default();
    assert_eq!(
        ProcessingFamily::ALL.map(|family| defaults.caches(family)),
        [false, true, true],
        "Classic, Merrill, Quattro"
    );
    let retired: Settings =
        serde_json::from_str(r#"{"max_bytes":5,"classic":true,"merrill":false,"quattro":true}"#)
            .unwrap();
    assert_eq!(retired.max_bytes, 5);
    assert_eq!(retired.family_choices, defaults.family_choices);
}

#[test]
fn defaults_enable_only_merrill_and_quattro_with_ten_decimal_gigabytes() {
    let settings = Settings::default();
    assert_eq!(settings.max_bytes, 10_000_000_000);
    assert_eq!((settings.prefetch_behind, settings.prefetch_ahead), (3, 7));
    assert!(settings.permits(ProcessingFamily::Merrill));
    assert!(settings.permits(ProcessingFamily::Quattro));
    assert!(!settings.permits(ProcessingFamily::Classic));
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR"]
fn complete_selection_uses_only_local_cache_when_the_original_and_sidecar_are_unavailable() {
    let fixture = Fixture::new();
    let original = PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
        .join("blue-parking-sign.x3f");
    fs::copy(original, &fixture.source).unwrap();
    let recipe = crate::render::Settings::new("Sunlight", "Standard");
    crate::sidecar::save(&fixture.source, &recipe).unwrap();
    let cache = Cache::at(fixture.root.join("cache"));
    cache.configure(Settings::default());
    cache.prefetch_window(vec![fixture.source.clone()], Some(fixture.source.clone()));
    let deadline = Instant::now() + Duration::from_secs(15);
    while !cache.status().ready.contains(&fixture.source) {
        assert!(
            Instant::now() < deadline,
            "complete cache preparation timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let _foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    let selection = cache.selection(&fixture.source).unwrap();
    assert_eq!(selection.settings, Some(recipe.clone()));
    assert!(selection.thumbnail.is_some());
    let preview = cache.preview(&fixture.source).unwrap();
    fs::rename(&fixture.source, fixture.root.join("removed.x3f")).unwrap();
    assert_eq!(
        cache.source_bytes(&fixture.source),
        Some(
            fs::metadata(fixture.root.join("removed.x3f"))
                .unwrap()
                .len()
        )
    );
    fs::rename(
        crate::sidecar::path(&fixture.source),
        fixture.root.join("removed.json"),
    )
    .unwrap();
    assert_eq!(
        cache.metadata_summary(&fixture.source).unwrap(),
        selection.record
    );
    assert_eq!(
        cache.selection(&fixture.source).unwrap().settings,
        Some(recipe)
    );
    assert_eq!(cache.preview(&fixture.source).unwrap().rgb, preview.rgb);
    fs::rename(fixture.root.join("removed.x3f"), &fixture.source).unwrap();
    let source = cache.open(&fixture.source, |_| {}).unwrap();
    assert_eq!(source.metadata.record, selection.record);
    fs::rename(&fixture.source, fixture.root.join("removed.x3f")).unwrap();
    let mut changed = crate::render::Settings::new("Shade", "Vivid");
    changed.exposure = 0.5;
    cache.saved_settings(&fixture.source, &changed);
    assert_eq!(
        cache.selection(&fixture.source).unwrap().settings,
        Some(changed)
    );
    cache.status.lock().unwrap().ready.remove(&fixture.source);
    drop(_foreground);
    cache.writer.send(Command::Maintain).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cache.status().ready.contains(&fixture.source) {
        assert!(
            Instant::now() < deadline,
            "cached selection must survive background refresh while the original is unavailable"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn prepared_bundle_defers_publication_and_rechecks_recipe_policy_and_budget() {
    let fixture = Fixture::new();
    let root = fixture.root.join("prepared");
    let source = fixture.image();
    let original = fs::read(&fixture.source).unwrap();
    let identity = Identity::read(&fixture.source).unwrap();
    let prepare_selection = || {
        super::selection::prepare_assets(
            &fixture.source,
            &identity,
            &source.metadata.record,
            &original,
        )
        .unwrap()
    };
    let selection = prepare_selection();
    assert!(!root.exists(), "CPU preparation must not publish files");
    super::selection::publish(
        &root,
        &fixture.source,
        selection,
        &Settings::default(),
        &[],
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
        &[],
        &|| true
    )
    .is_err());
    assert!(
        !root.exists(),
        "a stale recipe must be rejected before original publication"
    );

    let too_small = Settings {
        max_bytes: original.len() as u64 - 1,
        ..Default::default()
    };
    assert!(super::selection::publish(
        &root,
        &fixture.source,
        prepare_selection(),
        &too_small,
        &[],
        &|| true
    )
    .is_err());
    assert!(!root.exists());

    super::selection::publish(
        &root,
        &fixture.source,
        prepare_selection(),
        &Settings::default(),
        &[],
        &|| true,
    )
    .unwrap();
    let selection = super::selection::read(&root, &identity, &Settings::default()).unwrap();
    assert_eq!(selection.settings, Some(recipe));
}

#[test]
fn sidecar_change_during_publication_rejects_prepared_selection() {
    let fixture = Fixture::new();
    let root = fixture.root.join("cache");
    fs::create_dir_all(&root).unwrap();
    let source = fixture.image();
    let original = fs::read(&fixture.source).unwrap();
    let identity = Identity::read(&fixture.source).unwrap();
    let prepared = super::selection::prepare_assets(
        &fixture.source,
        &identity,
        &source.metadata.record,
        &original,
    )
    .unwrap();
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
        &[],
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
        "stale selection metadata must not make the bundle ready"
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
            record: Box::new(fixture.image().metadata.record.clone()),
            original: fs::read(&fixture.source).unwrap(),
        })
        .unwrap();
    let wait_for = |done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(
                Instant::now() < deadline,
                "background cache work did not settle"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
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
fn folder_readiness_obeys_foreground_priority_identity_and_policy() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    super::selection::prepare(
        &cache.root,
        &fixture.source,
        &Identity::read(&fixture.source).unwrap(),
        &fixture.image().metadata.record,
        &fs::read(&fixture.source).unwrap(),
        &Settings::default(),
        &[],
        &|| true,
    )
    .unwrap();
    let foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    cache.configure(Settings::default());
    cache.prefetch_window(vec![fixture.source.clone()], Some(fixture.source.clone()));
    std::thread::sleep(Duration::from_millis(30));
    assert!(
        cache.status().ready.is_empty(),
        "background scan must yield to foreground work"
    );
    drop(foreground);
    let wait = |done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&|| cache.status().ready.contains(&fixture.source));
    assert!(cache.selection(&fixture.source).is_some());
    let external_recipe = crate::render::Settings::new("Shade", "Vivid");
    crate::sidecar::save(&fixture.source, &external_recipe).unwrap();
    cache.writer.send(Command::Maintain).unwrap();
    wait(&|| {
        cache
            .selection(&fixture.source)
            .is_some_and(|s| s.settings.as_ref() == Some(&external_recipe))
    });
    fs::write(&fixture.source, b"edited original at same location").unwrap();
    cache.writer.send(Command::Maintain).unwrap();
    wait(&|| !cache.status().ready.contains(&fixture.source));
    assert!(cache.selection(&fixture.source).is_none());
    cache.configure(Settings {
        family_choices: [(ProcessingFamily::Quattro, false)].into(),
        ..Settings::default()
    });
    assert!(cache.status().ready.is_empty());
    assert!(
        cache.root.read_dir().unwrap().next().is_some(),
        "disabled families retain disposable entries"
    );
    cache.clear();
    wait(&|| cache.status().entries == 0);
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR and MERRILL_X3F"]
fn original_folder_prefetch_waits_for_foreground_and_skips_disabled_families() {
    let root = PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    let quattro = root.join("dp0-quattro.x3f");
    let merrill = PathBuf::from(std::env::var_os("MERRILL_X3F").unwrap());
    let classic = root.join("sd15.x3f");
    let foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    cache.configure(Settings::default());
    cache.prefetch_window(
        vec![quattro.clone(), merrill.clone(), classic.clone()],
        Some(quattro.clone()),
    );
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(cache.status().entries, 0);
    assert!(!cache.root.exists());
    drop(foreground);
    // The scan learns an uncached file's family from the summary browsing reads.
    cache.metadata_summary(&classic).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while {
        let status = cache.status();
        status.ready.len() < 2 || status.files.get(&classic) != Some(&EntryState::Disabled)
    } {
        assert!(
            Instant::now() < deadline,
            "folder prefetch did not finish: {:?}",
            cache.status()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let status = cache.status();
    assert_eq!(status.files.get(&quattro), Some(&EntryState::Ready));
    assert_eq!(status.files.get(&merrill), Some(&EntryState::Ready));
    assert_eq!(status.files.get(&classic), Some(&EntryState::Disabled));
    assert!(status.ready.contains(&quattro));
    assert!(status.ready.contains(&merrill));
    assert!(!status.ready.contains(&classic));
    for path in [&quattro, &merrill, &classic] {
        assert_eq!(
            crate::source::decodes(path),
            0,
            "reading ahead decodes nothing: {}",
            path.display()
        );
    }
    assert!(cache.status().bytes <= DEFAULT_BUDGET);
}

#[test]
fn prefetch_from_first_photo_follows_browser_order_for_one_window() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    let _foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    let paths = [
        "card/a.x3f",
        "card/DCIM/100SIGMA/a.x3f",
        "card/DCIM/101SIGMA/a.x3f",
    ]
    .map(PathBuf::from)
    .to_vec();
    cache.prefetch_window(paths.clone(), paths.first().cloned());
    let mut state = cache.control.lock().unwrap();
    assert_eq!(
        state.queue.iter().collect::<Vec<_>>(),
        paths.iter().collect::<Vec<_>>()
    );
    assert_eq!(state.queue.pop_front(), Some(paths[0].clone()));
    assert_eq!(
        state.queue.iter().collect::<Vec<_>>(),
        paths[1..].iter().collect::<Vec<_>>()
    );
    assert_eq!(state.watched, paths);
}

#[test]
fn file_status_tracks_queue_ready_eviction_and_architecture_policy() {
    let fixture = Fixture::new();
    let root = fixture.root.join("cache");
    let identity = Identity::read(&fixture.source).unwrap();
    let mut families = FamilyCatalog::from([(
        fixture.source.clone(),
        (identity, ProcessingFamily::Quattro),
    )]);
    let policy = Settings::default();
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &policy,
            true,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Queued
    );
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &policy,
            false,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Uncached
    );
    super::selection::prepare(
        &root,
        &fixture.source,
        &Identity::read(&fixture.source).unwrap(),
        &fixture.image().metadata.record,
        &fs::read(&fixture.source).unwrap(),
        &Settings::default(),
        &[],
        &|| true,
    )
    .unwrap();
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &policy,
            true,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Ready
    );
    let original = root
        .join(Identity::read(&fixture.source).unwrap().name())
        .with_extension("original");
    fs::write(&original, b"truncated").unwrap();
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &policy,
            false,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Ready,
        "only an import reads the original, so it is not part of being ready"
    );
    fs::write(original, fs::read(&fixture.source).unwrap()).unwrap();
    let identity = Identity::read(&fixture.source).unwrap();
    let metadata = root.join(identity.name()).with_extension("metadata");
    let valid = fs::read(&metadata).unwrap();
    fs::write(&metadata, b"corrupt selection").unwrap();
    assert!(super::selection::read(&root, &identity, &policy).is_err());
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &policy,
            false,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Uncached
    );
    fs::write(metadata, valid).unwrap();
    let disabled = Settings {
        family_choices: [(ProcessingFamily::Quattro, false)].into(),
        ..Settings::default()
    };
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &disabled,
            false,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Disabled
    );
    assert!(
        super::selection::update_recipe(
            &root,
            &Identity::read(&fixture.source).unwrap(),
            Some(crate::render::Settings::new("Sunlight", "Standard")),
            &Settings {
                max_bytes: 1,
                ..policy.clone()
            },
            &[],
            &|| true,
        )
        .is_err(),
        "denied recipe writes must not acknowledge persistence"
    );
    prune(&root, 0, &[]).unwrap();
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &policy,
            false,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Uncached
    );
    fs::remove_file(&fixture.source).unwrap();
    assert_eq!(
        entry_state(
            &root,
            &fixture.source,
            &policy,
            false,
            &mut families,
            &HashMap::new(),
        ),
        EntryState::Unavailable
    );
}

#[test]
#[ignore = "requires QUATTRO_X3F"]
fn foreground_open_interrupts_inflight_prefetch_then_resumes_browser_order() {
    let original = PathBuf::from(std::env::var_os("QUATTRO_X3F").unwrap());
    let fixture = Fixture::new();
    let first = fixture.root.join("a.x3f");
    let second = fixture.root.join("b.x3f");
    link_or_copy(&original, &first);
    link_or_copy(&original, &second);
    let cache = Cache::at(fixture.root.join("cache"));
    cache.configure(Settings::default());
    cache.prefetch_window(vec![first.clone(), second.clone()], Some(first.clone()));
    let deadline = Instant::now() + Duration::from_secs(20);
    while !cache.status().prefetching.contains(&first) {
        assert!(Instant::now() < deadline, "prefetch did not start");
        std::thread::sleep(Duration::from_millis(1));
    }
    let cancelling = Instant::now();
    let active = cache.priority().demand(crate::priority::Priority::Viewport);
    while !cache.status().prefetching.is_empty() {
        assert!(
            Instant::now() < deadline,
            "prefetch did not unwind during foreground work"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!(
        "prefetch cancellation acknowledged: {:.1} ms",
        cancelling.elapsed().as_secs_f64() * 1000.
    );
    {
        let state = cache.control.lock().unwrap();
        assert_eq!(
            state.queue.iter().cloned().collect::<Vec<_>>(),
            [first.clone(), second.clone()]
        );
    }
    let began = Instant::now();
    let selected = cache.open(&second, |_| {}).unwrap();
    eprintln!(
        "foreground source open during interrupted prefetch: {:.1} ms",
        began.elapsed().as_secs_f64() * 1000.
    );
    assert!(!cache.gate.ready(crate::priority::Priority::Speculative));
    assert_eq!(crate::source::decodes(&first), 0);
    drop(active);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !cache.status().ready.contains(&first) {
        assert!(
            Instant::now() < deadline,
            "prefetch did not resume: {:?}",
            cache.status()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        crate::source::decodes(&first),
        0,
        "reading ahead decodes nothing"
    );
    assert_eq!(crate::source::decodes(&second), 1);
    drop(selected);
}

#[test]
fn selection_replaces_the_window_without_restarting_a_finished_or_cleared_pass() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    let _foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    cache.configure(Settings::default());
    let files: Vec<_> = (0..40).map(|i| PathBuf::from(format!("{i}.x3f"))).collect();
    cache.prefetch_window(files.clone(), Some(files[10].clone()));
    {
        let mut state = cache.control.lock().unwrap();
        assert_eq!(state.queue.len(), 11);
        assert_eq!(state.queue.front(), Some(&files[10]));
        assert_eq!(state.watched, files);
        state.queue.clear(); // The controller has completed this pass.
    }
    cache.prefetch_window(files.clone(), Some(files[10].clone()));
    assert!(cache.control.lock().unwrap().queue.is_empty());
    cache.prefetch_window(files.clone(), Some(files[20].clone()));
    {
        let state = cache.control.lock().unwrap();
        assert_eq!(state.queue.len(), 11);
        assert_eq!(state.queue.front(), Some(&files[20]));
        assert!(state.queue.iter().all(|p| files[17..=27].contains(p)));
    }
    cache.clear();
    cache.prefetch_window(files.clone(), Some(files[20].clone()));
    assert!(cache.control.lock().unwrap().queue.is_empty());
    cache.prefetch_window(files.clone(), None);
    assert!(cache.control.lock().unwrap().queue.is_empty());
    cache.prefetch_window(files.clone(), Some(files[20].clone()));
    cache.configure(Settings {
        prefetch_behind: 0,
        prefetch_ahead: 1,
        ..Settings::default()
    });
    assert_eq!(
        cache
            .control
            .lock()
            .unwrap()
            .queue
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
        files[20..22]
    );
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

#[test]
fn a_summary_takes_its_extent_from_the_selection_record_while_offline() {
    let fixture = Fixture::new();
    let (cache, _foreground, _identity) = fixture.ready_cache();
    fs::remove_file(&fixture.source).unwrap();
    let extent = cache.metadata_summary(&fixture.source).unwrap().extent;
    assert_eq!(extent.orientation, 90);
    assert_eq!(extent.window, [0, 0, 8, 6]);
    assert_eq!(extent.shown(), [6, 8]);
}

#[test]
fn a_summary_outlives_its_photo_leaving_the_watched_rows() {
    let fixture = Fixture::new();
    let cache = Cache::at(fixture.root.join("cache"));
    let _foreground = cache.priority().demand(crate::priority::Priority::Viewport);
    let hidden = fixture.source.clone();
    let shown = fixture.root.join("other.x3f");
    let record = fixture.image().metadata.record.clone();
    cache.remember_summary(&hidden, Identity::read(&hidden).unwrap(), &record);
    cache.prefetch_window(vec![hidden.clone(), shown.clone()], None);
    // A filter hides the photo, then every row.
    cache.prefetch_window(vec![shown], None);
    cache.prefetch_window(Vec::new(), None);
    assert!(cache
        .control
        .lock()
        .unwrap()
        .summaries
        .contains_key(&hidden));
    // Another folder replaces this one.
    cache.prefetch_window(vec![PathBuf::from("elsewhere/a.x3f")], None);
    assert!(cache.control.lock().unwrap().summaries.is_empty());
}

/// A second path to the same photograph. Hard links cannot cross
/// filesystems, as when the temporary folder is on a separate filesystem under Linux.
fn link_or_copy(original: impl AsRef<std::path::Path>, path: &std::path::Path) {
    if std::fs::hard_link(&original, path).is_err() {
        std::fs::copy(original, path).unwrap();
    }
}
