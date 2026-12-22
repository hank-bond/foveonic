//! Checks source highlight controls, directional reconstruction and green masks.
use super::*;
use crate::gpu::Binding::{Read, Write};
use crate::gpu::{Context, ReadGuard};
use crate::graph::contract::check_allocation;

fn pooled(
    gpu: &Context,
    input: &ReadGuard,
    prepared: &Prepared,
    grid: crate::nodes::sensor::pool::Prepared,
) -> Image<Clipping> {
    check_allocation(
        gpu.executor(),
        "HighlightEvidence",
        &prepared.evidence(grid).unwrap(),
        grid.extent(),
        &[(input, grid.extent())],
        &[true],
    )
}

use crate::gpu::shader::sensor::{
    highlight_evidence as evidence, highlight_restoration as restoration,
};
use crate::nodes::sensor::byte_mask;
use crate::profile::Profile;
use crate::render::Scale;
#[test]
fn singular_source_inverse_is_rejected() {
    assert!(reference_inverse([0.; 9]).is_err());
}

#[test]
#[ignore = "gpu"]
fn directional_recovery_combines_both_axes() {
    let gpu = Context::test();
    let prepared = Prepared::new(
        [7, 5],
        [1, 1, 6, 4],
        1.,
        [1.; 3],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
    )
    .unwrap();
    // Equal sums isolate interpolation from brightness matching. Only the
    // clipped center is below the low-camera threshold in any channel.
    let mut pixels = [[6000_f32; 3]; 35];
    let center = 2 * 7 + 3;
    pixels[center] = [14000., 2000., 2000.];
    pixels[center - 1] = [5000., 5000., 8000.];
    pixels[center + 1] = [5000., 7000., 6000.];
    pixels[center - 7] = [8000., 5000., 5000.];
    pixels[center + 7] = [6000., 7000., 5000.];
    let input = gpu.upload("Crossed anchors", &pixels).unwrap();
    let output = apply(&gpu, &input, None, &prepared).unwrap();
    let bytes = gpu.readback(output.rgb.buffer()).unwrap();
    let actual: &[[f32; 3]] = bytemuck::cast_slice(&bytes);
    let recovered = ((5000_f32.powi(2) + 7000_f32.powi(2)) * 0.5).sqrt();
    pixels[center] = [recovered, 6000., recovered];
    for (pixel, expected) in actual.iter().zip(pixels) {
        for (value, target) in pixel.iter().zip(expected) {
            assert!((value - target).abs() < 0.002, "{pixel:?} != {expected:?}");
        }
    }
}

#[test]
#[ignore = "gpu"]
fn full_quattro_extreme_evidence_keeps_original_peaks_and_halo() {
    let gpu = Context::test();
    let extent = [2944, 1836];
    let source: Vec<f32> = (0..extent[1])
        .flat_map(|y| {
            let value = if y < extent[1] / 2 { 1000. } else { 3000. };
            std::iter::repeat_n(value, extent[0] as usize * 3)
        })
        .collect();
    let input = gpu
        .upload("Extreme highlight evidence source", &source)
        .unwrap();
    let prepared = Prepared::new(
        extent,
        [1, 1, extent[0] - 1, extent[1] - 1],
        1.,
        [1.; 3],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
    )
    .unwrap();
    let grid = crate::nodes::sensor::pool::Prepared::new(
        extent,
        1 << 31,
        Scale::new(1 << 31).unwrap(),
        crate::nodes::sensor::pool::Signal::Rgb,
    )
    .unwrap()
    .with_extent([136, 136])
    .unwrap()
    .with_origin([64, 64]);
    let output = pooled(&gpu, &input, &prepared, grid);
    let bytes = gpu.readback(output.buffer()).unwrap();
    let values: &[[f32; 8]] = bytemuck::cast_slice(&bytes);
    for value in values {
        assert_eq!(&value[..4], &[3000., 3000., 3000., 0.]);
        // The independently normalized means cancel to zero within eight
        // float32 ULPs at the fixture's 2000-code mean.
        assert!(
            value[4..7].iter().all(|v| v.abs() <= 0.000_976_562_5),
            "{value:?}"
        );
        assert_eq!(value[7], 0.);
        assert_eq!(value.map(f32::to_bits), values[0].map(f32::to_bits));
    }
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&source)
    );
}

