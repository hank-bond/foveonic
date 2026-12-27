//! Checks GPU clipped-layer restoration, immutable flag connectivity, and density against recorded fixtures.

use super::*;
use crate::gpu::shader::sensor::highlight as shader;
use crate::gpu::Binding::{Read, Write};
use crate::profile::Profile;
use crate::source::Matrix;
use crate::test_fixtures::{self, fixture};

use crate::gpu::{Context, ReadGuard};
struct Output {
    pixels: Option<ReadGuard>,
    density: Option<ReadGuard>,
}
fn apply(gpu: &Context, input: Option<&ReadGuard>, p: &Prepared, want_density: bool) -> Output {
    use crate::graph::contract::check_allocation;
    let prepared = Arc::new(p.clone());
    let extent = p.extent();
    let pixels = input.map(|i| {
        check_allocation(
            gpu.executor(),
            "Highlights",
            &prepared,
            extent,
            &[(i, extent)],
            &[true],
        )
        .buffer()
        .clone()
    });
    let density = want_density.then(|| {
        check_allocation(
            gpu.executor(),
            "HighlightDensity",
            &Density(prepared),
            extent,
            &[],
            &[true],
        )
        .buffer()
        .clone()
    });
    Output { pixels, density }
}

/// Largest difference in codes from the recorded output, for float32 GPU
/// arithmetic that differs between graphics adapters.
const ADAPTER_TOLERANCE: f32 = 0.012;
fn values(v: &serde_json::Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}
fn threshold_metadata() -> Metadata {
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [64, 128],
        Default::default(),
    );
    for (name, values) in [
        ("ActiveImageArea", vec![8., 34., 48., 64.]),
        ("DarkShieldColRange", vec![0., 2., 56., 63.]),
        ("SatMapR", vec![8192.]),
        ("SatMapG", vec![8192.]),
        ("SatMapB", vec![8192.]),
    ] {
        metadata.calibration.matrices.insert(
            name.into(),
            Matrix {
                encoding: MatrixEncoding::Uint32,
                representation: "u32",
                dimensions: vec![values.len()],
                values,
            },
        );
    }
    metadata.redescribe();
    metadata
}

