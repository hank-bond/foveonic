//! Checks control validation, pass-through samples and pulls toward the calibrated color curves.

use super::*;
use crate::gpu::Context;

const EXTENT: [u32; 2] = [12, 12];

fn run(input: &[f32], model: [f64; 9]) -> Vec<f32> {
    let gpu = Context::test();
    let prepared = Prepared::new(EXTENT, [1.; 3], model).unwrap();
    let source = gpu.upload("Chromatic ratio input", input).unwrap();
    let mut copies = Vec::new();
    let ctx = &mut Run::kernel(&gpu, EXTENT, &mut copies);
    let mut output = ctx
        .upload_scratch(
            Builder::kernel(EXTENT).table_slot("Chromatic ratio output", input.len()),
            &vec![f32::NAN; input.len()],
        )
        .unwrap();
    prepared
        .apply(
            ctx,
            prepared.declare(&mut Builder::kernel(EXTENT)),
            ReadBinding::new(&source),
            output.write(),
        )
        .unwrap();
    assert_eq!(
        gpu.readback(&source).unwrap(),
        bytemuck::cast_slice::<f32, u8>(input)
    );
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec()
}

/// Varied positive camera codes, with one pixel per non-positive case.
fn input() -> Vec<f32> {
    let mut rgb: Vec<f32> = (0..EXTENT[0] * EXTENT[1])
        .flat_map(|i| {
            let wave = (i * 37 % 23) as f32;
            [
                900. + 15. * wave,
                700. + 9. * wave,
                500. + 11. * (i % 7) as f32,
            ]
        })
        .collect();
    rgb[..3].copy_from_slice(&[0., 700., 500.]);
    rgb[3..6].copy_from_slice(&[900., -4., 500.]);
    rgb
}

#[test]
fn rejects_invalid_extent_gains_and_model() {
    let model = [1.; 9];
    assert!(Prepared::new([0, 4], [1.; 3], model).is_err());
    assert!(Prepared::new([4, 4], [1., 0., 1.], model).is_err());
    assert!(Prepared::new([4, 4], [1., f64::NAN, 1.], model).is_err());
    assert!(Prepared::new([4, 4], [1.; 3], [f64::INFINITY; 9]).is_err());
    assert!(Prepared::new([4, 4], [1.; 3], model).is_ok());
}

#[test]
#[ignore = "gpu"]
fn zero_noise_model_leaves_every_sample_unchanged() {
    let input = input();
    assert_eq!(run(&input, [0.; 9]), input);
}

/// The shader's green-from-red and red-from-green fits: constant, linear and quadratic terms.
const GREEN_FROM_RED: [[f32; 3]; 3] = [
    [0.4315, 0.6411, -0.0886],
    [0.6037, 0.7972, -0.3188],
    [0.3911, 0.8612, -0.1793],
];
const RED_FROM_GREEN: [[f32; 3]; 3] = [
    [-0.0234, -0.1164, 1.172],
    [-1.3267, 2.2284, 0.],
    [-2204.1, 4076.5, -1883.6],
];
/// A huge noise model gives every estimate a weight within this of one.
const RELATIVE_TOLERANCE: f32 = 1e-3;

/// The curve value at `x` nearest to `observed`.
fn nearest(fits: &[[f32; 3]; 3], x: f32, observed: f32) -> f32 {
    fits.map(|[c, l, q]| c + l * x + q * x * x)
        .into_iter()
        .min_by(|a, b| (a - observed).abs().total_cmp(&(b - observed).abs()))
        .unwrap()
}

#[test]
#[ignore = "gpu"]
fn large_noise_moves_green_and_red_onto_the_nearest_curves_and_keeps_blue() {
    let input = input();
    let output = run(&input, [1e12, 1e12, 1e12, 0., 0., 0., 0., 0., 0.]);
    for (i, (before, after)) in input
        .as_chunks::<3>()
        .0
        .iter()
        .zip(output.as_chunks::<3>().0)
        .enumerate()
    {
        assert!(after.iter().all(|v| v.is_finite()), "pixel {i}");
        assert_eq!(after[2], before[2], "blue changed at pixel {i}");
        if before.iter().any(|v| *v <= 0.) {
            assert_eq!(after, before, "non-positive pixel {i} changed");
            continue;
        }
        // Green follows the red/blue ratio; red then follows the new green/blue ratio.
        let blue = before[2];
        let ratio = before[0] / blue;
        let green = blue * nearest(&GREEN_FROM_RED, ratio, before[1] / blue);
        assert!(
            (after[1] - green).abs() <= RELATIVE_TOLERANCE * green,
            "pixel {i}: green {} vs curve {green}",
            after[1]
        );
        let red = blue * nearest(&RED_FROM_GREEN, after[1] / blue, ratio);
        // A negative estimate is rejected and red keeps its sample.
        let red = if red >= 0. { red } else { before[0] };
        assert!(
            (after[0] - red).abs() <= RELATIVE_TOLERANCE * red,
            "pixel {i}: red {} vs curve {red}",
            after[0]
        );
    }
}
