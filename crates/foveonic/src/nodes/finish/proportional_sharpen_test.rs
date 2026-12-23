//! Checks adaptive proportional sharpening limits, rounding and highlighted overflow.
use super::*;
#[test]
fn rejects_invalid_controls() {
    assert!(Prepared::new([1, 1], vec![], 1., 100., 0.35, 1., true).is_err());
}

#[test]
#[ignore = "gpu"]
fn proportional_sharpen_reads_signed_detail_on_the_rgb_grid() {
    use crate::graph::contract::{check_allocation, run_for_test_with_grids};

    let gpu = crate::gpu::Context::test();
    let extent = [5, 1];
    let prepared = Prepared::new(extent, vec![1.], 1., 20., 0.2, 1., true).unwrap();
    let source = [48_f32, 100., 100., 50., 65535.].map(|v| [v; 3]);
    let signal = [400_f32, 4., -4., 400., 4.];
    let rgb = gpu.upload("RGB codes", &source).unwrap();
    let detail = gpu.upload("Quarter-code detail", &signal).unwrap();
    let run = |rgb_grid, detail_grid| {
        run_for_test_with_grids(
            gpu.executor(),
            "ProportionalSharpen",
            &prepared,
            extent,
            &[(&rgb, rgb_grid), (&detail, detail_grid)],
            &mut Default::default(),
        )
    };
    assert!(run(extent, [1, 5]).is_err());
    assert!(run([1, 5], extent).is_err());
    let output = check_allocation(
        gpu.executor(),
        "ProportionalSharpen",
        &prepared,
        extent,
        &[(&rgb, extent), (&detail, extent)],
        &[true],
    );
    let expected = [48_f32, 101., 99., 60., 65534.].map(|v| [v; 3]);
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::bytes_of(&expected)
    );
    assert_eq!(gpu.readback(&rgb).unwrap(), bytemuck::bytes_of(&source));
    assert_eq!(gpu.readback(&detail).unwrap(), bytemuck::bytes_of(&signal));
}
