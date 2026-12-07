//! Checks optional GPU repairs, unsharp masking, cropped resizing, and ColorDQ conditioning.

use crate::gpu::Binding::{Read, Write};
use crate::gpu::{Gpu, Kernel};
use crate::nodes::sensor::calibration::EncodeParams;
use crate::test_fixtures::{self, fixture};

/// Largest differences in codes from the recorded output, for float32 GPU
/// arithmetic that differs between graphics adapters.
const SIGNAL_TOLERANCE: f32 = 0.004;
const SHARPEN_TOLERANCE: f32 = 0.005;

fn floats(gpu: &Gpu, buffer: &crate::gpu::ReadGuard) -> Vec<f32> {
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(buffer).unwrap()).to_vec()
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn high_pass_and_final_sharpen_keep_limits_and_quarter_code_packing() {
    let fixture = fixture!("sharpen.json");
    let array = |v: &serde_json::Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap() as f32)
            .collect::<Vec<_>>()
    };
    let gpu = Gpu::test_executor();
    let pixels = array(&fixture["input"]);
    let input = gpu
        .test_context()
        .upload("Sharpen source", &pixels)
        .unwrap();
    let uniform = |amount: f32| {
        let mut bytes = Vec::new();
        bytes.extend(bytemuck::bytes_of(&[24_u32, 20, 0, 0]));
        let margin = crate::nodes::finish::sharpen::signal_margin(amount) as f32;
        bytes.extend(bytemuck::bytes_of(&[amount, margin, 0., 0.]));
        gpu.test_context()
            .uniform(&<[u8; 32]>::try_from(bytes).unwrap())
            .unwrap()
    };
    let mut signal = gpu
        .test_context()
        .storage("High-pass fixture", 24 * 20 * 4)
        .unwrap();
    let p = uniform(1.);
    gpu.dispatch(
        Kernel::SharpSignal,
        &mut [(0, Read(&input)), (2, Read(&p)), (3, Write(signal.write()))],
        [3, 3],
        &mut Default::default(),
    );
    let signal = floats(&gpu, &signal);
    let raw = gpu
        .test_context()
        .upload(
            "Quarter-code packing cases",
            &array(&fixture["application_signal"]),
        )
        .unwrap();
    let outputs = fixture["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|output| {
            let p = uniform(output["amount"].as_f64().unwrap() as f32);
            let mut target = gpu
                .test_context()
                .storage("Sharpen output", 24 * 20 * 12)
                .unwrap();
            gpu.dispatch(
                Kernel::Sharpen,
                &mut [
                    (0, Read(&input)),
                    (1, Read(&raw)),
                    (2, Read(&p)),
                    (3, Write(target.write())),
                ],
                [3, 3],
                &mut Default::default(),
            );
            floats(&gpu, &target)
        })
        .collect::<Vec<_>>();
    assert!(floats(&gpu, &input)
        .iter()
        .zip(&pixels)
        .all(|(a, b)| a.to_bits() == b.to_bits()));
    if test_fixtures::updating() {
        return test_fixtures::update("sharpen.json", |f| {
            f["signal"] = serde_json::json!(signal);
            for (case, rgb) in f["outputs"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&outputs)
            {
                case["rgb"] = serde_json::json!(rgb);
            }
        });
    }
    test_fixtures::assert_near(
        "signal component",
        &signal,
        &fixture["signal"],
        SIGNAL_TOLERANCE,
    );
    for (output, rgb) in fixture["outputs"].as_array().unwrap().iter().zip(&outputs) {
        test_fixtures::assert_near("sharpen component", rgb, &output["rgb"], SHARPEN_TOLERANCE);
    }
}

