//! Starts the interface in a native window or a browser page, and owns the dialogs and storage location that differ between them.

#[cfg(browser)]
mod browser;
#[cfg(browser)]
pub use browser::{
    main, pick_destination, pick_file, pick_files, pick_folder, storage_directory,
    take_chosen_folder, REPORTS_PRESENT,
};

#[cfg(not(browser))]
mod native;
#[cfg(not(browser))]
pub use native::{
    main, pick_destination, pick_file, pick_files, pick_folder, storage_directory,
    take_chosen_folder, REPORTS_PRESENT,
};
