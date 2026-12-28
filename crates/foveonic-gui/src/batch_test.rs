//! Checks frozen batch exports, copy-only imports, failures, and source-side write isolation.

use super::*;
use foveonic::files::ConflictPolicy;
use foveonic::output::Format;
use foveonic::priority::Priority;
use std::time::Duration;
use web_time::Instant;

/// Import `photo` alone without rendering, recording it with `commit`, and
/// return the copy's path in `destination`.
fn copy_only_import(
    photo: &Photo,
    destination: &std::path::Path,
    output: &BatchOutput,
    commit: impl FnOnce(&std::path::Path) -> Result<()>,
) -> Result<PathBuf> {
    assert!(output.format.is_none(), "a copy-only import");
    let mut planned = PhotoExport::new(photo, destination, output, true);
    let plan = export::plan_frozen(
        std::iter::once((photo.path.as_path(), &photo.recipe)),
        destination,
        Some(std::slice::from_ref(&photo.path)),
        output,
    )?
    .next()
    .unwrap();
    if planned.prepare(plan).is_some() {
        assert!(planned.open(&Cache::new()).is_none());
    }
    let mut relative = None;
    planned
        .finish(|path| {
            relative = Some(path.to_owned());
            commit(path)
        })
        .map(|()| relative.unwrap())
}

#[test]
#[ignore = "originals"]
fn copy_only_import_honors_overwrite_and_rename_and_keeps_completed_files_on_error() {
    let path = foveonic::test_originals().join("blue-parking-sign.x3f");
    let source_sidecar = fs::read(foveonic::sidecar::path(&path)).ok();
    let destination = tempfile::tempdir().unwrap();
    let original = destination.path().join(path.file_name().unwrap());
    fs::write(&original, b"previous original").unwrap();
    let sidecar = foveonic::sidecar::path(&original);
    fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    fs::write(&sidecar, b"invalid previous sidecar").unwrap();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.exposure = 0.75;
    let mut photo = Photo {
        rating: foveonic::review::Rating::try_from(4).unwrap(),
        identity: Identity::read(&path).unwrap(),
        path: path.clone(),
        recipe: settings.clone(),
    };
    let mut output = BatchOutput {
        parameters: Default::default(),
        format: None,
        options: foveonic::export::OutputOptions {
            encoding: Default::default(),
            conflict: ConflictPolicy::Overwrite,
        },
    };
    let error = copy_only_import(&photo, destination.path(), &output, |_| {
        Err("history could not be saved".into())
    })
    .unwrap_err();
    assert!(error.to_string().contains("history could not be saved"));
    let report = &error
        .downcast_ref::<support::ReportedError>()
        .unwrap()
        .report;
    assert_eq!(
        report.operation.phase.as_deref(),
        Some("save-import-history")
    );
    let recorded = report.operation.settings.as_ref().unwrap();
    assert_eq!(
        recorded["frozen_recipe"],
        support::settings_snapshot(&settings.clone().into_request())
    );
    assert_eq!(recorded["history_committed"], false);
    assert_eq!(
        recorded["published"],
        serde_json::json!([original.to_string_lossy(), sidecar.to_string_lossy()])
    );
    assert_eq!(fs::read(&original).unwrap(), fs::read(&path).unwrap());
    assert_eq!(Identity::read(&original).unwrap(), photo.identity);
    assert_eq!(
        foveonic::review::load(destination.path())
            .unwrap()
            .get(std::path::Path::new(original.file_name().unwrap()))
            .copied(),
        Some(photo.rating)
    );
    assert_eq!(
        foveonic::sidecar::load(&original).unwrap().recipe(),
        Some(settings.clone())
    );
    photo.recipe.exposure = 1.25;
    output.options.conflict = ConflictPolicy::Rename;
    let renamed = copy_only_import(&photo, destination.path(), &output, |_| Ok(())).unwrap();
    assert_eq!(renamed, PathBuf::from("blue-parking-sign-1.x3f"));
    assert_eq!(
        foveonic::sidecar::load(&destination.path().join(renamed))
            .unwrap()
            .recipe(),
        Some(photo.recipe)
    );
    assert_eq!(
        foveonic::sidecar::load(&original).unwrap().recipe(),
        Some(settings)
    );
    assert_eq!(
        fs::read(foveonic::sidecar::path(&path)).ok(),
        source_sidecar
    );
}

