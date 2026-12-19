//! Checks preparation tables independently of the pixel implementation.

use super::*;

#[test]
fn response_tables_have_the_selected_finite_domain() {
    let (brightness, response, adaptive) = tables(4.);
    assert_eq!(
        (brightness.len(), response.len(), adaptive.len()),
        (901, 3072, 4096)
    );
    assert!(brightness
        .iter()
        .chain(&response)
        .chain(&adaptive)
        .all(|v| v.is_finite()));
    assert_eq!(brightness[900], 0.);
    assert_eq!(response[0], 0.);
    assert_eq!(adaptive[0], 15.);
    assert_eq!(adaptive[4095], 4.);
}

#[test]
#[ignore = "originals"]
fn original_dp_metadata_prepares_all_shared_color_stages() {
    let source =
        crate::source::Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let metadata = &source.metadata;
    let expected = [
        (metadata.width() / 2) as u32,
        (metadata.height() / 2) as u32,
    ];
    let noise = super::super::stage1::prepare_filter_on_grid(
        metadata,
        0,
        crate::render::Scale::NATIVE,
        crate::render::ProcessingQuality::Quality,
    )
    .unwrap();
    assert_eq!(noise.extent(), expected);
    assert_eq!(
        super::super::repair::prepare(metadata, false)
            .unwrap()
            .extent(),
        expected
    );
    assert_eq!(
        prepare(metadata, expected, 1., "Sunlight", "Standard")
            .unwrap()
            .extent(),
        expected
    );
    super::super::mcc::prepare(metadata, "Standard").unwrap();
    prepare_shading(metadata, "Sunlight").unwrap();
}

#[test]
#[ignore = "originals"]
fn every_camera_balance_prepares_gain_matrix_and_recorded_shading_compensation() {
    let source =
        crate::source::Source::open(crate::test_originals().join("dp2-quattro.x3f")).unwrap();
    let metadata = &source.metadata;
    let extent = super::super::calibration::color_extent(metadata).unwrap();
    let recorded = super::super::hlp::recorded_balance(metadata).unwrap();
    let gains = &metadata.lists["WhiteBalanceGains"];
    let mut keys = Vec::new();
    for selected in gains.names() {
        let gain = super::super::calibration::white_balance(metadata, selected).unwrap();
        assert_eq!(gain[1], 1.);
        for mode in super::super::appearance::MODES {
            let prepared = prepare(metadata, extent, 1., selected, mode).unwrap();
            keys.push(prepared.key());
        }
        let shading = prepare_shading(metadata, selected).unwrap();
        if selected == recorded && !super::super::calibration::is_ordinary_sd(metadata) {
            assert!(shading.is_some());
            for channel in ["R", "B"] {
                assert!(compensation_grid(metadata, selected, channel)
                    .unwrap()
                    .values
                    .iter()
                    .all(|gain| *gain == 1.));
            }
        }
        assert_eq!(
            super::super::hlp::recorded_balance(metadata).unwrap(),
            recorded
        );
    }
    assert!(keys.len() >= 7);
    assert!(keys.windows(2).any(|pair| pair[0] != pair[1]));
    assert!(
        prepare(metadata, extent, 1., "ColorTemp", "Standard").is_err(),
        "temperature editing needs its own preparation"
    );
    assert!(
        prepare_shading(metadata, "unsupported-preset").is_err()
            || super::super::calibration::is_ordinary_sd(metadata)
    );
}

#[test]
#[ignore = "gpu"]
fn identity_shading_keeps_rgb_history_and_blue_samples_exact() {
    use crate::{
        gpu::Gpu,
        nodes::color::{cell_gain, spatial_color_gain},
    };
    let gpu = Gpu::test_executor();
    let grid = || spatial_color_gain::Grid {
        extent: [3, 3],
        values: vec![1.; 9],
    };
    let rgb: Vec<f32> = (0..17 * 13 * 3)
        .map(|index| (index as f32 - 71.25) * 1.125)
        .collect();
    let input = gpu
        .test_context()
        .upload("Unchanged shading history", &rgb)
        .unwrap();
    let output = crate::graph::contract::run_for_test(
        &gpu,
        "SpatialColorGain",
        &spatial_color_gain::Prepared::new([17, 13], grid(), grid())
            .unwrap()
            .named("shading.source-after"),
        [17, 13],
        &[&input],
        &mut Default::default(),
    )
    .unwrap();
    assert!(output.buffer().shares_storage(&input));
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&rgb)
    );
    let blue: Vec<f32> = (0..34 * 26)
        .map(|index| (index as f32 - 39.75) * 0.625)
        .collect();
    let input = gpu
        .test_context()
        .upload("Unchanged high-resolution blue", &blue)
        .unwrap();
    let output = crate::graph::contract::run_for_test(
        &gpu,
        "CellGain",
        &std::sync::Arc::new(cell_gain::Prepared::new([34, 26], grid()).unwrap()),
        [34, 26],
        &[&input],
        &mut Default::default(),
    )
    .unwrap();
    assert!(output.buffer().shares_storage(&input));
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&blue)
    );
}
