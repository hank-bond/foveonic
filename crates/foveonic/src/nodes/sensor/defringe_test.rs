//! Checks defringe geometry, and on the GPU that known displacements and blurs are undone without copying noise.
use super::*;
use crate::{
    gpu::Context,
    graph::contract::check_allocation,
    nodes::sensor::layer_differences::{UNMEASURED, VALUES},
};

const EXTENT: [u32; 2] = [96, 72];
const AREA: [u32; 4] = [6, 4, 92, 70];
/// Edge samples repeat outside the frame, which the known scene does not do.
const EDGE: u32 = SUPPORT + 1;

/// The same differences everywhere, for the bottom and then the middle layer.
fn uniform_map(differences: [[f64; VALUES]; 2]) -> Map {
    let mut map = UNMEASURED;
    for (i, value) in map.iter_mut().enumerate() {
        *value = differences[i / VALUES % 2][i % VALUES];
    }
    map
}

/// Waves after a displacement and a blur, whose effects on a wave are exact.
fn detail(x: f64, y: f64, [dx, dy, blur]: [f64; VALUES]) -> f64 {
    [
        [0.9, 0.5, 40.],
        [-0.6, 1.1, 35.],
        [1.5, -0.4, 25.],
        [0.2, 0.3, 60.],
    ]
    .iter()
    .map(|[u, v, contrast]| {
        contrast
            * (-0.5 * blur * (u * u + v * v)).exp()
            * (u * (x - dx) + v * (y - dy) + contrast).sin()
    })
    .sum()
}

const GAINS: [f64; 3] = [0.7, 1.2, 1.];
fn scene(differences: [[f64; VALUES]; 3]) -> Vec<f32> {
    let mut layers = Vec::new();
    for y in 0..EXTENT[1] {
        for x in 0..EXTENT[0] {
            layers.extend((0..3).map(|layer| {
                let value = detail(f64::from(x), f64::from(y), differences[layer]);
                (500. + GAINS[layer] * value) as f32
            }));
        }
    }
    layers
}

fn run(gpu: &Context, input: &[f32], prepared: &Prepared) -> Vec<f32> {
    let source = gpu.upload("Layers", input).unwrap();
    let extent = prepared.extent();
    let output = check_allocation(
        gpu.executor(),
        "Defringe",
        prepared,
        extent,
        &[(&source, extent)],
        &[true],
    );
    bytemuck::cast_slice(&gpu.readback(output.buffer()).unwrap()).to_vec()
}

fn defringe(input: &[f32], map: &Map) -> Vec<f32> {
    let gpu = Context::test();
    let prepared = Prepared::new(EXTENT, AREA, map).unwrap();
    run(&gpu, input, &prepared)
}

/// `differences` in working cells, on a grid of that reduction.
fn at_scale(divisor: u32, differences: [[f64; VALUES]; 2]) -> Prepared {
    use crate::render::{Scale, WorkingGrid};
    let native = f64::from(divisor);
    let map = uniform_map(
        differences.map(|[x, y, blur]| [x * native, y * native, blur * native * native]),
    );
    let extent = EXTENT.map(|n| n * divisor);
    let grid = WorkingGrid::new(extent, Scale::new(divisor).unwrap(), 8).unwrap();
    Prepared::new(extent, AREA.map(|n| n * divisor), &map)
        .unwrap()
        .on_grid((divisor > 1).then_some(grid))
}

#[test]
fn scaled_scenes_share_their_working_cells() {
    for divisor in [1, 2] {
        let prepared = at_scale(divisor, [[0.1, 0., 0.2], [0., 0.1, 0.]]);
        assert_eq!(prepared.extent(), EXTENT);
        assert_eq!(prepared.params.area, AREA);
        assert_eq!(prepared.params.sampling[0], divisor as f32);
    }
}

#[test]
fn only_a_map_without_differences_returns_the_input() {
    let identity = |map: &Map| Prepared::new(EXTENT, AREA, map).unwrap().is_identity();
    assert!(identity(&UNMEASURED));
    for value in 0..2 * VALUES {
        let mut map = UNMEASURED;
        map[value] = 0.01;
        assert!(!identity(&map), "value {value}");
    }
}

/// Largest difference of one layer from the truth away from the frame's edges.
fn error(output: &[f32], truth: &[f32], layer: usize) -> f32 {
    let mut largest = 0_f32;
    for y in AREA[1] + EDGE..AREA[3] - EDGE {
        for x in AREA[0] + EDGE..AREA[2] - EDGE {
            let i = ((y * EXTENT[0] + x) * 3) as usize + layer;
            largest = largest.max((output[i] - truth[i]).abs());
        }
    }
    largest
}

