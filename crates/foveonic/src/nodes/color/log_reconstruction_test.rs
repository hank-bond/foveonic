//! Checks guided log reconstruction contracts, physical decay extent and fixture outputs.
use super::*;
use crate::test_fixtures::{self, fixture};
use crate::{gpu::Context, graph::contract::run_for_test};
#[test]
fn rejects_invalid_log_reconstruction_controls() {
    assert!(Prepared::new([16, 16], [0.; 10]).is_err());
    assert!(Prepared::new([2, 2], [1.; 10]).is_err());
}

#[test]
fn log_decay_uses_native_physical_extent_and_ignores_allocation_padding() {
    use crate::render::{Scale, WorkingGrid};
    let controls = [0.0011, 0.0019, 0.019, 1., 0.55, 5., 7., 0.7, 3., 1.];
    let native = Prepared::new([2640, 1760], controls).unwrap();
    for (index, control) in controls.iter().enumerate().take(3) {
        let original =
            1. / (std::f32::consts::LN_2 / (((2640 + 1760) >> 2) as f32 * control)).exp();
        assert_eq!(native.decay(index).to_bits(), original.to_bits());
    }
    for level in 0..32 {
        let scale = Scale::new(1 << level).unwrap();
        let grid = WorkingGrid::new([2640, 1760], scale, 8)
            .unwrap()
            .with_halo(8)
            .unwrap();
        let padded = WorkingGrid::new([2640, 1760], scale, 8)
            .unwrap()
            .with_halo(64)
            .unwrap();
        let first = native.clone().on_grid(grid).unwrap();
        let second = native.clone().on_grid(padded).unwrap();
        assert_eq!(first.extent, grid.extent);
        for index in 0..3 {
            assert_eq!(first.decay(index), second.decay(index));
            assert!(first.decay(index).is_finite());
            let expected = native.decay(index).powf(scale.divisor() as f32);
            assert!((first.decay(index) - expected).abs() < 1e-5);
        }
        if scale.is_reduced() {
            assert_ne!(
                first.parameter_key(),
                second.parameter_key(),
                "allocation geometry stays part of identity"
            );
        }
    }
}
#[test]
#[ignore = "gpu"]
fn gpu_log_reconstruction_keeps_its_bounded_output() {
    let f = fixture!("log-reconstruction.json");
    let gpu = Context::test();
    let mut outputs = Vec::new();
    for case in f["cases"].as_array().unwrap() {
        let array = |name: &str| {
            case[name]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap() as f32)
                .collect::<Vec<_>>()
        };
        let original = gpu
            .upload("Log reconstruction original", &array("original"))
            .unwrap();
        let filtered = gpu
            .upload("Log reconstruction filtered", &array("filtered"))
            .unwrap();
        let p = Prepared::new(
            [
                case["width"].as_u64().unwrap() as u32,
                case["height"].as_u64().unwrap() as u32,
            ],
            std::array::from_fn(|i| case["controls"][i].as_f64().unwrap() as f32),
        )
        .unwrap();
        let before = gpu.executor().activity();
        let out = run_for_test(
            gpu.executor(),
            "LogReconstruct",
            &p,
            p.extent,
            &[&original, &filtered],
            &mut Default::default(),
        )
        .unwrap();
        let activity = gpu.executor().activity().since(before);
        assert_eq!(activity.device_copy_bytes, 0);
        assert_eq!(activity.dispatches, 23);
        assert_eq!(
            out.buffer().size(),
            u64::from(p.extent[0] * p.extent[1]) * 12
        );
        let actual = bytemuck::cast_slice::<u8, f32>(&gpu.readback(out.buffer()).unwrap()).to_vec();
        assert!(actual.iter().all(|v| v.is_finite()));
        outputs.push(actual);
    }
    if test_fixtures::updating() {
        return test_fixtures::update("log-reconstruction.json", |f| {
            for (case, output) in f["cases"].as_array_mut().unwrap().iter_mut().zip(&outputs) {
                case["expected"] = serde_json::json!(output);
            }
        });
    }
    for (case, output) in f["cases"].as_array().unwrap().iter().zip(&outputs) {
        let label = format!("{}x{} signed code", case["width"], case["height"]);
        // Adapters may round a code differently.
        test_fixtures::assert_near(&label, output, &case["expected"], 1.);
    }
}

#[test]
fn both_log_inputs_require_the_prepared_grid() {
    use crate::graph::contract::InputGrid;
    let extent = [13, 9];
    let p = Prepared::new(extent, [1.; 10]).unwrap();
    for slot in 0..2 {
        let bound = p.bind(extent, &|_| true, &|i| InputGrid {
            planned: extent,
            stored: if i == slot { [9, 13] } else { extent },
            bytes: 13 * 9 * 12,
        });
        assert!(bound.is_err());
    }
}
