//! Checks reconstruction shader arithmetic against recorded synthetic fixtures.

use super::*;
use crate::gpu::shader::color::{noise_base, noise_luminance, noise_stitch};
use crate::gpu::{
    Binding::{Read, Write},
    Context, ReadGuard,
};
use crate::profile::Profile;
use crate::test_fixtures::{self, fixture};
use serde_json::Value;

/// Largest difference in codes from recorded column correction, for float32 GPU
/// arithmetic that differs between graphics adapters.
const COLUMN_TOLERANCE: f32 = 0.12;

fn array(v: &Value) -> Vec<f32> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect()
}

fn base(gpu: &Context, input: &ReadGuard, p: Parameters, profile: &mut Profile) -> Result<Base> {
    let context = p
        .uses_global_context()
        .then(|| {
            crate::graph::contract::run_for_test(
                gpu.executor(),
                "NoiseContext",
                &NoiseContext::new(p)?,
                [p.source[0], p.source[1]],
                &[input],
                profile,
            )
        })
        .transpose()?;
    let (extent, inputs) = match &context {
        Some((Some(layers), Some(edges))) => {
            (context_extent(p), vec![layers.buffer(), edges.buffer()])
        }
        Some(_) => panic!("missing whole-image noise outputs"),
        None => (p.input_extent(), vec![input]),
    };
    crate::graph::contract::run_for_test(
        gpu.executor(),
        "NoiseBase",
        &NoiseBase(p),
        extent,
        &inputs,
        profile,
    )
}

fn column(
    gpu: &Context,
    input: &ReadGuard,
    params: Parameters,
    enabled: bool,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let (tiles, _) = crate::graph::contract::run_for_test(
        gpu.executor(),
        "Column",
        &Column { params, enabled },
        params.input_extent(),
        &[input],
        profile,
    )?;
    Ok(tiles.unwrap().buffer().clone())
}

fn ratio(
    gpu: &Context,
    input: &ReadGuard,
    base: &ReadGuard,
    params: Parameters,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let (tiles, _) = crate::graph::contract::run_for_test(
        gpu.executor(),
        "Ratio",
        &Ratio(params),
        params.atlas_extent(),
        &[input, base],
        profile,
    )?;
    Ok(tiles.unwrap().buffer().clone())
}

fn parameters() -> Parameters {
    Parameters {
        source: [80, 72, 1, 1],
        tile: [80, 72, 0, 11],
        area: [0, 0, 80, 72],
        filtering: [0.08, 1., 0.6, 0.92],
        edge: [1., 10., 5., 100.],
        weights: [1. / 3., 1. / 3., 1. / 3., 0.],
        model: [
            [25., 30., 15., 0.],
            [0.03, 0.04, 0.05, 0.],
            [0.0001, 0.0002, 0.00005, 0.],
        ],
        mono: [70. / 9., 0.12 / 9., 0.00035 / 9., 0.],
        diffusion: [0.25, 1., 2., 0.],
        column_area: [0, 8, 80, 64],
        column: [0.375, 27., 40., 0.],
        reduction: [1., 0., 0., 0.],
        geometry: [8, 8, 21, 0],
        window: [0, 0, 1, 1],
        region: [0, 0, 80, 72],
        sampling: [1, 32, 0, 0],
        input_bounds: [0, 0, 80, 72],
    }
}
impl NoiseContext {
    pub(crate) fn half_scale_fixture() -> Self {
        let mut p = parameters();
        p.reduction[0] = 0.5;
        Self::new(p).unwrap()
    }
}

#[test]
fn whole_sensor_context_ignores_the_downstream_tile_partition() {
    let mut p = parameters();
    p.reduction[0] = 0.5;
    let key = |p| {
        NoiseContext::new(p)
            .unwrap()
            .node_key("noise.global-context")
    };
    let whole = key(p);
    p.source[2..].copy_from_slice(&[2, 2]);
    p.tile[..3].copy_from_slice(&[56, 52, 8]);
    assert_eq!(key(p), whole);
    p.filtering[0] *= 2.;
    assert_ne!(key(p), whole);
}

