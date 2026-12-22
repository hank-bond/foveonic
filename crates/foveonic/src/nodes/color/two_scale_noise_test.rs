//! Checks two-scale noise geometry contracts and residual lookup rounding.

use super::*;
use crate::gpu::Context;

const GAINS: [f64; 3] = [1.1, 1., 1.2];

fn iteration(extent: [u32; 2]) -> rgb_prefilter::Prepared {
    rgb_prefilter::Prepared::new(
        extent,
        GAINS,
        [1., 1., 1., 0., 0., 0., 0., 0., 0.],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        vec![1.; 14385],
        vec![1.; 2048],
        1.,
        1,
    )
    .unwrap()
}

#[test]
fn scale_contract_requires_matching_even_half_resolution() {
    let a = Prepared::new(
        iteration([16, 16]),
        iteration([8, 8]),
        vec![0.; 14344],
        [1.; 3],
    )
    .unwrap();
    assert_eq!(a.extent(), [16, 16]);
    let b = Prepared::new(
        iteration([16, 16]),
        iteration([8, 8]),
        vec![0.5; 14344],
        [1.; 3],
    )
    .unwrap();
    assert!(a.key() != b.key());
    assert!(Prepared::new(
        iteration([18, 16]),
        iteration([9, 8]),
        vec![0.; 14344],
        [1.; 3]
    )
    .is_err());
    assert!(Prepared::new(
        iteration([16, 16]),
        iteration([7, 8]),
        vec![0.; 14344],
        [1.; 3]
    )
    .is_err());
}

fn two_scales() -> Prepared {
    Prepared::new(
        iteration([16, 8]),
        iteration([8, 4]),
        vec![0.5; 14344],
        [1.; 3],
    )
    .unwrap()
}

#[test]
fn both_outputs_keep_the_established_key_and_share_the_prepared_tables() {
    let prepared = Arc::new(two_scales());
    let key = Key::pod(&prepared.params)
        .slice(&prepared.brightness)
        .join(prepared.first.key())
        .join(prepared.second.key())
        .join(prepared.half.key())
        .join(prepared.double.key());
    let per_scale = (14385 + 2048) * size_of::<f32>() + (9 + 18) * size_of::<[f32; 2]>();
    let tables = 2 * per_scale + prepared.brightness.retained_bytes();
    let check = |node: &Arc<Prepared>, expected: &Key, tables| {
        let mut bytes = RetainedBytes::default();
        for output in ["noise.rgb", "noise.source-after"] {
            assert_eq!(&node.node_key(output), expected);
            node.account_node(&mut bytes).unwrap();
            assert_eq!(bytes.payload_bytes(), tables);
        }
    };
    check(&prepared, &key, tables);
    let adaptive = Arc::new(
        two_scales()
            .with_adaptive([[1.; 9], [0.25; 9]], vec![-0.5; 1024], 0.2)
            .unwrap(),
    );
    let controls = adaptive.adaptive.as_ref().unwrap();
    let key = key
        .slice(&controls.models[0])
        .slice(&controls.models[1])
        .slice(&controls.lookup)
        .slice(&[controls.minimum]);
    let extra = (14344 + 1024) * size_of::<f32>() + 2 * 9 * size_of::<[f32; 2]>();
    check(&adaptive, &key, tables + extra);
}

#[test]
#[ignore = "gpu"]
fn source_keeps_the_first_gain_round_trip_on_the_prepared_grid() {
    let gpu = Context::test();
    let prepared = Arc::new(two_scales());
    let extent = prepared.extent();
    let pixels: Vec<_> = (0..extent[0] * extent[1])
        .flat_map(|i| [31. + i as f32, 40., 50.])
        .collect();
    let expected: Vec<_> = pixels
        .iter()
        .zip(GAINS.into_iter().cycle())
        .map(|(&value, gain)| (value * gain as f32) / gain as f32)
        .collect();
    assert_ne!(expected, pixels);
    let input = gpu.upload("Noise input", &pixels).unwrap();
    let run = |grid| {
        crate::graph::contract::run_for_test_with_grids(
            gpu.executor(),
            "TwoScaleNoise",
            &prepared,
            extent,
            &[(&input, grid)],
            &mut Default::default(),
        )
    };
    assert!(run([8, 16]).is_err());
    let (rgb, source) = run(extent).unwrap();
    let rgb = rgb.unwrap();
    let bytes = bytemuck::cast_slice::<f32, u8>(&expected);
    assert_eq!(gpu.readback(source.buffer()).unwrap(), bytes);
    assert_eq!(rgb.buffer().size(), bytes.len() as u64);
    assert_ne!(gpu.readback(rgb.buffer()).unwrap(), bytes);
}

