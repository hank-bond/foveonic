//! Checks shared frontend reservations and coordinated pressure across processing owners.

use super::*;
use crate::{
    inspection::Content,
    profile::Profile,
    render::{NativePhoto, Purpose, Resolution},
    source::Source,
};
use std::sync::Arc;

#[test]
fn merging_shared_snapshots_preserves_unique_metadata_and_excludes_exclusive_pools() {
    let metadata = Arc::new(crate::source::Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [1, 1],
        Default::default(),
    ));
    let mut first = MemoryReservation::default();
    first.add_metadata(&metadata);
    first.exclusive_gpu_bytes = 123;
    let mut second = MemoryReservation::default();
    second.add_metadata(&metadata);
    second.exclusive_gpu_bytes = 456;
    first.extend_shared(&second);
    first.extend_shared(&second);
    assert_eq!(first.metadata.len(), 1);
    assert!(Arc::ptr_eq(&first.metadata[0], &metadata));
    assert_eq!(first.exclusive_bytes(), 123);
}

#[test]
fn decoded_source_reservations_deduplicate_by_allocation_not_origin() {
    let metadata = Arc::new(crate::source::Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [1, 1],
        Default::default(),
    ));
    let make = || {
        Arc::new(Source {
            origin: Default::default(),
            metadata: metadata.clone(),
            pixels: vec![1., 2., 3.].into(),
            storage: crate::source::SourceStorage::InterleavedRgb,
            camf: vec![],
            timings: vec![],
        })
    };
    let first = make();
    let second = make();
    let mut reservation = MemoryReservation::default();
    reservation.add_source(&first);
    reservation.add_source(&first.clone());
    reservation.add_source(&second);
    assert_eq!(reservation.sources.len(), 2);
    assert_eq!(reservation.metadata.len(), 1);
    let mut retained = RetainedBytes::default();
    // Model a native owner without a GPU or a photographic fixture.
    let session = NativePhoto::new(first.clone());
    session.account_memory(&mut retained);
    for source in &reservation.sources {
        retained.owner(source.clone(), source.retained_source_bytes() as usize);
    }
    assert_eq!(
        retained.bytes() as u64,
        first.retained_source_bytes() + second.retained_source_bytes() + metadata.retained_bytes()
    );
}

#[test]
#[ignore = "requires GPU and SMALL_PREVIEW_X3F"]
fn shared_reservations_and_processing_owners_are_counted_once() {
    let source = Arc::new(
        Source::open(
            std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
                .join("blue-parking-sign.x3f"),
        )
        .unwrap(),
    );
    let engine = Engine::test_executor();
    let mut settings = super::super::Settings::new("Sunlight", "Standard");
    settings.parameters.working_scale = super::super::Scale::new(8).unwrap();
    let mut native = NativePhoto::new(source.clone());
    let Content::Image(image) = engine
        .render_native_photo(
            &mut native,
            &settings,
            &["linear.base"],
            || false,
            &mut Profile::default(),
        )
        .unwrap()
        .unwrap()
        .remove(0)
        .content
    else {
        panic!("image")
    };
    assert!(native
        .cache
        .buffers()
        .any(|buffer| buffer.shares_storage(&image.buffer)));
    let mut reduced = WorkingSet::new();
    let empty = MemoryReservation::default();
    reduced
        .insert_native(1, native, &engine, Purpose::Edit)
        .unwrap();
    let baseline = engine.memory_resources(&reduced, &empty);
    let mut reservation = MemoryReservation::default();
    reservation.add_image(&image);
    reservation.add_image(&image.clone());
    reservation.add_metadata(&source.metadata);
    reservation.add_source(&source);
    let mut another = reservation.clone();
    another.exclusive_gpu_bytes = 9999;
    reservation.extend_shared(&another);
    reservation.exclusive_gpu_bytes = 1234;
    let shared = engine.memory_resources(&reduced, &reservation);
    assert_eq!(shared.cpu_bytes, baseline.cpu_bytes);
    // The exclusive pool here is GPU memory.
    assert_eq!(shared.gpu_bytes, baseline.gpu_bytes + 1234);
    assert_eq!(shared.total_bytes, baseline.total_bytes + 1234);

    let super::super::ReducedPreparation::Prepared(session) = engine
        .prepare_reduced_photo(source.clone(), &settings, || false, &mut Profile::default())
        .unwrap()
    else {
        panic!("preparation")
    };
    let reduced_cpu = session.retained_cpu_bytes();
    reduced
        .insert_reduced(1, session, &engine, Purpose::Edit)
        .unwrap();
    let combined = engine.memory_resources(&reduced, &reservation);
    assert!(
        combined.cpu_bytes < shared.cpu_bytes + reduced_cpu,
        "Native and reduced owners share the metadata allocation"
    );
    let bytes = engine.readback_image(&image).unwrap();
    // A guard keeps the reduced photo while the native one is evicted.
    let in_use = reduced
        .guard(PhotoKey {
            photo: 1,
            resolution: Resolution::Reduced,
        })
        .unwrap();
    let trim = engine.trim_memory(&mut reduced, 0, &reservation);
    drop(in_use);
    assert_eq!(
        trim.evicted_photos,
        vec![PhotoKey {
            photo: 1,
            resolution: Resolution::Native
        }]
    );
    assert_eq!(trim.over_target_bytes, trim.resources.total_bytes);
    assert!(trim.over_target_bytes >= source.retained_source_bytes() + 1234);
    assert_eq!(engine.readback_image(&image).unwrap(), bytes);
    assert!(
        matches!(
            reduced
                .render_reduced(
                    &engine,
                    1,
                    &settings,
                    Purpose::Edit,
                    || false,
                    &mut Profile::default()
                )
                .unwrap(),
            Some(super::super::PhotoRender::Rendered(_))
        ),
        "reduced sensor data needs no file"
    );
}

