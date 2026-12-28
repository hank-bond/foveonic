//! Checks lookup rounding, deterministic detection/repair, and the two photographed residual defects.
use super::*;
use crate::gpu::shader::sensor::despeckle as shader;
use crate::profile::Profile;
use crate::test_fixtures::{self, fixture};

use crate::gpu::{
    Binding::{Read, Write},
    Context, ReadGuard,
};
use crate::graph::contract::{check_allocation, run_for_test, test_outputs};

fn apply(gpu: &Context, input: &ReadGuard, original: &ReadGuard, p: &Prepared) -> ReadGuard {
    let [width, height, _, _] = p.params.source;
    let extent = [width, height];
    let inputs = [(input, extent), (original, extent)];
    let inputs = if p.needs_sensor_codes() {
        &inputs[..]
    } else {
        &inputs[..1]
    };
    check_allocation(gpu.executor(), "Despeckle", p, extent, inputs, &[true])
        .buffer()
        .clone()
}

/// Largest difference in codes from the recorded output, for float32 GPU
/// arithmetic that differs between graphics adapters.
const ADAPTER_TOLERANCE: f32 = 0.002;
fn floats(value: &serde_json::Value) -> Vec<f32> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect()
}
#[test]
fn metadata_tables_keep_their_rounding_and_reject_invalid_values() {
    let mut f = fixture!("despeckle.json");
    let t = tables([2.3, 1.1, 0.8], [15., 15., 5.]).unwrap();
    if test_fixtures::updating() {
        for v in f["tables"].as_array_mut().unwrap() {
            let i = v["channel"].as_u64().unwrap() as usize * 4096
                + v["bin"].as_u64().unwrap() as usize;
            v["value"] = t[i].into();
        }
        test_fixtures::update("despeckle.json", |recorded| {
            recorded["tables"] = f["tables"].clone()
        });
    }
    for v in f["tables"].as_array().unwrap() {
        let i =
            v["channel"].as_u64().unwrap() as usize * 4096 + v["bin"].as_u64().unwrap() as usize;
        assert_eq!(t[i], v["value"].as_f64().unwrap() as f32);
    }
    assert!(tables([0., 1., 1.], [15.; 3]).is_err());
    assert!(tables([1.; 3], [f64::NAN, 15., 5.]).is_err());
    assert!(parameters(64, 64, [4, 8, 56, 56]).is_err());
}

#[test]
fn scaled_thresholds_are_shared_with_the_cache_key() {
    use crate::render::{MerrillSpeckleControls, Scale, WorkingGrid};
    let controls = MerrillSpeckleControls {
        threshold: 0.7,
        ..Default::default()
    };
    let grid = WorkingGrid::new([64; 2], Scale::new(2).unwrap(), 8).unwrap();
    let thresholds = prepare(&metadata(), [4.6, 2.2, 1.6], 1.).unwrap();
    let expected: Vec<_> = thresholds
        .tables
        .iter()
        .map(|value| value * controls.threshold * 0.5)
        .collect();
    let prepared = thresholds
        .with_controls(controls)
        .unwrap()
        .on_grid(Some(grid));
    let key = prepared.node_key("despeckle.layers");
    assert_eq!(key, Key::pod(&prepared.params).slice(&expected));
    let mut bytes = crate::recipe::RetainedBytes::default();
    key.account(&mut bytes);
    let used = bytes.bytes();
    assert_eq!(prepared.account_node(&mut bytes), Some(()));
    assert_eq!(bytes.bytes(), used);
}

#[test]
fn only_ordered_repair_reserves_padded_blocks_and_record_banks() {
    use crate::render::{MerrillSpeckleControls, MerrillSpeckleMethod, Scale, WorkingGrid};

    let grid = WorkingGrid::new([64; 2], Scale::new(4).unwrap(), 8)
        .unwrap()
        .with_halo(3)
        .unwrap();
    let scratch = |method| {
        let node = prepare(&metadata(), [1.; 3], 1.)
            .unwrap()
            .with_controls(MerrillSpeckleControls {
                method,
                ..Default::default()
            })
            .unwrap()
            .on_grid(Some(grid));
        let outputs = test_outputs(&node, grid.extent);
        node.declared_scratch_bytes(grid.extent, &[true], &outputs)
            .unwrap()
    };
    let uploads = 3 * 4096 * 4 + size_of::<Params>() as u64;
    assert_eq!(scratch(MerrillSpeckleMethod::Compact), uploads);
    // The 24 × 24 grid needs three complete detector blocks. Even the
    // empty banks have space for one block of records each.
    let marks = 3 * 256 * 4;
    let counts = (3 + 8) * 4;
    let records = 8 * 256 * 8;
    assert_eq!(
        scratch(MerrillSpeckleMethod::Reference),
        uploads + marks + counts + records
    );
}

fn metadata() -> Metadata {
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [64, 64],
        Default::default(),
    );
    for (name, values) in [
        ("ActiveImageArea", vec![8., 8., 55., 55.]),
        ("KeepImageArea", vec![0., 0., 63., 63.]),
    ] {
        metadata.calibration.matrices.insert(
            name.into(),
            crate::source::Matrix {
                encoding: MatrixEncoding::Uint16,
                representation: "f64",
                dimensions: vec![4],
                values,
            },
        );
    }
    metadata.redescribe();
    metadata
}