#[test]
#[ignore = "gpu"]
fn large_evidence_cells_match_ordered_single_pass_with_partial_edges() {
    use crate::nodes::sensor::pool::{Prepared as Grid, Signal};
    let gpu = Context::test();
    let extent = [517_u32, 519_u32];
    let mut source = [1000_f32, 2000., 3000.].repeat((extent[0] * extent[1]) as usize);
    for [x, y] in [[200, 200], [516, 518]] {
        let index = ((y * extent[0] + x) * 3) as usize;
        source[index..index + 3].fill(14100.);
    }
    let input = gpu.upload("Large evidence partial cells", &source).unwrap();
    let prepared = Prepared::new(
        extent,
        [1, 1, extent[0] - 1, extent[1] - 1],
        1.,
        [1., 1., 2.],
        [2., 0., 0., 0., 2., 0., 0., 0., 2.],
    )
    .unwrap();
    for divisor in [256, 512] {
        let base = Grid::new(extent, divisor, Scale::new(divisor).unwrap(), Signal::Rgb).unwrap();
        let logical = base.logical_extent();
        let grid = base
            .with_extent(logical.map(|side| side + 6))
            .unwrap()
            .with_origin([3, 3]);
        let before = gpu.executor().activity();
        let actual = pooled(&gpu, &input, &prepared, grid);
        assert_eq!(
            gpu.executor().activity().since(before).dispatches,
            if divisor == 256 { 1 } else { 2 }
        );

        // Run the original ordered cell shader directly as an independent path
        // for the same boundary-spanning, partially covered cells.
        let [w, h] = grid.output_extent();
        let mut expected = gpu
            .storage("Single-pass evidence", u64::from(w) * u64::from(h) * 32)
            .unwrap();
        let params = gpu.uniform(&prepared.params).unwrap();
        let matrix = gpu
            .upload("Single-pass matrices", &prepared.matrix)
            .unwrap();
        let uniform = gpu.uniform(&grid).unwrap();
        gpu.dispatch(
            evidence::HIGHLIGHT_EVIDENCE,
            &mut [
                (0, Read(&input)),
                (1, Read(&params)),
                (2, Read(&matrix)),
                (4, Write(expected.write())),
                (9, Read(&uniform)),
            ],
            [logical[0].div_ceil(8), logical[1].div_ceil(8)],
        );
        let actual = gpu.readback(actual.buffer()).unwrap();
        let expected = gpu.readback(&expected).unwrap();
        assert_eq!(actual, expected, "divisor {divisor}");
        let values: &[[f32; 8]] = bytemuck::cast_slice(&actual);
        assert!(
            values.iter().any(|v| v[3] > 0.),
            "fixture must include detector coverage"
        );
        assert!(
            values.iter().any(|v| v[4..7].iter().any(|v| *v != 0.)),
            "fixture must include highlight correction"
        );
    }
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&source)
    );
}

