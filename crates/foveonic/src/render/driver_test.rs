//! Checks real reduced-job admission, retained memory, numerical delivery and retirement.

use super::*;
use crate::{
    profile::{Mode, Timing},
    render::{ReducedPhoto, ReducedPreparation, Scale},
    source::Source,
};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::HashMap};

pub(crate) fn fixture() -> Arc<Source> {
    let manifest: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../scripts/profiling/wide_inputs.json"
    ))
    .unwrap();
    let name = "blue-parking-sign.x3f";
    let entry = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["file"] == name)
        .unwrap();
    let path = crate::test_originals().join(name);
    assert_eq!(
        format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap())),
        entry["sha256"].as_str().unwrap(),
        "fixture must match the tracked example-release identity"
    );
    Arc::new(Source::open(path).unwrap())
}

pub(crate) fn settings() -> RenderRequest {
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.working_scale = Scale::new(8).unwrap();
    settings.recipe.exposure_auto = false;
    settings
        .recipe
        .reconstruction
        .get_or_insert_with(Default::default)
        .chroma = 0;
    settings
}

pub(super) fn session(
    engine: &Engine,
    source: &Arc<Source>,
    settings: &RenderRequest,
) -> Box<ReducedPhoto> {
    let ReducedPreparation::Prepared(session) = engine
        .prepare_reduced_photo(source.clone(), settings, || false, &mut Profile::default())
        .unwrap()
    else {
        panic!("prepared reduced inputs")
    };
    session
}

fn working(engine: &Engine, source: &Arc<Source>, settings: &RenderRequest) -> WorkingSet {
    let mut working = WorkingSet::new();
    working
        .insert_reduced(1, session(engine, source, settings), engine, Purpose::Edit)
        .unwrap();
    working
}

fn profile() -> Profile {
    let mut profile = Profile::new(Mode::Wall);
    profile.host.push(Timing {
        stage: "caller observation",
        milliseconds: 0.,
    });
    profile
}

pub(super) fn image(result: PhotoRender) -> crate::image::RenderedImage {
    let PhotoRender::Rendered(mut artifacts) = result else {
        panic!("completed reduced render")
    };
    assert_eq!(artifacts.len(), 1);
    let image = Box::new(artifacts.remove(0).content.into_image().expect("image"));
    *image
}

fn native_cache_stages(profile: &Profile) -> Vec<&'static str> {
    profile
        .host
        .iter()
        .filter_map(|timing| {
            matches!(
                timing.stage,
                "prepare session cache" | "finish session cache"
            )
            .then_some(timing.stage)
        })
        .collect()
}

fn progress(event: RenderProgress) -> (usize, usize) {
    match event {
        RenderProgress::Prepared => (0, 0),
        RenderProgress::Stage { completed, total } => (completed, total),
    }
}

fn buffers(working: &WorkingSet, photo: u64) -> Vec<((u64, u64), u64)> {
    working
        .reduced(photo)
        .unwrap()
        .buffers()
        .map(|buffer| (buffer.identity(), buffer.size()))
        .collect()
}

fn begin(
    engine: &Engine,
    working: &mut WorkingSet,
    settings: &RenderRequest,
    profile: &mut Profile,
) -> RenderExecution {
    match engine
        .begin_render_execution(
            working,
            PhotoKey {
                photo: 1,
                resolution: Resolution::Reduced,
            },
            settings,
            &["final"],
            &|| false,
            profile,
            None,
        )
        .unwrap()
    {
        RenderExecutionStart::Ready(execution) => execution,
        _ => panic!("retained reduced session"),
    }
}

fn step_job(engine: &Engine, working: &mut WorkingSet, execution: &mut RenderExecution) -> bool {
    step(engine, working, execution, &|| false).unwrap()
}

/// Render once on a working photo of its own, so the device has learned
/// what every operation costs. Unmeasured work is waited for once as it is
/// submitted, and would leave nothing in flight.
pub(crate) fn learn_costs(engine: &Engine, source: &Arc<Source>, settings: &RenderRequest) {
    let mut working = working(engine, source, settings);
    let mut profile = profile();
    let mut execution = begin(engine, &mut working, settings, &mut profile);
    while step_job(engine, &mut working, &mut execution) {}
    execution
        .finish(engine, &mut working, Ok(()), &mut profile)
        .unwrap();
}

/// One step alone in its own tick.
fn step(
    engine: &Engine,
    working: &mut WorkingSet,
    execution: &mut RenderExecution,
    cancel: &dyn Fn() -> bool,
) -> crate::source::Result<bool> {
    let tick = engine.tick();
    let more = execution.step(engine, working, cancel);
    let waited = tick.complete(engine.last_submission())?;
    execution.complete_tick(waited, &|_| {});
    more
}

#[test]
#[ignore = "gpu originals"]
fn same_photo_is_rejected_before_validation_profile_or_session_mutation() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let settings = settings();
    let mut working = working(&engine, &source, &settings);
    let mut first_profile = profile();
    let execution = begin(&engine, &mut working, &settings, &mut first_profile);
    let retained_buffers = buffers(&working, 1);
    let activity = engine.gpu_activity();
    let mut invalid = settings.clone();
    invalid.recipe.exposure = f32::NAN;
    let mut peer_profile = profile();
    let error = engine
        .begin_render_execution(
            &mut working,
            PhotoKey {
                photo: 1,
                resolution: Resolution::Reduced,
            },
            &invalid,
            &["final"],
            &|| panic!("denied peer must not enter execution"),
            &mut peer_profile,
            None,
        )
        .err()
        .expect("same photo already executes");
    assert!(error.is::<crate::render::PhotoInUse>());
    assert_eq!(buffers(&working, 1), retained_buffers);
    assert!(working.reduced(1).unwrap().last_settings.is_none());
    assert_eq!(peer_profile.mode, Mode::Wall);
    assert_eq!(peer_profile.host.len(), 1);
    assert_eq!(engine.gpu_activity().submissions, activity.submissions);
    assert!(working.remove_photo(1).is_err());
    assert!(matches!(
        execution
            .finish(
                &engine,
                &mut working,
                Err(Box::new(Superseded)),
                &mut first_profile
            )
            .unwrap(),
        PhotoRender::Superseded
    ));
    assert!(working.remove_photo(1).unwrap());
}

