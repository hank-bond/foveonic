//! Checks shared readers, exclusive writes, recycling rules and submission-ordered content lifetime.

use super::*;
use crate::diagnostics::test_events;
use crate::gpu::{Gpu, Kernel, MemoryPool};
use std::panic::{catch_unwind, AssertUnwindSafe};

const MIB: u64 = 1 << 20;

/// Spare freed while `events` captured, by reason.
fn freed(events: &test_events::Capture) -> Vec<(String, u64)> {
    events
        .named("memory.spare_released")
        .iter()
        .map(|event| {
            (
                event.str("reason").unwrap().to_owned(),
                event.u64("bytes").unwrap(),
            )
        })
        .collect()
}

fn reused(gpu: &Gpu) -> u64 {
    gpu.activity().reused_bytes
}

/// A device whose spare follows the idle rule of `pool`, whatever the host has.
fn gpu_with_spare_for(pool: MemoryPool) -> Gpu {
    let mut gpu = Gpu::new().unwrap();
    gpu.recycler = Arc::new(Recycler::new(pool));
    gpu
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn readers_block_writes_and_recycling_until_the_last_owner() {
    let gpu = Gpu::new().unwrap();
    let _scope = gpu.reuse_scope();
    let values = vec![7_u32; (MIB / 4) as usize];
    // Uploads can be mapped directly, which is not recyclable storage.
    let uploaded = gpu.test_context().upload("values", &values).unwrap();
    let mut original = gpu.test_context().storage("guarded original", MIB).unwrap();
    gpu.copy(&uploaded, original.write(), MIB);
    let reader = original.clone();
    let identity = reader.identity();
    assert_eq!(original.readers(), 2);
    assert!(catch_unwind(AssertUnwindSafe(|| {
        let _ = original.write();
    }))
    .is_err());
    assert_eq!(original.identity(), identity);

    drop(original);
    let other = gpu.test_context().storage("other", MIB).unwrap();
    assert_eq!(reused(&gpu), 0, "a buffer with a reader is not spare");
    assert_eq!(
        gpu.readback(&reader).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&values)
    );

    drop(reader);
    let recycled = gpu.test_context().storage("recycled", MIB).unwrap();
    assert_eq!(reused(&gpu), MIB);
    assert!(
        gpu.readback(&recycled)
            .unwrap()
            .iter()
            .all(|&byte| byte == 0),
        "recycled storage is zeroed like a fresh buffer"
    );
    drop((other, uploaded));
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn recycled_storage_is_bound_at_the_requested_size_within_the_fit_limit() {
    let gpu = Gpu::new().unwrap();
    let scope = gpu.reuse_scope();
    drop(gpu.test_context().storage("large", 3 * MIB).unwrap());
    assert_eq!(gpu.recycler.spare_bytes(), 3 * MIB);

    let fitted = gpu.test_context().storage("two thirds", 2 * MIB).unwrap();
    assert_eq!(reused(&gpu), 2 * MIB);
    assert_eq!((fitted.size(), fitted.capacity()), (2 * MIB, 3 * MIB));
    let bytes = gpu.readback(&fitted).unwrap();
    assert_eq!(bytes.len() as u64, 2 * MIB);
    assert!(bytes.iter().all(|&byte| byte == 0));

    drop(fitted);
    assert_eq!(gpu.recycler.spare_bytes(), 3 * MIB);
    // A third of the buffer would leave a cached image holding three times its size.
    let small = gpu
        .test_context()
        .storage("too small for the spare", MIB)
        .unwrap();
    assert_eq!(reused(&gpu), 2 * MIB);
    drop(small);
    drop(scope);
    assert_eq!(
        gpu.recycler.spare_bytes(),
        MIB,
        "warm spare stays bounded across renders"
    );
    let reused_after_scope = gpu.test_context().storage("after the jobs", MIB).unwrap();
    assert_eq!(reused(&gpu), 3 * MIB);
    drop(reused_after_scope);
    gpu.drop_spare();
    assert_eq!(gpu.recycler.spare_bytes(), 0);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn spare_survives_across_scopes_and_skips_small_storage() {
    let gpu = Gpu::new().unwrap();
    let first = gpu.reuse_scope();
    let second = gpu
        .executor(crate::priority::Priority::Viewport)
        .reuse_scope();
    drop(
        gpu.test_context()
            .storage("below the minimum", MIB - 4)
            .unwrap(),
    );
    assert_eq!(gpu.recycler.spare_bytes(), 0);
    drop(gpu.test_context().storage("spare", MIB).unwrap());
    drop(first);
    assert_eq!(
        gpu.recycler.spare_bytes(),
        MIB,
        "another job is still alive"
    );
    drop(second);
    assert_eq!(
        gpu.recycler.spare_bytes(),
        MIB,
        "warm spare stays bounded when idle"
    );
    gpu.drop_spare();
    assert_eq!(gpu.recycler.spare_bytes(), 0);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn spare_stays_within_the_jobs_own_high_water_mark() {
    let gpu = Gpu::new().unwrap();
    let _scope = gpu.reuse_scope();
    let first = gpu.test_context().storage("first", 2 * MIB).unwrap();
    drop(first);
    assert_eq!(gpu.recycler.spare_bytes(), 2 * MIB);
    // A request the spare cannot serve replaces it rather than adding to it.
    let other = gpu.test_context().storage("other size", 4 * MIB).unwrap();
    assert_eq!(reused(&gpu), 0);
    assert_eq!(gpu.recycler.spare_bytes(), 0);
    drop(other);
}

/// Random requests, releases, jobs and trims against a model of the rules: what
/// a request reuses, what is kept as spare, and when spare is freed.
#[test]
#[ignore = "requires a working GPU adapter"]
fn random_storage_traffic_follows_the_recycling_rules() {
    const STEPS: usize = 600;
    // Sizes around the 1 MiB minimum and the 1.5 fit limit.
    const SIZES: [u64; 8] = [
        MIB - 4,
        MIB,
        MIB + MIB / 2,
        MIB + MIB / 2 + 4,
        2 * MIB,
        3 * MIB,
        4 * MIB,
        6 * MIB,
    ];
    for (seed, pool) in [1_u64, 7, 42]
        .into_iter()
        .flat_map(|seed| [(seed, MemoryPool::Shared), (seed, MemoryPool::Separate)])
    {
        let gpu = gpu_with_spare_for(pool);
        let idle_limit = idle_limit(pool);
        let mut state = seed;
        let mut random = |bound: usize| {
            // A fixed linear congruential sequence keeps failures reproducible.
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as usize % bound
        };
        let mut held: Vec<ReadGuard> = Vec::new();
        let mut jobs: Vec<ReuseScope> = Vec::new();
        // The model: spare capacities oldest first, live recyclable bytes and their peak.
        let (mut spare, mut live, mut high) = (Vec::<u64>::new(), 0_u64, 0_u64);
        let trim = |spare: &mut Vec<u64>, live: u64, high: u64, active: bool| {
            let limit = if active { u64::MAX } else { idle_limit };
            spare.retain(|&capacity| capacity <= limit);
            while !spare.is_empty()
                && (spare.iter().sum::<u64>() > limit
                    || (active && live + spare.iter().sum::<u64>() > high))
            {
                spare.remove(0);
            }
        };
        for step in 0..STEPS {
            match random(10) {
                0..=4 => {
                    let size = SIZES[random(SIZES.len())];
                    let fit = (size >= MIB)
                        .then(|| {
                            spare
                                .iter()
                                .enumerate()
                                .filter(|(_, &capacity)| {
                                    capacity >= size && capacity * 2 <= size * 3
                                })
                                .min_by_key(|(_, &capacity)| capacity)
                                .map(|(index, _)| index)
                        })
                        .flatten();
                    let capacity = fit.map_or(size, |index| spare.remove(index));
                    let before = reused(&gpu);
                    let buffer = gpu.test_context().storage("random", size).unwrap();
                    assert_eq!(
                        reused(&gpu) - before,
                        if fit.is_some() { size } else { 0 },
                        "seed {seed} step {step}: reuse of a {size} byte request"
                    );
                    assert_eq!((buffer.size(), buffer.capacity()), (size, capacity));
                    if capacity >= MIB {
                        live += capacity;
                        high = high.max(live);
                        trim(&mut spare, live, high, !jobs.is_empty());
                    }
                    held.push(buffer);
                }
                5..=7 if !held.is_empty() => {
                    let buffer = held.swap_remove(random(held.len()));
                    let capacity = buffer.capacity();
                    drop(buffer);
                    if capacity >= MIB {
                        live -= capacity;
                        let limit = if jobs.is_empty() {
                            idle_limit
                        } else {
                            u64::MAX
                        };
                        if capacity <= limit {
                            spare.push(capacity);
                            trim(&mut spare, live, high, !jobs.is_empty());
                        }
                    }
                }
                8 => {
                    if jobs.is_empty() {
                        high = live + spare.iter().sum::<u64>();
                    }
                    jobs.push(gpu.reuse_scope());
                }
                9 if !jobs.is_empty() => {
                    jobs.pop();
                    if jobs.is_empty() {
                        trim(&mut spare, live, high, false);
                    }
                }
                _ => {
                    gpu.drop_spare();
                    spare.clear();
                }
            }
            let actual = gpu.recycler.spare_bytes();
            assert_eq!(
                actual,
                spare.iter().sum::<u64>(),
                "seed {seed} step {step}: spare"
            );
            if jobs.is_empty() {
                assert!(actual <= idle_limit, "idle spare exceeded the idle limit");
            } else {
                assert!(live + actual <= high.max(live), "spare lifted held storage");
            }
        }
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_node_rewrites_its_input_only_as_the_sole_owner() {
    let gpu = Gpu::test_executor();
    let values = [1_u32, 2, 3, 4];
    let shared = gpu.test_context().upload("shared input", &values).unwrap();
    let mut copy = gpu
        .test_context()
        .own_or_copy(shared.clone(), "copy")
        .unwrap();
    assert_ne!(copy.identity().0, shared.identity().0);
    assert_eq!(gpu.readback(&copy).unwrap(), gpu.readback(&shared).unwrap());
    // Rewriting the copy leaves the shared input as it was.
    let rewritten = gpu.test_context().upload("rewritten", &[9_u32; 4]).unwrap();
    gpu.copy(&rewritten, copy.write(), 16);
    assert_eq!(
        gpu.readback(&shared).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&values)
    );

    let identity = shared.identity().0;
    let owned = gpu.test_context().own_or_copy(shared, "unused").unwrap();
    assert_eq!(owned.identity().0, identity);
    assert_eq!(
        gpu.readback(&owned).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&values)
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn queued_read_precedes_guarded_overwrite_without_completion_fences() {
    let gpu = Gpu::test_executor();
    let mut source = gpu
        .test_context()
        .upload("original", &[1_u32, 2, 3, 4])
        .unwrap();
    let replacement = gpu
        .test_context()
        .upload("replacement", &[5_u32, 6, 7, 8])
        .unwrap();
    let mut retained = gpu.test_context().storage("retained copy", 16).unwrap();
    gpu.copy(&source, retained.write(), 16);
    gpu.copy(&replacement, source.write(), 16);
    assert_eq!(
        gpu.readback(&retained).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&[1, 2, 3, 4])
    );
    assert_eq!(
        gpu.readback(&source).unwrap(),
        gpu.readback(&replacement).unwrap()
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn shader_write_cannot_be_mislabeled_as_a_read_binding() {
    let gpu = Gpu::new().unwrap();
    let source = gpu.test_context().upload("input", &[1_f32; 3]).unwrap();
    let params = gpu.test_context().uniform(&[0_u32; 32]).unwrap();
    let output = gpu.test_context().storage("output", 12).unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| gpu.dispatch(
        Kernel::Color,
        &mut [
            (0, Binding::Read(&source)),
            (1, Binding::Read(&params)),
            (2, Binding::Read(&output))
        ],
        [1, 1],
        &mut Default::default(),
    )))
    .is_err());
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn output_storage_reuses_warm_spare_without_submitting_clear() {
    let gpu = Gpu::new().unwrap();
    let values = vec![9_u32; (MIB / 4) as usize];
    let uploaded = gpu.test_context().upload("nonzero seed", &values).unwrap();
    let mut first = gpu
        .test_context()
        .output_storage("first output", MIB)
        .unwrap();
    gpu.copy(&uploaded, first.write(), MIB);
    drop(first);
    assert_eq!(gpu.recycler.spare_bytes(), MIB);

    let before = gpu.activity();
    let recycled = gpu
        .test_context()
        .output_storage("reused output", MIB)
        .unwrap();
    let after = gpu.activity();
    assert_eq!(after.reused_bytes - before.reused_bytes, MIB);
    assert_eq!(
        after.submissions - before.submissions,
        0,
        "output_storage must skip the clear command buffer on recycled spare"
    );
    assert_eq!(
        gpu.readback(&recycled).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&values),
        "output_storage preserves prior bytes until overwritten"
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn idle_spare_trims_to_bound_when_last_scope_drops() {
    let gpu = gpu_with_spare_for(MemoryPool::Shared);
    let chunk = 64 * MIB;
    let events = test_events::start();
    {
        let _scope = gpu.reuse_scope();
        let a = gpu.test_context().output_storage("a", chunk).unwrap();
        let b = gpu.test_context().output_storage("b", chunk).unwrap();
        let c = gpu.test_context().output_storage("c", chunk).unwrap();
        let d = gpu.test_context().output_storage("d", chunk).unwrap();
        drop((a, b, c, d));
        assert_eq!(gpu.recycler.spare_bytes(), 4 * chunk);
    }
    assert_eq!(
        gpu.recycler.spare_bytes(),
        MAX_IDLE_UNIFIED_SPARE_BYTES,
        "dropping the last scope trims spare down to the unified idle limit"
    );
    assert_eq!(freed(&events), [("limit".to_owned(), chunk)]);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn spare_outgrows_the_old_cap_and_idles_by_device_kind() {
    // More than the 512 MiB that once capped active spare.
    let chunk = 128 * MIB;
    let chunks = 5;
    for (pool, idle) in [
        (
            MemoryPool::Shared,
            MAX_IDLE_UNIFIED_SPARE_BYTES / chunk * chunk,
        ),
        (MemoryPool::Separate, chunks * chunk),
    ] {
        let gpu = gpu_with_spare_for(pool);
        {
            let _scope = gpu.reuse_scope();
            let held: Vec<_> = (0..chunks)
                .map(|_| gpu.test_context().output_storage("held", chunk).unwrap())
                .collect();
            drop(held);
            assert_eq!(gpu.recycler.spare_bytes(), chunks * chunk, "{pool:?}");
        }
        assert_eq!(gpu.recycler.spare_bytes(), idle, "{pool:?}, idle");
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn oversized_tail_buffer_does_not_evict_smaller_warm_buffers_when_idle() {
    let gpu = gpu_with_spare_for(MemoryPool::Shared);
    let small = 48 * MIB;
    let oversized = 224 * MIB;
    let events = test_events::start();
    {
        let _scope = gpu.reuse_scope();
        let a = gpu.test_context().output_storage("small a", small).unwrap();
        let b = gpu.test_context().output_storage("small b", small).unwrap();
        let big = gpu
            .test_context()
            .output_storage("oversized native", oversized)
            .unwrap();
        drop(a);
        drop(b);
        drop(big);
        assert_eq!(gpu.recycler.spare_bytes(), 2 * small + oversized);
    }
    assert_eq!(
        gpu.recycler.spare_bytes(),
        2 * small,
        "dropping the oversized buffer keeps smaller warm buffers intact"
    );
    // Releasing an oversized buffer while idle must not disturb existing warm spare.
    drop(
        gpu.test_context()
            .output_storage("idle oversized", oversized)
            .unwrap(),
    );
    assert_eq!(gpu.recycler.spare_bytes(), 2 * small);
    assert_eq!(
        freed(&events),
        [
            ("oversized".to_owned(), oversized),
            ("oversized".to_owned(), oversized)
        ],
        "freed as the last scope dropped, then as it was released"
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn upload_shared_reuses_live_table_across_executors_and_clears_on_drop_spare() {
    let gpu = Gpu::new().unwrap();
    let other = gpu.executor(crate::priority::Priority::Viewport);
    let table: crate::recipe::Shared<f32> = vec![1.0, 2.0, 3.0, 4.0].into();
    let first = gpu
        .test_context()
        .upload_shared("shared test lut", &table)
        .unwrap();
    let before = other.activity();
    let second = other
        .test_context()
        .upload_shared("shared test lut", &table)
        .unwrap();
    let after = other.activity();
    assert_eq!(first.identity().0, second.identity().0);
    assert_eq!(after.allocations - before.allocations, 0);
    assert_eq!(after.upload_bytes - before.upload_bytes, 0);

    gpu.drop_spare();
    let third = gpu
        .test_context()
        .upload_shared("shared test lut", &table)
        .unwrap();
    assert_ne!(first.identity().0, third.identity().0);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn cached_upload_skips_rebuild_on_hit_and_respects_key() {
    let gpu = Gpu::new().unwrap();
    let mut builds = 0_u32;
    let first = gpu
        .test_context()
        .cached_upload([1, 2], "cached test table", || {
            builds += 1;
            Ok(vec![1.0_f32, 2.0, 3.0, 4.0])
        })
        .unwrap();
    let second = gpu
        .test_context()
        .cached_upload([1, 2], "cached test table", || {
            builds += 1;
            Ok(vec![9.0_f32; 4])
        })
        .unwrap();
    assert_eq!(builds, 1);
    assert_eq!(first.identity().0, second.identity().0);

    let different = gpu
        .test_context()
        .cached_upload([1, 3], "cached test table", || {
            builds += 1;
            Ok(vec![5.0_f32; 4])
        })
        .unwrap();
    assert_eq!(builds, 2);
    assert_ne!(first.identity().0, different.identity().0);

    gpu.drop_spare();
    let rebuilt = gpu
        .test_context()
        .cached_upload([1, 2], "cached test table", || {
            builds += 1;
            Ok(vec![1.0_f32, 2.0, 3.0, 4.0])
        })
        .unwrap();
    assert_eq!(builds, 3);
    assert_ne!(first.identity().0, rebuilt.identity().0);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn upload_cache_prunes_dead_owners_respects_lru_labels_errors_and_drop_spare() {
    let gpu = Gpu::new().unwrap();

    // Dead Shared<T> owners are pruned on lookup so their GPU buffer can drop.
    let dropped_table: crate::recipe::Shared<f32> = vec![1.0, 2.0, 3.0, 4.0].into();
    let weak = dropped_table.weak_owner();
    let guard = gpu
        .test_context()
        .upload_shared("ephemeral lut", &dropped_table)
        .unwrap();
    assert!(!guard.exclusive(), "cache holds a second ReadGuard");
    drop(dropped_table);
    assert!(gpu.uploads.get(&UploadKey::Shared(weak)).is_none());
    assert!(
        guard.exclusive(),
        "pruning the dead owner releases the cached ReadGuard"
    );
    drop(guard);

    // Identical [u64; 2] keys under distinct labels stay isolated, and build errors are not cached.
    let mut error_calls = 0_u32;
    assert!(gpu
        .test_context()
        .cached_upload::<f32>([7, 8], "label-a", || {
            error_calls += 1;
            Err("intentional build failure".into())
        })
        .is_err());
    let a = gpu
        .test_context()
        .cached_upload([7, 8], "label-a", || {
            error_calls += 1;
            Ok(vec![1.0_f32; 4])
        })
        .unwrap();
    let b = gpu
        .test_context()
        .cached_upload([7, 8], "label-b", || Ok(vec![2.0_f32; 4]))
        .unwrap();
    assert_eq!(error_calls, 2);
    assert_ne!(a.identity().0, b.identity().0);
    gpu.drop_spare();

    // LRU promotion keeps a recently hit entry alive while evicting the oldest unreferenced entry.
    let mut ids = Vec::new();
    for i in 0..MAX_CACHED_UPLOADS as u64 {
        let g = gpu
            .test_context()
            .cached_upload([i, 0], "lru", || Ok(vec![i as f32; 4]))
            .unwrap();
        ids.push(g.identity().0);
    }
    // Promote key 0 before overflowing by one entry, so key 1 is evicted instead of key 0.
    let hit0 = gpu
        .test_context()
        .cached_upload::<f32>([0, 0], "lru", || {
            unreachable!("key 0 should still be cached")
        })
        .unwrap();
    assert_eq!(hit0.identity().0, ids[0]);
    let _extra = gpu
        .test_context()
        .cached_upload([99, 0], "lru", || Ok(vec![99.0_f32; 4]))
        .unwrap();
    let still0 = gpu
        .test_context()
        .cached_upload::<f32>([0, 0], "lru", || {
            unreachable!("promoted key 0 should survive")
        })
        .unwrap();
    assert_eq!(still0.identity().0, ids[0]);
    let mut rebuilt1 = false;
    let evicted1 = gpu
        .test_context()
        .cached_upload([1, 0], "lru", || {
            rebuilt1 = true;
            Ok(vec![1.0_f32; 4])
        })
        .unwrap();
    assert!(rebuilt1, "oldest entry (key 1) should have been evicted");
    assert_ne!(evicted1.identity().0, ids[1]);
    gpu.drop_spare();

    // drop_spare() clears cached uploads BEFORE draining the recycler so >= 1 MiB uploads drop cleanly.
    let big: crate::recipe::Shared<f32> = vec![3.0; (MIB / 4) as usize].into();
    drop(
        gpu.test_context()
            .upload_shared("large recyclable lut", &big)
            .unwrap(),
    );
    gpu.drop_spare();
    assert_eq!(gpu.recycler.spare_bytes(), 0);
}

/// Cached uploads are resident, so they are counted with spare, and trimming
/// frees the ones used longest ago first and spare before any of them.
#[test]
#[ignore = "requires a working GPU adapter"]
fn cached_uploads_are_counted_and_trimmed_oldest_first_after_spare() {
    const VALUES: usize = 1024;
    let gpu = Gpu::new().unwrap();
    let table = |fill: f32| -> crate::recipe::Shared<f32> { vec![fill; VALUES].into() };
    let (old, new) = (table(1.), table(2.));
    let first = gpu
        .test_context()
        .upload_shared("older table", &old)
        .unwrap();
    let upload = first.capacity();
    let old_identity = first.identity().0;
    drop(first);
    let new_identity = gpu
        .test_context()
        .upload_shared("newer table", &new)
        .unwrap()
        .identity()
        .0;
    assert_eq!(gpu.kept_for_reuse_bytes(), 2 * upload);
    {
        let _scope = gpu.reuse_scope();
        drop(gpu.test_context().output_storage("spare", MIB).unwrap());
    }
    assert_eq!(gpu.kept_for_reuse_bytes(), 2 * upload + MIB);

    let events = test_events::start();
    gpu.trim_kept_for_reuse(2 * upload, SpareRelease::Target);
    assert_eq!(gpu.recycler.spare_bytes(), 0, "spare goes first");
    assert_eq!(freed(&events), [("target".to_owned(), MIB)]);
    assert_eq!(gpu.kept_for_reuse_bytes(), 2 * upload);

    gpu.trim_kept_for_reuse(upload, SpareRelease::Target);
    assert_eq!(gpu.kept_for_reuse_bytes(), upload);
    assert_eq!(
        gpu.test_context()
            .upload_shared("newer table", &new)
            .unwrap()
            .identity()
            .0,
        new_identity,
        "the newer upload stays"
    );
    assert_ne!(
        gpu.test_context()
            .upload_shared("older table", &old)
            .unwrap()
            .identity()
            .0,
        old_identity,
        "the older upload was freed"
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_request_no_spare_fits_releases_spare_before_asking_the_device() {
    let gpu = Gpu::new().unwrap();
    let _scope = gpu.reuse_scope();
    drop(
        gpu.test_context()
            .output_storage("spare", 64 * MIB)
            .unwrap(),
    );
    assert_eq!(gpu.recycler.spare_bytes(), 64 * MIB);
    gpu.wait_for_submitted_work().unwrap();
    // A full device: the request fits only once the spare is gone.
    gpu.limit_capacity(Some(gpu.counted_bytes() - 64 * MIB + 96 * MIB));
    let larger = gpu.test_context().output_storage("larger", 96 * MIB);
    gpu.limit_capacity(None);
    assert!(
        larger.is_ok(),
        "the device was asked while spare was still held"
    );
    assert_eq!(gpu.recycler.spare_bytes(), 0);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn an_upload_whose_staging_fails_is_not_left_counted_as_held() {
    let gpu = Gpu::new().unwrap();
    let _scope = gpu.reuse_scope();
    let values = vec![1_u32; (2 * MIB / 4) as usize];
    let live = gpu.recycler.state().live;
    // Room for the buffer but not its staging copy.
    gpu.limit_capacity(Some(gpu.counted_bytes() + 3 * MIB));
    let failed = gpu.test_context().upload("staging fails", &values);
    gpu.limit_capacity(None);
    assert!(failed.is_err());
    assert_eq!(gpu.recycler.state().live, live);
}