#[test]
fn preparation_uses_actual_calibration_factors_with_explicit_noise_dose() {
    // Clearing WB lists catches a second metadata lookup. Thresholds must use
    // the factors calibration already selected and rounded.
    let mut metadata = metadata();
    let gains = [4.6_f32, 2.2, 1.6];
    let expected = tables(gains.map(f64::from), [15., 15., 5.]).unwrap();
    assert_ne!(
        expected,
        tables(gains.map(|v| f64::from(v) * 0.5), [15., 15., 5.]).unwrap()
    );
    let prepared = prepare(&metadata, gains, 1.).unwrap();
    assert_eq!(prepared.tables, expected);
    metadata.calibration.matrices.insert(
        "DespAdjust".into(),
        crate::source::Matrix {
            encoding: MatrixEncoding::Int16,
            representation: "f64",
            dimensions: vec![3],
            values: vec![10., 10., 5.],
        },
    );
    assert_eq!(prepare(&metadata, gains, 1.).unwrap().tables, expected);
    let adjustment = metadata.calibration.matrices.get_mut("DespAdjust").unwrap();
    adjustment.encoding = MatrixEncoding::Float32;
    adjustment.values = vec![10.1, 7.3, 2.8];
    assert_eq!(
        prepare(&metadata, gains, 1.).unwrap().tables,
        tables(gains.map(f64::from), [10.1_f32, 7.3, 2.8].map(f64::from)).unwrap()
    );
    for scale in [0.75_f32, 1.3] {
        let adjustment = [10.1_f32, 7.3, 2.8].map(|v| f64::from(v) * f64::from(scale));
        assert_eq!(
            prepare(&metadata, gains, scale).unwrap().tables,
            tables(gains.map(f64::from), adjustment).unwrap()
        );
    }
    for invalid in [0., -1., f32::NAN, f32::INFINITY] {
        assert!(prepare(&metadata, [invalid, gains[1], gains[2]], 1.).is_err());
        assert!(prepare(&metadata, gains, invalid).is_err());
    }
    metadata
        .calibration
        .matrices
        .get_mut("DespAdjust")
        .unwrap()
        .values[0] = f64::NAN;
    assert!(prepare(&metadata, gains, 1.).is_err());
}

#[test]
#[ignore = "originals"]
fn original_presets_share_calibration_factors_with_despeckle_thresholds() {
    let root = crate::test_originals();
    for name in [
        "blue-parking-sign",
        "glossy-leaves-and-buds",
        "rocks-and-tree-shadows",
        "sunlit-red-flower",
        "turquoise-still-life",
        "yellow-flowers-and-stroller",
    ] {
        let source = crate::source::Source::open(root.join(format!("{name}.x3f"))).unwrap();
        let metadata = &source.metadata;
        let mut previous = None;
        let mut changed = false;
        for wb in metadata.lists["WhiteBalanceGains"].names() {
            let gains = crate::render::merrill_gains(metadata, wb).unwrap();
            let prepared = prepare(metadata, gains, 1.).unwrap();
            assert_eq!(
                prepared.tables,
                tables(gains.map(f64::from), [15., 15., 5.]).unwrap(),
                "{name}/{wb}"
            );
            if let Some(previous) = previous.replace(prepared.tables.clone()) {
                changed |= previous != prepared.tables;
            }
        }
        assert!(changed, "{name}: preset changes must update threshold WB");
    }
}

