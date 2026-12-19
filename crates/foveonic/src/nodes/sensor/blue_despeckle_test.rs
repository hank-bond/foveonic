//! Checks blue despeckle validation and bottom-edge pixel preservation.
use super::*;
#[test]
fn rejects_invalid_geometry_and_noise() {
    assert!(Prepared::general([19, 17], [1.; 3], 1., [3, 3, 16, 14]).is_ok());
    assert!(Prepared::dark_pairs([19, 17], [1.; 3], 1., 10.).is_err());
    assert!(Prepared::dark_pairs([19, 18], [f32::NAN; 3], 1., 10.).is_err());
}

#[test]
#[ignore = "gpu"]
fn physical_bottom_pairs_preserve_pixels_without_inventing_tail_context() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    // At height 20 the last row of the enlarged window is missing.
    for height in [20, 22] {
        let extent = [24, height];
        let first = 14 * 24 + 10;
        let second = first + 24;
        let mut pixels = vec![100_f32; (24 * height) as usize];
        pixels[first] = 0.;
        pixels[second] = 0.;
        let source = gpu.upload("Dark pair near the bottom", &pixels).unwrap();
        let prepared = Prepared::dark_pairs(extent, [1., 0., 0.], 1., 10.).unwrap();
        let output = crate::graph::contract::run_for_test(
            gpu.executor(),
            "BlueDespeckle",
            &prepared,
            extent,
            &[&source],
            &mut Default::default(),
        )
        .unwrap();
        let mut expected = pixels.clone();
        if height == 22 {
            expected[first] = 100.;
            expected[second] = 100.;
        }
        assert_eq!(
            gpu.readback(output.buffer()).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
        assert_eq!(
            gpu.readback(&source).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&pixels)
        );
    }
}
