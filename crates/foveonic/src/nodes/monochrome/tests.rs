//! Checks layer-isolating mixtures and dedicated mono GPU arithmetic against independent scalar calculations.

use super::parameters::Parameters;
use super::*;
use crate::test_fixtures::{self, fixture};
use crate::{gpu::Context, profile::Profile};

#[test]
fn mixing_controls_validate_and_keep_pure_layers() {
    for mix in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [1. / 3.; 3]] {
        Controls {
            mix,
            ..Default::default()
        }
        .validate()
        .unwrap();
        assert_eq!(Controls::normalized_mix(mix).unwrap(), mix);
    }
    for mix in [[0.; 3], [-1., 1., 1.], [f32::NAN, 0., 1.]] {
        assert!(Controls::normalized_mix(mix).is_err());
        assert!(Controls {
            mix,
            ..Default::default()
        }
        .validate()
        .is_err());
    }
    assert_eq!(
        Controls::normalized_mix([2., 1., 1.]).unwrap(),
        [0.5, 0.25, 0.25]
    );
}

pub(super) fn prepared(width: u32, height: u32) -> Prepared {
    Prepared {
        params: Parameters {
            source: [width, height, 15, 1],
            mix: [1. / 3., 1. / 3., 1. / 3., 2.],
            filter: [0.375, 0.3, 0.02, 0.0001],
            area: [0, 0, width, height],
            detail: [100., 500., 1., 1.],
            spatial: [9, 40, DESPECKLE_EDGE, 0],
        },
    }
}

#[test]
fn monochrome_spatial_support_follows_the_sensor_working_grid() {
    use crate::render::{Scale, WorkingGrid};
    for divisor in [2, 4, 8, 16, 64, 1 << 31] {
        let grid = WorkingGrid::new([4928, 3264], Scale::new(divisor).unwrap(), 8).unwrap();
        let value = prepared(4928, 3264).on_grid(Some(grid)).unwrap();
        assert_eq!(value.params.source[..2], grid.extent);
        assert_eq!(value.params.source[3], 1);
        assert!(!value.params.source[2].is_multiple_of(2));
        assert!(value.params.spatial[0] * 2 < grid.extent[0]);
        assert!(value.params.spatial[1] > 0);
        assert_eq!(value.params.detail[2], grid.scale.factor());
        let std = crate::nodes::sensor::pool::independent_noise_std(grid.scale);
        assert_eq!(value.params.detail[3], std * std);
        assert_eq!(value.params.filter, prepared(4928, 3264).params.filter);
    }
}

