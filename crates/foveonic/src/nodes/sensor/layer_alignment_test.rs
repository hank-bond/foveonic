//! Checks alignment geometry, and on the GPU that displaced layers return to the top layer.
use super::*;
use crate::{gpu::Context, graph::contract::check_allocation, nodes::sensor::layer_offsets::Curve};

const EXTENT: [u32; 2] = [96, 72];
const AREA: [u32; 4] = [6, 4, 92, 70];
const WINDOW: [u32; 4] = [8, 8, 88, 64];

fn offsets() -> Offsets {
    Offsets([
        Curve {
            radial: [0.9, -0.6],
            center: [-0.2, 0.15],
            reach: 0.8,
        },
        Curve {
            radial: [-0.3, 0.2],
            center: [0.05, 0.],
            reach: 1.,
        },
    ])
}

fn detail(x: f64, y: f64) -> f64 {
    400. + 90. * (0.23 * x + 0.11 * y).sin() + 60. * (0.31 * y - 0.07 * x).cos()
}

#[test]
fn invalid_geometry_and_offsets_are_rejected() {
    assert!(Prepared::new(EXTENT, AREA, WINDOW, offsets()).is_ok());
    assert!(Prepared::new(EXTENT, [6, 4, 97, 70], WINDOW, offsets()).is_err());
    let mut broken = offsets();
    broken.0[0].center[0] = f64::NAN;
    assert!(Prepared::new(EXTENT, AREA, WINDOW, broken).is_err());
}

#[test]
fn reduced_grid_keeps_native_geometry_and_scales_only_the_frame() {
    use crate::render::{Scale, WorkingGrid};
    let prepared = Prepared::new(EXTENT, AREA, WINDOW, offsets()).unwrap();
    let grid = WorkingGrid::new(EXTENT, Scale::new(2).unwrap(), 8).unwrap();
    let reduced = prepared.clone().on_grid(Some(grid));
    assert_eq!(reduced.extent(), grid.extent);
    assert_eq!(reduced.params.area, grid.bounds(AREA));
    assert_eq!(reduced.params.curves, prepared.params.curves);
    assert_eq!(reduced.params.frame, prepared.params.frame);
    // The first covered cell averages native pixels zero and one.
    let [scale, x, y, _] = reduced.params.sampling;
    assert_eq!(scale, 2.);
    assert_eq!(grid.origin[0] as f32 * scale + x, 0.5);
    assert_eq!(grid.origin[1] as f32 * scale + y, 0.5);
    assert_ne!(reduced.parameter_key(), prepared.parameter_key());
    let native = prepared.clone().on_grid(None);
    assert_eq!(native.parameter_key(), prepared.parameter_key());
}

#[test]
fn only_unmeasured_offsets_return_the_input() {
    let identity = |offsets| {
        Prepared::new(EXTENT, AREA, WINDOW, offsets)
            .unwrap()
            .is_identity()
    };
    assert!(identity(Offsets::default()));
    assert!(!identity(offsets()));
    let mut middle_only = offsets();
    middle_only.0[0] = Curve::default();
    assert!(!identity(middle_only));
}

/// The same scene in working cells at native size and on a reduced grid,
/// where offsets in native pixels are `divisor` times as large.
fn at_scale(divisor: u32) -> (Prepared, Offsets) {
    use crate::render::{Scale, WorkingGrid};
    let native = f64::from(divisor);
    let offsets = Offsets(offsets().0.map(|curve| Curve {
        radial: curve.radial.map(|term| term * native),
        center: curve.center.map(|term| term * native),
        reach: curve.reach,
    }));
    let extent = EXTENT.map(|n| n * divisor);
    let [area, window] = [AREA, WINDOW].map(|r| r.map(|n| n * divisor));
    let grid = WorkingGrid::new(extent, Scale::new(divisor).unwrap(), 8).unwrap();
    let prepared = Prepared::new(extent, area, window, offsets)
        .unwrap()
        .on_grid((divisor > 1).then_some(grid));
    (prepared, offsets)
}

#[test]
fn scaled_scenes_share_their_working_cells() {
    for divisor in [1, 2] {
        let (prepared, _) = at_scale(divisor);
        assert_eq!(prepared.extent(), EXTENT);
        assert_eq!(prepared.params.area, AREA);
        let first = (divisor - 1) as f32 / 2.;
        assert_eq!(prepared.params.sampling, [divisor as f32, first, first, 0.]);
    }
}

#[test]
#[ignore = "gpu"]
fn lower_layers_return_to_the_top_layers_positions() {
    for divisor in [1, 2] {
        check_layers_return(divisor);
    }
}

fn check_layers_return(divisor: u32) {
    let gpu = Context::test();
    let (prepared, offsets) = at_scale(divisor);
    let (center, radius) = layer_offsets::frame(WINDOW.map(|n| n * divisor));
    let native = |cell: u32| f64::from(cell * divisor) + f64::from(divisor - 1) / 2.;
    let displaced = |layer: usize, x: u32, y: u32| {
        let [dx, dy] = offsets.0.get(layer).map_or([0.; 2], |curve| {
            let position = [
                (native(x) - center[0]) / radius,
                (native(y) - center[1]) / radius,
            ];
            curve.at(position).map(|offset| offset / f64::from(divisor))
        });
        detail(f64::from(x) - dx, f64::from(y) - dy) as f32
    };
    let mut input = Vec::new();
    for y in 0..EXTENT[1] {
        for x in 0..EXTENT[0] {
            input.extend((0..3).map(|layer| displaced(layer, x, y)));
        }
    }
    let source = gpu.upload("Displaced layers", &input).unwrap();
    let output = check_allocation(
        gpu.executor(),
        "AlignLayers",
        &prepared,
        EXTENT,
        &[(&source, EXTENT)],
        &[true],
    );
    let bytes = gpu.readback(output.buffer()).unwrap();
    let output = bytemuck::cast_slice::<u8, f32>(&bytes);
    for y in 0..EXTENT[1] {
        for x in 0..EXTENT[0] {
            let pixel = ((y * EXTENT[0] + x) * 3) as usize;
            assert_eq!(output[pixel + 2], input[pixel + 2]);
            if x < AREA[0] || y < AREA[1] || x >= AREA[2] || y >= AREA[3] {
                assert_eq!(output[pixel..pixel + 3], input[pixel..pixel + 3]);
            }
            // Interpolation near the frame's edge repeats edge samples.
            let interior =
                (AREA[0] + 4..AREA[2] - 4).contains(&x) && (AREA[1] + 4..AREA[3] - 4).contains(&y);
            if interior {
                for layer in 0..2 {
                    let error = (output[pixel + layer] - input[pixel + 2]).abs();
                    let before = (input[pixel + layer] - input[pixel + 2]).abs();
                    assert!(
                        error < 1.2,
                        "1/{divisor} {x},{y} layer {layer}: {error} from {before}"
                    );
                }
            }
        }
    }
}