#[test]
fn speckles_are_enabled_by_default() {
    let mut s = crate::render::RenderRequest::new("Sunlight", "Standard");
    assert!(s.recipe.noise.speckles.enabled);
    assert!(
        crate::inspection::output_names(&s, crate::source::ProcessingFamily::Merrill, None)
            .contains(&"despeckle.layers")
    );
    s.recipe.noise.speckles.enabled = false;
    assert!(
        !crate::inspection::output_names(&s, crate::source::ProcessingFamily::Merrill, None)
            .contains(&"despeckle.layers")
    );
}
#[test]
#[ignore = "gpu"]
fn gpu_despeckle_keeps_ordered_repairs_and_preserves_input() {
    let f = fixture!("despeckle.json");
    let source = floats(&f["input"]);
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    {
        let original = &source;
        let input = gpu.upload("Speckle fixture", original).unwrap();
        let p = Prepared {
            params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
            tables: vec![0.; 3 * 4096].into(),
        };
        let mut profile = Profile::new(crate::profile::Mode::Gpu);
        let out = run_for_test(
            gpu.executor(),
            "Despeckle",
            &p,
            [64, 64],
            &[&input],
            &mut profile,
        )
        .unwrap()
        .buffer()
        .clone();
        if gpu
            .executor()
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            let mut kernels = vec![shader::DETECT, shader::PREFIX, shader::SCATTER];
            for _ in 0..PARALLEL_ROUNDS {
                kernels.extend([shader::CLASSIFY_READY, shader::REPAIR_READY]);
            }
            kernels.extend([
                shader::REMAINING,
                shader::PREFIX,
                shader::SCATTER,
                shader::REPAIR,
            ]);
            let expected: Vec<_> = kernels.into_iter().map(crate::gpu::Kernel::label).collect();
            let stages: Vec<_> = profile.gpu.iter().map(|timing| timing.stage).collect();
            assert_eq!(stages, expected);
        }
        let actual: Vec<f32> =
            bytemuck::cast_slice::<u8, f32>(&gpu.readback(&out).unwrap()).to_vec();
        assert_eq!(
            bytemuck::cast_slice::<u8, f32>(&gpu.readback(&input).unwrap()),
            *original
        );
        if test_fixtures::updating() {
            test_fixtures::update("despeckle.json", |f| {
                f["output"] = serde_json::json!(actual)
            });
        } else {
            test_fixtures::assert_near("sample", &actual, &f["output"], ADAPTER_TOLERANCE);
        }
    }
    // A capacity-one bank should keep the first record in row order, not
    // whichever GPU thread wins a race. The bank containing y=16 has seven candidates.
    let input = gpu.upload("Capacity fixture", &source).unwrap();
    let mut p = Prepared {
        params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
        tables: vec![0.; 3 * 4096].into(),
    };
    p.params.source[3] = 1;
    let out = apply(&gpu, &input, &input, &p);
    let data = gpu.readback(&out).unwrap();
    let data = bytemuck::cast_slice::<u8, f32>(&data);
    assert_eq!(
        &data[(16 * 64 + 20) * 3..(16 * 64 + 20) * 3 + 3],
        &source[(16 * 64 + 20) * 3..(16 * 64 + 20) * 3 + 3]
    );
    assert_ne!(
        &data[(16 * 64 + 15) * 3..(16 * 64 + 15) * 3 + 3],
        &source[(16 * 64 + 15) * 3..(16 * 64 + 15) * 3 + 3]
    );
}
#[test]
#[ignore = "gpu"]
fn gpu_scale_matched_thresholds_keep_marginal_detail_and_correct_strong_defects() {
    let metadata = metadata();
    let factors = [4.6_f32, 2.2, 1.6];
    let prepared = prepare(&metadata, factors, 1.).unwrap().on_grid(None);
    let old_tables = tables(factors.map(|v| f64::from(v) * 0.5), [15., 15., 5.]).unwrap();
    let gap = (prepared.tables[200] + old_tables[200]) * 0.5;
    assert!(prepared.tables[200] > old_tables[200]);
    let mut source = vec![100_f32; 64 * 64 * 3];
    for y in 31..=33 {
        for x in 31..=33 {
            source[(y * 64 + x) * 3] = 200. - gap;
        }
    }
    let marginal = (32 * 64 + 32) * 3;
    let defect = (40 * 64 + 44) * 3;
    source[marginal] = 200.;
    source[defect] = 3000.;
    let gpu = Context::test();
    {
        let original = &source;
        let input = gpu.upload("WB scale fixture", original).unwrap();
        let output = apply(&gpu, &input, &input, &prepared);
        let bytes = gpu.readback(&output).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        assert_eq!(actual[marginal], original[marginal]);
        assert!((actual[defect] - 100.).abs() < 0.002);
        assert_eq!(
            &actual[defect + 1..defect + 3],
            &original[defect + 1..defect + 3]
        );
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(original)
        );
        {
            let old = Prepared {
                params: prepared.params,
                tables: old_tables.into(),
            };
            let output = apply(&gpu, &input, &input, &old);
            let bytes = gpu.readback(&output).unwrap();
            let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
            assert!((actual[marginal] - (200. - gap)).abs() < 0.002);
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn known_unlisted_red_speckles_are_corrected_and_artifacts_remain_independent() {
    use crate::{
        inspection::Content,
        render::{Engine, RenderRequest},
        source::Source,
    };
    let root = crate::test_originals();
    let source = Source::open(root.join("blue-parking-sign.x3f")).unwrap();
    let gpu = Context::test();
    let engine = Engine::from_device(
        gpu.executor().device.clone(),
        gpu.executor().queue.clone(),
        gpu.executor().adapter_name.clone(),
    )
    .unwrap();
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    let artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["highlight.layers", "despeckle.layers"],
            &mut Profile::new(crate::profile::Mode::Off),
        )
        .unwrap();
    let images: Vec<_> = artifacts
        .iter()
        .map(|a| {
            let Content::Image(i) = &a.content else {
                panic!()
            };
            i
        })
        .collect();
    let before = gpu.readback(&images[0].buffer).unwrap();
    let before = bytemuck::cast_slice::<u8, f32>(&before);
    let after = gpu.readback(&images[1].buffer).unwrap();
    let after = bytemuck::cast_slice::<u8, f32>(&after);
    // Protect the graph's parameter handoff, not just the preparation helper:
    // the rendered stage must use the actual calibration factors on its input.
    let factors =
        crate::render::merrill_gains(&source.metadata, &settings.recipe.white_balance).unwrap();
    let prepared = prepare(&source.metadata, factors, 1.)
        .unwrap()
        .on_grid(None);
    let expected = apply(&gpu, &images[0].buffer, &images[0].buffer, &prepared);
    assert!(
        gpu.readback(&expected).unwrap() == bytemuck::cast_slice::<f32, u8>(after),
        "despeckle graph input/parameter handoff differs from direct application"
    );
    for (x, y) in [(220, 705), (3624, 2264)] {
        let i = (y * source.metadata.width() + x) * 3;
        assert!(
            after[i] < before[i] * 0.4,
            "({x},{y}): {} -> {}",
            before[i],
            after[i]
        );
        assert_eq!(&before[i + 1..i + 3], &after[i + 1..i + 3]);
    }
    settings.recipe.noise.speckles.enabled = false;
    assert!(artifacts[1].settings.recipe.noise.speckles.enabled);
    let again = engine
        .render_artifacts(
            &source,
            &settings,
            &["highlight.layers"],
            &mut Profile::new(crate::profile::Mode::Off),
        )
        .unwrap();
    let Content::Image(i) = &again[0].content else {
        panic!()
    };
    assert!(
        gpu.readback(&i.buffer).unwrap() == bytemuck::cast_slice::<f32, u8>(before),
        "retained pre-despeckle image changed"
    );
}

#[test]
#[ignore = "gpu"]
fn compact_speckles_remove_small_clusters_and_preserve_lines_and_source() {
    use crate::render::{MerrillSpeckleControls, MerrillSpeckleMethod};
    let gpu = Context::test();
    let mut samples = vec![100_f32; 64 * 64 * 3];
    for y in 10..50 {
        for c in 0..3 {
            samples[(y * 64 + 20) * 3 + c] = 300.;
        }
    }
    for y in 31..33 {
        for x in 31..33 {
            for c in 0..3 {
                samples[(y * 64 + x) * 3 + c] = 200.;
            }
        }
    }
    samples[(40 * 64 + 44) * 3] = 500.;
    let source = gpu.upload("Compact speckle fixture", &samples).unwrap();
    for size in [3, 5, 7] {
        let prepared = Thresholds {
            params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
            tables: vec![5.; 3 * 4096],
        }
        .with_controls(MerrillSpeckleControls {
            method: MerrillSpeckleMethod::Compact,
            threshold: 1.,
            size,
            ..Default::default()
        })
        .unwrap()
        .on_grid(None);
        let output = apply(&gpu, &source, &source, &prepared);
        let bytes = gpu.readback(&output).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        assert_eq!(actual[(40 * 64 + 44) * 3], 100.);
        assert_eq!(
            actual[(25 * 64 + 20) * 3],
            300.,
            "straight line must survive"
        );
        assert_eq!(
            actual[(31 * 64 + 31) * 3],
            if size == 3 { 200. } else { 100. }
        );
        assert_eq!(
            gpu.readback(&source).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&samples)
        );
    }
}

