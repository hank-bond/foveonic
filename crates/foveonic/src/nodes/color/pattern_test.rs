//! Checks deterministic offsets, masked prefix ordering, edge-seeded extrema, and immutable ratio inputs.
use super::*;
use crate::test_fixtures::{self, fixture};
use crate::{gpu::Context, profile::Profile};
use serde_json::Value;

fn geometry() -> Parameters {
    let mut p: Parameters = bytemuck::Zeroable::zeroed();
    p.source = [80, 144, 1, 2];
    p.tile = [80, 72, 0, 11];
    p.reduction = [1., 0., 0., 0.];
    p.geometry = [8, 8, 21, 0];
    p.full_frame()
}
fn array(v: &Value) -> Vec<f32> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect()
}
#[test]
fn offsets_keep_their_deterministic_sequence_and_invalid_parameters_are_rejected() {
    let f = fixture!("pattern.json");
    let p = Prepared::new(geometry(), 4, [0.075, 0.1, 0.65, 0.]).unwrap();
    assert_eq!(p.offsets.len(), 9 * 512);
    if test_fixtures::updating() {
        return test_fixtures::update("pattern.json", |f| {
            f["offsets"] = serde_json::json!(&*p.offsets)
        });
    }
    assert!(p
        .offsets
        .iter()
        .zip(f["offsets"].as_array().unwrap())
        .all(|(&a, b)| u64::from(a) == b.as_u64().unwrap()));
    assert!(Prepared::new(geometry(), 5, [0.075, 0.1, 0.65, 0.]).is_err());
    assert!(Prepared::new(geometry(), 4, [0.075, 0.1, f32::NAN, 0.]).is_err());
    assert!(Prepared::new(geometry(), 4, [0.075, 0.1, 1.1, 0.]).is_err());
}
#[test]
fn only_a_nonzero_blend_with_a_nonzero_blend_threshold_conditions_ratios() {
    let blends = |thresholds| Prepared::new(geometry(), 4, thresholds).unwrap().blends();
    assert!(blends([0.075, 0.1, 0.65, 0.]));
    assert!(!blends([0.075, 0.1, 0., 0.]));
    assert!(!blends([0., 0.1, 0.65, 0.]));
}
#[test]
fn only_projected_keys_include_the_region_within_a_tile_window() {
    let geometry = geometry();
    let mut shifted = geometry;
    shifted.region = [1, 0, 80, 144];
    let prepare = |p| Prepared::new(p, 4, [0.075, 0.1, 0.65, 0.]).unwrap();
    let first = prepare(geometry);
    let second = prepare(shifted);
    assert_eq!(
        first.node_key("detail.ratio-tiles"),
        second.node_key("detail.ratio-tiles")
    );
    for output in ["detail.ratio", "pattern.mask"] {
        assert_ne!(first.node_key(output), second.node_key(output));
    }
}

