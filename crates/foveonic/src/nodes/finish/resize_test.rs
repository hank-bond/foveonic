//! Checks photographic phase tables, fixed crop mapping, GPU borders, and immutable RGB.

use super::*;
use crate::gpu::{Context, ReadGuard};
use crate::test_fixtures::{self, fixture};

fn apply(
    gpu: &Context,
    input: &ReadGuard,
    params: &EncodeParams,
) -> Result<(ReadGuard, EncodeParams)> {
    let (resized, params) = gpu.executor().test_table_upload(|node| {
        let [w, h, ..] = params.source;
        let slots = declare_resize(&mut Builder::kernel([w, h]), params)?;
        resize(
            &Run::kernel(node, [w, h], &mut Vec::new()),
            ReadBinding::new(input),
            params,
            slots,
        )
    })?;
    Ok((
        resized.as_ref().map_or(input, Scratch::buffer).clone(),
        params,
    ))
}

fn params(source: [u32; 2], crop: [u32; 4], rotation: u32, output: [u32; 2]) -> EncodeParams {
    EncodeParams {
        mapping: [[0.; 4]; 2],
        source: [source[0], source[1], rotation, 0],
        crop,
        output: [output[0], output[1], 1, 0],
    }
}

#[test]
fn photographic_kernels_keep_radial_and_axis_rounding() {
    // Recorded coefficient bits. Indices span both phases and taps.
    let positions = [0, 5, 10, 15, 2048, 4095];
    for (scales, expected) in [
        (
            [1., 1.],
            [
                0xbd711919, 0x3f61b669, 0xbd5bf477, 0, 0xbcc21847, 0xbd711919,
            ],
        ),
        (
            [0.5, 1.],
            [
                0x3b832830, 0x3ee49328, 0x3c6ca0de, 0xb7c64206, 0xbc30ad94, 0x3b832830,
            ],
        ),
    ] {
        let values = coefficients(scales[0], scales[1]).unwrap();
        assert_eq!(positions.map(|i| values[i].to_bits()), expected);
    }
    for scales in [[0.001, 0.002], [0.9, 1.], [1.1, 1.], [3., 3.]] {
        let values = coefficients(scales[0], scales[1]).unwrap();
        assert!(values.as_chunks::<16>().0.iter().all(|row| {
            row.iter().all(|v| v.is_finite()) && (row.iter().sum::<f32>() - 1.).abs() < 0.000001
        }));
    }
    assert!(coefficients(0., 1.).is_err());
    assert!(coefficients(f64::NAN, 1.).is_err());
}

#[test]
fn crop_mapping_preserves_native_bypass_fixed_steps_and_rotations() {
    for (rotation, natural, origin, increments) in [
        (0, [6, 5], [229376, 229376], [32768, 0, 0, 32768]),
        (90, [5, 6], [229376, 425984], [0, -26214, 40960, 0]),
        (180, [6, 5], [491520, 425984], [-32768, 0, 0, -32768]),
        (270, [5, 6], [491520, 229376], [0, 26214, -40960, 0]),
    ] {
        let p = params([12, 10], [3, 3, 9, 8], rotation, natural);
        assert!(Prepared::new(&p).unwrap().is_none());
        let p = params([12, 10], [3, 3, 9, 8], rotation, [10, 8]);
        let prepared = Prepared::new(&p).unwrap().unwrap();
        assert_eq!(prepared.mapping.origin[..2], origin);
        assert_eq!(prepared.mapping.increments, increments);
        assert_eq!(prepared.mapping.origin[2], 0);
        let unit = if rotation % 180 == 0 { [5, 4] } else { [4, 5] };
        let direct = Prepared::new(&params([12, 10], [3, 3, 9, 8], rotation, unit))
            .unwrap()
            .unwrap();
        assert_eq!(direct.mapping.origin[2], 1);
    }
    for p in [
        params([0, 4], [0, 0, 1, 4], 0, [2, 2]),
        params([4, 4], [0, 0, 5, 4], 0, [2, 2]),
        params([4, 4], [2, 0, 2, 4], 0, [2, 2]),
        params([4, 4], [0, 0, 4, 4], 45, [2, 2]),
        params([4, 4], [0, 0, 4, 4], 0, [0, 2]),
        params([32768, 4], [0, 0, 32768, 4], 0, [2, 2]),
    ] {
        assert!(Prepared::new(&p).is_err());
    }
}

