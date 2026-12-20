//! Assembles the sensor shaders and their shared WGSL for kernel discovery.

use super::{Bindings, Compilation, Module};

#[path = "clipping_layout.rs"]
mod clipping_layout;

pub(super) fn modules() -> Vec<Module> {
    let clipping = clipping_wgsl();
    let precise = include_str!("../../gpu/shaders/precise.wgsl");
    let boundary = include_str!("../boundary.wgsl");
    let byte_mask = include_str!("byte_mask.wgsl");
    let calibration_common = include_str!("calibration_common.wgsl");
    let camera_common = include_str!("camera_common.wgsl");
    let color_field_math = include_str!("color_field_math.wgsl");
    let defect_map = include_str!("defect_map.wgsl");
    let defect_search = include_str!("defect_search.wgsl");
    let highlight_common = include_str!("highlight_common.wgsl");
    let pool_cell = include_str!("pool_cell.wgsl");
    vec![
        shader!(banding),
        shader!(black).bindings(Bindings::Calls),
        shader!(blue_despeckle, precise).bindings(Bindings::Layout),
        shader!(blue_mismatch).bindings(Bindings::Layout),
        shader!(blue_pattern, precise).bindings(Bindings::Calls),
        shader!(blue_refresh).bindings(Bindings::Calls),
        shader!(calibrate, calibration_common).bindings(Bindings::Calls),
        shader!(calibrated_defects, defect_search).bindings(Bindings::Calls),
        shader!(camera_repair, camera_common),
        shader!(chroma_clusters).bindings(Bindings::Calls),
        shader!(chroma_repair, precise).bindings(Bindings::Calls),
        shader!(cluster_repair),
        shader!(color_field, &clipping, color_field_math).compile(Compilation::ColorField),
        shader!(color_field_solver).compile(Compilation::ColorField),
        shader!(column_gain).bindings(Bindings::Calls),
        shader!(defect_set, defect_map).bindings(Bindings::Calls),
        shader!(despeckle).bindings(Bindings::Calls),
        shader!(dynamic_range, precise, byte_mask, highlight_common),
        shader!(fixed_point_color).bindings(Bindings::Calls),
        shader!(fixed_point_correction).bindings(Bindings::Calls),
        shader!(fppd, precise, defect_map).bindings(Bindings::Calls),
        shader!(highlight, &clipping).bindings(Bindings::Calls),
        shader!(highlight_evidence, precise, byte_mask, highlight_common).bindings(Bindings::Calls),
        shader!(highlight_restoration, precise, byte_mask, highlight_common),
        shader!(hlp_calibration).bindings(Bindings::Calls),
        shader!(luma_cluster),
        shader!(multiscale, &clipping, boundary, calibration_common).bindings(Bindings::Calls),
        shader!(ordered_blue_repair, precise, defect_map, defect_search).bindings(Bindings::Calls),
        shader!(phase_extraction).bindings(Bindings::Calls),
        shader!(phase_gain, precise).bindings(Bindings::Calls),
        shader!(pool, pool_cell).bindings(Bindings::Calls),
        shader!(pool_mask, byte_mask, pool_cell).bindings(Bindings::Calls),
        shader!(red_detail).bindings(Bindings::Calls),
        shader!(repair, camera_common).compile(Compilation::Test),
        shader!(rgb_despeckle, precise).bindings(Bindings::Calls),
        shader!(row_guard, &clipping, calibration_common).bindings(Bindings::Calls),
        shader!(sensor_widen),
        shader!(shield_noise).bindings(Bindings::Layout),
        shader!(signed_repair).bindings(Bindings::Calls),
        shader!(sparse_repair, precise).bindings(Bindings::Calls),
    ]
}

fn clipping_wgsl() -> String {
    use clipping_layout::{CLIPPED_CHANNELS, CLIPPING_BITS, CLIPPING_PIXELS_PER_WORD};

    format!(
        "fn clipping_word(pixel: u32) -> u32 {{ return pixel / {CLIPPING_PIXELS_PER_WORD}u; }}\n\
         fn clipping_flags(word: u32, pixel: u32) -> u32 {{\n\
             return (word >> ((pixel % {CLIPPING_PIXELS_PER_WORD}u) * {CLIPPING_BITS}u)) & {CLIPPED_CHANNELS}u;\n\
         }}"
    )
}