#[test]
#[ignore = "requires GPU and SMALL_PREVIEW_X3F"]
fn target_evicts_the_least_recent_photo_first() {
    let engine = Engine::test_executor();
    let path = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
        .join("blue-parking-sign.x3f");
    let mut settings = super::super::Settings::new("Sunlight", "Standard");
    settings.parameters.working_scale = super::super::Scale::new(8).unwrap();
    let mut reduced = WorkingSet::new();
    for id in [1, 2] {
        let super::super::ReducedPreparation::Prepared(session) = engine
            .prepare_reduced_photo(
                Source::open(&path).unwrap(),
                &settings,
                || false,
                &mut Profile::default(),
            )
            .unwrap()
        else {
            panic!("preparation")
        };
        reduced
            .insert_reduced(id, session, &engine, Purpose::Edit)
            .unwrap();
    }
    let reservation = MemoryReservation::default();
    let before = engine.memory_resources(&reduced, &reservation);
    let target = reduced.most_recent_bytes() + 1024 * 1024;
    assert!(before.total_bytes > target);
    let trim = engine.trim_memory(&mut reduced, target, &reservation);
    assert_eq!(
        trim.evicted_photos,
        vec![PhotoKey {
            photo: 1,
            resolution: Resolution::Reduced
        }]
    );
    assert!(reduced.contains(PhotoKey {
        photo: 2,
        resolution: Resolution::Reduced
    }));
    assert_eq!(trim.over_target_bytes, 0);
    assert!(trim.resources.total_bytes < before.total_bytes);
    assert!(matches!(
        reduced
            .render_reduced(
                &engine,
                2,
                &settings,
                Purpose::Edit,
                || false,
                &mut Profile::default()
            )
            .unwrap(),
        Some(super::super::PhotoRender::Rendered(_))
    ));
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn trimming_over_target_drops_spare_and_within_target_keeps_it() {
    const MIB: u64 = 1 << 20;
    // A fresh engine: tests that share one executor also share its spare.
    let engine = Engine::new().unwrap();
    let mut working = WorkingSet::new();
    let job = engine.gpu.reuse_scope();
    drop(
        engine
            .gpu
            .test_context()
            .storage("released by the job", 4 * MIB)
            .unwrap(),
    );
    assert_eq!(engine.gpu.spare_bytes(), 4 * MIB);
    let held = MemoryReservation {
        exclusive_gpu_bytes: 10,
        ..Default::default()
    };
    // Spare is resident, so the target has to hold it beside what is retained.
    let total = engine.memory_resources(&working, &held).total_bytes + 4 * MIB;
    engine.trim_memory(&mut working, total, &held);
    assert_eq!(
        engine.gpu.spare_bytes(),
        4 * MIB,
        "at the target, spare stays"
    );
    let trim = engine.trim_memory(&mut working, total - 1, &held);
    assert_eq!(engine.gpu.spare_bytes(), 0);
    assert_eq!(trim.over_target_bytes, 0);
    drop(job);

    // Same contract when idle (no active ReuseScope): warm idle spare stays
    // within target and drops immediately when over target.
    drop(
        engine
            .gpu
            .test_context()
            .output_storage("warm idle spare", 4 * MIB)
            .unwrap(),
    );
    assert_eq!(engine.gpu.spare_bytes(), 4 * MIB);
    engine.trim_memory(&mut working, total, &held);
    assert_eq!(engine.gpu.spare_bytes(), 4 * MIB);
    engine.trim_memory(&mut working, total - 1, &held);
    assert_eq!(engine.gpu.spare_bytes(), 0);
}

#[test]
#[ignore = "requires GPU and SMALL_PREVIEW_X3F"]
fn storage_evicted_while_a_job_runs_does_not_stay_as_spare() {
    const MIB: u64 = 1 << 20;
    let engine = Engine::new().unwrap();
    let path = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
        .join("blue-parking-sign.x3f");
    let mut settings = super::super::Settings::new("Sunlight", "Standard");
    // Large enough that the photo's checkpoints are storage the recycler keeps.
    settings.parameters.working_scale = super::super::Scale::new(2).unwrap();
    let mut reduced = WorkingSet::new();
    for id in [1, 2] {
        let super::super::ReducedPreparation::Prepared(session) = engine
            .prepare_reduced_photo(
                Source::open(&path).unwrap(),
                &settings,
                || false,
                &mut Profile::default(),
            )
            .unwrap()
        else {
            panic!("preparation")
        };
        reduced
            .insert_reduced(id, session, &engine, Purpose::Edit)
            .unwrap();
    }
    assert!(
        reduced
            .memory_buffers()
            .any(|buffer| buffer.capacity() >= MIB),
        "the fixture must hold storage large enough to recycle"
    );
    // Another photo's job is still running when memory is trimmed.
    let running = engine.gpu.reuse_scope();
    let reservation = MemoryReservation::default();
    let target = reduced.most_recent_bytes() + MIB;
    let trim = engine.trim_memory(&mut reduced, target, &reservation);
    assert_eq!(
        trim.evicted_photos,
        vec![PhotoKey {
            photo: 1,
            resolution: Resolution::Reduced
        }]
    );
    assert_eq!(
        engine.gpu.spare_bytes(),
        0,
        "evicted storage must leave memory, not wait as spare"
    );
    drop(running);
}

#[test]
#[ignore = "requires GPU and FOVEONIC_FIXTURE_DIR"]
fn native_fine_edits_keep_their_restart_frontier_under_memory_pressure() {
    let path = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
        .join("blue-parking-sign.x3f");
    let source = Arc::new(Source::open(path).unwrap());
    let engine = Engine::test_executor();
    let mut reduced = WorkingSet::new();
    reduced
        .insert_native(1, NativePhoto::new(source.clone()), &engine, Purpose::Edit)
        .unwrap();
    let key = PhotoKey {
        photo: 1,
        resolution: Resolution::Native,
    };
    reduced.set_eviction_protected([key]);
    let mut settings = super::super::Settings::new("Sunlight", "Standard");
    settings.reconstruction = Some(Default::default());
    settings.sharpen_amount = Some(0.75);
    for (step, fine) in [1., 0.1, 0.15, 0.2].into_iter().enumerate() {
        settings.reconstruction.as_mut().unwrap().texture.fine = fine;
        let mut profile = Profile::new(crate::profile::Mode::Wall);
        let Some(super::super::PhotoRender::Rendered(mut artifacts)) =
            super::super::driver::render_working_photo(
                &engine,
                &mut reduced,
                key,
                &settings,
                &["final"],
                Purpose::Edit,
                &|| false,
                &mut profile,
                None,
            )
            .unwrap()
        else {
            panic!("render")
        };
        let Content::Image(image) = artifacts.remove(0).content else {
            panic!("image")
        };
        if step >= 2 {
            assert!(
                profile.nodes.iter().all(|node| !node.executed
                    || !matches!(
                        node.operation,
                        "Source" | "NoiseBase" | "Column" | "Ratio" | "Pattern"
                    )),
                "warmed Fine edits must reuse their unchanged input cut: {:?}",
                profile.nodes
            );
        }
        let mut reservation = MemoryReservation::default();
        reservation.add_image(&image);
        // A target too small for the protected photo reports the overage rather
        // than dropping the latest edit's inputs after every render.
        let trim = engine.trim_memory(&mut reduced, 0, &reservation);
        assert!(trim.over_target_bytes > 0);
        if step == 3 {
            let fresh = engine
                .render(&source, &settings, &mut Profile::default())
                .unwrap();
            assert_eq!(
                engine.readback_image(&image).unwrap(),
                engine.readback_image(&fresh).unwrap()
            );
        }
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn protected_photo_keeps_optional_checkpoints_until_unprotected_photos_leave() {
    const CHECKPOINT_BYTES: usize = 4096;
    let engine = Engine::test_executor();
    let make_source = || {
        Arc::new(Source {
            origin: Default::default(),
            metadata: Arc::new(crate::source::Metadata::synthetic(
                crate::source::ProcessingFamily::Merrill,
                [1, 1],
                Default::default(),
            )),
            pixels: vec![1., 2., 3.].into(),
            storage: crate::source::SourceStorage::InterleavedRgb,
            camf: vec![],
            timings: vec![],
        })
    };
    let mut working = WorkingSet::new();
    let mut active = NativePhoto::new(make_source());
    active.cache = crate::interactive::cache_tests::optional_entries(
        &engine.gpu,
        &engine.owner,
        &["old", "newer"],
        CHECKPOINT_BYTES,
    );
    let mut background = NativePhoto::new(make_source());
    background.cache = crate::interactive::cache_tests::optional_entries(
        &engine.gpu,
        &engine.owner,
        &["old"],
        CHECKPOINT_BYTES,
    );
    working
        .insert_native(1, active, &engine, Purpose::Edit)
        .unwrap();
    working
        .insert_native(2, background, &engine, Purpose::View)
        .unwrap();
    let protected_key = PhotoKey {
        photo: 1,
        resolution: Resolution::Native,
    };
    let unprotected_key = PhotoKey {
        photo: 2,
        resolution: Resolution::Native,
    };
    working.set_eviction_protected([protected_key]);
    let reservation = MemoryReservation::default();
    let before = engine.memory_resources(&working, &reservation);

    // 1. Pressure small enough to be absorbed by the unprotected photo's optional checkpoint
    //    leaves both photos resident and the protected photo's optional checkpoints intact.
    let target_after_unprotected_opt = before.total_bytes - CHECKPOINT_BYTES as u64;
    let trim = engine.trim_memory(&mut working, target_after_unprotected_opt, &reservation);
    assert!(trim.evicted_photos.is_empty());
    assert_eq!(working.native(2).unwrap().cache.optional_bytes(), 0);
    assert_eq!(
        working.native(1).unwrap().cache.optional_bytes(),
        2 * CHECKPOINT_BYTES as u64,
        "protected photo keeps its optional checkpoints while unprotected optional checkpoints exist"
    );

    // 2. Deeper pressure evicts the unprotected photo before touching the protected photo's
    //    optional checkpoints.
    let after_first = engine.memory_resources(&working, &reservation);
    let trim = engine.trim_memory(&mut working, after_first.total_bytes - 1, &reservation);
    assert_eq!(trim.evicted_photos, vec![unprotected_key]);
    assert!(!working.contains(unprotected_key));
    assert_eq!(
        working.native(1).unwrap().cache.optional_bytes(),
        2 * CHECKPOINT_BYTES as u64,
        "unprotected photo must leave before protected photo loses optional checkpoints"
    );

    // 3. A guarded, eviction-protected photo keeps its optional checkpoints even at
    //    target 0; once idle, protected optional checkpoints trim as a last resort.
    let guard = working.guard(protected_key).unwrap();
    let trim = engine.trim_memory(&mut working, 0, &reservation);
    assert!(trim.evicted_photos.is_empty());
    assert!(trim.over_target_bytes > 0);
    assert_eq!(
        working.native(1).unwrap().cache.optional_bytes(),
        2 * CHECKPOINT_BYTES as u64,
        "guarded protected photo must keep its optional checkpoints while executing"
    );
    drop(guard);

    let trim = engine.trim_memory(&mut working, 0, &reservation);
    assert!(trim.evicted_photos.is_empty());
    assert!(trim.over_target_bytes > 0);
    assert!(working.contains(protected_key));
    assert_eq!(working.native(1).unwrap().cache.optional_bytes(), 0);
}

/// After browsing, what is retained usually sits within the spare's size of
/// the target. Trimming then frees only the bytes over the target, oldest
/// first, so the next render still reuses storage.
#[test]
#[ignore = "requires a working GPU adapter"]
fn trimming_frees_only_the_spare_over_the_target() {
    const BUFFER: u64 = 8 << 20;
    let engine = Engine::new().unwrap();
    let mut working = WorkingSet::new();
    let reservation = MemoryReservation::default();
    let retained = engine.memory_resources(&working, &reservation).total_bytes;
    {
        let _job = engine.gpu.reuse_scope();
        let buffers: Vec<_> = (0..4)
            .map(|_| {
                engine
                    .gpu
                    .test_context()
                    .output_storage("released by the job", BUFFER)
                    .unwrap()
            })
            .collect();
        drop(buffers);
    }
    assert_eq!(engine.gpu.spare_bytes(), 4 * BUFFER);
    // Room for two and a half of the four spare buffers.
    let target = retained + 2 * BUFFER + BUFFER / 2;
    let trim = engine.trim_memory(&mut working, target, &reservation);
    assert_eq!(trim.over_target_bytes, 0);
    assert_eq!(engine.gpu.spare_bytes(), 2 * BUFFER);
    let reused = engine.gpu.activity().reused_bytes;
    drop(
        engine
            .gpu
            .test_context()
            .output_storage("next render", BUFFER)
            .unwrap(),
    );
    assert_eq!(engine.gpu.activity().reused_bytes, reused + BUFFER);
}

/// Photos each holding a patch and a whole image from several edits, so a
/// trim has many optional versions, restart inputs and photos to release.
fn edited_photos(engine: &Engine, photos: u64) -> WorkingSet {
    let mut working = WorkingSet::new();
    let base = super::super::driver::tests::settings();
    for photo in 1..=photos {
        let source = super::super::driver::tests::fixture();
        working
            .insert_native(
                photo,
                NativePhoto::new(source.clone()),
                engine,
                Purpose::Edit,
            )
            .unwrap();
        let super::super::ReducedPreparation::Prepared(session) = engine
            .prepare_reduced_photo(source, &base, || false, &mut Profile::default())
            .unwrap()
        else {
            panic!("preparation")
        };
        working
            .insert_reduced(photo, session, engine, Purpose::Edit)
            .unwrap();
        for chroma in 0..3 {
            let mut whole = base.clone();
            whole.exposure = chroma as f32 * 0.1;
            whole.reconstruction.as_mut().unwrap().chroma = chroma;
            let mut patch = whole.clone();
            patch.parameters.working_scale = super::super::Scale::NATIVE;
            patch.parameters.preview_region = Some([600, 600, 1200, 900]);
            engine
                .render_native(
                    &mut working,
                    photo,
                    &patch,
                    &["final"],
                    Purpose::Edit,
                    || false,
                    &mut Profile::default(),
                    |_| {},
                )
                .unwrap();
            working
                .render_reduced(
                    engine,
                    photo,
                    &whole,
                    Purpose::Edit,
                    || false,
                    &mut Profile::default(),
                )
                .unwrap();
        }
    }
    working
}

/// The owner's traces showed trims of 100-700 ms on the render thread: every
/// step walked everything retained again. A trim walks memory a few times,
/// however many steps it takes, and still stops at the limit.
#[test]
#[ignore = "requires GPU and FOVEONIC_FIXTURE_DIR with the pinned Merrill example"]
fn a_trim_walks_memory_a_few_times_however_many_steps_it_takes() {
    let engine = Engine::new().unwrap();
    let mut working = edited_photos(&engine, 4);
    let empty = MemoryReservation::default();
    let before = engine.memory_resources(&working, &empty).total_bytes;
    let buffers = working.memory_buffers().count();
    let limit = before / 3;
    let walks = WALKS.with(|walks| walks.get());
    let trim = engine.trim_memory(&mut working, limit, &empty);
    let walked = WALKS.with(|walks| walks.get()) - walks;
    let released = buffers - working.memory_buffers().count();
    assert!(trim.resources.total_bytes <= limit);
    assert_eq!(
        trim.resources,
        engine.memory_resources(&working, &empty),
        "the trim reports what is retained"
    );
    // Walking after every step took a walk per released buffer and more.
    // Steps near the limit still walk when their bound exceeds what they
    // free, as a restart input whose storage is shared does.
    assert!(released > 20, "the trim took many steps: {released}");
    assert!(
        walked * 2 < released as u64,
        "{walked} walks for {released} released buffers"
    );
}

/// Trim to `limit`, recording what each step stated and freed.
fn observed_trim(engine: &Engine, working: &mut WorkingSet, limit: u64) -> (u64, Vec<super::Step>) {
    super::PER_STEP.with(|steps| *steps.borrow_mut() = Some(Vec::new()));
    let trim = engine.trim_memory(working, limit, &MemoryReservation::default());
    let steps = super::PER_STEP.with(|steps| steps.borrow_mut().take().unwrap());
    (trim.resources.total_bytes, steps)
}

/// A trim walks memory again only once the bounds its steps state could
/// have met the limit. A bound below what its step frees lets the trim take
/// one step more than walking after every step would: a restart input or a
/// photo that should have stayed.
#[test]
#[ignore = "requires GPU and FOVEONIC_FIXTURE_DIR with the pinned Merrill example"]
fn every_trim_step_states_at_least_what_it_frees_and_the_trim_stops_where_walking_each_step_would()
{
    for share in [3, 2] {
        let engine = Engine::new().unwrap();
        let mut working = edited_photos(&engine, 3);
        let start = engine
            .memory_resources(&working, &MemoryReservation::default())
            .total_bytes;
        let limit = start / share;
        let (total, steps) = observed_trim(&engine, &mut working, limit);
        assert!(steps.len() > 10, "{} steps", steps.len());
        for step in &steps {
            assert!(step.bound >= step.freed, "{step:?}");
        }
        let (last, earlier) = steps.split_last().unwrap();
        assert!(
            earlier.iter().all(|step| step.after > limit),
            "a step before the last already met the limit"
        );
        assert_eq!(total, last.after);
        assert!(total <= limit);
    }
}

/// A cached image's reservation bounds what dropping it frees, which the
/// scheduler subtracts before walking memory again.
#[test]
#[ignore = "requires a GPU"]
fn a_reservation_bounds_what_releasing_it_frees() {
    let engine = Engine::test_executor();
    let working = WorkingSet::new();
    let mut reservation = MemoryReservation::default();
    let buffer = engine
        .gpu
        .test_context()
        .upload("cached image", &[1_f32; 64])
        .unwrap();
    reservation.add_buffer(&buffer);
    let empty = MemoryReservation::default();
    let freed = engine.memory_resources(&working, &reservation).total_bytes
        - engine.memory_resources(&working, &empty).total_bytes;
    assert!(
        reservation.bytes() >= freed,
        "{} < {freed}",
        reservation.bytes()
    );
}

/// The process's physical footprint and its peak so far. On macOS it counts
/// Metal memory, so it covers both the CPU and GPU sides of the target.
#[cfg(macos)]
fn footprint() -> (u64, u64) {
    // SAFETY: the buffer is a zeroed rusage_info_v4, which this flavor fills.
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        let read = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        );
        assert_eq!(read, 0, "proc_pid_rusage");
        (info.ri_phys_footprint, info.ri_lifetime_max_phys_footprint)
    }
}

/// What the engine counts against the target matches what the process holds
/// once trimming has settled, to within [`UNCOUNTED_ALLOWANCE`]. Native photos
/// are edited in turn past a 3 GiB target, so trimming evicts. The peak during
/// a render is printed: it is a measurement, not a limit.
#[test]
#[cfg(macos)]
#[ignore = "requires GPU and FOVEONIC_FIXTURE_DIR; run alone, since it reads the process footprint"]
fn counted_memory_matches_the_process_footprint() {
    const GIB: f64 = (1u64 << 30) as f64;
    const TARGET: u64 = 3 << 30;
    /// Metal gives freed memory back a little after its buffers are released.
    const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);
    /// Footprint the engine may hold beyond what it counts: allocator and
    /// driver bookkeeping. Measured 0.00-0.17 GiB on an M1 Pro.
    const UNCOUNTED_ALLOWANCE: u64 = 256 << 20;
    let directory = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let photos = [
        "blue-parking-sign.x3f",
        "glossy-leaves-and-buds.x3f",
        "merrill-hazy-coast.x3f",
        "rocks-and-tree-shadows.x3f",
        "sunlit-metal-latch.x3f",
        "turquoise-still-life.x3f",
    ];
    let engine = Engine::new().unwrap();
    let mut working = WorkingSet::new();
    let mut settings = super::super::Settings::new("Sunlight", "Standard");
    settings.sharpen_amount = Some(0.75);
    let mut images = Vec::new();
    let mut baseline = None;
    for (index, name) in photos.iter().enumerate() {
        let photo = index as u64 + 1;
        let source = Arc::new(Source::open(directory.join(name)).unwrap());
        working
            .insert_native(photo, NativePhoto::new(source), &engine, Purpose::Edit)
            .unwrap();
        let key = PhotoKey {
            photo,
            resolution: Resolution::Native,
        };
        working.set_eviction_protected([key]);
        let Some(super::super::PhotoRender::Rendered(mut artifacts)) =
            super::super::driver::render_working_photo(
                &engine,
                &mut working,
                key,
                &settings,
                &["final"],
                Purpose::Edit,
                &|| false,
                &mut Profile::default(),
                None,
            )
            .unwrap()
        else {
            panic!("render")
        };
        let Content::Image(image) = artifacts.remove(0).content else {
            panic!("image")
        };
        images.push(image);
        let mut reservation = MemoryReservation::default();
        for image in &images {
            reservation.add_image(image);
        }
        let trim = engine.trim_memory(&mut working, TARGET, &reservation);
        let counted = trim.resources.total_bytes + engine.gpu.kept_for_reuse_bytes();
        engine.gpu.wait_for_submitted_work().unwrap();
        crate::platform::thread::sleep(SETTLE);
        let (now, peak) = footprint();
        // The device, its pipelines and the code are not the engine's to
        // count. Measure from the footprint after the first render less what
        // that render counted.
        let base = *baseline.get_or_insert(now.saturating_sub(counted));
        let held = now.saturating_sub(base);
        eprintln!(
            "{name}: counted {:.2} GiB (spare and uploads {:.2}), held {:.2}, peak {:.2}, evicted {:?}",
            counted as f64 / GIB,
            engine.gpu.kept_for_reuse_bytes() as f64 / GIB,
            held as f64 / GIB,
            peak.saturating_sub(base) as f64 / GIB,
            trim.evicted_photos,
        );
        assert!(
            held <= counted + UNCOUNTED_ALLOWANCE,
            "{name}: the process holds {:.2} GiB, but {:.2} GiB is counted",
            held as f64 / GIB,
            counted as f64 / GIB
        );
    }
}