#[test]
#[ignore = "gpu"]
fn reduced_noise_context_requires_matching_layer_and_edge_grids() {
    use crate::graph::contract::{run_for_test, run_for_test_with_grids};

    let gpu = Context::test();
    let fixture = fixture!("reduced-filters.json");
    let input = gpu
        .upload("Reduced fixture", &array(&fixture["input"]))
        .unwrap();
    let mut p = parameters();
    p.reduction[0] = 0.5;
    let (layers, edges) = run_for_test(
        gpu.executor(),
        "NoiseContext",
        &NoiseContext::new(p).unwrap(),
        [80, 72],
        &[&input],
        &mut Profile::default(),
    )
    .unwrap();
    let layers = layers.unwrap();
    let edges = edges.unwrap();
    assert_eq!(layers.buffer().size(), 40 * 36 * 12);
    assert_eq!(edges.buffer().size(), 40 * 36 * 4);
    let reduced = [40, 36];
    let transposed = [36, 40];
    for (a, b) in [(reduced, transposed), (transposed, reduced)] {
        let result = run_for_test_with_grids(
            gpu.executor(),
            "NoiseBase",
            &NoiseBase(p),
            reduced,
            &[(layers.buffer(), a), (edges.buffer(), b)],
            &mut Profile::default(),
        );
        assert!(result.is_err());
    }
}

