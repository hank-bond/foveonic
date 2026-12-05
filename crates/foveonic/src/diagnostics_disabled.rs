//! Keeps diagnostic call sites compiling on browser builds, which record no traces.

pub use crate::profile::Mode;

#[path = "diagnostics/io.rs"]
pub(crate) mod io;

use std::marker::PhantomData;
use web_time::Instant;

#[derive(Clone, Copy, Debug)]
pub enum Category {
    Ui,
    Coordinator,
    Cache,
    Io,
    Cpu,
    Graph,
    Gpu,
    Presentation,
    Scenario,
    Memory,
}

pub fn active_mode() -> Mode {
    Mode::Off
}
#[inline]
pub fn enabled() -> bool {
    false
}
pub fn capture_id() -> Option<u64> {
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub task: u64,
    pub revision: u64,
    pub photo: u64,
    pub purpose: &'static str,
    pub node: Option<u64>,
}

pub fn photo_id(path: &std::path::Path) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    hash.finish()
}
pub fn current_context() -> Option<Context> {
    None
}
pub struct ContextGuard;
pub fn enter(_: Context) -> ContextGuard {
    ContextGuard
}
pub fn with_context<T>(_: Option<Context>, work: impl FnOnce() -> T) -> T {
    work()
}

#[derive(Clone, Copy, Debug)]
pub struct Timestamp(());
impl Timestamp {
    pub fn nanoseconds(self) -> u64 {
        0
    }
}
pub fn timestamp() -> Option<Timestamp> {
    None
}
pub fn timestamp_at(_: Instant) -> Option<Timestamp> {
    None
}

pub struct Fields<'a>(PhantomData<&'a mut ()>);
impl Fields<'_> {
    pub fn u64(&mut self, _: &str, _: u64) -> &mut Self {
        self
    }
    pub fn i64(&mut self, _: &str, _: i64) -> &mut Self {
        self
    }
    pub fn f64(&mut self, _: &str, _: f64) -> &mut Self {
        self
    }
    pub fn bool(&mut self, _: &str, _: bool) -> &mut Self {
        self
    }
    pub fn str(&mut self, _: &str, _: &str) -> &mut Self {
        self
    }
    pub fn flow(&mut self, _: u64, _: bool) -> &mut Self {
        self
    }
}

pub fn event(_: Category, _: &str, _: impl FnOnce(&mut Fields<'_>)) {}
pub(crate) fn event_in_capture(
    _: u64,
    _: Category,
    _: &str,
    _: impl FnOnce(&mut Fields<'_>),
) -> bool {
    false
}
pub fn flow(_: Category, _: &str, _: u64, _: bool, _: impl FnOnce(&mut Fields<'_>)) {}

pub struct Scope;
#[inline]
pub fn scope(_: Category, _: &str) -> Scope {
    Scope
}
pub fn scope_with(_: Category, _: &str, _: impl FnOnce(&mut Fields<'_>)) -> Scope {
    Scope
}
pub fn interval(_: Category, _: &str, _: Timestamp, _: Timestamp, _: impl FnOnce(&mut Fields<'_>)) {
}
pub fn elapsed_interval(
    _: Category,
    _: &str,
    _: Instant,
    _: Instant,
    _: impl FnOnce(&mut Fields<'_>),
) {
}
pub fn interval_since(_: Category, _: &str, _: Instant, _: impl FnOnce(&mut Fields<'_>)) {}
pub fn counter(_: Category, _: &str, _: f64) {}

pub struct GpuInterval {
    pub capture_id: u64,
    pub submission: u64,
    pub clock_id: u64,
    pub start_tick: u64,
    pub end_tick: u64,
    pub nanoseconds_per_tick: f64,
}
pub fn gpu_interval(_: &str, _: &GpuInterval, _: impl FnOnce(&mut Fields<'_>)) -> bool {
    false
}

// Capture control keeps its shape so the desktop interface compiles. Starting a capture fails.
#[derive(Clone, Copy, Debug)]
pub struct CaptureConfig {
    pub mode: Mode,
    pub buffer_kib: u32,
}
impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Wall,
            buffer_kib: 0,
        }
    }
}
#[derive(Debug)]
pub struct SavedCapture {
    pub directory: std::path::PathBuf,
    pub trace: std::path::PathBuf,
    pub manifest: std::path::PathBuf,
    pub summary: std::path::PathBuf,
    pub trace_bytes: u64,
}
type CaptureReply<T> =
    crate::source::Result<crate::platform::sync::mpsc::Receiver<crate::source::Result<T>>>;
#[derive(Clone, Default)]
pub struct Recorder;
impl Recorder {
    pub fn new() -> Self {
        Self
    }
    pub fn start(&self, _config: CaptureConfig) -> CaptureReply<()> {
        Err("diagnostic capture is unavailable in a browser".into())
    }
    pub fn stop_save(
        &self,
        _directory: std::path::PathBuf,
        _manifest: serde_json::Value,
    ) -> CaptureReply<SavedCapture> {
        Err("diagnostic capture is unavailable in a browser".into())
    }
    pub fn stop_save_retaining(
        &self,
        _directory: std::path::PathBuf,
        _manifest: serde_json::Value,
        _keep: usize,
    ) -> CaptureReply<SavedCapture> {
        Err("diagnostic capture is unavailable in a browser".into())
    }
}
