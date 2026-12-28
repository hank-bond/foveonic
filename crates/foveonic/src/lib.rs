//! Shares X3F decoding and GPU photo processing between photographic and DNG exports.
// In a browser, `std::fs::File` is a placeholder without a destructor.
// Native code drops real handles explicitly at a known point.
#![cfg_attr(browser, allow(clippy::drop_non_drop))]

pub mod acquisition;
mod capture_metadata;
pub mod color_space;
pub mod crop;
mod decode_pool;
pub mod diagnostics;
// Only builds with a temporary directory keep a disk cache, so it opens files itself.
#[allow(clippy::disallowed_methods)]
pub mod disk_cache;
pub mod dng;
pub mod export;
mod file_permissions;
pub mod files;
mod gpu;
pub mod priority;
pub use gpu::device_features as gpu_device_features;
pub use gpu::instance_descriptor as gpu_instance_descriptor;
pub use gpu::map_readback;
pub use gpu::memory_hints as gpu_memory_hints;
pub use gpu::recent_stages as recent_gpu_stages;
/// GPU memory the engine holds, by owner, and what the device reports.
pub mod gpu_memory {
    pub use crate::gpu::{DeviceMemory, MemoryReport, MemoryWindow, Owner, OwnerBytes};
}
mod graph;
pub mod image;
pub mod importing;
mod input_error;
pub mod inspection;
mod interactive;
pub mod json_file;
mod nodes;
pub mod noise_calibration;
pub use nodes::color::noise;
pub mod output;
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
pub mod platform;
pub mod preview;
pub mod profile;
mod recipe;
pub mod render;
pub mod review;
pub mod rotation;
pub mod scopes;
pub mod shared_settings;
pub mod sidecar;
pub mod source;
pub mod support;
mod x3f;

#[cfg(test)]
mod controls_test;
#[cfg(test)]
mod gpu_test;
#[cfg(test)]
mod test_fixtures;

/// The directory of tracked originals that ignored tests marked `originals` open by name.
#[cfg(any(test, feature = "test-support"))]
pub fn test_originals() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var_os("FOVEONIC_FIXTURE_DIR")
            .expect("set FOVEONIC_FIXTURE_DIR to the tracked originals, as the test planner does"),
    )
}