#[test]
#[ignore = "gpu"]
fn photographic_gpu_resize_keeps_recorded_float_samples() {
    let fixture = fixture!("resize.json");
    let floats = |value: &serde_json::Value| -> Vec<f32> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap() as f32)
            .collect()
    };
    let gpu = Context::test();
    let pixels = floats(&fixture["input"]);
    let input = gpu.upload("Recorded photographic RGB", &pixels).unwrap();
    let mut outputs = Vec::new();
    for case in fixture["cases"].as_array().unwrap() {
        let target = std::array::from_fn(|i| case["target"][i].as_u64().unwrap() as u32);
        let p = params(
            [12, 10],
            [3, 3, 9, 8],
            case["rotation"].as_u64().unwrap() as u32,
            target,
        );
        let (output, _) = apply(&gpu, &input, &p).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&gpu.readback(&output).unwrap()).to_vec();
        if !test_fixtures::updating() {
            let label = format!("rotation {} target {target:?}", p.source[2]);
            test_fixtures::assert_near(&label, &actual, &case["pixels"], 0.000002);
        }
        outputs.push(actual);
    }
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&pixels)
    );
    if test_fixtures::updating() {
        test_fixtures::update("resize.json", |f| {
            for (case, pixels) in f["cases"].as_array_mut().unwrap().iter_mut().zip(&outputs) {
                case["pixels"] = serde_json::json!(pixels);
            }
        });
    }
    let constant = [-10_f32, 0.5, 40000.].repeat(25);
    let input = gpu.upload("Signed resize headroom", &constant).unwrap();
    let (output, _) = apply(&gpu, &input, &params([5, 5], [0, 0, 5, 5], 0, [3, 7])).unwrap();
    let bytes = gpu.readback(&output).unwrap();
    for rgb in bytemuck::cast_slice::<u8, f32>(&bytes).as_chunks::<3>().0 {
        for (sample, expected) in rgb.iter().zip([-10_f32, 0.5, 40000.]) {
            assert!((sample - expected).abs() < 0.02);
        }
    }
}

// A scalar test oracle only. Production samples are always processed on GPU.
fn expected(pixels: &[f32], params: &EncodeParams) -> Vec<f32> {
    let [w, h, rotation, _] = params.source;
    let [left, top, right, bottom] = params.crop;
    let [ow, oh, _, _] = params.output;
    let crop = [right - left, bottom - top];
    let natural = if rotation % 180 == 0 {
        crop
    } else {
        [crop[1], crop[0]]
    };
    let logical = if rotation % 180 == 0 {
        [ow, oh]
    } else {
        [oh, ow]
    };
    let scale = std::array::from_fn::<_, 2, _>(|i| {
        f64::from(logical[i]) / f64::from(crop[i].saturating_sub(1).max(1))
    });
    let table = coefficients(scale[0], scale[1]).unwrap();
    let mut result = Vec::new();
    for y in 0..oh {
        for x in 0..ow {
            if natural == [ow, oh] {
                let point = match rotation {
                    0 => [left + x, top + y],
                    90 => [left + y, bottom - 1 - x],
                    180 => [right - 1 - x, bottom - 1 - y],
                    270 => [right - 1 - y, top + x],
                    _ => unreachable!(),
                };
                let index = ((point[1] * w + point[0]) * 3) as usize;
                result.extend_from_slice(&pixels[index..index + 3]);
                continue;
            }
            let steps = std::array::from_fn::<_, 2, _>(|i| {
                if crop[i] == 1 {
                    0
                } else {
                    (65536. / scale[i]) as i64
                }
            });
            let start = |n: u32| i64::from(n) * 65536 + 32768;
            let end = |n: u32, size: u32| start(n - 1) - if size == 1 { 0 } else { 65536 };
            let point = match rotation {
                0 => [
                    start(left) + i64::from(x) * steps[0],
                    start(top) + i64::from(y) * steps[1],
                ],
                90 => [
                    start(left) + i64::from(y) * steps[0],
                    end(bottom, crop[1]) - i64::from(x) * steps[1],
                ],
                180 => [
                    end(right, crop[0]) - i64::from(x) * steps[0],
                    end(bottom, crop[1]) - i64::from(y) * steps[1],
                ],
                270 => [
                    end(right, crop[0]) - i64::from(y) * steps[0],
                    start(top) + i64::from(x) * steps[1],
                ],
                _ => unreachable!(),
            };
            let mut rgb = [0_f32; 3];
            if scale == [1., 1.] {
                let index = (((point[1] >> 16) as u32 * w + (point[0] >> 16) as u32) * 3) as usize;
                rgb.copy_from_slice(&pixels[index..index + 3]);
            } else {
                let phase = (((point[1] >> 12) & 15) * 16 + ((point[0] >> 12) & 15)) as usize * 16;
                for row in 0..4 {
                    for column in 0..4 {
                        let sx = ((point[0] >> 16) + column - 1).clamp(0, i64::from(w - 1));
                        let sy = ((point[1] >> 16) + row - 1).clamp(0, i64::from(h - 1));
                        let index = (sy as usize * w as usize + sx as usize) * 3;
                        let weight = table[phase + (row * 4 + column) as usize];
                        for c in 0..3 {
                            rgb[c] = weight.mul_add(pixels[index + c], rgb[c]);
                        }
                    }
                }
            }
            result.extend(rgb);
        }
    }
    result
}