#[test]
fn invalid_geometry_and_differences_are_rejected() {
    assert!(Prepared::new(EXTENT, AREA, &UNMEASURED).is_ok());
    assert!(Prepared::new(EXTENT, [6, 4, 97, 70], &UNMEASURED).is_err());
    let mut broken = UNMEASURED;
    broken[7] = f64::NAN;
    assert!(Prepared::new(EXTENT, AREA, &broken).is_err());
}

#[test]
fn reduced_grid_keeps_the_native_map_and_scales_only_the_frame() {
    use crate::render::{Scale, WorkingGrid};
    let map = uniform_map([[0.1, 0., 0.2], [0., 0.1, 0.]]);
    let prepared = Prepared::new(EXTENT, AREA, &map).unwrap();
    let grid = WorkingGrid::new(EXTENT, Scale::new(2).unwrap(), 8).unwrap();
    let reduced = prepared.clone().on_grid(Some(grid));
    assert_eq!(reduced.extent(), grid.extent);
    assert_eq!(reduced.params.area, grid.bounds(AREA));
    assert_eq!(reduced.params.sampling[0], 2.);
    assert_eq!(reduced.params.blocks, prepared.params.blocks);
    assert!(reduced.differences.shares_storage(&prepared.differences));
    assert_ne!(reduced.parameter_key(), prepared.parameter_key());
}

#[test]
fn key_follows_the_measured_differences() {
    let key = |map: &Map| Prepared::new(EXTENT, AREA, map).unwrap().parameter_key();
    let map = uniform_map([[0.1, 0., 0.2], [0., 0.1, 0.]]);
    assert_eq!(key(&map), key(&map.clone()));
    assert_ne!(key(&map), key(&UNMEASURED));
}

