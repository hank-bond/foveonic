//! Checks geometric fitting weights and GPU patch banks, row+1 bias consumption, and immutable inputs.
use super::*;
use crate::gpu::shader::sensor::banding as shader;
use crate::gpu::{
    Binding::{Read, Write},
    Context,
};
use crate::graph::contract::check_allocation;
use crate::test_fixtures::{self, fixture};

fn metadata(w: usize, h: usize) -> Metadata {
    crate::nodes::sensor::areas::tests::metadata(
        [w, h],
        &[
            ("ActiveImageArea", [8., 8., (w - 9) as f64, (h - 9) as f64]),
            ("KeepImageArea", [0., 0., (w - 1) as f64, (h - 1) as f64]),
        ],
    )
}

fn layout(d: &Description) -> Layout<()> {
    let [w, h, ..] = d.params.source;
    d.layout(&mut Builder::kernel_test([w, h])).unwrap()
}

#[test]
fn geometric_weights_keep_basis_and_inverse_for_all_selected_polynomial_bases() {
    let mut f = fixture!("banding.json");
    for side in [31, 73, 151] {
        let (n, basis, inverse) = matrices(side, if side == 31 { 3 } else { 6 }).unwrap();
        let recorded = &mut f["matrices"][side.to_string()];
        if test_fixtures::updating() {
            recorded["coefficients"] = n.into();
            for (index, values) in recorded["basis"].as_object_mut().unwrap() {
                let i = index.parse::<usize>().unwrap() * n as usize;
                *values = serde_json::json!(&basis[i..i + n as usize]);
            }
            for (index, value) in recorded["inverse"].as_object_mut().unwrap() {
                *value = inverse[index.parse::<usize>().unwrap()].into();
            }
            continue;
        }
        assert_eq!(
            n,
            u32::try_from(recorded["coefficients"].as_u64().unwrap()).unwrap()
        );
        for (index, values) in recorded["basis"].as_object().unwrap() {
            let i = index.parse::<usize>().unwrap();
            for (k, value) in values.as_array().unwrap().iter().enumerate() {
                assert_eq!(basis[i * n as usize + k], value.as_f64().unwrap() as f32);
            }
        }
        for (index, value) in recorded["inverse"].as_object().unwrap() {
            let i = index.parse::<usize>().unwrap();
            assert!(
                (inverse[i] - value.as_f64().unwrap() as f32).abs() < 1e-9,
                "side {side} weight {i}: {} != {value}",
                inverse[i]
            );
        }
    }
    if test_fixtures::updating() {
        test_fixtures::update("banding.json", |recorded| {
            recorded["matrices"] = f["matrices"].take();
        });
    }
}
#[test]
fn bank_geometry_and_row_links_preserve_native_side_bank_and_column_order() {
    let d = describe(&metadata(1600, 640), [4.6, 2.2, 1.6]).unwrap();
    let layout = layout(&d);
    assert_eq!(layout.batches.len(), 3);
    let p = layout.materialize().unwrap();
    for rows in &layout.batches {
        let [first, count, side, _] = rows.batch.value;
        assert_eq!(p.patches[first as usize].storage[1], 0);
        let last = p.patches[(first + count - 1) as usize];
        assert_eq!(last.storage[1] + side * side, count * side * side);
    }
    assert_eq!(p.patches[0].geometry, [8, 8, 31, 3]);
    assert_eq!(p.patches[1].geometry, [39, 8, 31, 3]);
    assert_eq!(p.rows[0][1], 0);
    assert_eq!(p.rows[8][1], 0);
    assert!(p.rows[9][1] > 0);
    assert!(p.rows.iter().all(
        |range| p.links[range[0] as usize..(range[0] + range[1]) as usize]
            .windows(2)
            .all(|p| p[0] < p[1])
    ));
    assert!(describe(&metadata(1600, 640), [0., 1., 1.]).is_err());
    assert!(matrices(32, 3).is_err());
}

