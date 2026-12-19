//! Checks box contrast keys, output size and the last row needed at the right edge.

use super::*;
use crate::recipe::NodeParameters;

#[test]
fn prepared_controls_keep_iso_and_each_pass_in_the_cache_key() {
    let a = Prepared::new([64, 64], [(7, 0.4), (3, 0.2)], 8.).unwrap();
    let b = Prepared::new([64, 64], [(7, 0.4), (3, 0.2)], 32.).unwrap();
    assert!(a.parameter_key() != b.parameter_key());
    assert!(Prepared::new([64, 64], [(0, 0.4), (3, 0.2)], 8.).is_err());
}

#[test]
fn ordered_boxes_read_both_radii_and_preserve_the_input_grid() {
    use crate::{
        graph::{DataType, Operation, RenderNode},
        recipe::Key,
    };
    let params = Prepared::new([29, 17], [(7, 0.4), (3, 0.2)], 8.).unwrap();
    let key = Key::pod(&params.passes);
    let op = Operation::from(params);
    let port = &op.ports().outputs[0];
    assert_eq!(op.key(port.name), key);
    assert_eq!(port.name, "local-contrast.rgb");
    assert_eq!(port.data, DataType::UnsignedCodeRgb);
    assert_eq!(
        port.data
            .byte_len(port.geometry.resolve([29, 17]))
            .unwrap()
            .exact(),
        Some(29 * 17 * 12)
    );
    let read = &op.region_requirements().inputs[0];
    assert_eq!(read.support_rule, SupportRule::Rows { radius: 11 });
    assert_eq!(read.window, Window::Whole);
}

#[test]
#[ignore = "gpu"]
fn box_contrast_right_edge_uses_the_first_column_of_the_last_support_row() {
    use crate::{
        gpu::Context,
        graph::{contract::run_for_test, input_demand},
    };
    use foveonic_engine::Demand;

    let gpu = Context::test();
    let extent = [64, 64];
    let params = Prepared::new(extent, [(7, 0.2), (3, 0.1)], 8.).unwrap();
    let rule = params.regions().inputs[0].support_rule;
    assert_eq!(
        input_demand(rule, Demand::Region([57, 32, 58, 33]), extent).unwrap(),
        Demand::Region([0, 21, 64, 44])
    );

    let center = 32 * 64 + 57;
    let read = |row: usize, sample| {
        let mut pixels = vec![[1000_f32; 3]; 64 * 64];
        pixels[center] = [1096.; 3];
        pixels[row * 64] = [sample; 3];
        let input = gpu.upload("Box contrast right edge", &pixels).unwrap();
        let output = run_for_test(
            gpu.executor(),
            "BoxContrast",
            &params,
            extent,
            &[&input],
            &mut Default::default(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        bytemuck::cast_slice::<u8, f32>(&bytes)[center * 3]
    };
    let unchanged = read(43, 1000.);
    assert_ne!(read(43, 65000.), unchanged);
    assert_eq!(read(44, 65000.), unchanged);
}