#[test]
#[ignore = "gpu"]
fn repaired_speckles_do_not_regain_original_highlight_damage() {
    let gpu = Context::test();
    let grid = crate::render::WorkingGrid::new([64, 64], Scale::new(4).unwrap(), 8)
        .unwrap()
        .with_halo(4)
        .unwrap();
    let [w, h] = grid.extent;
    let center = (h / 2 * w + w / 2) as usize;
    let repaired = vec![1000_f32; (w * h * 3) as usize];
    let mut before = repaired.clone();
    before[center * 3..center * 3 + 3].fill(6000.);
    let mut evidence = vec![[0_f32; 8]; (w * h) as usize];
    evidence[center] = [60000., 60000., 60000., 1., -5000., -5000., -5000., 255.];
    let input = gpu.upload("Repaired bright defect", &repaired).unwrap();
    let original = gpu.upload("Before speckle repair", &before).unwrap();
    let controls = gpu.upload("Original defect evidence", &evidence).unwrap();
    for mode in [DIRECTIONAL_ONLY, CHANNEL_EXTENSION, CHANNEL_LIMITS_ONLY] {
        let mut prepared = Prepared::new(
            [64, 64],
            [1, 1, 63, 63],
            1.,
            [1.; 3],
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        )
        .unwrap();
        if mode != DIRECTIONAL_ONLY {
            prepared = prepared
                .with_channel_limits([14000.; 3], 13000., mode == CHANNEL_EXTENSION)
                .unwrap();
        }
        let prepared = prepared.on_grid(grid).unwrap();
        let output = apply(
            &gpu,
            &input,
            Some(EvidenceInput {
                controls: &controls,
                unfiltered: &original,
            }),
            &prepared,
        )
        .unwrap();
        let bytes = gpu.readback(output.rgb.buffer()).unwrap();
        assert_eq!(
            bytemuck::cast_slice::<u8, f32>(&bytes),
            repaired,
            "mode{mode}"
        );
        let bytes = gpu.readback(output.mask.buffer()).unwrap();
        assert_eq!(bytes.len() as u64, byte_mask::bytes([w, h]));
        assert!(bytes.iter().all(|v| *v == 0));
    }
}

#[test]
#[ignore = "gpu"]
fn pooled_detector_coverage_matches_native_classification() {
    let gpu = Context::test();
    let extent = [33, 25];
    let cells = extent[0] * extent[1];
    let values: Vec<f32> = (0..cells * 3)
        .map(|i| ((i * 197 + 31) % 17000) as f32)
        .collect();
    let input = gpu
        .upload("Native clipping boundary fixture", &values)
        .unwrap();
    let prepared = Prepared::new(
        extent,
        [1, 1, 32, 24],
        1.,
        [1., 1., 2.],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
    )
    .unwrap();
    let params = gpu.uniform(&prepared.params).unwrap();
    let matrix = gpu
        .upload("Native detector matrices", &prepared.matrix)
        .unwrap();
    let mut work = gpu
        .storage(
            "Native detector work",
            u64::from(cells) * size_of::<[f32; WORK_FLOATS_PER_PIXEL]>() as u64,
        )
        .unwrap();
    let mut mask = gpu
        .storage("Native green detection", byte_mask::bytes(extent))
        .unwrap();
    gpu.dispatch(
        restoration::HIGHLIGHT_PREPARE,
        &mut [
            (0, Read(&input)),
            (1, Read(&params)),
            (2, Read(&matrix)),
            (3, Write(work.write())),
            (5, Write(mask.write())),
            (8, Read(&input)),
            (10, Read(&input)),
        ],
        [extent[0].div_ceil(8), extent[1].div_ceil(8)],
    );
    gpu.dispatch(
        restoration::HIGHLIGHT_CLASSIFY,
        &mut [
            (0, Read(&input)),
            (1, Read(&params)),
            (3, Write(work.write())),
            (8, Read(&input)),
            (10, Read(&input)),
        ],
        [extent[0].div_ceil(8), extent[1].div_ceil(8)],
    );
    let bytes = gpu.readback(&work).unwrap();
    let work: &[f32] = bytemuck::cast_slice(&bytes);
    let mask = byte_mask::unpack(&gpu.readback(&mask).unwrap(), extent);
    assert!(mask.iter().any(|v| *v != 0), "the fixture detects green");
    for divisor in [2, 4, 8, 64] {
        let logical = extent.map(|v| v.div_ceil(divisor));
        let output_extent = logical.map(|v| v.div_ceil(8) * 8);
        let grid = crate::nodes::sensor::pool::Prepared::new(
            extent,
            divisor,
            Scale::new(divisor).unwrap(),
            crate::nodes::sensor::pool::Signal::Rgb,
        )
        .unwrap()
        .with_extent(output_extent)
        .unwrap();
        let output = pooled(&gpu, &input, &prepared, grid);
        let bytes = gpu.readback(output.buffer()).unwrap();
        let actual: &[[f32; 8]] = bytemuck::cast_slice(&bytes);
        for y in 0..output_extent[1] {
            for x in 0..output_extent[0] {
                let first = [
                    x.min(logical[0] - 1) * divisor,
                    y.min(logical[1] - 1) * divisor,
                ];
                let end = [
                    (first[0] + divisor).min(extent[0]),
                    (first[1] + divisor).min(extent[1]),
                ];
                let mut total = 0.;
                let mut green = 0;
                for yy in first[1]..end[1] {
                    for xx in first[0]..end[0] {
                        let i = (yy * extent[0] + xx) as usize;
                        total += work[cells as usize * 6 + i];
                        green = green.max(mask[i]);
                    }
                }
                let expected = total / ((end[0] - first[0]) * (end[1] - first[1])) as f32;
                let value = actual[(y * output_extent[0] + x) as usize];
                assert!(
                    (value[3] - expected).abs() < 1e-6,
                    "divisor{divisor} cell{x},{y}: {} vs {expected}",
                    value[3]
                );
                assert_eq!(value[7], green as f32);
            }
        }
    }
}

