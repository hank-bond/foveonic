//! Checks frozen Browse selection processing and destination-scoped import completion receipts.

use crate::DiscardTextures as _;
use foveonic::priority::Priority;
#[test]
fn unpicking_disables_process_unless_a_hidden_decision_has_changed() {
    let mut browser = Browser::new(egui::Context::default());
    browser.import_mode = true;
    let path = PathBuf::from("card/photo.x3f");
    browser.files = vec![path.clone()];
    browser.reindex_files();
    browser.refresh_filter();
    assert!(!has_import_work(&browser));

    browser.marks.insert(path.clone(), Mark::Pick);
    browser.refresh_filter();
    assert!(has_import_work(&browser));
    browser.marks.insert(path.clone(), Mark::Unmarked);
    browser.refresh_filter();
    assert!(
        !has_import_work(&browser),
        "unchecking leaves no import or decision to save"
    );

    browser.marks.insert(path.clone(), Mark::Hidden);
    browser.refresh_filter();
    assert!(has_import_work(&browser));
    assert_eq!(hidden_change(&browser, &path, Mark::Hidden), Some(true));
    browser.recorded_marks.insert(path.clone(), Mark::Hidden);
    assert!(
        !has_import_work(&browser),
        "unchanged hidden history is not pending work"
    );
    browser.marks.insert(path.clone(), Mark::Unmarked);
    assert!(
        has_import_work(&browser),
        "restoring a saved hidden decision needs saving"
    );
    assert_eq!(hidden_change(&browser, &path, Mark::Unmarked), Some(false));
    browser.recorded_marks.insert(path.clone(), Mark::Imported);
    assert!(
        !has_import_work(&browser),
        "restoring eligibility must retain import provenance"
    );
}

#[test]
fn saved_hidden_choices_stop_being_pending_without_erasing_later_picks() {
    let mut browser = Browser::new(egui::Context::default());
    let path = PathBuf::from("card/photo.x3f");
    browser.files = vec![path.clone()];
    browser.reindex_files();
    browser.marks.insert(path.clone(), Mark::Hidden);
    acknowledge_decisions(&mut browser, vec![(path.clone(), true)]);
    browser.refresh_filter();
    assert!(!has_import_work(&browser));
    browser.marks.insert(path.clone(), Mark::Unmarked);
    acknowledge_decisions(&mut browser, vec![(path.clone(), false)]);
    assert!(!has_import_work(&browser));
    browser.marks.insert(path.clone(), Mark::Pick);
    acknowledge_decisions(&mut browser, vec![(path.clone(), true)]);
    browser.refresh_filter();
    assert!(has_import_work(&browser));
    assert_eq!(browser.mark(&path), Mark::Pick);
}

