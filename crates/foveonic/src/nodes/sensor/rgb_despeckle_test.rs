//! Checks immutable RGB outlier filtering against independent equations.
use super::*;
use crate::{gpu::Context, graph::contract::run_for_test, profile::Profile};
use std::sync::Arc;

#[test]
fn rejects_invalid_controls() {
    assert!(Prepared::new([4, 9], [1.; 9], 1., [0.; 9]).is_err());
}

#[test]
#[ignore = "gpu"]
fn reduced_detection_repairs_bright_outliers_and_keeps_dark_details() {
    let gpu = Context::test();
    for divisor in [2, 4, 8] {
        let grid = crate::render::WorkingGrid::new(
            [72, 72],
            crate::render::Scale::new(divisor).unwrap(),
            8,
        )
        .unwrap()
        .with_halo(4)
        .unwrap();
        let prepared = Prepared::new([72, 72], [0.; 9], 1., [1., 0., 0., 0., 1., 0., 0., 0., 1.])
            .unwrap()
            .on_grid(grid, 1. / f64::from(divisor * divisor))
            .unwrap();
        let prepared = Arc::new(prepared);
        let [w, h] = grid.extent;
        let center = ((h / 2 * w + w / 2) * 3) as usize;
        for value in [0., 1000.] {
            let mut values = vec![100_f32; (w * h * 3) as usize];
            values[center..center + 3].fill(value);
            let input = gpu
                .upload("Reduced RGB detection fixture", &values)
                .unwrap();
            let output = run_for_test(
                gpu.executor(),
                "RgbDespeckle",
                &prepared,
                grid.extent,
                &[&input],
                &mut Profile::default(),
            )
            .unwrap();
            let bytes = gpu.readback(output.buffer()).unwrap();
            let result: &[f32] = bytemuck::cast_slice(&bytes);
            let expected = if value == 0. { 0. } else { 100. };
            assert!(result[center..center + 3]
                .iter()
                .all(|v| (*v - expected).abs() < 0.01));
            assert_eq!(
                gpu.readback(&input).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&values)
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn isolated_rgb_outlier_is_repaired() {
    let gpu = Context::test();
    let extent = [9, 9];
    let prepared =
        Prepared::new(extent, [0.; 9], 1., [1., 0., 0., 0., 1., 0., 0., 0., 1.]).unwrap();
    let mut values = vec![100_f32; 9 * 9 * 3];
    let center = (4 * 9 + 4) * 3;
    values[center..center + 3].fill(1000.);
    let input = gpu.upload("RGB outlier fixture", &values).unwrap();
    let output = run_for_test(
        gpu.executor(),
        "RgbDespeckle",
        &Arc::new(prepared),
        extent,
        &[&input],
        &mut Profile::default(),
    )
    .unwrap();
    let bytes = gpu.readback(output.buffer()).unwrap();
    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
    for value in &actual[center..center + 3] {
        assert!((value - 100.).abs() < 0.01);
    }
}
