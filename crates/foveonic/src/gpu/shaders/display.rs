//! Assembles the scopes and view shaders and their shared WGSL for kernel discovery.

use super::Module;

pub(super) fn modules() -> Vec<Module> {
    let sample = include_str!("sample.wgsl");
    // Storage texture formats cannot be specialized with a WGSL override.
    let view = include_str!("view.wgsl");
    let half = view.replace(
        "texture_storage_2d<rgba32float",
        "texture_storage_2d<rgba16float",
    );
    assert_ne!(view, half, "view shader declares its storage format");
    vec![
        shader!(scopes, sample),
        Module::new("view", &[sample], view).handles_only(),
        Module::new("view_half", &[sample], &half).handles_only(),
    ]
}
