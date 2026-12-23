//! Checks mixed signed-guide reconstruction geometry, control validation and same-size cell averaging.
use super::*;
use crate::gpu::Context;
use crate::graph::contract::{check_allocation, run_for_test_with_grids};
use crate::profile::Profile;

// Exact selected variance coefficients; the linear term is unrelated to LOG10_E.
#[allow(clippy::approx_constant)]
const BLUE_VARIANCE: [f64; 3] = [20.843, 0.4342, 8e-7];

#[test]
fn same_size_output_has_a_distinct_key_and_checks_filter_geometry() {
    let full = Prepared::new([8, 8], 0., BLUE_VARIANCE, None).unwrap();
    let same = Prepared::same_size([8, 8], BLUE_VARIANCE, None).unwrap();
    let native = Prepared::native_size([8, 8], BLUE_VARIANCE, None).unwrap();
    assert!(full.doubles_output());
    assert!(!same.doubles_output());
    assert!(!native.doubles_output());
    assert_eq!(full.blue_extent(), [16, 16]);
    assert_eq!(same.blue_extent(), [16, 16]);
    assert_eq!(native.blue_extent(), [8, 8]);
    assert_eq!(full.output_extent(), [16, 16]);
    assert_eq!(same.output_extent(), [8, 8]);
    let key = |p: Prepared| Arc::new(p).node_key("reconstruction.rgb");
    let same = key(same);
    assert_ne!(key(native), same);
    assert_ne!(key(full), same);
    let high_filter = histogram_bilateral::Prepared::new(
        [16, 16],
        7,
        BLUE_VARIANCE,
        0.1,
        0.25,
        vec![1.; 16384],
        13000.,
    )
    .unwrap();
    assert!(Prepared::same_size([8, 8], BLUE_VARIANCE, Some(high_filter)).is_err());
}

fn histogram(grid: [u32; 2]) -> histogram_bilateral::Prepared {
    histogram_bilateral::Prepared::new(grid, 5, [1., 0., 0.], 1., 0.25, level_two_blend(), 13000.)
        .unwrap()
}

fn scalar(grid: [u32; 2]) -> scalar_bilateral::Prepared {
    scalar_bilateral::Prepared::new(
        grid,
        5,
        BLUE_VARIANCE,
        1.,
        0.25,
        vec![1.; 14383],
        level_two_blend(),
        13000.,
    )
    .unwrap()
}

#[test]
fn reconstruction_keys_share_the_spatial_and_filter_tables() {
    let grid = [16, 12];
    let histogram = histogram(grid);
    let scalar = scalar(grid);
    // Unit variance leaves just the center weight in each histogram bin.
    let histogram_bytes = 1024 * (16 + 4) + 16384 * 4;
    let scalar_bytes = (14383 + 2048 + 16384) * 4;
    let full = Prepared::new([8, 6], 0., BLUE_VARIANCE, Some(histogram.clone())).unwrap();
    let native = Prepared::native_size(grid, BLUE_VARIANCE, Some(scalar.clone())).unwrap();
    for (p, tag, filter_key, filter_bytes) in [
        (full, 1_u32, histogram.key(), histogram_bytes),
        (native, 2_u32, scalar.key(), scalar_bytes),
    ] {
        let expected = Key::pod(&p.params)
            .slice(&p.spatial)
            .with(&tag)
            .join(filter_key);
        let p = Arc::new(p);
        let mut bytes = RetainedBytes::default();
        p.account_node(&mut bytes).unwrap();
        let tables = 4 * 25 * 8 + filter_bytes;
        assert_eq!(bytes.payload_bytes(), tables);
        assert_eq!(bytes.bytes(), tables + size_of::<Prepared>());
        let mut keys = RetainedBytes::default();
        for name in ["reconstruction.rgb", "reconstruction.residual"] {
            let key = p.node_key(name);
            assert_eq!(key, expected);
            key.account(&mut bytes);
            key.account(&mut keys);
        }
        assert_eq!(bytes.payload_bytes(), keys.payload_bytes());
    }
}

