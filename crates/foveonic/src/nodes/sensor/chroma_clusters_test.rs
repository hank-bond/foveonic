//! Checks metadata-derived cluster support and ordered template matching.
use super::*;
use crate::{
    gpu::Context,
    graph::contract::{check_allocation, test_outputs},
};
use std::sync::Arc;

#[test]
fn empty_catalogue_requires_no_scratch() {
    let extent = [64, 64];
    let repair = Arc::new(Prepared::new(extent, vec![], 0, 25).unwrap());
    assert!(repair.regions.is_empty());
    let outputs = test_outputs(&repair, extent);
    assert_eq!(
        repair.declared_scratch_bytes(extent, &[true], &outputs),
        Some(0)
    );
}

#[test]
fn empty_cluster_has_no_work_even_beside_an_active_region() {
    let cluster = |points| Cluster {
        severity: 0,
        extent: [2, 2],
        origin: [20, 20],
        margin: 5,
        points,
    };
    let empty = Prepared::new([64, 64], vec![cluster(vec![])], 0, 5).unwrap();
    assert!(empty.is_identity());
    let mixed = Prepared::new(
        [64, 64],
        vec![cluster(vec![]), cluster(vec![[0, 0, 7]])],
        0,
        5,
    )
    .unwrap();
    assert_eq!(*mixed.batches, [[0, 1]]);
}

fn independent_and_overlapping_regions() -> Prepared {
    let clusters = [[20, 20], [21, 20], [45, 45], [46, 45]]
        .map(|origin| Cluster {
            severity: 0,
            extent: [2, 2],
            origin,
            margin: 5,
            points: vec![[0, 0, 7]],
        })
        .into();
    Prepared::new([64, 64], clusters, 0, 5).unwrap()
}

#[test]
fn overlapping_search_regions_retain_catalogue_order() {
    let prepared = independent_and_overlapping_regions();
    assert_eq!(*prepared.batches, [[0, 2], [2, 2]]);
    assert_eq!(
        prepared
            .regions
            .iter()
            .map(|r| r.rect[0])
            .collect::<Vec<_>>(),
        vec![14, 39, 15, 40]
    );
}

#[test]
#[ignore = "gpu"]
fn parallel_cluster_regions_match_serial_order_exactly() {
    let parallel = independent_and_overlapping_regions();
    let mut serial = parallel.clone();
    let mut regions = serial.regions.to_vec();
    regions.sort_by_key(|r| (r.rect[1], r.rect[0]));
    serial.regions = regions.into();
    serial.batches = (0..serial.regions.len() as u32)
        .map(|i| [i, 1])
        .collect::<Vec<_>>()
        .into();
    let values: Vec<f32> = (0..64 * 64 * 3)
        .map(|i| ((i * 73 + i * i * 7) % 4093) as f32 * 0.125)
        .collect();
    let gpu = Context::test();
    let input = gpu.upload("Cluster dependency input", &values).unwrap();
    let run = |prepared: Prepared| {
        let before = gpu.executor().activity();
        let output = check_allocation(
            gpu.executor(),
            "ChromaClusters",
            &Arc::new(prepared),
            [64, 64],
            &[(&input, [64, 64])],
            &[true],
        );
        assert_eq!(
            gpu.executor().activity().since(before).device_copy_bytes,
            input.size()
        );
        gpu.readback(output.buffer()).unwrap()
    };
    let result = run(parallel);
    assert_eq!(result, run(serial));
    let original = bytemuck::cast_slice::<_, u8>(&values);
    assert!(result != original);
    assert!(gpu.readback(&input).unwrap() == original);
}

#[test]
#[ignore = "gpu"]
fn cluster_without_a_valid_candidate_uses_the_kernel_fallback() {
    let cluster = Cluster {
        severity: 0,
        extent: [1, 1],
        origin: [3, 3],
        margin: 5,
        points: vec![[0, 0, 7]],
    };
    let extent = [5, 5];
    let prepared = Prepared::new(extent, vec![cluster], 0, 5).unwrap();
    assert_eq!(prepared.regions[0].ranges[3], 0);
    let gpu = Context::test();
    let mut pixels = [1_f32; 5 * 5 * 3];
    let input = gpu.upload("Cluster with no template", &pixels).unwrap();
    let output = check_allocation(
        gpu.executor(),
        "ChromaClusters",
        &Arc::new(prepared),
        extent,
        &[(&input, extent)],
        &[true],
    );
    let target = (5 + 1) * 3;
    pixels[target..target + 3].fill(0.);
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::cast_slice::<_, u8>(&pixels)
    );
}
