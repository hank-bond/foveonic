//! Checks control validation, preserved margins, flat and edge behavior and the adaptive blend.

use super::*;
use crate::gpu::Context;

const EXTENT: [u32; 2] = [24, 20];
const KERNEL: u32 = 5;

fn prepared(adaptive: f32) -> Prepared {
    Prepared::new(
        EXTENT,
        KERNEL,
        [20., 0.4, 8e-7],
        1.,
        0.05,
        vec![1.; INTENSITY_LENGTH],
        vec![adaptive; BLEND_LENGTH],
        16383.,
    )
    .unwrap()
}

fn filter(input: &[f32], prepared: &Prepared) -> Vec<f32> {
    let gpu = Context::test();
    let source = gpu.upload("Scalar bilateral input", input).unwrap();
    let mut copies = Vec::new();
    let ctx = &mut Run::kernel_test(&gpu, prepared.extent(), &mut copies);
    let output = prepared
        .declare(&mut Builder::kernel_test(prepared.extent()))
        .apply(ctx, ReadBinding::new(&source))
        .unwrap();
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec()
}

/// A vertical step of 3000 codes with small deterministic noise on each side.
fn step() -> Vec<f32> {
    (0..EXTENT[0] * EXTENT[1])
        .map(|i| {
            let x = i % EXTENT[0];
            let noise = ((i * 37) % 11) as f32 - 5.;
            let level = if x < EXTENT[0] / 2 { 1000. } else { 4000. };
            level + noise
        })
        .collect()
}

fn interior(x: u32, y: u32) -> bool {
    let radius = KERNEL / 2;
    x >= radius && x + radius + 1 < EXTENT[0] && y >= radius && y + 4 < EXTENT[1]
}

#[test]
fn shared_tables_keep_the_established_key() {
    let filter = prepared(0.5);
    let expected = Key::pod(&filter.params)
        .slice(&filter.intensity)
        .slice(&filter.range)
        .slice(&filter.adaptive);
    assert_eq!(filter.key(), expected);
}

#[test]
fn rejects_invalid_kernel_geometry_noise_and_tables() {
    let new = |extent: [u32; 2], kernel: u32, noise: [f64; 3], adaptive: usize| {
        Prepared::new(
            extent,
            kernel,
            noise,
            1.,
            0.05,
            vec![1.; INTENSITY_LENGTH],
            vec![1.; adaptive],
            16383.,
        )
    };
    assert!(new(EXTENT, KERNEL, [1.; 3], BLEND_LENGTH).is_ok());
    assert!(new(EXTENT, 4, [1.; 3], BLEND_LENGTH).is_err());
    assert!(new(EXTENT, 33, [1.; 3], BLEND_LENGTH).is_err());
    assert!(new([9, 20], KERNEL, [1.; 3], BLEND_LENGTH).is_err());
    assert!(new(EXTENT, KERNEL, [-1., 1., 1.], BLEND_LENGTH).is_err());
    assert!(new(EXTENT, KERNEL, [1.; 3], BLEND_LENGTH - 1).is_err());
    assert!(prepared(1.).with_extent([9, 20]).is_err());
}

#[test]
#[ignore = "gpu"]
fn filtering_smooths_noise_within_each_side_of_an_edge_and_keeps_margins() {
    let input = step();
    let output = filter(&input, &prepared(1.));
    let mut before = 0.;
    let mut after = 0.;
    for (i, (a, b)) in output.iter().zip(&input).enumerate() {
        let (x, y) = (i as u32 % EXTENT[0], i as u32 / EXTENT[0]);
        if !interior(x, y) {
            assert_eq!(a, b, "margin ({x},{y}) changed");
            continue;
        }
        let level = if x < EXTENT[0] / 2 { 1000. } else { 4000. };
        assert!((a - level).abs() <= 5., "({x},{y}) {a} crossed the edge");
        before += (b - level).abs();
        after += (a - level).abs();
    }
    assert!(
        after < before / 2.,
        "noise {before} only reduced to {after}"
    );
}

#[test]
#[ignore = "gpu"]
fn flat_input_and_zero_blend_leave_samples_unchanged() {
    let flat = vec![2500.; (EXTENT[0] * EXTENT[1]) as usize];
    assert_eq!(filter(&flat, &prepared(1.)), flat);
    let input = step();
    assert_eq!(filter(&input, &prepared(0.)), input);
}