#[test]
#[ignore = "gpu"]
fn checks_all_grids_and_allocates_both_outputs_at_the_requested_resolution() {
    let gpu = Context::test();
    let grid = [13, 11];
    let doubled = grid.map(|v| v * 2);
    let cells = (grid[0] * grid[1]) as usize;
    let samples: Vec<f32> = (0..cells * 4)
        .map(|i| 1000. + (i * 13 % 31) as f32)
        .collect();
    let rgb = gpu.upload("Color input", &samples[..cells * 3]).unwrap();
    let blue = gpu.upload("Doubled blue", &samples).unwrap();
    let low = gpu.upload("Native blue", &samples[..cells]).unwrap();
    let cells = cells as u64;
    let device = gpu.executor();
    for filtered in [false, true] {
        for (prepared, input, pixels) in [
            (
                Prepared::new(
                    grid,
                    0.,
                    BLUE_VARIANCE,
                    filtered.then(|| histogram(doubled)),
                ),
                (&blue, doubled),
                cells * 4,
            ),
            (
                Prepared::same_size(grid, BLUE_VARIANCE, filtered.then(|| histogram(grid))),
                (&blue, doubled),
                cells,
            ),
            (
                Prepared::native_size(grid, BLUE_VARIANCE, filtered.then(|| scalar(grid))),
                (&low, grid),
                cells,
            ),
        ] {
            let node = Arc::new(prepared.unwrap());
            let inputs = [(&rgb, grid), (&rgb, grid), (&rgb, grid), input];
            let run = |required: &[bool]| {
                let before = device.activity();
                let output = check_allocation(
                    device,
                    "BlueGuidedReconstruct",
                    &node,
                    grid,
                    &inputs,
                    required,
                );
                (output, device.activity().since(before).dispatches)
            };
            let ((image, residual), joint) = run(&[true, true]);
            let ((only_rgb, _), rgb_passes) = run(&[true, false]);
            let ((_, only_residual), residual_passes) = run(&[false, true]);
            assert_eq!(rgb_passes + u64::from(filtered), joint);
            assert_eq!(residual_passes, joint);
            assert_eq!(
                gpu.readback(only_rgb.buffer()).unwrap(),
                gpu.readback(image.buffer()).unwrap()
            );
            assert_eq!(
                gpu.readback(only_residual.buffer()).unwrap(),
                gpu.readback(residual.buffer()).unwrap()
            );
            assert_eq!(image.buffer().size(), pixels * 12);
            assert_eq!(residual.buffer().size(), pixels * 4);
            for i in 0..inputs.len() {
                let mut transposed = inputs;
                transposed[i].1.swap(0, 1);
                let result = run_for_test_with_grids(
                    device,
                    "BlueGuidedReconstruct",
                    &node,
                    grid,
                    &transposed,
                    &mut Profile::default(),
                );
                assert!(result.is_err(), "input {i}");
            }
        }
    }
}

fn level_two_blend() -> Vec<f32> {
    let positions = [
        0, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384,
    ];
    let points: [f64; 15] = [
        0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.51, 0.52, 0.53, 0.56, 0.6, 0.66, 0.7, 0.7,
    ];
    let mut table = vec![0.; 16384];
    for segment in 0..14 {
        let start = positions[segment];
        let end = positions[segment + 1];
        for (index, value) in table.iter_mut().enumerate().take(end).skip(start) {
            let ratio = ((index - start) as f64 / (end - start) as f64) as f32;
            *value = ratio.mul_add(
                (points[segment + 1] - points[segment]) as f32,
                points[segment] as f32,
            );
        }
    }
    table[16383] = points[14] as f32;
    table
}

