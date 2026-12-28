//! Checks local-band cache identities, inactive paths, layer direction, and spatial-scale behavior.

use super::*;

fn parameters() -> Parameters {
    Parameters {
        source: [128, 96, 1, 1],
        tile: [256, 224, 64, 11],
        area: [0, 0, 128, 96],
        filtering: [0.08, 1., 0.6, 0.92],
        edge: [1., 10., 5., 100.],
        weights: [1. / 3.; 4],
        model: [[100., 100., 100., 0.], [0.; 4], [0.; 4]],
        mono: [1.; 4],
        diffusion: [0.25, 1., 2., 0.],
        column_area: [0, 0, 128, 96],
        column: [0.375, 27., 40., 0.],
        reduction: [1., 0., 0., 0.],
        geometry: [8, 8, 21, 0],
        window: [0, 0, 1, 1],
        region: [0, 0, 128, 96],
        sampling: [1, 32, 0, 0],
        input_bounds: [0, 0, 128, 96],
    }
}
fn controls() -> MerrillBandingControls {
    MerrillBandingControls {
        enabled: true,
        ..Default::default()
    }
}

#[test]
fn validates_support_and_keys_each_axis_band_and_boundary() {
    let p = parameters();
    let area = [4, 4, 124, 92];
    let controls = controls();
    let keys = |prepared: Prepared| {
        prepared
            .key(Stage::Correct(Band::Fine, Axis::Columns))
            .join(prepared.key(Stage::Correct(Band::Fine, Axis::Rows)))
            .join(prepared.key(Stage::Correct(Band::Coarse, Axis::Columns)))
            .join(prepared.key(Stage::Correct(Band::Coarse, Axis::Rows)))
    };
    let key = keys(Prepared::new(p, area, controls).unwrap());
    for axis in 0..2 {
        for index in 0..2 {
            for size in [false, true] {
                let mut edited = controls;
                let axis = if axis == 0 {
                    &mut edited.columns
                } else {
                    &mut edited.rows
                };
                if size {
                    axis.bands[index].size -= 2;
                } else {
                    axis.bands[index].strength += 0.25;
                }
                assert!(key != keys(Prepared::new(p, area, edited).unwrap()));
            }
        }
    }
    assert!(key != keys(Prepared::new(p, [5, 4, 124, 92], controls).unwrap()));
    assert!(
        key != keys(
            Prepared::new(
                p,
                area,
                MerrillBandingControls {
                    enabled: false,
                    ..Default::default()
                }
            )
            .unwrap()
        )
    );
    assert!(Prepared::new(p, [4, 4, 129, 92], controls).is_err());
    let mut short = p;
    short.tile[2] = 32;
    short.tile[0] = 192;
    short.tile[1] = 160;
    assert!(Prepared::new(short, area, controls).is_err());
    let reduced =
        Prepared::on_scale(p, area, controls, crate::render::Scale::new(2).unwrap()).unwrap();
    assert_eq!(
        reduced.working_controls(0).bands.map(|band| band.size),
        [15, 61]
    );
    assert!(!reduced.uses_reference_fine_boundary(0));
    assert!(key != keys(reduced));
}

