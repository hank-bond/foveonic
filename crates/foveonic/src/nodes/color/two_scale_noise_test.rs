//! Checks two-scale noise geometry contracts and residual lookup rounding.

use super::*;

fn iteration(extent: [u32; 2]) -> rgb_prefilter::Prepared {
    rgb_prefilter::Prepared::new(
        extent,
        [1.; 3],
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

#[test]
#[ignore = "requires a GPU"]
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
        let output = residual_blend(
            &gpu,
            &current_buffer,
            &candidate_buffer,
            [3, 1],
            &lookup,
            0.,
            &mut Default::default(),
        )
        .unwrap();
        let bytes = gpu.readback(&output).unwrap();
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