#[test]
#[ignore = "gpu"]
fn known_displacements_and_blurs_are_undone_whichever_layer_is_sharpest() {
    for differences in [
        [[0.12, -0.08, 0.25], [-0.05, 0.06, 0.08]],
        [[0.1, 0.05, -0.4], [0.02, -0.07, -0.15]],
    ] {
        let [bottom, middle] = differences;
        let input = scene([bottom, middle, [0.; VALUES]]);
        let sharpest = bottom[2].min(middle[2]).min(0.);
        let truth = scene([[0., 0., sharpest]; 3]);
        for divisor in [1, 2] {
            let output = run(&Context::test(), &input, &at_scale(divisor, differences));
            for layer in 0..3 {
                let (before, after) = (error(&input, &truth, layer), error(&output, &truth, layer));
                assert!(
                    after <= 0.35 * before,
                    "1/{divisor} layer {layer}: {after} from {before}"
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn layers_that_are_already_sharp_ignore_a_wrong_blur_in_the_map() {
    let sharp = scene([[0.; VALUES]; 3]);
    let output = defringe(&sharp, &uniform_map([[0., 0., 0.4], [0., 0., 0.2]]));
    for layer in 0..3 {
        let changed = error(&output, &sharp, layer);
        assert!(changed < 1., "layer {layer}: {changed}");
    }
}

/// The bottom layer is softer than the top one on the left and sharper on the
/// right, while the middle layer stays softest. The window around a pixel then
/// spans cells that compared the middle layer with different layers.
#[test]
#[ignore = "gpu"]
fn middle_layer_is_restored_where_the_sharpest_layer_changes() {
    const WIDE: [u32; 2] = [320, 160];
    const EDGE: u32 = 20;
    let [bottom, middle] = [0.1, 0.3];
    let mut map = UNMEASURED;
    for (block, values) in map
        .as_chunks_mut::<{ 2 * VALUES }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let first = block % layer_differences::COLUMNS == 0;
        values[2] = if first { bottom } else { -bottom };
        values[VALUES + 2] = middle;
    }
    let origin = layer_differences::origin()[0];
    let bottom_at = |x: u32| {
        let place = ((f64::from(x) - origin) / BLOCK as f64).clamp(0., 1.);
        bottom * (1. - 2. * place)
    };
    let value = |x: u32, y: u32, layer: usize, blur: f64| {
        (500. + GAINS[layer] * detail(f64::from(x), f64::from(y), [0., 0., blur])) as f32
    };
    let mut input = Vec::new();
    for y in 0..WIDE[1] {
        for x in 0..WIDE[0] {
            let blurs = [bottom_at(x), middle, 0.];
            input.extend((0..3).map(|layer| value(x, y, layer, blurs[layer])));
        }
    }
    let prepared = Prepared::new(WIDE, [0, 0, WIDE[0], WIDE[1]], &map).unwrap();
    let output = run(&Context::test(), &input, &prepared);
    // Root mean square error of the middle layer in one column.
    let error = |x: u32| {
        let rows = EDGE..WIDE[1] - EDGE;
        let count = rows.len() as f32;
        let squares = rows.map(|y| {
            let restored = output[((y * WIDE[0] + x) * 3) as usize + 1];
            (restored - value(x, y, 1, bottom_at(x).min(0.))).powi(2)
        });
        (squares.sum::<f32>() / count).sqrt()
    };
    let largest = |columns: std::ops::Range<u32>| columns.map(error).fold(0_f32, f32::max);
    // The change lies halfway between the first two block centers.
    let change = (origin + BLOCK as f64 / 2.) as u32;
    let near = largest(change - 5..change + 6);
    let away = largest(EDGE..change - 15).max(largest(change + 15..WIDE[0] - EDGE));
    assert!(near < 1.5 * away, "{near} at the change, {away} elsewhere");
}

/// A smooth area where each layer has noise of its own and the map is wrong.
#[test]
#[ignore = "gpu"]
fn noise_of_the_sharpest_layer_does_not_pass_for_missing_detail() {
    let mut state = 11_u64;
    let mut noise = || {
        (0..12)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (state >> 33) as f32 / (1_u64 << 31) as f32 - 0.5
            })
            .sum::<f32>()
    };
    let deviation = 6.;
    let mut input = Vec::new();
    for _ in 0..EXTENT[1] {
        for x in 0..EXTENT[0] {
            input.extend([(); 3].map(|()| 500. + 5. * x as f32 + deviation * noise()));
        }
    }
    let output = defringe(&input, &uniform_map([[0., 0., 0.4], [0., 0., 0.2]]));
    for layer in 0..2 {
        let changes: Vec<f32> = (layer..input.len())
            .step_by(3)
            .map(|i| output[i] - input[i])
            .collect();
        let square = changes.iter().map(|change| change * change).sum::<f32>();
        let change = (square / changes.len() as f32).sqrt();
        // Without confirmation by the softer layers it is at least 0.4.
        assert!(change < 0.2 * deviation, "layer {layer}: {change}");
    }
}

/// A displacement that grows along one axis only, read at both ends.
#[test]
#[ignore = "gpu"]
fn map_is_read_at_each_cells_own_place_along_both_axes() {
    let extent = [900, 700];
    let gpu = Context::test();
    // Each layer is a ramp along both axes, so a displacement shows as a level.
    let slopes = [2., 5.];
    let mut input = Vec::new();
    for y in 0..extent[1] {
        for x in 0..extent[0] {
            input.extend([(slopes[0] * x as f32) + slopes[1] * y as f32; 3]);
        }
    }
    for axis in 0..2 {
        let step = 0.05;
        let mut map = UNMEASURED;
        for (block, values) in map
            .as_chunks_mut::<{ 2 * VALUES }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let place = [
                block % layer_differences::COLUMNS,
                block / layer_differences::COLUMNS,
            ];
            values[0] = step * place[axis] as f64;
        }
        let prepared = Prepared::new(extent, [0, 0, extent[0], extent[1]], &map).unwrap();
        let output = run(&gpu, &input, &prepared);
        for cell in [[200_u32, 150], [700, 150], [200, 600], [651, 433]] {
            let i = ((cell[1] * extent[0] + cell[0]) * 3) as usize;
            let origin = layer_differences::origin()[axis];
            let place = (f64::from(cell[axis]) - origin) / BLOCK as f64;
            let expected = slopes[0] * (step * place) as f32;
            let moved = output[i] - input[i];
            assert!(
                (moved - expected).abs() < 0.01,
                "{axis} {cell:?}: {moved} for {expected}"
            );
            assert_eq!(output[i + 1..i + 3], input[i + 1..i + 3]);
        }
    }
}

#[test]
#[ignore = "gpu"]
fn cells_outside_the_frame_keep_their_values() {
    let input = scene([[0.1, 0., 0.2], [0., 0.1, 0.1], [0.; VALUES]]);
    let output = defringe(&input, &uniform_map([[0.1, 0., 0.2], [0., 0.1, 0.1]]));
    assert_ne!(output, input);
    for (i, (after, before)) in output.iter().zip(&input).enumerate() {
        let cell = (i / 3) as u32;
        let (x, y) = (cell % EXTENT[0], cell / EXTENT[0]);
        if x < AREA[0] || y < AREA[1] || x >= AREA[2] || y >= AREA[3] {
            assert_eq!(after, before);
        }
    }
}
