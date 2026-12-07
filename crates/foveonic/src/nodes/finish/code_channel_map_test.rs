//! Checks normalized integral mixing, the exact equal-weight mean and red-to-blue copies.

use super::*;

fn map(input: &[[f32; 3]], prepared: &Prepared) -> Vec<[f32; 3]> {
    let gpu = Context::test();
    let source = gpu
        .upload("Channel map input", input.as_flattened())
        .unwrap();
    let output = apply(&gpu, &source, prepared, &mut Profile::default()).unwrap();
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(&output).unwrap())
        .as_chunks::<3>()
        .0
        .to_vec()
}

const INPUT: [[f32; 3]; 4] = [
    [10., 11., 13.],
    [1., 1., 2.],
    [60000., 65000., 64000.],
    [3., 7., 12.],
];

#[test]
fn rejects_non_finite_weights_and_empty_extent() {
    assert!(Prepared::mix([1, 1], [1., f64::NAN, 1.]).is_err());
    assert!(Prepared::mix([0, 1], [1.; 3]).is_err());
    assert!(Prepared::copy_red_to_blue([0, 1]).is_err());
}

#[test]
#[ignore = "requires a GPU"]
fn equal_and_zero_weights_replicate_the_floored_integer_mean() {
    let expected: Vec<_> = INPUT
        .iter()
        .map(|rgb| [((rgb[0] + rgb[1] + rgb[2]) as u32 / 3) as f32; 3])
        .collect();
    for weights in [[1., 1., 1.], [0., 0., 0.], [5., 5., 5.]] {
        let prepared = Prepared::mix([4, 1], weights).unwrap();
        assert_eq!(map(&INPUT, &prepared), expected, "weights {weights:?}");
    }
}

#[test]
#[ignore = "requires a GPU"]
fn weights_are_normalized_and_results_clamped_to_codes() {
    let prepared = Prepared::mix([4, 1], [2., 0., 0.]).unwrap();
    let reds: Vec<_> = INPUT.iter().map(|rgb| [rgb[0]; 3]).collect();
    assert_eq!(map(&INPUT, &prepared), reds);
    let prepared = Prepared::mix([4, 1], [-1., 2., 0.]).unwrap();
    let output = map(&INPUT, &prepared);
    assert_eq!(output[0], [12.; 3]);
    assert_eq!(output[2], [65535.; 3]);
    let prepared = Prepared::mix([4, 1], [2., -1., 0.]).unwrap();
    assert_eq!(map(&INPUT, &prepared)[3], [0.; 3]);
}

#[test]
#[ignore = "requires a GPU"]
fn red_to_blue_copy_keeps_red_and_green() {
    let input = [[10.75, 20.25, 30.5], [400., 500., 600.]];
    let prepared = Prepared::copy_red_to_blue([2, 1]).unwrap();
    assert_eq!(
        map(&input, &prepared),
        [[10., 20., 10.], [400., 500., 400.]]
    );
}