#[test]
fn monochrome_range_tables_use_pooled_variance_in_native_code_units() {
    use crate::render::{Scale, WorkingGrid};
    let native = prepared(80, 80);
    let grid = WorkingGrid::new([80, 80], Scale::new(2).unwrap(), 8).unwrap();
    let reduced = prepared(80, 80).on_grid(Some(grid)).unwrap();
    for directional in [true, false] {
        let (native_indices, native_weights) = native.table(directional);
        let (indices, weights) = reduced.table(directional);
        assert!(weights.len() < native_weights.len());
        // Directional tables start at delta0; histogram tables are centered
        // around each bin. Compare an equal nonzero native-code separation.
        let bin = 512;
        let selected_weight = |indices: &[u32], weights: &[f32]| {
            let [offset, first, _] = indices[bin * 3..bin * 3 + 3] else {
                unreachable!()
            };
            let neighbor = if directional { 1 } else { bin as u32 + 1 };
            weights[(offset + neighbor - first) as usize]
        };
        let original = selected_weight(&native_indices, &native_weights);
        let actual = selected_weight(&indices, &weights);
        assert!(actual < original);
        assert!((actual - original.powf(1. / reduced.params.detail[3])).abs() < 1e-5);
        assert_ne!(
            native.key(if directional {
                Stage::Directional
            } else {
                Stage::Histogram(None)
            }),
            reduced.key(if directional {
                Stage::Directional
            } else {
                Stage::Histogram(None)
            })
        );
    }
}
#[test]
fn mono_shaders_declare_only_their_guarded_output_writable() {
    use wgpu::naga::{
        front::wgsl,
        valid::{Capabilities, GlobalUse, ValidationFlags, Validator},
    };
    let module = wgsl::parse_str(include_str!("mono.wgsl")).unwrap();
    let info = Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .unwrap();
    assert_eq!(module.entry_points.len(), 8);
    for (i, entry) in module.entry_points.iter().enumerate() {
        let mut writes = Vec::new();
        for (handle, var) in module
            .global_variables
            .iter()
            .filter(|(_, var)| var.binding.is_some())
        {
            if info.get_entry_point(i)[handle].intersects(GlobalUse::WRITE | GlobalUse::ATOMIC) {
                writes.push(var.binding.as_ref().unwrap().binding);
            }
        }
        let expected: &[u32] = if entry.name == "histogram" {
            &[3, 6]
        } else {
            &[3]
        };
        assert_eq!(writes, expected, "{}", entry.name);
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn dedicated_filters_keep_their_fixture_output() {
    let fixture = fixture!("monochrome.json");
    let values = |key: &str| {
        fixture[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap() as f32)
            .collect::<Vec<_>>()
    };
    let gpu = Context::test();
    let mut prepared = prepared(48, 48);
    prepared.params.filter[3] = (1_f32 / 32.).powi(3);
    let raw = gpu.upload("Mono fixture input", &values("input")).unwrap();
    let mut profile = Profile::default();
    let directional = apply(&gpu, Stage::Directional, &[&raw], &prepared, &mut profile).unwrap();
    let column = apply(
        &gpu,
        Stage::Column,
        &[&raw, &directional],
        &prepared,
        &mut profile,
    )
    .unwrap();
    let border = apply(
        &gpu,
        Stage::Border,
        &[&directional],
        &prepared,
        &mut profile,
    )
    .unwrap();
    let histogram = apply(
        &gpu,
        Stage::Histogram(None),
        &[&column, &border],
        &prepared,
        &mut profile,
    )
    .unwrap();
    let despeckle = apply(
        &gpu,
        Stage::Despeckle,
        &[&histogram, &histogram],
        &prepared,
        &mut profile,
    )
    .unwrap();
    let signal = apply(&gpu, Stage::Signal, &[&despeckle], &prepared, &mut profile).unwrap();
    let mut outputs = [
        ("directional", &directional),
        ("column", &column),
        ("histogram", &histogram),
        ("despeckle", &despeckle),
    ]
    .map(|(name, result)| {
        let actual = bytemuck::cast_slice::<u8, f32>(&gpu.readback(result).unwrap()).to_vec();
        assert!(actual.iter().all(|v| v.is_finite()), "{name}");
        (name, actual)
    })
    .to_vec();
    let expanded = apply(&gpu, Stage::Expand, &[&despeckle], &prepared, &mut profile).unwrap();
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct SharpenParams {
        source: [u32; 4],
        value: [f32; 4],
    }
    let uniform = gpu
        .uniform(&SharpenParams {
            source: [48, 48, 0, 0],
            value: [0.75, 0., 0., 0.],
        })
        .unwrap();
    let mut result = gpu.storage("Mono sharpen result", 48 * 48 * 12).unwrap();
    let mut trace = gpu.trace(false, 1);
    gpu.dispatch(
        crate::gpu::Kernel::MonoSharpen,
        &mut [
            (0, crate::gpu::Binding::Read(&expanded)),
            (1, crate::gpu::Binding::Read(&signal)),
            (2, crate::gpu::Binding::Read(&uniform)),
            (3, crate::gpu::Binding::Write(result.write())),
        ],
        [6, 6],
        &mut trace,
    );
    let bytes = gpu.readback(&result).unwrap();
    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
    let mut sharpened = Vec::new();
    for triple in actual.as_chunks::<3>().0 {
        assert_eq!(triple[0], triple[1]);
        assert_eq!(triple[1], triple[2]);
        sharpened.push(triple[0]);
    }
    outputs.push(("sharpened", sharpened));
    if test_fixtures::updating() {
        return test_fixtures::update("monochrome.json", |f| {
            for (name, actual) in &outputs {
                f[*name] = serde_json::json!(actual);
            }
        });
    }
    for (name, actual) in &outputs {
        // Sharpening doubles the despeckled codes, and with them adapter differences.
        let tolerance = if *name == "sharpened" { 0.01 } else { 0.003 };
        test_fixtures::assert_near(name, actual, &fixture[*name], tolerance);
    }
}

/// Independent rolling-bin oracle keeps the old column/strip accumulation order.
fn rolling_histogram(source: &[f32], borders: &[f32], prepared: &Prepared) -> Vec<f32> {
    let [width, height, _, strips] = prepared.params.source.map(|v| v as usize);
    let (indexes, weights) = prepared.table(false);
    let sample_bin = |v: f32| (v as i32).clamp(0, 4095) as usize >> 2;
    let mut output = borders.to_vec();
    for strip in 0..strips {
        let first = (strip * height / strips).max(9);
        let last = ((strip + 1) * height / strips - 1).min(height - 10);
        for x in 9..width - 9 {
            let down = (x - 9) % 2 == 0;
            let mut y = if down { first } else { last };
            let mut counts = [0_u32; 1024];
            let mut sums = [0_f32; 1024];
            for yy in y - 9..=y + 9 {
                for xx in x - 9..=x + 9 {
                    let value = source[yy * width + xx].min(4095.);
                    let bin = sample_bin(value);
                    sums[bin] += value;
                    counts[bin] += 1;
                }
            }
            loop {
                let center = sample_bin(source[y * width + x]);
                let offset = indexes[center * 3] as usize;
                let first_bin = indexes[center * 3 + 1] as usize;
                let count = indexes[center * 3 + 2] as usize;
                let mut sum = 0_f32;
                let mut total = 0_f32;
                for k in 0..count {
                    let bin = first_bin + k;
                    if counts[bin] != 0 {
                        let weight = weights[offset + k];
                        sum = weight.mul_add(sums[bin], sum);
                        total = weight.mul_add(counts[bin] as f32, total);
                    }
                }
                output[y * width + x] = sum / total + (source[y * width + x] - 4095.).max(0.);
                if y == if down { last } else { first } {
                    break;
                }
                let leaving = if down { y - 9 } else { y + 9 };
                let entering = if down { y + 10 } else { y - 10 };
                for xx in x - 9..=x + 9 {
                    let value = source[leaving * width + xx].min(4095.);
                    let bin = sample_bin(value);
                    sums[bin] -= value;
                    counts[bin] -= 1;
                }
                for xx in x - 9..=x + 9 {
                    let value = source[entering * width + xx].min(4095.);
                    let bin = sample_bin(value);
                    sums[bin] += value;
                    counts[bin] += 1;
                }
                y = if down { y + 1 } else { y - 1 };
            }
        }
    }
    output
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn histogram_reuses_bins_across_strips_with_partial_groups_and_immutable_inputs() {
    const WIDTH: u32 = 83;
    const HEIGHT: u32 = 344;
    let gpu = Context::test();
    let mut prepared = prepared(WIDTH, HEIGHT);
    prepared.params.source[3] = 8;
    let source: Vec<f32> = (0..WIDTH * HEIGHT)
        .map(|p| {
            if p % 127 == 0 {
                32766.
            } else if p % 73 == 0 {
                0.
            } else {
                100. + ((p * 17 + p / WIDTH * 73) % 521) as f32 / 7.
            }
        })
        .collect();
    let borders: Vec<f32> = (0..source.len()).map(|p| -123. - (p % 31) as f32).collect();
    let input = gpu.upload("Strip-reset histogram source", &source).unwrap();
    let guide = gpu.upload("Distinct histogram borders", &borders).unwrap();
    let neighbors = apply(
        &gpu,
        Stage::Border,
        &[&guide],
        &prepared,
        &mut Profile::default(),
    )
    .unwrap();
    for divisor in [0.5, 0.3, 0.05] {
        prepared.params.filter[1] = divisor;
        let expected = rolling_histogram(&source, &borders, &prepared);
        let mut previous = None;
        for _ in 0..3 {
            let output = apply(
                &gpu,
                Stage::Histogram(None),
                &[&input, &neighbors],
                &prepared,
                &mut Profile::default(),
            )
            .unwrap();
            let bytes = gpu.readback(&output).unwrap();
            let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
            let max = actual
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0_f32, f32::max);
            assert!(actual.iter().all(|v| v.is_finite()));
            assert!(max < 0.005, "divisor {divisor}: {max}");
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let p = (y * WIDTH + x) as usize;
                    if !(9..74).contains(&x) || !(9..335).contains(&y) {
                        assert_eq!(actual[p], borders[p]);
                    }
                }
            }
            if let Some(previous) = &previous {
                assert!(previous == &bytes, "histogram output changed on repeat");
            } else {
                previous = Some(bytes);
            }
        }
        let full = previous.unwrap();
        let full: &[f32] = bytemuck::cast_slice(&full);
        // Odd origins reverse local column parity. Cross a strip seam and
        // include borders that read the guide instead of histogram bins.
        for bounds @ [left, top, right, bottom] in [
            [0, 0, 7, 12],
            [9, 37, 32, 55],
            [12, 120, 77, 210],
            [71, 321, WIDTH, HEIGHT],
        ] {
            let patch = apply(
                &gpu,
                Stage::Histogram(Some(bounds)),
                &[&input, &neighbors],
                &prepared,
                &mut Profile::default(),
            )
            .unwrap();
            let bytes = gpu.readback(&patch).unwrap();
            let actual: &[f32] = bytemuck::cast_slice(&bytes);
            let expected: Vec<_> = (top..bottom)
                .flat_map(|y| &full[(y * WIDTH + left) as usize..(y * WIDTH + right) as usize])
                .copied()
                .collect();
            assert_eq!(actual, expected, "{bounds:?}");
        }
    }
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&source)
    );
    assert_eq!(
        gpu.readback(&guide).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&borders)
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn pure_layer_mixing_precedes_noise_and_color_conversion() {
    let gpu = Context::test();
    let mut prepared = prepared(64, 80);
    let source: Vec<f32> = (0..64 * 80)
        .flat_map(|p| [10. + p as f32, 100., 700.])
        .collect();
    let input = gpu.upload("Layer isolation fixture", &source).unwrap();
    for c in 0..3 {
        prepared.params.mix[..3].fill(0.);
        prepared.params.mix[c] = 1.;
        let result = apply(
            &gpu,
            Stage::Mix,
            &[&input],
            &prepared,
            &mut Profile::default(),
        )
        .unwrap();
        let result = gpu.readback(&result).unwrap();
        let values = bytemuck::cast_slice::<u8, f32>(&result);
        for (p, value) in values.iter().enumerate() {
            assert_eq!(*value, source[p * 3 + c]);
        }
    }
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&source)
    );
}