#[test]
#[ignore = "gpu originals"]
fn an_edit_replaces_its_stages_and_keeps_no_earlier_values() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let mut settings = settings();
    settings.recipe.reconstruction = Some(Default::default());
    let mut working = working(&engine, &source, &settings);
    let mut held = Vec::new();
    // Each noise value gives the stages downstream of it a new version.
    for chroma in [1, 3, 0, 4] {
        settings.recipe.reconstruction.as_mut().unwrap().chroma = chroma;
        working
            .render_reduced_with_progress(
                &engine,
                1,
                &settings,
                Purpose::Edit,
                || false,
                &mut profile(),
                |_| {},
            )
            .unwrap()
            .unwrap();
        held.push(working.reduced_bytes(1).unwrap().0);
    }
    assert!(
        held.windows(2).all(|pair| pair[0] == pair[1]),
        "held bytes grew with each value: {held:?}"
    );
}

/// Stages a whole-image exposure edit runs on a full-size working photo,
/// optionally after a detail patch was edited from the same working photo.
fn stages_for_a_whole_image_edit(patch_between: bool) -> usize {
    let engine = Engine::new().unwrap();
    let mut whole = settings();
    whole.parameters.working_scale = Scale::NATIVE;
    let mut working = WorkingSet::new();
    working
        .insert_native(
            1,
            super::super::NativePhoto::new(fixture()),
            &engine,
            Purpose::Edit,
        )
        .unwrap();
    let render = |working: &mut WorkingSet, settings: &RenderRequest| {
        let total = std::cell::Cell::new(0);
        engine
            .render_native(
                working,
                1,
                settings,
                &["final"],
                Purpose::Edit,
                || false,
                &mut profile(),
                |event| total.set(progress(event).1),
            )
            .unwrap()
            .unwrap();
        total.get()
    };
    render(&mut working, &whole);
    if patch_between {
        let mut patch = whole.clone();
        patch.parameters.preview_region = Some([600, 600, 800, 800]);
        render(&mut working, &patch);
    }
    whole.recipe.exposure = 0.25;
    render(&mut working, &whole)
}

#[test]
#[ignore = "gpu originals"]
fn an_edited_patch_keeps_the_stages_its_whole_image_restarts_from() {
    assert_eq!(
        stages_for_a_whole_image_edit(true),
        stages_for_a_whole_image_edit(false)
    );
}

#[test]
#[ignore = "gpu originals"]
fn editing_a_patch_and_its_whole_image_keeps_no_earlier_values() {
    let engine = Engine::new().unwrap();
    let mut whole = settings();
    whole.parameters.working_scale = Scale::NATIVE;
    whole.recipe.reconstruction = Some(Default::default());
    let mut working = WorkingSet::new();
    working
        .insert_native(
            1,
            super::super::NativePhoto::new(fixture()),
            &engine,
            Purpose::Edit,
        )
        .unwrap();
    let mut held = Vec::new();
    // Each noise value gives the stages downstream of it a new version.
    for chroma in [1, 3, 0, 4] {
        whole.recipe.reconstruction.as_mut().unwrap().chroma = chroma;
        let mut patch = whole.clone();
        patch.parameters.preview_region = Some([600, 600, 800, 800]);
        for settings in [&patch, &whole] {
            engine
                .render_native(
                    &mut working,
                    1,
                    settings,
                    &["final"],
                    Purpose::Edit,
                    || false,
                    &mut profile(),
                    |_| {},
                )
                .unwrap()
                .unwrap();
        }
        held.push(working.native(1).unwrap().cached_bytes());
    }
    assert!(
        held.windows(2).all(|pair| pair[0] == pair[1]),
        "held bytes grew with each value: {held:?}"
    );
}

#[test]
#[ignore = "gpu originals"]
fn job_stopped_between_steps_retires_the_step_it_left_in_flight() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let settings = settings();
    learn_costs(&engine, &source, &settings);
    let mut working = working(&engine, &source, &settings);
    let mut profile = profile();
    let mut execution = begin(&engine, &mut working, &settings, &mut profile);
    while !engine.gpu.has_unfinished_work() {
        let tick = engine.tick();
        assert!(execution.step(&engine, &mut working, &|| false).unwrap());
        let waited = tick.complete(None).unwrap();
        execution.complete_tick(waited, &|_| {});
    }
    assert!(matches!(
        execution
            .finish(
                &engine,
                &mut working,
                Err(Box::new(Superseded)),
                &mut profile
            )
            .unwrap(),
        PhotoRender::Superseded
    ));
    assert!(!engine.gpu.has_unfinished_work());
}

#[test]
#[ignore = "gpu originals"]
fn session_execution_matches_ordinary_pixels_geometry_and_completed_progress_under_soft_overage() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let base = settings();
    let mut ordinary = session(&engine, &source, &base);
    let mut working = working(&engine, &source, &base);
    let mut exposure = base.clone();
    exposure.recipe.exposure += 0.25;
    let mut noise = exposure.clone();
    noise.recipe.reconstruction.as_mut().unwrap().chroma = 1;
    let retained = MemoryReservation::default();
    for requested in [base, exposure, noise] {
        let expected_progress = RefCell::new(Vec::new());
        let expected = image(
            engine
                .render_reduced_photo_with_progress(
                    &mut ordinary,
                    &requested,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                    |event| expected_progress.borrow_mut().push(progress(event)),
                )
                .unwrap(),
        );
        let observed_progress = RefCell::new(Vec::new());
        let mut profile = profile();
        let observed = image(
            working
                .render_reduced_with_progress(
                    &engine,
                    1,
                    &requested,
                    Purpose::Edit,
                    || false,
                    &mut profile,
                    |event| observed_progress.borrow_mut().push(progress(event)),
                )
                .unwrap()
                .unwrap(),
        );
        assert_eq!(
            engine.readback_image(&observed).unwrap(),
            engine.readback_image(&expected).unwrap()
        );
        assert_eq!(observed.description, expected.description);
        assert_eq!(observed.view, expected.view);
        assert_eq!(observed.settings, expected.settings);
        assert_eq!(*observed_progress.borrow(), *expected_progress.borrow());
        assert_eq!(profile.mode, Mode::Wall);
        assert_eq!(profile.host[0].stage, "caller observation");
        assert!(native_cache_stages(&profile).is_empty());
        assert!(!profile.graphs.is_empty());
        assert!(engine.memory_resources(&working, &retained).total_bytes > 1);
    }
    working.set_eviction_protected([PhotoKey {
        photo: 1,
        resolution: Resolution::Reduced,
    }]);
    let trim = engine.trim_memory(&mut working, 1, &retained);
    assert!(trim.over_target_bytes > 0);
    assert!(working.reduced(1).is_some());
    working.clear().unwrap();
}

