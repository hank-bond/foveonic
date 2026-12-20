//! Verifies polyphase coefficient metadata, retained untrimmed starts, row spill, and immutable GPU resampling.
use super::*;
use crate::gpu::Context;
use crate::test_fixtures::{self, fixture};
use serde_json::Value;

/// Largest difference in codes from the recorded output, for float32 GPU
/// arithmetic that differs between graphics adapters.
const ADAPTER_TOLERANCE: f32 = 0.005;
fn floats(v: &Value) -> Vec<f32> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect()
}
fn prepared(v: &Value) -> Prepared {
    let dims = |key: &str| std::array::from_fn(|i| v[key][i].as_u64().unwrap() as u32);
    Prepared::new(
        dims("source"),
        dims("target"),
        2,
        v["scale"].as_f64().unwrap() as f32,
    )
    .unwrap()
}
#[test]
fn polyphase_metadata_keeps_all_reduced_and_restore_scales() {
    let f = fixture!("resample.json");
    let mut recorded = Vec::new();
    for row in f["results"].as_array().unwrap() {
        for key in ["down", "up"] {
            let p = prepared(&row[key]);
            recorded.push(serde_json::json!({
                "taps": p.params.output[2],
                "phases": p.params.output[3],
                "starts": p.starts,
                "advance": p.params.advance[0],
                "weights": p.weights,
            }));
        }
    }
    if test_fixtures::updating() {
        test_fixtures::update("resample.json", |f| {
            let mut recorded = recorded.into_iter();
            for row in f["results"].as_array_mut().unwrap() {
                for key in ["down", "up"] {
                    for (name, value) in recorded.next().unwrap().as_object().unwrap() {
                        row[key][name] = value.clone();
                    }
                }
            }
        });
    } else {
        let cases = f["results"].as_array().unwrap().iter();
        for (case, metadata) in cases
            .flat_map(|row| [&row["down"], &row["up"]])
            .zip(&recorded)
        {
            for (key, value) in metadata.as_object().unwrap() {
                assert_eq!(&case[key], value, "{key}");
            }
        }
    }
    assert!(Prepared::new([96, 80], [36, 30], 1, 0.25).is_err());
    assert!(Prepared::new([96, 80], [35, 30], 1, 0.375).is_err());
    assert!(Prepared::new([1, 1], [32, 24], 1, 0.5).is_err());
}
#[test]
#[ignore = "gpu"]
fn gpu_polyphase_keeps_down_restore_scalar_rows_and_tile_resets() {
    let gpu = Context::test();
    let f = fixture!("resample.json");
    let source = floats(&f["input"]);
    let mut recorded = Vec::new();
    for row in f["results"].as_array().unwrap() {
        let mut values = source.clone();
        for key in ["down", "up"] {
            let v = &row[key];
            let p = prepared(v);
            // Two tiles must each restart the filter.
            let two: Vec<f32> = values.iter().chain(&values).copied().collect();
            let input = Scratch::upload(&gpu, "Resample fixture", &two).unwrap();
            let retained = input.buffer().clone();
            let mut copies = vec![];
            let ctx =
                &mut Run::kernel_test(&gpu, [p.params.source[0], p.params.source[1]], &mut copies);
            let out = apply(ctx, input, &p, 3).unwrap();
            let samples =
                bytemuck::cast_slice::<u8, f32>(&gpu.readback(out.buffer()).unwrap()).to_vec();
            assert!(
                gpu.readback(&retained).unwrap() == bytemuck::cast_slice::<f32, u8>(&two),
                "resampling changed input"
            );
            let (first, second) = samples.split_at(samples.len() / 2);
            assert_eq!(first, second, "{key} tiles differ");
            let scalar: Vec<f32> = two.as_chunks::<3>().0.iter().map(|v| v[0]).collect();
            let input = Scratch::upload(&gpu, "Scalar resample fixture", &scalar).unwrap();
            let out = apply(ctx, input, &p, 1).unwrap();
            let bytes = gpu.readback(out.buffer()).unwrap();
            let expected: Vec<f32> = samples.as_chunks::<3>().0.iter().map(|v| v[0]).collect();
            let max = bytemuck::cast_slice::<u8, f32>(&bytes)
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0_f32, f32::max);
            assert!(max < 0.005, "scalar {key} max {max}");
            if !test_fixtures::updating() {
                let label = format!("{key} scale {}", v["scale"]);
                test_fixtures::assert_near(&label, first, &v["pixels"], ADAPTER_TOLERANCE);
            }
            values = first.to_vec();
            recorded.push(values.clone());
        }
    }
    if test_fixtures::updating() {
        test_fixtures::update("resample.json", |f| {
            let mut recorded = recorded.iter();
            for row in f["results"].as_array_mut().unwrap() {
                for key in ["down", "up"] {
                    row[key]["pixels"] = serde_json::json!(recorded.next().unwrap());
                }
            }
        });
    }
}

#[test]
#[ignore = "gpu"]
fn refuse_scalar_storage_as_rgb_tiles() {
    let gpu = Context::test();
    let f = fixture!("resample.json");
    let p = prepared(&f["results"][0]["down"]);
    let [w, h, tiles, _] = p.params.source;
    let plane = Scratch::upload(
        &gpu,
        "scalar samples",
        &vec![1.0f32; (w * h * tiles) as usize],
    )
    .unwrap();
    let mut copies = vec![];
    let ctx = &mut Run::kernel_test(&gpu, [w, h], &mut copies);
    assert!(
        apply(ctx, plane, &p, 3).is_err(),
        "accepted scalar storage as RGB tiles"
    );
}