fn device(pool: MemoryPool, budget_bytes: u64) -> crate::gpu::GpuMemoryNow {
    crate::gpu::GpuMemoryNow {
        pool,
        limit_bytes: budget_bytes,
        used_bytes: 0,
        in_flight_bytes: 0,
    }
}

/// On unified memory the preference is one target for CPU and GPU together,
/// under the GPU limit. Beside a discrete GPU it is the system-memory
/// target, and it lowers the GPU target, which follows the device's limit,
/// but never raises it.
#[test]
fn the_preference_sets_one_target_on_unified_memory_and_two_beside_a_discrete_gpu() {
    const GIB: u64 = 1 << 30;
    let unified = device(MemoryPool::Shared, 20 * GIB);
    assert_eq!(
        MemoryTarget::for_device(None, Some(unified)),
        MemoryTarget::Combined(DEFAULT_COMBINED_TARGET_BYTES)
    );
    assert_eq!(
        MemoryTarget::for_device(Some(64 * GIB), Some(unified)),
        MemoryTarget::Combined(20 * GIB)
    );
    assert_eq!(
        MemoryTarget::for_device(Some(GIB), None),
        MemoryTarget::Combined(GIB)
    );
    for budget in [4 * GIB, 20 * GIB] {
        let discrete = device(MemoryPool::Separate, budget);
        assert_eq!(
            MemoryTarget::for_device(None, Some(discrete)),
            MemoryTarget::Split {
                cpu_bytes: DEFAULT_CPU_TARGET_BYTES,
                gpu_bytes: budget,
            }
        );
        assert_eq!(
            MemoryTarget::for_device(Some(8 * GIB), Some(discrete)),
            MemoryTarget::Split {
                cpu_bytes: 8 * GIB,
                gpu_bytes: budget.min(8 * GIB),
            }
        );
        assert_eq!(gpu_limit(Some(8 * GIB), discrete), budget.min(8 * GIB));
    }
    assert_eq!(gpu_limit(Some(GIB), unified), 20 * GIB);
}