#[test]
#[ignore = "gpu"]
fn residual_half_integer_lut_decisions_match_native_power_rounding() {
    // Three original-image pixels land near residual-LUT half-integers. Keep
    // exact source bits so input decimal rounding cannot move the decisions.
    let current = [
        0x43043c0d, 0x43278a24, 0x4302c8c8, 0x43a31805, 0x43c0c400, 0x4382906a, 0x435c29a4,
        0x43878102, 0x435c3d2e,
    ]
    .map(f32::from_bits);
    let candidate = [
        0x4366523c, 0x438c0883, 0x435d034e, 0x4385aac6, 0x4397b4c7, 0x43517246, 0x438b82d4,
        0x43aeaa95, 0x4388dab2,
    ]
    .map(f32::from_bits);
    let gpu = Context::test();
    let current_buffer = gpu.upload("Residual decision source", &current).unwrap();
    let candidate_buffer = gpu
        .upload("Residual decision candidate", &candidate)
        .unwrap();
    // Native BlendImages selects these three LUT entries. A sentinel makes
    // each choice observable without depending on final blend contraction.
    for (pixel, index) in [121, 75, 92].into_iter().enumerate() {
        let mut lookup = vec![1.; 14344];
        lookup.resize(14344 + 1024, 0.);
        lookup[14344 + index] = -1.;
        let mut copies = Vec::new();
        let ctx = &mut Run::kernel_test(&gpu, [3, 1], &mut copies);
        let mut output = ctx
            .scratch_plane::<[f32; 3]>(
                "Residual result",
                crate::graph::contract::InitialContents::Unspecified,
            )
            .unwrap()
            .flatten();
        let adaptive = Adaptive {
            models: Default::default(),
            lookup: lookup.into(),
            minimum: 0.,
        };
        blend_residual(
            ctx,
            adaptive.residual(&mut Builder::kernel_test([3, 1])),
            ReadBinding::new(&current_buffer),
            ReadBinding::new(&candidate_buffer),
            [3, 1],
            output.write(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        let mut expected = candidate;
        expected[pixel * 3..pixel * 3 + 3].copy_from_slice(&current[pixel * 3..pixel * 3 + 3]);
        assert_eq!(
            bytemuck::cast_slice::<u8, f32>(&bytes),
            expected,
            "native residual LUT entry {index} must select only pixel {pixel}"
        );
    }
}

#[test]
fn scale_filter_requires_explicitly_padded_working_dimensions() {
    for extent in [[18, 17], [19, 18], [19, 17]] {
        assert!(Prepared::new(
            iteration(extent),
            iteration(extent.map(|v| v / 2)),
            vec![0.; 14344],
            [1.; 3]
        )
        .is_err());
    }
}

#[test]
#[ignore = "gpu"]
fn noise_work_matches_requested_outputs_on_both_filter_paths() {
    use crate::graph::contract::check_allocation;
    let gpu = Context::test();
    let extent = [68, 44];
    // Flat patches with a step exercise both nonzero and reduced guide weights.
    let pixels: Vec<f32> = (0..extent[0] * extent[1])
        .flat_map(|i| {
            let x = i % extent[0];
            let y = i / extent[0];
            let step = if x >= extent[0] / 2 && y >= extent[1] / 3 {
                220.
            } else {
                0.
            };
            let value = 440. + step + (x + y) as f32 * 0.125;
            [value, value + 90., value + 180.]
        })
        .collect();
    let input = gpu.upload("Two-scale input", &pixels).unwrap();
    let inputs = [(&input, extent)];
    let make = || {
        Prepared::new(
            iteration(extent),
            iteration(extent.map(|v| v / 2)),
            vec![0.5; 14344],
            [1.; 3],
        )
        .unwrap()
    };
    // A constant variance keeps the threshold above the ramp and below the step.
    let model = [100., 100., 100., 0., 0., 0., 0., 0., 0.];
    let adaptive = make()
        .with_adaptive([model; 2], vec![-0.5; 1024], 0.2)
        .unwrap();
    for node in [make(), adaptive].map(Arc::new) {
        let run = |needed: &[bool]| {
            check_allocation(
                gpu.executor(),
                "TwoScaleNoise",
                &node,
                extent,
                &inputs,
                needed,
            )
        };
        let (rgb, source) = run(&[true, true]);
        let expected_rgb = gpu.readback(rgb.unwrap().buffer()).unwrap();
        let expected_source = gpu.readback(source.buffer()).unwrap();
        let (rgb, _) = run(&[true, false]);
        assert_eq!(gpu.readback(rgb.unwrap().buffer()).unwrap(), expected_rgb);
        let before = gpu.executor().activity();
        let (rgb, source) = run(&[false, true]);
        assert!(rgb.is_none());
        assert_eq!(gpu.executor().activity().since(before).dispatches, 2);
        assert_eq!(gpu.readback(source.buffer()).unwrap(), expected_source);
    }
}
