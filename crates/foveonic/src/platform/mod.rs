//! Owns what each build target supports, and the threads, locks, channels, files and small records whose implementation differs between native targets and a browser.
//!
//! Shared code consults [`CAPABILITIES`] and calls these modules instead of
//! checking the target itself. Native targets re-export the standard library,
//! so native behavior does not depend on this module. Browser stand-ins run
//! every spawned thread as a cooperative task on the page's one thread.

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::{block_on, files, page, process_id, storage, sync, thread};

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{block_on, files, process_id, storage, sync, thread};

/// What `files::metadata` reports about a path.
pub struct Metadata {
    pub is_file: bool,
    pub is_folder: bool,
    pub length: u64,
    /// Time since the Unix epoch.
    pub modified: std::time::Duration,
}

/// What `files::list` reports about each entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// Symbolic links and special files, which are not followed.
    Other,
}

/// What a build target supports. One constant per target, chosen here.
#[derive(Clone, Copy, Debug)]
pub struct Capabilities {
    pub threads: Threads,
    /// GPU backends the instance may use.
    pub gpu_backends: wgpu::Backends,
    /// The GPU memory limit to use where the device reports no budget. The
    /// memory ledger that splits CPU and GPU totals will read it; nothing does yet.
    pub gpu_memory_bytes: Option<u64>,
    /// Decoded originals and previews kept on disk between sessions.
    pub disk_cache: bool,
    pub jpeg_xl_export: bool,
    pub exports: Exports,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exports {
    /// Exports are staged beside their destination and renamed into place.
    Folders,
    /// Each finished export is offered as a download. There is no folder to
    /// stage in, and DNG export, which rewrites its file in place, is unavailable.
    Downloads,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Threads {
    /// Operating-system threads.
    Native,
    /// Spawned threads are cooperative tasks on the page's one thread, and
    /// the build has no worker threads. The browser stand-ins mark their
    /// types `Send` and `Sync` on that basis, so adding a worker thread to the
    /// browser build needs those stand-ins replaced first.
    Cooperative,
}

#[cfg(not(target_arch = "wasm32"))]
pub const CAPABILITIES: Capabilities = Capabilities {
    threads: Threads::Native,
    gpu_backends: wgpu::Backends::PRIMARY,
    gpu_memory_bytes: None,
    disk_cache: true,
    jpeg_xl_export: true,
    exports: Exports::Folders,
};

/// WebGPU reports no memory budget. GPU memory lives in the browser's GPU
/// process, not the module's heap, so its limit is a fixed conservative value.
#[cfg(target_arch = "wasm32")]
pub const CAPABILITIES: Capabilities = Capabilities {
    threads: Threads::Cooperative,
    gpu_backends: wgpu::Backends::BROWSER_WEBGPU,
    gpu_memory_bytes: Some(2 << 30),
    disk_cache: false,
    jpeg_xl_export: false,
    exports: Exports::Downloads,
};

/// `Send` on native targets. Browser tasks share one thread, so there it holds for every type.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + ?Sized> MaybeSend for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

/// A value each thread sees its own copy of. Browser tasks share one thread,
/// so there each task keeps its own copy. Declares a module named `$name`
/// with `get` and `replace`.
#[macro_export]
macro_rules! task_local {
    ($name:ident: $type:ty) => {
        mod $name {
            #[allow(unused_imports)]
            use super::*;
            #[cfg(not(target_arch = "wasm32"))]
            std::thread_local! {
                static VALUE: std::cell::RefCell<$type> = std::cell::RefCell::default();
            }
            #[cfg(target_arch = "wasm32")]
            static VALUE: std::sync::LazyLock<$crate::platform::thread::TaskLocal<$type>> =
                std::sync::LazyLock::new(Default::default);
            pub fn get() -> $type {
                #[cfg(not(target_arch = "wasm32"))]
                return VALUE.with(|value| value.borrow().clone());
                #[cfg(target_arch = "wasm32")]
                VALUE.get()
            }
            pub fn replace(next: $type) -> $type {
                #[cfg(not(target_arch = "wasm32"))]
                return VALUE.with(|value| value.replace(next));
                #[cfg(target_arch = "wasm32")]
                VALUE.replace(next)
            }
        }
    };
}