#[test]
fn threshold_offsets_scale_only_camera_threshold_and_preserve_reference_defaults() {
    let mut metadata = threshold_metadata();
    for (net, expected) in [(0., 7000_f32), (1.71_f32, 6370.), (2.5, 4000.)] {
        metadata.calibration.matrices.insert(
            "ExpNet".into(),
            Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "f32",
                dimensions: vec![1],
                values: vec![net as f64],
            },
        );
        let automatic = prepare(&metadata, None).unwrap();
        assert_eq!(automatic.params.value[0].to_bits(), expected.to_bits());
        for ev in [-2_f32, -1., 0., 0.5, 1., 2.] {
            let manual = prepare(&metadata, Some(ev)).unwrap();
            assert_eq!(manual.params.value[0], expected * ev.exp2());
            assert_eq!(manual.flags, automatic.flags);
            let mut normalized = manual.params;
            normalized.value[0] = expected;
            assert_eq!(
                bytemuck::bytes_of(&normalized),
                bytemuck::bytes_of(&automatic.params)
            );
            assert_eq!(manual.key() == automatic.key(), ev == 0.);
        }
    }
    for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.01, 2.01] {
        assert!(prepare(&metadata, Some(invalid)).is_err());
        let settings = crate::render::RenderRequest {
            recipe: crate::render::Recipe {
                highlight_restoration: false,
                highlight_threshold_ev: Some(invalid),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(settings.validate_values().is_err());
    }
}

#[test]
fn donor_budget_uses_the_working_extent_and_preserves_quality() {
    use crate::render::{Scale, WorkingGrid};

    const LIMIT: u32 = 1 << 20;
    let mut native = Prepared::default();
    native.params.extent = [2049, 2048];
    native.params.area = [2, 2, 2046, 2045];
    for (extent, step) in [
        ([1024, 1024], 1),
        ([1025, 1024], 2),
        ([2048, 2048], 2),
        ([2049, 2048], 4),
    ] {
        assert_eq!(donor_step(extent, Some(LIMIT)), step);
        assert_eq!(donor_step(extent, None), 1);
    }
    let reduced = WorkingGrid::new([2049, 2048], Scale::new(4).unwrap(), 1).unwrap();
    let speed = native.clone().with_donor_limit(Some(LIMIT));
    let quality = native.clone();
    assert_ne!(speed.key(), quality.key());
    assert_eq!(speed.processing_params().donor_step, 4);
    assert_eq!(speed.processing_params().donor_columns, 513);
    let reduced_speed = speed.on_grid(Some(reduced));
    let reduced_quality = native.on_grid(Some(reduced));
    assert_eq!(reduced_speed.processing_params().donor_step, 1);
    assert_eq!(reduced_speed.processing_params().donor_columns, 513);
    assert_eq!(reduced_speed.key(), reduced_quality.key());
}

#[test]
#[ignore = "gpu"]
fn sampled_donors_restore_clipped_pixels_between_sampling_points() {
    let gpu = Context::test();
    let [w, h] = [65u32, 47u32];
    let mut flags = vec![0; (w * h) as usize];
    let clipped = (w * 20 + 20) as usize;
    flags[clipped..clipped + 2].fill(1);
    let mut prepared = Prepared {
        params: Params {
            extent: [w, h],
            area: [2, 2, w - 3, h - 3],
            value: [7000., 0., 0., 0.],
            donor_step: 0,
            donor_columns: 0,
        },
        flags: Some(pack_clipping(&flags).into()),
        grid: None,
        donor_limit: None,
    };
    let samples: Vec<f32> = (0..w * h)
        .flat_map(|p| {
            let sampled = (p % w) % 4 == 2 && (p / w) % 4 == 2;
            [3000., 3000., if sampled { 1500. } else { 750. }]
        })
        .collect();
    let input = gpu.upload("Donor sampling fixture", &samples).unwrap();
    // 300 sites puts 65 x 47 on a step of 4; no limit uses every pixel.
    for (limit, step) in [(Some(300), 4), (None, 1)] {
        prepared.donor_limit = limit;
        assert_eq!(prepared.processing_params().donor_step, step);
        let restored = apply(&gpu, Some(&input), &prepared, false).pixels.unwrap();
        let pixels = gpu.readback(&restored).unwrap();
        let rgb = bytemuck::cast_slice::<u8, f32>(&pixels);
        assert_eq!(&rgb[clipped * 3..clipped * 3 + 2], &[3000., 3000.]);
        let blue = rgb[clipped * 3 + 2];
        if step == 4 {
            assert_eq!(blue, 1500.);
        } else {
            assert!((750. ..850.).contains(&blue));
        }
    }
}

#[test]
#[ignore = "gpu"]
fn deferred_clipping_uses_the_working_grid_and_overwrites_recycled_storage() {
    use crate::graph::contract::check_allocation_with_clipping;
    use crate::render::{Scale, WorkingGrid};

    fn check<T>(
        gpu: &Context,
        kind: &'static str,
        node: &impl PreparedNode<Output = Image<T>>,
        inputs: &[(&ReadGuard, [u32; 2])],
        prepared: &Prepared,
        expected: &ReadGuard,
        dispatches: u64,
    ) {
        let device = gpu.executor();
        let extent = prepared.extent();
        let before = device.activity();
        let actual =
            check_allocation_with_clipping(device, kind, node, extent, inputs, &[true], &|grid| {
                assert_eq!(grid.unwrap().extent, extent);
                Ok(prepared.flags.clone().unwrap())
            });
        let work = device.activity().since(before);
        assert_eq!(work.dispatches, dispatches);
        assert_eq!(work.submissions, work.dispatches);
        assert!(work.reused_bytes >= u64::from(extent[0]) * u64::from(extent[1]) * 4);
        assert!(gpu.readback(actual.buffer()).unwrap() == gpu.readback(expected).unwrap());
    }

    let gpu = Context::test();
    let device = gpu.executor();
    // Odd cell count exercises the last packed word and a partial donor block.
    let grid = WorkingGrid::new([1057, 1001], Scale::new(2).unwrap(), 1).unwrap();
    let cells = (grid.extent[0] * grid.extent[1]) as usize;
    let mut flags = vec![0; cells];
    flags[cells / 2] = 7;
    let prepared = Prepared {
        params: Params {
            extent: grid.native,
            area: [2, 2, grid.native[0] - 3, grid.native[1] - 3],
            value: [7000., 0., 0., 0.],
            ..Default::default()
        },
        grid: Some(grid),
        flags: Some(pack_clipping(&flags).into()),
        donor_limit: None,
    };
    let input = gpu
        .upload("Highlight layers", &[3000_f32, 3000., 1500.].repeat(cells))
        .unwrap();
    let expected = apply(&gpu, Some(&input), &prepared, true);
    let deferred = Arc::new(prepared.clone().on_grid(Some(grid)));
    let _reuse = device.reuse_scope();
    device.drop_spare();
    let dirty = [(); 4].map(|_| {
        gpu.upload("Dirty highlight plane", &vec![f32::NAN; cells])
            .unwrap()
    });
    drop(dirty);
    check(
        &gpu,
        "Highlights",
        &deferred,
        &[(&input, grid.extent)],
        &prepared,
        expected.pixels.as_ref().unwrap(),
        11,
    );
    check(
        &gpu,
        "HighlightDensity",
        &Density(deferred),
        &[],
        &prepared,
        expected.density.as_ref().unwrap(),
        3,
    );
}

#[test]
#[ignore = "gpu"]
fn gpu_threshold_changes_only_brightness_blend_and_keeps_density_and_input() {
    let gpu = Context::test();
    let count = 64 * 128;
    let mut prepared = Prepared {
        grid: None,
        donor_limit: None,
        params: Params {
            extent: [64, 128],
            donor_step: 0,
            donor_columns: 0,
            area: [8, 2, 48, 97],
            value: [5500., 1., 0., 0.],
        },
        // No valid blue donors: the correction table stays empty, making the
        // expected brightness blend independent of the donor implementation.
        flags: Some(pack_clipping(&vec![7; count as usize]).into()),
    };
    let mut reference_density = None;
    {
        let samples = [8000_f32, 6500., 5000.].repeat(count as usize);
        let input = gpu.upload("Threshold fixture", &samples).unwrap();
        for ev in [-2_f32, -1., 0., 0.25, 1., 2.] {
            let threshold = 5500. * ev.exp2();
            prepared.params.value[0] = threshold;
            let result = apply(&gpu, Some(&input), &prepared, true);
            let density = gpu.readback(result.density.as_ref().unwrap()).unwrap();
            assert_eq!(
                density,
                *reference_density.get_or_insert_with(|| density.clone())
            );
            let pixels = gpu.readback(result.pixels.as_ref().unwrap()).unwrap();
            let actual = bytemuck::cast_slice::<u8, f32>(&pixels);
            let p = 40 * 64 + 20;
            let den = bytemuck::cast_slice::<u8, f32>(&density)[p];
            assert_eq!(den, 1.);
            let brightness = 8000_f32 * (2. / 3.) + 6500_f32 * (1. / 3.);
            let bright = ((brightness - threshold) / 1000.).clamp(0., 1.);
            let weight = ((bright * bright + den * den) * 0.5).sqrt();
            let expected = [
                8000.,
                (1. - weight) * 6500. + weight * 8000.,
                (1. - weight) * 5000. + weight * 8000.,
            ];
            for (actual, expected) in actual[p * 3..][..3].iter().zip(expected) {
                assert!((actual - expected).abs() < 0.004, "EV={ev}");
            }
            assert_eq!(&actual[..3], &samples[..3], "outside work area changed");
            assert_eq!(
                gpu.readback(&input).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&samples)
            );
        }
    }
}

