//! Checks that restored and unsaved edits survive reloading, failures, and shutdown.

use super::*;
use crate::DiscardTextures as _;
use foveonic::source::MetadataSummary;
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
};
use web_time::{Duration, Instant};
static NEXT: AtomicU64 = AtomicU64::new(1);

/// A photo's settings when the user has no default recipe.
fn capture_defaults(summary: MetadataSummary) -> foveonic::source::Result<Recipe> {
    foveonic::render::RecipeDefaults::default()
        .open(None, &summary)
        .map(|(settings, _)| settings)
}

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "foveonic-gui-sidecar-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("foveonic")).unwrap();
        Self(path)
    }
    fn input(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
/// A photo's settings as the editing runtime resolves them.
/// The photo's settings as the editor opens them, with the summary the
/// editor reads first. A file that is no photo has none.
fn load(session: &mut Session, path: &std::path::Path) -> Recipe {
    let record = foveonic::render::read_metadata(path)
        .ok()
        .map(|metadata| metadata.record);
    session.resolve_settings(&[path.to_path_buf()]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        session.receive();
        if let Some(reply) = session.take_resolved(|_| true, |_| record.as_ref()).pop() {
            assert_eq!(reply.path, path);
            return reply.settings;
        }
        assert!(
            Instant::now() < deadline,
            "recipe resolution did not complete"
        );
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
}
fn failure(session: &mut Session) {
    wait(session, "missing visible save failure", |session| {
        session
            .warning()
            .is_some_and(|warning| warning.contains("Edits are not saved"))
    });
}
fn settle_saves(session: &mut Session) {
    wait(session, "saves did not finish", |session| {
        session.unsaved.is_empty()
    });
}
fn wait(session: &mut Session, message: &str, done: impl Fn(&Session) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        session.commit(false);
        session.receive();
        if done(session) {
            return;
        }
        assert!(Instant::now() < deadline, "{message}");
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
}
fn session(enabled: bool) -> Session {
    Session::new(
        egui::Context::default(),
        enabled,
        Arc::new(foveonic::disk_cache::Cache::new()),
    )
}

#[test]
fn pasted_settings_reach_every_photo_and_freeze_independently() {
    let directory = Directory::new();
    let paths: Vec<_> = ["a.x3f", "b.x3f", "c.x3f"]
        .map(|name| directory.input(name))
        .into();
    let mut session = session(true);
    let mut copied = Recipe::new("Shade", "Vivid");
    copied.exposure = 0.7;
    for path in &paths {
        session.apply(path.clone(), copied.clone());
    }
    let frozen = session.requested_settings(&paths[1]).unwrap().clone();
    copied.exposure = 1.4;
    session.apply(paths[0].clone(), copied.clone());
    assert_eq!(load(&mut session, &paths[1]), frozen);
    drop(session);
    assert_eq!(sidecar::load(&paths[0]).unwrap().recipe(), Some(copied));
    for path in &paths[1..] {
        assert_eq!(sidecar::load(path).unwrap().recipe(), Some(frozen.clone()));
    }
}

#[test]
fn an_edit_recorded_after_a_read_finishes_replaces_what_was_read() {
    let directory = Directory::new();
    let a = directory.input("a.x3f");
    sidecar::save(&a, &Recipe::new("Shade", "Vivid")).unwrap();
    let mut session = session(true);
    session.resolve_settings(std::slice::from_ref(&a));
    wait(&mut session, "the read did not finish", |session| {
        !session.resolved.is_empty()
    });
    let mut pasted = Recipe::new("Sunlight", "Standard");
    pasted.exposure = 0.7;
    session.apply(a.clone(), pasted.clone());
    let taken = session.take_resolved(|_| true, |_| None);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].settings, pasted);
}