#[test]
#[ignore = "gpu originals"]
fn live_graph_shares_one_inventory_with_sessions_and_frontend() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let settings = settings();
    let mut working = working(&engine, &source, &settings);
    let mut profile = profile();
    let mut execution = begin(&engine, &mut working, &settings, &mut profile);
    let mut cursor_only_seen = false;
    loop {
        let more = step(&engine, &mut working, &mut execution, &|| false).unwrap();
        let graph = &execution.recipe.traversal;
        let retained: HashMap<_, _> = working
            .memory_buffers()
            .map(|buffer| (buffer.identity().0, buffer.capacity()))
            .collect();
        let mut union = retained.clone();
        let mut frontend = MemoryReservation::default();
        frontend.exclusive_gpu_bytes = 257;
        for buffer in graph.buffers() {
            cursor_only_seen |= !retained.contains_key(&buffer.identity().0);
            union.insert(buffer.identity().0, buffer.capacity());
            frontend.add_buffer(buffer);
            frontend.add_buffer(buffer);
        }
        for buffer in working.memory_buffers() {
            frontend.add_buffer(buffer);
        }
        let before = engine.execution_memory_resources(&working, &frontend, &[&execution]);
        // The frontend's exclusive pool here is GPU memory.
        assert_eq!(before.gpu_bytes, union.values().sum::<u64>() + 257);
        assert_eq!(before.reserved_bytes, 257);
        let session_cpu = engine
            .memory_resources(&working, &Default::default())
            .cpu_bytes;
        assert!(
            before.cpu_bytes > session_cpu,
            "count job-owned containers and live buffer metadata"
        );
        assert_eq!(
            before.cpu_bytes,
            engine
                .execution_memory_resources(&working, &Default::default(), &[&execution])
                .cpu_bytes
        );
        assert_eq!(before.total_bytes, before.cpu_bytes + before.gpu_bytes);
        if !more {
            break;
        }
    }
    assert!(
        cursor_only_seen,
        "exercise buffers owned by the cursor rather than checkpoints"
    );
    image(
        execution
            .finish(&engine, &mut working, Ok(()), &mut profile)
            .unwrap(),
    );
    working.clear().unwrap();
}

/// Random edits, Before views, cancelled jobs and trims on one working photo.
/// The cache may restart from any stage it kept, in a recycled or rewritten
/// buffer, so every completed render is compared with a fresh one.
#[test]
#[ignore = "gpu originals"]
fn random_edits_views_cancels_and_trims_match_fresh_renders() {
    const STEPS: usize = 30;
    let engine = Engine::new().unwrap();
    let source = fixture();
    let key = PhotoKey {
        photo: 1,
        resolution: Resolution::Reduced,
    };
    let retained = MemoryReservation::default();
    let check =
        |working: &mut WorkingSet, settings: &RenderRequest, purpose: Purpose, label: &str| {
            // An evicted photo is prepared again, as the app does.
            if !working.contains(key) {
                working
                    .insert_reduced(1, session(&engine, &source, settings), &engine, purpose)
                    .unwrap();
            }
            let observed = image(
                working
                    .render_reduced(
                        &engine,
                        1,
                        settings,
                        purpose,
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap(),
            );
            let mut fresh = session(&engine, &source, settings);
            let expected = image(
                engine
                    .render_reduced_photo(
                        &mut fresh,
                        settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap(),
            );
            assert_eq!(observed.description, expected.description, "{label}");
            assert_eq!(observed.view, expected.view, "{label}");
            assert!(
                engine.readback_image(&observed).unwrap()
                    == engine.readback_image(&expected).unwrap(),
                "{label}: pixels differ from a fresh render"
            );
        };
    for seed in [3_u64, 11, 29, 57] {
        let mut state = seed;
        // A fixed linear congruential sequence keeps failures reproducible.
        let mut random = |bound: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as usize % bound
        };
        let mut current = settings();
        // Large enough that released images are storage the recycler keeps.
        current.parameters.working_scale = Scale::new(4).unwrap();
        current.recipe.reconstruction = Some(Default::default());
        let before = current.clone();
        let mut working = working(&engine, &source, &current);
        for index in 0..STEPS {
            let label = format!("seed {seed} step {index}");
            match random(8) {
                0..=3 => {
                    // Small value tables revisit earlier values, which the cache may still hold.
                    let value = random(3);
                    let detail = current.recipe.reconstruction.as_mut().unwrap();
                    match random(6) {
                        0 => current.recipe.exposure = [-0.5, 0., 0.6][value],
                        1 => current.recipe.tone.contrast = [0., 0.25, -0.2][value],
                        2 => current.recipe.saturation = [1., 1.2, 0.8][value],
                        3 => detail.chroma = [0, 1, 3][value],
                        4 => detail.texture.fine = [0., 0.4, 1.2][value],
                        _ => current.recipe.sharpen_amount = [None, Some(0.5), Some(1.)][value],
                    }
                    check(&mut working, &current, Purpose::Edit, &label);
                }
                4 => check(&mut working, &before, Purpose::View, &label),
                5 if working.contains(key) => {
                    let mut profile = profile();
                    let mut execution = begin(&engine, &mut working, &current, &mut profile);
                    let submitted = engine.gpu_activity().submissions;
                    let mut more = true;
                    while more && engine.gpu_activity().submissions == submitted {
                        more = step_job(&engine, &mut working, &mut execution);
                    }
                    let outcome = if more {
                        step(&engine, &mut working, &mut execution, &|| true).map(|_| ())
                    } else {
                        Ok(())
                    };
                    execution
                        .finish(&engine, &mut working, outcome, &mut profile)
                        .unwrap();
                }
                6 => {
                    let total = engine.memory_resources(&working, &retained).total_bytes;
                    engine.trim_memory(&mut working, total * random(4) as u64 / 4, &retained);
                }
                _ => {
                    working.set_eviction_protected([key]);
                    engine.trim_memory(&mut working, 0, &retained);
                    working.set_eviction_protected([]);
                }
            }
        }
        check(
            &mut working,
            &current,
            Purpose::Edit,
            &format!("seed {seed} final"),
        );
        working.clear().unwrap();
    }
}

#[test]
#[ignore = "gpu originals"]
fn cancelled_refresh_preserves_the_last_edits_restart_and_sensor_inputs() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let settings = settings();
    let mut working = working(&engine, &source, &settings);
    let mut profile = Profile::default();
    let edit = |working: &mut WorkingSet| {
        image(
            working
                .render_reduced(
                    &engine,
                    1,
                    &settings,
                    Purpose::Edit,
                    || false,
                    &mut Profile::default(),
                )
                .unwrap()
                .unwrap(),
        )
    };
    let original = edit(&mut working);
    let protected = |working: &WorkingSet| {
        let cache = &working.reduced(1).unwrap().cache;
        let sensors = cache
            .sensor_data_buffers()
            .map(|buffer| buffer.identity())
            .collect::<Vec<_>>();
        (
            cache.restart_use(),
            sensors,
            cache.optional_bytes_besides_finishing_input(),
        )
    };
    let before = protected(&working);
    assert!(before.0.is_some() && !before.1.is_empty());
    assert!(working.reduced(1).unwrap().cache.optional_bytes() > before.2);

    let mut refresh = settings.clone();
    refresh.parameters.working_scale = Scale::new(4).unwrap();
    // Exercise both cancellation before planning and after GPU work begins.
    for immediately in [true, true, false] {
        let start = engine.gpu_activity();
        let cancelled = working
            .refresh_reduced(
                &engine,
                1,
                &source,
                &refresh,
                Purpose::Edit,
                || immediately || engine.gpu_activity().since(start).dispatches > 0,
                &mut profile,
            )
            .unwrap();
        assert!(cancelled.is_none());
        assert_eq!(protected(&working), before);
    }
    let resumed = edit(&mut working);
    assert!(engine.readback_image(&original).unwrap() == engine.readback_image(&resumed).unwrap());
}

