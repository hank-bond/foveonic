//! Checks that GPU memory is charged to its owners, stays counted until the
//! work that used it retires, and that the device reports its memory.

use super::*;
use crate::gpu::{Gpu, SpareRelease};

const MIB: u64 = 1 << 20;
/// Long enough that the copy is still running when its buffers are dropped.
const STALL_ITERATIONS: u32 = 1 << 20;

/// The books agree with themselves: owners' counts add up, and every byte
/// created is held, in flight or freed.
fn consistent(gpu: &Gpu) -> Totals {
    let totals = gpu.memory_totals();
    assert_eq!(totals.counted_by_owners, totals.held + totals.in_flight);
    assert_eq!(totals.in_flight_by_owners, totals.in_flight);
    assert_eq!(totals.counted_by_charges, totals.held + totals.in_flight);
    assert_eq!(totals.in_flight_by_charges, totals.in_flight);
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
    gpu.stall_next_submission(STALL_ITERATIONS);
    test.copy(&source, target.write(), MIB);
    drop((source, target));
    // Both buffers go to spare once the copy retires; until then they are
    // the test's, in flight.
    let window = gpu.memory_window();
    let during = window.report();
    let test_bytes = during.owner(Owner::Test).unwrap();
    assert_eq!(
        (test_bytes.held_bytes, test_bytes.in_flight_bytes),
        (0, 2 * MIB)
    );
    assert_eq!(during.owner(Owner::Spare), None);
    gpu.trim_kept_for_reuse(0, SpareRelease::Target);
    let trimmed = consistent(&gpu);
    assert_eq!(trimmed.held, 0);
    assert!(trimmed.in_flight >= 2 * MIB, "{trimmed:?}");
    gpu.wait_for_submitted_work().unwrap();
    let after = consistent(&gpu);
    assert_eq!((after.held, after.in_flight), (0, 0));
    assert_eq!(after.created, after.freed);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn scratch_a_node_let_go_counts_to_it_at_a_later_peak_until_its_work_retires() {
    let gpu = Gpu::new().unwrap();
    let first = gpu.node_context("first", &[], 0, [1, 1]);
    let scratch = first.storage("scratch", 2 * MIB).unwrap();
    let mut target = first.storage("target", MIB).unwrap();
    gpu.stall_next_submission(STALL_ITERATIONS);
    first.copy(&scratch, target.write(), MIB);
    drop((scratch, target));
    let window = gpu.memory_window();
    // Larger than the spare buffers, so it cannot reuse them.
    let big = gpu
        .node_context("second", &[], 0, [1, 1])
        .storage("big", 4 * MIB)
        .unwrap();
    let report = window.report();
    let first_bytes = report.node("first").unwrap();
    assert_eq!(first_bytes.held_bytes, 0);
    assert_eq!(first_bytes.in_flight_bytes, 3 * MIB);
    assert_eq!(first_bytes.at_peak_bytes, 3 * MIB);
    assert_eq!(report.peak_bytes, 7 * MIB);
    assert_eq!(report.opened_bytes, 3 * MIB);
    assert_eq!(report.in_flight_bytes, 3 * MIB);
    gpu.wait_for_submitted_work().unwrap();
    let retired = window.report();
    assert_eq!(retired.node("first").unwrap().in_flight_bytes, 0);
    assert_eq!(retired.owner(Owner::Spare).unwrap().held_bytes, 3 * MIB);
    drop(big);
    consistent(&gpu);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn staging_stays_counted_until_the_submission_that_carries_it_retires() {
    let gpu = Gpu::new().unwrap();
    let window = gpu.memory_window();
    let test = gpu.test_context();
    let upload = test
        .upload("upload", &vec![1_u32; (MIB / 4) as usize])
        .unwrap();
    let staging = || {
        window
            .report()
            .owner(Owner::UploadStaging)
            .cloned()
            .unwrap()
    };
    // No submission has carried the copy yet.
    assert_eq!(staging().held_bytes, MIB);
    let mut target = test.storage("target", MIB).unwrap();
    gpu.stall_next_submission(STALL_ITERATIONS);
    test.copy(&upload, target.write(), MIB);
    assert_eq!((staging().held_bytes, staging().in_flight_bytes), (0, MIB));
    gpu.wait_for_submitted_work().unwrap();
    assert_eq!((staging().held_bytes, staging().in_flight_bytes), (0, 0));
    drop((upload, target));
    consistent(&gpu);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn staging_that_no_submission_follows_is_freed_by_the_next_wait() {
    // What a sensor upload cancelled between its chunks leaves: a queued
    // copy and nothing that submits it.
    let gpu = Gpu::new().unwrap();
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: MIB,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    drop(gpu.stage("cancelled", &buffer).unwrap());
    assert_eq!(consistent(&gpu).held, MIB, "the copy is still queued");
    gpu.wait_for_submitted_work().unwrap();
    let after = consistent(&gpu);
    assert_eq!((after.held, after.in_flight), (0, 0));
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_window_reports_each_owners_peak_and_what_it_held_at_the_overall_peak() {
    let gpu = Gpu::new().unwrap();
    let window = gpu.memory_window();
    let node = gpu.node_context("probe", &[], 0, [1, 1]);
    let scratch = node.storage("scratch", 2 * MIB).unwrap();
    let kept = gpu.test_context().storage("kept", MIB).unwrap();
    drop(scratch);
    gpu.trim_kept_for_reuse(0, SpareRelease::Target);
    let report = window.report();
    let probe = report.node("probe").unwrap();
    assert_eq!((probe.held_bytes, probe.peak_bytes), (0, 2 * MIB));
    assert_eq!(probe.at_peak_bytes, 2 * MIB);
    let test = report.owner(Owner::Test).unwrap();
    assert_eq!((test.held_bytes, test.peak_bytes), (MIB, MIB));
    assert_eq!(report.peak_bytes, 3 * MIB);
    assert_eq!(report.held_bytes, MIB);
    assert_eq!(
        report.owners.iter().map(|o| o.at_peak_bytes).sum::<u64>(),
        report.peak_bytes
    );
    drop(kept);
    consistent(&gpu);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn the_device_reports_plausible_memory() {
    // Usage moves by the allocator's blocks, not by buffers: on DX12 a
    // buffer is placed in a heap of `DX12_MEMORY_BLOCK_BYTES`, and a block
    // reserved earlier can absorb up to that much. Allocating well beyond
    // one block must still show.
    const PROBE_BYTES: u64 = 128 * MIB;
    const PROBES: u64 = 8;
    let largest_block = crate::gpu::DX12_MEMORY_BLOCK_BYTES;
    let gpu = Gpu::new().unwrap();
    let reserved = |gpu: &Gpu| {
        gpu.device
            .generate_allocator_report()
            .map(|report| report.total_reserved_bytes)
    };
    let before = super::super::device_memory::read(&gpu.device);
    let reserved_before = reserved(&gpu);
    let test = gpu.test_context();
    let zeros = test.storage("zeros", PROBE_BYTES).unwrap();
    // Write each probe so every backend makes it resident.
    let probes: Vec<_> = (0..PROBES)
        .map(|_| {
            let mut probe = test.storage("probe", PROBE_BYTES).unwrap();
            gpu.copy(&zeros, probe.write(), PROBE_BYTES);
            probe
        })
        .collect();
    gpu.wait_for_submitted_work().unwrap();
    let after = super::super::device_memory::read(&gpu.device);
    // Printed so host runs record what each backend reports.
    eprintln!(
        "device memory before {before:?} after {after:?}, allocator reserved {reserved_before:?} -> {:?}",
        reserved(&gpu)
    );
    if let Some(size) = after.size_bytes {
        assert!(size >= 256 * MIB, "{after:?}");
    }
    if let (Some(budget), Some(usage)) = (after.budget_bytes, after.usage_bytes) {
        assert!(budget >= 256 * MIB, "{after:?}");
        let allocated = (PROBES + 1) * PROBE_BYTES;
        assert!(
            usage >= before.usage_bytes.unwrap() + allocated - largest_block,
            "{before:?} {after:?}"
        );
    }
    #[cfg(macos)]
    {
        assert_eq!(after.size_bytes, None);
        assert!(after.budget_bytes.is_some() && after.usage_bytes.is_some());
    }
    // What the engine cannot see is the device's usage less what it counts.
    let report = gpu.memory_window().report();
    let counted = (report.held_bytes + report.in_flight_bytes) as i64;
    assert!(counted >= ((PROBES + 1) * PROBE_BYTES) as i64);
    assert_eq!(
        report.untracked_bytes,
        report
            .device
            .usage_bytes
            .map(|usage| usage as i64 - counted)
    );
    drop((probes, zeros));
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn an_input_rewritten_in_place_moves_to_the_node_that_rewrote_it() {
    let gpu = Gpu::new().unwrap();
    let outputs = [crate::gpu::DeclaredOutput {
        name: "rewritten",
        bytes: None,
    }];
    let node = gpu.node_context("rewrite", &outputs, 0, [1, 1]);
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

#[test]
#[ignore = "requires a working GPU adapter"]
fn parameters_readback_and_timing_report_full_memory_instead_of_panicking() {
    use std::sync::atomic::Ordering::Relaxed;
    let gpu = Gpu::new().unwrap();
    let test = gpu.test_context();
    let source = test.storage("source", 256).unwrap();
    let full = |gpu: &Gpu| gpu.failing_allocations.store(1, Relaxed);
    full(&gpu);
    let error = test.uniform(&[0_u32; 4]).unwrap_err();
    assert!(error.is::<crate::gpu::OutOfGpuMemory>(), "{error}");
    full(&gpu);
    let error = gpu.readback(&source).unwrap_err();
    assert!(error.is::<crate::gpu::OutOfGpuMemory>(), "{error}");
    // Timing is diagnostic, so the work goes untimed.
    let supported = gpu
        .device
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY);
    assert_eq!(gpu.trace(true, 1).query.is_some(), supported);
    full(&gpu);
    assert!(gpu.trace(true, 1).query.is_none());
    drop(source);
    gpu.wait_for_submitted_work().unwrap();
    let totals = consistent(&gpu);
    assert_eq!(totals.charges, 0);
}

const MEGAPIXEL: [u32; 2] = [1024, 1024];
const MEGAPIXEL_PIXELS: u64 = 1 << 20;

#[test]
fn learning_keeps_the_most_for_its_size_and_scales_it_linearly() {
    let run = |output: u64, declared: u64, scratch: u64, pixels: u64| NodeMemory {
        output: Rate::new(output, declared),
        scratch: Rate::new(scratch, pixels),
    };
    let mut learned = run(MIB, MIB, 8 * MIB, 4 * MEGAPIXEL_PIXELS);
    // Less for its size, even though more bytes, lowers nothing.
    learned.raise(run(2 * MIB, 4 * MIB, 4 * MIB, 8 * MEGAPIXEL_PIXELS));
    assert_eq!(learned, run(MIB, MIB, 8 * MIB, 4 * MEGAPIXEL_PIXELS));
    // Each part follows its own largest run: here a spare buffer half
    // again as large as asked.
    learned.raise(run(3 * MIB, 2 * MIB, MIB, MEGAPIXEL_PIXELS));
    assert_eq!(learned.output.at(4 * MIB), Some(6 * MIB));
    assert_eq!(learned.scratch.at(MEGAPIXEL_PIXELS), Some(2 * MIB));
    // A run of the same size gets exactly what it took, rounded up between.
    assert_eq!(learned.scratch.at(4 * MEGAPIXEL_PIXELS), Some(8 * MIB));
    assert_eq!(Rate::new(1, 3).at(1), Some(1));
    assert_eq!(Rate::new(u64::MAX, 1).at(2), None);
    // A pass-through returns none of its declared outputs.
    assert_eq!(Rate::new(0, MIB).at(8 * MIB), Some(0));
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_finished_node_run_is_learned_for_its_declared_outputs_and_input_pixels() {
    let gpu = Gpu::new().unwrap();
    let outputs = [crate::gpu::DeclaredOutput {
        name: "out",
        bytes: Some(MIB),
    }];
    let run = |learn: bool| {
        let node = gpu.node_context("probe", &outputs, MIB, MEGAPIXEL);
        let scratch = node.storage("scratch", 2 * MIB).unwrap();
        let output = node.output(0).unwrap();
        drop(scratch);
        node.returned(0, &output);
        let learned = learn.then(|| node.learn().unwrap());
        (output, learned)
    };
    // A run that failed part way teaches nothing.
    let failed = run(false);
    assert_eq!(gpu.learned("probe"), None);
    let (finished, bytes) = run(true);
    assert_eq!(
        bytes,
        Some(RunBytes {
            output_bytes: MIB,
            scratch_bytes: 2 * MIB
        })
    );
    let learned = gpu.learned("probe").unwrap();
    assert_eq!(learned.output.at(4 * MIB), Some(4 * MIB));
    assert_eq!(learned.scratch.at(MEGAPIXEL_PIXELS / 2), Some(MIB));
    drop((failed, finished));
    consistent(&gpu);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_run_that_passes_an_input_on_is_not_learned() {
    let gpu = Gpu::new().unwrap();
    let outputs = [crate::gpu::DeclaredOutput {
        name: "out",
        bytes: Some(MIB),
    }];
    let input = gpu.test_context().storage("input", MIB).unwrap();
    // As a sharpen at zero returns its input.
    let passing = gpu.node_context("probe", &outputs, MIB, MEGAPIXEL);
    passing.returned(0, &input);
    assert_eq!(passing.learn(), None);
    drop(passing);
    assert_eq!(gpu.learned("probe"), None);
    // A later run that writes the output is learned as it was.
    let writing = gpu.node_context("probe", &outputs, MIB, MEGAPIXEL);
    let output = writing.output(0).unwrap();
    writing.returned(0, &output);
    assert!(writing.learn().is_some());
    drop(writing);
    assert_eq!(gpu.learned("probe").unwrap().output.at(MIB), Some(MIB));
    drop((input, output));
    consistent(&gpu);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn a_run_that_rewrites_its_only_input_is_learned_as_writing_its_output() {
    let gpu = Gpu::new().unwrap();
    let outputs = [crate::gpu::DeclaredOutput {
        name: "out",
        bytes: Some(MIB),
    }];
    let input = gpu.test_context().storage("input", MIB).unwrap();
    let node = gpu.node_context("probe", &outputs, MIB, MEGAPIXEL);
    assert!(node.take_for_rewrite(&input));
    node.returned(0, &input);
    assert_eq!(
        node.learn(),
        Some(RunBytes {
            output_bytes: MIB,
            scratch_bytes: 0
        })
    );
    drop((node, input));
    consistent(&gpu);
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn runs_of_one_kind_beside_each_other_learn_only_their_own_memory() {
    let gpu = Gpu::new().unwrap();
    // An earlier run, over a larger input, whose scratch is still in flight.
    let earlier = gpu.node_context("probe", &[], 0, [4096, 4096]);
    let scratch = earlier.storage("earlier scratch", 16 * MIB).unwrap();
    let mut target = earlier.storage("earlier target", MIB).unwrap();
    gpu.stall_next_submission(STALL_ITERATIONS);
    earlier.copy(&scratch, target.write(), MIB);
    drop((scratch, target));
    earlier.learn();
    drop(earlier);
    // Two runs of the same kind interleaved, as two jobs in one tick or two
    // threads would run them.
    let first = gpu.node_context("probe", &[], 0, MEGAPIXEL);
    let second = gpu.node_context("probe", &[], 0, MEGAPIXEL);
    let first_scratch = first.storage("first scratch", 2 * MIB).unwrap();
    let second_scratch = second.storage("second scratch", 3 * MIB).unwrap();
    drop((first_scratch, second_scratch));
    assert_eq!(second.learn().unwrap().scratch_bytes, 3 * MIB);
    assert_eq!(first.learn().unwrap().scratch_bytes, 2 * MIB);
    // Counted by kind, the second run would have held 22 MiB at its peak:
    // the earlier run's 17 MiB in flight and both runs' scratch.
    let learned = gpu.learned("probe").unwrap();
    assert_eq!(learned.scratch.at(MEGAPIXEL_PIXELS), Some(3 * MIB));
    drop((first, second));
    gpu.wait_for_submitted_work().unwrap();
    consistent(&gpu);
}
