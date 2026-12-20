//! Checks bounded residual gain and signed-detail controls.
use super::*;
use crate::{
    gpu::{Context, DeclaredOutput},
    graph::contract::{run_for_test_with_grids, InputGrid, Invocation},
    profile::Profile,
};

#[test]
fn binding_checks_the_prepared_grid_before_visiting_inputs() {
    let extent = [8, 12];
    let swapped = [12, 8];
    let node = Rgb {
        params: Params::new(extent, 1., 16., 0, 1.6, 0.7).unwrap(),
        wait_for_reconstruction: false,
    };
    let error = node
        .bind(swapped, &|_| {
            panic!("input read before checking preparation")
        })
        .err()
        .expect("accepted an incorrect invocation grid");
    assert!(error.to_string().contains("prepared for [8, 12]"));

    for (planned, stored) in [(extent, swapped), (swapped, extent), (swapped, swapped)] {
        let error = node
            .bind(extent, &|slot| {
                assert_eq!(slot, 0, "continued past the first error");
                InputGrid {
                    planned,
                    stored,
                    bytes: 8 * 12 * 12,
                }
            })
            .err()
            .expect("accepted a transposed RGB grid");
        assert!(error.to_string().contains("input 0"));
    }
}

#[test]
#[ignore = "gpu"]
fn residual_rgb_reuses_owned_storage_and_matches_shared_path() {
    let gpu = Context::test();
    let extent = [17, 13];
    let samples: Vec<[f32; 3]> = (0..221)
        .map(|i| [i as f32 * 17., 65500. - i as f32, 2.])
        .collect();
    let gains: Vec<f32> = (0..221).map(|i| 0.45 + i as f32 * 0.005).collect();
    let retained = gpu.upload("Retained reconstruction", &samples).unwrap();
    let owned = gpu.upload("Owned reconstruction", &samples).unwrap();
    let identity = owned.identity().0;
    let residual = gpu.upload("Residual gain", &gains).unwrap();
    let params = Params::new(extent, 1., 16., 0, 1.6, 0.7).unwrap();
    let prepared = Rgb {
        params,
        wait_for_reconstruction: false,
    };
    let bytes = owned.size();
    let outputs = [DeclaredOutput {
        name: "residual.rgb",
        bytes,
    }];
    let run = |input: crate::gpu::ReadGuard| {
        let bound = prepared
            .bind(extent, &|slot| InputGrid {
                planned: extent,
                stored: extent,
                bytes: if slot == 0 {
                    input.size()
                } else {
                    residual.size()
                },
            })
            .unwrap();
        let node = gpu
            .executor()
            .node_context("ResidualRgb", &outputs, bytes, extent);
        Invocation {
            import: &|_| Err("no external test input".into()),
            gpu: &node,
            clipping: &|_| unreachable!(),
            check: &|| Ok(()),
            extent,
            input: &|slot| {
                assert_eq!(slot, 1);
                (&residual, None)
            },
            rewrite: Some(crate::graph::contract::Transfer {
                buffer: input,
                copy: None,
            }),
            scratch_input: None,
            copies: &mut Vec::new(),
            required: &|_| true,
        }
        .run(&prepared, bound)
        .unwrap()
    };
    let before = gpu.executor().activity();
    let updated = run(owned);
    let shared = run(retained.clone());
    assert_eq!(gpu.executor().activity().since(before).device_copy_bytes, 0);
    assert_eq!(updated.buffer().identity().0, identity);
    assert!(!shared.buffer().shares_storage(&retained));
    assert_eq!(
        gpu.readback(updated.buffer()).unwrap(),
        gpu.readback(shared.buffer()).unwrap()
    );
    assert_eq!(
        gpu.readback(&retained).unwrap(),
        bytemuck::cast_slice::<_, u8>(&samples)
    );
}

#[test]
fn rejects_invalid_scale() {
    assert!(Params::new([8, 8], 0., 16., 0, 1.6, 0.).is_err());
}

/// The integer cubic doubling residual detail applies to a half-size mask.
fn doubled(mask: &[u32], half: [u32; 2], x: u32, y: u32) -> u32 {
    let weights = |c: u32| {
        if c % 2 == 1 {
            [-9, 111, 29, -3]
        } else {
            [-3, 29, 111, -9]
        }
    };
    let (wx, wy) = (weights(x), weights(y));
    let (left, top) = (x.div_ceil(2) as i32 - 2, y.div_ceil(2) as i32 - 2);
    let mut sum = 0_i32;
    for (dy, wy) in wy.iter().enumerate() {
        let sy = (top + dy as i32).clamp(0, half[1] as i32 - 1) as u32;
        for (dx, wx) in wx.iter().enumerate() {
            let sx = (left + dx as i32).clamp(0, half[0] as i32 - 1) as u32;
            sum += mask[(sy * half[0] + sx) as usize] as i32 * wx * wy;
        }
    }
    (sum.clamp(0, 255 * 16384) / 16384) as u32
}

