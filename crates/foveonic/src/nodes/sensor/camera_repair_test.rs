//! Regresses complete camera list order, raw-signal detection, packed cluster matching, and the reported dark flower defect.

use super::*;
use crate::gpu::shader::sensor::{camera_repair as camera, cluster_repair as cluster};
use crate::gpu::Binding::{Read, Write};
use crate::render::{prepare_merrill_repair as prepare, RepairThreshold as Threshold};
use crate::source::{Matrix, MatrixEncoding, Metadata};
use crate::test_fixtures::{self, fixture};
use crate::{gpu::Context, graph::contract::check_allocation, profile::Profile};
fn matrix(dimensions: Vec<usize>, values: Vec<f64>, encoding: MatrixEncoding) -> Matrix {
    Matrix {
        dimensions,
        values,
        encoding,
        representation: "fixture",
    }
}
fn metadata(
    w: usize,
    h: usize,
    main: Vec<f64>,
    jpeg: Vec<f64>,
    model: Vec<f64>,
    words: Vec<f64>,
) -> Metadata {
    Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [w as u32, h as u32],
        Default::default(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [
            (
                "BadPixelsF20".into(),
                matrix(vec![3, main.len() / 3], main, MatrixEncoding::Uint16),
            ),
            (
                "Jpeg_BadClusters".into(),
                matrix(vec![3, jpeg.len() / 3], jpeg, MatrixEncoding::Uint32),
            ),
            (
                "ColorNoiseModel".into(),
                matrix(vec![3, 3], model, MatrixEncoding::Float32),
            ),
            (
                "BadClustersF20".into(),
                matrix(vec![words.len(), 1], words, MatrixEncoding::Uint32),
            ),
        ]
        .into(),
        ..Default::default()
    })
}
fn numbers(v: &serde_json::Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}
fn rows(v: &serde_json::Value) -> Vec<f64> {
    v.as_array().unwrap().iter().flat_map(numbers).collect()
}
fn fixture() -> (Metadata, serde_json::Value) {
    let f = fixture!("complete-camera-repair.json");
    (
        metadata(
            f["width"].as_u64().unwrap() as usize,
            f["height"].as_u64().unwrap() as usize,
            rows(&f["main"]),
            rows(&f["jpeg"]),
            numbers(&f["model"]),
            numbers(&f["cluster_words"]),
        ),
        f,
    )
}
fn assert_phase_dependencies(p: &Prepared) {
    let w = p.params.source[0];
    let h = p.params.source[1];
    let base = p.params.selection[2] as usize;
    let mut assigned = vec![None; base];
    let mut end = 0;
    for (level, phase) in p.phases.iter().enumerate() {
        assert_eq!(phase[0] as usize, end);
        end += phase[1] as usize;
        for &index in &p.repair_order[phase[0] as usize..end] {
            assert!(assigned[index as usize].replace(level).is_none());
        }
    }
    assert_eq!(end, p.repair_order.len());
    let mut previous = std::collections::HashMap::<u32, usize>::new();
    for (index, r) in p.records[..base].iter().enumerate() {
        let x = r[0] % w;
        let y = r[0] / w;
        let selected = ((r[1] >> 8) & 15) >= p.params.selection[0]
            && r[1] & 255 != 0
            && x >= 2
            && y >= 2
            && x < w - 1
            && y < h - 1;
        if !selected {
            assert!(assigned[index].is_none());
            continue;
        }
        let level = assigned[index].expect("eligible record missing from schedule");
        for dy in -1_i32..=1 {
            for dx in -1_i32..=1 {
                let q = (y as i32 + dy) as u32 * w + (x as i32 + dx) as u32;
                if let Some(old) = previous.get(&q) {
                    assert!(*old < level, "neighbor/duplicate/anti-dependency reordered");
                }
            }
        }
        previous.insert(r[0], level);
    }
}
#[test]
fn phases_preserve_neighbors_duplicates_anti_dependencies_and_skip_invalid_records() {
    let params = Params {
        source: [10, 10, 9, 0],
        selection: [2, 999, 9, 0],
        ..Default::default()
    };
    let records = vec![
        [33, 0x43ff],
        [77, 0x43ff],
        [34, 0x43ff],
        [33, 0x43ff],
        [43, 0x43ff],
        [31, 0x43ff],
        [76, 0x43ff],
        [99, 0x43ff],
        [55, 0x4300],
    ];
    let (order, phases) = prepare_phases(&params, &records);
    assert_eq!(order, [0, 1, 2, 6, 3, 4]);
    assert_eq!(phases, [[0, 2], [2, 2], [4, 1], [5, 1]]);
    let p = Prepared {
        params,
        records: records.into(),
        repair_order: order.into(),
        phases: phases.into(),
        ..Default::default()
    };
    assert_phase_dependencies(&p);
}
#[test]
#[ignore = "gpu"]
fn capped_integer_prefixes_match_ordered_counts_across_blocks_and_partial_tails() {
    let gpu = Context::test();
    for n in [1_u32, 255, 256, 257, 777] {
        for capacity in [0_u32, 7, 999] {
            let p = Params {
                source: [64, 64, n, 0],
                selection: [0, capacity, n, 0],
                ..Default::default()
            };
            let uniform = gpu.uniform(&p).unwrap();
            let masks: Vec<u32> = (0..n)
                .map(|i| [0, 255, 0, 3, 1, 128, 15][i as usize % 7])
                .collect();
            let input = gpu.upload("Prefix integer mask fixture", &masks).unwrap();
            let mut local = gpu
                .storage("Local prefix fixture", u64::from(n) * 4)
                .unwrap();
            let mut blocks = gpu
                .storage("Block prefix fixture", u64::from(n.div_ceil(256)) * 4)
                .unwrap();
            let mut records = gpu
                .storage(
                    "Final capped counter fixture",
                    u64::from(n + capacity + 1) * 8,
                )
                .unwrap();
            gpu.dispatch(
                camera::DETECTION_PREFIX,
                &mut [
                    (2, Read(&uniform)),
                    (4, Read(&input)),
                    (5, Write(local.write())),
                    (8, Write(blocks.write())),
                ],
                [n.div_ceil(256), 1],
            );
            gpu.dispatch(
                camera::DETECTION_BLOCK_PREFIX,
                &mut [
                    (1, Write(records.write())),
                    (2, Read(&uniform)),
                    (8, Write(blocks.write())),
                ],
                [1, 1],
            );
            let local_bytes = gpu.readback(&local).unwrap();
            let local = bytemuck::cast_slice::<u8, u32>(&local_bytes);
            let block_bytes = gpu.readback(&blocks).unwrap();
            let offsets = bytemuck::cast_slice::<u8, u32>(&block_bytes);
            let bytes = gpu.readback(&records).unwrap();
            let records = bytemuck::cast_slice::<u8, [u32; 2]>(&bytes);
            let mut count = 0;
            for (i, mask) in masks.iter().enumerate() {
                assert_eq!((local[i] + offsets[i / 256]).min(capacity), count);
                count = (count + mask.count_ones()).min(capacity);
            }
            assert_eq!(records[(n + capacity) as usize], [count, 0]);
        }
    }
}