#[test]
#[ignore = "gpu"]
fn reduced_local_and_global_bases_keep_filters_restore_and_transposed_seed() {
    let f = fixture!("reduced-filters.json");
    let gpu = Context::test();
    let source = array(&f["input"]);
    let input = gpu.upload("Immutable reduced fixture", &source).unwrap();
    // Fixture path, output and tolerance.
    let mut outputs: Vec<([&str; 2], Vec<f32>, f32)> = Vec::new();
    let mut p = parameters();
    p.filtering = [0.08, 0.8, 0.6, 0.95];
    p.geometry = [4, 0, 21, 1];
    p.tile[3] = 21;
    let mut copies = vec![];
    let ctx = &mut crate::graph::contract::Run::kernel(&gpu, p.atlas_extent(), &mut copies);
    let mut bilateral = ctx
        .scratch_plane::<[f32; 3]>("Global bilateral verification", Zeroed)
        .unwrap()
        .flatten();
    let radii = gpu.upload("Unused global radii", &[0_u32]).unwrap();
    let lookup = gpu.upload("Global lookup", &tables(p)).unwrap();
    filter_bilateral(
        ctx,
        p,
        ReadBinding::new(&input),
        &mut bilateral,
        ReadBinding::new(&lookup),
        ReadBinding::new(&radii),
    )
    .unwrap();
    // Each output's tolerance, in codes, allows for float32 filter weights
    // that differ between graphics adapters.
    outputs.push((
        ["global", "bilateral"],
        floats(&gpu, bilateral.buffer()),
        0.08,
    ));
    let global = base(&gpu, &input, p, &mut Profile::default()).unwrap();
    outputs.push((
        ["global", "filtered"],
        floats(&gpu, global.tiles.unwrap().buffer()),
        0.1,
    ));
    outputs.push((
        ["global", "edges"],
        floats(&gpu, global.edges.unwrap().buffer()),
        0.005,
    ));
    for (key, scale) in [("local", 0.75), ("global_half", 0.5)] {
        let mut p = parameters();
        // Base filtering receives resolved coefficients, including linked limits.
        p.filtering = [0.08, 0.8, 0.6, if key == "local" { 0.92 } else { 0.95 }];
        p.reduction[0] = scale;
        let base = base(&gpu, &input, p, &mut Profile::default()).unwrap();
        outputs.push((
            [key, "restored"],
            floats(&gpu, base.tiles.as_ref().unwrap().buffer()),
            0.12,
        ));
        outputs.push((
            [key, "seed"],
            floats(&gpu, base.seed.as_ref().unwrap().buffer()),
            0.002,
        ));
    }
    for ([key, name], actual, _) in &outputs {
        assert!(
            actual.iter().all(|v| v.is_finite()),
            "{key} {name}: invalid sample"
        );
    }
    if test_fixtures::updating() {
        test_fixtures::update("reduced-filters.json", |f| {
            for ([key, name], actual, _) in &outputs {
                f[*key][*name] = serde_json::json!(actual);
            }
        });
    } else {
        for ([key, name], actual, tolerance) in &outputs {
            test_fixtures::assert_near(
                &format!("{key} {name}"),
                actual,
                &f[*key][*name],
                *tolerance,
            );
        }
    }
    // Four context tiles must extend the first source edge (not the local second edge).
    let mut p = parameters();
    p.source = [80, 72, 2, 2];
    p.input_bounds = [0, 0, p.source[0], p.source[1]];
    p = p.full_frame();
    p.tile = [56, 52, 8, 11];
    let mut copies = vec![];
    let ctx = &mut crate::graph::contract::Run::kernel(&gpu, p.atlas_extent(), &mut copies);
    let mut copied = ctx
        .scratch_plane::<[f32; 3]>("Context tiles", Zeroed)
        .unwrap()
        .flatten();
    global_tiles::<FilteredTiles>(ctx, ReadBinding::new(&input), p, copied.write()).unwrap();
    let actual = floats(&gpu, copied.buffer());
    for tile in 0..4 {
        for y in 0..52 {
            for x in 0..56 {
                let sx = ((tile % 2) * 40 + x - 8_i32).clamp(0, 79) as usize;
                let sy = ((tile / 2) * 36 + y - 8_i32).clamp(0, 71) as usize;
                let dst = ((tile * 52 + y) * 56 + x) as usize * 3;
                let src = (sy * 80 + sx) * 3;
                assert!(
                    actual[dst..dst + 3] == source[src..src + 3],
                    "global tile edge at {tile},{x},{y}"
                );
            }
        }
    }
    // Compact reduced B ends in zeroed native scratch, never the following tile.
    let mut p = parameters();
    p.filtering = [0.08, 0.8, 0.6, 0.92];
    p.reduction[0] = 0.75;
    let first = base(&gpu, &input, p, &mut Profile::default()).unwrap();
    let first = gpu
        .readback(first.tiles.as_ref().unwrap().buffer())
        .unwrap();
    let mut wide = Vec::new();
    for row in source.as_chunks::<240>().0 {
        wide.extend_from_slice(row);
        wide.extend(row.iter().map(|v| v + 10000.));
    }
    let wide = gpu
        .upload("Different following reduced tile", &wide)
        .unwrap();
    p.source = [160, 72, 2, 1];
    p.input_bounds = [0, 0, p.source[0], p.source[1]];
    p = p.full_frame();
    p.area[2] = 160;
    let two = base(&gpu, &wide, p, &mut Profile::default()).unwrap();
    let two = gpu.readback(two.tiles.as_ref().unwrap().buffer()).unwrap();
    assert!(
        two[..first.len()] == first,
        "following reduced tile leaked into first base"
    );
    assert!(
        gpu.readback(&input).unwrap() == bytemuck::cast_slice::<f32, u8>(&source),
        "base mutated original source"
    );
}
#[test]
#[ignore = "gpu"]
fn all_column_banding_presets_keep_their_windows_and_coefficients() {
    let fixture = fixture!("column-presets.json");
    let source = array(&fixture["input"]);
    let gpu = Context::test();
    let input = gpu
        .upload("Five-preset identical column source", &source)
        .unwrap();
    let mut outputs = std::collections::HashSet::new();
    let mut corrected = Vec::new();
    for row in fixture["positions"].as_array().unwrap() {
        let mut p = parameters();
        p.source = [80, 112, 1, 1];
        p.input_bounds = [0, 0, p.source[0], p.source[1]];
        p = p.full_frame();
        p.tile = [80, 112, 0, 11];
        p.area = [0, 0, 80, 112];
        p.column_area = [0, 8, 80, 104];
        p.column[0] = row["coefficient"].as_f64().unwrap() as f32;
        p.column[1] = row["window"].as_f64().unwrap() as f32;
        let result = column(&gpu, &input, p, true, &mut Profile::default()).unwrap();
        let actual = floats(&gpu, &result);
        assert!(actual.iter().all(|v| v.is_finite()));
        if !test_fixtures::updating() {
            let label = format!("preset {} component", row["preset"]);
            test_fixtures::assert_near(&label, &actual, &row["corrected"], COLUMN_TOLERANCE);
        }
        assert_ne!(actual, source, "preset 0 is not Off");
        let half = p.column[1] as usize / 2;
        for y in 0..112 {
            for x in 0..80 {
                if !(8..104).contains(&y) || x < half || x >= 80 - half {
                    let at = (y * 80 + x) * 3;
                    assert_eq!(
                        &actual[at..at + 3],
                        &source[at..at + 3],
                        "untouched margin ({x},{y})"
                    );
                }
            }
        }
        outputs.insert(actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
        corrected.push(actual);
    }
    assert_eq!(outputs.len(), 5);
    assert_eq!(floats(&gpu, &input), source);
    if test_fixtures::updating() {
        test_fixtures::update("column-presets.json", |f| {
            for (row, actual) in f["positions"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&corrected)
            {
                row["corrected"] = serde_json::json!(actual);
            }
        });
    }
}

#[test]
#[ignore = "gpu"]
fn column_conditioning_keeps_blocks_borders_gain_and_clamps() {
    let fixture = fixture!("column.json");
    let source = array(&fixture["input"]);
    let expected = array(&fixture["corrected"]);
    let gpu = Context::test();
    // The gain 1 output is recorded; other gains must scale it.
    for gain in [1., 0., 1.3] {
        let mut p = parameters();
        p.source = [80, 112, 1, 1];
        p.input_bounds = [0, 0, p.source[0], p.source[1]];
        p = p.full_frame();
        p.tile = [80, 112, 0, 11];
        p.area = [0, 0, 80, 112];
        p.column_area = [0, 8, 80, 104];
        for c in 0..3 {
            p.model[0][c] *= gain * gain;
            p.model[1][c] *= gain;
        }
        let scaled: Vec<f32> = source.iter().map(|v| v * gain).collect();
        let input = gpu.upload("Column component source", &scaled).unwrap();
        let result = column(&gpu, &input, p, true, &mut Profile::default()).unwrap();
        let actual = floats(&gpu, &result);
        if test_fixtures::updating() {
            assert!(actual.iter().all(|v| v.is_finite()));
            return test_fixtures::update("column.json", |f| {
                f["corrected"] = serde_json::json!(actual);
            });
        }
        let mut maximum = 0_f32;
        let mut position = 0;
        for (i, (&value, &expected)) in actual.iter().zip(&expected).enumerate() {
            assert!(value.is_finite());
            let expected = (expected * gain).clamp(0., 32766.);
            let error = (value - expected).abs();
            if error > maximum {
                maximum = error;
                position = i;
            }
        }
        assert!(
            maximum < COLUMN_TOLERANCE,
            "column gain {gain}: maximum error {maximum}, component {position}"
        );
        assert!(floats(&gpu, &input)
            .iter()
            .zip(&scaled)
            .all(|(a, b)| a.to_bits() == b.to_bits()));
        if gain > 0. {
            assert_eq!(actual[(55 * 80 + 40) * 3], 32766.);
            assert_eq!(actual[(56 * 80 + 41) * 3 + 1], 0.);
        }
    }
}

fn source() -> Vec<f32> {
    (0..72)
        .flat_map(|y| {
            (0..80).flat_map(move |x| {
                let v = 100.
                    + x as f32 * 9.
                    + y as f32 * 4.
                    + (((x * 17 + y * 31) % 23) as f32 - 11.) * 1.5;
                [v + if x >= 40 { 160. } else { 0. }, v * 0.8, v * 1.1]
            })
        })
        .collect()
}
fn floats(gpu: &Context, buffer: &crate::gpu::ReadGuard) -> Vec<f32> {
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(buffer).unwrap()).to_vec()
}
/// Compares sampled `[x, y, values]` locations, or records them when updating fixtures.
fn check(data: &[f32], fixture: &mut Value, name: &str, channels: usize, tolerance: f32) {
    assert!(
        data.iter().all(|v| v.is_finite()),
        "{name} contains a nonfinite value"
    );
    let mut largest = 0_f32;
    let mut location = (0, 0, 0);
    for sample in fixture[name].as_array_mut().unwrap() {
        let x = sample[0].as_u64().unwrap() as usize;
        let y = sample[1].as_u64().unwrap() as usize;
        let actual = &data[(y * 80 + x) * channels..][..channels];
        if test_fixtures::updating() {
            sample[2] = serde_json::json!(actual);
            continue;
        }
        for (c, actual) in actual.iter().enumerate() {
            let difference = (actual - sample[2][c].as_f64().unwrap() as f32).abs();
            if difference > largest {
                largest = difference;
                location = (x, y, c);
            }
        }
    }
    assert!(
        largest <= tolerance,
        "{name}: largest difference {largest} at {location:?}, tolerance {tolerance}"
    );
}