#[test]
#[ignore = "requires a GPU"]
fn histogram_preserves_highlight_headroom_and_matches_bounded_neighborhood_means() {
    let gpu = Context::test();
    let prepared = prepared(64, 64);
    let samples: Vec<f32> = (0..64 * 64)
        .map(|i| {
            let x = i % 64;
            let y = i / 64;
            2400. + x as f32 * 100. + (y as f32 * 0.7).sin() * 300.
        })
        .collect();
    let input = gpu
        .upload("Highlight ramp crossing histogram ceiling", &samples)
        .unwrap();
    let border = apply(
        &gpu,
        Stage::Border,
        &[&input],
        &prepared,
        &mut Profile::default(),
    )
    .unwrap();
    let filtered = apply(
        &gpu,
        Stage::Histogram(None),
        &[&input, &border],
        &prepared,
        &mut Profile::default(),
    )
    .unwrap();
    let bytes = gpu.readback(&filtered).unwrap();
    let actual: &[f32] = bytemuck::cast_slice(&bytes);
    let (indexes, weights) = prepared.table(false);
    let bin = |sample: f32| (sample.clamp(0., 4095.) as usize) / 4;
    for y in 9..55 {
        for x in 9..55 {
            let center = samples[y * 64 + x];
            let center_bin = bin(center);
            let offset = indexes[center_bin * 3] as usize;
            let first = indexes[center_bin * 3 + 1] as usize;
            let count = indexes[center_bin * 3 + 2] as usize;
            let mut total = 0_f64;
            let mut weight_sum = 0_f64;
            for yy in y - 9..=y + 9 {
                for xx in x - 9..=x + 9 {
                    let sample = samples[yy * 64 + xx].min(4095.);
                    let sample_bin = bin(sample);
                    if (first..first + count).contains(&sample_bin) {
                        let weight = f64::from(weights[offset + sample_bin - first]);
                        total += f64::from(sample) * weight;
                        weight_sum += weight;
                    }
                }
            }
            let expected = (total / weight_sum) as f32 + (center - 4095.).max(0.);
            assert!(
                (actual[y * 64 + x] - expected).abs() < 0.02,
                "({x},{y}) {} vs {expected}",
                actual[y * 64 + x]
            );
            // Every neighbor here exceeds the modeled range. No filtering can
            // distinguish them, so preserve the original highlight texture.
            if x >= 30 {
                assert!((actual[y * 64 + x] - center).abs() < 0.002);
            }
        }
    }
}

#[test]
fn monochrome_detail_preserves_values_and_resolves_neutral_once() {
    let mut controls = Controls::default();
    assert!(controls.detail().is_none());
    controls.texture.fine = 1.4;
    assert_eq!(controls.detail(), Some(controls.texture));
    controls.detail_enabled = false;
    assert!(controls.detail().is_none());
    assert_eq!(controls.texture.fine, 1.4);
    let restored: Controls = serde_json::from_str(r#"{"mix":[0,0,1]}"#).unwrap();
    assert!(restored.detail_enabled);
    assert!(restored.detail().is_none());
    controls.texture.coarse_size = f32::NAN;
    assert!(controls.validate().is_err());
}
