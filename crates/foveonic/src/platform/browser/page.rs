//! Calls into the hosting page: the files it chose, its storage, downloads and console reports.

use super::cooperative;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use wasm_bindgen::prelude::*;

// `read_file` suspends, so it takes only i32 and f64 for wasm-bindgen to
// import it directly; see `cooperative`.
#[wasm_bindgen(module = "/src/platform/browser/event_loop.js")]
extern "C" {
    /// Holds a chosen file and returns the handle reads name it by.
    #[wasm_bindgen(js_name = addFile)]
    pub fn add_file(file: JsValue) -> u32;
    fn attach(exports: JsValue);
    fn read_file(task: i32, file: i32, offset: f64, target: i32, bytes: i32) -> i32;
    fn download(name: &str, bytes: &[u8]) -> bool;
    fn report(message: &str);
}
#[wasm_bindgen(module = "/src/platform/browser/records.js")]
extern "C" {
    // Page storage can refuse to be read or written, so these catch.
    #[wasm_bindgen(js_name = readRecord, catch)]
    fn read_record(path: &str) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(js_name = writeRecord, catch)]
    fn write_record(path: &str, text: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(js_name = forgetRecord, catch)]
    fn forget_record(path: &str) -> Result<(), JsValue>;
    /// What the page calls when the person chooses files.
    #[wasm_bindgen(thread_local_v2, js_name = records)]
    pub static RECORDS: JsValue;
}

/// Hands the page the module's exports, which the event loop needs to switch
/// stacks. Call it before any task starts.
pub fn attach_page() {
    attach(wasm_bindgen::exports());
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
    // The page writes at most `count` bytes into this buffer.
    let read = read_file(
        task as i32,
        file.handle as i32,
        offset as f64,
        buffer.as_mut_ptr() as i32,
        count as i32,
    );
    cooperative::resumed(task);
    if read < 0 {
        return Err(io::Error::other("the browser could not read the file"));
    }
    Ok(read as usize)
}

pub(super) fn stored(key: &str) -> io::Result<Option<Vec<u8>>> {
    read_record(key)
        .map(|text| text.map(String::into_bytes))
        .map_err(|error| {
            io::Error::other(format!("the browser could not read the record: {error:?}"))
        })
}
pub(super) fn store(key: &str, value: &[u8]) -> io::Result<()> {
    let text = std::str::from_utf8(value)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a record must be text"))?;
    write_record(key, text).map_err(|error| {
        io::Error::other(format!(
            "the browser refused to store the record: {error:?}"
        ))
    })
}
pub(super) fn forget(key: &str) -> io::Result<()> {
    forget_record(key).map_err(|error| {
        io::Error::other(format!(
            "the browser refused to remove the record: {error:?}"
        ))
    })
}

/// Offer `bytes` as a download named after the file name of `path`.
pub(super) fn download_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("an export needs a file name"))?
        .to_string_lossy();
    if !download(&name, bytes) {
        return Err(io::Error::other("the browser refused the download"));
    }
    Ok(())
}

/// Write an error to the page's console without stopping.
pub(super) fn report_error(message: &str) {
    report(message)
}