#[test]
fn saving_eye_and_delete_decisions_preserves_import_provenance_and_undoes_manual_hides() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let imported = source.path().join("imported.x3f");
    let hidden = source.path().join("hidden.x3f");
    fs::write(&imported, b"original").unwrap();
    fs::write(&hidden, b"hidden original").unwrap();
    let imported_identity = Identity::read(&imported).unwrap();
    let hidden_identity = Identity::read(&hidden).unwrap();
    importing::copy_original(
        &imported,
        &destination.path().join("imported.x3f"),
        &imported_identity,
        ConflictPolicy::Rename,
    )
    .unwrap();
    let mut history = History::default();
    history.set(Record {
        identity: imported_identity.clone(),
        source: imported.display().to_string(),
        disposition: Disposition::Imported {
            original: "imported.x3f".into(),
        },
    });
    apply_decisions(
        &mut history,
        destination.path(),
        vec![
            Decision {
                path: imported.clone(),
                identity: imported_identity.clone(),
                hidden: true,
            },
            Decision {
                path: hidden.clone(),
                identity: hidden_identity.clone(),
                hidden: true,
            },
        ],
    );
    assert!(matches!(
        history.disposition(destination.path(), &imported_identity),
        Some(Disposition::Imported { .. })
    ));
    assert!(matches!(
        history.disposition(destination.path(), &hidden_identity),
        Some(Disposition::Hidden)
    ));
    apply_decisions(
        &mut history,
        destination.path(),
        vec![
            Decision {
                path: imported,
                identity: imported_identity.clone(),
                hidden: false,
            },
            Decision {
                path: hidden,
                identity: hidden_identity.clone(),
                hidden: false,
            },
        ],
    );
    history.save(destination.path()).unwrap();
    let history = History::load(destination.path()).unwrap();
    assert!(matches!(
        history.disposition(destination.path(), &imported_identity),
        Some(Disposition::Imported { .. })
    ));
    assert!(history
        .disposition(destination.path(), &hidden_identity)
        .is_none());
}

#[test]
fn scanning_restores_destination_decisions_without_decoding_originals() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let path = source.path().join("image.x3f");
    // Intentionally not an X3F. A saved recipe plus filesystem metadata is enough.
    fs::write(&path, b"camera bytes").unwrap();
    let settings = Recipe::new("Shade", "Vivid");
    foveonic::sidecar::save(&path, &settings).unwrap();
    let identity = Identity::read(&path).unwrap();
    let mut history = History::default();
    history.set(Record {
        identity,
        source: path.display().to_string(),
        disposition: Disposition::Hidden,
    });
    history.save(destination.path()).unwrap();
    let cache = Cache::new();
    let recorded = read_history(
        &Lookup {
            generation: 7,
            destination: destination.path().to_owned(),
            files: vec![path.clone()],
        },
        3,
    );
    let scan = Scan {
        defaults: Default::default(),
        generation: 7,
        destination: Some(destination.path().to_owned()),
        files: vec![path.clone()],
    };
    let scan = read_settings(&scan, &cache, || false).unwrap();
    assert!(scan.errors.is_empty());
    assert_eq!(scan.generation, 7);
    assert_eq!(scan.sources[&path].settings.as_ref().unwrap(), &settings);
    assert_eq!(recorded.completed_imports, 3);
    assert!(matches!(recorded.dispositions[&path], Disposition::Hidden));
}

#[test]
fn history_matching_and_hidden_identity_do_not_require_a_usable_editing_recipe() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let path = source.path().join("image.x3f");
    fs::write(&path, b"camera bytes").unwrap();
    let sidecar = foveonic::sidecar::path(&path);
    fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
    fs::write(&sidecar, b"invalid recipe").unwrap();
    let identity = Identity::read(&path).unwrap();
    let mut history = History::default();
    history.set(Record {
        identity: identity.clone(),
        source: path.display().to_string(),
        disposition: Disposition::Hidden,
    });
    history.save(destination.path()).unwrap();
    let cache = Cache::new();
    let recorded = read_history(
        &Lookup {
            generation: 1,
            destination: destination.path().to_owned(),
            files: vec![path.clone()],
        },
        0,
    );
    let scan = Scan {
        defaults: Default::default(),
        generation: 1,
        destination: Some(destination.path().to_owned()),
        files: vec![path.clone()],
    };
    let scan = read_settings(&scan, &cache, || false).unwrap();
    // The malformed recipe is reported and the photo falls back to source
    // defaults, which these placeholder bytes cannot provide.
    assert_eq!(scan.errors.len(), 2, "{:?}", scan.errors);
    assert!(
        scan.errors[0].contains(&sidecar.display().to_string()),
        "{:?}",
        scan.errors
    );
    assert_eq!(scan.sources[&path].identity, identity);
    assert!(scan.sources[&path].settings.is_err());
    assert!(matches!(recorded.dispositions[&path], Disposition::Hidden));
}