/// Settings open with the summary the caller has read, which these fake
/// photos' files could not give, so the writer never reads it again.
#[test]
fn read_recipes_open_for_the_summary_the_caller_gives() {
    let directory = Directory::new();
    let [saved_path, fresh_path] = ["saved.x3f", "fresh.x3f"].map(|name| directory.input(name));
    let saved = Recipe {
        exposure: 0.3,
        merrill_noise_method: foveonic::render::MerrillNoiseMethod::MultiscaleRows,
        ..Default::default()
    };
    sidecar::save(&saved_path, &saved).unwrap();
    let properties = [
        ("CAMMODEL".into(), "SIGMA dp2 Quattro".into()),
        ("X3F_ADJUSTMENT_EXPOSURE".into(), "0.75".into()),
    ]
    .into();
    let quattro = MetadataSummary::new(properties, Default::default()).unwrap();
    let mut session = session(true);
    session.resolve_settings(&[saved_path.clone(), fresh_path.clone()]);
    wait(&mut session, "the reads did not finish", |session| {
        session.resolved.len() == 2
    });
    let opened: BTreeMap<_, _> = session
        .take_resolved(|_| true, |_| Some(&quattro))
        .into_iter()
        .map(|resolved| (resolved.path, resolved.settings))
        .collect();
    let defaults = foveonic::render::RecipeDefaults::default();
    assert_eq!(
        opened[&saved_path],
        defaults.open(Some(&saved), &quattro).unwrap().0
    );
    assert_eq!(
        opened[&saved_path].merrill_noise_method,
        foveonic::render::MerrillNoiseMethod::Reference,
        "a Quattro photo does not take a Merrill noise method"
    );
    assert_eq!(
        opened[&fresh_path],
        capture_defaults(quattro.clone()).unwrap()
    );
}

#[test]
fn pasted_import_settings_stay_in_memory_without_source_writes() {
    let directory = Directory::new();
    let a = directory.input("a.x3f");
    let b = directory.input("b.x3f");
    let mut session = session(true);
    session.set_memory_only(true);
    let mut copied = Recipe::new("Shade", "Vivid");
    copied.exposure = 0.7;
    session.apply(a.clone(), copied.clone());
    session.apply(b.clone(), copied.clone());
    assert_eq!(load(&mut session, &b), copied);
    assert_eq!(session.requested_settings(&a), Some(&copied));
    drop(session);
    assert!(!sidecar::path(&a).exists());
    assert!(!sidecar::path(&b).exists());
}

#[test]
fn import_edits_stay_in_memory_and_are_discarded_on_exit() {
    let directory = Directory::new();
    let a = directory.input("a.x3f");
    let saved = Recipe::new("Shade", "Vivid");
    sidecar::save(&a, &saved).unwrap();
    let before = fs::read(sidecar::path(&a)).unwrap();
    let mut session = session(true);
    session.set_memory_only(true);
    let mut edited = load(&mut session, &a);
    edited.exposure = 2.;
    session.apply(a.clone(), edited.clone());
    assert_eq!(load(&mut session, &a), edited);
    session.set_memory_only(false);
    assert_eq!(load(&mut session, &a), saved);
    drop(session);
    assert_eq!(fs::read(sidecar::path(&a)).unwrap(), before);
}

#[test]
fn restore_per_photo_choices_and_do_not_write_just_by_viewing() {
    let directory = Directory::new();
    let a = directory.input("a.x3f");
    let b = directory.input("b.x3f");
    let mut saved = Recipe::new("Shade", "Vivid");
    saved.exposure = 1.5;
    sidecar::save(&a, &saved).unwrap();
    let before = fs::read(sidecar::path(&a)).unwrap();
    let mut session = session(true);
    assert_eq!(load(&mut session, &a), saved);
    assert_eq!(load(&mut session, &b), Recipe::new("", ""));
    drop(session);
    assert_eq!(fs::read(sidecar::path(&a)).unwrap(), before);
    assert!(!sidecar::path(&b).exists());
}

#[test]
fn a_drag_across_photos_writes_each_recipe_once_it_ends() {
    let directory = Directory::new();
    let paths = [directory.input("a.x3f"), directory.input("b.x3f")];
    let mut session = session(true);
    let mut settings = load(&mut session, &paths[0]);
    for step in 1..=100 {
        settings.exposure = step as f32 * 0.01;
        for path in &paths {
            session.apply(path.clone(), settings.clone());
        }
        session.commit(true);
    }
    assert!(session.store.pending.0.lock().unwrap().saves.is_empty());
    for path in &paths {
        assert!(matches!(
            sidecar::load(path).unwrap(),
            sidecar::Saved::Missing
        ));
        assert_eq!(session.requested_settings(path), Some(&settings));
    }
    session.commit(false);
    assert!(session.held.is_empty());
    settle_saves(&mut session);
    for path in &paths {
        assert_eq!(
            sidecar::load(path).unwrap().recipe(),
            Some(settings.clone())
        );
    }
}