#[test]
fn band_measurements_keep_fine_and_coarse_independent_of_strength() {
    let p = parameters();
    let area = [4, 4, 124, 92];
    let controls = controls();
    let base = Prepared::new(p, area, controls).unwrap();
    for axis in [Axis::Columns, Axis::Rows] {
        let mut changed = controls;
        let selected = match axis {
            Axis::Columns => &mut changed.columns,
            Axis::Rows => &mut changed.rows,
        };
        selected.bands[0].strength = 2.;
        let changed = Prepared::new(p, area, changed).unwrap();
        assert!(base.key(Stage::Tiles) == changed.key(Stage::Tiles));
        assert!(
            base.key(Stage::Measure(Band::Fine, axis))
                == changed.key(Stage::Measure(Band::Fine, axis))
        );
        assert!(
            base.key(Stage::Correct(Band::Fine, axis))
                != changed.key(Stage::Correct(Band::Fine, axis))
        );
        let other = match axis {
            Axis::Columns => Axis::Rows,
            Axis::Rows => Axis::Columns,
        };
        assert!(
            base.key(Stage::Measure(Band::Fine, other))
                == changed.key(Stage::Measure(Band::Fine, other))
        );
        assert!(
            base.key(Stage::Correct(Band::Fine, other))
                == changed.key(Stage::Correct(Band::Fine, other))
        );
    }
    let mut changed = controls;
    changed.rows.bands[1].strength = 0.5;
    let coarse = Prepared::new(p, area, changed).unwrap();
    assert!(
        base.key(Stage::Measure(Band::Fine, Axis::Rows))
            == coarse.key(Stage::Measure(Band::Fine, Axis::Rows))
    );
    assert!(
        base.key(Stage::Measure(Band::Coarse, Axis::Rows))
            != coarse.key(Stage::Measure(Band::Coarse, Axis::Rows))
    );
    changed.rows.bands[1].strength = 3.;
    let stronger = Prepared::new(p, area, changed).unwrap();
    assert!(
        coarse.key(Stage::Measure(Band::Coarse, Axis::Rows))
            == stronger.key(Stage::Measure(Band::Coarse, Axis::Rows))
    );
    changed.rows.bands[0].size = 25;
    let changed_support = Prepared::new(p, area, changed).unwrap();
    assert!(
        coarse.key(Stage::Measure(Band::Fine, Axis::Rows))
            != changed_support.key(Stage::Measure(Band::Fine, Axis::Rows))
    );
}

#[test]
fn measured_bands_declare_the_offset_grid_even_when_inactive() {
    use crate::graph::{contract::test_outputs, RenderNode};
    let p = parameters();
    let mut controls = controls();
    controls.columns.bands[1].strength = 1.;
    controls.rows.bands[1].strength = 0.;
    let prepared = std::sync::Arc::new(Prepared::new(p, [4, 4, 124, 92], controls).unwrap());
    for (band, axis, grid) in [
        (Band::Fine, Axis::Columns, [256, 5]),
        (Band::Fine, Axis::Rows, [224, 6]),
        (Band::Coarse, Axis::Columns, [256, 7]),
        (Band::Coarse, Axis::Rows, [1, 1]),
    ] {
        let node = Pass {
            stage: Stage::Measure(band, axis),
            prepared: prepared.clone(),
        };
        let port = &node.ports().outputs[0];
        assert_eq!(port.geometry.resolve(p.atlas_extent()), grid);
        let bytes = port.data.byte_len(grid).unwrap();
        let outputs = test_outputs(&node, p.atlas_extent());
        let scratch = node
            .declared_scratch_bytes(p.atlas_extent(), &[true], &outputs)
            .unwrap();
        assert_eq!(bytes, u64::from(grid[0]) * u64::from(grid[1]) * 12);
        if grid == [1, 1] {
            assert_eq!(scratch, 0)
        } else {
            assert!(scratch >= p.atlas_pixels() * 12)
        }
    }
}

fn apply(gpu: &Context, input: &ReadGuard, prepared: &Prepared) -> Result<ReadGuard> {
    let mut tiles = apply_stage(gpu, input, None, prepared, Stage::Tiles)?;
    for band in [Band::Fine, Band::Coarse] {
        for axis in [Axis::Columns, Axis::Rows] {
            let estimates = apply_stage(gpu, &tiles, None, prepared, Stage::Measure(band, axis))?;
            let grid = prepared.estimate_extent(band, axis);
            assert_eq!(
                crate::graph::DataType::BandEstimates.byte_len(grid),
                Some(estimates.size())
            );
            tiles = apply_stage(
                gpu,
                &tiles,
                Some(&estimates),
                prepared,
                Stage::Correct(band, axis),
            )?;
        }
    }
    Ok(tiles)
}

fn read(gpu: &Context, buffer: &ReadGuard) -> Vec<f32> {
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(buffer).unwrap()).to_vec()
}