#[test]
#[ignore = "originals"]
fn original_metadata_repair_dependency_phase_counts() {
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
        for threshold in [
            Threshold::Camera,
            Threshold::Manual(0),
            Threshold::Manual(4),
        ] {
            let p = prepare(&source.metadata, threshold).unwrap();
            assert_phase_dependencies(&p);
            println!(
                "{name}: selected {} phase_count {}",
                p.repair_order.len(),
                p.phases.len()
            );
        }
    }
}

#[test]
fn repair_tables_are_counted_once_across_parameters_and_key() {
    use crate::recipe::RetainedBytes;

    let (metadata, _) = fixture();
    let prepared = prepare(&metadata, Threshold::Manual(2)).unwrap();
    let key = prepared.parameter_key();
    let mut key_only = RetainedBytes::default();
    key.account(&mut key_only);

    let mut parameters_first = RetainedBytes::default();
    prepared.visit(&mut parameters_first);
    assert!(parameters_first.bytes() > 0);
    key.account(&mut parameters_first);
    assert_eq!(parameters_first.bytes(), key_only.bytes());

    prepared.visit(&mut key_only);
    assert_eq!(key_only.bytes(), parameters_first.bytes());
}

#[test]
fn preparation_preserves_full_low_badness_lists_and_cluster_quality_order() {
    let (m, _) = fixture();
    let p = prepare(&m, Threshold::Manual(2)).unwrap();
    assert_eq!(p.params.source, [64, 64, 6, 5]);
    assert_eq!(p.params.selection, [2, 999, 11, 0]);
    assert!(p.recorded_pixels().eq(p.records[..11].iter().map(|r| r[0])));
    assert_eq!(p.records[1], p.records[2]);
    assert_eq!(p.records[1][1], 0x40df);
    assert_eq!(p.clusters.len(), 2);
    assert_eq!(p.clusters[0].indices[1], 6);
    for cluster in p.clusters.iter() {
        let start = cluster.indices[0] as usize;
        let end = start + cluster.indices[1] as usize;
        assert!(p.members[start..end].windows(2).all(|m| m[0][2] >= m[1][2]));
    }
    let mut no_jpeg = m.clone();
    no_jpeg.calibration.matrices.remove("Jpeg_BadClusters");
    assert_eq!(
        prepare(&no_jpeg, Threshold::Manual(2))
            .unwrap()
            .params
            .source[3],
        0
    );
    let mut malformed = m.clone();
    malformed
        .calibration
        .matrices
        .get_mut("BadClustersF20")
        .unwrap()
        .values
        .pop();
    assert!(prepare(&malformed, Threshold::Manual(2)).is_err());
    let mut malformed = m.clone();
    malformed
        .calibration
        .matrices
        .get_mut("BadClustersF20")
        .unwrap()
        .values[4] = 0.;
    assert!(prepare(&malformed, Threshold::Manual(2)).is_err());
    let mut malformed = m;
    malformed
        .calibration
        .matrices
        .get_mut("ColorNoiseModel")
        .unwrap()
        .values[0] = f64::INFINITY;
    assert!(prepare(&malformed, Threshold::Manual(2)).is_err());
}
#[test]
#[ignore = "gpu"]
fn cooperative_cluster_search_preserves_first_tie_and_empty_search() {
    let gpu = Context::test();
    let mut pixels = [10_f32, 20., 30.].repeat(96);
    pixels[13 * 3..13 * 3 + 3].copy_from_slice(&[111., 222., 333.]);
    pixels[14 * 3..14 * 3 + 3].copy_from_slice(&[999., 888., 777.]);
    let clusters = gpu
        .upload(
            "Tie cluster",
            &[Cluster {
                rect: [0, 0, 12, 8],
                indices: [0, 1, 0, 0],
            }],
        )
        .unwrap();
    let members = gpu.upload("Tie member", &[[69_u32, 69, 0, 0]]).unwrap();
    let params = gpu.uniform(&[12_u32, 8, 0, 0]).unwrap();
    for (known, expected) in [(256_u32, [111_f32, 222., 333.]), (0, [0., 0., 0.])] {
        let mut output = gpu.upload("Tie pixels", &pixels).unwrap();
        let mut masks = gpu.upload("Tie masks", &[known; 96]).unwrap();
        gpu.dispatch(
            cluster::MAIN,
            &mut [
                (0, Write(output.write())),
                (1, Read(&clusters)),
                (2, Read(&members)),
                (3, Write(masks.write())),
                (4, Read(&params)),
            ],
            [1, 1],
        );
        let bytes = gpu.readback(&output).unwrap();
        let values = bytemuck::cast_slice::<u8, f32>(&bytes);
        assert_eq!(&values[69 * 3..69 * 3 + 3], &expected);
        assert_eq!(&values[13 * 3..13 * 3 + 3], &pixels[13 * 3..13 * 3 + 3]);
        let bytes = gpu.readback(&masks).unwrap();
        assert_eq!(bytemuck::cast_slice::<u8, u32>(&bytes)[69], known | 7);
    }
}