#[test]
#[ignore = "gpu"]
fn detail_is_damped_exactly_where_its_packed_mask_is_set() {
    use crate::nodes::sensor::byte_mask;
    let gpu = Context::test();
    // Widths that are not whole words, and an odd half width.
    for (extent, half_size) in [([17, 13], false), ([22, 14], true)] {
        let [w, h] = extent;
        let mask_extent = if half_size { [w / 2, h / 2] } else { extent };
        let samples: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                let v = ((i * 7919) % 4001) as f32 * 4.;
                [v, v * 0.5 + 300., 6000. - v * 0.25]
            })
            .collect();
        let input = gpu.upload("Detail source", &samples).unwrap();
        let gains = gpu
            .upload("Detail gains", &vec![1_f32; (w * h) as usize])
            .unwrap();
        let mut params = Params::new(extent, 1., 0., 0, 1.6, 0.7).unwrap();
        if half_size {
            params = params.with_half_size_mask();
        }
        let detail_with = |values: &[u32]| {
            let mask = gpu
                .upload("Detail mask", &byte_mask::pack(values, mask_extent))
                .unwrap();
            let output = run_for_test_with_grids(
                gpu.executor(),
                "ResidualDetail",
                &params,
                extent,
                &[(&input, extent), (&gains, extent), (&mask, mask_extent)],
                &mut Profile::default(),
            )
            .unwrap();
            bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec()
        };
        let cells = (mask_extent[0] * mask_extent[1]) as usize;
        let plain = detail_with(&vec![0; cells]);
        let mut values = vec![0; cells];
        values[cells / 2 + 1] = 255;
        values[mask_extent[0] as usize + 3] = 128;
        let damped = detail_with(&values);
        let mut changed = 0;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let set = if half_size {
                    doubled(&values, mask_extent, x, y) != 0
                } else {
                    values[i] != 0
                };
                if !set {
                    assert_eq!(
                        damped[i].to_bits(),
                        plain[i].to_bits(),
                        "{extent:?} {x},{y}"
                    );
                } else if damped[i] != plain[i] {
                    changed += 1;
                }
            }
        }
        assert!(changed > 0, "{extent:?}: the mask damps some detail");
    }
}

#[test]
fn keys_separate_adaptive_gain_from_detail_and_ignore_the_wait() {
    let params = |scale, threshold, mode, adaptive, mask| {
        Params::new([8, 12], scale, threshold, mode, adaptive, mask).unwrap()
    };
    let rgb = |params, wait_for_reconstruction| {
        Rgb {
            params,
            wait_for_reconstruction,
        }
        .parameter_key()
    };
    let base = params(1., 16., 0, 1., 0.7);
    let gain = params(1., 16., 0, 2., 0.7);
    assert_eq!(rgb(base, false), rgb(base, true));
    assert_ne!(rgb(base, false), rgb(gain, false));
    assert_eq!(base.parameter_key(), gain.parameter_key());
    for detail in [
        base.with_half_size_mask(),
        params(2., 16., 0, 1., 0.7),
        params(1., 32., 0, 1., 0.7),
        params(1., 16., 2, 1., 0.7),
        params(1., 16., 0, 1., 0.5),
    ] {
        assert_ne!(base.parameter_key(), detail.parameter_key());
        assert_eq!(rgb(base, false), rgb(detail, false));
    }
    let resized = base.with_extent([12, 8]).unwrap();
    assert_ne!(base.parameter_key(), resized.parameter_key());
    assert_ne!(rgb(base, false), rgb(resized, false));
}

#[test]
#[ignore = "gpu"]
fn detail_rejects_transposed_grids_even_when_byte_lengths_match() {
    let gpu = Context::test();
    let extent = [8, 12];
    let transposed = [12, 8];
    let params = Params::new(extent, 1., 0., 0, 1.6, 0.7).unwrap();
    let rgb = gpu.upload("rgb", &[1_f32; 288]).unwrap();
    let gain = gpu.upload("gain", &[1_f32; 96]).unwrap();
    let mask = gpu.upload("mask", &[0_u32; 24]).unwrap();
    for (gain_grid, mask_grid) in [(transposed, extent), (extent, transposed)] {
        assert!(run_for_test_with_grids(
            gpu.executor(),
            "ResidualDetail",
            &params,
            extent,
            &[(&rgb, extent), (&gain, gain_grid), (&mask, mask_grid)],
            &mut Profile::default()
        )
        .is_err());
    }
}