#[test]
#[ignore = "gpu"]
fn compact_repairs_white_speckles_when_only_one_layer_crosses_threshold() {
    use crate::render::{MerrillSpeckleControls, MerrillSpeckleMethod};
    let gpu = Context::test();
    let mut samples = vec![100_f32; 64 * 64 * 3];
    let center = (24 * 64 + 24) * 3;
    samples[center..center + 3].fill(200.);
    let input = gpu
        .upload("White speckle with unequal thresholds", &samples)
        .unwrap();
    for trigger in 0..3 {
        for size in [3, 5, 7] {
            let mut lookup = vec![150.; 3 * 4096];
            lookup[trigger * 4096..(trigger + 1) * 4096].fill(5.);
            let prepared = Thresholds {
                params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
                tables: lookup,
            }
            .with_controls(MerrillSpeckleControls {
                method: MerrillSpeckleMethod::Compact,
                threshold: 1.,
                size,
                ..Default::default()
            })
            .unwrap()
            .on_grid(None);
            let output = apply(&gpu, &input, &input, &prepared);
            let bytes = gpu.readback(&output).unwrap();
            let actual: &[f32] = bytemuck::cast_slice(&bytes);
            assert!(
                actual.iter().all(|&v| v == 100.),
                "trigger {trigger}, size {size}"
            );
        }
    }
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&samples)
    );
}