#[test]
#[ignore = "gpu originals"]
fn frozen_batch_matches_full_exports_and_does_not_block_foreground_or_write_source() {
    let path = foveonic::test_originals().join("dp2-quattro.x3f");
    let directory = tempfile::tempdir().unwrap();
    let copied = directory.path().join("copied");
    let source_sidecar = fs::read(foveonic::sidecar::path(&path)).ok();
    let engine = foveonic::render::Engine::new().unwrap();
    let render = crate::rendering::worker::Worker::new(
        engine.executor(Priority::Viewport),
        egui::Context::default(),
    );
    let cache = render.cache.clone();
    let worker = Worker::new(render.exports(), cache.clone(), egui::Context::default());
    let mut requested = foveonic::render::RenderRequest::new("Sunlight", "Standard");
    requested.recipe.exposure = 0.35;
    requested.parameters.output_size = Some([600, 400]);
    let encoding = foveonic::output::EncodingOptions {
        tiff_compression: foveonic::output::TiffCompression::Zip,
        jpeg_quality: 81,
        png_depth: foveonic::output::BitDepth::Eight,
        jxl_effort: 1,
        ..Default::default()
    };
    let frozen = requested.recipe.clone();
    let output_space = Some(foveonic::render::TiffColorSpace::AdobeRgb);
    let mut output_settings = requested.clone();
    output_settings.parameters.tiff_color_space = output_space;
    let identity = Identity::read(&path).unwrap();
    let failed = directory.path().join("missing.x3f");
    fs::write(&failed, b"will disappear").unwrap();
    let missing = Photo {
        rating: Default::default(),
        path: failed.clone(),
        identity: Identity::read(&failed).unwrap(),
        recipe: frozen.clone(),
    };
    fs::remove_file(failed).unwrap();
    for format in Format::ALL {
        let destination = directory.path().join(format.extension());
        let active = cache.priority().demand(Priority::Viewport);
        let mut requested = requested.clone();
        let sources = vec![path.clone(), missing.path.clone()];
        assert!(worker.submit(Batch {
            calibration: None,
            destination: destination.clone(),
            photos: vec![
                Photo {
                    rating: Default::default(),
                    path: path.clone(),
                    identity: identity.clone(),
                    recipe: requested.recipe.clone()
                },
                missing.clone()
            ],
            operation: Operation::Import {
                sources,
                decisions: Vec::new()
            },
            output: BatchOutput {
                parameters: output_settings.parameters.clone(),
                format: Some(format),
                options: foveonic::export::OutputOptions {
                    encoding,
                    conflict: ConflictPolicy::Rename,
                },
            },
        }));
        requested.recipe.exposure = 1.35;
        // Complete actual foreground work while the submitted batch waits behind it.
        let source = Arc::new(foveonic::source::Source::open(&path).unwrap());
        if format != Format::Dng {
            let baseline = engine
                .render(&source, &output_settings, &mut Profile::default())
                .unwrap();
            engine
                .write_image(
                    &baseline,
                    &directory
                        .path()
                        .join(format!("expected.{}", format.extension())),
                    format,
                    encoding,
                    &mut Profile::default(),
                )
                .unwrap();
        } else {
            let plan = export::Export::from_opened(
                &path,
                &source,
                &output_settings,
                &directory.path().join("expected.dng"),
                encoding,
            )
            .unwrap();
            export::Exporter::new(engine.executor(Priority::Viewport)).run(
                &[plan],
                Default::default(),
                |_| Ok(source.clone()),
                |_, result, _| result.unwrap(),
            );
        }
        let changed = engine
            .render(&source, &requested, &mut Profile::default())
            .unwrap();
        engine
            .device()
            .poll(eframe::wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
        drop(changed);
        assert_eq!(worker.progress().completed, 0);
        assert!(worker.progress().running);
        drop(source);
        drop(active);
        let deadline = Instant::now() + Duration::from_secs(90);
        while worker.progress().running {
            assert!(Instant::now() < deadline, "batch did not finish");
            foveonic::platform::thread::sleep(Duration::from_millis(10));
        }
        let progress = worker.progress();
        assert_eq!(progress.completed, 2);
        assert_eq!(progress.imported, vec![path.clone()]);
        assert_eq!(progress.errors.len(), 1, "{:?}", progress.errors);
        let extension = format.extension();
        let expected = fs::read(directory.path().join(format!("expected.{extension}"))).unwrap();
        let actual = fs::read(
            destination
                .join(path.file_name().unwrap())
                .with_extension(extension),
        )
        .unwrap();
        assert!(
            expected == actual,
            "{extension} differs at byte {} ({} expected, {} actual bytes)",
            expected
                .iter()
                .zip(&actual)
                .take_while(|(a, b)| a == b)
                .count(),
            expected.len(),
            actual.len()
        );
        let original = destination.join("x3f").join(path.file_name().unwrap());
        assert_eq!(
            foveonic::sidecar::load(&original).unwrap().recipe(),
            // The saved recipe carries the edits, not this export's output size.
            Some(frozen.clone())
        );
        assert_eq!(Identity::read(&original).unwrap(), identity);
    }
    fs::create_dir(&copied).unwrap();
    let relative = copy_only_import(
        &Photo {
            rating: Default::default(),
            path: path.clone(),
            identity: identity.clone(),
            recipe: frozen.clone(),
        },
        &copied,
        &BatchOutput {
            parameters: Default::default(),
            format: None,
            options: foveonic::export::OutputOptions {
                encoding: Default::default(),
                conflict: ConflictPolicy::Rename,
            },
        },
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(relative, PathBuf::from(path.file_name().unwrap()));
    // A history failure leaves complete files available and reports this photo for retry.
    let failed_original = copied.join(format!(
        "{}-1.x3f",
        path.file_stem().unwrap().to_string_lossy()
    ));
    let error = copy_only_import(
        &Photo {
            rating: Default::default(),
            path: path.clone(),
            identity,
            recipe: frozen,
        },
        &copied,
        &BatchOutput {
            parameters: Default::default(),
            format: None,
            options: foveonic::export::OutputOptions {
                encoding: Default::default(),
                conflict: ConflictPolicy::Rename,
            },
        },
        |_| Err("cannot publish history".into()),
    )
    .unwrap_err();
    assert!(error.to_string().contains("cannot publish history"));
    assert!(failed_original.is_file());
    assert!(foveonic::sidecar::path(&failed_original).is_file());
    assert!(copied.join(&relative).is_file());
    assert_eq!(
        fs::read(foveonic::sidecar::path(&path)).ok(),
        source_sidecar
    );
}

#[test]
#[ignore = "excluded: timing, not correctness; CPU profile of batch progress"]
fn batch_progress_profile() {
    use std::hint::black_box;
    for count in [1_000, 10_000, 50_000] {
        let progress = Progress {
            running: true,
            total: count,
            completed: count / 2,
            imported: (0..count)
                .map(|i| PathBuf::from(format!("card/DCIM/{i:05}.x3f")))
                .collect(),
            errors: (0..count / 100)
                .map(|i| format!("Failed to process photograph {i:05}"))
                .collect(),
            operations: (0..count * 2)
                .map(|i| format!("Imported: photos/image-{i:05}.x3f"))
                .collect(),
            ..Default::default()
        };
        for operation in ["clone", "summary"] {
            let mut samples = Vec::new();
            let iterations = if count == 50_000 { 5 } else { 20 };
            for trial in 0..8 {
                let began = Instant::now();
                for _ in 0..iterations {
                    if operation == "clone" {
                        black_box(black_box(&progress).clone());
                    } else {
                        black_box(black_box(&progress).summary());
                    }
                }
                if trial > 0 {
                    samples.push(began.elapsed().as_nanos() / iterations);
                }
            }
            samples.sort();
            eprintln!(
                "{}",
                serde_json::json!({"event":"batch_progress_cpu", "imported":count, "errors":count/100, "operations":count*2, "operation":operation, "iterations_per_batch":iterations, "samples_ns":samples})
            );
        }
    }
}

#[test]
fn progress_summary_tracks_status_without_history() {
    let progress = Progress {
        running: true,
        total: 8,
        completed: 3,
        imported: vec!["card/a.x3f".into()],
        errors: vec!["failed".into()],
        operations: vec!["saved".into()],
        ..Default::default()
    };
    assert_eq!(
        progress.summary(),
        Summary {
            running: true,
            total: 8,
            completed: 3
        }
    );
}

/// Dropping the worker waits for its thread, so nothing it holds outlives it.
#[test]
fn dropping_the_worker_waits_for_its_thread_to_end() {
    let cache = Arc::new(Cache::new());
    let worker = Worker::new(
        crate::rendering::worker::Exports::disconnected(),
        cache.clone(),
        egui::Context::default(),
    );
    drop(worker);
    assert_eq!(Arc::strong_count(&cache), 1);
}

/// An export renders on the render thread, which trims what it left when
/// the job finishes. A failure is a hang.
#[test]
#[ignore = "gpu originals"]
fn a_finished_export_leaves_nothing_kept_for_reuse_over_the_target() {
    let path = foveonic::test_originals().join("blue-parking-sign.x3f");
    let destination = tempfile::tempdir().unwrap();
    let engine = foveonic::render::Engine::new().unwrap();
    let render = crate::rendering::worker::Worker::new(
        engine.executor(foveonic::priority::Priority::Viewport),
        egui::Context::default(),
    );
    // A target nothing fits, so every byte kept for reuse is over it.
    render.set_memory_preference(Some(1), Default::default());
    let worker = Worker::new(
        render.exports(),
        render.cache.clone(),
        egui::Context::default(),
    );
    let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
    settings.parameters.output_size = Some([600, 400]);
    assert!(worker.submit(Batch {
        calibration: None,
        destination: destination.path().to_owned(),
        photos: vec![Photo {
            rating: Default::default(),
            identity: Identity::read(&path).unwrap(),
            path,
            recipe: settings.recipe,
        }],
        operation: Operation::Browse,
        output: BatchOutput {
            parameters: settings.parameters,
            format: Some(Format::Tiff),
            options: foveonic::export::OutputOptions {
                encoding: Default::default(),
                conflict: ConflictPolicy::Rename,
            },
        },
    }));
    while worker.summary().running {
        foveonic::platform::thread::yield_now();
    }
    assert_eq!(worker.summary().completed, 1);
    while engine.reuse_storage_bytes() != 0 {
        foveonic::platform::thread::yield_now();
    }
}

/// A batch told to stop while it plans reads no further photos, so quitting
/// during the planning of a large card does not wait for every header.
#[test]
fn a_stopped_batch_plans_no_further_photos() {
    let folder = tempfile::tempdir().unwrap();
    let photos = (0..3)
        .map(|index| {
            let path = folder.path().join(format!("{index}.x3f"));
            std::fs::write(&path, b"not an original").unwrap();
            Photo {
                identity: Identity::read(&path).unwrap(),
                path,
                recipe: Default::default(),
                rating: Default::default(),
            }
        })
        .collect();
    let batch = Batch {
        calibration: None,
        destination: folder.path().join("exports"),
        photos,
        operation: Operation::Browse,
        output: BatchOutput {
            parameters: Default::default(),
            format: Some(Format::Jpeg),
            options: Default::default(),
        },
    };
    let progress = Mutex::new(Progress::default());

    run_batch(
        &crate::rendering::worker::Exports::disconnected(),
        &Cache::new(),
        batch,
        &progress,
        &egui::Context::default(),
        || true,
    );

    let progress = progress.into_inner().unwrap();
    assert_eq!(progress.errors, Vec::<String>::new());
    assert_eq!(progress.completed, 0);
}

/// Quitting during a batch stops it: dropping the worker cancels the
/// exports it submitted, waits for its thread and publishes nothing more.
#[test]
#[ignore = "gpu originals"]
fn quitting_mid_batch_cancels_its_exports_and_ends() {
    // Enough that the batch cannot finish between its first export and the quit.
    const PHOTOS: usize = 16;
    let path = foveonic::test_originals().join("blue-parking-sign.x3f");
    let destination = tempfile::tempdir().unwrap();
    let engine = foveonic::render::Engine::new().unwrap();
    let render = crate::rendering::worker::Worker::new(
        engine.executor(foveonic::priority::Priority::Viewport),
        egui::Context::default(),
    );
    let worker = Worker::new(
        render.exports(),
        render.cache.clone(),
        egui::Context::default(),
    );
    let photo = Photo {
        rating: Default::default(),
        identity: Identity::read(&path).unwrap(),
        path,
        recipe: foveonic::render::Recipe::new("Sunlight", "Standard"),
    };
    assert!(worker.submit(Batch {
        calibration: None,
        destination: destination.path().to_owned(),
        photos: vec![photo; PHOTOS],
        operation: Operation::Browse,
        output: BatchOutput {
            parameters: Default::default(),
            format: Some(Format::Jpeg),
            options: Default::default(),
        },
    }));
    while worker.summary().completed == 0 {
        assert!(worker.summary().running, "{:?}", worker.progress().errors);
        foveonic::platform::thread::yield_now();
    }

    drop(worker);

    let written = || std::fs::read_dir(destination.path()).unwrap().count();
    let after_quit = written();
    assert!(after_quit < PHOTOS, "every export finished before the quit");
    drop(render);
    assert_eq!(written(), after_quit);
}

#[test]
#[ignore = "originals"]
fn unopened_batch_and_cli_use_the_same_migrated_edit_without_saving() {
    use foveonic::{
        export,
        render::{PhotoKey, Resolution},
        shared_settings::{Library, RecipeSource},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.x3f");
    fs::copy(
        foveonic::test_originals().join("blue-parking-sign.x3f"),
        &path,
    )
    .unwrap();
    fs::create_dir(dir.path().join("foveonic")).unwrap();
    let original = dir.path().join("foveonic/photo.x3f.foveonic.json");
    let bytes = include_bytes!("../../foveonic/src/sidecar/fixtures/editing-v1.json");
    fs::write(&original, bytes).unwrap();
    let scan = Scan {
        generation: 1,
        defaults: Default::default(),
        destination: None,
        files: vec![path.clone()],
    };
    let result = read_settings(&scan, &Cache::new(), || false).unwrap();
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let saved = result.sources[&path].settings.as_ref().unwrap();
    assert_eq!(saved.detail.restoration.texture.fine, 1.75);
    let output = BatchOutput {
        format: Some(Format::Tiff),
        parameters: Default::default(),
        options: Default::default(),
    };
    let (frozen, skipped) = export::plan_frozen(
        std::iter::once((path.as_path(), saved)),
        dir.path(),
        None,
        &output,
    )
    .unwrap()
    .next()
    .unwrap()
    .unwrap()
    .render
    .unwrap();
    let conversion = export::Conversion {
        recipe: RecipeSource::Sidecar,
        entries: Default::default(),
        parameters: Default::default(),
        destination: export::Destination::BesideOriginals,
        format: Format::Tiff,
        options: Default::default(),
    };
    let (planned, refused) = export::plan_conversion(&scan.files, &conversion, &Library::default())
        .unwrap()
        .pop()
        .unwrap()
        .unwrap();
    let key = PhotoKey {
        photo: 1,
        resolution: Resolution::Native,
    };
    let request = planned.render(key).settings;
    assert_eq!(request.recipe.detail.restoration.texture.fine, 1.75);
    assert_eq!(frozen.render(key).settings, request);
    assert_eq!(frozen.output().path, planned.output().path);
    assert_eq!(skipped, refused);
    assert!(!foveonic::sidecar::path(&path).exists());
    assert_eq!(fs::read(original).unwrap(), bytes);
}

#[test]
fn stopping_a_copy_only_import_after_one_photo_leaves_the_next_untouched() {
    let folder = tempfile::tempdir().unwrap();
    let destination = folder.path().join("import");
    let sources = ["first.x3f", "second.x3f"].map(|name| folder.path().join(name));
    let photos = sources
        .iter()
        .map(|path| {
            fs::write(path, b"copy without decoding").unwrap();
            Photo {
                identity: Identity::read(path).unwrap(),
                path: path.clone(),
                recipe: Default::default(),
                rating: Default::default(),
            }
        })
        .collect();
    let progress = Mutex::new(Progress::default());
    run_batch(
        &crate::rendering::worker::Exports::disconnected(),
        &Cache::new(),
        Batch {
            calibration: None,
            destination: destination.clone(),
            photos,
            operation: Operation::Import {
                decisions: vec![],
                sources: sources.into(),
            },
            output: BatchOutput {
                format: None,
                parameters: Default::default(),
                options: Default::default(),
            },
        },
        &progress,
        &egui::Context::default(),
        || progress.lock().unwrap().completed >= 1,
    );
    let progress = progress.into_inner().unwrap();
    assert!(progress.errors.is_empty(), "{:?}", progress.errors);
    assert!(destination.join("first.x3f").is_file());
    assert!(!destination.join("second.x3f").exists());
    assert_eq!(progress.completed, 1);
}
