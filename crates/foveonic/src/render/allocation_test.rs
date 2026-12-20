//! Checks audited allocation contracts, the generic fallback, arithmetic limits and resolved output selection.

use super::*;
use crate::{color_space::ColorSpace, noise::Parameters};
use crate::{
    graph::contract::{EdgeTiles, FilteredTiles},
    nodes::color::reconstruction::{NoiseBase, Stitch},
};

fn parameters() -> Parameters {
    let mut params: Parameters = bytemuck::Zeroable::zeroed();
    params.source = [128, 96, 2, 3];
    params.tile = [80, 48, 0, 0];
    params.window = [0, 0, 2, 3];
    params.region = [0, 0, 128, 96];
    params
}

#[test]
fn only_audited_output_combinations_have_an_allocation_contract() {
    let tone = Operation::Tone(crate::nodes::finish::tone::Tone {
        curve: vec![0_f32; 4096].into(),
        exposure: 1.,
        space: ColorSpace::Srgb,
    });
    assert!(estimate(&tone, &[true], 128 * 96 * 12).is_some());
    for required in [&[][..], &[false], &[true, false]] {
        assert!(estimate(&tone, required, 128 * 96 * 12).is_none());
    }
    assert!(estimate(&Operation::NoiseBase(NoiseBase(parameters())), &[true], 0).is_none());
    assert_eq!(
        estimate(
            &Operation::LinearCodeBase(crate::graph::boundary::LinearCodeBase),
            &[true],
            0
        ),
        Some(GpuAllocation::default()),
    );

    let stitch = |params| {
        Operation::StitchLayers(Stitch::new(params, FilteredTiles, "reconstruction.layers"))
    };
    assert!(estimate(&stitch(parameters()), &[true], 0).is_some());
    assert!(estimate(&stitch(parameters()), &[false], 0).is_none());
    // A patch keeps only some tiles, which these contracts do not cover.
    let mut patch = parameters();
    patch.window = [0, 0, 1, 1];
    assert!(estimate(&stitch(patch), &[true], 0).is_none());
    // A whole render's image frame keeps every tile and is covered.
    let mut frame = parameters();
    frame.region = [2, 1, 126, 95];
    assert!(estimate(&stitch(frame), &[true], 0).is_some());
    let mut outside = parameters();
    outside.region[2] += 1;
    assert!(estimate(&stitch(outside), &[true], 0).is_none());
}

fn single_output(op: &Operation) -> GpuAllocation {
    use crate::graph::RenderNode;
    let port = &op.ports().outputs[0];
    let extent = port.geometry.resolve([128, 96]);
    let bytes = port.data.byte_len(extent).unwrap();
    estimate(op, &[true], bytes).unwrap()
}

#[test]
fn a_stitch_writes_only_the_rectangle_asked_of_it() {
    for (params, pixels) in [
        (parameters(), 128 * 96),
        (
            Parameters {
                region: [2, 1, 126, 95],
                ..parameters()
            },
            124 * 94,
        ),
    ] {
        let layers = Stitch::new(params, FilteredTiles, "noise.layers");
        let edges = Stitch::new(params, EdgeTiles, "noise.edges");
        assert_eq!(single_output(&layers.into()).output_bytes, pixels * 12);
        assert_eq!(single_output(&edges.into()).output_bytes, pixels * 4);
    }
}

#[test]
fn overflow_and_upload_padding_fail_closed() {
    assert_eq!(uploaded_bytes::<u8>(0), Some(4));
    assert_eq!(uploaded_bytes::<u8>(5), Some(8));
    assert_eq!(uploaded_bytes::<u32>(3), Some(12));
    assert_eq!(uploaded_bytes::<u64>(usize::MAX), None);
    assert_eq!(image_bytes([u32::MAX; 2], 3), None);
    assert_eq!(GpuAllocation::new(u64::MAX, 1), None);
    let mut p = parameters();
    p.source[2..].fill(u32::MAX);
    p.window[2..].fill(u32::MAX);
    assert!(Stitch::new(p, FilteredTiles, "noise.layers")
        .allocation(0)
        .is_none());
}

#[test]
fn generic_estimate_reserves_outputs_and_temporaries() {
    assert_eq!(generic(1024), GpuAllocation::new(1024, 3072));
    assert_eq!(generic(u64::MAX), None);
}

#[test]
fn color_conversion_and_colordq_reserve_one_image_and_their_uploads() {
    let color = |rectangle| {
        Operation::Color(crate::nodes::color::matrix::Prepared {
            params: bytemuck::Zeroable::zeroed(),
            rectangle,
            space: ColorSpace::Srgb,
        })
    };
    let whole = single_output(&color(None));
    assert_eq!(whole.output_bytes, 128 * 96 * 12);
    assert_eq!(whole.temporary_bytes, 80);
    // A rectangle of a larger input reserves only the rectangle.
    let part = single_output(&color(Some([2, 1, 126, 95])));
    assert_eq!(part.output_bytes, 124 * 94 * 12);

    let lookup = Operation::ColorDq(
        crate::nodes::color::color_dq::prepare(ColorSpace::Srgb, [8.; 3], 1.).unwrap(),
    );
    let bound = single_output(&lookup);
    assert_eq!(bound.output_bytes, 128 * 96 * 12);
    assert_eq!(bound.temporary_bytes, 16 + 512 * 3 * 4);
}

#[test]
fn fitting_only_the_row_table_still_reserves_image_scale_scratch() {
    use crate::nodes::sensor::{areas, banding};

    let metadata = areas::tests::metadata([512, 384], &[("KeepImageArea", [0., 0., 511., 383.])]);
    let rows = banding::describe(&metadata, [1.; 3]).unwrap();
    let mut requested = [true; 2];
    requested[rows.image_slot()] = false;
    let node = Operation::Banding(rows);
    let table_bytes = 384 * 16;
    let (cold, basis) = node_allocation(None, &node, &requested, [512, 384], table_bytes).unwrap();
    assert_eq!(basis, Basis::Generic);
    assert_eq!(cold.output_bytes, table_bytes);
    assert_eq!(
        cold.temporary_bytes,
        generic(512 * 384 * 12).unwrap().temporary_bytes
    );
}