#[test]
#[ignore = "gpu"]
fn donor_bins_keep_integer_boundaries_and_adjacent_floats_distinct() {
    let gpu = Context::test();
    let around = |value: f32| {
        [
            f32::from_bits(value.to_bits() - 1),
            value,
            f32::from_bits(value.to_bits() + 1),
        ]
    };
    let mut rgb: Vec<f32> = around(50.)
        .into_iter()
        .chain(around(70.))
        .flat_map(|red| [red, 100., 10.])
        .collect();
    rgb.extend([
        297.484_3,
        12345.6,
        10.,
        2_295.820_8,
        2_387.653_6,
        10.,
        2_510.251_7,
        2_824.033_4,
        10.,
        1_885.496_5,
        2223.919,
        10.,
        2_007.869_8,
        2_294.708_5,
        10.,
        2_956.256,
        2_798.288_8,
        10.,
    ]);
    // Compare the rounded f32 operands as an exact f64 ratio, independent of the GPU guard.
    let expected: Vec<u32> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| f64::from(c[0] * 255.) / f64::from(c[0] + c[1]))
        .map(|ratio| ratio.floor() as u32)
        .collect();
    assert_eq!(
        expected,
        [84, 85, 85, 104, 105, 105, 5, 124, 119, 116, 118, 130]
    );
    let input = gpu.upload("Boundary RGB", &rgb).unwrap();
    let donors = gpu
        .upload("Boundary donors", &(0_u32..12).collect::<Vec<_>>())
        .unwrap();
    let counts = gpu.upload("Boundary donor total", &[0_u32, 12]).unwrap();
    let mut marks = gpu.storage("Boundary bins", 12 * 4).unwrap();
    let mut histogram = gpu.storage("Boundary histogram", 256 * 4).unwrap();
    gpu.dispatch(
        shader::BIN_HISTOGRAM,
        &mut [
            (5, Read(&input)),
            (6, Write(marks.write())),
            (7, Read(&counts)),
            (8, Read(&donors)),
            (11, Write(histogram.write())),
        ],
        [1, 1],
    );
    let bytes = gpu.readback(&marks).unwrap();
    assert_eq!(bytemuck::cast_slice::<u8, u32>(&bytes), expected.as_slice());
}

