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