fn reference_fine_axis(input: &[f32], p: Parameters, axis: usize) -> Vec<f32> {
    let width = p.tile[0] as usize;
    let height = p.tile[1] as usize;
    let extent = [width, height];
    let perpendicular = 1 - axis;
    let lookup = super::super::reconstruction::tables(p);
    let at = |direction: usize, other: usize| -> usize {
        if axis == 0 {
            (other * width + direction) * 3
        } else {
            (direction * width + other) * 3
        }
    };
    let mut smooth = vec![0.; input.len()];
    for other in 0..extent[perpendicular] {
        for direction in 13..extent[axis] - 14 {
            let index = at(direction, other);
            let center = &input[index..index + 3];
            let scales = [0, 1, 2].map(|c| (2047_f32 / (8. / p.column[0])) / p.model[0][c]);
            let mut sum = [0_f32; 3];
            let mut total = 0_f32;
            for neighbor in direction - 13..=direction + 13 {
                let sample = &input[at(neighbor, other)..at(neighbor, other) + 3];
                let d = [0, 1, 2].map(|c| sample[c] - center[c]);
                let distance = (d[2] * d[2]).mul_add(
                    scales[2],
                    (d[0] * d[0]).mul_add(scales[0], scales[1] * (d[1] * d[1])),
                );
                if distance < 2047.5 {
                    let weight = lookup[(distance.max(0.) + 0.5).floor() as usize];
                    total += weight;
                    for c in 0..3 {
                        sum[c] = sample[c].mul_add(weight, sum[c]);
                    }
                }
            }
            for c in 0..3 {
                smooth[index + c] = if total != 0. {
                    sum[c] / total
                } else {
                    center[c]
                };
            }
        }
    }
    let start = p.column_area[perpendicular] as usize;
    let end = extent[perpendicular]
        - (p.source[perpendicular] - p.column_area[perpendicular + 2]) as usize;
    let count = (end - start) / 40;
    let mut result = input.to_vec();
    for block in 0..count {
        for direction in 13..extent[axis] - 13 {
            let first = start + block * 40;
            let last = if block + 1 == count { end } else { first + 40 };
            let mut original = [0_f32; 3];
            let mut filtered = [0_f32; 3];
            for other in first..last {
                let index = at(direction, other);
                for c in 0..3 {
                    original[c] += input[index + c];
                    filtered[c] += smooth[index + c];
                }
            }
            let delta = [0, 1, 2].map(|c| {
                original[c] / (last - first + 1) as f32 - filtered[c] / (last - first + 1) as f32
            });
            for other in first..last {
                let index = at(direction, other);
                for c in 0..3 {
                    let value = input[index + c];
                    let limit = (value * 0.06).abs().max(2. * (p.model[0][c] / 40.).sqrt());
                    result[index + c] = (value
                        - if limit > delta[c].abs() { delta[c] } else { 0. })
                    .clamp(0., 32766.);
                }
            }
        }
    }
    result
}

#[test]
#[ignore = "gpu"]
fn inactive_bands_preserve_source_and_directional_passes_reduce_matching_noise() {
    let gpu = Context::test();
    let p = parameters();
    let area = [4, 4, 124, 92];
    let source: Vec<f32> = (0..96)
        .flat_map(|y| {
            (0..128).flat_map(move |x| {
                let row = 1.5 * (y as f32 * 0.7).sin();
                let col = 1.5 * (x as f32 * 0.7).sin();
                [100. + row + col, 100. - row - col, 100. + row + col]
            })
        })
        .collect();
    let input = gpu.upload("Directional synthetic sensor", &source).unwrap();
    let mut copies = vec![];
    let ctx = &mut crate::graph::contract::Run::kernel(&gpu, p.atlas_extent(), &mut copies);
    let raw = super::super::reconstruction::raw_tiles(
        ctx,
        crate::graph::contract::ReadBinding::new(&input),
        p,
    )
    .unwrap();
    let raw = read(&gpu, raw.buffer());
    let mut off = controls();
    for axis in [&mut off.rows, &mut off.columns] {
        for band in &mut axis.bands {
            band.strength = 0.;
        }
    }
    let output = apply(&gpu, &input, &Prepared::new(p, area, off).unwrap()).unwrap();
    assert_eq!(raw, read(&gpu, &output));
    let prepared = Prepared::new(p, area, controls()).unwrap();
    let output = apply(&gpu, &input, &prepared).unwrap();
    let actual = read(&gpu, &output);
    let expected = reference_fine_axis(&reference_fine_axis(&raw, p, 0), p, 1);
    let maximum = actual
        .iter()
        .zip(&expected)
        .map(|(a, b)| (a - b).abs())
        .fold(0_f32, f32::max);
    assert!(maximum < 0.001, "reference fine comparison {maximum}");
    let mut before = 0.;
    let mut after = 0.;
    for y in 16..80 {
        for x in 16..112 {
            let index = ((y + 64) * 256 + x + 64) * 3;
            before += (raw[index] - 100.).powi(2);
            after += (actual[index] - 100.).powi(2);
            assert!((actual[index] - actual[index + 2]).abs() < 0.0001);
        }
    }
    assert!(after < before * 0.2, "{after} versus {before}");
    assert_eq!(read(&gpu, &input), source);
}