/// Switching Automatic off starts from what Automatic stands for on the
/// device: the combined target on unified memory, and the system-memory
/// target beside a discrete GPU.
#[test]
fn automatic_stands_for_the_devices_default_preference() {
    const GIB: u64 = 1 << 30;
    assert_eq!(
        MemoryTarget::automatic_preference(Some(device(MemoryPool::Shared, 20 * GIB))),
        DEFAULT_COMBINED_TARGET_BYTES
    );
    assert_eq!(
        MemoryTarget::automatic_preference(Some(device(MemoryPool::Shared, GIB))),
        GIB
    );
    assert_eq!(
        MemoryTarget::automatic_preference(Some(device(MemoryPool::Separate, 20 * GIB))),
        DEFAULT_CPU_TARGET_BYTES
    );
    assert_eq!(
        MemoryTarget::automatic_preference(None),
        DEFAULT_COMBINED_TARGET_BYTES
    );
}

/// A combined target has one total, so both sides carry its excess and it
/// drops by the larger. Split targets drop each side by its own.
#[test]
fn a_shortfall_lowers_each_side_of_a_split_target_and_one_combined_total() {
    let resources = MemoryResources {
        cpu_bytes: 100,
        gpu_bytes: 300,
        reserved_bytes: 0,
        total_bytes: 400,
    };
    let split = MemoryTarget::Split {
        cpu_bytes: 150,
        gpu_bytes: 200,
    };
    let shortfall = split.shortfall(&resources);
    assert_eq!(
        shortfall,
        SideBytes {
            cpu_bytes: 0,
            gpu_bytes: 100
        }
    );
    assert_eq!(
        split.lowered(&resources, shortfall),
        MemoryTarget::Split {
            cpu_bytes: 100,
            gpu_bytes: 200
        }
    );
    let combined = MemoryTarget::Combined(350);
    assert_eq!(
        combined.shortfall(&resources),
        SideBytes {
            cpu_bytes: 50,
            gpu_bytes: 50
        }
    );
    assert_eq!(
        combined.lowered(&resources, shortfall),
        MemoryTarget::Combined(300)
    );
}