#[test]
#[ignore = "gpu"]
fn noise_base_and_luminance_conditioning_keep_sampled_output() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let p = parameters();
    let input = gpu.upload("Synthetic sensor layers", &source()).unwrap();
    let uniform = gpu.uniform(&p).unwrap();
    let lookup = gpu.upload("Noise tables", &tables(p)).unwrap();
    let mut block = gpu.storage("Block means", 9 * 4).unwrap();
    let mut radii = gpu.storage("Radii", 9 * 4).unwrap();
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    let filtered = gpu
        .profiled(&mut profile, |gpu| {
            gpu.dispatch(
                noise_base::BLOCK_MEAN,
                &mut [
                    (0, Read(&input)),
                    (1, Read(&uniform)),
                    (4, Write(block.write())),
                ],
                [1, 1],
            );
            gpu.dispatch(
                noise_base::RADIUS_MAP,
                &mut [
                    (1, Read(&uniform)),
                    (4, Read(&block)),
                    (7, Write(radii.write())),
                ],
                [1, 1],
            );
            let mut copies = vec![];
            let ctx = &mut crate::graph::contract::Run::kernel(gpu, p.atlas_extent(), &mut copies);
            let mut filtered = ctx
                .scratch_plane::<[f32; 3]>("Bilateral fixture", Zeroed)?
                .flatten();
            filter_bilateral(
                ctx,
                p,
                ReadBinding::new(&input),
                &mut filtered,
                ReadBinding::new(&lookup),
                ReadBinding::new(&radii),
            )?;
            Ok(filtered)
        })
        .unwrap();
    let mut fixture = fixture!("noise-filters.json");
    let radius_bytes = gpu.readback(&radii).unwrap();
    let radii = bytemuck::cast_slice::<u8, u32>(&radius_bytes);
    if test_fixtures::updating() {
        fixture["radii"] = serde_json::json!(radii);
    }
    let expected: Vec<u32> = fixture["radii"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect();
    assert_eq!(radii, expected);
    check(
        &floats(&gpu, filtered.buffer()),
        &mut fixture,
        "bilateral",
        3,
        0.08,
    );
    let base = base(&gpu, &input, p, &mut profile).unwrap();
    check(
        &floats(&gpu, base.edges.as_ref().unwrap().buffer()),
        &mut fixture,
        "edges",
        1,
        0.001,
    );
    let base = base.tiles.unwrap().buffer().clone();
    check(&floats(&gpu, &base), &mut fixture, "base", 3, 0.1);
    let mut a = gpu.storage("Luminance A", 80 * 72 * 4).unwrap();
    let mut b = gpu.storage("Luminance B", 80 * 72 * 4).unwrap();
    gpu.dispatch(
        noise_luminance::LUMINANCE,
        &mut [
            (0, Read(&input)),
            (1, Read(&uniform)),
            (2, Write(a.write())),
        ],
        groups(p),
    );
    gpu.dispatch(
        noise_luminance::DIFFUSE,
        &mut [(0, Read(&a)), (1, Read(&uniform)), (2, Write(b.write()))],
        groups(p),
    );
    check(&floats(&gpu, &b), &mut fixture, "noise_diffusion", 1, 0.001);
    let mut fixed = p;
    fixed.diffusion[3] = 1.;
    let fixed = gpu.uniform(&fixed).unwrap();
    gpu.dispatch(
        noise_luminance::DIFFUSE,
        &mut [(0, Read(&b)), (1, Read(&fixed)), (2, Write(a.write()))],
        groups(p),
    );
    check(&floats(&gpu, &a), &mut fixture, "fixed_diffusion", 1, 0.001);
    gpu.dispatch(
        noise_luminance::OSF,
        &mut [(0, Read(&a)), (1, Read(&uniform)), (2, Write(b.write()))],
        groups(p),
    );
    check(&floats(&gpu, &b), &mut fixture, "osf", 1, 0.001);
    let start = profile.gpu.len();
    let ratio = ratio(&gpu, &input, &base, p, &mut profile).unwrap();
    if gpu
        .executor()
        .device
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY)
    {
        let stages: Vec<_> = profile.gpu[start..]
            .iter()
            .map(|timing| timing.stage)
            .collect();
        assert_eq!(
            stages,
            [
                noise_luminance::LUMINANCE.label(),
                noise_luminance::DIFFUSE.label(),
                noise_luminance::DIFFUSE.label(),
                noise_luminance::OSF.label(),
                noise_luminance::RATIO.label(),
                noise_stitch::STITCH.label(),
            ]
        );
    }
    check(&floats(&gpu, &ratio), &mut fixture, "ratio", 1, 0.001);
    assert_eq!(floats(&gpu, &input), source());
    if test_fixtures::updating() {
        test_fixtures::update("noise-filters.json", |f| {
            for name in [
                "radii",
                "bilateral",
                "edges",
                "base",
                "noise_diffusion",
                "fixed_diffusion",
                "osf",
                "ratio",
            ] {
                f[name] = fixture[name].take();
            }
        });
    }
}

