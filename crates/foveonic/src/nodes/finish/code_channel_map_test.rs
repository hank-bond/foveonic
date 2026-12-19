//! Checks normalized integral mixing, the exact equal-weight mean and red-to-blue copies.

use super::*;
use crate::{gpu::Context, graph::contract::run_for_test};

fn map(input: &[[f32; 3]], prepared: Prepared) -> Vec<[f32; 3]> {
    let gpu = Context::test();
    let source = gpu
        .upload("Channel map input", input.as_flattened())
        .unwrap();
    let extent = prepared.extent();
    let output = run_for_test(
        gpu.executor(),
        "CodeChannelMap",
        &prepared,
        extent,
        &[&source],
        &mut Default::default(),
    )
    .unwrap();
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap())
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
#[ignore = "gpu"]
fn equal_and_zero_weights_replicate_the_floored_integer_mean() {
    let expected: Vec<_> = INPUT
        .iter()
        .map(|rgb| [((rgb[0] + rgb[1] + rgb[2]) as u32 / 3) as f32; 3])
        .collect();
    for weights in [[1., 1., 1.], [0., 0., 0.], [5., 5., 5.]] {
        let prepared = Prepared::mix([4, 1], weights).unwrap();
        assert_eq!(map(&INPUT, prepared), expected, "weights {weights:?}");
    }
}

#[test]
#[ignore = "gpu"]
fn weights_are_normalized_and_results_clamped_to_codes() {
    let prepared = Prepared::mix([4, 1], [2., 0., 0.]).unwrap();
    let reds: Vec<_> = INPUT.iter().map(|rgb| [rgb[0]; 3]).collect();
    assert_eq!(map(&INPUT, prepared), reds);
    let prepared = Prepared::mix([4, 1], [-1., 2., 0.]).unwrap();
    let output = map(&INPUT, prepared);
    assert_eq!(output[0], [12.; 3]);
    assert_eq!(output[2], [65535.; 3]);
    let prepared = Prepared::mix([4, 1], [2., -1., 0.]).unwrap();
    assert_eq!(map(&INPUT, prepared)[3], [0.; 3]);
}

#[test]
#[ignore = "gpu"]
fn red_to_blue_copy_keeps_red_and_green() {
    let input = [[10.75, 20.25, 30.5], [400., 500., 600.]];
    let prepared = Prepared::copy_red_to_blue([2, 1]).unwrap();
    assert_eq!(map(&input, prepared), [[10., 20., 10.], [400., 500., 400.]]);
}

#[test]
fn integral_map_uses_the_fixed_rgb_grid_and_normalized_coefficients() {
    use crate::{
        graph::{Operation, RenderNode},
        recipe::Key,
    };
    let prepared = Prepared::mix([5, 3], [2., 0., 0.]).unwrap();
    let op = Operation::from(prepared);
    let port = &op.ports().outputs[0];
    assert_eq!(port.name, "channel-map.rgb");
    let extent = port.geometry.resolve([1, 1]);
    assert_eq!(extent, [5, 3]);
    assert_eq!(port.data.byte_len(extent).unwrap().exact(), Some(180));
    let red = [[1_f32, 0.], [0., 0.], [0., 0.]];
    assert_eq!(
        op.key(port.name),
        Key::pod(&[5_u32, 3, 1, 0]).slice(&[red; 3])
    );
    let input = &op.region_requirements().inputs[0];
    assert_eq!(input.support_rule, SupportRule::Pointwise);
    assert_eq!(input.window, Window::Whole);
}

#[test]
#[ignore = "gpu"]
fn rejects_transposed_input_with_the_same_byte_length() {
    let gpu = Context::test();
    let input = gpu
        .upload("Channel map input", INPUT.as_flattened())
        .unwrap();
    let result = run_for_test(
        gpu.executor(),
        "CodeChannelMap",
        &Prepared::copy_red_to_blue([4, 1]).unwrap(),
        [1, 4],
        &[&input],
        &mut Default::default(),
    );
    let error = result.err().expect("accepted transposed RGB input");
    assert!(error
        .to_string()
        .contains("channel mapping input geometry mismatch"));
}
