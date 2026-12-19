//! Checks shared finishing contracts and independently evaluated GPU samples.
use super::*;
use crate::graph::contract::{run_for_test, Image, PreparedNode};

fn adjust<T>(
    gpu: &crate::gpu::Context,
    input: &crate::gpu::ReadGuard,
    node: impl PreparedNode<Output = Image<T>>,
    extent: [u32; 2],
) -> crate::gpu::ReadGuard {
    run_for_test(
        gpu.executor(),
        node.node_label(),
        &node,
        extent,
        &[input],
        &mut crate::profile::Profile::default(),
    )
    .unwrap()
    .buffer()
    .clone()
}

#[test]
fn defaults_are_reference_and_neutral() {
    let c = Controls::default();
    assert_eq!(c.tone_method, Method::Reference);
    assert!(!c.color_editor.is_active(false));
    assert!(!c.sharpening.is_active());
    c.validate().unwrap();
}
#[test]
fn invalid_values_are_rejected() {
    for value in [f32::NAN, f32::INFINITY, -1.1, 1.1] {
        let c = Controls {
            local_contrast: value,
            ..Default::default()
        };
        assert!(c.validate().is_err());
    }
    let mut c = Controls::default();
    c.color_editor.bands[4].lightness = f32::NAN;
    assert!(c.validate().is_err());
}

fn samples(gpu: &crate::gpu::Context, buffer: &crate::gpu::ReadGuard) -> Vec<f32> {
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(buffer).unwrap()).to_vec()
}

#[test]
#[ignore = "gpu"]
fn gpu_photographic_tone_preserves_neutral_headroom_and_rgb_ratios() {
    use crate::gpu::Context;
    let gpu = Context::test();
    let extent = [6, 1];
    let values = [
        -0.1, 0.3, 1.4, 0., 0., 0., 0.2, 0.2, 0.2, 0.3, 0.25, 0.2, 0.8, 0.1, 0.05, 2., 2., 2.,
    ];
    let input = gpu.upload("tone test", &values).unwrap();
    let contrast = |amount| tone::Contrast::new(ColorSpace::Srgb, amount);
    let neutral = adjust(&gpu, &input, contrast(0.), extent);
    assert_eq!(samples(&gpu, &neutral), values);
    let output = adjust(&gpu, &input, contrast(1.4), extent);
    let actual = samples(&gpu, &output);
    assert!(actual.iter().all(|v| v.is_finite()));
    for (source, result) in values
        .as_chunks::<3>()
        .0
        .iter()
        .zip(actual.as_chunks::<3>().0)
    {
        let y: f32 = source
            .iter()
            .zip(luminance(ColorSpace::Srgb))
            .map(|(v, c)| v * c)
            .sum();
        if y >= 1. || y <= 0. {
            assert_eq!(source, result);
        } else {
            for c in 1..3 {
                assert!((result[c] * source[0] - result[0] * source[c]).abs() < 0.00001);
            }
        }
    }
    assert_eq!(samples(&gpu, &input), values);
}

#[test]
#[ignore = "gpu"]
fn gpu_shared_spatial_operations_preserve_flats_and_keep_sources_immutable() {
    use crate::{gpu::Context, profile::Profile};
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let extent = [48, 32];
    let values_for_flat: Vec<f32> = (0..extent[0] * extent[1])
        .flat_map(|_| [0.3, 0.2, 0.1])
        .collect();
    let source = gpu.upload("flat", &values_for_flat).unwrap();
    type Apply = fn(
        &Context,
        &crate::gpu::ReadGuard,
        Params,
        [u32; 2],
        &mut Profile,
    ) -> crate::source::Result<crate::gpu::ReadGuard>;
    for (label, values, apply, dispatches) in [
        ("sharpen", [1., 0.01, 0.5, 0.8], sharpen::apply as Apply, 4),
        (
            "local contrast",
            [1., 1., 0., 0.],
            local_contrast::apply as Apply,
            14,
        ),
    ] {
        let mut p = Params::new(extent, ColorSpace::Srgb);
        p.values = values;
        let mode = if gpu
            .executor()
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            crate::profile::Mode::Gpu
        } else {
            crate::profile::Mode::Wall
        };
        let before = gpu.executor().activity();
        let mut profile = Profile::new(mode);
        let output = apply(&gpu, &source, p, extent, &mut profile).unwrap();
        assert_eq!(
            gpu.executor().activity().since(before).dispatches,
            dispatches
        );
        if mode.gpu() {
            assert_eq!(profile.gpu.len() as u64, dispatches, "{label} timestamps");
        }
        for (a, b) in samples(&gpu, &output).iter().zip(&values_for_flat) {
            assert!((a - b).abs() < 0.00001, "{label} {a} != {b}");
        }
    }
    assert_eq!(samples(&gpu, &source), values_for_flat);
}

