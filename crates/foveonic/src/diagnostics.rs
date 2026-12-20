//! Records bounded application traces through Perfetto with shared clocks and scalar correlation.

pub use crate::profile::Mode;

pub(crate) mod io;
#[cfg_attr(browser, path = "diagnostics/perfetto_unavailable.rs")]
mod perfetto;

use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
    marker::PhantomData,
    rc::Rc,
    sync::atomic::{AtomicU64, AtomicU8, Ordering},
};
use web_time::Instant;

// Trace capture is unavailable in the browser build.
#[allow(clippy::disallowed_methods)]
#[path = "diagnostics_capture.rs"]
mod capture;
pub use capture::{CaptureConfig, Recorder, SavedCapture};

/// Stable categories share the order of the SDK registrations in `perfetto`.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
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

static MODE: AtomicU8 = AtomicU8::new(0);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static EMISSION: crate::platform::sync::RwLock<()> = crate::platform::sync::RwLock::new(());
static TRANSITION_DROPS: AtomicU64 = AtomicU64::new(0);

pub fn active_mode() -> Mode {
    match MODE.load(Ordering::Acquire) {
        1 => Mode::Wall,
        2 => Mode::Gpu,
        _ => Mode::Off,
    }
}
#[inline]
pub fn enabled() -> bool {
    MODE.load(Ordering::Relaxed) != 0
}
pub fn capture_id() -> Option<u64> {
    enabled().then(|| GENERATION.load(Ordering::Acquire))
}

/// Scalar correlation only. Keeping context never keeps pixels or a Source alive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// Foreground coordinator task. Zero denotes work outside that coordinator.
    pub task: u64,
    pub revision: u64,
    pub photo: u64,
    pub purpose: &'static str,
    pub node: Option<u64>,
}

/// Identify a source in a capture without opening, canonicalizing or retaining it.
pub fn photo_id(path: &std::path::Path) -> u64 {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    hash.finish()
}
thread_local! {
    static CONTEXT: Cell<Option<Context>> = const { Cell::new(None) };
}
pub fn current_context() -> Option<Context> {
    enabled().then(|| CONTEXT.get()).flatten()
}
/// A thread-local context must be restored on the thread that entered it.
pub struct ContextGuard {
    previous: Option<Option<Context>>,
    thread: PhantomData<Rc<()>>,
}
impl Drop for ContextGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous {
            CONTEXT.set(previous);
        }
    }
}
pub fn enter(context: Context) -> ContextGuard {
    replace_context(Some(context))
}
fn replace_context(context: Option<Context>) -> ContextGuard {
    ContextGuard {
        previous: enabled().then(|| CONTEXT.replace(context)),
        thread: PhantomData,
    }
}
pub fn with_context<T>(context: Option<Context>, work: impl FnOnce() -> T) -> T {
    let _context = replace_context(context);
    work()
}

/// A timestamp in Perfetto's CPU clock, belonging to one capture generation.
#[derive(Clone, Copy, Debug)]
pub struct Timestamp {
    clock: u32,
    nanoseconds: u64,
    capture: u64,
}
impl Timestamp {
    pub fn nanoseconds(self) -> u64 {
        self.nanoseconds
    }
}
pub fn timestamp() -> Option<Timestamp> {
    let capture = capture_id()?;
    let (clock, nanoseconds) = perfetto::now()?;
    Some(Timestamp {
        clock,
        nanoseconds,
        capture,
    })
}
/// Anchor an already measured host interval to the backend clock. No second
/// origin or independently placed timeline is introduced by legacy measurements.
pub fn timestamp_at(instant: Instant) -> Option<Timestamp> {
    if !enabled() {
        return None;
    }
    let host = Instant::now();
    let mut timestamp = timestamp()?;
    timestamp.nanoseconds = timestamp.nanoseconds.saturating_sub(
        host.saturating_duration_since(instant)
            .as_nanos()
            .min(u64::MAX as u128) as u64,
    );
    Some(timestamp)
}

