//! Shares X3F decoding and GPU photo processing between photographic and DNG exports.
// Browser builds have placeholder file handles and diagnostic scopes without
// destructors. Native code still drops real ones explicitly at a known point.
#![cfg_attr(target_arch = "wasm32", allow(clippy::drop_non_drop))]

mod capture_metadata;
pub mod color_space;
#[cfg(target_arch = "wasm32")]
pub mod cooperative;
pub mod crop;
mod decode_pool;
#[cfg_attr(target_arch = "wasm32", path = "diagnostics_disabled.rs")]
pub mod diagnostics;
pub mod disk_cache;
pub mod dng;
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
