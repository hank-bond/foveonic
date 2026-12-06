//! Owns every Perfetto SDK call: category registration, event emission, clock reads and in-process sessions.
//!
//! Session configuration follows the Perfetto Rust SDK tracing_session example
//! (Apache-2.0, Copyright 2025 Rivos Inc.).

use super::{Category, Kind};
use crate::platform::sync::OnceLock;
use crate::source::Result;
use perfetto_sdk::{
    heap_buffer::HeapBuffer,
    pb_msg::{PbMsg, PbMsgWriter},
    producer::{Backends, Producer, ProducerInitArgsBuilder},
    protos::config::{
        data_source_config::DataSourceConfig,
        trace_config::{
            BufferConfigFillPolicy, TraceConfig, TraceConfigBufferConfig, TraceConfigDataSource,
            TraceConfigIncrementalStateConfig,
        },
        track_event::track_event_config::TrackEventConfig,
    },
    tracing_session::TracingSession,
    track_event::{
        EventContext, TrackEvent, TrackEventCounter, TrackEventDebugArg, TrackEventFlow,
        TrackEventProtoField, TrackEventProtoTrack, TrackEventTimestamp, TrackEventTrack,
        TrackEventType,
    },
};
use std::ffi::CString;

// The macro gives its functions the module's visibility, so a private module
// would hide them from this file.
perfetto_sdk::track_event_categories! {
    pub(super) mod categories {
        ("foveonic.ui", "Native interaction", []),
        ("foveonic.coordinator", "Desired work and delivery", []),
        ("foveonic.cache", "Cache ownership and decisions", []),
        ("foveonic.io", "Actual input/output access", []),
        ("foveonic.cpu", "Host processing", []),
        ("foveonic.graph", "Dependency graph execution", []),
        ("foveonic.gpu", "Device submissions and observations", []),
        ("foveonic.presentation", "Image use by native drawing", []),
        ("foveonic.scenario", "Controlled application actions", []),
        ("foveonic.memory", "Unique retained resources", []),
    }
}

pub(super) fn category_enabled(category: Category) -> bool {
    categories::is_category_enabled(category as usize)
}

/// The backend's CPU clock identifier and its current reading in nanoseconds.
pub(super) fn now() -> Option<(u32, u64)> {
    let now = TrackEventTimestamp::now();
    Some((now.clock_id(), now.timestamp()))
}

pub(super) struct Event(EventContext);
impl Event {
    pub fn u64(&mut self, key: &str, value: u64) {
        self.0.add_debug_arg(key, TrackEventDebugArg::Uint64(value));
    }
    pub fn i64(&mut self, key: &str, value: i64) {
        self.0.add_debug_arg(key, TrackEventDebugArg::Int64(value));
    }
    pub fn f64(&mut self, key: &str, value: f64) {
        self.0.add_debug_arg(key, TrackEventDebugArg::Double(value));
    }
    pub fn bool(&mut self, key: &str, value: bool) {
        self.0.add_debug_arg(key, TrackEventDebugArg::Bool(value));
    }
    pub fn str(&mut self, key: &str, value: &str) {
        self.0.add_debug_arg(key, TrackEventDebugArg::String(value));
    }
    pub fn flow(&mut self, id: u64, terminating: bool) {
        let flow = TrackEventFlow::process_scoped_flow(id);
        if terminating {
            self.0.set_terminating_flow(&flow);
        } else {
            self.0.set_flow(&flow);
        }
    }
    pub fn counter(&mut self, name: &str, value: f64) {
        use perfetto_sdk::protos::trace::track_event::track_descriptor::TrackDescriptorFieldNumber as F;
        let parent = TrackEventTrack::process_track_uuid();
        self.0
            .set_proto_track(&TrackEventProtoTrack {
                uuid: TrackEventTrack::counter_track_uuid(name, parent),
                fields: &[
                    TrackEventProtoField::VarInt(F::ParentUuid as u32, parent),
                    TrackEventProtoField::Cstr(F::Name as u32, name),
                    TrackEventProtoField::Bytes(F::Counter as u32, &[]),
                ],
            })
            .set_counter(TrackEventCounter::Double(value));
    }
}

/// `name` labels instants and slice beginnings. Slice ends and counters ignore it.
pub(super) fn emit(category: Category, kind: Kind, name: &str, fields: impl FnOnce(&mut Event)) {
    // The SDK takes a raw name pointer, which must outlive the emit call below.
    let name = CString::new(name).unwrap_or_default();
    let variant = match kind {
        Kind::Instant => TrackEventType::Instant(name.as_ptr()),
        Kind::SliceBegin => TrackEventType::SliceBegin(name.as_ptr()),
        Kind::SliceEnd => TrackEventType::SliceEnd,
        Kind::Counter => TrackEventType::Counter,
    };
    let mut event = Event(EventContext::default());
    // Event names can come from existing stage tables. Copy their contents
    // rather than treating a temporary CString address as a persistent name.
    event.0.set_no_intern();
    fields(&mut event);
    categories::emit(category as usize, variant, &mut event.0);
}

static INITIALIZED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
fn initialize() -> Result<()> {
    INITIALIZED
        .get_or_init(|| {
            Producer::init(
                ProducerInitArgsBuilder::new()
                    .backends(Backends::IN_PROCESS)
                    .shmem_size_hint_kb(1024)
                    .build(),
            );
            TrackEvent::init();
            categories::register().map_err(|error| error.to_string())
        })
        .as_ref()
        .map(|_| ())
        .map_err(|error| error.clone().into())
}

/// An in-process ring-buffer session recording every `foveonic.*` category.
pub(super) struct Session(TracingSession);
impl Session {
    pub fn start(buffer_kib: u32) -> Result<Self> {
        initialize()?;
        let writer = PbMsgWriter::new();
        let heap = HeapBuffer::new(writer.stream_writer());
        let mut message = PbMsg::new(&writer)?;
        {
            let mut trace = TraceConfig { msg: &mut message };
            trace.set_buffers(|buffer: &mut TraceConfigBufferConfig| {
                buffer.set_size_kb(buffer_kib);
                buffer.set_fill_policy(BufferConfigFillPolicy::RingBuffer);
            });
            // Re-emit descriptors so the recent tail remains readable after the
            // ring overwrites earlier string and thread metadata.
            trace.set_incremental_state_config(|state: &mut TraceConfigIncrementalStateConfig| {
                state.set_clear_period_ms(1000);
            });
            trace.set_data_sources(|source: &mut TraceConfigDataSource| {
                source.set_config(|source: &mut DataSourceConfig| {
                    source.set_name("track_event");
                    source.set_track_event_config(|events: &mut TrackEventConfig| {
                        events.set_enabled_categories("foveonic.*");
                    });
                });
            });
        }
        message.finalize();
        let mut bytes = vec![0; writer.stream_writer().get_written_size()];
        heap.copy_into(&mut bytes);
        let mut session = TracingSession::in_process()?;
        session.setup(&bytes);
        session.start_blocking();
        Ok(Self(session))
    }
    pub fn stop(&mut self) {
        self.0.stop_blocking();
    }
    pub fn read(&mut self, sink: impl Fn(&[u8]) + Send + Sync + 'static) {
        self.0.read_trace_blocking(move |bytes, _| sink(bytes));
    }
}
