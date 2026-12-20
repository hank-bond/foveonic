//! Checks packed affine calibration and untouched sensor input ownership.
use super::*;
use crate::{gpu::Context, graph::contract::run_for_test, profile::Profile};
#[test]
fn rejects_incomplete_coefficients() {
    assert!(Prepared::new([16, 2], 2048, vec![1.; 95]).is_err());
}

#[test]
#[ignore = "gpu"]
fn rgb_column_correction_uses_three_coefficients_and_keeps_originals() {
    let gpu = Context::test();
    let values: Vec<f32> = (0..16 * 3 * 3).map(|i| i as f32 * 123.25 - 45.).collect();
    let gains: Vec<f32> = (0..16 * 3).map(|i| (i as f32 - 12.) * 0.001).collect();
    let prepared = Prepared::triplets([16, 3], 2048, gains.clone()).unwrap();
    let input = gpu.upload("RGB column fixture", &values).unwrap();
    let output = run_for_test(
        gpu.executor(),
        "ColumnGain",
        &prepared,
        prepared.extent(),
        &[&input],
        &mut Profile::default(),
    )
    .unwrap();
    let expected: Vec<f32> = values
        .iter()
        .enumerate()
        .map(|(i, v)| gains[i % 48].mul_add(*v - 2048., 2048.))
        .collect();
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&expected)
    );
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&values)
    );
}
#[test]
#[ignore = "gpu"]
fn affine_column_correction_preserves_native_fused_rounding() {
    let gpu = Context::test();
    let extent = [16, 3];
    let gains = (0..96)
        .map(|i| (i as f32 * 0.001 - 0.05) / (1.04 + i as f32 * 0.0001))
        .collect::<Vec<_>>();
    let p = Prepared::new(extent, 2048, gains.clone()).unwrap();
    let values = (0..288)
        .map(|i| i as f32 * 123.25 - 45.)
        .collect::<Vec<_>>();
    let expected = values
        .iter()
        .enumerate()
        .map(|(i, &v)| gains[i % 96].mul_add(v - 2048., 2048.))
        .collect::<Vec<_>>();
    let input = gpu.upload("Packed gain fixture", &values).unwrap();
    assert!(run_for_test(
        gpu.executor(),
        "ColumnGain",
        &p,
        [3, 16],
        &[&input],
        &mut Profile::default()
    )
    .is_err());
    let output = run_for_test(
        gpu.executor(),
        "ColumnGain",
        &p,
        p.extent(),
        &[&input],
        &mut Profile::default(),
    )
    .unwrap();
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&expected)
    );
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&values)
    );
}

#[test]
fn column_gain_connects_only_the_prepared_layout() {
    use crate::graph::Graph;
    let mut graph = Graph::default();
    let layers = graph
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    let cells = graph
        .add(
            crate::graph::boundary::SourcePhaseCells { extent: [16, 3] }.into(),
            &[],
        )
        .unwrap();
    for (prepared, correct, wrong) in [
        (
            Prepared::new([16, 3], 2048, vec![1.; 96]).unwrap(),
            cells,
            layers,
        ),
        (
            Prepared::triplets([16, 3], 2048, vec![1.; 48]).unwrap(),
            layers,
            cells,
        ),
    ] {
        assert!(graph
            .connect(prepared.clone(), "", |p| Ok([p.input.from(wrong)]))
            .is_err());
        let gain = graph
            .connect(prepared, "", |p| Ok([p.input.from(correct)]))
            .unwrap();
        let output = gain.id(&gain.ports.output).unwrap().index();
        assert_eq!(graph.outputs[output].data, graph.outputs[correct].data);
    }
}