#[test]
#[ignore = "gpu"]
fn processing_tile_projection_keeps_overlap_ramps() {
    let gpu = Context::test();
    let mut p = parameters();
    p.source = [32, 24, 2, 2];
    p.input_bounds = [0, 0, p.source[0], p.source[1]];
    p = p.full_frame();
    p.tile = [32, 28, 8, 11];
    let mut values = Vec::new();
    for tile in 0..4 {
        for y in 0..28 {
            for x in 0..32 {
                for c in 0..3 {
                    values.push((tile * 100 + x * 3 + y * 2 + c) as f32);
                }
            }
        }
    }
    let project = |params: Parameters| {
        use crate::graph::contract::check_allocation;
        let grid = params.atlas_extent();
        let values = &values[..params.atlas_pixels() as usize * 3];
        let tiles = gpu.upload("Projection fixture", values).unwrap();
        let red = |rgb: &[f32]| rgb.iter().step_by(3).copied().collect::<Vec<_>>();
        let edges = gpu.upload("Edge projection fixture", &red(values)).unwrap();
        let layers = check_allocation(
            gpu.executor(),
            "StitchLayers",
            &Stitch::new(params, FilteredTiles, "noise.layers"),
            grid,
            &[(&tiles, grid)],
            &[true],
        );
        let projected = check_allocation(
            gpu.executor(),
            "StitchEdges",
            &Stitch::new(params, EdgeTiles, "noise.edges"),
            grid,
            &[(&edges, grid)],
            &[true],
        );
        let rgb = floats(&gpu, layers.buffer());
        assert_eq!(floats(&gpu, projected.buffer()), red(&rgb));
        rgb
    };
    let output = project(p);
    let region = project(p.for_region([2, 1, 9, 6]).unwrap());
    assert_eq!(region.len(), 7 * 5 * 3);
    for (y, row) in region.as_chunks::<{ 7 * 3 }>().0.iter().enumerate() {
        let start = ((y + 1) * 32 + 2) * 3;
        assert_eq!(row, &output[start..start + row.len()]);
    }
    if test_fixtures::updating() {
        return test_fixtures::update("noise-filters.json", |f| {
            f["projection"] = serde_json::json!(output);
        });
    }
    test_fixtures::assert_near(
        "projection",
        &output,
        &fixture!("noise-filters.json")["projection"],
        0.,
    );
}

