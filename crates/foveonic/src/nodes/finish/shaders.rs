//! Assembles the finish shaders and their shared WGSL for kernel discovery.

use super::{Bindings, Compilation, Module};

pub(super) fn modules() -> Vec<Module> {
    let precise = include_str!("../../gpu/shaders/precise.wgsl");
    let sample = include_str!("../../gpu/shaders/sample.wgsl");
    let boundary = include_str!("../boundary.wgsl");
    let adaptive_apply = include_str!("adaptive_apply.wgsl");
    let adaptive_common = include_str!("adaptive_common.wgsl");
    let brightness_guide = include_str!("brightness_guide.wgsl");
    let color_editor_selection = include_str!("color_editor_selection.wgsl");
    let dehaze_common = include_str!("dehaze_common.wgsl");
    let hdr_response = include_str!("hdr_response.wgsl");
    let oklab = include_str!("oklab.wgsl");
    let perceptual_color = include_str!("perceptual_color.wgsl");
    let perceptual_saturation = include_str!("perceptual_saturation.wgsl");
    let saturation_guard = include_str!("saturation_guard.wgsl");
    let sharpen_common = include_str!("sharpen_common.wgsl");
    let byte_mask = include_str!("../sensor/byte_mask.wgsl");
    vec![
        shader!(
            adaptive_gain,
            brightness_guide,
            hdr_response,
            adaptive_common,
            adaptive_apply
        )
        .bindings(Bindings::Calls),
        shader!(
            adaptive_gain_same_grid,
            brightness_guide,
            hdr_response,
            adaptive_common,
            adaptive_apply
        )
        .bindings(Bindings::Calls),
        shader!(
            adaptive_tone,
            brightness_guide,
            hdr_response,
            adaptive_common
        )
        .part(include_str!("adaptive_tone_regions.wgsl"))
        .bindings(Bindings::Calls),
        shader!(
            advanced_color,
            color_editor_selection,
            perceptual_color,
            perceptual_saturation
        )
        .bindings(Bindings::Calls),
        shader!(box_contrast_apply, precise).bindings(Bindings::Calls),
        shader!(box_contrast_horizontal).bindings(Bindings::Calls),
        shader!(code_channel_map, precise).bindings(Bindings::Calls),
        shader!(code_crop).bindings(Bindings::Calls),
        shader!(code_response).bindings(Bindings::Calls),
        shader!(
            color_editor,
            boundary,
            color_editor_selection,
            perceptual_color,
            perceptual_saturation
        )
        .part(include_str!("color_editor_response.wgsl"))
        .bindings(Bindings::Calls),
        shader!(color_editor_pick, color_editor_selection),
        shader!(color_sharpen).bindings(Bindings::Calls),
        shader!(dehaze).bindings(Bindings::Calls),
        shader!(dehaze_estimate, dehaze_common).bindings(Bindings::Calls),
        shader!(dehaze_minimum).bindings(Bindings::Calls),
        shader!(dehaze_test, dehaze_common).compile(Compilation::Test),
        shader!(encode, sample).bindings(Bindings::Calls),
        shader!(linear_basis).bindings(Bindings::Calls),
        shader!(linear_gain).bindings(Bindings::Calls),
        shader!(mask_image, byte_mask).bindings(Bindings::Calls),
        shader!(perceptual_grade, perceptual_color, perceptual_saturation)
            .bindings(Bindings::Calls),
        shader!(proportional_sharpen, precise).bindings(Bindings::Calls),
        shader!(reference_saturation, saturation_guard).bindings(Bindings::Calls),
        shader!(resample),
        shader!(resize, sample, boundary).bindings(Bindings::Calls),
        shader!(root_detail).bindings(Bindings::Calls),
        shader!(shadow_neutralize, boundary, oklab).bindings(Bindings::Calls),
        shader!(sharp_signal, sharpen_common).bindings(Bindings::Calls),
        shader!(sharpen, sharpen_common).bindings(Bindings::Calls),
        shader!(signed_response, saturation_guard).bindings(Bindings::Calls),
        shader!(tone).bindings(Bindings::Calls),
        shader!(tone_equalizer, boundary, brightness_guide, hdr_response).bindings(Bindings::Calls),
        shader!(wavelet_contrast, precise),
        shader!(white_balance_pick),
    ]
}