#[test]
fn reduced_rows_use_working_geometry_and_native_polynomial_support() {
    use crate::render::{Scale, WorkingGrid};
    let metadata = metadata(1600, 640);
    for divisor in [2, 4, 8, 16, 64, 1024] {
        let grid = WorkingGrid::new([1600, 640], Scale::new(divisor).unwrap(), 8)
            .unwrap()
            .with_halo(16)
            .unwrap();
        let description = describe(&metadata, [4.6, 2.2, 1.6])
            .unwrap()
            .on_grid(Some(grid));
        assert_eq!(description.params.source[..2], grid.extent);
        let layout = layout(&description);
        let prepared = layout.materialize().unwrap();
        assert_eq!(prepared.rows.len(), grid.extent[1] as usize);
        for patch in prepared.patches.iter() {
            let [x, y, side, coefficients] = patch.geometry;
            assert!(side >= 3 && side % 2 == 1);
            assert!(x + side <= grid.extent[0]);
            assert!(y + side < grid.extent[1]);
            assert!([3, 6].contains(&coefficients));
        }
        if divisor == 8 {
            assert_eq!(
                layout
                    .batches
                    .iter()
                    .map(|b| b.batch.value[2])
                    .collect::<Vec<_>>(),
                [5, 11, 19]
            );
        }
    }
}

#[test]
fn small_fitting_bases_reproduce_their_selected_polynomials() {
    for (side, coefficients) in [(5, 3), (11, 6), (19, 6)] {
        let (n, basis, inverse) = matrices(side, coefficients).unwrap();
        let count = (side * side) as usize;
        for row in 0..n as usize {
            for column in 0..n as usize {
                let actual: f64 = (0..count)
                    .map(|i| {
                        f64::from(inverse[row * count + i])
                            * f64::from(basis[i * n as usize + column])
                    })
                    .sum();
                let expected = f64::from(row == column);
                assert!(
                    (actual - expected).abs() < 1e-5,
                    "side {side}, {row}/{column}: {actual}"
                );
            }
        }
    }
}

#[test]
fn graph_identity_is_small_and_preserves_effective_geometry_and_gains() {
    let prepared = describe(&metadata(1600, 640), [4.6, 2.2, 1.6]).unwrap();
    let mut inventory = crate::recipe::RetainedBytes::default();
    prepared.key().account(&mut inventory);
    let once = inventory.payload_bytes();
    assert!(
        once < 1024,
        "a graph description must not retain fitting tables"
    );
    prepared.key().account(&mut inventory);
    assert!(
        inventory.payload_bytes() - once < 128,
        "another output must not copy the geometry"
    );
    assert_eq!(
        prepared.key(),
        describe(&metadata(1600, 640), [4.6, 2.2, 1.6])
            .unwrap()
            .key()
    );
    let changed = describe(&metadata(1600, 640), [4.5, 2.2, 1.6]).unwrap();
    assert_ne!(prepared.key(), changed.key());
    assert_ne!(
        prepared.key(),
        describe(&metadata(1600, 648), [4.6, 2.2, 1.6])
            .unwrap()
            .key()
    );
}
#[test]
#[ignore = "gpu"]
fn gpu_row_patch_banks_keep_biases_counts_and_bounds() {
    let f = fixture!("banding.json");
    let w = f["width"].as_u64().unwrap() as usize;
    let h = f["height"].as_u64().unwrap() as usize;
    let mut state = f["seed"].as_u64().unwrap() as u32;
    let mut source = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                source.push(
                    800. + c as f32 * 100.
                        + x as f32 / 512.
                        + y as f32 / 1024.
                        + (state >> 24) as f32 / 64.
                        + (((y * (c + 1)) % 7) as f32 - 3.) / 16.,
                );
            }
        }
    }
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let device = gpu.executor();
    let _scope = device.reuse_scope();
    let gains = [4.6, 2.2, 1.6];
    {
        let samples = source;
        let input = gpu.upload("Immutable row-banding input", &samples).unwrap();
        let p = describe(&metadata(w, h), gains).unwrap();
        let (image, offsets) = run(&gpu, &input, &p);
        let bytes = gpu.readback(offsets.buffer()).unwrap();
        let actual = bytemuck::cast_slice::<u8, [f32; 4]>(&bytes);
        if test_fixtures::updating() {
            return test_fixtures::update("banding.json", |f| {
                f["rows"] = serde_json::json!(actual);
            });
        }
        let image_bytes = gpu.readback(image.unwrap().buffer()).unwrap();
        // Both fitting planes above the recycling threshold must tolerate old data.
        device.drop_spare();
        let plan = layout(&p);
        let sizes = [3 * plan.residual_samples, 4 * plan.params.source[3]];
        let dirty = sizes.map(|len| {
            gpu.upload("Dirty fitting plane", &vec![f32::NAN; len as usize])
                .unwrap()
        });
        drop(dirty);
        let before = device.activity();
        let (_, recycled) = check_allocation(
            device,
            "Banding",
            &p,
            [w as u32, h as u32],
            &[(&input, [w as u32, h as u32])],
            &[false, true],
        );
        let work = device.activity().since(before);
        assert_eq!(work.reused_bytes, u64::from(sizes.iter().sum::<u32>()) * 4);
        assert_eq!(work.submissions, work.dispatches);
        assert_eq!(gpu.readback(recycled.buffer()).unwrap(), bytes);

        // Recorded per-row biases and contribution counts.
        let rows = f["rows"].as_array().unwrap();
        assert_eq!(rows.len(), h);
        let expected: Vec<[f32; 3]> = rows
            .iter()
            .map(|row| std::array::from_fn(|c| row[c].as_f64().unwrap() as f32))
            .collect();
        for (y, row) in rows.iter().enumerate() {
            assert_eq!(
                actual[y][3],
                row[3].as_f64().unwrap() as f32,
                "row {y} contributions"
            );
            for c in 0..3 {
                assert!(
                    (actual[y][c] - expected[y][c]).abs() < 0.004,
                    "row {y} channel {c}: {} != {}",
                    actual[y][c],
                    expected[y][c]
                );
            }
        }
        let corrected = bytemuck::cast_slice::<u8, f32>(&image_bytes);
        for y in 0..h {
            for x in [0, 7, 8, 31, w - 17, w - 16, w - 9, w - 1] {
                let pixel = (y * w + x) * 3;
                for (c, &sample) in samples[pixel..pixel + 3].iter().enumerate() {
                    let i = pixel + c;
                    let bias = if y < h - 16 && x >= 8 && x < w - 16 {
                        expected[y + 1][c]
                    } else {
                        0.
                    };
                    assert!(
                        (corrected[i] - (sample - bias)).abs() < 0.004,
                        "image ({x},{y}) channel {c}"
                    );
                }
            }
        }
        assert!(
            gpu.readback(&input).unwrap() == bytemuck::cast_slice::<f32, u8>(&samples),
            "row estimation mutated its source"
        );
    }
}

