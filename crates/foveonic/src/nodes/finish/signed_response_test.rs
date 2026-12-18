//! Checks signed photographic ordering and adjusted responses against scalar code-domain evaluation.

use super::*;
use crate::{color_space::TransferFunction, gpu::Context, profile::Profile};

const ROOT_SAMPLES: [[i32; 3]; 13] = [
    [-4096, -1024, -1],
    [0, 1, 31],
    [32, 815, 816],
    [817, 818, 819],
    [820, 1024, 2048],
    [2048, 4096, 6144],
    [4096, 2048, 1024],
    [6144, 4096, 2048],
    [8128, 8159, 8160],
    [8161, 8192, 12288],
    [16384, 24576, 32767],
    [4096, 4096, 4096],
    [800, 4096, 7000],
];

fn lookup(prepared: &Prepared, table: usize, code: i32) -> i32 {
    prepared.tables[table * LUT_LEN + (code as u16) as usize]
}

fn scalar_tone(prepared: &Prepared, strength: i32, root: [i32; 3], detail: i32) -> [i32; 3] {
    let addition = (i64::from(detail) * i64::from(strength)) >> 14;
    std::array::from_fn(|channel| {
        let code = i64::from(root[channel]) + addition;
        let linear = lookup(prepared, 0, code as i32).min(32767);
        let root = lookup(prepared, 1, linear);
        lookup(prepared, 2 + channel, root)
    })
}

fn scalar_saturate(prepared: &Prepared, rgb: [i32; 3]) -> [i32; 3] {
    std::array::from_fn(|channel| {
        let sum: i64 = rgb
            .iter()
            .enumerate()
            .map(|(j, value)| i64::from(prepared.saturation[channel * 3 + j]) * i64::from(*value))
            .sum();
        ((sum + 2048) >> 12) as i32
    })
}

fn scalar_response(prepared: &Prepared, codes: [i32; 3]) -> [f32; 3] {
    codes.map(|code| f32::from_bits(lookup(prepared, 5, code) as u32))
}

#[test]
fn saturation_uses_equal_channel_weights_and_reference_integer_rounding() {
    for saturation in [-1., -0.65, 0., 0.8, 1.] {
        let p = prepare(
            Controls {
                saturation,
                ..Controls::default()
            },
            [1.; 3],
            ToneAdjustments::default(),
            TransferFunction::Power(461. / 256.),
        )
        .unwrap();
        // A unit control changes saturation by one half. The neutral axis is
        // the arithmetic mean, unlike the weighted-luminance floating node.
        let off = (-saturation / 6. * 4096. + 0.5) as i32;
        let diagonal = ((1. + saturation / 3.) * 4096. + 0.5) as i32;
        for row in 0..3 {
            for column in 0..3 {
                assert_eq!(
                    p.saturation[row * 3 + column],
                    if row == column { diagonal } else { off }
                );
            }
        }
        let rgb = [300, 1800, 7200];
        let expected = std::array::from_fn(|channel| {
            let other = rgb[(channel + 1) % 3] + rgb[(channel + 2) % 3];
            (diagonal * rgb[channel] + off * other + 2048) >> 12
        });
        assert_eq!(scalar_saturate(&p, rgb), expected);
        // Integer coefficient rounding can slightly shift even a neutral input.
        let neutral = scalar_saturate(&p, [4096; 3]);
        assert_eq!(neutral, [diagonal + 2 * off; 3]);
    }
}