#[test]
fn evidence_rejects_grid_origins_outside_output() {
    use crate::nodes::sensor::pool::{Prepared as Grid, Signal};
    let extent = [17, 13];
    let prepared = Prepared::new(
        extent,
        [1, 1, 16, 12],
        1.,
        [1., 1., 2.],
        [2., 0., 0., 0., 2., 0., 0., 0., 2.],
    )
    .unwrap();
    let grid = Grid::new(extent, 4, Scale::new(4).unwrap(), Signal::Rgb).unwrap();
    assert!(prepared.evidence(grid).is_ok());
    assert!(prepared.evidence(grid.with_origin([1, 0])).is_err());
    assert!(prepared.evidence(grid.with_origin([0, u32::MAX])).is_err());
}

#[test]
#[ignore = "gpu"]
fn pooled_evidence_preserves_partial_cell_peaks_and_native_control_coverage() {
    let gpu = Context::test();
    let extent = [17, 13];
    let mut pixels = [1000_f32, 2000., 3000.].repeat((extent[0] * extent[1]) as usize);
    pixels[..3].fill(14100.);
    let last = pixels.len() - 3;
    pixels[last..].fill(14100.);
    let input = gpu
        .upload("Mixed native highlight coverage", &pixels)
        .unwrap();
    let prepared = Prepared::new(
        extent,
        [1, 1, 16, 12],
        1.,
        [1., 1., 2.],
        [2., 0., 0., 0., 2., 0., 0., 0., 2.],
    )
    .unwrap();
    for divisor in [4, 16, 64] {
        let logical = extent.map(|v| v.div_ceil(divisor));
        let out = logical.map(|v| (v + 6).div_ceil(8) * 8);
        let grid = crate::nodes::sensor::pool::Prepared::new(
            extent,
            divisor,
            Scale::new(divisor).unwrap(),
            crate::nodes::sensor::pool::Signal::Rgb,
        )
        .unwrap()
        .with_extent(out)
        .unwrap()
        .with_origin([3; 2]);
        let output = pooled(&gpu, &input, &prepared, grid);
        let bytes = gpu.readback(output.buffer()).unwrap();
        let actual: &[[f32; 8]] = bytemuck::cast_slice(&bytes);
        for y in 0..out[1] {
            for x in 0..out[0] {
                let cell = [
                    x.saturating_sub(3).min(logical[0] - 1),
                    y.saturating_sub(3).min(logical[1] - 1),
                ];
                let first = cell.map(|v| v * divisor);
                let end = [
                    (first[0] + divisor).min(extent[0]),
                    (first[1] + divisor).min(extent[1]),
                ];
                let count = (end[0] - first[0]) * (end[1] - first[1]);
                let hot = u32::from(first == [0, 0]) + u32::from(end == extent);
                let peak = if hot > 0 {
                    [14100.; 3]
                } else {
                    [1000., 2000., 3000.]
                };
                let value = actual[(y * out[0] + x) as usize];
                assert_eq!(&value[..3], &peak);
                let marked = [[1, 1], [15, 11]]
                    .into_iter()
                    .filter(|point| {
                        point[0] >= first[0]
                            && point[0] < end[0]
                            && point[1] >= first[1]
                            && point[1] < end[1]
                    })
                    .count();
                assert!(
                    (value[3] - marked as f32 / count as f32).abs() < 1e-6,
                    "cell{x},{y}: {value:?}"
                );
                for c in 0..3 {
                    let base = [1000_f64, 2000., 3000.][c];
                    let mean = (f64::from(count - hot) * base + f64::from(hot) * 14100.)
                        / f64::from(count);
                    let corrected =
                        (f64::from(count - hot) * base + f64::from(hot) * 7000.) / f64::from(count);
                    let expected = (corrected - mean.min(14000.)) * [1., 1., 2.][c];
                    assert!(
                        (f64::from(value[c + 4]) - expected).abs() < 0.005,
                        "cell{x},{y} channel{c}: {value:?} expected {expected}"
                    );
                }
            }
        }
    }
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&pixels)
    );
}

