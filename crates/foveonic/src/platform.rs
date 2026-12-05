//! Spike: names threads, locks, channels and source files once, as the standard library on native targets and as cooperative tasks and chosen files in a browser.

#[cfg(target_arch = "wasm32")]
#[path = "platform_browser.rs"]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::{files, pause, storage, sync, thread};

#[cfg(not(target_arch = "wasm32"))]
pub mod thread {
    pub use std::thread::*;
}
#[cfg(not(target_arch = "wasm32"))]
pub mod sync {
    pub use std::sync::{mpsc, Condvar, Mutex, MutexGuard, WaitTimeoutResult};
}

/// `Send` on native targets. Browser tasks share one thread, so there it holds for every type.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + ?Sized> MaybeSend for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

/// Opens original files for reading by byte range.
#[cfg(not(target_arch = "wasm32"))]
pub mod files {
    pub use std::fs::File;
    pub fn open(path: &std::path::Path) -> std::io::Result<File> {
        File::open(path)
    }
    pub fn length(file: &File) -> std::io::Result<u64> {
        Ok(file.metadata()?.len())
    }
}
