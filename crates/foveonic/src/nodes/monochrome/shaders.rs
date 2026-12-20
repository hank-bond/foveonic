//! Assembles the monochrome shaders and their shared WGSL for kernel discovery.

use super::Module;

pub(super) fn modules() -> Vec<Module> {
    vec![shader!(mono), shader!(texture)]
}
