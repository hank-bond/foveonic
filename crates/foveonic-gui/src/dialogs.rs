//! Asks for folders and files through native dialogs, or through the page in a browser.

use std::path::{Path, PathBuf};

/// Choose a folder of photographs to open. A browser answers later through the
/// page, so there this returns nothing and the choice arrives as an opened folder.
pub fn pick_folder(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    return native(title, start).pick_folder();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (title, start);
        crate::web::request_folder();
        None
    }
}

/// Choose a folder to write into. A browser page has none to offer yet.
pub fn pick_destination(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    return native(title, start).pick_folder();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (title, start);
        None
    }
}

pub fn pick_files(filter: &str, extensions: &[&str]) -> Option<Vec<PathBuf>> {
    #[cfg(not(target_arch = "wasm32"))]
    return rfd::FileDialog::new()
        .add_filter(filter, extensions)
        .pick_files();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (filter, extensions);
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn native(title: &str, start: Option<&Path>) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new().set_title(title);
    match start {
        Some(start) => dialog.set_directory(start),
        None => dialog,
    }
}