#[test]
#[ignore = "gpu originals"]
fn cancellation_failure_and_unfinished_retirement_restore_profile_and_allow_retry() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let settings = settings();
    for reason in ["cancel", "failure", "unfinished"] {
        let mut working = working(&engine, &source, &settings);
        let mut profile = profile();
        let mut execution = begin(&engine, &mut working, &settings, &mut profile);
        assert_eq!(
            profile.mode,
            Mode::Off,
            "execution temporarily owns the caller profile"
        );
        let before = engine.gpu_activity().submissions;
        if reason != "unfinished" {
            while engine.gpu_activity().submissions == before {
                assert!(
                    step(&engine, &mut working, &mut execution, &|| false).unwrap(),
                    "interruption must leave a partially advanced graph"
                );
            }
        }
        let outcome = match reason {
            "cancel" => step(&engine, &mut working, &mut execution, &|| true).map(|_| ()),
            "failure" => Err("injected job failure".into()),
            _ => Ok(()),
        };
        let result = execution.finish(&engine, &mut working, outcome, &mut profile);
        if reason == "cancel" {
            assert!(matches!(result.unwrap(), PhotoRender::Superseded));
        } else {
            assert!(result.is_err());
        }
        assert_eq!(profile.mode, Mode::Wall);
        assert_eq!(profile.host[0].stage, "caller observation");
        assert!(
            working.reduced(1).unwrap().last_settings.is_none(),
            "an incomplete job cannot commit requested settings"
        );
        let retry = image(
            working
                .render_reduced(&engine, 1, &settings, Purpose::Edit, || false, &mut profile)
                .unwrap()
                .unwrap(),
        );
        let mut ordinary = session(&engine, &source, &settings);
        let expected = image(
            engine
                .render_reduced_photo(
                    &mut ordinary,
                    &settings,
                    &["final"],
                    || false,
                    &mut Profile::default(),
                )
                .unwrap(),
        );
        assert_eq!(
            engine.readback_image(&retry).unwrap(),
            engine.readback_image(&expected).unwrap()
        );
        working.clear().unwrap();
    }
}

#[test]
#[ignore = "gpu originals"]
fn rejected_preparation_preserves_profile_and_releases_claim_for_retry() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let settings = settings();
    let mut ordinary = session(&engine, &source, &settings);
    let expected = image(
        engine
            .render_reduced_photo(
                &mut ordinary,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap(),
    );
    let expected_pixels = engine.readback_image(&expected).unwrap();
    for reason in ["invalid", "prepare-error", "cancel"] {
        let mut working = working(&engine, &source, &settings);
        let mut requested = settings.clone();
        if reason == "invalid" {
            requested.recipe.exposure = f32::NAN;
        } else if reason == "prepare-error" {
            requested.recipe.color_mode = "unavailable-test-color-mode".into();
        }
        let mut profile = profile();
        let before = engine.gpu_activity().submissions;
        let start = engine.begin_render_execution(
            &mut working,
            PhotoKey {
                photo: 1,
                resolution: Resolution::Reduced,
            },
            &requested,
            &["final"],
            &|| reason == "cancel",
            &mut profile,
            None,
        );
        if reason == "cancel" {
            assert!(matches!(start, Ok(RenderExecutionStart::Superseded)));
        } else {
            assert!(start.is_err(), "preparation must reject this request");
        }
        assert_eq!(
            engine.gpu_activity().submissions,
            before,
            "these rejected requests must not start photographic work"
        );
        assert_eq!(profile.mode, Mode::Wall);
        assert_eq!(profile.host[0].stage, "caller observation");
        assert!(working.reduced(1).unwrap().last_settings.is_none());
        let retry = image(
            working
                .render_reduced(&engine, 1, &settings, Purpose::Edit, || false, &mut profile)
                .unwrap()
                .unwrap(),
        );
        assert_eq!(engine.readback_image(&retry).unwrap(), expected_pixels);
        working.clear().unwrap();
    }
}

