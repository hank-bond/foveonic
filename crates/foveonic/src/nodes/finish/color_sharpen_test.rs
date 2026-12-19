//! Checks recorded channel-sharpen output, wrapped sums and defined storage boundaries.

use super::*;
use crate::{gpu::Context, graph::contract::run_for_test};

#[test]
fn rejects_invalid_geometry_and_controls() {
    assert!(Params::new([2, 7], 1., 1.).is_err());
    assert!(Params::new([17, 7], 0., 1.).is_err());
    assert!(Params::new([17, 7], 1., f32::NAN).is_err());
}

#[test]
#[ignore = "gpu"]
fn channel_sharpen_keeps_wrapped_sum_output() {
    use crate::test_fixtures::{self, fixture};
    let cases = fixture!("channel-sharpen.json");
    let gpu = Context::test();
    let mut outputs = Vec::new();
    for case in cases.as_array().unwrap() {
        let read = |name: &str| -> Vec<f32> {
            case[name]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap() as f32)
                .collect()
        };
        let source = read("input");
        let input = gpu.upload("Channel sharpening fixture", &source).unwrap();
        let extent = [17, 7];
        let params = Params::new(
            extent,
            case["normalization"].as_f64().unwrap() as f32,
            case["amount"].as_f64().unwrap() as f32,
        )
        .unwrap();
        let output = run_for_test(
            gpu.executor(),
            "ColorSharpen",
            &params,
            extent,
            &[&input],
            &mut Default::default(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        outputs.push(actual.to_vec());
        assert!(actual
            .iter()
            .all(|v| v.is_finite() && (0. ..=65535.).contains(v)));
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&source)
        );
    }
    if test_fixtures::updating() {
        return test_fixtures::update("channel-sharpen.json", |f| {
            for (case, output) in f.as_array_mut().unwrap().iter_mut().zip(&outputs) {
                case["expected"] = serde_json::json!(output);
            }
        });
    }
    for (index, (case, output)) in cases.as_array().unwrap().iter().zip(&outputs).enumerate() {
        test_fixtures::assert_near(&format!("case {index}"), output, &case["expected"], 0.);
    }
}