#[test]
#[ignore = "gpu"]
fn parallel_patch_statistics_keep_bright_dark_and_correlated_rejection_decisions() {
    let gpu = Context::test();
    for side in [31_u32, 73, 151] {
        for level in [500_f32, 700.] {
            for correlation in [0_f32, 0.059, 0.061, 0.099, 0.101, 0.8, 1.] {
                let count = (side * side) as usize;
                let samples: Vec<[f32; 3]> = (0..count)
                    .map(|q| {
                        let red = if q & 1 == 0 { -1. } else { 1. };
                        let independent = if q & 2 == 0 { -1. } else { 1. };
                        let blue = if q & 4 == 0 { -1. } else { 1. };
                        [
                            red,
                            correlation * red
                                + (1. - correlation * correlation).sqrt() * independent,
                            blue,
                        ]
                    })
                    .collect();
                // Independent Float64 statistics are an oracle for the decision,
                // rather than reproducing the shader's compensated lane merges.
                let mean: [f64; 3] = std::array::from_fn(|c| {
                    samples.iter().map(|p| f64::from(p[c])).sum::<f64>() / count as f64
                });
                let mut variance = [0_f64; 3];
                let mut covariance = [0_f64; 3];
                for sample in &samples {
                    let d: [f64; 3] = std::array::from_fn(|c| f64::from(sample[c]) - mean[c]);
                    for c in 0..3 {
                        variance[c] += d[c] * d[c];
                    }
                    covariance[0] += d[0] * d[1];
                    covariance[1] += d[0] * d[2];
                    covariance[2] += d[2] * d[1];
                }
                let maximum = [(0, 1), (0, 2), (2, 1)]
                    .into_iter()
                    .enumerate()
                    .map(|(c, (a, b))| covariance[c].abs() / (variance[a] * variance[b]).sqrt())
                    .fold(0_f64, f64::max);
                let expected = u32::from(maximum < if level > 600. { 0.1 } else { 0.06 });
                let pixels = gpu
                    .upload("Patch brightness", &vec![[level; 3]; count])
                    .unwrap();
                let residuals = gpu.upload("Independent patch residuals", &samples).unwrap();
                let patches = gpu
                    .upload(
                        "One statistics patch",
                        &[Patch {
                            geometry: [0, 0, side, 6],
                            storage: [0; 4],
                        }],
                    )
                    .unwrap();
                let params = gpu
                    .uniform(&Params {
                        source: [side, side, 1, 0],
                        area: [0; 4],
                        values: [0.; 4],
                        gains: [1.; 4],
                        output_bounds: [0, 0, side, side],
                    })
                    .unwrap();
                let batch = gpu.uniform(&[0_u32, 1, side, 6]).unwrap();
                let mut accepted = gpu.storage("Patch rejection result", 4).unwrap();
                gpu.dispatch(
                    shader::QUALITY,
                    &mut [
                        (0, Read(&pixels)),
                        (1, Read(&patches)),
                        (2, Read(&params)),
                        (5, Read(&residuals)),
                        (6, Write(accepted.write())),
                        (8, Read(&batch)),
                    ],
                    [1, 1],
                );
                let bytes = gpu.readback(&accepted).unwrap();
                assert_eq!(
                    u32::from_le_bytes(bytes[..4].try_into().unwrap()),
                    expected,
                    "side={side} level={level} correlation={correlation}"
                );
            }
        }
    }
}