#[test]
#[ignore = "gpu"]
fn filtered_restoration_retains_the_original_blue_guide() {
    // Separate original/filtered blue inputs are essential: filtering the
    // signed guide changes its RGB output.
    let [w, h] = [32, 64];
    let low = w * h / 4;
    let make =
        |base: f64, multiplier: usize, square: usize, span: usize, offset: f64, channel: f64| {
            (0..(low * 3) as usize)
                .map(|i| {
                    (base + ((i * multiplier + i * i * square) % span) as f64 - offset
                        + (i % 3) as f64 * channel) as f32
                })
                .collect::<Vec<_>>()
        };
    let preprocessed = make(1000., 31, 7, 200, 100., 30.);
    let guide = make(1000., 17, 3, 100, 50., 30.);
    let color = make(1200., 11, 5, 80, 40., 100.);
    let blue: Vec<f32> = (0..(w * h) as usize)
        .map(|i| {
            (1000. + ((i * 137 + i * i * 31) % 180) as f64 - 90. + (i % 13) as f64 / 17.) as f32
        })
        .collect();
    let filter = histogram_bilateral::Prepared::new(
        [w, h],
        11,
        BLUE_VARIANCE,
        0.1,
        0.25,
        level_two_blend(),
        13000.,
    )
    .unwrap();
    let prepared = Prepared::new([w / 2, h / 2], 0.3, BLUE_VARIANCE, Some(filter)).unwrap();
    let gpu = Context::test();
    let grid = prepared.extent();
    let blue_grid = prepared.blue_extent();
    let (rgb, residual) = check_allocation(
        gpu.executor(),
        "BlueGuidedReconstruct",
        &Arc::new(prepared),
        grid,
        &[
            (&gpu.upload("Guide", &guide).unwrap(), grid),
            (&gpu.upload("Preprocessed", &preprocessed).unwrap(), grid),
            (&gpu.upload("Color", &color).unwrap(), grid),
            (&gpu.upload("Blue", &blue).unwrap(), blue_grid),
        ],
        &[true, true],
    );
    let fixture = crate::test_fixtures::fixture!("blue-guided-filtered.json");
    let floats = |buffer| bytemuck::cast_slice::<u8, f32>(&gpu.readback(buffer).unwrap()).to_vec();
    let outputs = [
        ("rgb", floats(rgb.buffer())),
        ("residual", floats(residual.buffer())),
    ];
    if crate::test_fixtures::updating() {
        return crate::test_fixtures::update("blue-guided-filtered.json", |f| {
            for (name, actual) in &outputs {
                f[*name] = serde_json::json!(actual);
            }
        });
    }
    for (name, actual) in &outputs {
        crate::test_fixtures::assert_near(name, actual, &fixture[*name], 0.000002);
    }
}
#[test]
fn requires_finite_bounded_controls() {
    assert!(Prepared::new([8, 8], f32::NAN, [1., 1., 1.], None).is_err());
    assert!(Prepared::new([0, 8], 0.3, [1., 1., 1.], None).is_err());
}

#[test]
#[ignore = "gpu"]
fn same_size_averages_each_cell_and_preserves_rgb_packing() {
    let gpu = Context::test();
    let [w, h] = [8_u32, 8_u32];
    let mut source = vec![0_f32; (w * h * 3) as usize];
    let mut color = source.clone();
    let mut blue = vec![0_f32; (w * h * 4) as usize];
    let samples = [-10., 0., 100., 10999., 11000., 12500., 14000., 16000.];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let center = samples[i % samples.len()];
            source[i * 3 + 2] = center;
            color[i * 3] = -2.5;
            color[i * 3 + 1] = 1234.75;
            color[i * 3 + 2] = 70000.;
            let j = ((y * 2) * (w * 2) + x * 2) as usize;
            for (offset, value) in [
                (0, center - 12.),
                (1, center - 4.),
                ((w * 2) as usize, center + 4.),
                ((w * 2 + 1) as usize, center + 12.),
            ] {
                blue[j + offset] = value * 0.8;
            }
        }
    }
    let p = Prepared::same_size([w, h], BLUE_VARIANCE, None).unwrap();
    let grid = p.extent();
    let blue_grid = p.blue_extent();
    let (rgb, residual) = run_for_test_with_grids(
        gpu.executor(),
        "BlueGuidedReconstruct",
        &Arc::new(p),
        grid,
        &[
            (&gpu.upload("Guide", &source).unwrap(), grid),
            (&gpu.upload("Original", &source).unwrap(), grid),
            (&gpu.upload("Color", &color).unwrap(), grid),
            (&gpu.upload("Blue", &blue).unwrap(), blue_grid),
        ],
        &mut Profile::default(),
    )
    .unwrap();
    let bytes = gpu.readback(rgb.buffer()).unwrap();
    let rgb: &[f32] = bytemuck::cast_slice(&bytes);
    for c in rgb.as_chunks::<3>().0 {
        assert_eq!(*c, [0., 1234., 65535.]);
    }
    let bytes = gpu.readback(residual.buffer()).unwrap();
    let residual: &[f32] = bytemuck::cast_slice(&bytes);
    for (i, &actual) in residual.iter().enumerate() {
        let b = samples[i % samples.len()];
        let mut ratio = if b > 0. {
            (b * 0.8 + 5.) / (b + 5.)
        } else {
            1.
        };
        if b >= 11000. && ratio < 1. {
            ratio = (ratio - 1.).mul_add(1. - ((b - 11000.) / 3000.).clamp(0., 1.), 1.);
        }
        assert!((actual - ratio).abs() < 1e-6, "{i} {actual} {ratio}");
    }
}
