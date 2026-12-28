//! Starts the interface in a native window or a browser page, and owns the dialogs and storage location that differ between them.

// A browser page can keep edits in page storage instead of the source folder.
pub const UPGRADE_SIDECARS: bool = !cfg!(browser);

pub mod appearance;
#[cfg(browser)]
mod browser;
#[cfg(browser)]
pub use browser::{
    main, pick_destination, pick_file, pick_files, pick_folder, storage_directory,
    take_chosen_folder, REPORTS_PRESENT,
};

#[cfg(not(browser))]
pub mod monitor;
/// A browser page opens on no monitor of its own.
#[cfg(browser)]
pub mod monitor {
    pub fn requested() -> Option<&'static str> {
        None
    }

    pub fn current(_: &eframe::Frame) -> serde_json::Value {
        serde_json::Value::Null
    }
}
#[cfg(not(browser))]
mod native;
#[cfg(not(browser))]
pub use native::{
    main, pick_destination, pick_file, pick_files, pick_folder, storage_directory,
    take_chosen_folder, REPORTS_PRESENT,
};