fn detect(gpu: &Context, original: &crate::gpu::ReadGuard, p: &Prepared) -> Scratch<[u32; 2]> {
    let [width, height, ..] = p.params.source;
    let extent = [width, height];
    let mut copies = Vec::new();
    let ctx = Run::kernel(gpu, extent, &mut copies);
    Detection::declare(&mut Builder::kernel(extent), p)
        .unwrap()
        .select_bad_reds(&ctx, ReadBinding::new(original), p)
        .unwrap()
        .0
}

#[test]
#[ignore = "gpu"]
fn gpu_complete_camera_keeps_raw_detection_lists_and_clusters() {
    let (m, f) = fixture();
    let p = std::sync::Arc::new(prepare(&m, Threshold::Manual(2)).unwrap());
    let gpu = Context::test();
    let raw: Vec<_> = numbers(&f["original"])
        .into_iter()
        .map(|v| v as f32)
        .collect();
    let original = gpu.upload("Immutable original fixture", &raw).unwrap();
    let mut repaired = Vec::new();
    // The gain 1 output is recorded; other gains must scale it.
    for gain in [1., 0., 1.3] {
        let samples: Vec<_> = numbers(&f["input"])
            .into_iter()
            .map(|v| v as f32 * gain)
            .collect();
        let input = gpu
            .upload("Immutable calibrated fixture", &samples)
            .unwrap();
        let [width, height, ..] = p.params.source;
        let extent = [width, height];
        let result = check_allocation(
            gpu.executor(),
            "Repair",
            &p,
            extent,
            &[(&input, extent), (&original, extent)],
            &[true],
        );
        let actual =
            bytemuck::cast_slice::<u8, f32>(&gpu.readback(result.buffer()).unwrap()).to_vec();
        if gain == 1. {
            repaired = actual.clone();
        }
        if !test_fixtures::updating() {
            let expected: Vec<_> = numbers(&f["output"])
                .iter()
                .map(|v| *v * f64::from(gain))
                .collect();
            test_fixtures::assert_near(
                &format!("gain {gain} sample"),
                &actual,
                &serde_json::json!(expected),
                0.004,
            );
        }
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&samples)
        );
        assert_eq!(
            gpu.readback(&original).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&raw)
        );
    }
    // Independently inspect runtime main overrides and the ordered dynamic list.
    let records = detect(&gpu, &original, &p);
    let bytes = gpu.readback(records.buffer()).unwrap();
    let r = bytemuck::cast_slice::<u8, [u32; 2]>(&bytes);
    let overrides: Vec<u32> = r[..p.params.selection[2] as usize]
        .iter()
        .map(|r| r[1] & 255)
        .collect();
    let base = p.params.selection[2] as usize;
    let detected: Vec<[u32; 3]> = r[base..base + r[base + 999][0] as usize]
        .iter()
        .map(|&[position, flags]| [position / 64, position % 64, flags])
        .collect();
    if test_fixtures::updating() {
        return test_fixtures::update("complete-camera-repair.json", |f| {
            f["output"] = serde_json::json!(repaired);
            f["overrides"] = serde_json::json!(overrides);
            f["detected"] = serde_json::json!(detected);
        });
    }
    assert_eq!(serde_json::json!(overrides), f["overrides"]);
    assert_eq!(serde_json::json!(detected), f["detected"]);
}
#[test]
#[ignore = "gpu"]
fn gpu_bad_red_detection_reserves_final_slot_and_preserves_exhausted_masks() {
    let m = metadata(
        32,
        32,
        [10., 10., 255.].repeat(150),
        vec![],
        vec![0.; 9],
        vec![],
    );
    let p = std::sync::Arc::new(prepare(&m, Threshold::Manual(2)).unwrap());
    let gpu = Context::test();
    let original = gpu
        .upload("Capacity raw signal", &[10_f32, 0., 0.].repeat(32 * 32))
        .unwrap();
    let input = gpu
        .upload(
            "Capacity calibrated output",
            &[30_f32, 20., 10.].repeat(32 * 32),
        )
        .unwrap();
    check_allocation(
        gpu.executor(),
        "Repair",
        &p,
        [32, 32],
        &[(&input, [32, 32]), (&original, [32, 32])],
        &[true],
    );
    let records = detect(&gpu, &original, &p);
    let bytes = gpu.readback(records.buffer()).unwrap();
    let records = bytemuck::cast_slice::<u8, [u32; 2]>(&bytes);
    assert_eq!(records[150 + 999], [999, 0]);
    assert!(records[..124].iter().all(|r| r[1] == 255));
    assert_eq!(records[124][1], 128);
    assert!(records[125..150].iter().all(|r| r[1] == 255));
    assert_eq!(records[150 + 998], [11 * 32 + 10, 0x43fd]);
}