#[test]
#[ignore = "gpu"]
fn compact_native_tiles_match_full_filters_and_projection_at_edges_and_seams() {
    let gpu = Context::test();
    let mut p = parameters();
    p.source = [256, 256, 4, 4];
    p.input_bounds = [0, 0, p.source[0], p.source[1]];
    p.tile = [192, 192, 64, 11];
    p.area = [0, 0, 256, 256];
    p.column_area = [0, 8, 256, 248];
    p = p.full_frame();
    let samples: Vec<f32> = (0..256 * 256 * 3)
        .map(|i| 300. + ((i * 17 + i / 768 * 23) % 109) as f32)
        .collect();
    let input = gpu
        .upload("Immutable native tile source", &samples)
        .unwrap();
    let render = |p: Parameters| {
        let mut profile = Profile::default();
        let base = base(&gpu, &input, p, &mut profile).unwrap();
        let base_tiles = base.tiles.as_ref().unwrap().buffer();
        let conditioned = column(&gpu, &input, p, true, &mut profile).unwrap();
        let ratio = ratio(&gpu, &conditioned, base_tiles, p, &mut profile).unwrap();
        let prepared =
            crate::nodes::color::pattern::Prepared::new(p, 4, [0.1, 0.1, 0.5, 0.]).unwrap();
        let ratio = crate::graph::contract::run_for_test(
            gpu.executor(),
            "Pattern",
            &prepared,
            p.atlas_extent(),
            &[&ratio, base.seed.as_ref().unwrap().buffer()],
            &mut profile,
        )
        .unwrap()
        .tiles
        .unwrap();
        let restored = crate::nodes::color::texture::apply(
            &gpu,
            crate::nodes::color::texture::Inputs {
                raw: &conditioned,
                base: Some(base_tiles),
                ratio: Some(ratio.buffer()),
            },
            p,
            crate::nodes::color::texture::Prepared::new(
                crate::noise::Controls {
                    texture: crate::noise::TextureControls {
                        fine: 0.7,
                        coarse: 1.2,
                        fine_size: 2.,
                        coarse_size: 2.,
                    },
                    ..Default::default()
                },
                1.,
                Default::default(),
            )
            .unwrap(),
            crate::nodes::color::texture::Requested {
                layers: true,
                change: true,
            },
        )
        .unwrap();
        let grid = p.atlas_extent();
        let output = crate::graph::contract::check_allocation(
            gpu.executor(),
            "StitchLayers",
            &Stitch::new(p, FilteredTiles, "noise.layers"),
            grid,
            &[(restored.layers.as_ref().unwrap(), grid)],
            &[true],
        );
        (
            floats(&gpu, output.buffer()),
            floats(&gpu, restored.change.as_ref().unwrap()),
        )
    };
    for scale in [1., 0.75, 0.5, 0.375] {
        p.reduction[0] = scale;
        let (full, full_signal) = render(p);
        for rect in [
            [0, 0, 24, 28],
            [30, 30, 50, 50],
            [60, 60, 72, 72],
            [125, 63, 132, 130],
            [232, 230, 256, 256],
        ] {
            let regional = p.for_region(rect).unwrap();
            assert!(regional.tile_count() < p.tile_count());
            let (detail, detail_signal) = render(regional);
            let width = (rect[2] - rect[0]) as usize;
            for y in rect[1]..rect[3] {
                for x in rect[0]..rect[2] {
                    let dst = (y - rect[1]) as usize * width + (x - rect[0]) as usize;
                    let src = (y * 256 + x) as usize;
                    assert_eq!(
                        &detail[dst * 3..dst * 3 + 3],
                        &full[src * 3..src * 3 + 3],
                        "scale {scale}, region {rect:?}, pixel {x},{y}"
                    );
                    assert_eq!(
                        detail_signal[dst], full_signal[src],
                        "signal scale {scale}, region {rect:?}, pixel {x},{y}"
                    );
                }
            }
        }
    }
    assert_eq!(floats(&gpu, &input), samples);
}