#[test]
#[ignore = "gpu"]
fn gpu_pattern_keeps_extents_seeded_edges_and_global_offset_order() {
    let f = fixture!("pattern.json");
    let source = array(&f["input"]);
    let edges = array(&f["edges"]);
    let gpu = Context::test();
    // Two independently initialized tiles must each restart both offset sequences.
    let input: Vec<f32> = source.iter().chain(&source).copied().collect();
    let seed: Vec<f32> = edges.iter().chain(&edges).copied().collect();
    let original = gpu.upload("Pattern ratio fixture", &input).unwrap();
    let edge_raw = gpu.upload("Original edge fixture", &seed).unwrap();
    let geometry = geometry();
    let mut copies = vec![];
    let ctx =
        &mut crate::graph::contract::Run::kernel_test(&gpu, geometry.atlas_extent(), &mut copies);
    let mut edge = ctx
        .scratch_plane(
            "Pattern seed",
            crate::graph::contract::InitialContents::Zeroed,
        )
        .unwrap();
    crate::nodes::color::reconstruction::pattern_seed(
        ctx,
        crate::graph::contract::ReadBinding::new(&edge_raw),
        geometry,
        edge.write(),
    )
    .unwrap();
    let edge = edge.buffer();
    let seed_before = gpu.readback(edge).unwrap();
    let [width, height] = geometry.atlas_extent();
    let prepared = Prepared::new(geometry, 4, [0.075, 0.1, 1., 0.]).unwrap();
    assert!(crate::graph::contract::run_for_test_with_grids(
        gpu.executor(),
        "Pattern",
        &prepared,
        [width, height],
        &[(&original, [width, height]), (edge, [height, width])],
        &mut Profile::default(),
    )
    .is_err());
    // Recipes omit the node when it does not blend, so the blending rectangle must equal its input.
    let assert_blending_rectangle_unchanged = |actual: &[f32]| {
        let (w, h, span) = (80, 72, 9);
        for (i, (a, b)) in actual.iter().zip(&input).enumerate() {
            let (x, y) = (i % w, i / w % h);
            if (span..w - span).contains(&x) && (span..h - span).contains(&y) {
                assert_eq!(
                    a.to_bits(),
                    b.to_bits(),
                    "non-blending pattern changed ratio {i}"
                );
            }
        }
    };
    let run = |input: &crate::gpu::ReadGuard, p: &Prepared| {
        crate::graph::contract::run_for_test(
            gpu.executor(),
            "Pattern",
            p,
            geometry.atlas_extent(),
            &[input, edge],
            &mut Profile::default(),
        )
        .unwrap()
    };
    let tile = source.len();
    let mut recorded = Vec::new();
    for output in f["outputs"].as_array().unwrap() {
        let blend = output["blend"].as_f64().unwrap() as f32;
        let p = Prepared::new(geometry, 4, [0.075, 0.1, blend, 0.]).unwrap();
        let result = run(&original, &p);
        let bytes = gpu
            .readback(result.tiles.as_ref().unwrap().buffer())
            .unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        assert!(actual.iter().all(|a| a.is_finite()));
        if !p.blends() {
            assert_blending_rectangle_unchanged(actual);
        }
        let mask = gpu
            .readback(result.mask.as_ref().unwrap().buffer())
            .unwrap();
        let mask = bytemuck::cast_slice::<u8, f32>(&mask);
        // Both tiles must reproduce the first tile's result.
        let (ratio, other) = actual.split_at(tile);
        assert_eq!(ratio, other, "pattern blend {blend} tiles differ");
        assert_eq!(
            mask[..tile],
            mask[tile..],
            "pattern blend {blend} masks differ"
        );
        if test_fixtures::updating() {
            recorded.push((ratio.to_vec(), mask[..tile].to_vec()));
        } else {
            test_fixtures::assert_near("pattern ratio", ratio, &output["ratio"], 0.0000003);
            let expected = f["mask"].as_array().unwrap();
            for (i, (&a, e)) in mask[..tile].iter().zip(expected).enumerate() {
                assert_eq!(a, e.as_u64().unwrap() as f32 * 4095., "mask {i}");
            }
        }
        let unchanged = gpu.readback(&original).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&unchanged)
            .iter()
            .zip(&input)
            .all(|(a, b)| a.to_bits() == b.to_bits()));
        assert!(
            gpu.readback(edge).unwrap() == seed_before,
            "conditioned ratio changed seed"
        );
        let unchanged = gpu.readback(&edge_raw).unwrap();
        assert!(bytemuck::cast_slice::<u8, f32>(&unchanged)
            .iter()
            .zip(&seed)
            .all(|(a, b)| a.to_bits() == b.to_bits()));
    }
    if test_fixtures::updating() {
        test_fixtures::update("pattern.json", |f| {
            // Every blend shares one mask.
            f["mask"] = serde_json::json!(recorded[0]
                .1
                .iter()
                .map(|m| (m / 4095.) as u32)
                .collect::<Vec<_>>());
            for (output, (ratio, _)) in f["outputs"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&recorded)
            {
                output["ratio"] = serde_json::json!(ratio);
            }
        });
    }
    let zero = gpu
        .upload("Zero luminance ratios", &vec![0_f32; input.len()])
        .unwrap();
    let p = Prepared::new(geometry, 4, [0.075, 0.1, 0.65, 0.]).unwrap();
    let result = run(&zero, &p);
    let bytes = gpu
        .readback(result.tiles.as_ref().unwrap().buffer())
        .unwrap();
    assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
        .iter()
        .all(|v| *v == 0.));
    let p = Prepared::new(geometry, 4, [0., 0.1, 0.65, 0.]).unwrap();
    assert!(!p.blends());
    let result = run(&original, &p);
    let bytes = gpu
        .readback(result.tiles.as_ref().unwrap().buffer())
        .unwrap();
    assert_blending_rectangle_unchanged(bytemuck::cast_slice(&bytes));
}