#[test]
#[ignore = "gpu"]
fn gpu_local_contrast_weights_fine_bands_above_broad_bands() {
    use crate::{gpu::Context, profile::Profile};
    let gpu = Context::test();
    let extent = [321, 273];
    let gains = super::super::wavelet_contrast::photographic_gains();
    let mut responses = Vec::new();
    for period in [4., 16., 64., 256.] {
        let omega = std::f32::consts::TAU / period;
        let amplitude = 0.02;
        let phase = |x, y| (omega * (x + 2 * y) as f32).cos();
        let values: Vec<f32> = (0..extent[0] * extent[1])
            .flat_map(|i| [(-2. + amplitude * phase(i % extent[0], i / extent[0])).exp2(); 3])
            .collect();
        let source = gpu.upload("log brightness sinusoid", &values).unwrap();
        // Independently evaluate the five-tap binomial filter's Fourier
        // response. Increasing steps successively isolate broader bands.
        let mut base_response = 1.;
        let mut response = 0.;
        for level in 0..6 {
            let angle = omega * (1 << level) as f32;
            // The vertical sinusoid has twice the horizontal frequency.
            let filter_response = (angle * 0.5).cos().powi(4) * angle.cos().powi(4);
            response += (gains[5 - level] - 1.) * base_response * (1. - filter_response);
            base_response *= filter_response;
        }
        for amount in [-0.7, 0.7] {
            let mut p = Params::new(extent, ColorSpace::Srgb);
            p.values = [amount, 1., 0., 0.];
            let output =
                local_contrast::apply(&gpu, &source, p, extent, &mut Profile::default()).unwrap();
            let actual = samples(&gpu, &output);
            let margin = local_contrast::support(&p);
            for y in margin..extent[1] - margin {
                for x in margin..extent[0] - margin {
                    let expected =
                        (-2. + amplitude * phase(x, y) * (1. + amount * response)).exp2();
                    let pixel = actual[((y * extent[0] + x) * 3) as usize];
                    assert!(
                        (pixel - expected).abs() < 0.000002,
                        "period {period}, amount {amount}, pixel ({x}, {y}): {pixel} != {expected}"
                    );
                }
            }
        }
        responses.push(response);
    }
    assert!(responses.windows(2).all(|r| r[0] > r[1]), "{responses:?}");
}

