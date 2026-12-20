//! Assembles the color shaders and their shared WGSL for kernel discovery.

use super::{Bindings, Module};

pub(super) fn modules() -> Vec<Module> {
    let precise = include_str!("../../gpu/shaders/precise.wgsl");
    let noise_common = include_str!("noise_common.wgsl");
    let uv_shared = include_str!("uv_shared.wgsl");
    let byte_mask = include_str!("../sensor/byte_mask.wgsl");
    vec![
        shader!(blue_guided_reconstruct, precise).bindings(Bindings::Layout),
        shader!(cell_gain, precise).bindings(Bindings::Layout),
        shader!(channel_noise_replace).bindings(Bindings::Layout),
        shader!(chroma).bindings(Bindings::Calls),
        shader!(chromatic_ratio, precise),
        shader!(code_gain).bindings(Bindings::Calls),
        shader!(color_dq).bindings(Bindings::Calls),
        shader!(directional_banding, noise_common),
        shader!(extract_blue),
        shader!(highlight_stream).bindings(Bindings::Calls),
        shader!(histogram_bilateral).bindings(Bindings::Layout),
        shader!(log_reconstruction).bindings(Bindings::Calls),
        shader!(matrix).bindings(Bindings::Calls),
        shader!(neighborhood_decorrelate, precise),
        shader!(neighborhood_decorrelate_stats, precise),
        shader!(noise_base, noise_common),
        shader!(noise_column, noise_common),
        shader!(noise_luminance, noise_common).bindings(Bindings::Calls),
        shader!(noise_stitch, noise_common),
        shader!(packed_lab, precise).bindings(Bindings::Calls),
        shader!(pattern).bindings(Bindings::Layout),
        shader!(purple_fringe, precise).bindings(Bindings::Calls),
        shader!(pyramid_resample),
        shader!(range_reconstruction).bindings(Bindings::Calls),
        shader!(raw_color_blend_chroma, precise, uv_shared).bindings(Bindings::Calls),
        shader!(raw_color_blend_neutralize, precise, byte_mask).bindings(Bindings::Calls),
        shader!(raw_color_blend_response, precise).bindings(Bindings::Calls),
        shader!(residual_finish, precise, byte_mask).bindings(Bindings::Calls),
        shader!(rgb_prefilter_blend, precise),
        shader!(rgb_prefilter_gain),
        shader!(rgb_prefilter_range, precise),
        shader!(scalar_bilateral, precise).bindings(Bindings::Layout),
        shader!(sector_color, precise).bindings(Bindings::Calls),
        shader!(spatial_color_gain, precise).bindings(Bindings::Calls),
        shader!(texture, noise_common),
        shader!(two_scale_noise_blend, precise),
        shader!(two_scale_noise_guide, precise),
        shader!(two_scale_noise_map, precise),
        shader!(two_scale_noise_recursive, precise),
        shader!(two_scale_noise_residual, precise),
        shader!(uv_repair_classify, precise).bindings(Bindings::Layout),
        shader!(uv_repair_convert, precise, uv_shared).bindings(Bindings::Calls),
        shader!(weighted_white_balance),
    ]
}
