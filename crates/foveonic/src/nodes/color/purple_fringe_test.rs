//! Checks purple-fringe active bounds and control validation.

use super::*;

const IDENTITY: [f64; 9] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];

#[test]
fn excludes_uninitialized_odd_axis_tails_and_invalid_controls() {
    assert!(Prepared::new([19, 17], [1, 1, 18, 15], [1.; 3], IDENTITY).is_ok());
    assert!(Prepared::new([19, 17], [1, 1, 19, 15], [1.; 3], IDENTITY).is_err());
    assert!(Prepared::new([19, 17], [1, 1, 18, 16], [1.; 3], IDENTITY).is_err());
    assert!(Prepared::new([18, 16], [1, 1, 17, 14], [0.; 3], IDENTITY).is_err());
    let p = Prepared::new([18, 16], [1, 1, 17, 14], [1.; 3], IDENTITY).unwrap();
    assert_eq!(p.extent(), [18, 16]);
    let expected = Key::pod(&p.params).slice(&p.tables).with(&p.matrix);
    assert_eq!(Arc::new(p).node_key("purple-fringe.rgb"), expected);
    assert_eq!(spatial(19).len(), 18);
}

#[test]
#[ignore = "gpu"]
fn three_passes_keep_the_original_and_correct_only_the_active_area() {
    use crate::graph::contract::{run_for_test, run_for_test_with_grids};

    let gpu = crate::gpu::Context::test();
    let extent = [2337, 413];
    let [w, h] = extent;
    let pixels: Vec<_> = (0..(w * h * 3))
        .map(|i| ((107 * i) % 3000) as f32 - 100.)
        .collect();
    let input = gpu.upload("Optical correction", &pixels).unwrap();
    let prepared =
        Arc::new(Prepared::new(extent, [1, 1, w - 1, h - 2], [1.25, 1., 0.8], IDENTITY).unwrap());
    let before = gpu.executor().activity();
    assert!(run_for_test_with_grids(
        gpu.executor(),
        "PurpleFringe",
        &prepared,
        extent,
        &[(&input, [h, w])],
        &mut Default::default()
    )
    .is_err());
    let output = run_for_test(
        gpu.executor(),
        "PurpleFringe",
        &prepared,
        extent,
        &[&input],
        &mut Default::default(),
    )
    .unwrap();
    assert_eq!(gpu.executor().activity().since(before).dispatches, 3);
    let bytes = gpu.readback(output.buffer()).unwrap();
    let actual: &[f32] = bytemuck::cast_slice(&bytes);
    assert_eq!(actual.len(), pixels.len());
    assert!(gpu.readback(&input).unwrap() == bytemuck::cast_slice::<f32, u8>(&pixels));
    for (i, rgb) in actual.as_chunks::<3>().0.iter().enumerate() {
        let x = i as u32 % w;
        let y = i as u32 / w;
        if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
            assert_eq!(rgb, &pixels[i * 3..][..3]);
        }
    }
    // Samples at opposite edges from the original three-pass implementation.
    for (x, y, expected) in [
        (18, 1, [2833.753, -16.1267, 68.4865]),
        (2335, 411, [184.9272, 279.4599, 402.3691]),
    ] {
        let i = ((y * w + x) * 3) as usize;
        for (&v, target) in actual[i..i + 3].iter().zip(expected) {
            assert!(
                (v - target).abs() < 0.01,
                "({x}, {y}) expected {target}, got {v}"
            );
        }
    }
}