#[test]
fn latest_edits_survive_reloading_and_orderly_shutdown() {
    let directory = Directory::new();
    let a = directory.input("a.x3f");
    let b = directory.input("b.x3f");
    let mut session = session(true);
    let mut a_settings = load(&mut session, &a);
    for step in 0..100 {
        a_settings.exposure = step as f32 * 0.01;
        session.apply(a.clone(), a_settings.clone());
    }
    let mut b_settings = load(&mut session, &b);
    b_settings.saturation = 1.7;
    session.apply(b.clone(), b_settings.clone());
    // The reload must see the latest edit while it waits for the drag to end
    // and while its save may still be in flight.
    assert_eq!(load(&mut session, &a), a_settings);
    session.commit(false);
    assert_eq!(load(&mut session, &a), a_settings);
    drop(session);
    assert_eq!(sidecar::load(&a).unwrap().recipe(), Some(a_settings));
    assert_eq!(sidecar::load(&b).unwrap().recipe(), Some(b_settings));
}

#[test]
fn batch_recipes_retain_latest_browse_edits_after_save_and_freeze_independently() {
    let directory = Directory::new();
    let path = directory.input("photo.x3f");
    let mut session = session(true);
    let mut settings = load(&mut session, &path);
    settings.exposure = 0.7;
    session.apply(path.clone(), settings.clone());
    settle_saves(&mut session);
    assert_eq!(session.requested_settings(&path), Some(&settings));
    let frozen = session.requested_settings(&path).unwrap().clone();
    settings.exposure = 1.4;
    session.apply(path.clone(), settings.clone());
    assert_eq!(frozen.exposure, 0.7);
    assert_eq!(session.requested_settings(&path), Some(&settings));
    settle_saves(&mut session);
    session.set_memory_only(false);
    assert!(session.requested_settings(&path).is_none());
}

