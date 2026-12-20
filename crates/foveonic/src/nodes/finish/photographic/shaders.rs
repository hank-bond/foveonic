//! Assembles the photographic shaders and their shared WGSL for kernel discovery.

use super::{Bindings, Module};

pub(super) fn modules() -> Vec<Module> {
    let boundary = include_str!("../../boundary.wgsl");
    let common = include_str!("common.wgsl");
    vec![
        shader!(local_contrast, boundary, common).bindings(Bindings::Calls),
        shader!(sharpen, boundary, common).bindings(Bindings::Calls),
        shader!(tone, common).bindings(Bindings::Calls),
    ]
}