#[test]
#[ignore = "gpu"]
fn donor_bin_grouping_is_stable_across_blocks_partial_tail_and_empty_bins() {
    let gpu = Context::test();
    let rgb: Vec<f32> = (0..8192)
        .flat_map(|i| {
            let red = if i % 16 != 0 {
                128.
            } else {
                match i / 16 % 5 {
                    0 => f32::from_bits(64_f32.to_bits() - 1),
                    1 => 64.,
                    2 => f32::from_bits(64_f32.to_bits() + 1),
                    3 => 4.,
                    _ => 1024.,
                }
            };
            // Exact binary ratios isolate the ordered sum from division accuracy.
            // Large and small terms make reassociation observably different.
            [red * 32., 4096., if i % 4 == 0 { 1. } else { 32768. }]
        })
        .collect();
    let ids: Vec<u32> = (0..2053).map(|i| i * 3).collect();
    let bucket = |p: u32| {
        let c = &rgb[p as usize * 3..][..3];
        (f64::from(c[0] * 255.) / f64::from(c[0] + c[1])).floor() as u32
    };
    let mut expected = ids.clone();
    expected.sort_by_key(|p| bucket(*p));
    let input = gpu.upload("Bin RGB", &rgb).unwrap();
    let donors = gpu.upload("Bin donors", &ids).unwrap();
    let mut totals = [0_u32; 33];
    totals[32] = ids.len() as u32;
    let counts = gpu.upload("Bin donor total", &totals).unwrap();
    let mut marks = gpu.storage("Reused bin scratch", 8192 * 4).unwrap();
    let mut histogram = gpu.storage("Bin histograms", 32 * 256 * 4).unwrap();
    let mut starts = gpu.storage("Bin offsets", 257 * 4).unwrap();
    let mut sorted = gpu.storage("Stable bin output", 8192 * 4).unwrap();
    let mut lookup = gpu
        .upload("Ordered bin sums and counts", &[123_f32; 512])
        .unwrap();
    gpu.dispatch(
        shader::BIN_HISTOGRAM,
        &mut [
            (5, Read(&input)),
            (6, Write(marks.write())),
            (7, Read(&counts)),
            (8, Read(&donors)),
            (11, Write(histogram.write())),
        ],
        [32, 1],
    );
    gpu.dispatch(
        shader::BIN_PREFIX,
        &mut [
            (7, Read(&counts)),
            (11, Write(histogram.write())),
            (12, Write(starts.write())),
        ],
        [1, 1],
    );
    gpu.dispatch(
        shader::BIN_SCATTER,
        &mut [
            (6, Read(&marks)),
            (7, Read(&counts)),
            (8, Read(&donors)),
            (10, Write(sorted.write())),
            (11, Read(&histogram)),
            (12, Read(&starts)),
        ],
        [32, 1],
    );
    let bytes = gpu.readback(&sorted).unwrap();
    assert_eq!(
        &bytemuck::cast_slice::<u8, u32>(&bytes)[..ids.len()],
        expected
    );
    let bytes = gpu.readback(&starts).unwrap();
    for (b, &start) in bytemuck::cast_slice::<u8, u32>(&bytes).iter().enumerate() {
        assert_eq!(
            start as usize,
            ids.iter().filter(|p| bucket(**p) < b as u32).count()
        );
    }
    let bytes = gpu.readback(&marks).unwrap();
    assert_eq!(
        &bytemuck::cast_slice::<u8, u32>(&bytes)[..ids.len()],
        ids.iter().map(|p| bucket(*p)).collect::<Vec<_>>()
    );
    gpu.dispatch(
        shader::CORRECTION_TABLE,
        &mut [
            (5, Read(&input)),
            (9, Write(lookup.write())),
            (10, Read(&sorted)),
            (12, Read(&starts)),
        ],
        [256, 1],
    );
    let mut expected_table = [0_f32; 512];
    for &id in &ids {
        let c = &rgb[id as usize * 3..][..3];
        let b = bucket(id) as usize;
        expected_table[b] += c[2] / c[1];
        expected_table[256 + b] += 1.;
    }
    assert!(expected_table[256 + 127] > 128.);
    let bytes = gpu.readback(&lookup).unwrap();
    assert_eq!(bytes, bytemuck::cast_slice::<f32, u8>(&expected_table));
}

