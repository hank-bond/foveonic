//! Declares the shared target names.

#[path = "../foveonic/src/platform/targets.rs"]
mod targets;

fn main() {
    targets::declare();
}
