//! Checks grid validation, preserved green and interpolated red and blue gains.

use super::*;

fn grid(extent: [u32; 2], value: impl Fn(u32, u32) -> f32) -> Grid {
    Grid {
        extent,
        values: (0..extent[0] * extent[1])
            .map(|i| value(i % extent[0], i / extent[0]))
            .collect(),
    }
}

fn run(extent: [u32; 2], red: Grid, blue: Grid, input: &[f32]) -> Vec<f32> {
    let gpu = Context::test();
    let prepared = Prepared::new(extent, red, blue).unwrap();
    let source = gpu.upload("Spatial gain input", input).unwrap();
    let output = apply(&gpu, &source, &prepared, &mut Profile::default()).unwrap();
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(&output).unwrap()).to_vec()
}

#[test]
fn rejects_small_mismatched_and_non_finite_grids() {
    let ok = || grid([3, 3], |_, _| 1.);
    assert!(Prepared::new([16, 8], ok(), ok()).is_ok());
    assert!(Prepared::new([1, 8], ok(), ok()).is_err());
    assert!(Prepared::new([16, 8], ok(), grid([3, 2], |_, _| 1.)).is_err());
    assert!(Prepared::new([16, 8], ok(), grid([3, 3], |_, _| f32::NAN)).is_err());
    assert!(Prepared::new([16, 8], grid([1, 3], |_, _| 1.), grid([1, 3], |_, _| 1.)).is_err());
}

#[test]
#[ignore = "requires a GPU"]
fn constant_gains_scale_red_and_blue_and_keep_green() {
    let extent = [16, 8];
    let input: Vec<f32> = (0..16 * 8 * 3).map(|i| 100. + i as f32).collect();
    let output = run(
        extent,
        grid([3, 3], |_, _| 2.),
        grid([3, 3], |_, _| 0.5),
        &input,
    );
    for (before, after) in input
        .as_chunks::<3>()
        .0
        .iter()
        .zip(output.as_chunks::<3>().0)
    {
        assert_eq!(after, &[before[0] * 2., before[1], before[2] * 0.5]);
    }
}

#[test]
#[ignore = "requires a GPU"]
fn gains_interpolate_between_knots_along_both_axes() {
    let extent = [16, 9];
    let input = vec![1000.; 16 * 9 * 3];
    // Red rises left to right and blue top to bottom, each from 1 to 2.
    let output = run(
        extent,
        grid([3, 3], |x, _| 1. + x as f32 / 2.),
        grid([3, 3], |_, y| 1. + y as f32 / 2.),
        &input,
    );
    let at = |x: usize, y: usize| &output[(y * 16 + x) * 3..][..3];
    assert_eq!(at(0, 0), [1000., 1000., 1000.]);
    assert_eq!(at(0, 8)[2], 2000.);
    for y in 0..9 {
        for x in 1..16 {
            assert!(at(x, y)[0] > at(x - 1, y)[0], "red must rise at ({x},{y})");
            assert_eq!(at(x, y)[2], at(0, y)[2], "blue must not vary along x");
        }
        assert!(
            (at(8, y)[0] - 1500.).abs() < 1e-3,
            "red midpoint at row {y}"
        );
    }
}
