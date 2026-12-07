//! Checks blue despeckle validation and bottom-edge pixel preservation.
use super::*;
#[test]
fn rejects_invalid_geometry_and_noise() {
    assert!(Prepared::new(
        [19, 17],
        [1.; 3],
        1.,
        10.,
        [3, 3, 16, 14],
        Stage::General,
        MissingContext::Reject
    )
    .is_ok());
    assert!(Prepared::new(
        [19, 17],
        [1.; 3],
        1.,
        10.,
        [3, 3, 16, 14],
        Stage::DarkPairs,
        MissingContext::Reject
    )
    .is_err());
    assert!(Prepared::new(
        [19, 18],
        [f32::NAN; 3],
        1.,
        10.,
        [3, 3, 16, 14],
        Stage::DarkPairs,
        MissingContext::Reject
    )
    .is_err());
}

#[test]
#[ignore = "requires GPU"]
fn physical_bottom_pairs_preserve_pixels_without_inventing_tail_context() {
    let extent = [24_u32, 20_u32];
    let mut pixels = vec![100_f32; (extent[0] * extent[1]) as usize];
    let x = 10;
    let y = extent[1] - 6;
    pixels[(y * extent[0] + x) as usize] = 0.;
    pixels[((y + 1) * extent[0] + x) as usize] = 0.;
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let source = gpu
        .upload("Dark pair at physical bottom context", &pixels)
        .unwrap();
    let prepared = |policy| {
        Prepared::new(
            extent,
            [1., 0., 0.],
            1.,
            10.,
            [0, 0, extent[0] - 1, extent[1] - 1],
            Stage::DarkPairs,
            policy,
        )
        .unwrap()
    };
    let keep = prepared(MissingContext::Preserve);
    let reject = prepared(MissingContext::Reject);
    assert!(keep.key() != reject.key());
    let output = apply(&gpu, &source, &keep, &mut Default::default()).unwrap();
    let actual = gpu.readback(&output).unwrap();
    assert_eq!(bytemuck::cast_slice::<u8, f32>(&actual), pixels);
    assert!(apply(&gpu, &source, &reject, &mut Default::default()).is_err());
    assert_eq!(
        gpu.readback(&source).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&pixels)
    );
}
