//! Checks the quantized histogram filter domain, weight cutoffs and recorded parallel output.
use super::*;
use crate::gpu::Context;
use crate::test_fixtures::{self, fixture};

/// Largest difference from the recorded output, since parallel histogram
/// accumulation order may differ between graphics adapters.
const ADAPTER_TOLERANCE: f32 = 0.02;

#[allow(clippy::approx_constant)] // Calibrated coefficient, unrelated to LOG10_E.
const VARIANCE: [f64; 3] = [20.843, 0.4342, 8e-7];

fn blend_table(level: usize) -> Vec<f32> {
    let points: [f64; 15] = match level {
        1 => [
            0.33, 0.33, 0.33, 0.33, 0.33, 0.33, 0.33, 0.33, 0.34, 0.34, 0.36, 0.39, 0.43, 0.46,
            0.46,
        ],
        2 => [
            0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.51, 0.52, 0.53, 0.56, 0.6, 0.66, 0.7, 0.7,
        ],
        4 => [
            0.72, 0.72, 0.72, 0.72, 0.72, 0.72, 0.72, 0.73, 0.74, 0.76, 0.8, 0.86, 0.94, 1., 1.,
        ],
        _ => unreachable!(),
    };
    let positions = [
        0, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384,
    ];
    let mut result = vec![0.; ADAPTIVE_LENGTH];
    for segment in 0..14 {
        let start = positions[segment];
        let end = positions[segment + 1];
        for (index, value) in result.iter_mut().enumerate().take(end).skip(start) {
            *value = ((index - start) as f64 / (end - start) as f64) as f32;
            *value = value.mul_add(
                (points[segment + 1] - points[segment]) as f32,
                points[segment] as f32,
            );
        }
    }
    result[ADAPTIVE_LENGTH - 1] = points[14] as f32;
    result
}

#[test]
fn shared_tables_keep_the_established_key() {
    let filter = Prepared::new([17, 64], 11, VARIANCE, 0.1, 0.25, blend_table(2), 13000.).unwrap();
    let expected = Key::pod(&filter.params)
        .slice(&filter.ranges)
        .slice(&filter.weights)
        .slice(&filter.adaptive);
    assert_eq!(filter.key(), expected);
}

#[test]
fn validates_scalar_filter_domain() {
    let prepare = |kernel, strength, cutoff, normalization| {
        Prepared::new(
            [17, 64],
            kernel,
            VARIANCE,
            strength,
            cutoff,
            blend_table(2),
            normalization,
        )
    };
    assert!(prepare(11, 0.1, 0.25, 13000.).is_ok());
    assert!(prepare(10, 0.1, 0.25, 13000.).is_err());
    assert!(prepare(11, 0., 0.25, 13000.).is_err());
    assert!(prepare(11, 0.1, f32::NAN, 13000.).is_err());
    assert!(prepare(11, 0.1, 0.25, 0.).is_err());
}

#[test]
fn cutoff_bound_keeps_weights_that_round_up_to_one() {
    let prepared =
        Prepared::new([17, 64], 11, [1e12, 0., 0.], 1., 1., blend_table(2), 13000.).unwrap();
    // exp(-160²/1e12) rounds to Float32 one; exp(-176²/1e12)
    // rounds to its predecessor. An exact-double cutoff would lose this row.
    assert_eq!(prepared.ranges[512][0], 502);
    assert_eq!(prepared.ranges[512][2], 21);
}

#[test]
#[ignore = "gpu"]
fn parallel_filter_keeps_histogram_and_blend_output() {
    let fixture = fixture!("histogram-bilateral.json");
    let mut outputs = Vec::new();
    let gpu = Context::test();
    let [w, h] = [17, 64];
    let count = (w * h) as usize;
    let mut case = 0;
    for mean in [1000., 14000.] {
        for (kernel, strength, level) in [(5, 0.2, 1), (11, 0.2, 1), (11, 0.1, 2), (11, 0.05, 4)] {
            let pixels: Vec<f32> = (0..count)
                .map(|i| {
                    (mean + ((i * 137 + i * i * 31) % 180) as f64 - 90. + (i % 13) as f64 / 17.)
                        as f32
                })
                .collect();
            let prepared = Prepared::new(
                [w, h],
                kernel,
                VARIANCE,
                strength,
                0.25,
                blend_table(level),
                13000.,
            )
            .unwrap();
            let mut copies = Vec::new();
            let ctx = &mut Run::kernel_test(&gpu, prepared.extent(), &mut copies);
            let output = prepared
                .declare(&mut Builder::kernel_test(prepared.extent()))
                .apply(
                    ctx,
                    ReadBinding::new(&gpu.upload("Fixture scalar codes", &pixels).unwrap()),
                )
                .unwrap();
            let bytes = gpu.readback(output.buffer()).unwrap();
            let actual: &[f32] = bytemuck::cast_slice(&bytes);
            if !test_fixtures::updating() {
                let expected = &fixture["cases"][case];
                test_fixtures::assert_near(
                    &format!("case {case}"),
                    actual,
                    expected,
                    ADAPTER_TOLERANCE,
                );
            }
            outputs.push(actual.to_vec());
            let radius = kernel / 2;
            for y in 0..h {
                for x in 0..w {
                    if x < radius || y < radius || x + radius >= w || y + radius >= h {
                        let index = (y * w + x) as usize;
                        assert_eq!(actual[index], pixels[index]);
                    }
                }
            }
            case += 1;
        }
    }
    if test_fixtures::updating() {
        test_fixtures::update("histogram-bilateral.json", |f| {
            f["cases"] = serde_json::json!(outputs);
        });
    } else {
        assert_eq!(fixture["cases"].as_array().unwrap().len(), case);
    }
}
