//! Assembles the monochrome shaders and their shared WGSL for kernel discovery.

use super::{Bindings, Module};

pub(super) fn modules() -> Vec<Module> {
    vec![
        shader!(mono).bindings(Bindings::Calls),
        shader!(texture).bindings(Bindings::Calls),
    ]
}