#[test]
fn regional_patch_selection_keeps_physical_phase_and_rejects_invalid_storage() {
    let description = describe(&metadata(1600, 640), [4.6, 2.2, 1.6]).unwrap();
    let whole = layout(&description).materialize().unwrap();
    let region = [347, 211, 903, 329];
    let selected = description.for_region(region).unwrap();
    assert_ne!(
        selected.key(),
        describe(&metadata(1600, 640), [4.6, 2.2, 1.6])
            .unwrap()
            .key()
    );
    let local = layout(&selected).materialize().unwrap();
    assert!(local.patches.len() < whole.patches.len());
    for patch in local.patches.iter() {
        assert!(whole.patches.iter().any(|p| p.geometry == patch.geometry));
        let [_, y, side, _] = patch.geometry;
        assert!(y < region[3] && y + side > region[1]);
    }
    for bad in [[1, 1, 1, 5], [0, 0, 1601, 640], [0, 0, 5, 641]] {
        assert!(describe(&metadata(1600, 640), [4.6, 2.2, 1.6])
            .unwrap()
            .for_region(bad)
            .is_err());
    }
}

#[test]
#[ignore = "gpu"]
fn regional_row_correction_matches_whole_at_edges_banks_and_reduced_grids() {
    use crate::render::{Scale, WorkingGrid};
    let gpu = Context::test();
    let metadata = metadata(1600, 640);
    for divisor in [1, 2, 8] {
        let grid = WorkingGrid::new([1600, 640], Scale::new(divisor).unwrap(), 8)
            .unwrap()
            .with_halo(16)
            .unwrap();
        let [w, h] = grid.extent;
        let values: Vec<_> = (0..w * h * 3)
            .map(|i| {
                let y = i / (w * 3);
                800. + (i % 3) as f32 * 100. + (i % 53) as f32 / 64. + ((y * 3) % 7) as f32 / 16.
            })
            .collect();
        let input = gpu.upload("Regional row input", &values).unwrap();
        let description = describe(&metadata, [4.6, 2.2, 1.6])
            .unwrap()
            .on_grid(Some(grid));
        let (image, offsets) = run(&gpu, &input, &description);
        let whole_pixels = gpu.readback(image.unwrap().buffer()).unwrap();
        let whole_rows = gpu.readback(offsets.buffer()).unwrap();
        for bounds in [
            [0, 0, w / 3, h / 3],
            [w / 3, h / 3, w * 2 / 3, h * 2 / 3],
            [w * 2 / 3, h * 2 / 3, w, h],
            [0, 0, w, h],
        ] {
            let prepared = description.clone().for_region(bounds).unwrap();
            let (image, offsets) = run(&gpu, &input, &prepared);
            let pixels = gpu.readback(image.unwrap().buffer()).unwrap();
            let rows = gpu.readback(offsets.buffer()).unwrap();
            let [l, t, r, b] = bounds;
            assert_eq!(pixels.len(), ((r - l) * (b - t) * 12) as usize);
            for y in t..b {
                let start = ((y * w + l) * 12) as usize;
                let local_start = ((y - t) * (r - l) * 12) as usize;
                assert_eq!(
                    &pixels[local_start..local_start + ((r - l) * 12) as usize],
                    &whole_pixels[start..start + ((r - l) * 12) as usize],
                    "scale {divisor}, bounds {bounds:?}, row {y}"
                );
                if y + 1 < h {
                    assert_eq!(
                        &rows[((y + 1) * 16) as usize..((y + 2) * 16) as usize],
                        &whole_rows[((y + 1) * 16) as usize..((y + 2) * 16) as usize]
                    );
                }
            }
        }
    }
}