#[test]
#[ignore = "gpu"]
fn compact_uses_shared_trimmed_donors_including_tied_extremes() {
    use crate::render::{MerrillSpeckleControls, MerrillSpeckleMethod};
    let gpu = Context::test();
    let center = (24 * 64 + 24) * 3;
    let offsets = [-65_isize, -64, -63, -1, 1, 63, 64, 65];
    for trigger in 0..3 {
        for tied in [false, true] {
            let mut samples = vec![100_f32; 64 * 64 * 3];
            samples[center..center + 3].copy_from_slice(&[140., 150., 160.]);
            samples[center + trigger] = 1000.;
            let mut donors = [[0_f32; 3]; 8];
            for (n, donor) in donors.iter_mut().enumerate() {
                *donor = [
                    80. + n as f32 * 10.,
                    200. - n as f32 * 7.,
                    50. + (n % 3) as f32 * 20.,
                ];
                donor[trigger] = if tied {
                    100.
                } else {
                    [100., 80., 110., 90., 95., 105., 120., 115.][n]
                };
                let p = (center as isize + offsets[n] * 3) as usize;
                samples[p..p + 3].copy_from_slice(donor);
            }
            // Flat rings exclude the first and last donors. Unequal rings
            // exclude indices 1 and 6, regardless of the other layers' values.
            let excluded = if tied { [0, 7] } else { [1, 6] };
            let mut expected = [0_f32; 3];
            for (n, donor) in donors.iter().enumerate() {
                if !excluded.contains(&n) {
                    for c in 0..3 {
                        expected[c] += donor[c] / 6.;
                    }
                }
            }
            let input = gpu
                .upload("Shared speckle donor fixture", &samples)
                .unwrap();
            let mut lookup = vec![10_000.; 3 * 4096];
            lookup[trigger * 4096..(trigger + 1) * 4096].fill(5.);
            let prepared = Thresholds {
                params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
                tables: lookup,
            }
            .with_controls(MerrillSpeckleControls {
                method: MerrillSpeckleMethod::Compact,
                threshold: 1.,
                size: 7,
                ..Default::default()
            })
            .unwrap()
            .on_grid(None);
            let output = apply(&gpu, &input, &input, &prepared);
            let bytes = gpu.readback(&output).unwrap();
            let actual: &[f32] = bytemuck::cast_slice(&bytes);
            for c in 0..3 {
                assert!(
                    (actual[center + c] - expected[c]).abs() < 0.0001,
                    "trigger {trigger}, tied {tied}, layer {c}: {} != {}",
                    actual[center + c],
                    expected[c]
                );
            }
            assert_eq!(
                gpu.readback(&input).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&samples)
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn compact_uses_smallest_detected_radius_for_every_layer() {
    use crate::render::{MerrillSpeckleControls, MerrillSpeckleMethod};
    let gpu = Context::test();
    let mut samples = vec![100_f32; 64 * 64 * 3];
    let center = (24 * 64 + 24) * 3;
    samples[center..center + 3].fill(200.);
    for offset in [-65_isize, -64, -63, -1, 1, 63, 64, 65] {
        samples[(center as isize + offset * 3) as usize] = 200.;
    }
    let input = gpu
        .upload("Speckle layers with different support", &samples)
        .unwrap();
    for size in [5, 7] {
        let prepared = Thresholds {
            params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
            tables: vec![5.; 3 * 4096],
        }
        .with_controls(MerrillSpeckleControls {
            method: MerrillSpeckleMethod::Compact,
            threshold: 1.,
            size,
            ..Default::default()
        })
        .unwrap()
        .on_grid(None);
        let output = apply(&gpu, &input, &input, &prepared);
        let bytes = gpu.readback(&output).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        assert_eq!(&actual[center..center + 3], &[200., 100., 100.]);
    }
}

#[test]
#[ignore = "gpu"]
fn compact_uses_original_highlight_codes_after_calibration() {
    use crate::render::{MerrillSpeckleControls, MerrillSpeckleMethod};
    let gpu = Context::test();
    let mut original = vec![20_f32; 64 * 64 * 3];
    let mut calibrated = vec![8_f32; 64 * 64 * 3];
    let defect = (24 * 64 + 24) * 3;
    let near_clipped = (32 * 64 + 32) * 3 + 1;
    let clipped_low_gain = (40 * 64 + 40) * 3 + 2;
    original[defect] = 1158.;
    calibrated[defect] = 6923.;
    original[near_clipped] = 3900.;
    calibrated[near_clipped] = 7000.;
    original[near_clipped - 1] = 600.;
    original[clipped_low_gain] = 4095.;
    calibrated[clipped_low_gain] = 3000.;
    original[clipped_low_gain + 3] = 600.;
    let raw = gpu
        .upload("Original highlight evidence", &original)
        .unwrap();
    let input = gpu.upload("Calibrated bright points", &calibrated).unwrap();
    for size in [3, 5, 7] {
        let prepared = Thresholds {
            params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
            tables: vec![5.; 3 * 4096],
        }
        .with_controls(MerrillSpeckleControls {
            method: MerrillSpeckleMethod::Compact,
            threshold: 1.,
            size,
            ..Default::default()
        })
        .unwrap()
        .on_grid(None);
        let out = apply(&gpu, &input, &raw, &prepared);
        let bytes = gpu.readback(&out).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        assert_eq!(
            actual[defect], 8.,
            "unclipped amplified defect must be repaired"
        );
        assert_eq!(actual[near_clipped], calibrated[near_clipped]);
        assert_eq!(actual[clipped_low_gain], calibrated[clipped_low_gain]);
        for (i, &value) in actual.iter().enumerate() {
            if i != defect {
                assert_eq!(value, calibrated[i], "unexpected change at sample {i}");
            }
        }
    }
    assert_eq!(
        gpu.readback(&raw).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&original)
    );
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&calibrated)
    );
}