#[test]
fn camera_saturation_maps_preserve_original_positions_and_validate_coverage() {
    let mut m = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [8, 8],
        Default::default(),
    );
    let matrix = |values: Vec<f64>| Matrix {
        encoding: MatrixEncoding::Uint32,
        representation: "u32",
        dimensions: vec![values.len()],
        values,
    };
    m.calibration
        .matrices
        .insert("SatMapR".into(), matrix(vec![1., 2., 61.]));
    m.calibration
        .matrices
        .insert("SatMapFullG".into(), matrix(vec![2., 7.]));
    m.calibration
        .matrices
        .insert("SatMapB".into(), matrix(vec![64.]));
    let flags = saturation(&m).unwrap();
    assert_eq!(&flags[..8], &[0, 4, 6, 0, 0, 0, 0, 2]);
    m.calibration.matrices.get_mut("SatMapR").unwrap().values[2] = 60.;
    assert!(saturation(&m).is_err());
    m.calibration.matrices.remove("SatMapR");
    assert!(saturation(&m).is_err());
}
#[test]
#[ignore = "gpu originals"]
fn highlight_density_inspection_skips_photographic_prefix_and_retains_original_provenance() {
    use crate::{
        inspection::Content,
        render::{Engine, RenderRequest},
        source::Source,
    };
    let path = crate::test_originals().join("sunlit-red-flower.x3f");
    let mut source = Source::open(path).unwrap();
    let metadata = std::sync::Arc::make_mut(&mut source.metadata);
    metadata.calibration.lists.clear(); // No WB/color choices are needed to inspect original flags.
    metadata.calibration.matrices.remove("BadnessTable");
    let settings = RenderRequest::new("missing WB", "missing mode");
    let engine = Engine::new().unwrap();
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    let artifacts = engine
        .render_artifacts(&source, &settings, &["highlight.density"], &mut profile)
        .unwrap();
    assert!(!profile.host.iter().any(|t| [
        "prepare black",
        "prepare calibration",
        "prepare repair records",
        "prepare reference noise",
        "prepare color matrix"
    ]
    .contains(&t.stage)));
    if engine
        .device()
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY)
    {
        assert_eq!(profile.gpu.len(), 3);
    }
    let Content::Image(image) = &artifacts[0].content else {
        panic!()
    };
    assert_eq!(
        image.description.layout,
        crate::image::Layout::Scalar32Float
    );
    let gpu = crate::gpu::Gpu::from_device(
        engine.device().clone(),
        engine.queue().clone(),
        "test".into(),
    );
    let before = gpu.readback(image.buffer()).unwrap();
    let values = bytemuck::cast_slice::<u8, f32>(&before);
    assert!(values.iter().all(|v| (0. ..=1.).contains(v)));
    assert!(values.contains(&1.));
    let mut changed = settings;
    changed.recipe.highlight_threshold_ev = Some(1.);
    engine
        .render_artifacts(
            &source,
            &changed,
            &["highlight.density"],
            &mut Profile::default(),
        )
        .unwrap();
    assert!(
        gpu.readback(image.buffer()).unwrap() == before,
        "retained original clipping density changed"
    );
}

