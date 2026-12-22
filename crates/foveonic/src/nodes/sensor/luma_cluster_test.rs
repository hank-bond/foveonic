//! Checks stable cluster priorities, dependency batches and support validation.
use super::*;
use crate::graph::contract::{check_allocation, test_outputs};

fn test_clusters() -> Vec<Cluster> {
    [([16, 16], 5), ([16, 25], 8), ([48, 48], 5), ([16, 34], 5)]
        .map(|(origin, margin)| Cluster {
            origin,
            extent: [1, 1],
            margin,
            points: vec![[0, 0]],
        })
        .into()
}

#[test]
fn empty_catalogue_requires_no_scratch() {
    let extent = [64, 64];
    let repair = std::sync::Arc::new(Prepared::new(extent, vec![], 8).unwrap());
    let outputs = test_outputs(&repair, extent);
    assert_eq!(
        repair.declared_scratch_bytes(extent, &[true], &outputs),
        Some(0)
    );
}

#[test]
fn batches_preserve_dependencies_through_the_donor_patch_halo() {
    let p = Prepared::new([64, 64], test_clusters(), 8).unwrap();
    assert_eq!(*p.batches, [[0, 2], [2, 1], [3, 1]]);
    let order: Vec<_> = p.jobs.iter().map(|job| job.first_point).collect();
    assert_eq!(order, [0, 2, 1, 3]);
}

#[test]
#[ignore = "gpu"]
fn batched_repair_matches_catalogue_order() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let samples: Vec<f32> = (0..4096_u32)
        .map(|i| ((i * 17 + i / 11) % 503) as f32)
        .collect();
    let input = gpu.upload("Luma cluster input", &samples).unwrap();
    let repair = |p: Prepared, source: &crate::gpu::ReadGuard| {
        let p = std::sync::Arc::new(p);
        check_allocation(
            gpu.executor(),
            "LumaClusters",
            &p,
            p.extent(),
            &[(source, p.extent())],
            &[true],
        )
    };
    let p = Prepared::new([64, 64], test_clusters(), 8).unwrap();
    let batched = repair(p, &input);
    let mut serial = input;
    for cluster in test_clusters() {
        let p = Prepared::new([64, 64], vec![cluster], 8).unwrap();
        serial = repair(p, &serial).buffer().clone();
    }
    assert_eq!(
        gpu.readback(batched.buffer()).unwrap(),
        gpu.readback(&serial).unwrap()
    );
}

#[test]
fn rejects_clipped_or_duplicate_support() {
    let c = Cluster {
        origin: [12, 12],
        extent: [2, 2],
        margin: 5,
        points: vec![[0, 0], [0, 0]],
    };
    assert!(Prepared::new([32, 32], vec![c], 5).is_err());
}