#[test]
#[ignore = "gpu"]
fn reduced_recovery_uses_original_clipping_below_the_averaged_threshold() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let grid = crate::render::WorkingGrid::new([64, 64], Scale::new(4).unwrap(), 8)
        .unwrap()
        .with_halo(4)
        .unwrap();
    let prepared = Prepared::new(
        [64, 64],
        [1, 1, 63, 63],
        1.,
        [1.; 3],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
    )
    .unwrap()
    .with_channel_limits([14000.; 3], 13000., true)
    .unwrap()
    .on_grid(grid)
    .unwrap();
    let [w, h] = grid.extent;
    let numerical = [1000_f32, 2000., 3000.].repeat((w * h) as usize);
    let mut evidence: Vec<[f32; 8]> = numerical
        .as_chunks::<3>()
        .0
        .iter()
        .map(|v| [v[0], v[1], v[2], 0., 0., 0., 0., 0.])
        .collect();
    let center = (h / 2 * w + w / 2) as usize;
    evidence[center][2] = 14000.;
    let input = gpu
        .upload("Pooled healthy and clipped means", &numerical)
        .unwrap();
    let peaks = gpu.upload("Original channel peaks", &evidence).unwrap();
    let output = apply(
        &gpu,
        &input,
        Some(EvidenceInput {
            controls: &peaks,
            unfiltered: &input,
        }),
        &prepared,
    )
    .unwrap();
    let flags = byte_mask::unpack(
        &gpu.readback(output.recovery_mask.unwrap().buffer())
            .unwrap(),
        [w, h],
    );
    assert_eq!(
        flags[center], 4,
        "the average must not erase original blue clipping"
    );
    assert!(flags
        .iter()
        .enumerate()
        .all(|(i, flags)| i == center || *flags == 0));
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&numerical)
    );
    assert_eq!(
        gpu.readback(&peaks).unwrap(),
        bytemuck::cast_slice::<[f32; 8], u8>(&evidence)
    );
    let bytes = gpu.readback(output.rgb.buffer()).unwrap();
    assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
        .iter()
        .all(|v| v.is_finite()));
}

#[test]
#[ignore = "gpu"]
fn partial_color_cells_keep_edge_recovery_and_original_samples() {
    let gpu = Context::test();
    for [width, height] in [[35, 33], [50, 35]] {
        let mut source = [1000_f32, 2000., 3000.].repeat(width * height);
        for y in 0..height {
            source[(y * width + width - 1) * 3 + 2] = 14000.;
        }
        let input = gpu
            .upload("Partial-cell highlight fixture", &source)
            .unwrap();
        let prepared = Prepared::new(
            [width as u32, height as u32],
            [1, 1, width as u32 - 1, height as u32 - 1],
            1.,
            [1.; 3],
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        )
        .unwrap()
        .with_channel_limits([14000.; 3], 13000., true)
        .unwrap();
        let output = apply(&gpu, &input, None, &prepared).unwrap();
        let masks = byte_mask::unpack(
            &gpu.readback(output.recovery_mask.unwrap().buffer())
                .unwrap(),
            [width as u32, height as u32],
        );
        for y in 0..height {
            for x in 0..width {
                assert_eq!(masks[y * width + x], if x == width - 1 { 4 } else { 0 });
            }
        }
        let bytes = gpu.readback(output.rgb.buffer()).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
            .iter()
            .all(|v| v.is_finite()));
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&source)
        );
    }
}