#[test]
#[ignore = "gpu"]
fn compact_repairs_isolated_clipped_layers_but_preserves_supported_highlights() {
    use crate::render::{MerrillSpeckleControls, MerrillSpeckleMethod};
    let gpu = Context::test();
    let mut original = vec![79_f32; 64 * 64 * 3];
    let mut calibrated = vec![69_f32; 64 * 64 * 3];
    let defects = [
        (16 * 64 + 16) * 3,
        (16 * 64 + 32) * 3 + 1,
        (16 * 64 + 48) * 3 + 2,
    ];
    for (i, &p) in defects.iter().enumerate() {
        original[p] = [3900., 4045., 4095.][i];
        calibrated[p] = [7000., 6362., 3000.][i];
    }
    let supported = [(32 * 64 + 16) * 3, (32 * 64 + 32) * 3, (32 * 64 + 48) * 3];
    for &p in &supported {
        original[p] = 4045.;
        calibrated[p] = 6362.;
        // Both unprotected layers would independently qualify as outliers.
        // Highlight evidence in the first layer must preserve the triplet.
        calibrated[p + 1] = 300.;
        calibrated[p + 2] = 400.;
    }
    // Cross-layer support, a colored neighbor, and a diagonal in another layer
    // each keep an ambiguous near-clipped sample protected.
    original[supported[0] + 1] = 500.;
    original[supported[1] + 3] = 500.;
    original[supported[2] + (64 + 1) * 3 + 2] = 500.;
    let raw = gpu
        .upload("Original clipped outliers and highlights", &original)
        .unwrap();
    let input = gpu
        .upload("Calibrated clipped outliers and highlights", &calibrated)
        .unwrap();
    for size in [3, 5, 7] {
        let prepared = Thresholds {
            params: parameters(64, 64, [8, 8, 56, 56]).unwrap(),
            tables: vec![5.; 3 * 4096],
        }
        .with_controls(MerrillSpeckleControls {
            method: MerrillSpeckleMethod::Compact,
            threshold: 0.8,
            size,
            ..Default::default()
        })
        .unwrap()
        .on_grid(None);
        let out = apply(&gpu, &input, &raw, &prepared);
        let bytes = gpu.readback(&out).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        for (p, &value) in actual.iter().enumerate() {
            assert_eq!(
                value,
                if defects.contains(&p) {
                    69.
                } else {
                    calibrated[p]
                },
                "sample {p}, size {size}"
            );
        }
    }
    assert_eq!(
        gpu.readback(&raw).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&original)
    );
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&calibrated)
    );
}

fn serial_replay(
    gpu: &Context,
    input: &crate::gpu::ReadGuard,
    prepared: &Prepared,
) -> crate::gpu::ReadGuard {
    // Keep the original four-pass execution here as the scheduling oracle.
    // Production always uses the fixed parallel algorithm.
    let p = prepared.params;
    let count = u64::from(p.source[0]) * u64::from(p.source[1]);
    let mut output = gpu.storage("Serial despeckle check", count * 12).unwrap();
    let mut marks = gpu.storage("Serial block ranks", count * 4).unwrap();
    let mut counts = gpu
        .storage("Serial bank prefixes", u64::from(p.source[2] + BANKS) * 4)
        .unwrap();
    let mut records = gpu
        .storage(
            "Serial records",
            u64::from(p.source[3]) * u64::from(BANKS) * 8,
        )
        .unwrap();
    let uniform = gpu.uniform(&p).unwrap();
    let lookup = gpu.upload("Serial thresholds", &prepared.tables).unwrap();
    gpu.dispatch(
        shader::DETECT,
        &mut [
            (0, Read(input)),
            (1, Read(&lookup)),
            (2, Read(&uniform)),
            (3, Write(output.write())),
            (4, Write(marks.write())),
            (5, Write(counts.write())),
        ],
        [p.source[2], 1],
    );
    gpu.dispatch(
        shader::PREFIX,
        &mut [(2, Read(&uniform)), (5, Write(counts.write()))],
        [BANKS, 1],
    );
    gpu.dispatch(
        shader::SCATTER,
        &mut [
            (2, Read(&uniform)),
            (4, Write(marks.write())),
            (5, Read(&counts)),
            (6, Write(records.write())),
        ],
        [p.source[2], 1],
    );
    gpu.dispatch(
        shader::REPAIR,
        &mut [
            (2, Read(&uniform)),
            (3, Write(output.write())),
            (5, Read(&counts)),
            (6, Read(&records)),
        ],
        [1, 1],
    );
    output
}

#[test]
#[ignore = "gpu"]
fn parallel_speckle_rounds_match_serial_chains_capacity_and_empty_work() {
    let gpu = Context::test();
    let width = 64;
    let height = 64;
    let mut horizontal = vec![100_f32; width * height * 3];
    let mut vertical = horizontal.clone();
    let mut diagonal = horizontal.clone();
    // Vary donors so an earlier repair survives min/max trimming and changes
    // the next repair. Flat donors could hide an incorrectly reordered chain.
    for i in 0..width {
        horizontal[(30 * width + i) * 3 + 2] = 80.;
        horizontal[(32 * width + i) * 3 + 2] = 120.;
        vertical[(i * width + 30) * 3] = 80.;
        vertical[(i * width + 32) * 3] = 120.;
        for x in 0..width {
            diagonal[(i * width + x) * 3 + 1] += i as f32 * 0.25;
        }
    }
    for i in 4..60 {
        let v = if i % 2 == 0 { 300. } else { -100. };
        horizontal[(31 * width + i) * 3 + 2] = v;
        vertical[(i * width + 31) * 3] = v;
        diagonal[(i * width + (63 - i)) * 3 + 1] = v;
    }
    let mut seed = 0x843f_2201_u32;
    let random: Vec<f32> = (0..width * height * 3)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as f32 / 128. - 128.
        })
        .collect();
    let fixture = floats(&fixture!("despeckle.json")["input"]);
    for (name, pixels) in [
        ("empty", vec![100_f32; width * height * 3]),
        ("horizontal chain", horizontal),
        ("vertical chain across banks", vertical),
        ("upper-right dependencies", diagonal),
        ("dense signed layers", random),
        ("seven layer masks", fixture),
    ] {
        let input = gpu.upload(name, &pixels).unwrap();
        for capacity in [1, 7, (width * height / BANKS as usize) as u32] {
            let mut p = Prepared {
                params: parameters(width as u32, height as u32, [8, 8, 56, 56]).unwrap(),
                tables: vec![0.; 3 * 4096].into(),
            };
            p.params.source[3] = capacity;
            let before = gpu.executor().activity();
            let expected = serial_replay(&gpu, &input, &p);
            let serial_activity = gpu.executor().activity().since(before);
            let before = gpu.executor().activity();
            let actual = apply(&gpu, &input, &input, &p);
            let parallel_activity = gpu.executor().activity().since(before);
            assert_eq!(parallel_activity.allocations, serial_activity.allocations);
            assert_eq!(
                parallel_activity.storage_bytes,
                serial_activity.storage_bytes
            );
            assert_eq!(parallel_activity.upload_bytes, serial_activity.upload_bytes);
            assert_eq!(parallel_activity.readbacks, 0);
            assert_eq!(
                gpu.readback(&actual).unwrap(),
                gpu.readback(&expected).unwrap(),
                "{name}, bank capacity {capacity}"
            );
        }
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&pixels)
        );
    }
}

