//! Checks triangular RGB pyramid geometry, constant preservation and odd-grid restoration.

use super::*;
use crate::gpu::Context;

#[test]
fn rejects_empty_levels_and_keeps_explicit_ratio_geometry() {
    assert!(Prepared::new([1, 4], Ratio::Half).is_err());
    assert!(Prepared::new([0, 4], Ratio::Double).is_err());
    assert_eq!(
        Prepared::new([33, 35], Ratio::Half)
            .unwrap()
            .output_extent(),
        [16, 17]
    );
    assert_eq!(
        Prepared::new([33, 35], Ratio::Double)
            .unwrap()
            .output_extent(),
        [66, 70]
    );
}

#[test]
#[ignore = "gpu"]
fn half_sampling_preserves_constants_and_filters_alternating_pixels() {
    let gpu = Context::test();
    let pixels: Vec<f32> = (0..8)
        .flat_map(|_| (0..8).flat_map(|x| [7., if x % 2 == 0 { 0. } else { 16. }, -3.]))
        .collect();
    let input = gpu.upload("Alternating RGB", &pixels).unwrap();
    let prepared = Prepared::new([8, 8], Ratio::Half).unwrap();
    let mut copies = Vec::new();
    let ctx = &mut Run::kernel_test(&gpu, prepared.extent(), &mut copies);
    let mut b = Builder::kernel_test(prepared.extent());
    let mut output = ctx
        .acquire(b.plane::<[f32; 3]>(
            "Test result",
            Zeroed,
            foveonic_engine::Geometry::Fixed(prepared.output_extent()),
        ))
        .unwrap()
        .flatten();
    prepared
        .declare(&mut b)
        .resample(ctx, ReadBinding::new(&input), &prepared, &mut output)
        .unwrap();
    let bytes = gpu.readback(output.buffer()).unwrap();
    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
    for y in 0..4 {
        for x in 1..3 {
            assert_eq!(&actual[(y * 4 + x) * 3..(y * 4 + x + 1) * 3], [7., 8., -3.]);
        }
    }
}

#[test]
fn doubling_can_restore_the_dropped_edge_of_an_odd_grid() {
    let half = Prepared::new([33, 35], Ratio::Half).unwrap();
    let restored = Prepared::double_to(half.output_extent(), [33, 35]).unwrap();
    assert_eq!(restored.extent(), [16, 17]);
    assert_eq!(restored.output_extent(), [33, 35]);
    assert!(Prepared::double_to([16, 17], [34, 35]).is_err());
    assert!(Prepared::double_to([16, 17], [31, 35]).is_err());
}
