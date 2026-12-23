//! Checks ordered chroma repair parameters, dependency batches and serial-order equivalence.

use super::*;
use crate::{
    gpu::Context,
    graph::contract::{check_allocation, test_outputs},
};
use std::sync::Arc;

#[test]
fn empty_chroma_stages_keep_no_repair_records() {
    let prepared = Prepared::new(
        [12, 12],
        vec![],
        0,
        [1.; 9],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        false,
        false,
    )
    .unwrap();
    assert!(prepared.records.is_empty());
    let prepared = Arc::new(prepared);
    for stage in [Stage::Single, Stage::General] {
        let repair = prepared.stage(stage);
        let outputs = test_outputs(&repair, [12, 12]);
        assert_eq!(
            repair.declared_scratch_bytes([12, 12], &[true], &outputs),
            Some(0)
        );
    }
}

#[test]
fn rejects_singular_projection_and_invalid_geometry() {
    assert!(Prepared::new([12, 12], vec![], 0, [1.; 9], [0.; 9], false, false).is_err());
    assert!(Prepared::new(
        [0, 12],
        vec![],
        0,
        [1.; 9],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        false,
        false
    )
    .is_err());
}

#[test]
#[ignore = "gpu"]
fn directional_contrast_reduces_channels_after_neighbor_terms() {
    // Actual source patch whose mathematical directional contrasts tie. ARM
    // rounds each channel's four terms before reducing RGB; a twelve-term
    // accumulation chooses the other direction and changes blue by10.61codes.
    let neighbors = [
        [191., 289., 252.00056],
        [248., 366., 320.80136],
        [399., 581., 530.78467],
        [193., 307., 275.2149],
        [210., 330., 288.79483],
        [300., 397., 329.46985],
        [222., 359., 299.48468],
        [202., 321., 272.98138],
    ];
    let offsets = [
        (-1, -1),
        (0, -1),
        (1, -1),
        (-1, 0),
        (1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ];
    let mut values = vec![100_f32; 12 * 12 * 3];
    for (v, (dx, dy)) in neighbors.into_iter().zip(offsets) {
        let i = (((6 + dy) * 12 + 6 + dx) * 3) as usize;
        values[i..i + 3].copy_from_slice(&v);
    }
    values[(6 * 12 + 6) * 3..(6 * 12 + 6) * 3 + 3].copy_from_slice(&[191., 289., 220.05423]);
    let matrix = [
        4.065333233921296,
        -3.14764404296875,
        1.3201287183648875,
        -1.880045537623623,
        3.3568267822265625,
        -1.1666118982450264,
        1.194234720425999,
        -4.088043212890625,
        5.287586888080553,
    ];
    let prepared = Prepared::new(
        [12, 12],
        vec![[6, 6, 5119]],
        0,
        [
            24.362,
            0.04835,
            -0.000000125,
            15.16425,
            0.0275,
            -0.00000005,
            1.3026875,
            0.0271375,
            0.00000005,
        ],
        matrix,
        false,
        false,
    )
    .unwrap();
    let gpu = Context::test();
    let input = gpu.upload("Directional tie patch", &values).unwrap();
    let output = check_allocation(
        gpu.executor(),
        "ChromaRepair",
        &Arc::new(prepared).stage(Stage::Single),
        [12, 12],
        &[(&input, [12, 12])],
        &[true],
    );
    let bytes = gpu.readback(output.buffer()).unwrap();
    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
    assert!((actual[(6 * 12 + 6) * 3 + 2] - 251.39392).abs() < 0.0001);
}

#[test]
fn batches_preserve_neighbor_and_duplicate_dependencies() {
    let records = vec![
        [6, 6, 0, 0],
        [20, 20, 0, 0],
        [6, 7, 0, 0],
        [6, 6, 0, 0],
        [20, 21, 0, 0],
    ];
    let levels = schedule([40, 40], records.clone());
    assert_eq!(levels, schedule([40, 1_000_000], records.clone()));
    assert_eq!(
        levels,
        vec![
            vec![records[0], records[1]],
            vec![records[2], records[4]],
            vec![records[3]]
        ]
    );
}

#[test]
#[ignore = "gpu"]
fn parallel_batches_match_serial_record_order_exactly() {
    let extent = [40, 40];
    let gpu = Context::test();
    let values: Vec<f32> = (0..40 * 40 * 3)
        .map(|i| ((i * 73 + i * i * 7) % 4093) as f32 * 0.125)
        .collect();
    let input = gpu
        .upload("Ordered chroma dependency input", &values)
        .unwrap();
    for stage in [Stage::Single, Stage::General] {
        let bits = if matches!(stage, Stage::Single) {
            255
        } else {
            127
        };
        let records: Vec<_> = [[6, 6], [20, 20], [6, 7], [6, 6], [20, 21], [7, 8], [31, 12]]
            .map(|[y, x]| [y, x, bits | (7 << 12)])
            .into();
        let parallel = Prepared::new(
            extent,
            records.clone(),
            0,
            [0.; 9],
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            true,
            false,
        )
        .unwrap();
        let mut serial = parallel.clone();
        serial.records = records
            .into_iter()
            .map(|r| [r[0], r[1], r[2], 0])
            .collect::<Vec<_>>()
            .into();
        serial.batches = Default::default();
        serial.batches[stage as usize] = (0..serial.records.len() as u32)
            .map(|i| [i, 1])
            .collect::<Vec<_>>()
            .into();
        let run = |prepared: Prepared| {
            let output = check_allocation(
                gpu.executor(),
                "ChromaRepair",
                &Arc::new(prepared).stage(stage),
                extent,
                &[(&input, extent)],
                &[true],
            );
            gpu.readback(output.buffer()).unwrap()
        };
        let result = run(parallel);
        assert_eq!(result, run(serial), "{stage:?}");
        let original = bytemuck::cast_slice::<_, u8>(&values);
        assert!(result != original, "{stage:?}");
        assert!(gpu.readback(&input).unwrap() == original, "{stage:?}");
    }
}

#[test]
fn dense_schedule_matches_original_sparse_dependency_levels() {
    let records: Vec<_> = (0..20_000u32)
        .map(|i| {
            let y = 2 + ((i * 73 + i * i) % 508);
            let x = 2 + ((i * 31 + i * i * 3) % 508);
            [y, x, i, 0]
        })
        .collect();
    let mut prior = std::collections::HashMap::new();
    let mut expected: Vec<Vec<[u32; 4]>> = Vec::new();
    for &record in &records {
        let [y, x, _, _] = record;
        let mut level = 0;
        for py in y - 1..=y + 1 {
            for px in x - 1..=x + 1 {
                if let Some(&previous) = prior.get(&(py, px)) {
                    level = level.max(previous + 1);
                }
            }
        }
        prior.insert((y, x), level);
        if expected.len() <= level {
            expected.resize_with(level + 1, Vec::new);
        }
        expected[level].push(record);
    }
    assert_eq!(schedule([512, 512], records.clone()), expected);
    assert_eq!(schedule([512, 40_000], records), expected);
}