fn cost(output_bytes: u64, temporary_bytes: u64, released_bytes: u64) -> NodeCost {
    NodeCost {
        allocation: crate::render::allocation::GpuAllocation::new(output_bytes, temporary_bytes)
            .unwrap(),
        released_bytes,
        ..NodeCost::default()
    }
}

#[test]
fn reservation_covers_the_remaining_peak_and_delivery() {
    let reservation = Reservation {
        // The third node's output reuses the scratch the second node released.
        costs: vec![cost(120, 16, 0), cost(240, 32, 120), cost(60, 0, 240)],
        delivery_bytes: 512,
    };
    // Peaks carry 10% headroom for tile padding.
    assert_eq!(
        reservation.remaining_bytes(0),
        Some((120 + 240 + 32) * 11 / 10 + 512)
    );
    assert_eq!(reservation.remaining_bytes(2), Some(60 * 11 / 10 + 512));
    assert_eq!(reservation.remaining_bytes(3), Some(512));
}

#[test]
fn overflowing_reservation_is_unknown() {
    let reservation = Reservation {
        costs: vec![cost(u64::MAX, 0, 0), cost(1, 0, 0)],
        delivery_bytes: 0,
    };
    assert_eq!(reservation.remaining_bytes(0), None);
}

#[test]
#[ignore = "gpu originals"]
fn native_final_matches_ordinary_pixels_geometry_progress_and_reuses_retained_input() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    for quality in [
        super::super::ProcessingQuality::Quality,
        super::super::ProcessingQuality::Speed,
    ] {
        let mut base = settings();
        base.parameters.working_scale = Scale::NATIVE;
        base.parameters.preview_region = Some([600, 600, 800, 800]);
        base.parameters.processing_quality = quality;
        let mut edited = base.clone();
        edited.recipe.exposure = 0.25;
        edited.recipe.reconstruction.as_mut().unwrap().chroma = 1;
        let mut panned = edited.clone();
        panned.parameters.preview_region = Some([900, 700, 1100, 900]);
        let mut ordinary = super::super::NativePhoto::new(source.clone());
        let mut working = WorkingSet::new();
        working
            .insert_native(
                1,
                super::super::NativePhoto::new(source.clone()),
                &engine,
                Purpose::Edit,
            )
            .unwrap();
        for requested in [base, edited, panned] {
            let expected_progress = RefCell::new(Vec::new());
            let mut expected_profile = profile();
            let expected = image(PhotoRender::Rendered(
                engine
                    .render_native_photo_observed(
                        &mut ordinary,
                        &requested,
                        &["final"],
                        || false,
                        &mut expected_profile,
                        Some(&|event| expected_progress.borrow_mut().push(progress(event))),
                    )
                    .unwrap()
                    .unwrap(),
            ));
            let observed_progress = RefCell::new(Vec::new());
            let mut profile = profile();
            let observed = image(
                engine
                    .render_native(
                        &mut working,
                        1,
                        &requested,
                        &["final"],
                        Purpose::Edit,
                        || false,
                        &mut profile,
                        |event| observed_progress.borrow_mut().push(progress(event)),
                    )
                    .unwrap()
                    .unwrap(),
            );
            assert_eq!(
                engine.readback_image(&observed).unwrap(),
                engine.readback_image(&expected).unwrap()
            );
            assert_eq!(observed.description, expected.description);
            assert_eq!(observed.view, expected.view);
            assert_eq!(observed.settings, expected.settings);
            assert_eq!(*observed_progress.borrow(), *expected_progress.borrow());
            assert_eq!(profile.mode, Mode::Wall);
            assert_eq!(profile.host[0].stage, "caller observation");
            assert_eq!(profile.graphs.last().unwrap().requested_roots.len(), 1);
            let expected_stages = native_cache_stages(&expected_profile);
            assert_eq!(
                expected_stages,
                ["prepare session cache", "finish session cache"]
            );
            assert_eq!(native_cache_stages(&profile), expected_stages);
            assert!(working
                .native(1)
                .unwrap()
                .changed_parameters(&requested)
                .is_empty());
            assert_eq!(working.with_native(1, |_| Ok(42)).unwrap(), Some(42));
        }
        working.clear().unwrap();
    }
}

