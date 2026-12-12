//! Checks sparse repair context validation and requested-output selection.

use super::*;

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
#[ignore = "requires GPU"]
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
            let start = gpu.executor().activity();
            let complete = apply(
                &gpu,
                &input_rgb,
                &input_blue,
                &prepared,
                true,
                &mut Profile::default(),
            )
            .unwrap();
            let full_activity = gpu.executor().activity().since(start);
            let expected_rgb = gpu.readback(&complete.rgb).unwrap();
            let expected_blue = gpu.readback(complete.blue.as_ref().unwrap()).unwrap();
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
            for blue_requested in [false, true] {
                let start = gpu.executor().activity();
                let output = apply(
                    &gpu,
                    &input_rgb,
                    &input_blue,
                    &prepared,
                    blue_requested,
                    &mut Profile::default(),
                )
                .unwrap();
                let activity = gpu.executor().activity().since(start);
                assert_eq!(
                    activity.dispatches,
                    if blue_requested && !rgb_only { 12 } else { 7 }
                );
                assert_eq!(
                    gpu.readback(&output.rgb).unwrap(),
                    expected_rgb,
                    "RGB mode{rgb_only} preserve{preserve}"
                );
                assert_eq!(output.blue.is_some(), blue_requested);
                if let Some(blue) = output.blue {
                    assert_eq!(gpu.readback(&blue).unwrap(), expected_blue);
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