fn code(value: f32, route: u32) -> u16 {
    let linear = value.clamp(0., 1.);
    let encoded = if route == 1 {
        linear.powf(1. / 2.2)
    } else if linear <= 0.0031308 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1. / 2.4) - 0.055
    };
    (encoded * 65535. + 0.5).floor() as u16
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn shader_resize_preserves_crop_orientation_and_both_transfer_routes() {
    let gpu = Gpu::test_executor();
    let pixels: Vec<f32> = (0..20)
        .flat_map(|p| {
            let (x, y) = (p % 5, p / 5);
            if (1..4).contains(&x) && (1..3).contains(&y) {
                [p as f32 / 20., 0.25, 0.75]
            } else {
                [1., 1., 1.]
            } // Must not bleed into the active crop.
        })
        .collect();
    let input = gpu.test_context().upload("Resize input", &pixels).unwrap();
    let transform = gpu
        .test_context()
        .uniform(&crate::render::TiffColorSpace::Srgb.transform(crate::image::ColorSpace::Srgb))
        .unwrap();
    for rotation in [0, 90, 180, 270] {
        let natural = if rotation == 90 || rotation == 270 {
            [2_u32, 3]
        } else {
            [3_u32, 2]
        };
        for size in [[1, 1], [6, 4], natural] {
            for route in [0, 1] {
                let params = EncodeParams {
                    mapping: [[0.; 4]; 2],
                    source: [5, 4, rotation, 0],
                    crop: [1, 1, 4, 3],
                    output: [size[0], size[1], route, 0],
                };
                let uniform = gpu.test_context().uniform(&params).unwrap();
                let mut output = gpu
                    .test_context()
                    .storage("Resized output", u64::from(size[0] * size[1]) * 8)
                    .unwrap();
                gpu.dispatch(
                    Kernel::Encode,
                    &mut [
                        (0, Read(&input)),
                        (1, Read(&uniform)),
                        (2, Write(output.write())),
                        (3, Read(&transform)),
                    ],
                    [1, 1],
                    &mut Default::default(),
                );
                let bytes = gpu.readback(&output).unwrap();
                for (p, actual) in bytes.as_chunks::<8>().0.iter().enumerate() {
                    let x = (((p as u32 % size[0]) as f32 + 0.5) * natural[0] as f32
                        / size[0] as f32
                        - 0.5)
                        .clamp(0., (natural[0] - 1) as f32);
                    let y = (((p as u32 / size[0]) as f32 + 0.5) * natural[1] as f32
                        / size[1] as f32
                        - 0.5)
                        .clamp(0., (natural[1] - 1) as f32);
                    let (x, y) = match rotation {
                        90 => (y, 1. - x),
                        180 => (2. - x, 1. - y),
                        270 => (2. - y, x),
                        _ => (x, y),
                    };
                    let x = x + 1.;
                    let y = y + 1.;
                    let (left, right, top, bottom) = (
                        x.floor() as usize,
                        (x.ceil() as usize).min(3),
                        y.floor() as usize,
                        (y.ceil() as usize).min(2),
                    );
                    for c in 0..3 {
                        let a = pixels[(top * 5 + left) * 3 + c] * (1. - x.fract())
                            + pixels[(top * 5 + right) * 3 + c] * x.fract();
                        let b = pixels[(bottom * 5 + left) * 3 + c] * (1. - x.fract())
                            + pixels[(bottom * 5 + right) * 3 + c] * x.fract();
                        let expected = code(a * (1. - y.fract()) + b * y.fract(), route);
                        let actual =
                            u16::from_le_bytes(actual[c * 2..c * 2 + 2].try_into().unwrap());
                        assert!(actual.abs_diff(expected) <= 3, "rotation {rotation}, size {size:?}, route {route}: {actual} vs {expected}");
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn shader_color_dq_matches_signed_lookup_math() {
    let gpu = Gpu::test_executor();
    let table = crate::nodes::color::color_dq::table([8., 12., 16.]).unwrap();
    let pixels = [
        [0_f32, 0., 0.],
        [16., 16., 16.],
        [16., -2., 0.],
        [-20., -40., 60.],
        [1000., 1800., 2000.],
        [-0.5, 0.5, 10.5],
    ]
    .concat();
    let input = gpu.test_context().upload("ColorDQ input", &pixels).unwrap();
    let lookup = gpu
        .test_context()
        .upload("ColorDQ lookup", &table.values)
        .unwrap();
    let uniform = gpu
        .test_context()
        .uniform(&[6_u32, 1, table.period, 0])
        .unwrap();
    let mut output = gpu
        .test_context()
        .storage("ColorDQ output", pixels.len() as u64 * 4)
        .unwrap();
    gpu.dispatch(
        Kernel::ColorDq,
        &mut [
            (0, Read(&input)),
            (1, Read(&lookup)),
            (2, Read(&uniform)),
            (3, Write(output.write())),
        ],
        [1, 1],
        &mut Default::default(),
    );
    let result = floats(&gpu, &output);
    let mask = table.period as i32 - 1;
    for (actual, original) in result
        .as_chunks::<3>()
        .0
        .iter()
        .zip(pixels.as_chunks::<3>().0)
    {
        let residual: [i32; 3] = std::array::from_fn(|c| {
            let n = (original[c] + 0.5).floor() as i32;
            n - table.values[(n & mask) as usize * 3 + c]
        });
        let mean = (residual[0] + 2 * residual[1] + residual[2]) >> 2;
        for c in 0..3 {
            assert_eq!(
                actual[c],
                original[c] - table.values[((residual[c] - mean) & mask) as usize * 3 + c] as f32
            );
        }
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn small_high_pass_preserves_native_quadratic_support_and_scaled_borders() {
    let gpu = Gpu::test_executor();
    let extent = [17_u32, 17];
    for divisor in [1_u32, 4, 8] {
        let scale = 1. / divisor as f32;
        for constant in [false, true] {
            let pixels: Vec<f32> = (0..extent[1])
                .flat_map(|y| {
                    (0..extent[0]).flat_map(move |x| {
                        let code = if constant {
                            30.
                        } else {
                            10. + (divisor * divisor * (x * x + y * y)) as f32 / 64.
                        };
                        [code; 3]
                    })
                })
                .collect();
            let input = gpu
                .test_context()
                .upload("Physical quadratic high-pass", &pixels)
                .unwrap();
            let mut output = gpu
                .test_context()
                .storage(
                    "Physical quadratic signal",
                    u64::from(extent[0] * extent[1]) * 4,
                )
                .unwrap();
            let mut bytes = Vec::new();
            bytes.extend(bytemuck::bytes_of(&[extent[0], extent[1], 0, 0]));
            let margin = crate::nodes::finish::sharpen::signal_margin(scale) as f32;
            bytes.extend(bytemuck::bytes_of(&[scale, margin, 0., 0.]));
            let uniform = gpu
                .test_context()
                .uniform(&<[u8; 32]>::try_from(bytes).unwrap())
                .unwrap();
            gpu.dispatch(
                Kernel::SharpSignal,
                &mut [
                    (0, Read(&input)),
                    (2, Read(&uniform)),
                    (3, Write(output.write())),
                ],
                [3, 3],
                &mut Default::default(),
            );
            let actual = floats(&gpu, &output);
            let margin = if divisor == 1 { 2 } else { 1 };
            for y in 0..17 {
                for x in 0..17 {
                    let interior = x >= margin && x + margin < 17 && y >= margin && y + margin < 17;
                    let expected = if interior && !constant { -0.0625 } else { 0. };
                    assert!(
                        (actual[y * 17 + x] - expected).abs() < 0.0003,
                        "divisor {divisor}, constant {constant}, ({x},{y}): {} vs {expected}",
                        actual[y * 17 + x]
                    );
                }
            }
        }
    }
}