/// The event shapes the recording backend emits.
enum Kind {
    Instant,
    SliceBegin,
    SliceEnd,
    Counter,
}

/// Typed attributes are constructed only inside an enabled recording callback,
/// or in tests while the thread captures events.
pub struct Fields<'a>(Sink<'a>);
enum Sink<'a> {
    Trace(&'a mut perfetto::Event),
    #[cfg(test)]
    Capture(&'a mut test_events::Event),
}
impl Fields<'_> {
    pub fn u64(&mut self, key: &str, value: u64) -> &mut Self {
        match &mut self.0 {
            Sink::Trace(event) => event.u64(key, value),
            #[cfg(test)]
            Sink::Capture(event) => event.add(key, value),
        }
        self
    }
    pub fn i64(&mut self, key: &str, value: i64) -> &mut Self {
        match &mut self.0 {
            Sink::Trace(event) => event.i64(key, value),
            #[cfg(test)]
            Sink::Capture(event) => event.add(key, value),
        }
        self
    }
    pub fn f64(&mut self, key: &str, value: f64) -> &mut Self {
        match &mut self.0 {
            Sink::Trace(event) => event.f64(key, value),
            #[cfg(test)]
            Sink::Capture(event) => event.add(key, value),
        }
        self
    }
    pub fn bool(&mut self, key: &str, value: bool) -> &mut Self {
        match &mut self.0 {
            Sink::Trace(event) => event.bool(key, value),
            #[cfg(test)]
            Sink::Capture(event) => event.add(key, value),
        }
        self
    }
    pub fn str(&mut self, key: &str, value: &str) -> &mut Self {
        match &mut self.0 {
            Sink::Trace(event) if value.contains('\0') => {
                event.str(key, &value.replace('\0', "�"));
            }
            Sink::Trace(event) => event.str(key, value),
            #[cfg(test)]
            Sink::Capture(event) => event.add(key, value),
        }
        self
    }
    pub fn flow(&mut self, id: u64, terminating: bool) -> &mut Self {
        match &mut self.0 {
            Sink::Trace(event) => event.flow(id, terminating),
            #[cfg(test)]
            Sink::Capture(_) => {}
        }
        self
    }
    fn context(&mut self) {
        if let Some(context) = current_context() {
            self.u64("task", context.task)
                .u64("revision", context.revision)
                .u64("photo", context.photo)
                .str("purpose", context.purpose);
            if let Some(node) = context.node {
                self.u64("node", node);
            }
        }
    }
}