#[test]
#[ignore = "gpu"]
fn gpu_jpeg_camera_list_repairs_reported_dark_block() {
    let f = fixture!("dark-defect.json");
    let jpeg: Vec<_> = f["jpeg_records"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| {
            [
                r[1].as_u64().unwrap() as f64 - 2012.,
                r[0].as_u64().unwrap() as f64 - 864.,
                u32::from_str_radix(r[2].as_str().unwrap().trim_start_matches("0x"), 16).unwrap()
                    as f64,
            ]
        })
        .collect();
    let m = metadata(9, 9, vec![], jpeg, vec![0.; 9], vec![]);
    let p = std::sync::Arc::new(prepare(&m, Threshold::Manual(2)).unwrap());
    let gpu = Context::test();
    let original = gpu
        .upload(
            "Original independent detector backing",
            &vec![0_f32; 9 * 9 * 3],
        )
        .unwrap();
    // The gain 1 output is recorded; other gains must scale it.
    for gain in [1., 0., 1.3] {
        let samples: Vec<_> = numbers(&f["before"])
            .into_iter()
            .map(|v| v as f32 * gain)
            .collect();
        let input = gpu
            .upload("Dark defect camera code fixture", &samples)
            .unwrap();
        let [width, height, ..] = p.params.source;
        let extent = [width, height];
        let result = check_allocation(
            gpu.executor(),
            "Repair",
            &p,
            extent,
            &[(&input, extent), (&original, extent)],
            &[true],
        );
        let actual =
            bytemuck::cast_slice::<u8, f32>(&gpu.readback(result.buffer()).unwrap()).to_vec();
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&samples)
        );
        assert!(
            gain == 0. || actual != samples,
            "gain {gain} left the block unrepaired"
        );
        if test_fixtures::updating() {
            return test_fixtures::update("dark-defect.json", |f| {
                f["after"] = serde_json::json!(actual);
            });
        }
        let expected: Vec<_> = numbers(&f["after"])
            .iter()
            .map(|v| v * f64::from(gain))
            .collect();
        test_fixtures::assert_near(
            &format!("gain {gain} sample"),
            &actual,
            &serde_json::json!(expected),
            0.002,
        );
    }
}
#[test]
#[ignore = "gpu originals"]
fn flower_dark_defect_is_restored_by_complete_camera_repair() {
    use crate::{
        inspection::Content,
        render::{Engine, RenderRequest},
        source::Source,
    };
    let path = crate::test_originals().join("sunlit-red-flower.x3f");
    let source = Source::open(path).unwrap();
    let gpu = Context::test();
    let engine = Engine::from_device(
        gpu.executor().device.clone(),
        gpu.executor().queue.clone(),
        gpu.executor().adapter_name.clone(),
    )
    .unwrap();
    let settings = RenderRequest::new("Sunlight", "Standard");
    let artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["calibration.layers", "repair.layers", "despeckle.layers"],
            &mut Profile::default(),
        )
        .unwrap();
    let data: Vec<_> = artifacts
        .iter()
        .map(|a| {
            let Content::Image(i) = &a.content else {
                panic!()
            };
            let bytes = gpu.readback(i.buffer()).unwrap();
            bytemuck::cast_slice::<u8, f32>(&bytes).to_vec()
        })
        .collect();
    let p = (2016 * source.metadata.width() + 868) * 3;
    // The JPEG-list fixture isolates that repair. The full sensor route must
    // also apply the overlapping cluster afterward.
    for (c, expected) in [392.66168, 406.26483, 328.91763].into_iter().enumerate() {
        assert!(
            (data[1][p + c] - expected).abs() < 0.01,
            "channel {c}: {} != {expected}",
            data[1][p + c]
        );
        assert!(data[1][p + c] > data[0][p + c] * 1.9);
        assert_eq!(data[1][p + c], data[2][p + c]);
    }
    let Content::Image(i) = &artifacts[0].content else {
        panic!()
    };
    assert_eq!(
        gpu.readback(i.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&data[0])
    );
}