#[test]
#[ignore = "gpu"]
fn edge_map_covers_recursive_mean_outer_column() {
    let gpu = Context::test();
    let mut p = parameters();
    let (width, height) = (32u32, 720u32);
    p.source = [width, height, 1, 1];
    p.input_bounds = [0, 0, p.source[0], p.source[1]];
    p.tile = [width, height, 0, 11];
    p.area = [0, 0, width, height];
    p.region = p.area;
    p.diffusion[3] = 1.;
    let count = (width * height) as usize;
    // A strong gradient exposes the unmapped outer column without a photo fixture.
    let ramp: Vec<f32> = (0..count)
        .flat_map(|i| [100. + 100. * (i as u32 % width) as f32; 3])
        .collect();
    let input = gpu.upload("Edge gradient ramp", &ramp).unwrap();
    let uniform = gpu.uniform(&p).unwrap();
    let lookup = gpu.upload("Noise tables", &tables(p)).unwrap();
    let mut edges = gpu
        .storage("Recurrence edge weights", count as u64 * 4)
        .unwrap();
    gpu.dispatch(
        noise_base::EDGE_MAP,
        &mut [
            (0, Read(&input)),
            (1, Read(&uniform)),
            (4, Write(edges.write())),
            (6, Read(&lookup)),
        ],
        groups(p),
    );
    let weights = floats(&gpu, &edges);
    for y in 8..height - 8 {
        for x in 8..width - 8 {
            let e = weights[(y * width + x) as usize];
            assert!(
                (0. ..=1.).contains(&e),
                "unmapped coefficient {e} at {x},{y}"
            );
        }
    }
    // Isolate recurrence stability: valid weights must preserve constant signal.
    let constant = gpu
        .upload("Constant mean input", &vec![20_f32; count * 3])
        .unwrap();
    let mut output = gpu.storage("Mean output", count as u64 * 12).unwrap();
    let mut accumulated = gpu.storage("Mean weights", count as u64 * 4).unwrap();
    let mut prefix = gpu.storage("Mean prefix", count as u64 * 12).unwrap();
    gpu.dispatch(
        noise_base::LOCAL_MEAN,
        &mut [
            (0, Read(&constant)),
            (1, Read(&uniform)),
            (2, Write(output.write())),
            (3, Read(&edges)),
            (4, Write(accumulated.write())),
            (5, Write(prefix.write())),
        ],
        [width.div_ceil(64), 1],
    );
    let actual = floats(&gpu, &output);
    assert!(actual
        .iter()
        .all(|v| v.is_finite() && (*v - 20.).abs() < 0.001));
}

#[test]
#[ignore = "gpu"]
fn compact_sensor_storage_preserves_tile_sampling_and_column_correction() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let mut p = parameters();
    p.source = [512, 384, 4, 4];
    p.tile = [144, 112, 8, 11];
    p.area = [0, 0, 512, 384];
    p.region = p.area;
    p.input_bounds = p.area;
    p.window = [0, 0, 4, 4];
    p.column_area = [0, 4, 512, 380];
    let samples: Vec<f32> = (0..512 * 384 * 3)
        .map(|i| 1000. + (i % 71) as f32)
        .collect();
    let whole = gpu.upload("Whole sensor storage", &samples).unwrap();
    for region in [
        [0, 0, 47, 61],
        [133, 107, 181, 157],
        [479, 347, 512, 384],
        [251, 185, 262, 198],
    ] {
        let params = p.for_region(region).unwrap();
        let bounds = params.required_sensor_bounds();
        let [l, t, r, b] = bounds;
        let mut compact = Vec::new();
        for y in t..b {
            compact.extend_from_slice(
                &samples[((y * 512 + l) * 3) as usize..((y * 512 + r) * 3) as usize],
            );
        }
        let local = gpu.upload("Compact sensor storage", &compact).unwrap();
        let compact_params = params.with_input_bounds(bounds).unwrap();
        for filter in [false, true] {
            let apply =
                |input, params| column(&gpu, input, params, filter, &mut Profile::default());
            let a = apply(&whole, params).unwrap();
            let b = apply(&local, compact_params).unwrap();
            assert_eq!(
                gpu.readback(&a).unwrap(),
                gpu.readback(&b).unwrap(),
                "region {region:?}, filter {filter}"
            );
        }
        compact.extend([0.; 3]);
        let larger = gpu.upload("Extra sensor pixel", &compact).unwrap();
        assert!(column(
            &gpu,
            &larger,
            compact_params,
            false,
            &mut Profile::default()
        )
        .is_err());
        assert!(params.with_input_bounds([l + 1, t, r, b]).is_err());
        let mut global = compact_params;
        global.reduction[0] = 0.5;
        assert_eq!(global.required_sensor_bounds(), p.area);
        assert_eq!(global.full_frame().input_bounds, p.area);
    }
}

