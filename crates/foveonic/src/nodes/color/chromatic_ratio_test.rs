//! Checks control validation, pass-through samples and pulls toward the calibrated color curves.

use super::*;

const EXTENT: [u32; 2] = [12, 12];

fn run(input: &[f32], model: [f64; 9]) -> Vec<f32> {
    let gpu = Context::test();
    let prepared = Prepared::new(EXTENT, [1.; 3], model).unwrap();
    let source = gpu.upload("Chromatic ratio input", input).unwrap();
    let output = apply(&gpu, &source, &prepared, &mut Profile::default()).unwrap();
    assert_eq!(
        gpu.readback(&source).unwrap(),
        bytemuck::cast_slice::<f32, u8>(input)
    );
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(&output).unwrap()).to_vec()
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
#[ignore = "requires a GPU"]
fn zero_noise_model_leaves_every_sample_unchanged() {
    let input = input();
    assert_eq!(run(&input, [0.; 9]), input);
}

#[test]
#[ignore = "requires a GPU"]
fn large_noise_moves_green_onto_the_nearest_curve_and_keeps_blue() {
    let input = input();
    let output = run(&input, [1e12, 1e12, 1e12, 0., 0., 0., 0., 0., 0.]);
    // The green estimate is blue times the curve value nearest the observed green/blue ratio.
    let curves = [
        [0.4315, 0.6411, -0.0886],
        [0.6037, 0.7972, -0.3188],
        [0.3911, 0.8612, -0.1793],
    ];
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
        let ratio = before[0] / before[2];
        let observed = before[1] / before[2];
        let nearest = curves
            .map(|[c, l, q]| c + l * ratio + q * ratio * ratio)
            .into_iter()
            .min_by(|a, b| (a - observed).abs().total_cmp(&(b - observed).abs()))
            .unwrap();
        let estimate = before[2] * nearest;
        assert!(
            (after[1] - estimate).abs() < 0.01 * estimate,
            "pixel {i}: green {} vs curve {estimate}",
            after[1]
        );
    }
}