fn recording(category: Category) -> bool {
    enabled() && perfetto::category_enabled(category)
}
fn emit(
    category: Category,
    kind: Kind,
    name: &str,
    expected: Option<u64>,
    fields: impl FnOnce(&mut Fields<'_>),
) -> bool {
    if !recording(category) {
        return false;
    }
    let Ok(_emission) = EMISSION.try_read() else {
        if recording(category) && (expected.is_none() || expected == capture_id()) {
            TRANSITION_DROPS.fetch_add(1, Ordering::Relaxed);
        }
        return false;
    };
    if !recording(category) || expected.is_some_and(|expected| capture_id() != Some(expected)) {
        return false;
    }
    perfetto::emit(category, kind, name, |event| {
        let mut values = Fields(Sink::Trace(event));
        values.context();
        fields(&mut values);
    });
    true
}
pub fn event(category: Category, name: &str, fields: impl FnOnce(&mut Fields<'_>)) {
    #[cfg(test)]
    let Some(fields) = test_events::capture(name, fields) else {
        return;
    };
    emit(category, Kind::Instant, name, None, fields);
}
/// Asynchronous observations belong to their originating capture, even if a
/// stop/start transition races their arrival. Emission never waits for that transition.
pub(crate) fn event_in_capture(
    capture: u64,
    category: Category,
    name: &str,
    fields: impl FnOnce(&mut Fields<'_>),
) -> bool {
    #[cfg(test)]
    let Some(fields) = test_events::capture(name, fields) else {
        return true;
    };
    emit(category, Kind::Instant, name, Some(capture), fields)
}
pub fn flow(
    category: Category,
    name: &str,
    id: u64,
    terminating: bool,
    fields: impl FnOnce(&mut Fields<'_>),
) {
    event(category, name, |values| {
        values.flow(id, terminating);
        fields(values);
    });
}

/// CPU scopes enter and leave on one actual thread. Task lifetime uses flows.
pub struct Scope {
    category: Category,
    capture: Option<u64>,
    thread: PhantomData<Rc<()>>,
}
impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(capture) = self.capture {
            emit(self.category, Kind::SliceEnd, "", Some(capture), |_| {});
        }
    }
}
#[inline]
pub fn scope(category: Category, name: &str) -> Scope {
    scope_with(category, name, |_| {})
}
pub fn scope_with(category: Category, name: &str, fields: impl FnOnce(&mut Fields<'_>)) -> Scope {
    let capture = if let Some(capture) = capture_id().filter(|_| recording(category)) {
        emit(category, Kind::SliceBegin, name, Some(capture), fields).then_some(capture)
    } else {
        None
    };
    Scope {
        category,
        capture,
        thread: PhantomData,
    }
}

/// Retrospective elapsed intervals are observations with explicit endpoints.
/// Actual CPU execution uses scoped slices. Overlapping observations neither
/// invent thread nesting nor grow a catalogue of one-use synthetic tracks.
/// Records an interval between two backend timestamps. Callers with host
/// `Instant`s use `elapsed_interval`, which anchors both on one clock reading.
fn interval(
    category: Category,
    name: &str,
    start: Timestamp,
    end: Timestamp,
    fields: impl FnOnce(&mut Fields<'_>),
) {
    if Some(start.capture) != capture_id()
        || start.capture != end.capture
        || start.clock != end.clock
        || start.nanoseconds > end.nanoseconds
    {
        return;
    }
    event_in_capture(start.capture, category, name, |values| {
        values
            .u64("start_ns", start.nanoseconds)
            .u64("end_ns", end.nanoseconds)
            .u64("duration_ns", end.nanoseconds - start.nanoseconds)
            .u64("cpu_clock_id", start.clock as u64)
            .str("interval_kind", "elapsed_cpu_clock");
        fields(values);
    });
}
/// Both endpoints share one backend clock reading, so the recorded interval keeps
/// the host duration and order. Anchoring each endpoint separately adds the
/// latency between two clock reads, which can exceed short intervals. A
/// `finished` before `started` records a zero-length interval at `finished`.
pub fn elapsed_interval(
    category: Category,
    name: &str,
    started: Instant,
    finished: Instant,
    fields: impl FnOnce(&mut Fields<'_>),
) {
    let Some(end) = timestamp_at(finished) else {
        return;
    };
    let duration = finished.saturating_duration_since(started).as_nanos();
    let start = Timestamp {
        nanoseconds: end
            .nanoseconds
            .saturating_sub(duration.min(u64::MAX as u128) as u64),
        ..end
    };
    interval(category, name, start, end, fields);
}
pub fn interval_since(
    category: Category,
    name: &str,
    start: Instant,
    fields: impl FnOnce(&mut Fields<'_>),
) {
    if enabled() {
        elapsed_interval(category, name, start, Instant::now(), fields);
    }
}

pub fn counter(category: Category, name: &str, value: f64) {
    emit(
        category,
        Kind::Counter,
        "",
        None,
        |values| match &mut values.0 {
            Sink::Trace(event) => event.counter(name, value),
            #[cfg(test)]
            Sink::Capture(_) => unreachable!("only `event` captures"),
        },
    );
}

/// Device clock values stay associated with their submission. They are never
/// positioned on the CPU axis as though device and CPU clocks were calibrated.
pub struct GpuInterval {
    pub capture_id: u64,
    pub submission: u64,
    pub clock_id: u64,
    pub start_tick: u64,
    pub end_tick: u64,
    pub nanoseconds_per_tick: f64,
}
pub fn gpu_interval(
    name: &str,
    interval: &GpuInterval,
    fields: impl FnOnce(&mut Fields<'_>),
) -> bool {
    if active_mode() != Mode::Gpu || capture_id() != Some(interval.capture_id) {
        return false;
    }
    event_in_capture(interval.capture_id, Category::Gpu, name, |values| {
        values
            .u64("capture_id", interval.capture_id)
            .u64("submission", interval.submission)
            .u64("clock_id", interval.clock_id)
            .u64("start_tick", interval.start_tick)
            .u64("end_tick", interval.end_tick)
            .f64("nanoseconds_per_tick", interval.nanoseconds_per_tick)
            .bool("calibrated", false);
        if let Some(ticks) = interval.end_tick.checked_sub(interval.start_tick) {
            if interval.nanoseconds_per_tick.is_finite() && interval.nanoseconds_per_tick > 0. {
                values.f64("duration_ns", ticks as f64 * interval.nanoseconds_per_tick);
            }
        }
        fields(values);
    })
}

#[cfg(test)]
#[path = "diagnostics_test.rs"]
mod tests;

/// Events a test's own thread emits, read by name in place of the trace, which
/// is one per process and records nothing unless a capture runs.
#[cfg(test)]
pub(crate) mod test_events {
    use super::{Fields, Sink};
    use std::{cell::RefCell, marker::PhantomData, rc::Rc};

    /// An event's fields, written as text and parsed back as they are read.
    #[derive(Clone, Debug)]
    pub(crate) struct Event {
        fields: Vec<(String, String)>,
    }

    impl Event {
        pub(super) fn add(&mut self, key: &str, value: impl std::fmt::Display) {
            self.fields.push((key.into(), value.to_string()));
        }
        pub(crate) fn str(&self, key: &str) -> Option<&str> {
            self.fields
                .iter()
                .find_map(|(name, value)| (name == key).then_some(value.as_str()))
        }
        pub(crate) fn u64(&self, key: &str) -> Option<u64> {
            self.str(key)?.parse().ok()
        }
        pub(crate) fn bool(&self, key: &str) -> Option<bool> {
            self.str(key)?.parse().ok()
        }
    }

    thread_local! {
        static CAPTURED: RefCell<Option<Vec<(String, Event)>>> = const { RefCell::new(None) };
    }

    /// Capture the events this thread emits until the returned guard drops.
    pub(crate) fn start() -> Capture {
        // A second capture would end with the first one's guard.
        assert!(CAPTURED.with_borrow(Option::is_none), "already capturing");
        CAPTURED.set(Some(Vec::new()));
        Capture(PhantomData)
    }

    /// Keep the event when this thread captures, or hand `fields` back to be traced.
    pub(super) fn capture<F: FnOnce(&mut Fields<'_>)>(name: &str, fields: F) -> Option<F> {
        if CAPTURED.with_borrow(Option::is_none) {
            return Some(fields);
        }
        let mut event = Event { fields: Vec::new() };
        fields(&mut Fields(Sink::Capture(&mut event)));
        CAPTURED.with_borrow_mut(|captured| {
            if let Some(captured) = captured {
                captured.push((name.into(), event));
            }
        });
        None
    }

    /// A capture belongs to the thread that started it.
    pub(crate) struct Capture(PhantomData<Rc<()>>);

    impl Capture {
        /// The events named `name` captured so far, oldest first.
        pub(crate) fn named(&self, name: &str) -> Vec<Event> {
            CAPTURED.with_borrow(|captured| {
                captured
                    .iter()
                    .flatten()
                    .filter(|(event, _)| event == name)
                    .map(|(_, event)| event.clone())
                    .collect()
            })
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            CAPTURED.set(None);
        }
    }
}