#[test]
#[ignore = "gpu originals"]
fn native_final_missing_failure_and_submitted_cancel_preserve_attempted_settings_and_retry() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let mut settings = settings();
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.preview_region = Some([600, 600, 800, 800]);
    let mut working = WorkingSet::new();
    let mut profile = profile();
    let before = engine.gpu_activity();
    assert!(engine
        .render_native(
            &mut working,
            1,
            &settings,
            &["final"],
            Purpose::Edit,
            || panic!("missing input must not execute"),
            &mut profile,
            |_| panic!("missing input must not report progress"),
        )
        .unwrap()
        .is_none());
    assert_eq!(engine.gpu_activity().submissions, before.submissions);
    assert_eq!(profile.host.len(), 1);
    assert!(native_cache_stages(&profile).is_empty());
    working
        .insert_native(
            1,
            super::super::NativePhoto::new(source.clone()),
            &engine,
            Purpose::Edit,
        )
        .unwrap();
    for reason in ["invalid", "cancel", "submitted-cancel"] {
        let mut requested = settings.clone();
        if reason == "invalid" {
            requested.recipe.exposure = f32::NAN;
        } else {
            requested.recipe.exposure = 0.75;
            requested.recipe.reconstruction.as_mut().unwrap().chroma = 2;
        }
        let before = engine.gpu_activity().submissions;
        let stages_before = native_cache_stages(&profile).len();
        let result = engine.render_native(
            &mut working,
            1,
            &requested,
            &["final"],
            Purpose::Edit,
            || {
                reason == "cancel"
                    || (reason == "submitted-cancel" && engine.gpu_activity().submissions > before)
            },
            &mut profile,
            |_| {},
        );
        if reason == "invalid" {
            assert!(result.is_err());
            assert!(working
                .native(1)
                .unwrap()
                .last_settings
                .as_ref()
                .unwrap()
                .recipe
                .exposure
                .is_nan());
        } else {
            assert!(matches!(result.unwrap(), Some(PhotoRender::Superseded)));
            assert!(working
                .native(1)
                .unwrap()
                .changed_parameters(&requested)
                .is_empty());
        }
        if reason == "submitted-cancel" {
            assert!(engine.gpu_activity().submissions > before);
        } else {
            assert_eq!(engine.gpu_activity().submissions, before);
        }
        assert_eq!(profile.mode, Mode::Wall);
        assert_eq!(profile.host[0].stage, "caller observation");
        assert_eq!(
            &native_cache_stages(&profile)[stages_before..],
            ["prepare session cache", "finish session cache"],
            "native cache stages must be retained after {reason}",
        );
        assert_eq!(working.with_native(1, |_| Ok(42)).unwrap(), Some(42));
        if reason == "submitted-cancel" {
            let stages_before = native_cache_stages(&profile).len();
            let observed = image(
                engine
                    .render_native(
                        &mut working,
                        1,
                        &requested,
                        &["final"],
                        Purpose::Edit,
                        || false,
                        &mut profile,
                        |_| {},
                    )
                    .unwrap()
                    .unwrap(),
            );
            let mut ordinary = super::super::NativePhoto::new(source.clone());
            let expected = image(PhotoRender::Rendered(
                engine
                    .render_native_photo(
                        &mut ordinary,
                        &requested,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap(),
            ));
            assert_eq!(
                engine.readback_image(&observed).unwrap(),
                engine.readback_image(&expected).unwrap()
            );
            assert_eq!(observed.description, expected.description);
            assert_eq!(observed.view, expected.view);
            assert_eq!(observed.settings, expected.settings);
            assert_eq!(
                &native_cache_stages(&profile)[stages_before..],
                ["prepare session cache", "finish session cache"],
            );
        }
    }
    working.clear().unwrap();
}

#[test]
#[ignore = "gpu originals"]
fn view_reservation_follows_the_delivered_grid() {
    let engine = Engine::test_executor();
    let source = Source::open(crate::test_originals().join("sd-quattro-h.x3f")).unwrap();
    let mut working = WorkingSet::new();
    working
        .insert_native(
            1,
            crate::interactive::NativePhoto::new(Arc::new(source)),
            &engine,
            Purpose::Edit,
        )
        .unwrap();
    let key = PhotoKey {
        photo: 1,
        resolution: Resolution::Native,
    };
    let mut profile = Profile::default();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    let reduced = Scale::new(8).unwrap();
    for (target, scale, size) in [
        (
            "highlight-restoration.recovery-mask",
            Scale::NATIVE,
            [600, 400],
        ),
        ("final", reduced, [301, 201]),
        ("final", reduced, [1200, 800]),
    ] {
        settings.parameters.working_scale = scale;
        settings.parameters.output_size = Some(size);
        let RenderExecutionStart::Ready(mut execution) = engine
            .begin_render_execution(
                &mut working,
                key,
                &settings,
                &[target],
                &|| false,
                &mut profile,
                None,
            )
            .unwrap()
        else {
            panic!("native source must be available")
        };
        let delivery = execution.delivery_bytes().unwrap();
        while step_job(&engine, &mut working, &mut execution) {}
        let delivered = image(
            execution
                .finish(&engine, &mut working, Ok(()), &mut profile)
                .unwrap(),
        );
        let before = engine.gpu_activity();
        let texture = engine.view_texture(&delivered, None, &mut profile).unwrap();
        let uniforms = engine.gpu_activity().since(before).uniform_bytes;
        let expected = if target == "final" {
            size
        } else {
            [3328, 2240]
        };
        assert_eq!(delivered.view().extent, expected);
        assert_eq!(texture.description().extent, expected);
        assert_eq!(delivery, texture.description().byte_len() + uniforms);
    }
}

#[test]
#[ignore = "gpu originals"]
fn resolved_warm_chroma_forecast_covers_actual_gpu_allocations_and_transfers_outputs() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let base = settings();
    let mut working = working(&engine, &source, &base);
    image(
        working
            .render_reduced(
                &engine,
                1,
                &base,
                Purpose::Edit,
                || false,
                &mut Profile::default(),
            )
            .unwrap()
            .unwrap(),
    );
    let mut requested = base.clone();
    requested.recipe.reconstruction.as_mut().unwrap().chroma = 1;
    let mut profile = Profile::default();
    let mut execution = begin(&engine, &mut working, &requested, &mut profile);
    let recipe = &execution.recipe;
    let reservation = recipe.reservation.as_ref().expect("resolved continuation");
    let bytes = |cost: &NodeCost| cost.allocation.output_bytes + cost.allocation.temporary_bytes;
    let operations: Vec<_> = reservation
        .costs
        .iter()
        .enumerate()
        .filter(|(_, cost)| bytes(cost) > 0)
        .map(|(index, _)| recipe.prepared.built.graph.nodes[index].operation.kind())
        .collect();
    for audited in ["Texture", "StitchLayers", "Color", "ColorDq", "Tone"] {
        assert!(operations.contains(&audited), "{audited} in {operations:?}");
    }
    let graph_forecast: u64 = reservation.costs.iter().map(bytes).sum();
    let delivery = reservation.delivery_bytes;
    let before = engine.gpu_activity();
    while step(&engine, &mut working, &mut execution, &|| false).unwrap() {
        assert!(execution.future_bytes().is_some());
    }
    assert_eq!(execution.future_bytes(), Some(delivery));
    let activity = engine.gpu_activity().since(before);
    assert!(activity.dispatches > 0);
    let allocated = activity.storage_bytes + activity.upload_bytes + activity.uniform_bytes;
    assert!(
        allocated <= graph_forecast,
        "actual {allocated} exceeds forecast {graph_forecast}"
    );
    let mut retained = crate::recipe::RetainedBytes::default();
    assert!(
        execution.recipe.account(&mut retained),
        "audit every owned graph node, including cached nodes"
    );
    let observed = image(
        execution
            .finish(&engine, &mut working, Ok(()), &mut profile)
            .unwrap(),
    );
    let mut ordinary = session(&engine, &source, &base);
    let expected = image(
        engine
            .render_reduced_photo(
                &mut ordinary,
                &requested,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap(),
    );
    assert_eq!(
        engine.readback_image(&observed).unwrap(),
        engine.readback_image(&expected).unwrap()
    );
    assert_eq!(observed.description, expected.description);
    assert_eq!(observed.view, expected.view);
    working.clear().unwrap();
}

