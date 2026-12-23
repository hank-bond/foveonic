//! Checks sparse correction preparation bounds before GPU submission.

use super::*;

#[test]
fn component_output_keys_share_sparse_lut_and_gain_payloads() {
    let gain = Gain {
        ordinary: [1.; 4],
        mono: [1.; 4],
        red_green: [1.; 4],
        blue: [1.; 4],
        phases: [1.; 4],
    };
    let prepared =
        Prepared::new([32, 12], [0, 0, 16, 4], vec![0; 32768], vec![gain; 6], 1.).unwrap();
    let mut inventory = crate::recipe::RetainedBytes::default();
    prepared.parameter_key().account(&mut inventory);
    let once = inventory.payload_bytes();
    prepared.parameter_key().account(&mut inventory);
    prepared.parameter_key().account(&mut inventory);
    assert!(
        inventory.payload_bytes() - once < 128,
        "RGB, blue and scratch keys must share data"
    );
    assert_ne!(
        prepared.parameter_key(),
        prepared
            .clone()
            .with_blue_ceiling(14000.)
            .unwrap()
            .parameter_key()
    );
}

#[test]
fn preparation_rejects_bad_sparse_geometry_and_tables() {
    let g = Gain {
        ordinary: [1., 0., 1., 0.],
        mono: [1., 1., 0., 0.],
        red_green: [1., 0., 1., 0.],
        blue: [1., 0., 0., 0.],
        phases: [1.; 4],
    };
    assert!(Prepared::new([32, 12], [0, 0, 16, 4], vec![0; 32768], vec![g; 6], 1.).is_ok());
    assert!(Prepared::new([32, 12], [0, 0, 0, 4], vec![0; 32768], vec![g; 6], 1.).is_err());
    assert!(Prepared::new([32, 12], [0, 0, 16, 4], vec![0; 32767], vec![g; 6], 1.).is_err());
    assert!(Prepared::new([32, 12], [0, 0, 16, 4], vec![0; 32768], vec![g; 5], 1.).is_err());
}

#[test]
#[ignore = "gpu"]
fn calibration_checks_both_grids_and_returns_pre_shading_samples() {
    use crate::graph::contract::{check_allocation, run_for_test_with_grids};

    let gpu = crate::gpu::Context::test();
    let extent = [33, 13];
    let gain = Gain {
        ordinary: [1., 0., 2., 0.],
        mono: [1., 2., 0., 0.],
        red_green: [2., 0., 3., 0.],
        blue: [1., 0., 0., 0.],
        phases: [1.; 4],
    };
    let prepared = Prepared::new(
        extent,
        [0, 0, 16, 4],
        (0..32768).collect(),
        vec![gain; 12],
        1.,
    )
    .unwrap();
    let rgb = gpu.upload("RGB", &[[2f32, 3., 4.]; 33 * 13]).unwrap();
    for low in [false, true] {
        let p = std::sync::Arc::new(if low {
            prepared.clone().with_same_size_blue()
        } else {
            prepared.clone()
        });
        let blue_extent = if low { extent } else { [66, 26] };
        let blue = gpu
            .upload(
                "Blue",
                &vec![10f32; (blue_extent[0] * blue_extent[1]) as usize],
            )
            .unwrap();
        let run = |rgb_grid, blue_grid| {
            run_for_test_with_grids(
                gpu.executor(),
                "HlpCalibration",
                &p,
                extent,
                &[(&rgb, rgb_grid), (&blue, blue_grid)],
                &mut Default::default(),
            )
        };
        assert!(run([13, 33], blue_extent).is_err());
        assert!(run(extent, [blue_extent[1], blue_extent[0]]).is_err());
        for required in [
            [true, false, false],
            [false, true, false],
            [false, false, true],
            [true, true, false],
            [false, true, true],
            [true, false, true],
            [true; 3],
        ] {
            let (out, (out_blue, scratch)) = check_allocation(
                gpu.executor(),
                "HlpCalibration",
                &p,
                extent,
                &[(&rgb, extent), (&blue, blue_extent)],
                &required,
            );
            assert_eq!(out.buffer().size(), rgb.size());
            assert_eq!(out_blue.buffer().size(), blue.size());
            let pixels = gpu.readback(out.buffer()).unwrap();
            assert_eq!(
                &bytemuck::cast_slice::<u8, f32>(&pixels)[..6],
                &[4., 9., 20., 2., 3., 4.]
            );
            let phases = gpu.readback(out_blue.buffer()).unwrap();
            assert_eq!(bytemuck::cast_slice::<u8, f32>(&phases)[0], 20.);
            assert_eq!(
                gpu.readback(scratch.buffer()).unwrap(),
                bytemuck::cast_slice::<_, u8>(&[[2f32, 3., 10.]; 6])
            );
        }
    }
}
