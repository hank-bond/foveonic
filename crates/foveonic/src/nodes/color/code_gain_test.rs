//! Checks signed gain quantization, clipping, and overflow limits against wide integer arithmetic.

use super::*;
use crate::graph::contract::run_for_test;

#[test]
fn rejects_invalid_parameters() {
    for gain in [0., -1., 64.01, f32::NAN, f32::INFINITY] {
        assert!(Prepared::new([17, 3], gain).is_err());
    }
    assert!(Prepared::new([0, 3], 1.).is_err());
    assert!(Prepared::new([17, 0], 1.).is_err());
}

#[test]
#[ignore = "gpu"]
fn signed_ramps_match_wide_integer_gain() {
    let gpu = crate::gpu::Context::test();
    // Complete signed input coverage includes fractional negatives, clipping
    // thresholds, and the extrema that overflow a direct i32 Q12 product.
    let extent = [256, 256];
    let samples: Vec<f32> = (i16::MIN..=i16::MAX)
        .flat_map(|sample| [f32::from(sample); 3])
        .collect();
    let input = gpu.upload("Signed gain ramp", &samples).unwrap();
    for gain in [1., 1.675, 2.5, 63.999, 64.] {
        let prepared = Prepared::new(extent, gain).unwrap();
        let output = run_for_test(
            gpu.executor(),
            "CodeGain",
            &prepared,
            extent,
            &[&input],
            &mut Default::default(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        let q12 = (gain * 4096.) as i64;
        for (index, (&sample, &actual)) in samples.iter().zip(actual).enumerate() {
            let expected = ((sample as i64 * q12) >> 12).clamp(-500, 24000) as f32;
            assert_eq!(actual, expected, "gain {gain}, sample {index}: {sample}");
        }
    }
}

#[test]
#[ignore = "gpu"]
fn gain_requires_the_declared_rgb_grid() {
    use crate::graph::contract::run_for_test_with_grids;

    let gpu = crate::gpu::Context::test();
    let extent = [3, 2];
    let gain = Prepared::new(extent, 1.).unwrap();
    let input = gpu.upload("Signed codes", &[1_f32; 18]).unwrap();
    let extra = gpu.upload("Extra RGB pixel", &[1_f32; 21]).unwrap();
    for (buffer, grid) in [(&input, [2, 3]), (&extra, extent)] {
        let result = run_for_test_with_grids(
            gpu.executor(),
            "CodeGain",
            &gain,
            extent,
            &[(buffer, grid)],
            &mut Default::default(),
        );
        assert!(
            result.is_err(),
            "accepted {grid:?} with {} bytes",
            buffer.size()
        );
    }
}
