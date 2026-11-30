//! Checks shared readers, exclusive writes, recycling rules and submission-ordered content lifetime.

use super::*;
use crate::gpu::{Gpu, Kernel};
use std::panic::{catch_unwind, AssertUnwindSafe};

const MIB: u64 = 1 << 20;

fn reused(gpu: &Gpu) -> u64 {
    gpu.activity().reused_bytes
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn readers_block_writes_and_recycling_until_the_last_owner() {
    let gpu = Gpu::new().unwrap();
    let _scope = gpu.reuse_scope();
    let values = vec![7_u32; (MIB / 4) as usize];
    // Uploads can be mapped directly, which is not recyclable storage.
    let uploaded = gpu.upload("values", &values).unwrap();
    let mut original = gpu.storage("guarded original", MIB).unwrap();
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
    let other = gpu.storage("other", MIB).unwrap();
    assert_eq!(reused(&gpu), 0, "a buffer with a reader is not spare");
    assert_eq!(
        gpu.readback(&reader).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&values)
    );

    drop(reader);
    let recycled = gpu.storage("recycled", MIB).unwrap();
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
    drop(gpu.storage("large", 3 * MIB).unwrap());
    assert_eq!(gpu.recycler.spare_bytes(), 3 * MIB);

    let fitted = gpu.storage("two thirds", 2 * MIB).unwrap();
    assert_eq!(reused(&gpu), 2 * MIB);
    assert_eq!((fitted.size(), fitted.capacity()), (2 * MIB, 3 * MIB));
    let bytes = gpu.readback(&fitted).unwrap();
    assert_eq!(bytes.len() as u64, 2 * MIB);
    assert!(bytes.iter().all(|&byte| byte == 0));

    drop(fitted);
    assert_eq!(gpu.recycler.spare_bytes(), 3 * MIB);
    // A third of the buffer would leave a cached image holding three times its size.
    let small = gpu.storage("too small for the spare", MIB).unwrap();
    assert_eq!(reused(&gpu), 2 * MIB);
    drop(small);
    drop(scope);
    assert_eq!(gpu.recycler.spare_bytes(), 0, "spare ends with its jobs");
    drop(gpu.storage("after the jobs", MIB).unwrap());
    assert_eq!(gpu.recycler.spare_bytes(), 0);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn spare_lasts_until_the_last_job_and_skips_small_storage() {
    let gpu = Gpu::new().unwrap();
    let first = gpu.reuse_scope();
    let second = gpu.executor().reuse_scope();
    drop(gpu.storage("below the minimum", MIB - 4).unwrap());
    assert_eq!(gpu.recycler.spare_bytes(), 0);
    drop(gpu.storage("spare", MIB).unwrap());
    drop(first);
    assert_eq!(
        gpu.recycler.spare_bytes(),
        MIB,
        "another job is still alive"
    );
    drop(second);
    assert_eq!(gpu.recycler.spare_bytes(), 0);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn spare_stays_within_the_jobs_own_high_water_mark() {
    let gpu = Gpu::new().unwrap();
    let _scope = gpu.reuse_scope();
    let first = gpu.storage("first", 2 * MIB).unwrap();
    drop(first);
    assert_eq!(gpu.recycler.spare_bytes(), 2 * MIB);
    // A request the spare cannot serve replaces it rather than adding to it.
    let other = gpu.storage("other size", 4 * MIB).unwrap();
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
    for seed in [1_u64, 7, 42] {
        let gpu = Gpu::new().unwrap();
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
        let trim = |spare: &mut Vec<u64>, live: u64, high: u64| {
            while !spare.is_empty() && live + spare.iter().sum::<u64>() > high {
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
                    let buffer = gpu.storage("random", size).unwrap();
                    assert_eq!(
                        reused(&gpu) - before,
                        if fit.is_some() { size } else { 0 },
                        "seed {seed} step {step}: reuse of a {size} byte request"
                    );
                    assert_eq!((buffer.size(), buffer.capacity()), (size, capacity));
                    if capacity >= MIB {
                        live += capacity;
                        high = high.max(live);
                        trim(&mut spare, live, high);
                    }
                    held.push(buffer);
                }
                5..=7 if !held.is_empty() => {
                    let buffer = held.swap_remove(random(held.len()));
                    let capacity = buffer.capacity();
                    drop(buffer);
                    if capacity >= MIB {
                        live -= capacity;
                        if !jobs.is_empty() {
                            spare.push(capacity);
                            trim(&mut spare, live, high);
                        }
                    }
                }
                8 => {
                    if jobs.is_empty() {
                        high = live;
                    }
                    jobs.push(gpu.reuse_scope());
                }
                9 if !jobs.is_empty() => {
                    jobs.pop();
                    if jobs.is_empty() {
                        spare.clear();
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
            assert!(jobs.is_empty() <= (actual == 0), "spare outlived its jobs");
            assert!(live + actual <= high.max(live), "spare lifted held storage");
        }
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_node_rewrites_its_input_only_as_the_sole_owner() {
    let gpu = Gpu::test_executor();
    let values = [1_u32, 2, 3, 4];
    let shared = gpu.upload("shared input", &values).unwrap();
    let mut copy = gpu.own_or_copy(shared.clone(), "copy").unwrap();
    assert_ne!(copy.identity().0, shared.identity().0);
    assert_eq!(gpu.readback(&copy).unwrap(), gpu.readback(&shared).unwrap());
    // Rewriting the copy leaves the shared input as it was.
    let rewritten = gpu.upload("rewritten", &[9_u32; 4]).unwrap();
    gpu.copy(&rewritten, copy.write(), 16);
    assert_eq!(
        gpu.readback(&shared).unwrap(),
        bytemuck::cast_slice::<u32, u8>(&values)
    );

    let identity = shared.identity().0;
    let owned = gpu.own_or_copy(shared, "unused").unwrap();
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
    let mut source = gpu.upload("original", &[1_u32, 2, 3, 4]).unwrap();
    let replacement = gpu.upload("replacement", &[5_u32, 6, 7, 8]).unwrap();
    let mut retained = gpu.storage("retained copy", 16).unwrap();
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
    let source = gpu.upload("input", &[1_f32; 3]).unwrap();
    let params = gpu.uniform(&[0_u32; 32]);
    let output = gpu.storage("output", 12).unwrap();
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
