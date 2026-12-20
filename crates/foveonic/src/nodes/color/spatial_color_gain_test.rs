//! Checks grid validation, preserved green and interpolated red and blue gains.

use super::*;
use crate::{gpu::Context, graph::contract::run_for_test};

fn grid(extent: [u32; 2], value: impl Fn(u32, u32) -> f32) -> Grid {
    Grid {
        extent,
        values: (0..extent[0] * extent[1])
            .map(|i| value(i % extent[0], i / extent[0]))
            .collect(),
    }
}

fn run(extent: [u32; 2], red: Grid, blue: Grid, input: &[f32]) -> Vec<f32> {
    let gpu = Context::test();
    let prepared = Prepared::new(extent, red, blue).unwrap();
    let source = gpu.upload("Spatial gain input", input).unwrap();
    let output = run_for_test(
        gpu.executor(),
        "SpatialColorGain",
        &prepared.named("shading.rgb"),
        extent,
        &[&source],
        &mut Default::default(),
    )
    .unwrap();
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec()
}

#[test]
fn rejects_small_mismatched_and_non_finite_grids() {
    let ok = || grid([3, 3], |_, _| 1.);
    assert!(Prepared::new([16, 8], ok(), ok()).is_ok());
    assert!(Prepared::new([1, 8], ok(), ok()).is_err());
    assert!(Prepared::new([16, 8], ok(), grid([3, 2], |_, _| 1.)).is_err());
    assert!(Prepared::new([16, 8], ok(), grid([3, 3], |_, _| f32::NAN)).is_err());
    assert!(Prepared::new([16, 8], grid([1, 3], |_, _| 1.), grid([1, 3], |_, _| 1.)).is_err());
}

#[test]
#[ignore = "gpu"]
fn constant_gains_scale_red_and_blue_and_keep_green() {
    let extent = [16, 8];
    let input: Vec<f32> = (0..16 * 8 * 3).map(|i| 100. + i as f32).collect();
    let output = run(
        extent,
        grid([3, 3], |_, _| 2.),
        grid([3, 3], |_, _| 0.5),
        &input,
    );
    for (before, after) in input
        .as_chunks::<3>()
        .0
        .iter()
        .zip(output.as_chunks::<3>().0)
    {
        assert_eq!(after, &[before[0] * 2., before[1], before[2] * 0.5]);
    }
}

#[test]
#[ignore = "gpu"]
fn gains_interpolate_between_knots_along_both_axes() {
    let extent = [16, 9];
    let input = vec![1000.; 16 * 9 * 3];
    // Red rises left to right and blue top to bottom, each from 1 to 2.
    let output = run(
        extent,
        grid([3, 3], |x, _| 1. + x as f32 / 2.),
        grid([3, 3], |_, y| 1. + y as f32 / 2.),
        &input,
    );
    let at = |x: usize, y: usize| &output[(y * 16 + x) * 3..][..3];
    assert_eq!(at(0, 0), [1000., 1000., 1000.]);
    assert_eq!(at(0, 8)[2], 2000.);
    for y in 0..9 {
        for x in 1..16 {
            assert!(at(x, y)[0] > at(x - 1, y)[0], "red must rise at ({x},{y})");
            assert_eq!(at(x, y)[2], at(0, y)[2], "blue must not vary along x");
        }
        assert!(
            (at(8, y)[0] - 1500.).abs() < 1e-3,
            "red midpoint at row {y}"
        );
    }
}

#[test]
fn named_histories_share_the_tables_and_keep_the_established_key() {
    use crate::graph::{Operation, RenderNode};

    let extent = [17, 13];
    let gain = Prepared::new(extent, grid([3, 3], |_, _| 2.), grid([3, 3], |_, _| 1.)).unwrap();
    let established = Key::pod(&gain.shape)
        .slice(&gain.tables)
        .slice(&gain.axes)
        .with(&gain.inverse_spacing);
    let mut bytes = RetainedBytes::default();
    for name in ["shading.rgb", "shading.source-after"] {
        let node = gain.clone().named(name);
        node.account_node(&mut bytes).unwrap();
        let op = Operation::from(node);
        assert_eq!(op.storage_alias(), None);
        let port = &op.ports().outputs[0];
        assert_eq!(port.name, name);
        assert_eq!(
            port.data.byte_len(port.geometry.resolve(extent)),
            Some(2652)
        );
        let key = op.key(name);
        assert!(key == established);
        key.account(&mut bytes);
    }
    // 18 gain values and 30 axis records shared by both histories, two scalar keys.
    assert_eq!(bytes.payload_bytes(), 18 * 4 + 30 * 16 + 2 * (16 + 8));
}

#[test]
fn pooled_gain_uses_native_centers_and_repeats_partial_edge_cells() {
    use crate::{
        graph::Operation,
        render::{Scale, WorkingGrid},
    };
    let unit = || grid([3, 3], |_, _| 1.);
    let gain = Prepared::new([9, 7], unit(), unit()).unwrap();
    let working = WorkingGrid::new([9, 7], Scale::new(4).unwrap(), 1)
        .unwrap()
        .with_halo(1)
        .unwrap();
    let pooled = gain.clone().on_grid(working).unwrap();
    assert_eq!(pooled.shape, [5, 4, 3, 3]);
    let expected = [1, 1, 5, 8, 8, 9 + 1, 9 + 1, 9 + 5, 9 + 5];
    for (axis, source) in pooled.axes.iter().zip(expected) {
        assert_eq!(axis.knot, gain.axes[source].knot);
    }
    assert_eq!(pooled.axes.len(), expected.len());
    let op = Operation::from(pooled.named("preview.shaded-rgb"));
    assert_eq!(
        op.storage_alias(),
        Some(crate::graph::contract::RewriteSlots {
            input: 0,
            output: 0
        })
    );
}