#[test]
#[ignore = "gpu"]
fn reduced_bands_preserve_flat_fields_at_small_and_padded_extents() {
    use crate::render::{Scale, WorkingGrid};
    let gpu = Context::test();
    for divisor in [2, 4, 8, 64, 1024] {
        let scale = Scale::new(divisor).unwrap();
        let grid = WorkingGrid::new([128, 96], scale, 8)
            .unwrap()
            .with_halo(16)
            .unwrap();
        let mut p = parameters();
        p.source[..2].copy_from_slice(&grid.extent);
        p.input_bounds = [0, 0, grid.extent[0], grid.extent[1]];
        p.tile[2] = (64_u32.div_ceil(divisor) + 5).max(8).div_ceil(8) * 8;
        let halo = p.tile[2];
        p.tile[..2].copy_from_slice(&grid.extent.map(|v| v + 2 * halo));
        p.area = grid.filter_bounds([0, 0, 128, 96]);
        p.column_area = grid.filter_bounds([4, 4, 124, 92]);
        p.region = [0, 0, grid.extent[0], grid.extent[1]];
        p.sampling[0] = divisor;
        let noise = crate::nodes::sensor::pool::independent_noise_std(scale);
        for value in p.model.iter_mut().flatten() {
            *value *= noise * noise;
        }
        let mut controls = controls();
        controls.rows.bands[1].strength = 1.;
        controls.columns.bands[1].strength = 1.;
        let prepared =
            Prepared::on_scale(p, grid.filter_bounds([4, 4, 124, 92]), controls, scale).unwrap();
        let uniform = prepared.uniform(0, Band::Fine);
        assert_eq!(uniform.block_size, 40_u32.div_ceil(divisor));
        assert_eq!(uniform.pool_radius, 640_u32.div_ceil(divisor));
        let source = vec![100_f32; grid.extent[0] as usize * grid.extent[1] as usize * 3];
        let input = gpu.upload("Reduced flat layers", &source).unwrap();
        let output = apply(&gpu, &input, &prepared).unwrap();
        assert!(
            read(&gpu, &output)
                .iter()
                .all(|v| (*v - 100.).abs() < 0.002),
            "divisor {divisor}"
        );
        assert_eq!(read(&gpu, &input), source);
    }
}

#[test]
#[ignore = "gpu"]
fn added_bands_exclude_shields_and_strength_scales_the_same_estimate() {
    let gpu = Context::test();
    let p = parameters();
    let area = [12, 12, 116, 84];
    let source = |shield: f32| -> Vec<f32> {
        (0..96)
            .flat_map(|y| {
                (0..128).flat_map(move |x| {
                    if !(12..116).contains(&x) || !(12..84).contains(&y) {
                        [shield; 3]
                    } else {
                        let value = 100. + 1.5 * (x as f32 * 0.12).sin();
                        [value, 200. - value, value]
                    }
                })
            })
            .collect()
    };
    let render = |source: &[f32], strength: f32| -> Vec<f32> {
        let input = gpu.upload("Active-boundary fixture", source).unwrap();
        let mut controls = controls();
        for axis in [&mut controls.columns, &mut controls.rows] {
            for band in &mut axis.bands {
                band.strength = 0.;
            }
        }
        controls.columns.bands[1].strength = strength;
        read(
            &gpu,
            &apply(&gpu, &input, &Prepared::new(p, area, controls).unwrap()).unwrap(),
        )
    };
    let ordinary = source(0.);
    let extreme = source(30000.);
    let half = render(&ordinary, 0.5);
    let full = render(&ordinary, 1.);
    let double = render(&ordinary, 2.);
    let triple = render(&ordinary, 3.);
    let other = render(&extreme, 1.);
    let mut changed = false;
    for y in 12..84 {
        for x in 12..116 {
            for c in 0..3 {
                let local = ((y + 64) * 256 + x + 64) * 3 + c;
                let native = (y * 128 + x) * 3 + c;
                assert!(
                    (full[local] - other[local]).abs() < 0.0001,
                    "shield affected active pixel ({x},{y})"
                );
                let delta = ordinary[native] - full[local];
                changed |= delta.abs() > 0.01;
                assert!((ordinary[native] - half[local] - delta * 0.5).abs() < 0.0001);
                assert!((ordinary[native] - double[local] - delta * 2.).abs() < 0.0001);
                assert!((ordinary[native] - triple[local] - delta * 3.).abs() < 0.0001);
            }
        }
    }
    assert!(
        changed,
        "the added band did not exercise its strength control"
    );
}