fn run(
    gpu: &crate::gpu::Context,
    input: &crate::gpu::ReadGuard,
    d: &Description,
) -> <Description as PreparedNode>::Output {
    let [w, h, ..] = d.params.source;
    check_allocation(
        gpu.executor(),
        "Banding",
        d,
        [w, h],
        &[(input, [w, h])],
        &[true, d.compact_bounds().is_none()],
    )
}

#[test]
#[ignore = "gpu"]
fn row_fitting_sizes_active_batches_and_skips_application_for_rows_alone() {
    let gpu = Context::test();
    for (w, h, fitting_dispatches) in [(32, 24, 0), (64, 96, 5), (96, 112, 8), (192, 224, 11)] {
        let d = describe(&metadata(w, h), [1.; 3]).unwrap();
        let extent = [w as u32, h as u32];
        let source: Vec<_> = (0..w * h * 3).map(|i| 800. + (i % 107) as f32).collect();
        let input = gpu.upload("Row fitting input", &source).unwrap();
        let check = |required: [bool; 2]| {
            let before = gpu.executor().activity();
            let (image, rows) = check_allocation(
                gpu.executor(),
                "Banding",
                &d,
                extent,
                &[(&input, extent)],
                &required,
            );
            let apply = required[0] && fitting_dispatches != 0;
            assert_eq!(
                gpu.executor().activity().since(before).dispatches,
                fitting_dispatches + u64::from(apply)
            );
            (
                image.map(|pixels| gpu.readback(pixels.buffer()).unwrap()),
                gpu.readback(rows.buffer()).unwrap(),
            )
        };
        let (image, rows) = check([true, true]);
        let image = image.unwrap();
        assert_eq!(image.len(), w * h * 12);
        assert_eq!(rows.len(), h * 16);
        let (image_only, _) = check([true, false]);
        let (no_image, rows_only) = check([false, true]);
        assert_eq!(image_only.unwrap(), image);
        assert!(no_image.is_none());
        assert_eq!(rows_only, rows);
    }
}

#[test]
#[ignore = "gpu"]
fn grid_without_fitting_patches_preserves_samples_and_checks_source_shape() {
    let ctx = Context::test();
    let gpu = ctx.executor();
    let d = describe(&metadata(32, 24), [1.; 3]).unwrap();
    assert!(layout(&d).batches.is_empty());
    let samples = (0..32 * 24 * 3).map(|i| i as f32).collect::<Vec<_>>();
    let input = ctx.upload("tiny", &samples).unwrap();
    let invoke = |d: &Description, extent| {
        crate::graph::contract::run_for_test(
            gpu,
            "Banding",
            d,
            extent,
            &[&input],
            &mut crate::profile::Profile::default(),
        )
    };
    let (image, rows) = invoke(&d, [32, 24]).unwrap();
    assert_eq!(
        ctx.readback(image.unwrap().buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&samples)
    );
    assert_eq!(ctx.readback(rows.buffer()).unwrap(), vec![0; 24 * 16]);
    let crop = d.clone().for_region([2, 3, 12, 9]).unwrap();
    let (region, rows) = run(&ctx, &input, &crop);
    assert_eq!(ctx.readback(rows.buffer()).unwrap(), vec![0; 24 * 16]);
    let valid = ctx.readback(region.unwrap().buffer()).unwrap();
    let expected: Vec<_> = (3..9)
        .flat_map(|y| samples[(y * 32 + 2) * 3..(y * 32 + 12) * 3].iter().copied())
        .collect();
    assert_eq!(valid, bytemuck::cast_slice::<f32, u8>(&expected));
    assert!(invoke(&crop, [24, 32]).is_err());
}