#[test]
#[ignore = "gpu originals"]
fn estimates_exist_for_every_family_and_view_and_cover_measured_peaks() {
    let root = crate::test_originals();
    let engine = Engine::new().unwrap();
    let key = PhotoKey {
        photo: 1,
        resolution: Resolution::Native,
    };
    for name in ["sd14", "blue-parking-sign", "dp0-quattro", "sd-quattro-h"] {
        let source = Arc::new(Source::open(root.join(format!("{name}.x3f"))).unwrap());
        let mut views = vec![(Scale::new(4).unwrap(), None)];
        let mut regional = RenderRequest::new("Sunlight", "Standard");
        regional.parameters.preview_region = Some([256, 256, 768, 768]);
        if regional.regional_preview_available(&source.metadata) {
            views.push((Scale::NATIVE, regional.parameters.preview_region));
        }
        for (scale, region) in views {
            let mut settings = RenderRequest::new("Sunlight", "Standard");
            settings.parameters.working_scale = scale;
            settings.parameters.preview_region = region;
            let started: Vec<_> = [Mode::Off, Mode::Wall]
                .into_iter()
                .map(|mode| {
                    let mut working = WorkingSet::new();
                    working
                        .insert_native(
                            1,
                            crate::interactive::NativePhoto::new(source.clone()),
                            &engine,
                            Purpose::Edit,
                        )
                        .unwrap();
                    let mut profile = Profile::new(mode);
                    let RenderExecutionStart::Ready(execution) = engine
                        .begin_render_execution(
                            &mut working,
                            key,
                            &settings,
                            &["final"],
                            &|| false,
                            &mut profile,
                            None,
                        )
                        .unwrap()
                    else {
                        panic!("{name}: retained native session")
                    };
                    let estimate = execution
                        .recipe
                        .future_bytes()
                        .unwrap_or_else(|| panic!("{name} {scale:?} {region:?}: no estimate"));
                    (working, profile, execution, estimate)
                })
                .collect();
            assert_eq!(
                started[0].3, started[1].3,
                "{name}: profiling changed the estimate"
            );
            for (mut working, mut profile, mut execution, estimate) in started {
                while step(&engine, &mut working, &mut execution, &|| false).unwrap() {}
                // Wall profiling records live buffer bytes at node boundaries.
                let nodes = &execution.recipe.profile.nodes;
                if let Some(first) = nodes.first() {
                    let start = first.memory_before.union_bytes;
                    let grown = nodes
                        .iter()
                        .map(|node| node.memory_after_publication.union_bytes)
                        .max()
                        .unwrap()
                        .saturating_sub(start);
                    assert!(
                        estimate >= grown,
                        "{name} {scale:?} {region:?}: estimate {estimate} below measured {grown}"
                    );
                }
                image(
                    execution
                        .finish(&engine, &mut working, Ok(()), &mut profile)
                        .unwrap(),
                );
            }
        }
    }
}

/// Whether `result` failed because its GPU work did not run.
#[cfg(macos)]
fn did_not_run<T>(result: crate::source::Result<T>) -> bool {
    result.is_err_and(|error| crate::gpu::work_failed(error.as_ref()))
}

/// A bare graph whose GPU work did not run is neither kept nor delivered:
/// preparation keeps no sensor data from it, and an export encodes nothing
/// from it.
#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_graph_whose_work_did_not_run_is_not_kept_or_encoded() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let settings = settings();
    engine.gpu.fail_submission(1);
    assert!(did_not_run(engine.prepare_reduced_photo(
        source.clone(),
        &settings,
        || false,
        &mut Profile::default()
    )));
    // Cancelled after its failed first submission, it still fails for the
    // work that did not run.
    let submissions = engine.gpu_activity().submissions;
    engine.gpu.fail_submission(1);
    assert!(did_not_run(engine.prepare_reduced_photo(
        source.clone(),
        &settings,
        || engine.gpu_activity().submissions > submissions,
        &mut Profile::default()
    )));
    let mut photo = session(&engine, &source, &settings);
    let rendered = image(
        engine
            .render_reduced_photo(
                &mut photo,
                &settings,
                &["final"],
                || false,
                &mut Profile::default(),
            )
            .unwrap(),
    );
    engine.gpu.fail_submission(1);
    assert!(did_not_run(
        engine.encode_image(&rendered, &mut Profile::default())
    ));
}

/// A native render run alone, as a color pick is, keeps none of the stages
/// it stored when its GPU work did not run.
#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_native_render_whose_work_did_not_run_keeps_none_of_its_stages() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let mut settings = settings();
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.preview_region = Some([600, 600, 800, 800]);
    let mut photo = super::super::NativePhoto::new(source);
    engine.gpu.fail_submission(1);
    assert!(did_not_run(engine.render_native_photo(
        &mut photo,
        &settings,
        &["final"],
        || false,
        &mut Profile::default(),
    )));
    assert!(photo.checkpoints().entries.is_empty());
}

