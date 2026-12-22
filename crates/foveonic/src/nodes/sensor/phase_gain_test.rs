//! Checks phase-gain map geometry, value bounds and normalization.

use super::*;

#[test]
fn map_geometry_and_values_are_bounded() {
    for extent in [[0, 1], [1, 2], [u32::MAX, u32::MAX]] {
        assert!(Prepared::new(extent, [2, 2], vec![1.; 4], 14300.).is_err());
    }
    for map_extent in [[1, 2], [3, 2], [2, 3], [4, 4]] {
        assert!(Prepared::new([3, 5], map_extent, vec![1.; 4], 14300.).is_err());
    }
    assert!(Prepared::new([3, 5], [2, 2], vec![f32::NAN; 4], 14300.).is_err());
    assert!(Prepared::new([3, 5], [2, 2], vec![1.; 4], f32::NAN).is_err());
    assert!(Prepared::new([3, 5], [2, 2], vec![1.; 4], 14300.).is_ok());
}

#[test]
fn zero_support_identity_and_reduction_axes_are_normalized() {
    let identity = axis(7, 7);
    for (index, row) in identity.iter().enumerate() {
        assert_eq!(row.index[0], index as u32);
        assert_eq!(row.weight, [1., 0.]);
    }
    for (source, destination) in [(92, 10), (58, 9), (92, 100), (58, 65)] {
        for row in axis(source, destination) {
            assert!(row.index.iter().all(|&i| i < source));
            assert!((row.weight.iter().sum::<f32>() - 1.).abs() <= f32::EPSILON);
        }
    }
}

#[test]
#[ignore = "gpu"]
fn phase_gains_preserve_threshold_and_odd_edges() {
    use crate::{gpu::Context, graph::contract::check_allocation};
    use std::sync::Arc;

    let gpu = Context::test();
    let extent = [5, 3];
    let prepared = Arc::new(Prepared::new(extent, [2, 2], vec![2., 3., 4., 5.], 9.).unwrap());
    let samples = [
        [1_f32, 2., 3., 4., 5.],
        [6., 7., 8., 9., 10.],
        [11., 12., 13., 14., 15.],
    ];
    let input = gpu.upload("Blue samples", &samples).unwrap();
    let output = check_allocation(
        gpu.executor(),
        "PhaseGain",
        &prepared,
        extent,
        &[(&input, extent)],
        &[true],
    );
    let expected = [
        [2_f32, 6., 6., 12., 5.],
        [24., 35., 32., 9., 10.],
        [11., 12., 13., 14., 15.],
    ];
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::bytes_of(&expected)
    );
    assert_eq!(gpu.readback(&input).unwrap(), bytemuck::bytes_of(&samples));
}
