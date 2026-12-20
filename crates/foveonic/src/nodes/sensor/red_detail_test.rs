//! Checks the disabled bypass, flat red planes, border columns and sharpening of a red peak.

use super::*;
use crate::{gpu::Context, graph::contract::run_for_test};

const EXTENT: [u32; 2] = [9, 7];

fn params(amount: u32) -> Params {
    Params {
        shape: [EXTENT[0], EXTENT[1], amount, 0],
        weights: [4096, 4096, 0, 0],
    }
}

fn run(input: &[f32], params: &Params) -> Vec<f32> {
    let gpu = Context::test();
    let source = gpu.upload("Red detail input", input).unwrap();
    let before = gpu.executor().activity();
    let output = run_for_test(
        gpu.executor(),
        "RedDetail",
        params,
        EXTENT,
        &[&source],
        &mut Default::default(),
    )
    .unwrap();
    assert_eq!(
        output.buffer().shares_storage(&source),
        params.shape[2] == 0
    );
    assert_eq!(
        gpu.executor().activity().since(before).dispatches,
        if params.shape[2] == 0 { 0 } else { 2 }
    );
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec()
}

fn layers(red: impl Fn(u32, u32) -> f32) -> Vec<f32> {
    (0..EXTENT[0] * EXTENT[1])
        .flat_map(|i| {
            let (x, y) = (i % EXTENT[0], i / EXTENT[0]);
            [red(x, y), 700. + x as f32, 300. + y as f32]
        })
        .collect()
}

#[test]
#[ignore = "gpu"]
fn zero_amount_and_flat_red_leave_layers_unchanged() {
    let input = layers(|x, y| 1000. + (x * y) as f32);
    assert_eq!(run(&input, &params(0)), input);
    let flat = layers(|_, _| 1200.);
    assert_eq!(run(&flat, &params(300)), flat);
}

#[test]
#[ignore = "gpu"]
fn a_red_peak_is_sharpened_while_green_blue_and_border_columns_stay() {
    let center = [4, 3];
    let input = layers(|x, y| if [x, y] == center { 3000. } else { 1000. });
    let output = run(&input, &params(300));
    let red = |data: &[f32], x: u32, y: u32| data[((y * EXTENT[0] + x) * 3) as usize];
    assert!(red(&output, 4, 3) > 3000., "peak {}", red(&output, 4, 3));
    assert!(
        red(&output, 3, 3) < 1000.,
        "left neighbor {}",
        red(&output, 3, 3)
    );
    for (i, (a, b)) in output.iter().zip(&input).enumerate() {
        let x = (i / 3) as u32 % EXTENT[0];
        if i % 3 != 0 || x == 0 || x == EXTENT[0] - 1 {
            assert_eq!(a, b, "sample {i} changed");
        }
    }
}