#[test]
#[ignore = "gpu"]
fn gpu_signed_response_matches_scalar_with_adjusted_tone_saturation_and_detail() {
    let gpu = Context::test();
    let source: Vec<f32> = ROOT_SAMPLES
        .into_iter()
        .flatten()
        .map(|v| v as f32)
        .collect();
    let detail: Vec<f32> = (0..ROOT_SAMPLES.len())
        .map(|i| [-31., 0., 47.][i % 3])
        .collect();
    let source_gpu = gpu
        .upload("Signed response boundary roots", &source)
        .unwrap();
    let detail_gpu = gpu
        .upload("Signed response signed detail", &detail)
        .unwrap();
    let controls = [
        Controls::default(),
        Controls {
            exposure: 0.7,
            shadows: -0.4,
            contrast: 0.3,
            highlights: -0.2,
            saturation: 0.8,
        },
        Controls {
            exposure: -0.8,
            shadows: 0.6,
            contrast: -0.5,
            highlights: 0.4,
            saturation: -0.65,
        },
    ];
    let mut ordering_discriminators = 0;
    let mut control_outputs = Vec::new();
    for (c, amount) in controls.into_iter().zip([0., 0.5, -1.]) {
        let strength = ((amount + 1.) * DETAIL_Q14_UNIT) as i32;
        let prepared = prepare(
            c,
            [0.9, 1.1, 0.8],
            ToneAdjustments {
                exposure: 0.6,
                shadows: -0.2,
                contrast: 0.4,
                highlights: 0.2,
            },
            TransferFunction::Power(461. / 256.),
        )
        .unwrap();
        let output = crate::graph::contract::run_for_test(
            gpu.executor(),
            "SignedPhotographic",
            &Photographic::new(Arc::new(prepared.clone()), amount).unwrap(),
            [ROOT_SAMPLES.len() as u32, 1],
            &[&source_gpu, &detail_gpu],
            &mut Profile::default(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        for (pixel, root) in ROOT_SAMPLES.into_iter().enumerate() {
            let toned = scalar_tone(&prepared, strength, root, detail[pixel] as i32);
            let expected = scalar_response(&prepared, scalar_saturate(&prepared, toned));
            for channel in 0..3 {
                assert_eq!(
                    actual[pixel * 3 + channel].to_bits(),
                    expected[channel].to_bits(),
                    "pixel {pixel}, channel {channel}, controls {c:?}"
                );
            }
            // Guard the fixture itself: moving saturation before channel tone
            // must produce a detectably different result for these colors.
            let reordered = scalar_tone(
                &prepared,
                strength,
                scalar_saturate(&prepared, root),
                detail[pixel] as i32,
            );
            ordering_discriminators +=
                usize::from(scalar_response(&prepared, reordered) != expected);
        }
        control_outputs.push(bytes);
    }
    assert!(
        ordering_discriminators > 10,
        "samples must detect a saturation/tone reordering"
    );
    assert!(control_outputs.windows(2).all(|pair| pair[0] != pair[1]));
    assert_eq!(
        gpu.readback(&source_gpu).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&source)
    );
}

#[test]
#[ignore = "gpu"]
fn protected_classic_saturation_matches_profile_sampling_and_preserves_neutral_response() {
    let gpu = Context::test();
    let samples = [
        [0.7, 0.3, 0.2],
        [1.8, 0.15, 0.05],
        [0.4; 3],
        [0.02, 0.03, 0.04],
    ];
    let values: Vec<f32> = samples
        .into_iter()
        .flatten()
        .map(|v| (v * SIGNAL_CODE_UNIT).round() as f32)
        .collect();
    let input = gpu.upload("Classic saturation samples", &values).unwrap();
    let mut variants = Vec::new();
    for protect in [false, true] {
        let prepared = prepare(
            Controls {
                saturation: 2.,
                ..Default::default()
            },
            [1.; 3],
            ToneAdjustments::default(),
            TransferFunction::Power(461. / 256.),
        )
        .unwrap()
        .with_clipping_protection(protect);
        let output = crate::graph::contract::run_for_test(
            gpu.executor(),
            "LinearSignedResponse",
            &Arc::new(prepared.clone()),
            [samples.len() as u32, 1],
            &[&input],
            &mut Profile::default(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        for (i, sample) in values.as_chunks::<3>().0.iter().enumerate() {
            let expected = prepared.evaluate_linear(std::array::from_fn(|c| {
                f64::from(sample[c]) / SIGNAL_CODE_UNIT
            }));
            for c in 0..3 {
                assert!((f64::from(actual[i * 3 + c]) - expected[c]).abs() < 0.002);
            }
        }
        variants.push(actual.to_vec());
    }
    assert_ne!(variants[0][..6], variants[1][..6]);
    assert_eq!(variants[0][6..9], variants[1][6..9]);
}

#[test]
fn fused_detail_saturates_where_standalone_detail_rejects_overflow() {
    let response = Arc::new(
        prepare(
            Controls::default(),
            [1.; 3],
            ToneAdjustments::default(),
            TransferFunction::Power(461. / 256.),
        )
        .unwrap(),
    );
    for (detail, expected) in [(131071., i32::MAX), (-131074., i32::MIN)] {
        let fused = Photographic::new(response.clone(), detail).unwrap();
        assert_eq!(fused.detail.detail_q14, expected);
        assert!(prepare_linear_detail(detail).is_err());
    }
}