#[test]
#[ignore = "gpu"]
fn pattern_allocations_follow_requested_outputs() {
    use crate::graph::contract::check_allocation;

    let gpu = Context::test();
    let device = gpu.executor();
    // A one-MiB atlas can be recycled. The projected region crosses the tile seam.
    let mut geometry = geometry();
    geometry.source = [496, 480, 1, 2];
    geometry.tile = [512, 256, 8, 11];
    let geometry = geometry
        .full_frame()
        .for_region([32, 70, 403, 341])
        .unwrap();
    let extent = geometry.atlas_extent();
    let node = Prepared::new(geometry, 1, [0.075, 0.1, 0.65, 0.]).unwrap();
    let values: Vec<f32> = (0..extent[0] * extent[1])
        .map(|i| {
            if i % 97 == 0 {
                1.4
            } else {
                0.95 + (i % 11) as f32 * 0.01
            }
        })
        .collect();
    let input = gpu.upload("Pattern ratios", &values).unwrap();
    let seed = gpu
        .upload("Pattern edges", &vec![0_f32; values.len()])
        .unwrap();
    let ports = node.handles();
    let run = |[tiles, ratio, mask]: [bool; 3]| {
        let mut required = [false; 3];
        required[ports.tiles.slot()] = tiles;
        required[ports.ratio.slot()] = ratio;
        required[ports.mask.slot()] = mask;
        let before = device.activity();
        let result = check_allocation(
            device,
            "Pattern",
            &node,
            extent,
            &[(&input, extent), (&seed, extent)],
            &required,
        );
        let work = device.activity().since(before);
        let permute = tiles || ratio;
        let projections = u64::from(ratio) + u64::from(mask);
        assert_eq!(work.dispatches, 1 + 5 * u64::from(permute) + projections);
        assert_eq!(
            work.device_copy_bytes,
            if permute { input.size() } else { 0 }
        );
        let pixels = [
            result.tiles.map(|v| gpu.readback(v.buffer()).unwrap()),
            result.ratio.map(|v| gpu.readback(v.buffer()).unwrap()),
            result.mask.map(|v| gpu.readback(v.buffer()).unwrap()),
        ];
        (pixels, work)
    };
    let (all, _) = run([true; 3]);
    let all = all.map(Option::unwrap);
    assert_eq!(all[0].len(), 512 * 256 * 2 * 4);
    for image in &all[1..] {
        assert_eq!(image.len(), (403 - 32) * (341 - 70) * 4);
    }
    device.drop_spare();
    let _reuse = device.reuse_scope();
    let mut dirty = gpu
        .output_storage("Dirty pattern selection", input.size())
        .unwrap();
    gpu.copy(&input, dirty.write(), input.size());
    drop(dirty);

    for required in [
        [false, false, true],
        [true, false, false],
        [false, true, false],
        [true, true, false],
        [true, false, true],
        [false, true, true],
    ] {
        let (pixels, work) = run(required);
        if required == [false, false, true] {
            assert_eq!(work.reused_bytes, input.size());
        }
        for (i, expected) in all.iter().enumerate() {
            assert!(
                pixels[i].as_ref() == required[i].then_some(expected),
                "output {i} differs for {required:?}"
            );
        }
    }
}
