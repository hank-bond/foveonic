//! Combines explicit shader modules owned by each processing domain for the build.

use super::{Compilation, Module};

macro_rules! shader {
    ($name:ident $(, $helper:expr)* $(,)?) => {
        Module::new(
            stringify!($name),
            &[$($helper),*],
            include_str!(concat!(stringify!($name), ".wgsl")),
        )
    };
}

#[path = "../nodes/color/shaders.rs"]
mod color;
#[path = "shaders/display.rs"]
mod display;
#[path = "../nodes/finish/shaders.rs"]
mod finish;
#[path = "../nodes/monochrome/shaders.rs"]
mod monochrome;
#[path = "../nodes/finish/photographic/shaders.rs"]
mod photographic;
#[path = "../nodes/sensor/shaders.rs"]
mod sensor;

pub(super) fn modules() -> Vec<(String, Module)> {
    let mut result = Vec::new();
    let mut add = |group: &str, modules: Vec<Module>| {
        for m in modules {
            result.push((format!("{group}::{}", m.name), m));
        }
    };
    let sample = include_str!("shaders/sample.wgsl");
    add(
        "dng",
        vec![Module::new(
            "encode",
            &[sample],
            include_str!("../dng/encode.wgsl"),
        )],
    );
    add("display", display::modules());
    add("color", color::modules());
    add("finish", finish::modules());
    add("finish::photographic", photographic::modules());
    add("monochrome", monochrome::modules());
    add("sensor", sensor::modules());
    add(
        "noise_calibration",
        vec![Module::new(
            "training",
            &[],
            include_str!("../noise_calibration/training.wgsl"),
        )
        .handles_only()],
    );
    result
}
