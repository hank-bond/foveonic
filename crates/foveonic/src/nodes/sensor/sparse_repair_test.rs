//! Checks sparse repair context validation and requested-output selection.

use super::*;
use crate::{
    gpu::Context,
    graph::contract::{check_allocation, run_for_test_outputs, test_outputs},
};

#[test]
fn validates_sparse_context_and_finite_controls() {
    assert!(Prepared::new([64, 20], [1.; 9], [1.; 3], 1., true).is_ok());
    for extent in [[63, 20], [64, 19], [u32::MAX, u32::MAX]] {
        assert!(Prepared::new(extent, [1.; 9], [1.; 3], 1., true).is_err());
    }
    assert!(Prepared::new([64, 20], [f32::NAN; 9], [1.; 3], 1., true).is_err());
    assert!(Prepared::new([64, 20], [1.; 9], [1.; 3], 0., true).is_err());
}

#[test]
#[ignore = "gpu"]
fn requested_outputs_preserve_complete_repairs_and_avoid_unused_blue_work() {
    let gpu = Context::test();
    let extent: [u32; 2] = [259, 131];
    let n = (extent[0] * extent[1]) as usize;
    let noise = [1., 0., 0., 1., 0., 0., 1., 0., 0.];
    for rgb_only in [false, true] {
        for preserve in [false, true] {
            let mut rgb = vec![0_f32; n * 3];
            let blue_extent = if rgb_only {
                extent
            } else {
                extent.map(|v| v * 2)
            };
            let mut blue = vec![0_f32; (blue_extent[0] * blue_extent[1]) as usize];
            for y in 0..extent[1] {
                for x in 0..extent[0] {
                    let hot = x >= 16
                        && x + 1 < extent[0]
                        && y >= 4
                        && x.is_multiple_of(16)
                        && y.is_multiple_of(4);
                    let base = 100. + ((x * 17 + y * 13 + x * y) % 31) as f32;
                    let i = (y * extent[0] + x) as usize;
                    for c in 0..3 {
                        rgb[i * 3 + c] = if hot {
                            15000.
                        } else {
                            base * [1.2, 0.8, 1.][c]
                        };
                    }
                    if rgb_only {
                        blue[i] = base;
                    } else {
                        for phase in 0..4 {
                            let index =
                                ((y * 2 + phase / 2) * blue_extent[0] + x * 2 + phase % 2) as usize;
                            blue[index] = if hot {
                                16000. + phase as f32
                            } else {
                                base * (1. + phase as f32 * 0.1)
                            };
                        }
                    }
                }
            }
            let input_rgb = gpu.upload("Sparse demand fixture RGB", &rgb).unwrap();
            let input_blue = gpu.upload("Sparse demand fixture blue", &blue).unwrap();
            let prepared = Prepared::new(extent, noise, [1., 0., 0.], 1., preserve).unwrap();
            let prepared = if rgb_only {
                prepared.with_rgb_only()
            } else {
                prepared
            };
            let prepared = std::sync::Arc::new(prepared);
            let run = |required: [bool; 2]| {
                let inputs = [(&input_rgb, extent), (&input_blue, blue_extent)];
                if !rgb_only || !required[1] {
                    return check_allocation(
                        gpu.executor(),
                        "SparseRepair",
                        &prepared,
                        extent,
                        &inputs,
                        &required,
                    );
                }
                // Native LOW forwards blue without allocating a destination.
                let outputs = test_outputs(&prepared, extent);
                let scratch = prepared
                    .declared_scratch_bytes(extent, &required, &outputs)
                    .unwrap();
                let before = gpu.executor().activity();
                let result = run_for_test_outputs(
                    gpu.executor(),
                    "SparseRepair",
                    &prepared,
                    extent,
                    &inputs,
                    &|slot| required[slot],
                    &mut Default::default(),
                )
                .unwrap();
                let work = gpu.executor().activity().since(before);
                assert_eq!(
                    work.storage_bytes + work.uniform_bytes + work.upload_bytes,
                    scratch + if required[0] { outputs[0].bytes } else { 0 }
                );
                result
            };
            let start = gpu.executor().activity();
            let complete = run([true, true]);
            let full_activity = gpu.executor().activity().since(start);
            let expected_rgb = gpu.readback(complete.0.as_ref().unwrap().buffer()).unwrap();
            let expected_blue = gpu.readback(complete.1.as_ref().unwrap().buffer()).unwrap();
            assert_eq!(full_activity.dispatches, if rgb_only { 7 } else { 12 });
            let pixels: &[f32] = bytemuck::cast_slice(&expected_rgb);
            if preserve {
                let last = (128 * extent[0] as usize + 256) * 3;
                assert!(
                    pixels[last] < rgb[last],
                    "last partial group missed a hot pixel"
                );
            }
            assert!(
                (0..n).any(|i| {
                    let x = i as u32 % extent[0];
                    let y = i as u32 / extent[0];
                    !(x >= 16
                        && x + 1 < extent[0]
                        && y >= 4
                        && x.is_multiple_of(16)
                        && y.is_multiple_of(4))
                        && pixels[i * 3..i * 3 + 3] != rgb[i * 3..i * 3 + 3]
                }),
                "fixture must execute interpolation outside the selected sensor sites"
            );
            for [rgb_requested, blue_requested] in [[true, false], [false, true]] {
                let start = gpu.executor().activity();
                let (rgb, blue) = run([rgb_requested, blue_requested]);
                let activity = gpu.executor().activity().since(start);
                assert_eq!(
                    activity.dispatches,
                    match (blue_requested, rgb_only) {
                        (true, true) => 0,
                        (true, false) => 12,
                        (false, _) => 7,
                    }
                );
                assert_eq!(rgb.is_some(), rgb_requested);
                if let Some(rgb) = rgb {
                    assert_eq!(gpu.readback(rgb.buffer()).unwrap(), expected_rgb);
                }
                assert_eq!(blue.is_some(), blue_requested);
                if let Some(blue) = blue {
                    assert_eq!(gpu.readback(blue.buffer()).unwrap(), expected_blue);
                    assert_eq!(blue.buffer().shares_storage(&input_blue), rgb_only);
                    if rgb_only {
                        assert_eq!(activity.storage_bytes, 0);
                    }
                }
                if !rgb_only && !blue_requested {
                    assert!(activity.storage_bytes < full_activity.storage_bytes);
                }
            }
            assert_eq!(
                gpu.readback(&input_rgb).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&rgb)
            );
            assert_eq!(
                gpu.readback(&input_blue).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&blue)
            );
        }
    }
}

#[test]
fn blue_must_match_the_prepared_grid_even_when_forwarded() {
    use crate::graph::contract::InputGrid;
    let extent = [64, 20];
    for low in [true, false] {
        let prepared = Prepared::new(extent, [1.; 9], [1.; 3], 1., true).unwrap();
        let repair = std::sync::Arc::new(if low {
            prepared.with_rgb_only()
        } else {
            prepared
        });
        let blue = if low { extent } else { [128, 40] };
        for wrong in [0, 1] {
            assert!(repair
                .bind(extent, &|_| true, &|slot| {
                    let planned = if slot == 0 { extent } else { blue };
                    InputGrid {
                        planned,
                        stored: if slot == wrong {
                            [planned[1], planned[0]]
                        } else {
                            planned
                        },
                        bytes: if slot == 0 {
                            64 * 20 * 12
                        } else {
                            u64::from(blue[0] * blue[1]) * 4
                        },
                    }
                })
                .is_err());
        }
    }
}