#[test]
fn independent_cluster_batches_keep_overlapping_searches_in_order() {
    let mut original = Vec::new();
    for (i, rect) in [
        [0, 0, 10, 10],
        [30, 0, 10, 10],
        [5, 0, 10, 10],
        [35, 0, 10, 10],
        [12, 0, 10, 10],
    ]
    .into_iter()
    .enumerate()
    {
        original.push(Cluster {
            rect,
            indices: [0, 0, 0, i as u32],
        });
    }
    let (clusters, batches) = prepare_cluster_batches(&original);
    assert_eq!(batches, [[0, 2], [2, 2], [4, 1]]);
    let mut levels = vec![0; original.len()];
    for (level, &[start, count]) in batches.iter().enumerate() {
        for c in &clusters[start as usize..(start + count) as usize] {
            levels[c.indices[3] as usize] = level;
        }
    }
    for i in 0..original.len() {
        for j in 0..i {
            let a = original[i].rect;
            let b = original[j].rect;
            if a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
            {
                assert!(levels[j] < levels[i]);
            }
        }
    }
    let (clusters, batches) = prepare_cluster_batches(&[]);
    assert!(clusters.is_empty() && batches.is_empty());
}

#[test]
#[ignore = "gpu"]
fn independent_cluster_batches_match_ordered_dispatches() {
    let gpu = Context::test();
    let width = 160usize;
    let height = 96usize;
    let mut packed = PackedClusters::default();
    for (x, y) in [
        (16, 16),
        (64, 16),
        (112, 16),
        (20, 18),
        (68, 18),
        (116, 18),
        (40, 64),
        (88, 64),
        (136, 64),
    ] {
        packed
            .append(
                [width as u32, height as u32],
                [x, y, 2, 2],
                8,
                [[0, 0, 7], [1, 1, 2]].into_iter(),
            )
            .unwrap();
    }
    let (clusters, batches) = prepare_cluster_batches(&packed.clusters);
    assert!(batches.iter().any(|b| b[1] > 1));
    assert!(batches.len() > 1);
    let samples: Vec<f32> = (0..width * height * 3)
        .map(|i| ((i * 8191 + i / 17) % 4093) as f32 * 0.13)
        .collect();
    let run = |clusters: &[Cluster], batches: &[[u32; 2]]| {
        let mut output = gpu.upload("Cluster scheduling pixels", &samples).unwrap();
        let clusters = gpu
            .upload("Cluster scheduling descriptors", clusters)
            .unwrap();
        let members = gpu
            .upload("Cluster scheduling members", &packed.members)
            .unwrap();
        let mut masks = gpu
            .upload("Cluster scheduling masks", &packed.masks)
            .unwrap();
        for &[first, count] in batches {
            let uniform = gpu
                .uniform(&[width as u32, height as u32, first, 0])
                .unwrap();
            gpu.dispatch(
                cluster::MAIN,
                &mut [
                    (0, Write(output.write())),
                    (1, Read(&clusters)),
                    (2, Read(&members)),
                    (3, Write(masks.write())),
                    (4, Read(&uniform)),
                ],
                [count, 1],
            );
        }
        (
            gpu.readback(&output).unwrap(),
            gpu.readback(&masks).unwrap(),
        )
    };
    let ordered: Vec<_> = (0..packed.clusters.len() as u32).map(|i| [i, 1]).collect();
    let serial = run(&packed.clusters, &ordered);
    let concurrent = run(&clusters, &batches);
    assert_eq!(serial, concurrent);

    let extent = [width as u32, height as u32];
    let prepared = std::sync::Arc::new(
        super::prepare(Input {
            extent,
            records: vec![],
            main_count: 0,
            cutoff: 0,
            model: [0.; 9],
            clusters: packed,
        })
        .unwrap(),
    );
    let input = gpu.upload("Cluster-only input", &samples).unwrap();
    let before = gpu.executor().activity();
    let output = check_allocation(
        gpu.executor(),
        "Repair",
        &prepared,
        extent,
        &[(&input, extent), (&input, extent)],
        &[true],
    );
    assert_eq!(
        gpu.executor().activity().since(before).dispatches,
        batches.len() as u64
    );
    assert_eq!(gpu.readback(output.buffer()).unwrap(), serial.0);
}

