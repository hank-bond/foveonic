//! Calls into the hosting page: the files it chose, its storage, downloads and console reports.

use super::cooperative;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

#[link(wasm_import_module = "foveonic_event_loop")]
extern "C" {
    fn read_file(task: u32, file: u32, offset: f64, target: *mut u8, bytes: u32) -> i32;
    // Returns the record's byte length and holds it for `store_read`, or a negative value.
    fn store_length(key: *const u8, key_bytes: u32) -> i32;
    fn store_read(target: *mut u8);
    fn store_write(key: *const u8, key_bytes: u32, value: *const u8, value_bytes: u32) -> i32;
    fn download(name: *const u8, name_bytes: u32, bytes: *const u8, length: u32) -> i32;
    fn report(message: *const u8, message_bytes: u32);
}

/// A file the page chose, which it reads by handle and byte range.
#[derive(Clone, Copy)]
pub struct Chosen {
    pub handle: u32,
    pub length: u64,
    pub modified_milliseconds: u64,
}
thread_local! {
    static CHOSEN: RefCell<BTreeMap<PathBuf, Chosen>> = RefCell::default();
    static CHOSEN_FOLDERS: RefCell<BTreeSet<PathBuf>> = RefCell::default();
}

/// The page registers each chosen file before announcing its folder. The
/// folders that hold it exist from then on.
pub fn register(path: PathBuf, file: Chosen) {
    CHOSEN_FOLDERS
        .with_borrow_mut(|folders| folders.extend(path.ancestors().skip(1).map(Path::to_owned)));
    CHOSEN.with_borrow_mut(|files| files.insert(path, file));
}
/// A chosen folder exists even when it holds no photos.
pub fn register_folder(path: PathBuf) {
    CHOSEN_FOLDERS.with_borrow_mut(|folders| folders.insert(path));
}
pub(super) fn chosen(path: &Path) -> Option<Chosen> {
    CHOSEN.with_borrow(|files| files.get(path).copied())
}
pub(super) fn is_folder(path: &Path) -> bool {
    CHOSEN_FOLDERS.with_borrow(|folders| folders.contains(path))
}
pub(super) fn listed(folder: &Path) -> Vec<(PathBuf, super::files::Kind)> {
    let mut entries = BTreeMap::new();
    CHOSEN.with_borrow(|files| {
        for file in files.keys() {
            let Ok(inside) = file.strip_prefix(folder) else {
                continue;
            };
            let mut components = inside.components();
            let Some(child) = components.next() else {
                continue;
            };
            let kind = if components.next().is_some() {
                super::files::Kind::Folder
            } else {
                super::files::Kind::File
            };
            entries.insert(folder.join(child), kind);
        }
    });
    entries.into_iter().collect()
}
pub(super) fn missing(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{} is not a chosen file", path.display()),
    )
}

/// Read from `offset` into `buffer`, suspending the calling task.
#[track_caller]
pub(super) fn read(file: &Chosen, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
    let count = (buffer.len() as u64).min(file.length.saturating_sub(offset));
    if count == 0 {
        return Ok(0);
    }
    let task = cooperative::suspend();
    // SAFETY: the page writes at most `count` bytes into this buffer.
    let read = unsafe {
        read_file(
            task,
            file.handle,
            offset as f64,
            buffer.as_mut_ptr(),
            count as u32,
        )
    };
    cooperative::resumed(task);
    if read < 0 {
        return Err(io::Error::other("the browser could not read the file"));
    }
    Ok(read as usize)
}

pub(super) fn stored(key: &str) -> Option<Vec<u8>> {
    // SAFETY: the page reads the key and then fills exactly the length it reported.
    unsafe {
        let length = store_length(key.as_ptr(), key.len() as u32);
        if length < 0 {
            return None;
        }
        let mut bytes = vec![0; length as usize];
        store_read(bytes.as_mut_ptr());
        Some(bytes)
    }
}
pub(super) fn store(key: &str, value: &[u8]) -> io::Result<()> {
    // SAFETY: the page only reads the two byte ranges.
    let stored = unsafe {
        store_write(
            key.as_ptr(),
            key.len() as u32,
            value.as_ptr(),
            value.len() as u32,
        )
    };
    if stored < 0 {
        return Err(io::Error::other("the browser refused to store the record"));
    }
    Ok(())
}

/// Offer `bytes` as a download named after the file name of `path`.
pub(super) fn download_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("an export needs a file name"))?
        .to_string_lossy();
    // SAFETY: the page only reads the two byte ranges.
    let offered = unsafe {
        download(
            name.as_ptr(),
            name.len() as u32,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    if offered < 0 {
        return Err(io::Error::other("the browser refused the download"));
    }
    Ok(())
}

/// Write an error to the page's console without stopping.
pub(super) fn report_error(message: &str) {
    // SAFETY: the page only reads the byte range.
    unsafe { report(message.as_ptr(), message.len() as u32) }
}
