//! Declares the shared target names.

#[path = "../foveonic/src/platform/targets.rs"]
mod targets;

fn main() {
    targets::declare();
    println!("cargo:rerun-if-changed=build.rs");
}