#[test]
#[ignore = "gpu originals"]
fn parallel_speckle_rounds_match_serial_replay_on_full_merrill_photographs() {
    // Full sensors span many detector blocks and banks with camera thresholds,
    // which the small synthetic chains above cannot reach.
    use crate::{inspection::Content, render::RenderRequest, source::Source};
    let root = crate::test_originals();
    let engine = crate::render::Engine::new().unwrap();
    let gpu = engine.test_gpu();
    let settings = RenderRequest::new("Sunlight", "Standard");
    for name in [
        "blue-parking-sign",
        "glossy-leaves-and-buds",
        "rocks-and-tree-shadows",
        "sunlit-red-flower",
        "turquoise-still-life",
        "yellow-flowers-and-stroller",
    ] {
        let source = Source::open(root.join(format!("{name}.x3f"))).unwrap();
        let mut artifacts = engine
            .render_artifacts(
                &source,
                &settings,
                &["highlight.layers"],
                &mut Profile::new(crate::profile::Mode::Off),
            )
            .unwrap();
        let Content::Image(input) = artifacts.remove(0).content else {
            panic!("expected native layers");
        };
        let gains = crate::render::merrill_gains(&source.metadata, "Sunlight").unwrap();
        let couplings = crate::noise::couplings(
            &source.metadata,
            "Sunlight",
            settings.recipe.sensor_noise_controls(),
        )
        .unwrap();
        for threshold in [1., 0.2] {
            let prepared = prepare(&source.metadata, gains, couplings.despeckle_scale)
                .unwrap()
                .with_controls(crate::render::MerrillSpeckleControls {
                    threshold,
                    ..Default::default()
                })
                .unwrap()
                .on_grid(None);
            let expected = serial_replay(&gpu, &input.buffer, &prepared);
            let actual = apply(&gpu, &input.buffer, &input.buffer, &prepared);
            assert_eq!(
                gpu.readback(&actual).unwrap(),
                gpu.readback(&expected).unwrap(),
                "{name}, threshold {threshold}"
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn unequal_speckle_banks_include_the_last_detector_block() {
    let gpu = Context::test();
    let (width, height) = (64, 72);
    let mut pixels = vec![1000_f32; width * height * 3];
    // Eighteen workgroups split unevenly across eight banks. Include a peak in
    // the last group so rounding down cannot silently lose its detections.
    for y in [6, 14, 22, 30, 38, 46, 54, 62, 68] {
        pixels[(y * width + 30) * 3] = 4000.;
    }
    let input = gpu.upload("unequal bank peaks", &pixels).unwrap();
    let prepared = Prepared {
        params: parameters(width as u32, height as u32, [8, 8, 56, 64]).unwrap(),
        tables: vec![0.; 3 * 4096].into(),
    };
    let actual = apply(&gpu, &input, &input, &prepared);
    assert!(
        bytemuck::cast_slice::<u8, f32>(&gpu.readback(&actual).unwrap())
            .iter()
            .all(|v| *v == 1000.)
    );
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&pixels)
    );
}

#[test]
#[ignore = "gpu originals"]
fn reduced_speaker_defects_are_removed_by_both_detectors() {
    use crate::{
        color_space::ColorSpace,
        inspection::Content,
        render::{Engine, MerrillSpeckleMethod, Rendering, Scale},
        source::Source,
    };
    let root = crate::test_originals();
    let source = Source::open(root.join("low-light-speaker-and-desk.x3f")).unwrap();
    let family = crate::render::family_of(&source.metadata).unwrap();
    let engine = Engine::new().unwrap();
    let native = super::super::calibration::encode(
        &source.metadata.record.extent,
        ColorSpace::from_metadata(&source.metadata).unwrap(),
    );
    for method in [
        MerrillSpeckleMethod::Reference,
        MerrillSpeckleMethod::Compact,
    ] {
        for divisor in [2, 4, 8] {
            let mut settings = family
                .editing_defaults(&source.metadata.record, Rendering::Color)
                .unwrap()
                .into_request();
            settings.recipe.white_balance = family.default_white_balance(&source.metadata).unwrap();
            settings.recipe.color_mode = family.default_color_mode(&source.metadata);
            settings.parameters.working_scale = Scale::new(divisor).unwrap();
            settings.recipe.noise.speckles.method = method;
            let artifacts = engine
                .render_artifacts(
                    &source,
                    &settings,
                    &["preview.layers", "despeckle.layers"],
                    &mut Profile::default(),
                )
                .unwrap();
            let images: Vec<_> = artifacts
                .iter()
                .map(|a| {
                    let Content::Image(image) = &a.content else {
                        panic!("image")
                    };
                    image
                })
                .collect();
            assert_eq!(
                images[0].description().extent,
                images[1].description().extent
            );
            let [width, _] = images[0].description().extent;
            let expected_crop = settings.parameters.working_scale.bounds(native.crop);
            let actual_crop = images[0].view().crop;
            let origin = [
                actual_crop[0] - expected_crop[0],
                actual_crop[1] - expected_crop[1],
            ];
            let before = engine.readback_image(images[0]).unwrap();
            let after = engine.readback_image(images[1]).unwrap();
            let before: &[f32] = bytemuck::cast_slice(&before);
            let after: &[f32] = bytemuck::cast_slice(&after);
            // Original sensor coordinates of the reported red and green spikes.
            for (x, y, channel) in [(145, 152, 0), (860, 87, 1)] {
                let i = (((y / divisor + origin[1]) * width + x / divisor + origin[0]) * 3
                    + channel) as usize;
                assert!(
                    before[i] > 30.,
                    "fixture no longer exposes the reported spike"
                );
                assert!(
                    after[i] < before[i] * 0.25,
                    "{method:?} divisor {divisor}: {} -> {}",
                    before[i],
                    after[i]
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn reduced_detection_repairs_bright_masks_and_preserves_dark_structure() {
    use crate::render::{Scale, WorkingGrid};
    let gpu = Context::test();
    let mut pixels = [100_f32; 3].repeat(64 * 64);
    for mask in 1..=7_u32 {
        let x = 8 + mask as usize * 6;
        for c in 0..3 {
            if mask & (4 >> c) != 0 {
                for (y, value) in [(16, 400.), (32, 20.), (48, -20.)] {
                    pixels[(y * 64 + x) * 3 + c] = value;
                }
            }
        }
    }
    let input = gpu
        .upload("Bright peaks and dark scene structure", &pixels)
        .unwrap();
    for divisor in [1, 2, 4, 8] {
        let grid = WorkingGrid::new([64 * divisor; 2], Scale::new(divisor).unwrap(), 8).unwrap();
        let prepared = Thresholds {
            params: parameters(
                64 * divisor,
                64 * divisor,
                [8 * divisor, 8 * divisor, 56 * divisor, 56 * divisor],
            )
            .unwrap(),
            tables: vec![10.; 3 * 4096],
        }
        .on_grid(Some(grid));
        let output = apply(&gpu, &input, &input, &prepared);
        let bytes = gpu.readback(&output).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        for mask in 1..=7_u32 {
            let x = 8 + mask as usize * 6;
            for c in 0..3 {
                assert!((actual[(16 * 64 + x) * 3 + c] - 100.).abs() < 0.001);
                for y in [32, 48] {
                    let index = (y * 64 + x) * 3 + c;
                    let expected = if divisor == 1 { 100. } else { pixels[index] };
                    assert!((actual[index] - expected).abs() < 0.001);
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
#[ignore = "gpu originals"]
fn reduced_flower_repair_preserves_yellow_detail() {
    use crate::{
        inspection::Content,
        render::{Engine, MerrillSpeckleMethod, RenderRequest, Scale},
        source::Source,
    };
    let root = crate::test_originals();
    let source = Source::open(root.join("yellow-flowers-and-stroller.x3f")).unwrap();
    let engine = Engine::new().unwrap();
    for method in [
        MerrillSpeckleMethod::Reference,
        MerrillSpeckleMethod::Compact,
    ] {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.noise.enabled = true;
        settings.parameters.working_scale = Scale::new(8).unwrap();
        settings.recipe.noise.speckles.method = method;
        let artifact = engine
            .render_artifacts(&source, &settings, &["final"], &mut Profile::default())
            .unwrap()
            .pop()
            .unwrap();
        let Content::Image(image) = artifact.content else {
            panic!("image")
        };
        let [left, top, right, bottom] = image.view().crop;
        let [width, _] = image.description().extent;
        let bytes = engine.readback_image(&image).unwrap();
        let pixels: &[f32] = bytemuck::cast_slice(&bytes);
        // Two adjacent output samples previously became saturated blue/red
        // after a false dark-layer repair and downstream reconstruction.
        for x in [461., 462.] {
            let px = left + ((x + 0.5) / 588. * (right - left) as f32) as u32;
            let py = top + (291.5 / 392. * (bottom - top) as f32) as u32;
            let index = ((py * width + px) * 3) as usize;
            let rgb = &pixels[index..index + 3];
            assert!(
                rgb[1] > 0.003 && rgb[2] < rgb[1] && rgb[0] > rgb[2],
                "{method:?}: yellow detail became {rgb:?}"
            );
        }
    }
}