/// Compare the largest allocation of each operation with its largest estimate.
#[test]
#[ignore = "gpu originals"]
fn a_repeat_render_is_planned_at_least_what_each_node_kind_took() {
    let engine = Engine::new().unwrap();
    let source = fixture();
    let key = PhotoKey {
        photo: 1,
        resolution: Resolution::Native,
    };
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.parameters.working_scale = Scale::new(2).unwrap();
    settings.recipe.reconstruction = Some(Default::default());
    let render = || {
        engine.release_reuse_storage();
        let mut working = WorkingSet::new();
        working
            .insert_native(
                1,
                crate::interactive::NativePhoto::new(source.clone()),
                &engine,
                Purpose::Edit,
            )
            .unwrap();
        let mut profile = profile();
        let RenderExecutionStart::Ready(mut execution) = engine
            .begin_render_execution(
                &mut working,
                key,
                &settings,
                &["final"],
                &|| false,
                &mut profile,
                None,
            )
            .unwrap()
        else {
            panic!("retained native session")
        };
        let costs = execution.recipe.reservation.as_ref().unwrap().costs.clone();
        let kinds: Vec<_> = execution
            .recipe
            .prepared
            .built
            .graph
            .nodes
            .iter()
            .map(|node| node.operation.kind())
            .collect();
        let window = engine.gpu_memory_window();
        while step_job(&engine, &mut working, &mut execution) {}
        let report = window.report();
        image(
            execution
                .finish(&engine, &mut working, Ok(()), &mut profile)
                .unwrap(),
        );
        (costs, kinds, report)
    };
    let (first, _, _) = render();
    let (costs, kinds, report) = render();
    assert_eq!(costs, first, "estimates changed after rendering");
    let mut planned = HashMap::<&str, u64>::new();
    for (cost, kind) in costs.iter().zip(&kinds) {
        if cost.input_extent.is_some() {
            let bytes = cost.allocation.output_bytes + cost.allocation.temporary_bytes;
            let most = planned.entry(kind).or_default();
            *most = (*most).max(bytes);
        }
    }
    let short: Vec<_> = planned
        .into_iter()
        .map(|(kind, planned)| (kind, planned, report.node(kind).map_or(0, |n| n.peak_bytes)))
        .filter(|(_, planned, took)| planned < took)
        .collect();
    assert!(short.is_empty(), "planned below taken: {short:?}");
}

#[cfg(macos)]
mod publication {
    use super::*;

    #[derive(Clone, Copy)]
    enum End {
        Cancel,
        CancelFailed,
        DropFailed,
        WrongEngine,
    }

    fn check(end: End) {
        let engine = Engine::new().unwrap();
        let settings = settings();
        let mut working = working(&engine, &fixture(), &settings);
        let ready = buffers(&working, 1);
        let mut caller = profile();
        let mut job = begin(&engine, &mut working, &settings, &mut caller);
        let failed = !matches!(end, End::Cancel);
        if failed {
            engine.gpu.fail_submission(1);
        }

        // Stop after producing restart inputs but before the final stage.
        let remaining = std::cell::Cell::new(usize::MAX);
        while remaining.get() > 1 {
            let tick = engine.tick();
            assert!(job.step(&engine, &mut working, &|| false).unwrap());
            job.complete_tick(tick.complete(None).unwrap(), &|event| {
                let (done, total) = progress(event);
                remaining.set(total - done);
            });
        }
        assert!(job.last_submission().is_some());
        match end {
            End::DropFailed => {
                drop(job);
                // An immediately superseded start has no work of its own to retire.
                let cancelled = working
                    .render_reduced(
                        &engine,
                        1,
                        &settings,
                        Purpose::Edit,
                        || true,
                        &mut profile(),
                    )
                    .unwrap();
                assert!(matches!(cancelled, Some(PhotoRender::Superseded)));
            }
            End::WrongEngine => {
                let other = Engine::new().unwrap();
                assert!(job
                    .finish(&other, &mut working, Err(Box::new(Superseded)), &mut caller)
                    .is_err());
            }
            End::Cancel | End::CancelFailed => {
                let result = job.finish(
                    &engine,
                    &mut working,
                    Err(Box::new(Superseded)),
                    &mut caller,
                );
                if failed {
                    assert!(did_not_run(result));
                } else {
                    assert!(matches!(result.unwrap(), PhotoRender::Superseded));
                }
            }
        }
        assert!(!engine.gpu.has_unfinished_work());
        assert_eq!(
            engine.priority().failed_command_buffers(),
            u64::from(failed)
        );

        if failed {
            assert_eq!(buffers(&working, 1), ready);
        } else {
            // A later failed edit must leave the cancelled render's valid progress intact.
            let saved = buffers(&working, 1);
            assert!(saved.len() > ready.len());
            let mut edited = settings.clone();
            edited.recipe.exposure += 1.;
            engine.gpu.fail_submission(1);
            assert!(did_not_run(working.render_reduced(
                &engine,
                1,
                &edited,
                Purpose::Edit,
                || false,
                &mut profile()
            )));
            assert_eq!(buffers(&working, 1), saved);
        }

        let mut retry = profile();
        let result = working
            .render_reduced(&engine, 1, &settings, Purpose::Edit, || false, &mut retry)
            .unwrap();
        assert!(matches!(result, Some(PhotoRender::Rendered(_))));
        // Metal can write correct pixels even on a marked submission. Check actual reuse.
        let mut hits = retry
            .nodes
            .iter()
            .flat_map(|node| &node.outputs)
            .filter(|output| output.required && output.cached_available)
            .map(|output| output.resource.as_ref().unwrap())
            .peekable();
        assert!(
            hits.peek().is_some(),
            "the prepared photo must supply inputs"
        );
        let reused_progress = hits.any(|resource| {
            !ready
                .iter()
                .any(|&(id, _)| id == (resource.allocation_id, resource.generation))
        });
        assert_eq!(reused_progress, !failed);
    }

    #[test]
    #[ignore = "gpu originals macos"]
    fn dropping_failed_work_before_a_cancelled_start() {
        check(End::DropFailed);
    }

    #[test]
    #[ignore = "gpu originals macos"]
    fn finishing_failed_work_with_another_engine() {
        check(End::WrongEngine);
    }

    #[test]
    #[ignore = "gpu originals macos"]
    fn cancellation_keeps_only_valid_progress() {
        check(End::Cancel);
        check(End::CancelFailed);
    }
}