#[test]
fn automatic_in_a_browser_is_the_heap_less_its_margin_and_the_fixed_gpu_limit() {
    const GIB: u64 = 1 << 30;
    let browser = crate::platform::BROWSER;
    // What `Gpu::memory_now` reports in a browser, where WebGPU reports no
    // memory: the build's fixed limit, with the CPU total kept apart (see
    // `device_memory`'s browser test).
    let gpu = crate::gpu::GpuMemoryNow {
        pool: MemoryPool::Separate,
        limit_bytes: browser.gpu_memory_bytes.unwrap(),
        used_bytes: 0,
        in_flight_bytes: 0,
    };
    let automatic = MemoryTarget::for_build(None, Some(gpu), &browser);
    assert_eq!(
        automatic,
        MemoryTarget::Split {
            cpu_bytes: 3 * GIB,
            gpu_bytes: 2 * GIB,
        }
    );
    // A preference may lower either total but never pass the heap or the GPU limit.
    assert_eq!(
        MemoryTarget::for_build(Some(8 * GIB), Some(gpu), &browser),
        automatic
    );
    assert_eq!(
        MemoryTarget::for_build(Some(GIB), Some(gpu), &browser),
        MemoryTarget::Split {
            cpu_bytes: GIB,
            gpu_bytes: GIB,
        }
    );
}