#[test]
fn base_reserves_just_the_requested_filter_passes_and_hidden_outputs() {
    let mut p = parameters();
    let uniform = size_of::<Parameters>() as u64;
    let measure = |p: Parameters, tiles, edges, seed| {
        let node = NoiseBase(p);
        let ports = node.handles();
        let mut needed = [false; 3];
        needed[ports.tiles.slot()] = tiles;
        needed[ports.edges.slot()] = edges;
        needed[ports.seed.slot()] = seed;
        let extent = if p.uses_global_context() {
            context_extent(p)
        } else {
            p.input_extent()
        };
        node.declared_scratch_bytes(
            extent,
            &needed,
            &crate::graph::contract::test_outputs(&node, extent),
        )
        .unwrap()
    };
    let pixels = 80 * 72;
    let native = measure(p, true, true, false);
    assert_eq!(
        native,
        pixels * (12 + 12 + 8) + 3 * 3 * 8 + 4096 * 4 + 5 * uniform
    );
    assert_eq!(measure(p, true, false, false), native + pixels * 4);
    assert_eq!(
        measure(p, false, true, false),
        native + pixels * 12 - pixels * 8 - 2 * uniform
    );
    assert_eq!(
        measure(p, false, false, true),
        measure(p, false, true, false) + pixels * 4 + uniform
    );
    p.reduction[0] = 0.75;
    let local = measure(p, true, true, false);
    let restore = local - measure(p, true, false, false);
    assert_eq!(
        local - measure(p, false, true, false),
        restore + 60 * 54 * 8 + 2 * uniform
    );
    assert_eq!(
        measure(p, false, false, true),
        measure(p, false, true, false) - restore + uniform
    );
    p.reduction[0] = 0.5;
    assert_eq!(measure(p, false, false, true), uniform);
    assert_eq!(
        measure(p, true, false, false) - measure(p, false, true, false),
        40 * 36 * 8
    );
    assert_eq!(
        measure(p, true, true, false),
        measure(p, true, false, false) + measure(p, false, true, false)
    );
}

#[test]
#[ignore = "gpu"]
fn noise_allocations_match_declarations_for_each_output_subset() {
    fn check<N: PreparedNode>(
        gpu: &Context,
        kind: &'static str,
        node: &N,
        inputs: &[(&ReadGuard, [u32; 2])],
    ) -> N::Output {
        use crate::graph::{contract::check_allocation, RenderNode};

        let extent = inputs[0].1;
        let outputs = node.ports().outputs;
        let run = |required: &[bool]| {
            check_allocation(gpu.executor(), kind, node, extent, inputs, required)
        };
        let mut required = vec![false; outputs.len()];
        for mask in 1..(1_usize << outputs.len()) - 1 {
            for (slot, needed) in required.iter_mut().enumerate() {
                *needed = mask & (1 << slot) != 0;
            }
            run(&required);
        }
        required.fill(true);
        run(&required)
    }

    let gpu = Context::test();
    let input = gpu.upload("Synthetic sensor layers", &source()).unwrap();
    let mut p = parameters();
    let sensor = [(&input, p.input_extent())];
    for scale in [1., 0.75] {
        p.reduction[0] = scale;
        check(&gpu, "NoiseBase", &NoiseBase(p), &sensor);
    }
    p.reduction[0] = 0.5;
    let (layers, edges) = check(
        &gpu,
        "NoiseContext",
        &NoiseContext::new(p).unwrap(),
        &sensor,
    );
    let reduced = context_extent(p);
    check(
        &gpu,
        "NoiseBase",
        &NoiseBase(p),
        &[
            (layers.unwrap().buffer(), reduced),
            (edges.unwrap().buffer(), reduced),
        ],
    );
}