#[test]
fn a_reopened_batch_keeps_the_live_recipe_after_a_browse_save_finishes() {
    use crate::browser::{Browser, Mark};
    let directory = Directory::new();
    let path = directory.input("photo.x3f");
    fs::write(&path, b"copy only").unwrap();
    let mut recipe = Recipe::new("Sunlight", "Standard");
    recipe.exposure = 0.6;
    sidecar::save(&path, &recipe).unwrap();

    let context = egui::Context::default();
    let cache = Arc::new(foveonic::disk_cache::Cache::new());
    let mut edits = Session::new(context.clone(), true, cache.clone());
    recipe.exposure = 1.7;
    edits.apply(path.clone(), recipe.clone());
    edits.set_memory_only(true);

    // Reopen the same folder for Import and let its scan read the old sidecar.
    let exports = crate::rendering::worker::Exports::disconnected();
    let mut review = crate::import_review::Review::new(exports, cache, context.clone());
    let mut browser = Browser::new(context);
    browser.import_mode = true;
    browser.files = vec![path.clone()];
    browser.reindex_files();
    browser.marks.insert(path.clone(), Mark::Pick);
    let destination = tempfile::tempdir().unwrap();
    review.rescan(&mut browser, Some(destination.path()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !review.ready(&browser, &edits) {
        review.update(&mut browser);
        assert!(Instant::now() < deadline, "batch scan timed out");
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
    settle_saves(&mut edits);
    review.submit(
        Default::default(),
        &browser,
        &edits,
        &crate::processing::Settings {
            copy_only: true,
            ..Default::default()
        },
    );
    while review.smoke_batch_progress().running {
        assert!(Instant::now() < deadline, "copy timed out");
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
    let copied = sidecar::load(&destination.path().join("photo.x3f")).unwrap();
    assert_eq!(copied.recipe().unwrap().exposure, 1.7);
}

#[test]
fn failed_saves_remain_visible_and_can_retry_latest_edits() {
    let directory = Directory::new();
    let input = directory.input("a.x3f");
    let mut session = session(true);
    let mut settings = load(&mut session, &input);
    fs::create_dir(sidecar::path(&input)).unwrap();
    settings.exposure = 1.;
    session.apply(input.clone(), settings.clone());
    failure(&mut session);
    assert!(session.can_retry());
    load(&mut session, &directory.input("b.x3f"));
    assert!(session.warning().is_some());
    fs::remove_dir(sidecar::path(&input)).unwrap();
    assert_eq!(load(&mut session, &input), settings);
    assert!(
        session.warning().is_some(),
        "reloading must not hide an unsaved recipe"
    );
    session.retry();
    drop(session);
    assert_eq!(sidecar::load(&input).unwrap().recipe(), Some(settings));
}

#[test]
fn smoke_sessions_neither_read_nor_write_fixture_recipes() {
    let directory = Directory::new();
    let input = directory.input("a.x3f");
    fs::write(sidecar::path(&input), b"fixture recipe").unwrap();
    let mut session = session(false);
    assert_eq!(load(&mut session, &input), Recipe::new("", ""));
    assert!(session.warning().is_none());
    session.apply(input.clone(), Recipe::new("Sunlight", "Standard"));
    drop(session);
    assert_eq!(fs::read(sidecar::path(&input)).unwrap(), b"fixture recipe");
}

#[test]
fn fresh_capture_defaults_enable_noise_before_rendering() {
    for model in [
        "SIGMA SD9",
        "SIGMA SD14",
        "SIGMA DP2",
        "SIGMA DP1 Merrill",
        "SIGMA DP2 Merrill",
        "SIGMA DP3 Merrill",
        "SIGMA SD1 Merrill",
    ] {
        let fresh = capture_defaults(
            MetadataSummary::new(
                [("CAMMODEL".into(), model.into())].into(),
                Default::default(),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(fresh.reconstruction, Some(Default::default()), "{model}");
    }
}

/// A paste onto photos whose settings have not loaded reaches each through
/// the writer once its summary is read, and each takes what its family
/// offers.
#[test]
#[ignore = "originals"]
fn a_paste_onto_unloaded_photos_gives_each_what_its_family_offers() {
    let directory = Directory::new();
    let merrill = directory.input("merrill.x3f");
    let quattro = directory.input("quattro.x3f");
    link_or_copy(
        foveonic::test_originals().join("blue-parking-sign.x3f"),
        &merrill,
    );
    link_or_copy(foveonic::test_originals().join("dp2-quattro.x3f"), &quattro);
    let mut session = session(true);
    let pasted: foveonic::render::controls::Entries = [
        ("/exposure".into(), serde_json::json!(0.5)),
        (
            "/merrill_noise_method".into(),
            serde_json::json!("multiscale_rows"),
        ),
    ]
    .into();
    session.apply_unloaded(merrill.clone(), pasted.clone());
    session.apply_unloaded(quattro.clone(), pasted);
    wait(&mut session, "the writer applied nothing", |session| {
        !session.applying()
    });
    let (applied, kept) = session.take_applied();
    assert_eq!(applied, [merrill.clone(), quattro.clone()].into());
    assert!(
        kept.iter().all(|(_, skipped)| !skipped.why.reported()),
        "{kept:?}"
    );
    let merrill_settings = load(&mut session, &merrill);
    let quattro_settings = load(&mut session, &quattro);
    assert_eq!(
        (merrill_settings.exposure, quattro_settings.exposure),
        (0.5, 0.5)
    );
    assert_eq!(
        merrill_settings.merrill_noise_method,
        foveonic::render::MerrillNoiseMethod::MultiscaleRows
    );
    assert_eq!(
        quattro_settings.merrill_noise_method,
        foveonic::render::MerrillNoiseMethod::default()
    );
}

/// A saved recipe opens with the controls its photo's family offers, over
/// the camera's defaults, whatever else it holds.
#[test]
#[ignore = "originals"]
fn a_saved_recipe_opens_with_only_its_familys_controls() {
    let directory = Directory::new();
    let path = directory.input("classic.x3f");
    link_or_copy(foveonic::test_originals().join("sd14.x3f"), &path);
    let mut session = session(true);
    let camera = load(&mut session, &path);
    let mut saved = camera.clone();
    saved.exposure = 0.5;
    saved.merrill_noise_method = foveonic::render::MerrillNoiseMethod::MultiscaleRows;
    saved.monochrome_smooth_crisp = Some(0.25);
    sidecar::save(&path, &saved).unwrap();
    let opened = load(&mut session, &path);
    assert_eq!(opened.exposure, 0.5);
    assert_eq!(opened.merrill_noise_method, camera.merrill_noise_method);
    assert_eq!(
        opened.monochrome_smooth_crisp,
        camera.monochrome_smooth_crisp
    );
}

#[test]
#[ignore = "originals"]
fn merrill_capture_defaults_are_not_saved_and_saved_off_stays_off() {
    let directory = Directory::new();
    let path = directory.input("merrill.x3f");
    link_or_copy(
        foveonic::test_originals().join("blue-parking-sign.x3f"),
        &path,
    );
    let mut session = session(true);
    let mut settings = load(&mut session, &path);
    assert!(settings.reconstruction.is_some());
    drop(session);
    assert!(
        !sidecar::path(&path).exists(),
        "viewing must not create a recipe"
    );

    // Merrill stores off as controls with noise and detail disabled.
    let mut session = self::session(true);
    let off = settings.reconstruction.as_mut().unwrap();
    off.noise_enabled = false;
    off.detail_enabled = false;
    let off = settings.reconstruction;
    session.apply(path.clone(), settings);
    drop(session);
    let saved = fs::read(sidecar::path(&path)).unwrap();
    assert_eq!(sidecar::decode(&saved).unwrap().reconstruction, off);

    let mut session = self::session(true);
    assert_eq!(load(&mut session, &path).reconstruction, off);
    drop(session);
    assert_eq!(fs::read(sidecar::path(&path)).unwrap(), saved);
}

#[test]
fn fresh_capture_defaults_follow_the_recorded_adjustments() {
    let properties = [
        ("CAMMODEL".into(), "SIGMA dp2 Quattro".into()),
        ("X3F_ADJUSTMENT_EXPOSURE".into(), "0.75".into()),
        ("X3F_ADJUSTMENT_CONTRAST".into(), "-0.5".into()),
        ("X3F_ADJUSTMENT_SATURATION".into(), "1".into()),
        ("X3F_ADJUSTMENT_SHARPNESS".into(), "-1".into()),
    ]
    .into();
    let fresh =
        capture_defaults(MetadataSummary::new(properties, Default::default()).unwrap()).unwrap();
    assert_eq!(fresh.exposure, 0.75);
    assert_eq!(fresh.tone.contrast, -0.5);
    assert_eq!(fresh.saturation, 1.5);
    assert_eq!(fresh.sharpen_amount, None);
}

#[test]
fn a_recorded_exposure_beyond_the_quattro_range_opens_at_its_limit() {
    let properties = [
        ("CAMMODEL".into(), "SIGMA dp2 Quattro".into()),
        ("X3F_ADJUSTMENT_EXPOSURE".into(), "5".into()),
    ]
    .into();
    let fresh =
        capture_defaults(MetadataSummary::new(properties, Default::default()).unwrap()).unwrap();
    assert_eq!(fresh.exposure, 4.);
}

#[test]
fn neutral_saved_recipe_is_not_reinitialized_from_capture() {
    let directory = Directory::new();
    let path = directory.input("neutral.x3f");
    let saved = Recipe::default();
    sidecar::save(&path, &saved).unwrap();
    let mut session = session(true);
    assert_eq!(load(&mut session, &path), saved);
}

#[test]
fn fresh_monochrome_marks_select_monochrome_saved_tones() {
    let settings = capture_defaults(
        foveonic::source::MetadataSummary::new(
            [
                ("CAMMODEL".into(), "SIGMA sd Quattro".into()),
                ("X3F_MARK_BITS".into(), "2".into()),
                ("X3F_ADJUSTMENT_EXPOSURE".into(), "0.75".into()),
                ("X3F_ADJUSTMENT_MONO_EXPOSURE".into(), "-0.5".into()),
            ]
            .into(),
            Default::default(),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(settings.is_monochrome());
    assert_eq!(settings.exposure, -0.5);
}

#[test]
fn fresh_capture_defaults_read_the_recorded_mixture() {
    let fresh = capture_defaults(
        foveonic::source::MetadataSummary::new(
            [
                ("CAMMODEL".into(), "SIGMA sd Quattro".into()),
                ("X3F_ADJUSTMENT_MONO_MIX_RED".into(), "10813".into()),
                ("X3F_ADJUSTMENT_MONO_MIX_GREEN".into(), "10813".into()),
                ("X3F_ADJUSTMENT_MONO_MIX_BLUE".into(), "11142".into()),
            ]
            .into(),
            Default::default(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        fresh.monochrome.mix,
        [10813. / 32768., 10813. / 32768., 11142. / 32768.]
    );
}

#[test]
fn editing_subset_resolution_replaces_old_reads_and_keeps_import_edits_in_memory() {
    let directory = Directory::new();
    let a = directory.input("a.x3f");
    let b = directory.input("b.x3f");
    let mut saved = Recipe::new("Sunlight", "Standard");
    saved.exposure = 0.3;
    sidecar::save(&a, &saved).unwrap();
    sidecar::save(&b, &saved).unwrap();
    let mut session = Session::new(
        egui::Context::default(),
        true,
        Arc::new(foveonic::disk_cache::Cache::new()),
    );
    session.resolve_settings(std::slice::from_ref(&a));
    session.resolve_settings(std::slice::from_ref(&b));
    let deadline = Instant::now() + Duration::from_secs(5);
    let resolved = loop {
        session.receive();
        let replies = session.take_resolved(|_| true, |_| None);
        if !replies.is_empty() {
            break replies;
        }
        assert!(Instant::now() < deadline);
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].path, b);
    assert_eq!(resolved[0].settings, saved);
    session.set_memory_only(true);
    let mut edited = saved.clone();
    edited.exposure = 1.7;
    session.apply(b.clone(), edited.clone());
    session.resolve_settings(std::slice::from_ref(&b));
    let resolved = session.take_resolved(|_| true, |_| None);
    assert_eq!(resolved[0].settings, edited);
    drop(session);
    assert_eq!(sidecar::load(&b).unwrap().recipe(), Some(saved));
}

#[test]
fn malformed_recipes_open_with_defaults_and_a_warning_until_the_next_edit_replaces_them() {
    let directory = Directory::new();
    for (name, bytes) in [
        ("broken.x3f", b"broken recipe".as_slice()),
        (
            "future.x3f",
            b"{\"format\":\"foveonic-editing\",\"version\":2}".as_slice(),
        ),
    ] {
        let input = directory.input(name);
        fs::write(sidecar::path(&input), bytes).unwrap();
        let mut session = session(true);
        assert_eq!(load(&mut session, &input), Recipe::new("", ""), "{name}");
        assert!(
            session
                .warning()
                .is_some_and(|warning| warning.contains("opened with defaults")),
            "{name}"
        );
        let edited = Recipe::new("Shade", "Vivid");
        session.apply(input.clone(), edited.clone());
        settle_saves(&mut session);
        assert!(session.warning().is_none(), "{name}: the edit replaced it");
        drop(session);
        assert_eq!(
            sidecar::load(&input).unwrap().recipe(),
            Some(edited),
            "{name}"
        );
    }
}

#[cfg(any(macos, linux))]
#[test]
fn a_recipe_that_cannot_be_read_opens_with_defaults_and_is_not_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let directory = Directory::new();
    let input = directory.input("a.x3f");
    let saved = Recipe::new("Shade", "Vivid");
    sidecar::save(&input, &saved).unwrap();
    let recipe = sidecar::path(&input);
    fs::set_permissions(&recipe, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&recipe).is_ok() {
        return; // Permissions do not restrict this user, such as root.
    }
    let mut session = session(true);
    assert_eq!(load(&mut session, &input), Recipe::new("", ""));
    assert!(session.warning().is_some());
    session.apply(input.clone(), Recipe::new("Sunlight", "Standard"));
    failure(&mut session);
    drop(session);
    fs::set_permissions(&recipe, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(sidecar::load(&input).unwrap().recipe(), Some(saved));
}

#[test]
fn files_wait_only_while_a_button_is_held_in_a_focused_window() {
    let ctx = egui::Context::default();
    let at = egui::pos2(10., 10.);
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let frame = |focused, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            focused,
            events,
            ..Default::default()
        };
        let _ = ctx.run_pass(input, |_| {}).discard_textures();
        ctx.input(edit_in_progress)
    };
    assert!(!frame(true, vec![egui::Event::PointerMoved(at)]));
    assert!(frame(true, vec![button(true)]), "pressed");
    assert!(frame(true, vec![]), "still held on a later frame");
    assert!(!frame(false, vec![]), "held, but the window lost focus");
    assert!(frame(true, vec![]), "focus returned mid-drag");
    assert!(!frame(true, vec![button(false)]), "released");
}

/// A second path to the same photograph. Hard links cannot cross
/// filesystems, as when the temporary folder is on a separate filesystem under Linux.
fn link_or_copy(original: impl AsRef<std::path::Path>, path: &std::path::Path) {
    if std::fs::hard_link(&original, path).is_err() {
        std::fs::copy(original, path).unwrap();
    }
}
