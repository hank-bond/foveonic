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
