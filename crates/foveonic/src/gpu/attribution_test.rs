//! Checks that GPU memory is charged to its owners, stays counted until the
//! work that used it retires, and that the device reports its memory.

use super::*;
use crate::gpu::Gpu;

const MIB: u64 = 1 << 20;
/// Long enough that the copy is still running when its buffers are dropped.
const STALL_ITERATIONS: u32 = 1 << 20;

/// The books agree with themselves: every held byte has one owner and one
/// charge, and every byte created is held, in flight or freed.
fn consistent(gpu: &Gpu) -> Totals {
    let totals = gpu.memory_totals();
    assert_eq!(totals.held_by_owners, totals.held);
    assert_eq!(totals.held_by_charges, totals.held);
    assert_eq!(
        totals.created - totals.freed,
        totals.held + totals.in_flight
    );
    totals
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn released_bytes_stay_in_flight_until_their_work_retires() {
    let gpu = Gpu::new().unwrap();
    let test = gpu.test_context();
    let source = test
        .upload("source", &vec![1_u32; (MIB / 4) as usize])
        .unwrap();
    let mut target = test.storage("target", MIB).unwrap();
    assert_eq!(consistent(&gpu).held, 2 * MIB);
    gpu.stall_next_submission(STALL_ITERATIONS);
    test.copy(&source, target.write(), MIB);
    drop((source, target));
    let spare = consistent(&gpu);
    assert_eq!(spare.held, 2 * MIB, "released storage is kept as spare");
    gpu.trim_kept_for_reuse(0);
    let during = consistent(&gpu);
    assert_eq!(during.held, 0);
    assert!(
        during.in_flight >= 2 * MIB,
        "the copy still uses both buffers: {during:?}"
    );
    gpu.wait_for_submitted_work().unwrap();
    let after = consistent(&gpu);
    assert_eq!((after.held, after.in_flight), (0, 0));
    assert_eq!(after.created, after.freed);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_window_reports_each_owners_peak_and_what_it_held_at_the_overall_peak() {
    let gpu = Gpu::new().unwrap();
    let window = gpu.memory_window();
    let node = gpu.node_context("probe", &[]);
    let scratch = node.storage("scratch", 2 * MIB).unwrap();
    let kept = gpu.test_context().storage("kept", MIB).unwrap();
    drop(scratch);
    gpu.trim_kept_for_reuse(0);
    let report = window.report();
    let probe = report.owner(Owner::Node("probe")).unwrap();
    assert_eq!((probe.held_bytes, probe.peak_bytes), (0, 2 * MIB));
    assert_eq!(probe.at_peak_bytes, 2 * MIB);
    let test = report.owner(Owner::Test).unwrap();
    assert_eq!((test.held_bytes, test.peak_bytes), (MIB, MIB));
    assert_eq!(report.peak_held_bytes, 3 * MIB);
    assert_eq!(report.held_bytes, MIB);
    assert_eq!(
        report.owners.iter().map(|o| o.at_peak_bytes).sum::<u64>(),
        report.peak_held_bytes
    );
    drop(kept);
    consistent(&gpu);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn the_device_reports_plausible_memory() {
    let gpu = Gpu::new().unwrap();
    let before = super::super::device_memory::read(&gpu.device);
    let mut probe = gpu.test_context().storage("probe", 64 * MIB).unwrap();
    // Write it so every backend makes it resident.
    let zeros = gpu.test_context().storage("zeros", 64 * MIB).unwrap();
    gpu.copy(&zeros, probe.write(), 64 * MIB);
    gpu.wait_for_submitted_work().unwrap();
    let after = super::super::device_memory::read(&gpu.device);
    if let Some(size) = after.size_bytes {
        assert!(size >= 256 * MIB, "{after:?}");
    }
    if let (Some(budget), Some(usage)) = (after.budget_bytes, after.usage_bytes) {
        assert!(budget >= 256 * MIB, "{after:?}");
        assert!(usage >= 128 * MIB, "{after:?}");
        assert!(
            usage >= before.usage_bytes.unwrap() + 64 * MIB,
            "{before:?} {after:?}"
        );
    }
    #[cfg(target_vendor = "apple")]
    {
        assert_eq!(after.size_bytes, None);
        assert!(after.budget_bytes.is_some() && after.usage_bytes.is_some());
    }
    drop((probe, zeros));
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn an_input_rewritten_in_place_moves_to_the_node_that_rewrote_it() {
    let gpu = Gpu::new().unwrap();
    let outputs = [crate::gpu::DeclaredOutput {
        name: "rewritten",
        bytes: None,
    }];
    let node = gpu.node_context("rewrite", &outputs);
    let input = gpu.test_context().storage("input", MIB).unwrap();
    let shared = input.clone();
    let copy = node.own_or_copy(shared, "copy").unwrap();
    node.returned(0, &copy);
    assert_eq!(input.owner(), Owner::Test, "a shared input is copied");
    let output = Owner::Output {
        node: "rewrite",
        output: "rewritten",
    };
    assert_eq!(copy.owner(), output);
    let rewritten = node.own_or_copy(input, "copy").unwrap();
    node.returned(0, &rewritten);
    assert_eq!(rewritten.owner(), output);
    drop((copy, rewritten));
    consistent(&gpu);
}