#[test]
#[ignore = "gpu"]
fn gpu_contrast_extremes_are_monotone_and_preserve_black_and_white() {
    use crate::gpu::Context;
    let gpu = Context::test();
    let extent = [1025, 1];
    let data: Vec<f32> = (0..=1024).flat_map(|i| [i as f32 / 1024.; 3]).collect();
    let input = gpu.upload("grayscale ramp", &data).unwrap();
    // At gray 1/16 the cubic moves the root 1/4 by -9/64 at maximum
    // contrast. The negative side uses a third of the strength.
    for (contrast, root) in [(-2., 19.), (-1., 17.5), (1., 11.5), (2., 7.)] {
        let node = tone::Contrast::new(ColorSpace::Srgb, contrast);
        let output = adjust(&gpu, &input, node, extent);
        let values = samples(&gpu, &output);
        assert_eq!(values[0], 0.);
        assert!((values[values.len() - 1] - 1.).abs() < 0.000001);
        let expected = (root / 64_f32).powi(2);
        assert!((values[64 * 3] - expected).abs() < 0.000001);
        for window in values.windows(6).step_by(3) {
            assert!(
                window[0] <= window[3],
                "contrast {contrast}: {} > {}",
                window[0],
                window[3]
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn gpu_sharpening_threshold_and_halo_controls_have_independent_effects() {
    use crate::{gpu::Context, profile::Profile};
    let gpu = Context::test();
    let extent = [48, 24];
    let values: Vec<f32> = (0..extent[1])
        .flat_map(|y| {
            (0..extent[0]).flat_map(move |x| {
                [if (22..26).contains(&x) && (10..14).contains(&y) {
                    0.5
                } else {
                    0.25
                }; 3]
            })
        })
        .collect();
    let input = gpu.upload("sharp edge patch", &values).unwrap();
    let mut p = Params::new(extent, ColorSpace::Srgb);
    p.values = [2., 0., 0., 1.];
    let output = sharpen::apply(&gpu, &input, p, extent, &mut Profile::default()).unwrap();
    let unbounded = samples(&gpu, &output);
    assert!(unbounded.iter().any(|v| *v > 0.5));
    assert!(unbounded.iter().any(|v| *v < 0.25));
    p.values[2] = 1.;
    let output = sharpen::apply(&gpu, &input, p, extent, &mut Profile::default()).unwrap();
    assert!(samples(&gpu, &output)
        .iter()
        .all(|v| (0.249999..=0.500001).contains(v)));
    p.values[1] = 0.2;
    let output = sharpen::apply(&gpu, &input, p, extent, &mut Profile::default()).unwrap();
    for (a, b) in samples(&gpu, &output).iter().zip(&values) {
        assert!((a - b).abs() < 0.000001);
    }
}

#[test]
fn brightness_validates_persists_and_defaults_to_neutral() {
    assert_eq!(Controls::default().brightness, 0.);
    for amount in [-1., -0.3, 0., 0.4, 1.] {
        let controls = Controls {
            brightness: amount,
            ..Default::default()
        };
        controls.validate().unwrap();
        let decoded: Controls =
            serde_json::from_str(&serde_json::to_string(&controls).unwrap()).unwrap();
        assert_eq!(decoded, controls);
    }
    for amount in [f32::NAN, f32::INFINITY, -1.01, 1.01] {
        assert!(Controls {
            brightness: amount,
            ..Default::default()
        }
        .validate()
        .is_err());
    }
}

#[test]
#[ignore = "gpu"]
fn gpu_brightness_is_anchored_monotone_ratio_preserving_and_scale_independent() {
    use crate::gpu::Context;
    let gpu = Context::test();
    let extent = [4097, 1];
    let ramp: Vec<f32> = (0..extent[0]).flat_map(|i| [i as f32 / 4096.; 3]).collect();
    for white in [1., 4095.] {
        let data: Vec<_> = ramp.iter().map(|x| x * white).collect();
        let input = gpu.upload("brightness ramp", &data).unwrap();
        for amount in [-1., -0.5, 0., 0.5, 1.] {
            let node = tone::Brightness::new(ColorSpace::Srgb, amount, 0., white);
            let adjusted = adjust(&gpu, &input, node, extent);
            let values = samples(&gpu, &adjusted);
            if amount == 0. {
                assert_eq!(values, data);
            }
            assert_eq!(values[0], 0.);
            assert!((values[values.len() - 1] / white - 1.).abs() < 1e-6);
            assert!(values.iter().all(|x| x.is_finite()));
            assert!(values.windows(6).step_by(3).all(|w| w[0] <= w[3]));
            let middle = values[2048 * 3] / white;
            assert!((amount == 0.) || ((middle > 0.5) == (amount > 0.)));
            // The camera response gives contrast an image in unit white.
            let normalized: Vec<_> = values.iter().map(|v| v / white).collect();
            let mapped = gpu.upload("normalized ramp", &normalized).unwrap();
            for contrast in [-2., 0., 2.] {
                let node = tone::Contrast::new(ColorSpace::Srgb, contrast);
                let combined = adjust(&gpu, &mapped, node, extent);
                let values = samples(&gpu, &combined);
                assert!(values.windows(6).step_by(3).all(|w| w[0] <= w[3]));
            }
        }
        assert_eq!(samples(&gpu, &input), data);
    }
    let values = [
        -0.2_f32, -0.1, -0.3, 2., 3., 4., -0.03, 0.1, 0.8, 0.3, 0.12, 0.05,
    ];
    let input = gpu
        .upload("signed and colorful brightness", &values)
        .unwrap();
    for amount in [-1., 1.] {
        let node = tone::Brightness::new(ColorSpace::Srgb, amount, 0., 1.);
        let output = adjust(&gpu, &input, node, [4, 1]);
        let actual = samples(&gpu, &output);
        assert_eq!(&actual[..6], &values[..6]);
        for (before, after) in values
            .as_chunks::<3>()
            .0
            .iter()
            .zip(actual.as_chunks::<3>().0)
        {
            let gain = after[2] / before[2];
            for c in 0..3 {
                assert!((after[c] - before[c] * gain).abs() < 2e-6);
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn gpu_curves_follow_the_render_grid_and_reject_inconsistent_inputs() {
    use crate::{
        gpu::{Context, ReadGuard},
        graph::contract::run_for_test_with_grids,
        profile::Profile,
    };
    fn check<T>(gpu: &Context, input: &ReadGuard, node: impl PreparedNode<Output = Image<T>>) {
        let run = |extent, grid| {
            run_for_test_with_grids(
                gpu.executor(),
                node.node_label(),
                &node,
                extent,
                &[(input, grid)],
                &mut Profile::default(),
            )
        };
        let a = run([9, 3], [9, 3]).unwrap();
        let b = run([3, 9], [3, 9]).unwrap();
        assert_eq!(a.buffer().size(), 9 * 3 * 12);
        assert_eq!(samples(gpu, a.buffer()), samples(gpu, b.buffer()));
        assert!(run([9, 3], [3, 9]).is_err());
        assert!(run([10, 3], [10, 3]).is_err());
    }

    let gpu = Context::test();
    let rgb: Vec<_> = (0..81).map(|i| i as f32 / 82.).collect();
    let input = gpu.upload("curve input", &rgb).unwrap();
    let space = ColorSpace::AdobeRgb;
    check(&gpu, &input, tone::Brightness::new(space, 0.25, 0.5, 1.));
    check(&gpu, &input, tone::Contrast::new(space, 0.4));
}