#[test]
#[ignore = "gpu"]
fn photographic_gpu_resize_matches_scalar_crops_rotations_edges_and_singletons() {
    let gpu = Context::test();
    for (size, crop) in [
        ([12, 10], [3, 3, 9, 8]),
        ([4, 3], [0, 0, 4, 3]),
        ([1, 4], [0, 0, 1, 4]),
        ([5, 1], [0, 0, 5, 1]),
        ([1, 1], [0, 0, 1, 1]),
    ] {
        let pixels: Vec<f32> = (0..size[0] * size[1])
            .flat_map(|i| {
                let v = i as f32;
                [
                    v * 0.03125 - 0.5,
                    if i % 2 == 0 { 1.5 } else { -0.25 },
                    v.sin(),
                ]
            })
            .collect();
        let input = gpu.upload("Photographic resize fixture", &pixels).unwrap();
        for rotation in [0, 90, 180, 270] {
            let natural: [u32; 2] = if rotation % 180 == 0 {
                [crop[2] - crop[0], crop[3] - crop[1]]
            } else {
                [crop[3] - crop[1], crop[2] - crop[0]]
            };
            for target in [
                natural,
                [3, 2],
                [10, 8],
                [2, 11],
                [1, 1],
                [
                    natural[0].saturating_sub(1).max(1),
                    natural[1].saturating_sub(1).max(1),
                ],
            ] {
                let p = params(size, crop, rotation, target);
                let before = gpu.executor().activity();
                let (output, remapped) = apply(&gpu, &input, &p).unwrap();
                let activity = gpu.executor().activity().since(before);
                assert_eq!(activity.readbacks, 0);
                assert_eq!(remapped.output, p.output);
                let bytes = gpu.readback(&output).unwrap();
                if natural == target {
                    assert_eq!(activity.dispatches, 0);
                    assert_eq!(bytes, bytemuck::cast_slice::<f32, u8>(&pixels));
                    assert_eq!(remapped.crop, crop);
                } else {
                    assert_eq!(activity.dispatches, 1);
                    assert_eq!(remapped.source, [target[0], target[1], 0, 0]);
                    assert_eq!(remapped.crop, [0, 0, target[0], target[1]]);
                    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
                    let expected = expected(&pixels, &p);
                    let max = actual
                        .iter()
                        .zip(expected)
                        .map(|(a, b)| (a - b).abs())
                        .fold(0_f32, f32::max);
                    assert!(max < 0.000002, "source {size:?} crop {crop:?} rotation {rotation} target {target:?}: {max}");
                }
                assert_eq!(
                    gpu.readback(&input).unwrap(),
                    bytemuck::cast_slice::<f32, u8>(&pixels)
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn tiled_and_fallback_multi_workgroup_resize_match_scalar_oracle() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let size = [53, 39];
    let pixels: Vec<f32> = (0..size[0] * size[1])
        .flat_map(|i| {
            let v = i as f32;
            [
                (v * 0.017).sin() * 2.0,
                (v * 0.031).cos() + 0.5,
                (i % 19) as f32 * 0.125 - 0.5,
            ]
        })
        .collect();
    let input = gpu
        .upload("Multi-workgroup resize fixture", &pixels)
        .unwrap();
    // Cover tiled edge clamping (full crop 53x39), tiled mild upsample/downsample
    // (including exact tile_w == 20 && tile_h == 12 bound: 53->49 & 39->35),
    // fallback tile_w > 20 transition (53->41), strong downsample (53->19),
    // multi-workgroup direct copy (origin.z == 1, scales == [1, 1]), and rotations.
    for (crop, rotation, target) in [
        ([0, 0, 53, 39], 0, [55, 41]),
        ([0, 0, 53, 39], 0, [49, 35]),
        ([0, 0, 53, 39], 0, [41, 30]),
        ([1, 2, 52, 37], 0, [55, 37]),
        ([1, 2, 52, 37], 0, [48, 33]),
        ([0, 0, 53, 39], 0, [52, 38]),
        ([0, 0, 53, 39], 0, [19, 13]),
        ([1, 2, 52, 37], 90, [37, 50]),
        ([1, 2, 52, 37], 180, [50, 34]),
        ([1, 2, 52, 37], 270, [36, 49]),
    ] {
        let p = params(size, crop, rotation, target);
        let (output, _) = apply(&gpu, &input, &p).unwrap();
        let bytes = gpu.readback(&output).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        let expected = expected(&pixels, &p);
        assert_eq!(actual.len(), expected.len());
        let max = actual
            .iter()
            .zip(expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0_f32, f32::max);
        assert!(
            max < 0.000002,
            "crop {crop:?} rotation {rotation} target {target:?}: max diff {max}"
        );
    }
    // Exercise GPU affine mapping (mapping[0][3] != 0) on both tiled axis-aligned
    // and fallback skewed paths and verify finite, non-trivial output.
    let mut affine_tiled = params(size, [0, 0, 53, 39], 0, [50, 36]);
    affine_tiled.mapping = [[51.5, 0., 0.25, 1.], [0., 37.5, 0.25, 0.]];
    let (tiled_out, _) = apply(&gpu, &input, &affine_tiled).unwrap();
    let tiled_samples = gpu.readback(&tiled_out).unwrap();
    assert!(bytemuck::cast_slice::<u8, f32>(&tiled_samples)
        .iter()
        .all(|v| v.is_finite()));

    let mut affine_skewed = params(size, [0, 0, 53, 39], 0, [32, 24]);
    affine_skewed.mapping = [[48., 2., 1., 1.], [-1., 34., 1., 0.]];
    let (skewed_out, _) = apply(&gpu, &input, &affine_skewed).unwrap();
    let skewed_samples = gpu.readback(&skewed_out).unwrap();
    assert!(bytemuck::cast_slice::<u8, f32>(&skewed_samples)
        .iter()
        .all(|v| v.is_finite()));

    // On a dedicated Context, a second call with identical scales reuses the cached phase table (0 upload bytes).
    let p = params(size, [1, 2, 52, 37], 0, [48, 33]);
    let _ = apply(&gpu, &input, &p).unwrap();
    let before = gpu.executor().activity();
    let _ = apply(&gpu, &input, &p).unwrap();
    assert_eq!(gpu.executor().activity().since(before).upload_bytes, 0);
}

#[test]
fn encoded_storage_follows_the_output_grid_after_rebasing() {
    use crate::graph::{contract::InputGrid, RenderNode};
    let mut node = Encode {
        params: params([15, 9], [3, 2, 8, 5], 90, [3, 5]),
        space: ColorSpace::Srgb,
        destination: TiffColorSpace::Srgb,
    };
    node.set_input_bounds([1, 1, 11, 8]).unwrap();
    let output = &node.ports().outputs[0];
    let extent = output.geometry.resolve([10, 7]);
    assert_eq!(extent, [3, 5]);
    assert_eq!(output.data.byte_len(extent), Some(3 * 5 * 8));
    assert_eq!(node.params.crop, [2, 1, 7, 4]);
    let bind = |grid| {
        node.bind(grid, &|_| true, &|_| InputGrid {
            planned: grid,
            stored: grid,
            bytes: 840,
        })
    };
    assert!(bind([10, 7]).is_ok());
    assert!(bind([7, 10]).is_err());
}

#[test]
#[ignore = "gpu"]
fn encode_declares_native_and_resized_storage() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let extent = [15, 9];
    let input = gpu.upload("RGB", &[0.5_f32; 15 * 9 * 3]).unwrap();
    for output in [[3, 5], [2, 4], [2, 3]] {
        let node = Encode {
            params: params(extent, [3, 2, 8, 5], 90, output),
            space: ColorSpace::Srgb,
            destination: TiffColorSpace::Srgb,
        };
        crate::graph::contract::check_allocation(
            gpu.executor(),
            "Encode",
            &node,
            extent,
            &[(&input, extent)],
            &[true],
        );
    }
}