struct EvidenceInput<'a> {
    controls: &'a ReadGuard,
    unfiltered: &'a ReadGuard,
}
fn apply(
    gpu: &Context,
    input: &ReadGuard,
    evidence: Option<EvidenceInput<'_>>,
    prepared: &Prepared,
) -> Result<Output> {
    use crate::graph::contract::{ordered_inputs, run_for_test};
    let ports = prepared.handles();
    let inputs = if let Some(evidence) = evidence {
        let clipping = ports.clipping.unwrap();
        ordered_inputs([
            ports.input.from(input),
            clipping.controls.from(evidence.controls),
            clipping.unfiltered.from(evidence.unfiltered),
        ])?
        .to_vec()
    } else {
        vec![input]
    };
    run_for_test(
        gpu.executor(),
        "HighlightRestoration",
        prepared,
        prepared.extent(),
        &inputs,
        &mut Profile::default(),
    )
}

#[test]
#[ignore = "gpu"]
fn restoration_counts_all_destinations_for_each_request() {
    use crate::graph::RenderNode;

    let gpu = Context::test();
    let extent = [35, 33];
    let input = gpu
        .upload("Clipped channels", &[[1000_f32, 15000., 3000.]; 35 * 33])
        .unwrap();
    let directional = Prepared::new(
        extent,
        [1, 1, 34, 32],
        1.,
        [1.; 3],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
    )
    .unwrap();
    for node in [
        directional.clone(),
        directional
            .clone()
            .with_channel_limits([14000.; 3], 13000., false)
            .unwrap(),
        directional
            .with_channel_limits([14000.; 3], 13000., true)
            .unwrap(),
    ] {
        let outputs = node.ports().outputs.len();
        for subset in 1..(1 << outputs) {
            let required: Vec<_> = (0..outputs).map(|slot| subset & (1 << slot) != 0).collect();
            check_allocation(
                gpu.executor(),
                "HighlightRestoration",
                &node,
                extent,
                &[(&input, extent)],
                &required,
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn pooled_restoration_checks_the_grid_of_each_input() {
    use crate::graph::contract::{ordered_inputs, run_for_test_with_grids};

    let gpu = Context::test();
    let native = [64, 96];
    let grid = crate::render::WorkingGrid::new(native, Scale::new(4).unwrap(), 8).unwrap();
    let prepared = Prepared::new(
        native,
        [1, 1, 63, 95],
        1.,
        [1.; 3],
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
    )
    .unwrap()
    .on_grid(grid)
    .unwrap();
    let [w, h] = grid.extent;
    assert_ne!(w, h);
    let cells = (w * h) as usize;
    let rgb = gpu
        .upload("Restoration RGB", &vec![[1000_f32; 3]; cells])
        .unwrap();
    let evidence = gpu
        .upload("Restoration evidence", &vec![[0_f32; 8]; cells])
        .unwrap();
    let ports = prepared.handles();
    let clipping = ports.clipping.unwrap();
    let inputs = ordered_inputs([
        ports.input.from((&rgb, grid.extent)),
        clipping.controls.from((&evidence, grid.extent)),
        clipping.unfiltered.from((&rgb, grid.extent)),
    ])
    .unwrap();
    let run = |inputs: &[(&ReadGuard, [u32; 2])]| {
        run_for_test_with_grids(
            gpu.executor(),
            "HighlightRestoration",
            &prepared,
            grid.extent,
            inputs,
            &mut Profile::default(),
        )
    };
    run(&inputs).unwrap();
    for slot in 0..inputs.len() {
        let mut wrong = inputs;
        wrong[slot].1 = [h, w];
        assert!(run(&wrong).is_err(), "accepted transposed input {slot}");
    }
}