#[test]
#[ignore = "gpu"]
fn gpu_highlight_restoration_keeps_saturation_and_density() {
    let f = fixture!("highlight.json");
    let w = f["width"].as_u64().unwrap() as u32;
    let h = f["height"].as_u64().unwrap() as u32;
    let raw = values(&f["flags"]);
    let flags: Vec<_> = raw
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| (c[0] as u32) * 4 + (c[1] as u32) * 2 + c[2] as u32)
        .collect();
    let p = Prepared {
        grid: None,
        donor_limit: None,
        params: Params {
            extent: [w, h],
            donor_step: 0,
            donor_columns: 0,
            area: values(&f["area"])
                .into_iter()
                .map(|v| v as u32)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap(),
            value: [5500., 1., 0., 0.],
        },
        flags: Some(pack_clipping(&flags).into()),
    };
    let gpu = Context::test();
    {
        let samples: Vec<_> = values(&f["input"]).into_iter().map(|v| v as f32).collect();
        let input = gpu.upload("Immutable highlight fixture", &samples).unwrap();
        let result = apply(&gpu, Some(&input), &p, true);
        let floats =
            |buffer| bytemuck::cast_slice::<u8, f32>(&gpu.readback(buffer).unwrap()).to_vec();
        let output = floats(result.pixels.as_ref().unwrap());
        let density = floats(result.density.as_ref().unwrap());
        if test_fixtures::updating() {
            test_fixtures::update("highlight.json", |f| {
                f["output"] = serde_json::json!(output);
                f["density"] = serde_json::json!(density);
            });
        } else {
            test_fixtures::assert_near("sample", &output, &f["output"], ADAPTER_TOLERANCE);
            test_fixtures::assert_near("density", &density, &f["density"], 0.000001);
        }
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&samples)
        );
    }
    let result = apply(&gpu, None, &p, true);
    assert!(result.pixels.is_none());
    assert!(result.density.is_some());
}

#[test]
fn reduced_sensor_padding_keeps_highlight_halo_inside_the_original() {
    let mut metadata = threshold_metadata();
    metadata
        .calibration
        .matrices
        .get_mut("ActiveImageArea")
        .unwrap()
        .values[3] = 110.;
    metadata.redescribe();
    let prepared = prepare(&metadata, None).unwrap();
    assert_eq!(prepared.params.area, [8, 2, 48, 125]);
    // A photograph that passes the stored rows has no window, so no record.
    metadata
        .calibration
        .matrices
        .get_mut("ActiveImageArea")
        .unwrap()
        .values[3] = 128.;
    let stored = metadata.record.extent.stored;
    assert!(crate::nodes::sensor::merrill_areas::window(&metadata, stored).is_err());
}

