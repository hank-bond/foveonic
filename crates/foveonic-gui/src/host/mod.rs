//! Starts the interface in a native window or a browser page, and owns the dialogs and storage location that differ between them.

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::{
    main, pick_destination, pick_files, pick_folder, storage_directory, take_chosen_folder,
    REPORTS_PRESENT,
};

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{
    main, pick_destination, pick_files, pick_folder, storage_directory, take_chosen_folder,
    REPORTS_PRESENT,
};