#[test]
#[ignore = "gpu"]
fn destination_probe_tracks_disconnect_reconnect_and_changed_paths_off_thread() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("destination");
    let context = eframe::egui::Context::default();
    let cache = std::sync::Arc::new(foveonic::disk_cache::Cache::new());
    let exports = crate::rendering::worker::Exports::disconnected();
    let mut review = super::Review::new(exports, cache, context.clone());
    let wait = |review: &mut super::Review, path: &std::path::Path, unavailable| {
        let deadline = web_time::Instant::now() + std::time::Duration::from_secs(5);
        while review.destination_unavailable(&context, Some(path)) != unavailable {
            assert!(
                web_time::Instant::now() < deadline,
                "destination probe did not settle"
            );
            foveonic::platform::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    wait(&mut review, &path, true);
    std::fs::create_dir(&path).unwrap();
    wait(&mut review, &path, false);
    std::fs::remove_dir(&path).unwrap();
    wait(&mut review, &path, true);
    assert!(!review.destination_unavailable(&context, Some(directory.path())));
    assert!(!review.destination_unavailable(&context, None));
}

use super::*;
use std::fs;
use std::time::Duration;
use web_time::Instant;

// Files already handled for a destination hide almost as soon as the folder lists.
const HIDE_LATENCY: Duration = Duration::from_millis(250);

#[test]
#[ignore = "gpu"]
fn import_history_hides_files_while_rendering_holds_settings_back() {
    use foveonic::importing::{Disposition, History, Identity, Record};
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let paths: Vec<_> = ["handled.x3f", "new.x3f"]
        .into_iter()
        .map(|name| {
            let path = source.path().join(name);
            // Hiding needs filesystem metadata only; the saved recipe avoids decoding.
            fs::write(&path, b"camera bytes").unwrap();
            foveonic::sidecar::save(&path, &foveonic::render::Recipe::new("Shade", "Vivid"))
                .unwrap();
            path
        })
        .collect();
    let mut history = History::default();
    history.set(Record {
        identity: Identity::read(&paths[0]).unwrap(),
        source: paths[0].display().to_string(),
        disposition: Disposition::Hidden,
    });
    history.save(destination.path()).unwrap();
    let context = egui::Context::default();
    let cache = Arc::new(Cache::new());
    let exports = crate::rendering::worker::Exports::disconnected();
    let mut review = Review::new(exports, cache.clone(), context.clone());
    let mut browser = Browser::new(context);
    browser.import_mode = true;
    browser.files = paths.clone();
    browser.reindex_files();
    let rendering = cache.priority().demand(Priority::Viewport);
    review.rescan(&mut browser, Some(destination.path()));
    let deadline = Instant::now() + HIDE_LATENCY;
    while browser.recorded_marks.get(&paths[0]) != Some(&Mark::Hidden) {
        review.update(&mut browser);
        assert!(Instant::now() < deadline, "hiding waited for rendering");
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
    assert!(!browser.recorded_marks.contains_key(&paths[1]));
    foveonic::platform::thread::sleep(Duration::from_millis(100));
    review.update(&mut browser);
    assert!(review.scanning, "settings must yield to rendering");
    drop(rendering);
    let deadline = Instant::now() + Duration::from_secs(5);
    while review.scanning {
        review.update(&mut browser);
        assert!(Instant::now() < deadline, "settings did not finish");
        foveonic::platform::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(review.sources.len(), 2);
}

#[test]
#[ignore = "gpu"]
fn a_new_destination_hides_files_while_an_earlier_scan_waits_for_rendering() {
    use foveonic::importing::{Disposition, History, Identity, Record};
    let source = tempfile::tempdir().unwrap();
    let path = source.path().join("photo.x3f");
    fs::write(&path, b"camera bytes").unwrap();
    foveonic::sidecar::save(&path, &foveonic::render::Recipe::new("Shade", "Vivid")).unwrap();
    let handled = tempfile::tempdir().unwrap();
    let mut history = History::default();
    history.set(Record {
        identity: Identity::read(&path).unwrap(),
        source: path.display().to_string(),
        disposition: Disposition::Hidden,
    });
    history.save(handled.path()).unwrap();
    let fresh = tempfile::tempdir().unwrap();
    let context = egui::Context::default();
    let cache = Arc::new(Cache::new());
    let exports = crate::rendering::worker::Exports::disconnected();
    let mut review = Review::new(exports, cache.clone(), context.clone());
    let mut browser = Browser::new(context);
    browser.import_mode = true;
    browser.files = vec![path.clone()];
    browser.reindex_files();
    let _rendering = cache.priority().demand(Priority::Viewport);
    review.rescan(&mut browser, Some(fresh.path()));
    foveonic::platform::thread::sleep(Duration::from_millis(50));
    review.rescan(&mut browser, Some(handled.path()));
    let deadline = Instant::now() + HIDE_LATENCY;
    while browser.recorded_marks.get(&path) != Some(&Mark::Hidden) {
        review.update(&mut browser);
        assert!(
            Instant::now() < deadline,
            "hiding waited for an earlier scan"
        );
        foveonic::platform::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
#[ignore = "originals"]
fn process_waits_only_for_edits_to_batch_photos() {
    let directory = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let a = directory.path().join("a.x3f");
    let b = directory.path().join("b.x3f");
    let fixture = foveonic::test_originals().join("blue-parking-sign.x3f");
    link_or_copy(&fixture, &a);
    link_or_copy(&fixture, &b);
    for import in [false, true] {
        let context = egui::Context::default();
        let cache = Arc::new(Cache::new());
        let exports = crate::rendering::worker::Exports::disconnected();
        let mut review = Review::new(exports, cache.clone(), context.clone());
        let sidecars = sidecars::Session::new(context.clone(), false, cache);
        let mut browser = Browser::new(context);
        browser.import_mode = import;
        browser.files = vec![a.clone(), b.clone()];
        browser.reindex_files();
        review.rescan(&mut browser, Some(destination.path()));
        let mut editor = crate::multi_edit_runtime::TestEditor {
            photos: Default::default(),
            session: sidecars,
        };
        editor.paste_exposure(&a, 0.5);
        let sidecars = editor.session;
        // Do not receive the paste reply until we have checked both selections.
        for target in [&a, &b] {
            if import {
                browser.marks.clear();
                browser.marks.insert(target.clone(), Mark::Pick);
                browser.refresh_filter();
            } else {
                review.prepare_browse(&browser, Some(target));
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            while review.scanning {
                review.update(&mut browser);
                assert!(Instant::now() < deadline, "batch scan timed out");
                foveonic::platform::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                review.ready(&browser, &sidecars),
                target == &b,
                "import={import} target={target:?}"
            );
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn browse_processes_all_highlights_with_frozen_per_photo_edits_and_conflict_policy() {
    use crate::preferences::Organizer;
    use foveonic::{
        export,
        files::ConflictPolicy,
        importing::Identity,
        output::Format,
        render::{Engine, ProcessingSections, Recipe, RenderParameters, TiffColorSpace},
        shared_settings::{Library, RecipeSource},
    };
    let directory = tempfile::tempdir().unwrap();
    let fixture = foveonic::test_originals().join("blue-parking-sign.x3f");
    let paths: Vec<_> = ["first", "second"]
        .into_iter()
        .map(|folder| {
            let folder = directory.path().join(folder);
            fs::create_dir(&folder).unwrap();
            let path = folder.join("photo.x3f");
            link_or_copy(&fixture, &path);
            path
        })
        .collect();
    let mut recipes: Vec<_> = [0.1, 0.6]
        .into_iter()
        .map(|exposure| {
            let mut settings = Recipe::new("Sunlight", "Standard");
            settings.exposure = exposure;
            settings.saturation = 0.;
            settings
        })
        .collect();
    for (path, recipe) in paths.iter().zip(&recipes) {
        foveonic::sidecar::save(path, recipe).unwrap();
    }
    let identities: Vec<_> = paths.iter().map(|p| Identity::read(p).unwrap()).collect();
    let destination = directory.path().join("outputs");
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("photo.tiff"), b"old render").unwrap();
    let context = egui::Context::default();
    let engine = Engine::new().unwrap();
    let render = crate::rendering::worker::Worker::new(
        engine.executor(foveonic::priority::Priority::Viewport),
        context.clone(),
    );
    let cache = render.cache.clone();
    cache.configure(Default::default());
    let mut review = Review::new(render.exports(), cache.clone(), context.clone());
    let mut browser = Browser::new(context.clone());
    browser.files = paths.clone();
    browser.reindex_files();
    let mut input = egui::RawInput {
        events: vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
        ..Default::default()
    };
    let mut browser_actions = Vec::new();
    for invocation in crate::shortcuts::capture(
        &context,
        &mut input,
        crate::shortcuts::Availability {
            browser: true,
            import: browser.import_mode,
            settings: false,
            viewport_hovered: false,
            framing_active: false,
        },
    ) {
        if let crate::shortcuts::Action::Browser(action) = invocation.action {
            browser_actions.push((action, invocation.modifiers));
        }
    }
    browser.set_actions(browser_actions);
    let _ = context
        .run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                browser.organizer(ui, Some(&paths[0]), Organizer::Icons);
            });
        })
        .discard_textures();
    assert_eq!(browser.processing_selection(Some(&paths[0])), paths);
    review.rescan(&mut browser, Some(&destination));
    review.prepare_browse(&browser, Some(&paths[0]));
    let deadline = Instant::now() + Duration::from_secs(15);
    while review.scanning {
        review.update(&mut browser);
        assert!(Instant::now() < deadline, "selected recipes did not load");
        foveonic::platform::thread::sleep(Duration::from_millis(5));
    }
    let metadata = Arc::new(foveonic::render::read_metadata(&paths[0]).unwrap());
    let photos = crate::multi_edit_runtime::Runtime::rendered([(
        paths[0].clone(),
        recipes[0].clone(),
        recipes[0].clone(),
        Some(metadata),
    )]);
    let mut editor = crate::multi_edit_runtime::TestEditor {
        photos,
        session: sidecars::Session::new(context.clone(), true, cache.clone()),
    };
    recipes[0].exposure = 1.2;
    assert!(editor
        .paste_exposure(&paths[0], recipes[0].exposure)
        .render_changed());
    assert!(!editor.session.applying());
    let sections = ProcessingSections {
        saturation: false,
        ..Default::default()
    };
    let mut options = processing::Settings {
        tiff_sections: sections,
        format: Format::Tiff,
        tiff_color_space: Some(TiffColorSpace::AdobeRgb),
        ..Default::default()
    };
    // The second photo has a scanned recipe, but two later pastes are still pending.
    recipes[1].exposure = 1.7;
    for exposure in [0.8, recipes[1].exposure] {
        editor.paste_exposure(&paths[1], exposure);
    }
    assert!(editor.session.applying_to(&paths[1]));
    assert!(!review.ready(&browser, &editor.session));
    review.submit(Default::default(), &browser, &editor.session, &options);
    assert_eq!(review.worker.progress().total, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !review.ready(&browser, &editor.session) {
        editor.session.receive();
        assert!(Instant::now() < deadline, "paste did not finish");
        foveonic::platform::thread::sleep(Duration::from_millis(5));
    }
    let priority = cache.priority().demand(Priority::Viewport);
    review.submit(Default::default(), &browser, &editor.session, &options);
    assert_eq!(review.worker.progress().total, 2);
    assert!(
        !review.ready(&browser, &editor.session),
        "a second batch must wait"
    );
    options.format = Format::Dng;
    options.tiff_color_space = None;
    options.tiff_sections.saturation = true;
    options.conflict = ConflictPolicy::Rename;
    assert_eq!(options.format, Format::Dng);
    assert_eq!(options.conflict, ConflictPolicy::Rename);
    assert!(editor.paste_exposure(&paths[0], 2.2).render_changed());
    browser.files.clear();
    review.prepare_browse(&browser, None);
    // Give the CLI conversion the same recipes the GUI held at submission.
    let inputs: Vec<_> = recipes
        .iter()
        .enumerate()
        .map(|(index, recipe)| {
            let path = directory.path().join(format!("expected-{index}.x3f"));
            link_or_copy(&fixture, &path);
            foveonic::sidecar::save(&path, recipe).unwrap();
            path
        })
        .collect();
    let conversion = export::Conversion {
        recipe: RecipeSource::Sidecar,
        entries: Default::default(),
        parameters: RenderParameters {
            processing_sections: sections,
            tiff_color_space: Some(TiffColorSpace::AdobeRgb),
            ..Default::default()
        },
        destination: export::Destination::BesideOriginals,
        format: Format::Tiff,
        options: export::OutputOptions::default(),
    };
    let exports: Vec<_> = export::plan_conversion(&inputs, &conversion, &Library::default())
        .unwrap()
        .into_iter()
        .map(|plan| plan.unwrap().0)
        .collect();
    export::Exporter::new(engine.executor(foveonic::priority::Priority::Viewport)).run(
        &exports,
        Default::default(),
        |export| foveonic::source::Source::open(export.photo()).map(Arc::new),
        |_, result, _| result.unwrap(),
    );
    assert_eq!(review.worker.progress().completed, 0, "foreground must win");
    assert_eq!(
        fs::read(destination.join("photo.tiff")).unwrap(),
        b"old render"
    );
    drop(priority);
    let deadline = Instant::now() + Duration::from_secs(90);
    while review.worker.progress().running {
        assert!(Instant::now() < deadline, "Browse batch did not finish");
        foveonic::platform::thread::sleep(Duration::from_millis(10));
    }
    let progress = review.worker.progress();
    assert_eq!(progress.completed, 2);
    assert!(progress.errors.is_empty(), "{:?}", progress.errors);
    assert!(progress.imported.is_empty());
    assert_eq!(progress.operations.len(), 2);
    for name in ["photo.tiff", "photo-1.tiff"] {
        assert!(progress
            .operations
            .iter()
            .any(|entry| entry.contains(&destination.join(name).display().to_string())));
    }
    for path in &paths {
        assert!(
            cache.selection(path).is_none(),
            "exports must not populate the browsing cache"
        );
    }
    for (index, name) in ["photo.tiff", "photo-1.tiff"].into_iter().enumerate() {
        let expected = directory.path().join(format!("expected-{index}.tiff"));
        assert!(
            fs::read(destination.join(name)).unwrap() == fs::read(expected).unwrap(),
            "{name} differs from its CLI conversion"
        );
    }
    assert_eq!(
        fs::read_dir(&destination).unwrap().count(),
        2,
        "Browse must only write rendered outputs"
    );
    for (path, identity) in paths.iter().zip(identities) {
        assert_eq!(Identity::read(path).unwrap(), identity);
    }
}
#[test]
fn stale_scan_replays_completions_without_erasing_later_picks_or_hidden_choices() {
    let mut browser = Browser::new(egui::Context::default());
    browser.import_mode = true;
    let path = PathBuf::from("card/image.x3f");
    browser.files = vec![path.clone()];
    browser.reindex_files();
    browser.marks.insert(path.clone(), Mark::Pick);
    let progress = batch::Progress {
        destination: Some("photos".into()),
        imported: vec![path.clone()],
        ..Default::default()
    };
    apply_imports(
        &mut browser,
        &progress,
        Some(std::path::Path::new("photos")),
        0,
        0,
    );
    assert_eq!(browser.mark(&path), Mark::Imported);
    assert!(!browser.marks.contains_key(&path));
    // A scan started before completion replaces recorded status. A new pick
    // made after the first receipt must survive replaying that completion.
    for mark in [Mark::Pick, Mark::Hidden] {
        browser.recorded_marks.clear();
        browser.marks.insert(path.clone(), mark);
        apply_imports(
            &mut browser,
            &progress,
            Some(std::path::Path::new("photos")),
            0,
            1,
        );
        assert_eq!(browser.recorded_marks[&path], Mark::Imported);
        assert_eq!(browser.mark(&path), mark);
    }
    browser.recorded_marks.clear();
    apply_imports(
        &mut browser,
        &progress,
        Some(std::path::Path::new("elsewhere")),
        0,
        0,
    );
    assert!(browser.recorded_marks.is_empty());
}

/// A second path to the same photograph. Hard links cannot cross
/// filesystems, as when the temporary folder is on a separate filesystem under Linux.
fn link_or_copy(original: impl AsRef<std::path::Path>, path: &std::path::Path) {
    if std::fs::hard_link(&original, path).is_err() {
        std::fs::copy(original, path).unwrap();
    }
}

#[test]
fn overwrite_import_preserves_an_unpicked_original_and_its_edits() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path();
    let unpicked = folder.join("same.x3f");
    let picked = folder.join("card/same.x3f");
    fs::create_dir(folder.join("card")).unwrap();
    // Copy-only import reads saved recipes and copies the original bytes without rendering.
    for (path, bytes, exposure) in [(&unpicked, "first", 1.0), (&picked, "second", 2.0)] {
        fs::write(path, bytes).unwrap();
        let mut recipe = foveonic::render::Recipe::new("Sunlight", "Standard");
        recipe.exposure = exposure;
        foveonic::sidecar::save(path, &recipe).unwrap();
    }
    let edits = foveonic::sidecar::path(&unpicked);
    let before = fs::read(&edits).unwrap();
    let ctx = egui::Context::default();
    let cache = Arc::new(Cache::new());
    let sidecars = sidecars::Session::new(ctx.clone(), false, cache.clone());
    let mut review = Review::new(
        crate::rendering::worker::Exports::disconnected(),
        cache,
        ctx.clone(),
    );
    let mut browser = Browser::new(ctx.clone());
    browser.import_mode = true;
    browser.open_discovered(
        folder.into(),
        crate::browser::folders::discover(folder).unwrap(),
    );
    review.rescan(&mut browser, Some(folder));
    let deadline = Instant::now() + Duration::from_secs(10);
    while review.scanning {
        review.update(&mut browser);
        assert!(Instant::now() < deadline);
        foveonic::platform::thread::sleep(Duration::from_millis(5));
    }
    browser.set_actions(vec![(
        crate::shortcuts::BrowserAction::TogglePick,
        egui::Modifiers::NONE,
    )]);
    let _ = ctx
        .run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                browser.organizer(ui, Some(&picked), crate::preferences::Organizer::Icons);
            });
        })
        .discard_textures();
    assert_eq!(browser.mark(&picked), Mark::Pick);
    assert_eq!(browser.mark(&unpicked), Mark::Unmarked);
    let settings = processing::Settings {
        copy_only: true,
        ..Default::default()
    };
    review.submit(Default::default(), &browser, &sidecars, &settings);
    while review.worker.summary().running {
        assert!(Instant::now() < deadline);
        foveonic::platform::thread::sleep(Duration::from_millis(5));
    }
    let progress = review.worker.progress();
    assert!(progress.errors.is_empty(), "{:?}", progress.errors);
    assert_eq!(progress.completed, 1);
    assert_eq!(fs::read(&unpicked).unwrap(), b"first");
    assert_eq!(fs::read(edits).unwrap(), before);
    assert_eq!(fs::read(folder.join("same-1.x3f")).unwrap(), b"second");
}