#[test]
#[ignore = "gpu"]
fn preview_original_clipping_survives_averaging() {
    use crate::{
        nodes::sensor::pool,
        render::{Scale, WorkingGrid},
    };
    let gpu = Context::test();
    let extent = [64u32, 64u32];
    let count = 64 * 64;
    for divisor in [2, 4, 8, 16] {
        let grid = WorkingGrid::new(extent, Scale::new(divisor).unwrap(), 8)
            .unwrap()
            .with_halo(4)
            .unwrap();
        let pooling = pool::Prepared::new(extent, divisor, grid.scale, pool::Signal::Rgb)
            .unwrap()
            .with_extent(grid.extent)
            .unwrap()
            .with_origin(grid.origin);
        for saturated_cell in [false, true] {
            let mut pixels = [5000f32, 5000., 4000.].repeat(count as usize);
            let mut flags = vec![0u32; (grid.extent[0] * grid.extent[1]) as usize];
            let first = 16u32;
            let end = if saturated_cell {
                first + divisor
            } else {
                first + 1
            };
            for y in first..end {
                for x in first..end {
                    let p = (y * 64 + x) as usize;
                    pixels[3 * p + 2] = 12000.;
                }
            }
            let source = gpu.upload("Calibrated source", &pixels).unwrap();

            let input = pool::apply(&gpu, &source, &pooling, &mut Profile::default()).unwrap();
            let cell = ((first / divisor + grid.origin[1]) * grid.extent[0]
                + first / divisor
                + grid.origin[0]) as usize;
            flags[cell] = 1;
            let before = gpu.readback(&input).unwrap();
            let recovery = Prepared {
                params: Params {
                    extent: [64, 64],
                    donor_step: 0,
                    donor_columns: 0,
                    area: [2, 2, 61, 61],
                    value: [20000., 0., 0., 0.],
                },
                flags: Some(pack_clipping(&flags).into()),
                grid: Some(grid),
                donor_limit: None,
            };
            let actual = apply(&gpu, Some(&input), &recovery, false).pixels.unwrap();
            let bytes = gpu.readback(&actual).unwrap();
            let values: &[f32] = bytemuck::cast_slice(&bytes);
            let p = ((16 / divisor + grid.origin[1]) * grid.extent[0]
                + 16 / divisor
                + grid.origin[0]) as usize;
            assert!(
                (values[3 * p + 2] - 4000.).abs() < 0.1,
                "divisor {divisor}, whole cell {saturated_cell}: {}",
                values[3 * p + 2]
            );
            assert_eq!(gpu.readback(&input).unwrap(), before);
            assert_eq!(
                gpu.readback(&source).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&pixels)
            );
            assert!(values.iter().all(|v| v.is_finite()));
        }
    }
}

#[test]
fn original_clipping_projects_runs_points_partial_cells_and_halos() {
    use crate::render::{Scale, WorkingGrid};
    let mut m = threshold_metadata();
    m.record.extent.stored[0] = 63;
    m.record.extent.stored[1] = 127;
    let count = m.width() * m.height();
    for c in ["R", "G", "B"] {
        m.calibration
            .matrices
            .get_mut(&format!("SatMap{c}"))
            .unwrap()
            .values = vec![count as f64];
    }
    let points = [0usize, 3, 62, 65, 16 * 63 + 17, count - 1];
    let mut runs = Vec::new();
    let mut start = 0;
    for p in points {
        runs.extend([(p - start) as f64, 1.]);
        start = p + 1;
    }
    runs.push((count - start) as f64);
    m.calibration.matrices.get_mut("SatMapR").unwrap().values = runs;
    m.calibration.matrices.remove("SatMapB");
    m.calibration.matrices.insert(
        "SatMapFullB".into(),
        Matrix {
            encoding: MatrixEncoding::Uint32,
            representation: "fixture",
            dimensions: vec![3],
            values: vec![3., 64., (count - 1) as f64],
        },
    );
    let native = saturation(&m).unwrap();
    assert_eq!(native[3], 5);
    for divisor in [2, 4, 8, 16, 64, 1 << 31] {
        let grid = WorkingGrid::new([63, 127], Scale::new(divisor).unwrap(), 8)
            .unwrap()
            .with_halo(4)
            .unwrap();
        let packed = clipping(&m, Some(grid)).unwrap();
        let cells = (grid.extent[0] * grid.extent[1]) as usize;
        let actual: Vec<u32> = (0..cells).map(|cell| clipping_at(&packed, cell)).collect();
        let mut expected = vec![0u32; actual.len()];
        for (y, row) in native.chunks(m.width()).enumerate() {
            for (x, &flag) in row.iter().enumerate() {
                let xx = x as u32 / divisor + grid.origin[0];
                let yy = y as u32 / divisor + grid.origin[1];
                expected[(yy * grid.extent[0] + xx) as usize] |= flag;
            }
        }
        for y in 0..grid.extent[1] {
            for x in 0..grid.extent[0] {
                let xx = x.saturating_sub(grid.origin[0]).min(grid.logical[0] - 1) + grid.origin[0];
                let yy = y.saturating_sub(grid.origin[1]).min(grid.logical[1] - 1) + grid.origin[1];
                expected[(y * grid.extent[0] + x) as usize] =
                    expected[(yy * grid.extent[0] + xx) as usize];
            }
        }
        assert_eq!(actual, expected, "divisor {divisor}");
        assert_eq!(actual.len(), (grid.extent[0] * grid.extent[1]) as usize);
    }
}