#[test]
#[ignore = "gpu"]
fn repair_requires_original_and_calibrated_layers_on_the_record_grid() {
    use crate::graph::contract::run_for_test_with_grids;

    let (metadata, _) = fixture();
    let repair = std::sync::Arc::new(prepare(&metadata, Threshold::Manual(2)).unwrap());
    let [width, height, ..] = repair.params.source;
    let extent = [width, height];
    let other = [width * 2, height / 2];
    let samples = (width * height * 3) as usize;
    let gpu = Context::test();
    let calibrated = gpu
        .upload("Calibrated layers", &vec![1_f32; samples])
        .unwrap();
    let original = gpu
        .upload("Original layers", &vec![1_f32; samples])
        .unwrap();
    let extra = gpu
        .upload("Extra sensor pixel", &vec![1_f32; samples + 3])
        .unwrap();
    for (grid, raw, raw_grid) in [
        (extent, &original, other),
        (other, &original, other),
        (extent, &extra, extent),
    ] {
        let result = run_for_test_with_grids(
            gpu.executor(),
            "Repair",
            &repair,
            grid,
            &[(&calibrated, grid), (raw, raw_grid)],
            &mut Profile::default(),
        );
        assert!(
            result.is_err(),
            "accepted {grid:?} and {raw_grid:?} with {} original bytes",
            raw.size()
        );
    }
}
