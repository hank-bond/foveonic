//! Checks ordered blue averaging, immutable inputs and logical image bounds.

use super::*;

#[test]
fn rejects_empty_and_overflowing_geometry() {
    for extent in [[0, 1], [1, 0], [u32::MAX, 1], [65536, 65536]] {
        assert!(Params::new(extent).is_err());
    }
    assert!(Params::new([3, 5]).is_ok());
}

#[test]
#[ignore = "gpu"]
fn refresh_uses_the_doubled_grid_and_preserves_red_and_green() {
    let gpu = crate::gpu::Context::test();
    let params = Params::new([2, 1]).unwrap();
    let rgb = gpu
        .upload("Two RGB cells", &[1_f32, 2., 3., 4., 5., 6.])
        .unwrap();
    let blue = gpu
        .upload(
            "Four phases per cell",
            &[10_f32, 20., 30., 40., 50., 60., 70., 80.],
        )
        .unwrap();
    let refresh = |rgb, rgb_grid, blue_grid| {
        crate::graph::contract::run_for_test_with_grids(
            gpu.executor(),
            "BlueRefresh",
            &params,
            params.extent(),
            &[(rgb, rgb_grid), (&blue, blue_grid)],
            &mut Default::default(),
        )
    };
    assert!(refresh(&rgb, params.extent(), [2, 4]).is_err());
    assert!(refresh(&rgb, [1, 2], [4, 2]).is_err());
    assert!(refresh(&blue, params.extent(), [4, 2]).is_err());
    let output = crate::graph::contract::check_allocation(
        gpu.executor(),
        "BlueRefresh",
        &params,
        params.extent(),
        &[(&rgb, params.extent()), (&blue, [4, 2])],
        &[true],
    );
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&[1., 2., 35., 4., 5., 55.])
    );
}