#[test]
#[ignore = "gpu"]
fn row_and_column_estimators_transpose_without_blending_a_real_edge() {
    let gpu = Context::test();
    let p = parameters();
    let area = [4, 4, 124, 92];
    let source: Vec<f32> = (0..96)
        .flat_map(|y| {
            (0..128).flat_map(move |x| {
                let edge = if x < 64 { 100. } else { 160. };
                let noise = 1.5 * (x as f32 * 0.15).sin() + 0.1 * (y as f32 * 0.3).cos();
                [edge + noise, edge - noise, edge + noise]
            })
        })
        .collect();
    let mut columns = controls();
    for band in &mut columns.rows.bands {
        band.strength = 0.;
    }
    columns.columns.bands[1].strength = 0.5;
    let input = gpu.upload("Real edge and column bands", &source).unwrap();
    let actual = read(
        &gpu,
        &apply(&gpu, &input, &Prepared::new(p, area, columns).unwrap()).unwrap(),
    );
    let mut transposed = p;
    transposed.source = [96, 128, 1, 1];
    transposed.input_bounds = [0, 0, transposed.source[0], transposed.source[1]];
    transposed.tile = [224, 256, 64, 11];
    transposed.area = [0, 0, 96, 128];
    transposed.column_area = [0, 0, 96, 128];
    transposed.region = [0, 0, 96, 128];
    let mut transpose = vec![0.; source.len()];
    for y in 0..96 {
        for x in 0..128 {
            for c in 0..3 {
                transpose[(x * 96 + y) * 3 + c] = source[(y * 128 + x) * 3 + c];
            }
        }
    }
    let input = gpu
        .upload("Transposed real edge and row bands", &transpose)
        .unwrap();
    let rows = MerrillBandingControls {
        enabled: true,
        method: columns.method,
        rows: columns.columns,
        columns: columns.rows,
        ..columns
    };
    let expected = read(
        &gpu,
        &apply(
            &gpu,
            &input,
            &Prepared::new(transposed, [4, 4, 92, 124], rows).unwrap(),
        )
        .unwrap(),
    );
    for y in 0..224 {
        for x in 0..256 {
            for c in 0..3 {
                assert!(
                    (actual[(y * 256 + x) * 3 + c] - expected[(x * 224 + y) * 3 + c]).abs()
                        < 0.0001
                );
            }
        }
    }
    for y in 20..76 {
        for x in 58..70 {
            for c in 0..3 {
                let edge = if x < 64 { 100. } else { 160. };
                assert!(
                    (actual[((y + 64) * 256 + x + 64) * 3 + c] - edge).abs() < 2.,
                    "real edge changed ({x},{y})"
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn compact_regions_retain_native_tile_phase_and_reflection() {
    let gpu = Context::test();
    let mut p = parameters();
    p.source = [256, 192, 2, 2];
    p.input_bounds = [0, 0, p.source[0], p.source[1]];
    p.window = [0, 0, 2, 2];
    p.area = [0, 0, 256, 192];
    p.region = p.area;
    p.column_area = p.area;
    let area = [4, 4, 252, 188];
    let mut controls = controls();
    controls.columns.bands[1].strength = 0.75;
    controls.rows.bands[1].strength = 0.5;
    let source: Vec<f32> = (0..192)
        .flat_map(|y| {
            (0..256).flat_map(move |x| {
                let noise = 1.5 * (y as f32 * 0.2).sin() + 1.5 * (x as f32 * 0.4).cos();
                [100. + noise, 100. - noise, 100. + noise]
            })
        })
        .collect();
    let input = gpu.upload("Regional native tile fixture", &source).unwrap();
    let full_tiles = apply(&gpu, &input, &Prepared::new(p, area, controls).unwrap()).unwrap();
    let full = read(&gpu, &full_tiles);
    let compact = p.for_region([144, 112, 240, 176]).unwrap();
    assert_eq!(compact.window, [1, 1, 1, 1]);
    let node = Pass {
        stage: Stage::Window,
        prepared: std::sync::Arc::new(Prepared::new(compact, area, controls).unwrap()),
    };
    let (region, _) = crate::graph::contract::check_allocation(
        gpu.executor(),
        "DirectionalBanding",
        &node,
        p.atlas_extent(),
        &[(&full_tiles, p.atlas_extent())],
        &[true],
    );
    let region = read(&gpu, region.buffer());
    let tile_floats = (p.tile[0] * p.tile[1] * 3) as usize;
    assert_eq!(&full[3 * tile_floats..4 * tile_floats], region);
}

#[test]
#[ignore = "gpu"]
fn negative_layers_vary_continuously_near_zero_with_added_bands() {
    let gpu = Context::test();
    let p = parameters();
    let area = [4, 4, 124, 92];
    let source: Vec<f32> = (0..96)
        .flat_map(|_| {
            (0..128).flat_map(|x| {
                let noise = 0.6 * (x as f32 * 0.18).sin() + 0.4 * (x as f32 * 0.07).cos();
                [-8. + noise, -8. - noise, -8. + noise]
            })
        })
        .collect();
    let input = gpu.upload("Signed calibrated layers", &source).unwrap();
    let render = |fine: f32, coarse: f32| -> Vec<f32> {
        let mut controls = controls();
        for band in &mut controls.rows.bands {
            band.strength = 0.;
        }
        for (band, strength) in controls.columns.bands.iter_mut().zip([fine, coarse]) {
            band.strength = strength;
        }
        read(
            &gpu,
            &apply(&gpu, &input, &Prepared::new(p, area, controls).unwrap()).unwrap(),
        )
    };
    let raw = render(0., 0.);
    let unit = render(1., 0.);
    let expected = reference_fine_axis(&raw, p, 0);
    assert_eq!(
        unit, expected,
        "unit-strength black floor differs from the reference fine pass"
    );
    let baseline = render(0., 0.5);
    let epsilon = render(0.0001, 0.5);
    let twice = render(0.0002, 0.5);
    let coarse_epsilon = render(0., 0.0001);
    let mut changed = false;
    for y in 16..80 {
        for x in 16..112 {
            for c in 0..3 {
                let index = ((y + 64) * 256 + x + 64) * 3 + c;
                changed |= (baseline[index] - raw[index]).abs() > 0.01;
                assert!(
                    baseline[index] < -5.,
                    "added bands introduced a black-floor jump"
                );
                assert!((epsilon[index] - baseline[index]).abs() < 0.002);
                // Coarse is remeasured after Fine, so the combined response need
                // not be linear. Tiny Fine changes must still have tiny effects.
                assert!((twice[index] - baseline[index]).abs() < 0.004);
                assert!((coarse_epsilon[index] - raw[index]).abs() < 0.001);
            }
        }
    }
    assert!(changed, "added bands did not exercise accepted corrections");
}

#[test]
#[ignore = "gpu"]
fn fine_extra_strength_scales_bands_without_amplifying_clipping() {
    let gpu = Context::test();
    let p = parameters();
    let render = |values: &[f32], columns: f32, rows: f32| {
        let input = gpu
            .upload("Fine strength clipping regression", values)
            .unwrap();
        let mut controls = controls();
        controls.columns.bands[0].strength = columns;
        controls.rows.bands[0].strength = rows;
        read(
            &gpu,
            &apply(
                &gpu,
                &input,
                &Prepared::new(p, [4, 4, 124, 92], controls).unwrap(),
            )
            .unwrap(),
        )
    };
    // With no band offset, stronger correction must not turn signed black
    // values positive or repeatedly lower values above the code ceiling.
    let flat: Vec<f32> = (0..128 * 96).flat_map(|_| [-2., -0.5, 40000.]).collect();
    for (columns, rows) in [(1., 0.), (2., 0.), (3., 0.), (0., 3.), (3., 1.), (1., 3.)] {
        let output = render(&flat, columns, rows);
        for y in 16..80 {
            for x in 16..112 {
                let index = ((y + 64) * 256 + x + 64) * 3;
                for (c, expected) in [0., 0., 32766.].into_iter().enumerate() {
                    assert!((output[index + c] - expected).abs() < 0.001);
                }
            }
        }
    }
    // In a positive unclipped field, extra strength still scales the measured
    // offset. This catches replacing the fix with a unit-strength cap.
    let banded: Vec<f32> = (0..96)
        .flat_map(|_| {
            (0..128).flat_map(|x| {
                let band = (x as f32 * 0.3).sin();
                [100. + band, 120. - band, 80. + band]
            })
        })
        .collect();
    let raw = render(&banded, 0., 0.);
    let unit = render(&banded, 1., 0.);
    let strong = render(&banded, 3., 0.);
    let mut changed = false;
    for y in 16..80 {
        for x in 16..112 {
            for c in 0..3 {
                let index = ((y + 64) * 256 + x + 64) * 3 + c;
                let offset = unit[index] - raw[index];
                changed |= offset.abs() > 0.01;
                assert!((strong[index] - raw[index] - 3. * offset).abs() < 0.0001);
            }
        }
    }
    assert!(changed, "the fixture must exercise a nonzero band estimate");
}

#[test]
fn inactive_band_reports_tile_alias_to_planner() {
    use crate::graph::{contract::RewriteSlots, Operation};
    let prepared =
        std::sync::Arc::new(Prepared::new(parameters(), [4, 4, 124, 92], controls()).unwrap());
    for axis in [Axis::Columns, Axis::Rows] {
        let stage = Stage::Correct(Band::Coarse, axis);
        assert_eq!(prepared.uniform(axis.index(), Band::Coarse).strength, 0.);
        let op = Operation::DirectionalBanding(Pass {
            stage,
            prepared: prepared.clone(),
        });
        assert_eq!(
            op.storage_alias(),
            Some(RewriteSlots {
                input: 0,
                output: 0
            })
        );
    }
}

#[test]
#[ignore = "gpu"]
fn directional_allocations_cover_each_stage_and_projection_request() {
    use crate::graph::contract::check_allocation;

    let gpu = Context::test();
    let p = parameters();
    let atlas = p.atlas_extent();
    let sensor = gpu.upload("Sensor", &vec![100_f32; 128 * 96 * 3]).unwrap();
    for strength in [0., 1.] {
        let mut c = controls();
        c.rows.bands[1].strength = strength;
        let prepared = std::sync::Arc::new(Prepared::new(p, [4, 4, 124, 92], c).unwrap());
        let pass = |stage| Pass {
            stage,
            prepared: prepared.clone(),
        };
        let check = |stage, inputs: &[(&ReadGuard, [u32; 2])], required: &[bool]| {
            check_allocation(
                gpu.executor(),
                "DirectionalBanding",
                &pass(stage),
                inputs[0].1,
                inputs,
                required,
            )
        };
        let (tiles, _) = check(Stage::Tiles, &[(&sensor, p.input_extent())], &[true]);
        for kind in [Band::Fine, Band::Coarse] {
            let (estimates, _) = check(
                Stage::Measure(kind, Axis::Rows),
                &[(tiles.buffer(), atlas)],
                &[true],
            );
            let grid = prepared.estimate_extent(kind, Axis::Rows);
            let inputs = [(tiles.buffer(), atlas), (estimates.buffer(), grid)];
            let correct = Stage::Correct(kind, Axis::Rows);
            if kind == Band::Fine {
                check(correct, &inputs, &[true]);
            } else {
                let (_, projection) = check(correct, &inputs, &[false, true]);
                if strength == 0. {
                    let before = gpu.executor().activity();
                    let forwarded = apply_stage(
                        &gpu,
                        tiles.buffer(),
                        Some(estimates.buffer()),
                        &prepared,
                        correct,
                    )
                    .unwrap();
                    let work = gpu.executor().activity().since(before);
                    assert!(forwarded.shares_storage(tiles.buffer()));
                    assert_eq!(
                        work.storage_bytes + work.upload_bytes + work.uniform_bytes,
                        0
                    );
                } else {
                    check(correct, &inputs, &[true, false]);
                    let (_, joint) = check(correct, &inputs, &[true, true]);
                    assert_eq!(
                        read(&gpu, projection.unwrap().buffer()),
                        read(&gpu, joint.unwrap().buffer())
                    );
                }
            }
        }
    }
}
