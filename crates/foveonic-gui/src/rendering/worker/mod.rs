//! Keeps rendering off the UI thread and replaces outdated requests instead of queuing edits.

mod diagnostics;
pub(crate) use super::source_loader::LoadHold;
pub(crate) use diagnostics::DeliveryHold;
mod host;
pub(crate) mod presentation;

use super::{
    matching::{presentation_changed, same_pixel_settings, same_request_context},
    request::PreviewRequest,
};
use crate::rendering::request::RequestId;
use eframe::egui;
use foveonic::platform::{
    sync::{Condvar, Mutex},
    thread,
};
use foveonic::{
    export::Completion,
    image::ImageTexture,
    inspection::{Artifact, Content},
    profile::Profile,
    render::{
        Engine, Interruption, NativePhoto, ProcessingQuality, RenderRequest, Scale, Scheduler,
        WorkingSet,
    },
    source::Metadata,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

/// How long an idle worker waits before rechecking for work without a notification.
const IDLE_RECHECK: std::time::Duration = std::time::Duration::from_millis(100);

#[cfg(test)]
#[derive(Default)]
struct Checks {
    source_loads: std::sync::atomic::AtomicU64,
    deferred: (Mutex<Vec<super::coordinator::Stamp>>, Condvar),
    recipes: Mutex<Vec<(u64, u64)>>,
    speculative_hold: Mutex<Option<(crate::channels::Sender<()>, crate::channels::Receiver<()>)>>,
    yielded: (Mutex<Vec<super::coordinator::Stamp>>, Condvar),
    /// The most jobs admitted together.
    widest: std::sync::atomic::AtomicU64,
    /// The worker thread has dropped its scheduler and engine.
    engine_released: std::sync::atomic::AtomicBool,
    /// Trims the render thread has completed at another thread's request.
    trims: std::sync::atomic::AtomicU64,
    /// Each render task whose time in the queue was logged, once per log.
    queue_logs: Mutex<Vec<super::coordinator::Stamp>>,
}
#[cfg(test)]
thread_local! { static CHECKS: std::cell::RefCell<Option<Arc<Checks>>> = const { std::cell::RefCell::new(None) }; }

/// How a render task ended.
pub enum RenderOutcome {
    Rendered(Box<RenderResult>),
    /// Superseded or stopped before it finished. It still settles its task.
    Cancelled,
    Failed(String),
}
impl RenderOutcome {
    pub fn rendered(&self) -> Option<&RenderResult> {
        match self {
            Self::Rendered(image) => Some(image),
            _ => None,
        }
    }
    pub fn failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }
    /// The rendered image, panicking with the failure otherwise.
    #[cfg(test)]
    pub fn unwrap_rendered(self) -> RenderResult {
        match self {
            Self::Rendered(image) => *image,
            Self::Cancelled => panic!("render was cancelled"),
            Self::Failed(error) => panic!("render failed: {error}"),
        }
    }
    /// The failure, panicking if the render did not fail.
    #[cfg(test)]
    pub fn unwrap_failed(self) -> String {
        match self {
            Self::Failed(error) => error,
            _ => panic!("render did not fail"),
        }
    }
}

/// A delivered render ready to draw. What it shows (photo, look, output,
/// framing) and its request id come from the request it answers.
pub struct RenderResult {
    pub request: Arc<PreviewRequest>,
    pub diagnostic_task: crate::timing::DeliveredTask,
    pub origin: foveonic::source::SourceOrigin,
    native_extent: [u32; 2],
    pub artifact: Artifact,
    pub texture: Arc<ImageTexture>,
    pub comparison: Option<Comparison>,
    pub milliseconds: f64,
    pub queued_at: web_time::Instant,
}
impl RenderResult {
    /// The processing quality the render actually used.
    pub fn processing_quality(&self) -> ProcessingQuality {
        self.artifact.settings.parameters.processing_quality
    }
    pub fn calibration_signature(&self) -> Option<&str> {
        self.request
            .calibration
            .as_ref()
            .map(|profile| profile.signature())
    }
    pub(crate) fn has_photo_pixels(&self) -> bool {
        self.request.output == "final"
            && !self.request.framing_preview
            && self
                .artifact
                .settings
                .parameters
                .color_range_preview
                .is_none()
    }

    /// Whole edited photographs can outlive their viewport and seed browser previews.
    pub fn is_photographic(&self) -> bool {
        self.request.rendition == crate::editor::Rendition::Current
            && self.has_photo_pixels()
            && self.artifact.settings.parameters.preview_region.is_none()
            && !self.request.detail
    }
    pub fn is_current_detail(&self) -> bool {
        self.request.rendition == crate::editor::Rendition::Current
            && self.has_photo_pixels()
            && self.comparison.is_none()
            && self.request.detail
    }
    pub fn detail_region(&self) -> [u32; 4] {
        self.artifact
            .settings
            .parameters
            .preview_region
            .unwrap_or_else(|| self.display_window(false))
    }
    pub fn diagnostic_identity(&self, input: bool) -> Option<crate::timing::ImageIdentity> {
        crate::timing::enabled().then(|| {
            self.diagnostic_task.image(
                self.request.id.0,
                &self.request.path,
                if input {
                    self.comparison
                        .as_ref()
                        .map_or(self.artifact.name, |comparison| comparison.input)
                } else {
                    self.artifact.name
                },
                self.artifact.settings.parameters.working_scale.divisor(),
            )
        })
    }
    /// Keep zoom coordinates native while Fast stores fewer pixels.
    pub fn display_extent(&self, input: bool) -> [u32; 2] {
        let [l, t, r, b] = self.display_window(input);
        [r - l, b - t]
    }
    pub fn camera_extent(&self) -> [u32; 2] {
        self.native_extent
    }
    /// Native sampling extent before any requested final output resize.
    pub fn native_display_extent(&self) -> [u32; 2] {
        crate::rendering::quality::shown_extent(
            self.native_extent,
            &self.request.settings.recipe,
            self.request.framing_preview,
        )
    }
    pub fn uncropped_extent(&self) -> [u32; 2] {
        self.request
            .settings
            .recipe
            .rotation
            .extent(self.native_extent)
    }
    pub fn editing_extent(&self) -> [u32; 2] {
        self.request
            .settings
            .recipe
            .rotation
            .oriented_extent(self.native_extent)
    }
    /// Native oriented bounds represented by the main texture, including crop offsets.
    pub fn display_window(&self, input: bool) -> [u32; 4] {
        if self.request.framing_preview {
            let extent = self.editing_extent();
            return [0, 0, extent[0], extent[1]];
        }
        if self.request.output == "final"
            && !input
            && self.artifact.settings.parameters.output_size.is_none()
            && self.artifact.settings.parameters.preview_region.is_none()
        {
            let extent = self.uncropped_extent();
            return self.artifact.settings.recipe.crop.pixels(extent);
        }
        let extent = self.view(input).description().extent;
        if self.artifact.settings.parameters.working_scale.is_reduced()
            && self.artifact.settings.parameters.output_size.is_none()
        {
            let divisor = self.artifact.settings.parameters.working_scale.divisor();
            [0, 0, extent[0] * divisor, extent[1] * divisor]
        } else {
            [0, 0, extent[0], extent[1]]
        }
    }
    pub fn quality_label(&self) -> String {
        match self.processing_quality() {
            ProcessingQuality::Quality => "Quality".into(),
            ProcessingQuality::Speed => "Speed".into(),
        }
    }
    /// Keep the output visible until its matching input is ready.
    pub fn view(&self, input: bool) -> &Arc<ImageTexture> {
        if input {
            if let Some(comparison) = &self.comparison {
                return &comparison.texture;
            }
        }
        &self.texture
    }
}
#[derive(Clone)]
pub struct Comparison {
    pub input: &'static str,
    pub texture: Arc<ImageTexture>,
}
pub struct Reply {
    pub handling: Option<super::coordinator::ResultUpdate>,
    pub stamp: crate::rendering::coordinator::Stamp,
    /// The request the result answers, which a failure is recorded against.
    pub request: Arc<PreviewRequest>,
    pub result: RenderOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeKey {
    /// The request id of the image the scopes describe.
    pub request_id: RequestId,
    pub region: Option<foveonic::scopes::Region>,
}
pub struct ScopeRequest {
    pub key: ScopeKey,
    /// The drawn image, a whole render or a patch.
    pub image: Content,
    pub photo: u64,
    pub parent_render_task: u64,
    pub parent_render_revision: u64,
}
pub struct ScopeSnapshot {
    pub key: ScopeKey,
    pub data: foveonic::scopes::Scopes,
}

pub enum Update {
    Metadata {
        origin: foveonic::source::SourceOrigin,
        stamp: super::coordinator::Stamp,
        metadata: Arc<Metadata>,
    },
    Image(Box<Reply>),
    ColorPick {
        id: crate::rendering::coordinator::TaskId,
        reply: ColorPickReply,
    },
    Scopes {
        id: crate::rendering::coordinator::TaskId,
        key: ScopeKey,
        result: Result<foveonic::scopes::Scopes, String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorPickTool {
    Basic,
    Advanced,
    Dehaze,
    WhiteBalance,
}

pub struct ColorPickRequest {
    pub tool: ColorPickTool,
    pub token: u64,
    pub path: PathBuf,
    pub recipe: foveonic::render::Recipe,
    pub uv: [f32; 2],
}

impl ColorPickRequest {
    fn render_request(&self) -> RenderRequest {
        // Sampling native coordinates gives Full, Fast and Smart the same subject selection.
        self.recipe.clone().into_request()
    }
}

pub struct ColorPickReply {
    pub tool: ColorPickTool,
    pub token: u64,
    pub path: PathBuf,
    pub sample: Result<foveonic::render::ColorRangeSample, String>,
}

#[derive(Default)]
pub(super) struct Pending {
    pub(super) source: Option<super::source_loader::Loaded>,
    // Paths queued, loading or awaiting consumption of their source handoff.
    pub(super) source_requests: std::collections::HashSet<PathBuf>,
    pub(super) memory: Option<MemoryPreference>,
    /// Tests cap how many jobs run together. None leaves width to memory.
    #[cfg(test)]
    pub(super) width_cap: Option<usize>,
    pub(super) plan: Arc<crate::rendering::coordinator::WorkPlan>,
    pub(super) activity: Option<foveonic::priority::Demand>,
    pub(super) auxiliary_activity: Option<foveonic::priority::Demand>,
    pub(super) thumbnail_activity: Option<foveonic::priority::Demand>,
    pub(super) stop: bool,
    /// Another thread left storage on the shared device and asks for a trim.
    pub(super) trim: bool,
    pub(super) clear: bool,
    pub(super) clear_all: bool,
    pub(super) retained: Arc<[Arc<presentation::Snapshot>]>,
    /// Exports waiting for their render, in submission order. Each stays
    /// until it is answered, so a clear that drops jobs does not lose one.
    pub(super) exports: Vec<Arc<ExportRequest>>,
    /// An export was asked for or cancelled since the last sync.
    pub(super) exports_changed: bool,
}
/// The memory cache preference and the frontend's memory, which the
/// scheduler's target counts.
#[derive(Default)]
pub(super) struct MemoryPreference {
    /// `None` leaves the target to the device.
    pub(super) bytes: Option<u64>,
    pub(super) frontend: crate::memory::Inventory,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryStatus {
    pub resources: foveonic::render::MemoryResources,
    pub over_target_bytes: u64,
    /// The memory cache preference Automatic stands for on this device,
    /// `None` before the first trim.
    pub automatic_preference_bytes: Option<u64>,
    pub reduced_sources: Vec<(PathBuf, foveonic::source::SourceOrigin)>,
}

pub struct Worker {
    #[cfg(test)]
    checks: Arc<Checks>,
    pub replies: crate::channels::Receiver<Update>,
    pub progress: crate::progress::Tracker,
    pub cache: Arc<foveonic::disk_cache::Cache>,
    memory: Arc<Mutex<MemoryStatus>>,
    runtime: super::runtime::Handle,
    observed_memory: RefCell<MemoryStatus>,
    diagnostics: diagnostics::Handle,
    source_control: super::source_loader::Control,
    // Fields drop in order. Dropping `runtime` first stops the coordinator,
    // which releases a render thread blocked on sending it a result.
    render: RenderThread,
}
/// A photo to render for an export. The render thread schedules it as an
/// Export job beside the photo view's work and answers with the encoded output.
pub struct ExportRequest {
    pub(super) id: u64,
    pub(super) export: Arc<foveonic::export::Export>,
    /// The original the export renders, opened by the batch.
    pub(super) source: Arc<foveonic::source::Source>,
    pub(super) calibration: Option<Arc<foveonic::noise_calibration::Calibration>>,
    pub(super) cancelled: Arc<std::sync::atomic::AtomicBool>,
    answer: Mutex<Option<Answer>>,
}
type Answer = Box<dyn FnOnce(Completion) + Send>;
impl ExportRequest {
    /// Answer the request. Later answers are dropped.
    pub(super) fn answer(&self, result: Completion) {
        let answer = self.answer.lock().unwrap().take();
        if let Some(answer) = answer {
            answer(result);
        }
    }
}
/// A request dropped unanswered, as when the render thread stops with it
/// queued, is answered, so its batch never waits for it forever.
impl Drop for ExportRequest {
    fn drop(&mut self) {
        if let Some(answer) = self.answer.lock().unwrap().take() {
            answer(self.export.failed("the render thread has stopped".into()));
        }
    }
}
/// Submits exports to the render thread from another thread.
#[derive(Clone)]
pub struct Exports(std::sync::Weak<(Mutex<Pending>, Condvar)>);
impl Exports {
    /// Render `export` as an Export job, and call `answer` with its result
    /// once. Setting `cancelled` abandons it. The answer is an error if the
    /// render thread has gone.
    pub fn render(
        &self,
        export: Arc<foveonic::export::Export>,
        source: Arc<foveonic::source::Source>,
        calibration: Option<Arc<foveonic::noise_calibration::Calibration>>,
        cancelled: Arc<std::sync::atomic::AtomicBool>,
        answer: impl FnOnce(Completion) + Send + 'static,
    ) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let request = Arc::new(ExportRequest {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            export,
            source,
            calibration,
            cancelled,
            answer: Mutex::new(Some(Box::new(answer))),
        });
        if let Some(pending) = self.0.upgrade() {
            let mut state = pending.0.lock().unwrap();
            state.exports.push(request);
            state.exports_changed = true;
            pending.1.notify_all();
        }
    }
    /// A handle with no render thread, whose exports all fail.
    #[cfg(test)]
    pub fn disconnected() -> Self {
        Self(std::sync::Weak::new())
    }
    /// Abandon the export `cancelled` was given to.
    pub fn cancel(&self, cancelled: &std::sync::atomic::AtomicBool) {
        cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(pending) = self.0.upgrade() {
            pending.0.lock().unwrap().exports_changed = true;
            pending.1.notify_all();
        }
    }
}
/// Asks the render thread to trim memory to its target. Noise training runs
/// on its own thread and leaves spare storage on the device the render
/// thread shares, and the render thread is the one that trims.
#[derive(Clone)]
pub struct TrimRequest(std::sync::Weak<(Mutex<Pending>, Condvar)>);
impl TrimRequest {
    /// Does nothing once the render thread's owner is gone. The handle is
    /// weak so that a thread holding it keeps none of that thread's pending
    /// work, and the images it refers to, alive.
    pub fn send(&self) {
        if let Some(pending) = self.0.upgrade() {
            pending.0.lock().unwrap().trim = true;
            pending.1.notify_all();
        }
    }
}
/// The render thread owns the engine's GPU objects. Dropping waits for it to
/// release them, or the process can exit and unload the graphics driver
/// while the thread still calls into it.
struct RenderThread {
    pending: Arc<(Mutex<Pending>, Condvar)>,
    gate: Arc<foveonic::priority::Gate>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Drop for RenderThread {
    fn drop(&mut self) {
        {
            let (lock, wake) = &*self.pending;
            lock.lock().unwrap().stop = true;
            wake.notify_all();
        }
        // A worker held for motion sees `stop` only once the motion rests.
        // End every motion after `stop` is visible, so the worker leaves at
        // once and does not start another tick.
        for motion in foveonic::priority::Motion::ALL {
            self.gate.moving_until(motion, None);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
/// Resolve sampling once, preserving a reused photographic plane's grid.
fn resolve_settings(
    request: &PreviewRequest,
    metadata: &Metadata,
    existing_scale: Option<Scale>,
) -> foveonic::source::Result<RenderRequest> {
    let mut settings = request.settings.clone();
    if let Some(scale) = existing_scale {
        settings.parameters.working_scale = scale;
        settings.parameters.preview_region = None;
    } else {
        request.apply_preview(&mut settings, metadata)?;
    }
    if request.output == "final" && request.rendition == crate::editor::Rendition::Current {
        settings.request_editing_feedback();
    }
    Ok(settings)
}

/// A running job continues when the newer request can still use its result:
/// only the view changed, or only parameters it already recomputes.
fn interruption(
    state: &Pending,
    task: &crate::rendering::coordinator::Task,
    settings: &RenderRequest,
    metadata: &Metadata,
    edit: &[&str],
) -> Interruption {
    if state.clear || state.stop {
        return Interruption::Cancel;
    }
    let Some(desired) = state.plan.task(&task.stamp.target) else {
        return Interruption::Cancel;
    };
    if task.origin.is_some() && desired.origin.is_some() && task.origin != desired.origin {
        return Interruption::Cancel;
    }
    if desired.stamp.id == task.stamp.id {
        return Interruption::Continue;
    }
    let pending = &desired.request;
    let Ok(next) = resolve_settings(pending, metadata, None) else {
        return Interruption::Cancel;
    };
    if same_request_context(&task.request, pending)
        && presentation_changed(&task.request, pending)
        && same_pixel_settings(settings, &next)
    {
        return Interruption::Continue;
    }
    if !same_request_context(&task.request, pending)
        || settings.parameters.working_scale != next.parameters.working_scale
        || settings.parameters.preview_region != next.parameters.preview_region
        || (!edit.is_empty()
            && settings
                .changed_parameters(&next)
                .iter()
                .any(|parameter| !edit.contains(parameter)))
    {
        Interruption::Cancel
    } else {
        Interruption::Continue
    }
}

impl Worker {
    pub fn new(engine: Engine, context: egui::Context) -> Self {
        let pending = Arc::new((
            Mutex::new(Pending {
                source: None,
                source_requests: Default::default(),
                memory: None,
                #[cfg(test)]
                width_cap: None,
                plan: Arc::default(),
                activity: None,
                auxiliary_activity: None,
                thumbnail_activity: None,
                stop: false,
                trim: false,
                clear: false,
                clear_all: false,
                retained: Default::default(),
                exports: Vec::new(),
                exports_changed: false,
            }),
            Condvar::new(),
        ));
        let progress = crate::progress::Tracker::default();
        let progress_updates = progress.clone();
        // The cache and every executor of this device follow one order.
        let gate = engine.priority();
        let cache = Arc::new(foveonic::disk_cache::Cache::sharing(gate.clone()));
        let worker_cache = cache.clone();
        let (sources, loader, source_control) =
            super::source_loader::start(cache.clone(), progress.clone(), pending.clone());
        let repaint = context.clone();
        let (tx, results) = crate::channels::bounded(crate::rendering::REPLY_SLOTS);
        let (diagnostics, diagnostic_work) = diagnostics::channel(pending.clone());
        let slot = pending.clone();
        let memory = Arc::new(Mutex::new(MemoryStatus::default()));
        let memory_updates = memory.clone();
        let image_cache = foveonic::render::ImageCache::default();
        let worker_gate = gate.clone();
        #[cfg(test)]
        let checks = Arc::new(Checks::default());
        #[cfg(test)]
        let observations = checks.clone();
        let builder = thread::Builder::new().name("render-worker".into());
        let spawned = builder.spawn(move || {
            #[cfg(test)]
            CHECKS.with(|slot| *slot.borrow_mut() = Some(observations.clone()));
            #[cfg(test)]
            let released = observations.clone();
            let mut scheduler = Scheduler::new(engine, None, image_cache);
            let mut host = host::WorkerHost::new(
                sources,
                slot.clone(),
                tx,
                worker_cache,
                progress_updates,
                memory_updates,
                context.clone(),
                diagnostic_work,
                #[cfg(test)]
                observations,
            );
            // A trim follows the next check for motion, so one owed after a
            // tick waits for a photo view that began moving during the tick.
            let mut trim_due = false;
            loop {
                // Nothing is rendered, trimmed or freed while a photo view is
                // moving, so this comes before any request is taken up. A
                // stop ends the motion first.
                worker_gate.before_gpu_step(foveonic::priority::Priority::Viewport);
                if std::mem::take(&mut trim_due) {
                    host.trim(&mut scheduler);
                }
                let (stop, clear, memory) = {
                    let mut state = slot.0.lock().unwrap();
                    #[cfg(test)]
                    scheduler.set_width_cap(state.width_cap);
                    let clear = std::mem::take(&mut state.clear)
                        .then(|| std::mem::take(&mut state.clear_all));
                    (state.stop, clear, state.memory.take())
                };
                if stop {
                    break;
                }
                // A target taken with a clear applies before the clear's trim.
                let retargeted = memory.is_some();
                if let Some(preference) = memory {
                    scheduler.set_memory_preference(preference.bytes);
                    host.preference = preference;
                }
                if let Some(all) = clear {
                    scheduler.drop_jobs();
                    host.reset();
                    if all {
                        let (engine, working) = scheduler.engine_and_working();
                        host.photos
                            .clear(working, engine)
                            .expect("jobs retire before clear");
                    }
                    host.trim(&mut scheduler);
                    continue;
                }
                if retargeted {
                    host.trim(&mut scheduler);
                }
                host.sync(&mut scheduler);
                // A browser scroll holds the tiers below the photo view. The
                // render thread still runs viewport work then, so the tier
                // of the next tick decides whether it runs.
                let tier = scheduler.best_tier();
                let held = tier.and_then(|tier| worker_gate.gpu_held_until(tier));
                let worked = held.is_none() && scheduler.tick(&mut host);
                #[cfg(test)]
                host.observations.widest.fetch_max(
                    scheduler.widest() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
                if host.disconnected {
                    break;
                }
                if worked || host.take_trim_request() {
                    trim_due = true;
                    continue;
                }
                if host.diagnostic_work.pending_capture() {
                    host.diagnostic_work.capture_one(scheduler.engine());
                    context.request_repaint();
                    continue;
                }
                let (lock, wake) = &*slot;
                let mut state = lock.lock().unwrap();
                // Nothing can run now, so release viewport demand that other
                // threads would otherwise wait behind.
                state.activity = None;
                if state.stop
                    || state.clear
                    || state.trim
                    || state.memory.is_some()
                    || host.plan_changed(&state)
                    || host.diagnostic_work.pending_capture()
                {
                    continue;
                }
                // Held work resumes when its motion rests. Lifting a motion
                // early notifies this wait.
                let idle = held.map_or(IDLE_RECHECK, |rest| {
                    rest.saturating_duration_since(web_time::Instant::now())
                        .min(IDLE_RECHECK)
                });
                drop(wake.wait_timeout(state, idle).unwrap());
            }
            scheduler.drop_jobs();
            // Release the GPU objects before the test observation below.
            drop(host);
            drop(scheduler);
            #[cfg(test)]
            released
                .engine_released
                .store(true, std::sync::atomic::Ordering::Release);
        });
        let thread = spawned.expect("start render-worker thread");
        let (runtime, replies) = super::runtime::Handle::start(
            pending.clone(),
            results,
            cache.clone(),
            progress.clone(),
            repaint.clone(),
            loader,
        );
        Self {
            #[cfg(test)]
            checks,
            replies,
            progress,
            cache,
            memory,
            runtime,
            observed_memory: Default::default(),
            diagnostics,
            source_control,
            render: RenderThread {
                pending,
                gate,
                thread: Some(thread),
            },
        }
    }

    /// A handle another thread uses to have the render thread render exports.
    pub fn exports(&self) -> Exports {
        Exports(Arc::downgrade(&self.render.pending))
    }

    /// A handle another thread uses to have the render thread trim memory.
    pub fn trim_request(&self) -> TrimRequest {
        TrimRequest(Arc::downgrade(&self.render.pending))
    }

    /// Hold back the GPU work this kind of motion names, across shared
    /// executors, until it rests at `until`. With none, the motion has rested.
    pub fn motion_until(
        &self,
        motion: foveonic::priority::Motion,
        until: Option<web_time::Instant>,
    ) {
        let sooner = self.render.gate.moving_until(motion, until);
        // The render thread sleeps to the rest it last saw for held work.
        if sooner {
            self.render.pending.1.notify_all();
        }
    }

    /// Diagnostic readback of an immutable frame after the measured interaction.
    pub fn capture_image(
        &self,
        image: Content,
        destination: PathBuf,
    ) -> crate::channels::Receiver<Result<(), String>> {
        self.diagnostics.capture(image, destination)
    }
    pub fn hold_delivery(&self, path: PathBuf, revision: u64) -> DeliveryHold {
        self.diagnostics.hold_delivery(path, revision)
    }
    pub fn hold_source(&self, path: PathBuf) -> LoadHold {
        self.source_control.hold(path)
    }
    pub fn pick_color(
        &self,
        request: ColorPickRequest,
        image_request_id: RequestId,
        origin: Option<foveonic::source::SourceOrigin>,
    ) {
        self.runtime.pick(request, image_request_id, origin);
    }
    /// `preference` is the memory cache preference, `None` for the default.
    pub fn set_memory_preference(
        &self,
        preference: Option<u64>,
        frontend: crate::memory::Inventory,
    ) {
        self.runtime.memory(preference, frontend);
    }
    pub fn memory_status(&self) -> MemoryStatus {
        if let Ok(status) = self.memory.try_lock() {
            *self.observed_memory.borrow_mut() = status.clone();
        }
        self.observed_memory.borrow().clone()
    }
    pub fn clear_all(&self) {
        self.runtime.clear(true);
    }
    pub fn submit_scopes(&self, request: ScopeRequest) {
        self.runtime.scopes(request);
    }
    pub fn plan(
        &self,
        photos: super::coordinator::Photos,
        planned: Vec<super::view_plan::Planned>,
        queued_at: web_time::Instant,
    ) -> bool {
        self.runtime.plan(photos, planned, queued_at)
    }
    pub fn planned_patch(&self, path: &std::path::Path) -> Option<[u32; 4]> {
        self.runtime.planned_patch(path)
    }
    #[cfg(test)]
    pub fn clear(&self) {
        self.runtime.clear(false);
    }
    pub fn busy(&self) -> bool {
        self.runtime.busy()
    }
    #[cfg(test)]
    pub fn is_settled_and_admitted(&self, frame: &RenderResult) -> bool {
        self.runtime.is_settled_and_admitted(frame)
    }
    pub fn whole_delivered(&self, request_id: RequestId) {
        self.runtime.whole_delivered(request_id);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn memory_snapshot(
    phase: &'static str,
    resources: foveonic::render::MemoryResources,
    target: foveonic::render::MemoryTarget,
    working: &WorkingSet,
) {
    foveonic::diagnostics::event(
        foveonic::diagnostics::Category::Memory,
        "memory.snapshot",
        |fields| {
            fields
                .str("phase", phase)
                .u64("cpu_bytes", resources.cpu_bytes)
                .u64("gpu_bytes", resources.gpu_bytes)
                .u64("reserved_bytes", resources.reserved_bytes)
                .u64("retained_bytes", resources.total_bytes)
                .str("target", &format!("{target:?}"))
                .u64(
                    "over_target_bytes",
                    target.over(&resources, foveonic::render::Side::Any),
                );
            fields.u64("native_sessions", working.native_count() as u64);
        },
    );
}

fn memory_inventory(
    presented: &presentation::Presentation,
    target: &MemoryPreference,
    pending_images: &mut Vec<crate::memory::PendingImage>,
    slot: &Arc<(Mutex<Pending>, Condvar)>,
) -> crate::memory::Inventory {
    let mut inventory = target.frontend.clone();
    let (retained, scopes, loaded) = {
        let pending = slot.0.lock().unwrap();
        (
            pending.retained.clone(),
            pending.plan.scopes.clone(),
            pending
                .source
                .as_ref()
                .and_then(|loaded| loaded.result.as_ref().ok())
                .cloned(),
        )
    };
    if let Some(source) = loaded {
        inventory.source(&source);
    }
    for snapshot in retained.iter() {
        snapshot.memory_resources(&mut inventory);
    }
    if let Some(image) = scopes
        .as_ref()
        .and_then(|scopes| scopes.request.image.shown())
    {
        inventory.image(image);
    }
    presented.memory_resources(&mut inventory);
    pending_images.retain(|image| image.reserve(&target.frontend, &mut inventory));
    inventory
}

fn record_source_load(revision: u64, path: &std::path::Path, loaded: &foveonic::source::Source) {
    #[cfg(test)]
    CHECKS.with(|slot| {
        if let Some(checks) = slot.borrow().as_ref() {
            checks
                .source_loads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    if crate::timing::enabled() {
        crate::timing::emit(
            "source_load",
            || serde_json::json!({"revision":revision,"source":path,"timings":loaded.load_timings(),"read_cache_state":"uncontrolled","extent":[loaded.metadata.width(),loaded.metadata.height()]}),
        );
    }
}

fn pick_color(
    engine: &Engine,
    session: &mut NativePhoto,
    request: &ColorPickRequest,
    cancel: impl Fn() -> bool,
) -> foveonic::source::Result<foveonic::render::ColorRangeSample> {
    if cancel() {
        return Err("color selection canceled".into());
    }
    let settings = request.render_request();
    let artifacts = engine
        .render_native_photo(
            session,
            &settings,
            &[match request.tool {
                ColorPickTool::Dehaze => "dehaze.input",
                ColorPickTool::WhiteBalance => "linear.base",
                _ => "color-editor.guide",
            }],
            &cancel,
            &mut Profile::default(),
        )?
        .ok_or("color selection canceled")?;
    if cancel() {
        return Err("color selection canceled".into());
    }
    let Some(artifact) = artifacts.into_iter().next() else {
        return Err("color selection requires a guide image".into());
    };
    let Some(guide) = artifact.content.shown() else {
        return Err("color selection requires a guide image".into());
    };
    if request.tool == ColorPickTool::WhiteBalance {
        let balance = engine.pick_white_balance(guide, request.uv)?;
        let xyz = balance.neutral.ok_or("missing sampled neutral")?;
        Ok(foveonic::render::ColorRangeSample {
            weights: [0.; 8],
            color: [xyz[0], xyz[1], xyz[2], 1.],
        })
    } else if request.tool == ColorPickTool::Dehaze {
        let rgb = engine.pick_haze_color(guide, request.uv)?;
        Ok(foveonic::render::ColorRangeSample {
            weights: [0.; 8],
            color: [rgb[0], rgb[1], rgb[2], 1.],
        })
    } else {
        engine.pick_color_range(guide, request.uv)
    }
}

fn analyze_scopes(
    engine: &Engine,
    slot: &Arc<(Mutex<Pending>, Condvar)>,
    tx: &crate::channels::Sender<Update>,
    task: Arc<crate::rendering::coordinator::ScopeTask>,
) -> bool {
    let request = &task.request;
    let _diagnostic_context = crate::timing::enabled().then(|| {
        foveonic::diagnostics::enter(foveonic::diagnostics::Context {
            task: task.id.0,
            revision: request.key.request_id.0,
            photo: request.photo,
            purpose: "scopes",
            node: None,
        })
    });
    let _scope = foveonic::diagnostics::scope_with(
        foveonic::diagnostics::Category::Cpu,
        "scope_task",
        |fields| {
            fields
                .u64("parent_render_task", request.parent_render_task)
                .u64("parent_render_revision", request.parent_render_revision);
        },
    );
    let current = || {
        let state = slot.0.lock().unwrap();
        !state.stop
            && !state.clear
            && state
                .plan
                .scopes
                .as_ref()
                .is_some_and(|desired| desired.id == task.id)
    };
    if !current() {
        return true;
    }
    let before = crate::timing::enabled().then(|| engine.gpu_activity());
    let mut profile = Profile::new(crate::timing::mode());
    let span = crate::timing::Span::new(request.key.request_id.0, "scopes");
    let result = request
        .image
        .shown()
        .ok_or_else(|| Box::from("scopes need an image"))
        .and_then(|image| engine.scopes(image, request.key.region, &mut profile))
        .map_err(|error| {
            foveonic::support::report_error("render.scopes",error.as_ref(),foveonic::support::OperationContext {
                component:Some("scopes".into()),revision:Some(request.key.request_id.to_string()),
                settings:Some(serde_json::json!({"region":request.key.region,"parent_render_revision":request.parent_render_revision})),
                ..Default::default()
            });
            error.to_string()
        });
    if let Some(before) = before {
        crate::timing::emit(
            "scopes",
            || serde_json::json!({"revision":request.key.request_id,"region":request.key.region,"activity":engine.gpu_activity().since(before),"status":if result.is_ok(){"complete"}else{"error"}}),
        );
    }
    drop(span);
    if !current() {
        return true;
    }
    if tx
        .send(Update::Scopes {
            id: task.id,
            key: request.key,
            result,
        })
        .is_err()
    {
        return false;
    }
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::rendering::request::RequestId;
    use foveonic::priority::Motion;
    use foveonic::render::{ProcessingQuality, Scale};
    /// A worker driven like the app: every image a test wants is published
    /// together as one plan, so tests and the app share the planning path.
    /// Unlike the app, every wanted image is rendered (`ImageState::Render`), so
    /// held whole images and patch-first ordering are not exercised here, and
    /// `submit` keeps earlier photos wanted instead of retiring them. Publish
    /// only through these methods: the worker's own `plan` bypasses `wanted`.
    pub(crate) struct TestWorker {
        worker: super::Worker,
        /// `(request, speculative)` for each wanted image, in priority order.
        wanted: std::cell::RefCell<Vec<(super::PreviewRequest, bool)>>,
        history: std::cell::RefCell<Vec<std::path::PathBuf>>,
        /// Dropped after `worker`, so it sees whether the worker's device went too.
        _released: DevicesReleasedCheck,
    }
    /// Fails a test whose engine device outlives its worker. A test that
    /// keeps an executor of that engine drops it before the worker. The count
    /// is process-wide, so it holds only for GPU tests run one at a time.
    struct DevicesReleasedCheck;
    impl Drop for DevicesReleasedCheck {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                assert_eq!(
                    foveonic::render::live_devices(),
                    0,
                    "an engine device outlived its test worker: drop executors and render state \
                     before the worker, and run GPU tests with --test-threads=1"
                );
            }
        }
    }
    impl std::ops::Deref for TestWorker {
        type Target = super::Worker;
        fn deref(&self) -> &Self::Target {
            &self.worker
        }
    }
    impl TestWorker {
        pub fn new(engine: foveonic::render::Engine, context: eframe::egui::Context) -> Self {
            Self {
                worker: super::Worker::new(engine, context),
                wanted: Default::default(),
                history: Default::default(),
                _released: DevicesReleasedCheck,
            }
        }
        /// Cap how many jobs run together. Set it before submitting work.
        pub fn set_width_cap(&self, cap: usize) {
            self.worker.render.pending.0.lock().unwrap().width_cap = Some(cap);
        }
        /// Want this image too, replacing the image wanted for the same target.
        pub fn submit(&self, request: super::PreviewRequest) {
            self.plan_images(vec![(request, false)]);
        }
        /// Want these images, each `(request, speculative)`, replacing those
        /// wanted for the same targets.
        pub fn plan_images(&self, images: Vec<(super::PreviewRequest, bool)>) {
            let mut wanted = self.wanted.borrow_mut();
            for (request, speculative) in images {
                let target = crate::rendering::coordinator::Target::of(&request);
                wanted.retain(|(old, _)| crate::rendering::coordinator::Target::of(old) != target);
                wanted.push((request, speculative));
            }
            drop(wanted);
            self.publish();
        }
        /// Want only these images, as the app does when it shows them, keeping
        /// `retained` photos' finished images as history.
        pub fn show(&self, requests: Vec<super::PreviewRequest>, retained: &[std::path::PathBuf]) {
            *self.wanted.borrow_mut() = requests
                .into_iter()
                .map(|request| (request, false))
                .collect();
            *self.history.borrow_mut() = retained.to_vec();
            self.publish();
        }
        /// Forget every wanted image and history photo, and clear the worker.
        pub fn clear(&self) {
            self.wanted.borrow_mut().clear();
            self.history.borrow_mut().clear();
            self.worker.clear();
        }
        fn publish(&self) {
            let wanted = self.wanted.borrow();
            let mut viewport = Vec::new();
            for (request, _) in wanted.iter() {
                if !viewport.contains(&request.path) {
                    viewport.push(request.path.clone());
                }
            }
            let planned = wanted
                .iter()
                .map(
                    |(request, speculative)| crate::rendering::view_plan::Planned {
                        request: request.clone(),
                        speculative: *speculative,
                        state: crate::rendering::view_plan::ImageState::Render,
                        tracked: (!speculative).then_some(0),
                    },
                )
                .collect();
            let photos = crate::rendering::coordinator::Photos {
                planned: viewport,
                history: self.history.borrow().clone(),
                ..Default::default()
            };
            self.worker.plan(photos, planned, web_time::Instant::now());
        }
    }
    /// What the coordinator decided about a reply before sending it on.
    pub(super) fn handling(reply: &super::Reply) -> super::super::coordinator::ResultUpdate {
        reply.handling.expect("coordinator handled the result")
    }
    pub(super) fn receive(worker: &super::Worker) -> super::Reply {
        loop {
            if let super::Update::Image(reply) = worker
                .replies
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap()
            {
                handling(&reply);
                return *reply;
            }
        }
    }
    fn receive_with_metadata(
        worker: &super::Worker,
    ) -> (super::Reply, std::sync::Arc<foveonic::source::Metadata>) {
        let mut ready = std::collections::HashMap::new();
        loop {
            match worker
                .replies
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap()
            {
                super::Update::Metadata {
                    stamp, metadata, ..
                } => {
                    ready.insert(stamp, metadata);
                }
                super::Update::Image(reply) => {
                    let metadata = ready
                        .remove(&reply.stamp)
                        .expect("editing metadata arrives before completion");
                    handling(&reply);
                    return (*reply, metadata);
                }
                _ => {}
            }
        }
    }
    #[test]
    #[ignore = "gpu"]
    fn dropping_the_worker_waits_for_its_thread_to_release_the_engine() {
        let worker = super::Worker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let checks = worker.checks.clone();
        drop(worker);
        assert!(checks
            .engine_released
            .load(std::sync::atomic::Ordering::Acquire));
    }
    /// A device left behind by each worker exhausts GPU memory in a process
    /// that runs many of them, as the GUI tests do.
    #[test]
    #[ignore = "gpu originals"]
    fn dropping_a_worker_that_rendered_releases_its_device() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        worker.submit(whole_image(&path, 1));
        drop(receive(&worker));
        drop(worker);
        assert_eq!(foveonic::render::live_devices(), 0);
    }
    /// Wait for the render thread to bring kept storage to `expected`. A
    /// failure is a hang, never a missed time limit.
    fn kept_becomes(engine: &foveonic::render::Engine, expected: impl Fn(u64) -> bool) {
        while !expected(engine.reuse_storage_bytes()) {
            foveonic::platform::thread::yield_now();
        }
    }
    fn whole_image(path: &std::path::Path, revision: u64) -> super::PreviewRequest {
        super::PreviewRequest {
            detail: false,
            framing_preview: false,
            calibration: None,
            rendition: Default::default(),
            preview_scale: Scale::NATIVE,
            id: RequestId(revision),
            path: path.to_owned(),
            settings: foveonic::render::RenderRequest::new("", ""),
            output: "final".into(),
            comparison: false,
        }
    }
    #[test]
    #[ignore = "originals"]
    fn repeated_amount_edits_continue_but_switching_sharpening_cancels() {
        use crate::rendering::coordinator::RenderCoordinator;
        use foveonic::render::{Interruption, PhotographicMethod};
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let metadata = foveonic::render::read_metadata(&path).unwrap();
        let mut working = whole_image(&path, 1);
        working.settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
        let before = super::resolve_settings(&working, &metadata, None).unwrap();
        working.settings.recipe.detail.sharpening.camera_amount = Some(1.);
        let current = super::resolve_settings(&working, &metadata, None).unwrap();
        let editing = before.changed_parameters(&current);
        let mut coordinator = RenderCoordinator::default();
        coordinator.desire(
            working.clone().into(),
            None,
            web_time::Instant::now(),
            false,
        );
        let task = coordinator.plan().tasks[0].clone();
        for (index, expected) in [
            Interruption::Continue,
            Interruption::Cancel,
            Interruption::Cancel,
        ]
        .into_iter()
        .enumerate()
        {
            let mut next = working.clone();
            next.id = RequestId(index as u64 + 2);
            let sharpening = &mut next.settings.recipe.detail.sharpening;
            match index {
                0 => sharpening.camera_amount = Some(1.5),
                1 => sharpening.enabled = false,
                _ => sharpening.method = PhotographicMethod::Universal,
            }
            coordinator.desire(next.into(), None, web_time::Instant::now(), false);
            let pending = super::Pending {
                plan: coordinator.plan(),
                ..Default::default()
            };
            assert!(
                super::interruption(&pending, &task, &current, &metadata, &editing) == expected,
                "case {index}"
            );
        }
    }
    /// Work on another executor, as noise training is, leaves spare storage
    /// on the device the render thread shares. The render thread is idle
    /// then, so only that work's request makes it trim.
    #[test]
    #[ignore = "gpu originals"]
    fn storage_other_work_leaves_is_trimmed_when_it_asks() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let engine = foveonic::render::Engine::new().unwrap();
        let other = engine.executor(foveonic::priority::Priority::Viewport);
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        // A target nothing fits, so every byte kept for reuse is over it.
        worker.set_memory_preference(Some(1), Default::default());
        worker.submit(whole_image(&path, 1));
        receive(&worker).result.unwrap_rendered();
        kept_becomes(&other, |bytes| bytes == 0);
        let source = foveonic::source::Source::open(&path).unwrap();
        other
            .render(
                &source,
                &foveonic::render::RenderRequest::new("Sunlight", "Standard"),
                &mut Default::default(),
            )
            .unwrap();
        assert!(other.reuse_storage_bytes() > 0, "the work left nothing");
        worker.trim_request().send();
        kept_becomes(&other, |bytes| bytes == 0);
        drop(other);
    }
    /// Export `path` as a full-size JPEG through a batch and wait for it.
    fn export_jpeg(
        batch: &crate::batch::Worker,
        path: &std::path::Path,
        destination: &std::path::Path,
    ) -> crate::batch::Progress {
        assert!(batch.submit(crate::batch::Batch {
            calibration: None,
            destination: destination.to_owned(),
            photos: vec![crate::batch::Photo {
                rating: Default::default(),
                identity: foveonic::importing::Identity::read(path).unwrap(),
                path: path.to_owned(),
                recipe: foveonic::render::Recipe::new("Sunlight", "Standard"),
            }],
            operation: crate::batch::Operation::Browse,
            output: foveonic::export::BatchOutput {
                parameters: Default::default(),
                format: Some(foveonic::output::Format::Jpeg),
                options: foveonic::export::OutputOptions {
                    encoding: Default::default(),
                    conflict: foveonic::files::ConflictPolicy::Rename,
                },
            },
        }));
        while batch.summary().running {
            foveonic::platform::thread::yield_now();
        }
        batch.progress()
    }
    /// A batch that stops cancels its export while the photo view's work
    /// holds the export back, and the export is answered rather than left
    /// waiting.
    #[test]
    #[ignore = "gpu originals"]
    fn a_cancelled_export_is_answered_while_held_back() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("photo.jpg");
        let source = std::sync::Arc::new(foveonic::source::Source::open(&path).unwrap());
        let export = foveonic::export::Export::from_opened(
            &path,
            &source,
            &foveonic::render::RenderRequest::new("Sunlight", "Standard"),
            &output,
            Default::default(),
        )
        .unwrap();
        let viewport = worker
            .cache
            .priority()
            .demand(foveonic::priority::Priority::Viewport);
        let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let exports = worker.exports();
        let (reply, answer) = foveonic::platform::sync::mpsc::channel();
        exports.render(
            std::sync::Arc::new(export),
            source,
            None,
            cancelled.clone(),
            move |result| drop(reply.send(result)),
        );
        exports.cancel(&cancelled);
        let result = answer
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the cancelled export was not answered");
        assert_eq!(
            result
                .publish(&mut Default::default())
                .unwrap_err()
                .to_string(),
            "export cancelled"
        );
        drop(viewport);
        assert!(!output.exists());
    }
    /// An export still queued when the render thread stops is answered with
    /// an error, so a batch waiting for it ends rather than waiting forever.
    #[test]
    #[ignore = "gpu originals"]
    fn an_export_queued_when_the_render_thread_stops_is_answered() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("photo.jpg");
        let source = std::sync::Arc::new(foveonic::source::Source::open(&path).unwrap());
        let export = foveonic::export::Export::from_opened(
            &path,
            &source,
            &foveonic::render::RenderRequest::new("Sunlight", "Standard"),
            &output,
            Default::default(),
        )
        .unwrap();
        // The photo view's work holds the export in the queue.
        let viewport = worker
            .cache
            .priority()
            .demand(foveonic::priority::Priority::Viewport);
        let (reply, answer) = foveonic::platform::sync::mpsc::channel();
        // The batch keeps a sender of its own, so only an answer ends its wait.
        let _batch = reply.clone();
        worker.exports().render(
            std::sync::Arc::new(export),
            source,
            None,
            Default::default(),
            move |result| drop(reply.send(result)),
        );
        drop(worker);
        drop(viewport);
        let result = answer
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the queued export was not answered");
        assert!(result.publish(&mut Default::default()).is_err());
        assert!(!output.exists());
    }
    #[test]
    #[ignore = "gpu originals"]
    fn export_uses_the_opened_original_after_same_path_replacement() {
        let fixtures = foveonic::test_originals();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("photo.x3f");
        let replacement = fixtures.join("merrill-hazy-coast.x3f");
        std::fs::copy(fixtures.join("blue-parking-sign.x3f"), &path).unwrap();

        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let batch = crate::batch::Worker::new(
            worker.exports(),
            worker.cache.clone(),
            eframe::egui::Context::default(),
        );
        let jpeg = |input: &std::path::Path| {
            let out = tempfile::tempdir().unwrap();
            let progress = export_jpeg(&batch, input, out.path());
            assert!(progress.errors.is_empty(), "{:?}", progress.errors);
            let name = input.file_name().unwrap();
            std::fs::read(out.path().join(name).with_extension("jpg")).unwrap()
        };
        let expected = jpeg(&replacement);
        worker.submit(whole_image(&path, 1));
        receive(&worker).result.unwrap_rendered();
        let old = jpeg(&path);
        assert!(old != expected);

        // Replace the file without a browser rescan while the first photo is still visible.
        let incoming = directory.path().join("incoming.x3f");
        std::fs::copy(&replacement, &incoming).unwrap();
        std::fs::rename(incoming, &path).unwrap();
        let actual = jpeg(&path);
        assert!(actual != old, "export reused the previous photo's pixels");
        assert!(
            actual == expected,
            "export differs from the freshly opened replacement"
        );

        let mut rotate = whole_image(&path, 2);
        rotate.settings.recipe.rotation.turns = 1;
        let mut edit = rotate.clone();
        edit.id = RequestId(3);
        edit.settings.recipe.exposure = 0.5;
        let origin = foveonic::source::SourceOrigin::File(
            foveonic::source::FileIdentity::read(&path).unwrap(),
        );
        for request in [rotate, edit] {
            worker.submit(request);
            let reply = receive(&worker);
            assert!(handling(&reply).accepted);
            assert_eq!(reply.result.unwrap_rendered().origin, origin);
        }
    }

    /// An export after editing a photo makes room on a device too full for
    /// it beside what the edit keeps, as the photo view's renders do, rather
    /// than failing for GPU memory (issue 7). Exporting first thing worked.
    #[test]
    #[ignore = "gpu originals"]
    fn an_export_after_editing_makes_room_on_a_full_device() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let engine = foveonic::render::Engine::new().unwrap();
        let device = engine.executor(foveonic::priority::Priority::Viewport);
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        let batch = crate::batch::Worker::new(
            worker.exports(),
            worker.cache.clone(),
            eframe::egui::Context::default(),
        );
        let first = tempfile::tempdir().unwrap();
        let window = device.gpu_memory_window();
        assert_eq!(
            export_jpeg(&batch, &path, first.path()).errors,
            Vec::<String>::new()
        );
        let report = window.report();
        let alone = report.peak_bytes - report.opened_bytes;
        drop(window);
        // The photo view edits the recipe the batch exports, as the editor
        // and the batch open a photo the same way.
        let record = foveonic::render::read_metadata(&path).unwrap().record;
        let (opened, _) = foveonic::render::RecipeDefaults::default()
            .open(
                Some(&foveonic::render::Recipe::new("Sunlight", "Standard")),
                &record,
            )
            .unwrap();
        let mut view = whole_image(&path, 1);
        view.settings = opened.clone().into_request();
        worker.submit(view);
        receive(&worker).result.unwrap_rendered();
        let mut edited = whole_image(&path, 2);
        edited.settings = opened.into_request();
        edited.settings.recipe.exposure = 0.5;
        worker.submit(edited);
        receive(&worker).result.unwrap_rendered();
        let held = device.counted_gpu_bytes();
        assert!(
            held > alone / 2,
            "the edit keeps {held} bytes beside an export of {alone}"
        );
        // The device has room for the export only once what the edit keeps
        // is partly released.
        device.limit_gpu_capacity(Some(held + alone / 2));
        let second = tempfile::tempdir().unwrap();
        let progress = export_jpeg(&batch, &path, second.path());
        device.limit_gpu_capacity(None);
        assert_eq!(progress.errors, Vec::<String>::new());
        assert_eq!(progress.completed, 1);
        drop(batch);
        drop(device);
    }
    #[test]
    #[ignore = "gpu originals"]
    fn a_speed_preview_leaves_room_for_quality_export_on_retry() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let engine = foveonic::render::Engine::new().unwrap();
        let device = engine.executor(foveonic::priority::Priority::Viewport);
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        let batch = crate::batch::Worker::new(
            worker.exports(),
            worker.cache.clone(),
            eframe::egui::Context::default(),
        );
        let mut view = whole_image(&path, 1);
        view.settings.parameters.processing_quality = ProcessingQuality::Speed;
        worker.submit(view);
        let preview = receive(&worker).result.unwrap_rendered();
        // Leave the preview displayed. The full-quality graph fits once
        // the scheduler gives up the preview's intermediate results.
        const CAPACITY: u64 = 2300 << 20;
        device.limit_gpu_capacity(Some(CAPACITY));
        let destination = tempfile::tempdir().unwrap();
        let progress = export_jpeg(&batch, &path, destination.path());
        device.limit_gpu_capacity(None);
        assert_eq!(progress.errors, Vec::<String>::new());
        assert_eq!(progress.completed, 1);
        drop(preview);
        drop(batch);
        drop(device);
    }

    #[test]
    #[ignore = "gpu originals"]
    fn entering_framing_retries_the_display_texture_without_rendering_again() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let engine = foveonic::render::Engine::new().unwrap();
        let device = engine.executor(foveonic::priority::Priority::Viewport);
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        let mut view = whole_image(&path, 1);
        worker.submit(view.clone());
        let preview = receive(&worker).result.unwrap_rendered();
        device.wait_for_submitted_work().unwrap();
        device.limit_gpu_capacity(Some(device.counted_gpu_bytes()));
        view.id = RequestId(2);
        view.framing_preview = true;
        worker.submit(view);
        let framed = receive(&worker);
        device.limit_gpu_capacity(None);
        framed.result.unwrap_rendered();
        assert_eq!(last_recipe_dispatches(&worker), 0);
        drop(preview);
        drop(device);
    }

    /// Ask the render thread for a trim and wait until it has run one. A
    /// failure is a hang, never a missed time limit.
    fn trimmed(worker: &super::Worker) {
        let trims = || {
            worker
                .checks
                .trims
                .load(std::sync::atomic::Ordering::Acquire)
        };
        let before = trims();
        worker.trim_request().send();
        while trims() == before {
            foveonic::platform::thread::yield_now();
        }
    }
    /// Storage kept from earlier renders serves the next render of an open
    /// photo. It stays through a trim while one is shown or loading, with or
    /// without work, and goes when none is.
    #[test]
    #[ignore = "gpu originals"]
    fn kept_storage_stays_while_a_photo_is_open_and_goes_when_none_is() {
        use crate::rendering::coordinator::Photos;
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let next = path.with_file_name("glossy-leaves-and-buds.x3f");
        let engine = foveonic::render::Engine::new().unwrap();
        let observer = engine.executor(foveonic::priority::Priority::Viewport);
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        worker.set_memory_preference(Some(8 * 1024 * 1024 * 1024), Default::default());
        worker.submit(whole_image(&path, 1));
        receive(&worker).result.unwrap_rendered();
        trimmed(&worker);
        let kept = observer.reuse_storage_bytes();
        assert!(kept > 0, "the render kept nothing for reuse");
        let plan = |photos: Photos| {
            worker.plan(photos, Vec::new(), web_time::Instant::now());
            // The plan reaches the render thread through the coordinator.
            while worker.busy() {
                foveonic::platform::thread::yield_now();
            }
            trimmed(&worker);
            observer.reuse_storage_bytes()
        };
        // Shown with its images finished and outside the editing selection.
        let shown = plan(Photos {
            planned: vec![path.clone()],
            ..Default::default()
        });
        assert_eq!(shown, kept, "freed under a shown photo");
        // Switched to a photo whose settings are still being read.
        let loading = plan(Photos {
            loading: vec![next],
            ..Default::default()
        });
        assert_eq!(loading, kept, "freed before the next photo's first render");
        assert_eq!(plan(Photos::default()), 0, "kept with no photo open");
        drop(observer);
    }
    /// Nothing is freed while the display is moving. A memory target that
    /// would free the pool, and a clear, both wait for the motion to end.
    /// Demand at the cache's gate must wake GPU work a motion holds, which
    /// waits at the device's gate.
    #[test]
    #[ignore = "gpu"]
    fn the_cache_and_the_device_follow_one_gate() {
        let engine = foveonic::render::Engine::new().unwrap();
        let gate = engine.priority();
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        assert!(std::sync::Arc::ptr_eq(worker.cache.priority(), &gate));
    }

    #[test]
    #[ignore = "gpu originals"]
    fn a_trim_asked_for_during_motion_waits_for_it_to_end() {
        const FAR: std::time::Duration = std::time::Duration::from_secs(3600);
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        for clear in [false, true] {
            let engine = foveonic::render::Engine::new().unwrap();
            let observer = engine.executor(foveonic::priority::Priority::Viewport);
            let gate = engine.priority();
            let worker = TestWorker::new(engine, eframe::egui::Context::default());
            worker.set_memory_preference(Some(8 * 1024 * 1024 * 1024), Default::default());
            worker.submit(whole_image(&path, 1));
            receive(&worker).result.unwrap_rendered();
            trimmed(&worker);
            let kept = observer.reuse_storage_bytes();
            assert!(kept > 0, "the render kept nothing for reuse");
            worker.motion_until(Motion::PhotoView, Some(web_time::Instant::now() + FAR));
            if clear {
                worker.clear_all();
            }
            worker.set_memory_preference(Some(1), Default::default());
            // The render thread woke for the request and is held by the motion.
            while gate.gpu_waiting() == 0 {
                foveonic::platform::thread::yield_now();
            }
            assert_eq!(observer.reuse_storage_bytes(), kept, "freed during motion");
            worker.motion_until(Motion::PhotoView, None);
            kept_becomes(&observer, |bytes| bytes == 0);
            drop(observer);
        }
    }
    /// While the browser scrolls, the render thread renders the photo view
    /// and leaves run-ahead work until the scroll rests. Here the view is a
    /// zoomed region and the run-ahead work is the rest of that photo.
    #[test]
    #[ignore = "gpu originals"]
    fn a_browser_scroll_leaves_run_ahead_work_and_renders_the_photo_view() {
        const FAR: std::time::Duration = std::time::Duration::from_secs(3600);
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        worker.set_memory_preference(Some(8 * 1024 * 1024 * 1024), Default::default());
        let mut whole = whole_image(&path, 2);
        whole.settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
        let mut region = whole.clone();
        region.id = RequestId(1);
        region.detail = true;
        region.settings.parameters.preview_region = Some([100, 100, 512, 512]);
        worker.motion_until(Motion::BrowserScroll, Some(web_time::Instant::now() + FAR));
        worker.plan_images(vec![(region, false), (whole, true)]);
        assert_eq!(receive(&worker).request.id, RequestId(1));
        // The render thread has passed over the run-ahead work at least once.
        trimmed(&worker);
        assert!(
            worker.replies.try_recv().is_err(),
            "run-ahead work rendered during the scroll"
        );
        worker.motion_until(Motion::BrowserScroll, None);
        assert_eq!(receive(&worker).request.id, RequestId(2));
    }
    /// Run-ahead work waits until viewport work has rested, so it does not
    /// queue GPU work between an edit's rounds. Here the viewport work is a
    /// zoomed region and the run-ahead work is the rest of that photo.
    #[test]
    #[ignore = "gpu originals"]
    fn run_ahead_work_waits_until_viewport_work_rests() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        worker.set_memory_preference(Some(8 * 1024 * 1024 * 1024), Default::default());
        let mut whole = whole_image(&path, 2);
        whole.settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
        let mut region = whole.clone();
        region.id = RequestId(1);
        region.detail = true;
        region.settings.parameters.preview_region = Some([100, 100, 512, 512]);
        // The run-ahead render is held at its first progress report, so its
        // render time is not counted as waiting.
        let (reached, started) = crate::channels::bounded(1);
        let (release, resume) = crate::channels::bounded(1);
        *worker.checks.speculative_hold.lock().unwrap() = Some((reached, resume));
        // The region's last step outlasts the rest: its delivery is held.
        let hold = worker.hold_delivery(path.clone(), 1);
        worker.plan_images(vec![(region, false), (whole, true)]);
        hold.reached.recv().unwrap();
        foveonic::platform::thread::sleep(foveonic::priority::VIEWPORT_WORK_REST * 2);
        drop(hold);
        assert_eq!(receive(&worker).request.id, RequestId(1));
        let delivered = web_time::Instant::now();
        started.recv().unwrap();
        let waited = delivered.elapsed();
        release.send(()).unwrap();
        assert_eq!(receive(&worker).request.id, RequestId(2));
        // The rest runs from the end of the viewport work, however long its
        // steps took. The margin covers handing the reply to this thread.
        const HANDOFF: std::time::Duration = std::time::Duration::from_millis(50);
        assert!(
            waited + HANDOFF >= foveonic::priority::VIEWPORT_WORK_REST,
            "run-ahead work started {waited:?} after the viewport work"
        );
    }
    /// A frame talks to the worker through these calls alone. Each returns
    /// while the render thread is held with work pending, however long that
    /// lasts, so a frame never waits on rendering. Completing is the proof:
    /// a call that waited would hang the test.
    #[test]
    #[ignore = "gpu originals"]
    fn the_frame_path_returns_while_rendering_is_held() {
        const FAR: std::time::Duration = std::time::Duration::from_secs(3600);
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let engine = foveonic::render::Engine::new().unwrap();
        let gate = engine.priority();
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        let request = |revision| super::PreviewRequest {
            detail: false,
            framing_preview: false,
            calibration: None,
            rendition: Default::default(),
            preview_scale: Scale::NATIVE,
            id: RequestId(revision),
            path: path.clone(),
            settings: foveonic::render::RenderRequest::new("", ""),
            output: "sensor.layers".into(),
            comparison: false,
        };
        worker.motion_until(Motion::PhotoView, Some(web_time::Instant::now() + FAR));
        worker.submit(request(1));
        while gate.gpu_waiting() == 0 {
            foveonic::platform::thread::yield_now();
        }
        worker.submit(request(2));
        worker.motion_until(Motion::PhotoView, Some(web_time::Instant::now() + FAR));
        let _ = worker.busy();
        let _ = worker.memory_status();
        let _ = worker.planned_patch(&path);
        assert!(
            worker.replies.try_recv().is_err(),
            "rendered while the view was moving"
        );
        worker.motion_until(Motion::PhotoView, None);
        receive(&worker).result.unwrap_rendered();
    }
    #[test]
    #[ignore = "gpu originals"]
    fn worker_coalesces_identical_requests_and_rejects_table_inspection() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        for revision in 1..=20 {
            worker.submit(super::PreviewRequest {
                detail: false,
                framing_preview: false,
                calibration: None,
                rendition: Default::default(),
                preview_scale: Scale::NATIVE,
                id: RequestId(revision),
                path: path.clone(),
                settings: foveonic::render::RenderRequest::new("", ""),
                output: "sensor.layers".into(),
                comparison: false,
            });
        }
        {
            let reply = receive(&worker);
            let frame = reply.result.unwrap_rendered();
            assert!(worker.is_settled_and_admitted(&frame));
            assert_eq!(frame.artifact.name, "sensor.layers");
            assert!(std::sync::Arc::ptr_eq(frame.view(true), &frame.texture));
            assert_eq!(
                frame.texture.description().space,
                foveonic::image::Space::SensorLayers
            );
            // The photograph's recorded choices render, and every reply keeps As Shot.
            assert_eq!(
                reply.request.settings.recipe.white_balance,
                foveonic::render::AS_SHOT
            );
            assert_eq!(
                reply.request.settings.recipe.color_mode,
                foveonic::render::AS_SHOT
            );
            assert_eq!(
                frame.artifact.settings.recipe.white_balance,
                foveonic::render::AS_SHOT
            );
            assert!(frame
                .artifact
                .metadata
                .record
                .properties
                .contains_key("CAMMODEL"));
        }
        worker.submit(super::PreviewRequest {
            detail: false,
            framing_preview: false,
            calibration: None,
            rendition: Default::default(),
            preview_scale: Scale::NATIVE,
            id: RequestId(21),
            path: path.clone(),
            settings: foveonic::render::RenderRequest::new("", ""),
            output: "final".into(),
            comparison: false,
        });
        let reply = receive(&worker);
        assert_eq!(reply.request.id, RequestId(21));
        let frame = reply.result.unwrap_rendered();
        assert_eq!(frame.artifact.name, "tone.rgb"); // final aliases the last enabled recipe output
        assert!(matches!(
            frame.texture.description().space,
            foveonic::image::Space::ToneMappedRgb(_)
        ));
        assert_eq!(
            frame.artifact.settings.recipe.white_balance,
            foveonic::render::AS_SHOT
        );
        assert_eq!(
            frame.artifact.settings.recipe.color_mode,
            foveonic::render::AS_SHOT
        );
        worker.submit(super::PreviewRequest {
            detail: false,
            framing_preview: false,
            calibration: None,
            rendition: Default::default(),
            preview_scale: Scale::NATIVE,
            id: RequestId(22),
            path,
            settings: foveonic::render::RenderRequest::new("", ""),
            output: "black.histogram".into(),
            comparison: false,
        });
        let (reply, metadata) = receive_with_metadata(&worker);
        assert_eq!(reply.request.id, RequestId(22));
        assert_eq!(
            reply.request.settings.recipe.white_balance,
            foveonic::render::AS_SHOT
        );
        assert_eq!(
            reply.request.settings.recipe.color_mode,
            foveonic::render::AS_SHOT
        );
        assert_eq!(
            reply.request.settings.parameters.working_scale,
            Scale::NATIVE
        );
        assert!(reply.request.settings.parameters.preview_region.is_none());
        assert!(!reply.request.settings.parameters.dehaze_estimate);
        assert!(metadata.record.properties.contains_key("CAMMODEL"));
        assert!(reply
            .result
            .unwrap_failed()
            .contains("GUI inspection requires a visual image buffer"));
        worker.clear();
    }

    #[test]
    #[ignore = "gpu originals"]
    fn comparison_frames_pair_operation_inputs_with_the_same_configuration() {
        use foveonic::{image::Space, render::RenderRequest};
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.detail.sharpening.camera_amount = Some(0.75);
        settings.recipe.saturation = 1.2;
        for (index, (output, input)) in [
            ("repair.layers", "calibration.layers"),
            ("noise.layers", "banding.layers"),
            ("column.layers", "banding.layers"),
            ("color-dq.rgb", "color.rgb"),
            ("sharpen.rgb", "reconstruction.rgb"),
            ("saturation.rgb", "tone.rgb"),
        ]
        .into_iter()
        .enumerate()
        {
            let revision = index as u64 + 1;
            worker.show(
                vec![super::PreviewRequest {
                    detail: false,
                    framing_preview: false,
                    calibration: None,
                    rendition: Default::default(),
                    preview_scale: Scale::NATIVE,
                    id: RequestId(revision),
                    path: path.clone(),
                    settings: settings.clone(),
                    output: output.into(),
                    comparison: true,
                }],
                &[],
            );
            let reply = receive(&worker);
            assert_eq!(reply.request.id, RequestId(revision));
            let frame = reply.result.unwrap_rendered();
            assert_eq!(frame.request.output, output);
            assert_eq!(frame.artifact.settings, settings);
            let comparison = frame.comparison.as_ref().unwrap();
            assert_eq!(comparison.input, input);
            for _ in 0..4 {
                assert!(std::sync::Arc::ptr_eq(frame.view(false), &frame.texture));
                assert!(std::sync::Arc::ptr_eq(
                    frame.view(true),
                    &comparison.texture
                ));
            }
            assert_eq!(
                comparison.texture.description().extent,
                frame.texture.description().extent
            );
            assert_eq!(
                comparison.texture.description().space,
                frame.texture.description().space
            );
            // Difference views amplify small changes, so neither side is half float.
            for texture in [&frame.texture, &comparison.texture] {
                assert_eq!(
                    texture.description().layout,
                    foveonic::image::Layout::Rgba32FloatTexture
                );
            }
        }
        for (revision, turns) in [(9, 0), (10, 1)] {
            settings.recipe.rotation.turns = turns;
            worker.show(
                vec![super::PreviewRequest {
                    detail: false,
                    framing_preview: false,
                    calibration: None,
                    rendition: Default::default(),
                    preview_scale: Scale::NATIVE,
                    id: RequestId(revision),
                    path: path.clone(),
                    settings: settings.clone(),
                    output: "repair.layers".into(),
                    comparison: true,
                }],
                &[],
            );
            let frame = receive(&worker).result.unwrap_rendered();
            assert_eq!(
                frame.comparison.as_ref().unwrap().input,
                "calibration.layers"
            );
            assert_eq!(frame.texture.description().space, Space::CalibratedLayers);
            assert_eq!(frame.artifact.name, "repair.layers");
        }
        for (revision, output) in [(11, "reconstruction.rgb"), (12, "final")] {
            worker.show(
                vec![super::PreviewRequest {
                    detail: false,
                    framing_preview: false,
                    calibration: None,
                    rendition: Default::default(),
                    preview_scale: Scale::NATIVE,
                    id: RequestId(revision),
                    path: path.clone(),
                    settings: settings.clone(),
                    output: output.into(),
                    comparison: true,
                }],
                &[],
            );
            assert!(receive(&worker)
                .result
                .unwrap_failed()
                .contains("no operation-input comparison"));
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn continuous_drag_makes_progress_then_settles_with_matching_scopes() {
        // Opt-in diagnostics run this test alone, keeping GPU waits out of normal checks.
        let _capture = if std::env::var_os("FOVEONIC_PROFILE").is_some() {
            crate::timing::configure().expect("run the profiled worker test with --exact");
            crate::diagnostics::test_capture()
        } else {
            None
        };
        let selected_control = std::env::var("FOVEONIC_SLIDER_CONTROL").ok();
        fn edit(settings: &mut foveonic::render::RenderRequest, control: &str, revision: u64) {
            match control {
                "detail" => settings.recipe.detail.restoration.texture.fine = revision as f32 / 20.,
                "exposure" => settings.recipe.exposure = revision as f32 / 40.,
                "chroma" => settings.recipe.noise.chroma = (revision % 5) as u32,
                "luma" => settings.recipe.noise.color_luminance = (revision % 5) as u32,
                "coarse" => {
                    settings.recipe.detail.restoration.texture.coarse = (revision % 40) as f32 / 20.
                }
                "fine-size" => {
                    settings.recipe.detail.restoration.texture.fine_size =
                        0.5 + (revision % 40) as f32 / 40.
                }
                "coarse-size" => {
                    settings.recipe.detail.restoration.texture.coarse_size =
                        0.5 + (revision % 40) as f32 / 40.
                }
                _ => unreachable!(),
            }
        }
        for control in [
            "detail",
            "exposure",
            "chroma",
            "luma",
            "coarse",
            "fine-size",
            "coarse-size",
        ] {
            if selected_control
                .as_deref()
                .is_some_and(|selected| selected != control)
            {
                continue;
            }
            let last = if matches!(control, "detail" | "exposure") {
                41
            } else {
                161
            };
            let path = foveonic::test_originals().join("blue-parking-sign.x3f");
            let worker = TestWorker::new(
                foveonic::render::Engine::new().unwrap(),
                eframe::egui::Context::default(),
            );
            let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
            settings.recipe.detail.sharpening.camera_amount = Some(0.75);
            let submit = |revision, settings: foveonic::render::RenderRequest| {
                worker.submit(super::PreviewRequest {
                    detail: false,
                    framing_preview: false,
                    calibration: None,
                    rendition: Default::default(),
                    preview_scale: Scale::NATIVE,
                    id: RequestId(revision),
                    path: path.clone(),
                    settings,
                    output: "final".into(),
                    comparison: false,
                })
            };
            submit(1, settings.clone());
            assert!(receive(&worker).result.rendered().is_some());
            // Prime this control's input boundary. The shared memory target may
            // have evicted its optional initial frontier while retaining Exposure.
            let warmup = web_time::Instant::now();
            let initial = settings.clone();
            edit(&mut settings, control, 2);
            if settings == initial {
                edit(&mut settings, control, 3);
            }
            submit(2, settings.clone());
            assert!(receive(&worker).result.rendered().is_some());
            eprintln!(
                "DRAG control={control} boundary_warmup_ms={:.3}",
                warmup.elapsed().as_secs_f64() * 1000.
            );
            let start = web_time::Instant::now();
            let mut progress = Vec::new();
            let mut settled = false;
            let mut scopes = false;
            for revision in 3..=last {
                edit(&mut settings, control, revision);
                submit(revision, settings.clone());
                foveonic::platform::thread::sleep(std::time::Duration::from_millis(8));
                while let Ok(update) = worker.replies.try_recv() {
                    if let super::Update::Image(reply) = update {
                        handling(&reply);
                        if let super::RenderOutcome::Rendered(frame) = reply.result {
                            let mut expected =
                                foveonic::render::RenderRequest::new("Sunlight", "Standard");
                            expected.recipe.detail.sharpening.camera_amount = Some(0.75);
                            edit(&mut expected, control, reply.request.id.0);
                            assert_eq!(frame.artifact.settings, expected);
                            progress.push(reply.request.id);
                            settled |= reply.request.id == RequestId(last);
                            if reply.request.id == RequestId(last) {
                                request_scopes(&worker, &frame, None);
                            }
                        }
                    } else if let super::Update::Scopes { key, result, .. } = update {
                        if key.request_id == RequestId(last) {
                            assert!(result.is_ok());
                            scopes = true;
                        }
                    }
                }
            }
            assert!(
                !progress.is_empty(),
                "continuous dragging {control} starved image publication"
            );
            assert!(progress
                .windows(2)
                .all(|revisions| revisions[0] < revisions[1]));
            let stopped = web_time::Instant::now();
            while !settled || !scopes {
                match worker
                    .replies
                    .recv_timeout(std::time::Duration::from_secs(20))
                    .unwrap()
                {
                    super::Update::Image(reply) if reply.request.id == RequestId(last) => {
                        handling(&reply);
                        assert!(!settled, "unexpected extra final image");
                        let frame = reply.result.unwrap_rendered();
                        assert_eq!(frame.artifact.settings.recipe, settings.recipe);
                        settled = true;
                        request_scopes(&worker, &frame, None);
                        eprintln!(
                            "DRAG control={control} published_during_drag={} duration_ms={:.3} settled_ms={:.3}",
                            progress.len(),
                            start.elapsed().as_secs_f64() * 1000.,
                            stopped.elapsed().as_secs_f64() * 1000.
                        );
                    }
                    super::Update::Scopes { key, result, .. }
                        if key.request_id == RequestId(last) =>
                    {
                        assert!(result.is_ok());
                        scopes = true;
                    }
                    _ => {}
                }
            }
        }
    }

    fn request_scopes(
        worker: &super::Worker,
        frame: &super::RenderResult,
        region: Option<foveonic::scopes::Region>,
    ) {
        worker.submit_scopes(super::ScopeRequest {
            key: super::ScopeKey {
                request_id: frame.request.id,
                region,
            },
            image: frame.artifact.content.clone(),
            photo: foveonic::diagnostics::photo_id(&frame.request.path),
            parent_render_task: frame.diagnostic_task.id,
            parent_render_revision: frame.diagnostic_task.revision,
        });
    }

    #[test]
    #[ignore = "gpu originals"]
    fn viewport_scope_jobs_reuse_the_displayed_image_and_settle_on_latest_region() {
        let engine = foveonic::render::Engine::new().unwrap();
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        worker.submit(super::PreviewRequest {
            detail: false,
            framing_preview: false,
            calibration: None,
            rendition: Default::default(),
            preview_scale: Scale::NATIVE,
            id: RequestId(1),
            path,
            settings: foveonic::render::RenderRequest::new("Sunlight", "Standard"),
            output: "final".into(),
            comparison: false,
        });
        let frame = receive(&worker).result.unwrap_rendered();
        let foreground = worker
            .cache
            .priority()
            .demand(foveonic::priority::Priority::Viewport);
        request_scopes(&worker, &frame, Some([0, 0, 64, 32]));
        let deadline = web_time::Instant::now() + std::time::Duration::from_secs(20);
        while worker
            .render
            .pending
            .0
            .lock()
            .unwrap()
            .plan
            .scopes
            .is_none()
        {
            assert!(
                web_time::Instant::now() < deadline,
                "scope demand was not published"
            );
            foveonic::platform::thread::yield_now();
        }
        assert!(
            worker
                .replies
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_err(),
            "scope work ran ahead of foreground demand"
        );
        drop(foreground);
        let super::Update::Scopes { key, result, .. } = worker
            .replies
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap()
        else {
            panic!("expected the scope held behind foreground work");
        };
        assert_eq!(key.region, Some([0, 0, 64, 32]));
        assert_eq!(result.unwrap().samples, [64, 32]);
        for left in 0..100 {
            request_scopes(&worker, &frame, Some([left, 0, left + 64, 32]));
        }
        let latest = Some([99, 0, 163, 32]);
        loop {
            match worker
                .replies
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap()
            {
                super::Update::Scopes { key, result, .. } => {
                    assert_eq!(key.request_id, frame.request.id);
                    let data = result.unwrap();
                    if key.region == latest {
                        assert_eq!(data.samples, [64, 32]);
                        assert_eq!(data.histogram(0).iter().sum::<u32>(), 64 * 32);
                        break;
                    }
                }
                super::Update::Metadata { .. } => continue,
                super::Update::Image(_) | super::Update::ColorPick { .. } => {
                    panic!("scope-only jobs must not publish other jobs")
                }
            }
        }
        request_scopes(&worker, &frame, None);
        let super::Update::Scopes { key, result, .. } = worker
            .replies
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap()
        else {
            panic!("expected scopes");
        };
        assert_eq!(key.region, None);
        let samples = result.unwrap().samples;
        assert_eq!(samples[0].max(samples[1]), 512);
    }

    #[test]
    #[ignore = "gpu originals"]
    fn mixed_native_and_reduced_edits_preserve_warm_native_work() {
        use foveonic::{inspection::Content, render::RenderRequest};
        use std::sync::atomic::Ordering;
        let root = foveonic::test_originals();
        let paths = [
            root.join("blue-parking-sign.x3f"),
            root.join("merrill-hazy-coast.x3f"),
        ];
        let engine = foveonic::render::Engine::new().unwrap();
        let verifier = engine.executor(foveonic::priority::Priority::Viewport);
        let worker = TestWorker::new(engine, eframe::egui::Context::default());
        worker.set_memory_preference(Some(4 * 1024 * 1024 * 1024), Default::default());
        let mut full = RenderRequest::new("Sunlight", "Standard");
        let mut thumb = full.clone();
        let render = |revision, index: usize, quality: Scale, settings: &RenderRequest| {
            worker.submit(super::PreviewRequest {
                detail: false,
                path: paths[index].clone(),
                id: RequestId(revision),
                settings: settings.clone(),
                framing_preview: false,
                calibration: None,
                rendition: Default::default(),
                preview_scale: quality,
                output: "final".into(),
                comparison: false,
            });
            let reply = receive(&worker);
            assert_eq!(reply.request.id, RequestId(revision));
            let frame = reply.result.unwrap_rendered();
            assert_eq!(frame.request.path, paths[index]);
            assert_eq!(
                frame.artifact.settings.parameters.working_scale.divisor(),
                quality.divisor()
            );
            frame
        };
        render(1, 0, Scale::NATIVE, &full);
        full.recipe.exposure = 0.125;
        render(2, 0, Scale::NATIVE, &full);
        let warm_dispatches = worker.checks.recipes.lock().unwrap().last().unwrap().1;
        assert!(warm_dispatches > 0);
        render(3, 1, Scale::new(8).unwrap(), &thumb); // Cold reduced acquisition.
        assert_eq!(worker.checks.source_loads.load(Ordering::Relaxed), 2);
        for round in 0..3 {
            full.recipe.exposure += 0.125;
            render(4 + round * 2, 0, Scale::NATIVE, &full);
            assert_eq!(
                worker.checks.source_loads.load(Ordering::Relaxed),
                2,
                "reduced work must not discard another photograph's native source"
            );
            assert_eq!(
                worker.checks.recipes.lock().unwrap().last().unwrap().1,
                warm_dispatches,
                "mixed edits must retain the native photograph's warm graph checkpoints"
            );
            thumb.recipe.exposure += 0.125;
            render(5 + round * 2, 1, Scale::new(8).unwrap(), &thumb); // Cached reduced edits.
            assert_eq!(worker.checks.source_loads.load(Ordering::Relaxed), 2);
        }
        // A finer reduced grid recovers its own original, retaining the other photo.
        let reduced_frame = render(10, 1, Scale::new(4).unwrap(), &thumb);
        assert_eq!(worker.checks.source_loads.load(Ordering::Relaxed), 3);
        full.recipe.exposure += 0.125;
        let native_frame = render(11, 0, Scale::NATIVE, &full);
        assert_eq!(worker.checks.source_loads.load(Ordering::Relaxed), 3);
        assert_eq!(
            worker.checks.recipes.lock().unwrap().last().unwrap().1,
            warm_dispatches
        );
        let captures = tempfile::tempdir().unwrap();
        for frame in [native_frame, reduced_frame] {
            let fresh = verifier
                .render_artifacts(
                    &foveonic::source::Source::open(&frame.request.path).unwrap(),
                    &frame.artifact.settings,
                    &["final"],
                    &mut Default::default(),
                )
                .unwrap()
                .pop()
                .unwrap();
            let Content::Image(expected) = fresh.content else {
                panic!("fresh photograph")
            };
            let captured = captures.path().join(format!("{}.f32", frame.request.id));
            worker
                .capture_image(frame.artifact.content.clone(), captured.clone())
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap()
                .unwrap();
            assert_eq!(
                std::fs::read(captured).unwrap(),
                verifier.readback_image(&expected).unwrap()
            );
        }
        drop(verifier);
    }

    #[test]
    #[ignore = "gpu originals"]
    fn photo_selection_retains_native_and_reduced_history_until_explicit_clear() {
        use std::sync::atomic::Ordering;
        let root = foveonic::test_originals();
        let paths = [
            root.join("blue-parking-sign.x3f"),
            root.join("merrill-hazy-coast.x3f"),
        ];
        for quality in [Scale::new(8).unwrap(), Scale::NATIVE] {
            let worker = TestWorker::new(
                foveonic::render::Engine::new().unwrap(),
                eframe::egui::Context::default(),
            );
            worker.set_memory_preference(Some(4 * 1024 * 1024 * 1024), Default::default());
            let settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
            let request = |revision: u64, index: usize| super::PreviewRequest {
                detail: false,
                framing_preview: false,
                calibration: None,
                rendition: Default::default(),
                id: RequestId(revision),
                path: paths[index].clone(),
                settings: settings.clone(),
                preview_scale: quality,
                output: "final".into(),
                comparison: false,
            };
            for (round, index) in [0, 1, 0].into_iter().enumerate() {
                worker.clear();
                worker.submit(request(round as u64 + 1, index));
                let reply = receive(&worker);
                assert_eq!(reply.request.id, RequestId(round as u64 + 1));
                let frame = reply.result.unwrap_rendered();
                assert_eq!(frame.request.path, paths[index]);
                assert_eq!(frame.artifact.settings.parameters.working_scale, quality);
                assert_eq!(
                    worker.checks.source_loads.load(Ordering::Relaxed),
                    [1, 2, 2][round]
                );
            }
            let history = worker.checks.recipes.lock().unwrap().clone();
            assert!(
                history[2].1 < history[0].1,
                "returning to A must skip native preparation"
            );
            worker.clear_all();
            worker.clear(); // A later source reset must not weaken an already pending full clear.
            worker.submit(request(4, 0));
            assert!(receive(&worker).result.rendered().is_some());
            assert_eq!(worker.checks.source_loads.load(Ordering::Relaxed), 3);
        }
    }

    /// A task logged its time in the queue at every start, and one that waits
    /// for its original starts at least twice: the owner's trace had 1526
    /// render_queue events for 1142 tasks.
    #[test]
    #[ignore = "gpu originals"]
    fn a_patch_that_waits_for_its_original_logs_its_queue_time_once() {
        let root = foveonic::test_originals();
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let patch = |name: &str| {
            let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
            settings.parameters.preview_region = Some([600, 600, 800, 800]);
            super::PreviewRequest {
                detail: true,
                framing_preview: false,
                calibration: None,
                rendition: Default::default(),
                id: RequestId(1),
                path: root.join(name),
                settings,
                preview_scale: Scale::NATIVE,
                output: "final".into(),
                comparison: false,
            }
        };
        worker.plan_images(vec![
            (patch("blue-parking-sign.x3f"), false),
            (patch("merrill-hazy-coast.x3f"), false),
        ]);
        let mut delivered = Vec::new();
        while delivered.len() < 2 {
            let reply = receive(&worker);
            reply.result.unwrap_rendered();
            delivered.push(reply.stamp);
        }
        assert_eq!(
            worker.checks.deferred.0.lock().unwrap().len(),
            2,
            "both waited for their originals and started again"
        );
        let logs = worker.checks.queue_logs.lock().unwrap();
        for stamp in &delivered {
            assert_eq!(logs.iter().filter(|logged| *logged == stamp).count(), 1);
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn shared_source_consumption_resumes_current_before_and_pick() {
        use crate::editor::Rendition;
        use std::sync::atomic::Ordering;
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
        let request = |revision, rendition, quality| super::PreviewRequest {
            detail: false,
            path: path.clone(),
            id: RequestId(revision),
            rendition,
            settings: settings.clone(),
            framing_preview: false,
            calibration: None,
            preview_scale: quality,
            output: "final".into(),
            comparison: false,
        };
        worker.submit(request(1, Rendition::Current, Scale::new(8).unwrap()));
        assert!(receive(&worker).result.rendered().is_some());
        worker.checks.deferred.0.lock().unwrap().clear();
        let hold = worker.hold_source(path.clone());
        worker.submit(request(2, Rendition::Current, Scale::NATIVE));
        hold.reached
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap();
        worker.submit(request(3, Rendition::Camera, Scale::NATIVE));
        let (lock, wake) = &worker.checks.deferred;
        let (deferred, timeout) = wake
            .wait_timeout_while(
                lock.lock().unwrap(),
                std::time::Duration::from_secs(20),
                |tasks| tasks.len() < 2,
            )
            .unwrap();
        assert!(
            !timeout.timed_out(),
            "both renditions must defer before releasing the load: {deferred:?}"
        );
        drop(deferred);
        worker.pick_color(
            super::ColorPickRequest {
                tool: super::ColorPickTool::Basic,
                token: 1,
                path: path.clone(),
                recipe: settings.recipe,
                uv: [0.5, 0.5],
            },
            RequestId(3),
            None,
        );
        drop(hold);
        let mut rendered = Vec::new();
        let mut picked = false;
        while rendered.len() < 2 || !picked {
            match worker
                .replies
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap()
            {
                super::Update::Image(reply) => {
                    let frame = reply.result.unwrap_rendered();
                    assert_eq!(
                        frame.artifact.settings.parameters.working_scale,
                        foveonic::render::Scale::NATIVE
                    );
                    assert!(!rendered.contains(&reply.request.rendition));
                    rendered.push(reply.request.rendition);
                }
                super::Update::ColorPick { reply, .. } => {
                    assert!(reply.sample.is_ok());
                    picked = true;
                }
                _ => {}
            }
        }
        assert!(rendered.contains(&Rendition::Current));
        assert!(rendered.contains(&Rendition::Camera));
        assert!(!worker.busy());
        assert_eq!(
            worker.checks.source_loads.load(Ordering::Relaxed),
            2,
            "initial Thumb and the single shared native acquisition must suffice"
        );
    }

    #[test]
    #[ignore = "gpu originals"]
    fn speculative_whole_yields_to_new_foreground_then_completes() {
        use crate::editor::Rendition;
        use std::time::Duration;
        use web_time::Instant;
        let root = foveonic::test_originals();
        let paths = [
            root.join("blue-parking-sign.x3f"),
            root.join("merrill-hazy-coast.x3f"),
        ];
        let worker = TestWorker::new(foveonic::render::Engine::new().unwrap(), Default::default());
        let (reached, waiting) = crate::channels::bounded(1);
        let (release, resume) = crate::channels::bounded(1);
        *worker.checks.speculative_hold.lock().unwrap() = Some((reached, resume));
        let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
        settings.parameters.preview_region = Some([100, 100, 512, 512]);
        let first = super::PreviewRequest {
            detail: true,
            framing_preview: false,
            calibration: None,
            rendition: Rendition::Current,
            id: RequestId(1),
            path: paths[0].clone(),
            settings,
            preview_scale: Scale::NATIVE,
            output: "final".into(),
            comparison: false,
        };
        let mut whole = first.clone();
        whole.id = RequestId(2);
        whole.detail = false;
        whole.settings.parameters.preview_region = None;
        worker.plan_images(vec![(first.clone(), false), (whole.clone(), true)]);
        let regional = receive(&worker);
        assert_eq!(regional.request.id, RequestId(1));
        assert!(regional
            .result
            .unwrap_rendered()
            .artifact
            .settings
            .parameters
            .preview_region
            .is_some());
        waiting.recv_timeout(Duration::from_secs(30)).unwrap();
        let mut foreground = whole.clone();
        foreground.path = paths[1].clone();
        foreground.id = RequestId(3);
        foreground.preview_scale = Scale::new(8).unwrap();
        worker.submit(foreground);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !worker
            .render
            .pending
            .0
            .lock()
            .unwrap()
            .plan
            .tasks
            .iter()
            .any(|task| task.stamp.request_id == RequestId(3))
        {
            assert!(Instant::now() < deadline, "foreground was not published");
            foveonic::platform::thread::yield_now();
        }
        release.send(()).unwrap();
        let ready = receive(&worker);
        assert_eq!(
            ready.request.id,
            RequestId(3),
            "foreground must arrive before the continuation"
        );
        assert!(ready.result.rendered().is_some());
        let completed = receive(&worker);
        assert_eq!(
            completed.request.id,
            RequestId(2),
            "yield must preserve the continuation"
        );
        let image = completed.result.unwrap_rendered();
        assert!(image.artifact.settings.parameters.preview_region.is_none());
        assert_eq!(worker.checks.yielded.0.lock().unwrap().len(), 1);
    }

    /// Only the photos the view shows are decoded, once each, and opening them
    /// writes their cache entries, with no decoded copy kept on disk. Nothing
    /// reads the other photos ahead.
    #[test]
    #[ignore = "gpu originals"]
    fn browsing_and_selection_changes_decode_only_displayed_photos() {
        let root = foveonic::test_originals();
        let folder = tempfile::tempdir().unwrap();
        let paths: Vec<_> = ["blue-parking-sign.x3f", "merrill-hazy-coast.x3f"]
            .iter()
            .cycle()
            .take(4)
            .enumerate()
            .map(|(index, name)| {
                let path = folder.path().join(format!("{index}.x3f"));
                std::fs::copy(root.join(name), &path).unwrap();
                path
            })
            .collect();
        foveonic::source::watch_decodes(&paths);
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        worker
            .cache
            .configure(foveonic::disk_cache::Settings::default());
        let request = |revision: u64, path: &std::path::Path, exposure: f32| {
            let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
            settings.recipe.exposure = exposure;
            super::PreviewRequest {
                detail: false,
                framing_preview: false,
                calibration: None,
                rendition: Default::default(),
                id: RequestId(revision),
                path: path.to_owned(),
                settings,
                preview_scale: Scale::new(8).unwrap(),
                output: "final".into(),
                comparison: false,
            }
        };
        let show = |revision, path: &std::path::Path, exposure| {
            worker.show(vec![request(revision, path, exposure)], &[]);
            loop {
                let reply = receive(&worker);
                if reply.request.id == RequestId(revision) {
                    assert!(reply.result.rendered().is_some());
                    break;
                }
            }
        };
        show(1, &paths[0], 0.);
        // An edit of the shown photo reuses its working photo.
        show(2, &paths[0], 0.5);
        show(3, &paths[1], 0.);
        let deadline = web_time::Instant::now() + std::time::Duration::from_secs(60);
        while !paths[..2]
            .iter()
            .all(|path| worker.cache.selection(path).is_some())
        {
            assert!(
                web_time::Instant::now() < deadline,
                "opening did not write the shown photos' entries"
            );
            foveonic::platform::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(paths[2..]
            .iter()
            .all(|path| worker.cache.selection(path).is_none()));
        let decodes: Vec<_> = paths.iter().map(|p| foveonic::source::decodes(p)).collect();
        assert_eq!(
            decodes,
            [1, 1, 0, 0].map(Some),
            "only the shown photos decode, once each"
        );
        let stored: Vec<_> = std::fs::read_dir(worker.cache.directory())
            .unwrap()
            .flatten()
            .filter_map(|entry| entry.path().extension().map(|e| e.to_owned()))
            .collect();
        assert!(
            stored.iter().all(|extension| extension != "decode"),
            "no decoded samples are stored"
        );
    }

    #[test]
    #[ignore = "gpu originals"]
    fn latest_multi_edit_batch_delivers_every_target_at_thumb() {
        let root = foveonic::test_originals();
        let paths = [
            root.join("blue-parking-sign.x3f"),
            root.join("merrill-hazy-coast.x3f"),
        ];
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let requests = |revision: u64| {
            paths
                .iter()
                .enumerate()
                .map(|(index, path)| {
                    let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
                    settings.recipe.exposure = revision as f32 * 0.03 + index as f32 * 0.2;
                    if index == 0 {
                        settings.recipe.dehaze.shadow = None;
                        settings.recipe.dehaze.amount = 0.;
                    }
                    super::PreviewRequest {
                        detail: false,
                        framing_preview: false,
                        calibration: None,
                        rendition: Default::default(),
                        id: RequestId(revision),
                        path: path.clone(),
                        settings,
                        preview_scale: Scale::new(8).unwrap(),
                        output: "final".into(),
                        comparison: false,
                    }
                })
                .collect()
        };
        worker.show(requests(1), &[]);
        for _ in 0..paths.len() {
            assert!(receive(&worker).result.rendered().is_some());
        }
        for revision in 2..=12 {
            worker.show(requests(revision), &[]);
        }
        let mut delivered = std::collections::BTreeSet::new();
        while delivered.len() < paths.len() {
            let reply = receive(&worker);
            if reply.request.id != RequestId(12) {
                continue;
            }
            let index = paths
                .iter()
                .position(|path| *path == reply.request.path)
                .unwrap();
            let settings = &reply.request.settings;
            let frame = reply.result.unwrap_rendered();
            assert!(worker.is_settled_and_admitted(&frame));
            assert!(
                foveonic::render::editing_defaults(&settings.recipe, &frame.artifact.metadata)
                    .unwrap()
                    .detail
                    .sharpening
                    .camera_amount
                    .is_some()
            );
            if index == 0 {
                assert!(frame.artifact.dehaze_estimate.is_some());
            }
            assert_eq!(
                frame.artifact.settings.parameters.working_scale.divisor(),
                8
            );
            assert!(
                (frame.request.settings.recipe.exposure - (12. * 0.03 + index as f32 * 0.2)).abs()
                    < 1e-6
            );
            assert!(delivered.insert(reply.request.path.clone()));
        }
    }

    /// The editor waits for these values, so a recipe that cannot render must
    /// still bring them, or its controls stay disabled and it cannot be
    /// repaired. At Speed the recipe fails while the reduced photo is prepared,
    /// which is the case issue 8 left without values.
    #[test]
    #[ignore = "gpu originals"]
    fn a_failed_current_render_still_brings_the_editing_values() {
        let path = foveonic::test_originals().join("sd-quattro.x3f");
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        for (revision, preview_scale) in [(1, Scale::NATIVE), (2, Scale::new(4).unwrap())] {
            let mut request = whole_image(&path, revision);
            request.preview_scale = preview_scale;
            request.settings.recipe.color_mode = "Unavailable".into();
            worker.submit(request);
            let (reply, metadata) = receive_with_metadata(&worker);
            assert!(reply.result.failed(), "{preview_scale:?}");
            assert!(
                foveonic::render::editing_defaults(&reply.request.settings.recipe, &metadata)
                    .is_ok(),
                "{preview_scale:?}"
            );
        }
    }

    /// Issue 8: a Quattro shot in monochrome, switched to Color with As Shot
    /// choices, renders in the editor at Speed and Quality.
    #[test]
    #[ignore = "gpu originals"]
    fn a_monochrome_capture_renders_in_color_with_as_shot_choices() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sd-quattro-monochrome.x3f");
        std::fs::copy(foveonic::test_originals().join("sd-quattro.x3f"), &path).unwrap();
        foveonic::source::read_as_monochrome_captures(std::slice::from_ref(&path));
        let record = foveonic::render::read_summary(&path).unwrap();
        let worker = TestWorker::new(
            foveonic::render::Engine::new().unwrap(),
            eframe::egui::Context::default(),
        );
        let mut revision = 0;
        for rendering in [
            foveonic::render::Rendering::Monochrome,
            foveonic::render::Rendering::Color,
        ] {
            for preview_scale in [Scale::new(4).unwrap(), Scale::NATIVE] {
                revision += 1;
                let mut request = whole_image(&path, revision);
                request.preview_scale = preview_scale;
                request.settings = foveonic::render::camera_settings(&record, None)
                    .unwrap()
                    .into_request();
                request.settings.recipe.rendering = rendering;
                worker.submit(request);
                let (reply, metadata) = receive_with_metadata(&worker);
                assert!(foveonic::render::editing_defaults(
                    &reply.request.settings.recipe,
                    &metadata
                )
                .is_ok());
                if let super::RenderOutcome::Failed(error) = reply.result {
                    panic!("{rendering:?} at {preview_scale:?}: {error}");
                }
            }
        }
    }

    /// Two photographs from each camera family.
    const FAMILY_FIXTURES: [&str; 8] = [
        "sd9",
        "sd14",
        "blue-parking-sign",
        "merrill-hazy-coast",
        "dp0-quattro",
        "sd-quattro",
        "sd-quattro-h",
        "dp2-quattro",
    ];

    fn captured_pixels(worker: &TestWorker, frame: &super::RenderResult) -> Vec<u8> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pixels.f32");
        worker
            .capture_image(frame.artifact.content.clone(), path.clone())
            .recv_timeout(std::time::Duration::from_secs(60))
            .unwrap()
            .unwrap();
        std::fs::read(path).unwrap()
    }

    /// Render warm reduced edits and native regions for every family at one width
    /// cap and processing quality.
    fn family_renders(
        width: usize,
        quality: ProcessingQuality,
    ) -> (std::collections::BTreeMap<(String, bool), Vec<u8>>, u64) {
        use std::sync::atomic::Ordering;
        let root = foveonic::test_originals();
        let worker = TestWorker::new(foveonic::render::Engine::new().unwrap(), Default::default());
        worker.set_memory_preference(Some(8 * 1024 * 1024 * 1024), Default::default());
        worker.set_width_cap(width);
        let request = |name: &str, revision: u64, detail: bool| {
            let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
            settings.parameters.processing_quality = quality;
            settings.recipe.exposure = revision as f32 * 0.1;
            if detail {
                settings.parameters.preview_region = Some([256, 256, 768, 768]);
            }
            super::PreviewRequest {
                detail,
                framing_preview: false,
                calibration: None,
                rendition: Default::default(),
                id: RequestId(revision),
                path: root.join(format!("{name}.x3f")),
                settings,
                preview_scale: if detail {
                    Scale::NATIVE
                } else {
                    Scale::new(8).unwrap()
                },
                output: "final".into(),
                comparison: false,
            }
        };
        let mut pixels = std::collections::BTreeMap::new();
        for detail in [false, true] {
            for revision in [1, 2] {
                let requests: Vec<_> = FAMILY_FIXTURES
                    .iter()
                    .map(|name| request(name, revision + u64::from(detail) * 10, detail))
                    .collect();
                worker.show(requests.clone(), &[]);
                let mut frames = Vec::new();
                while frames.len() < requests.len() {
                    let reply = receive(&worker);
                    if requests
                        .iter()
                        .any(|request| request.id == reply.request.id)
                    {
                        frames.push(reply.result.unwrap_rendered());
                    }
                }
                // Captures run while the worker is idle, after every reply is received.
                if revision == 2 {
                    for frame in frames {
                        let name = frame
                            .request
                            .path
                            .file_stem()
                            .unwrap()
                            .to_string_lossy()
                            .into_owned();
                        pixels.insert((name, detail), captured_pixels(&worker, &frame));
                    }
                }
            }
        }
        (pixels, worker.checks.widest.load(Ordering::Relaxed))
    }

    /// Median milliseconds to deliver an exposure edit to every photograph in the
    /// group, and the widest admitted set, at one width cap. A warm edit reuses the
    /// group's earlier work. A fresh one renders after that work was cleared, as
    /// when the group is first opened.
    fn group_latency(width: usize, detail: bool, fresh: bool) -> (f64, u64) {
        use std::sync::atomic::Ordering;
        const TRIALS: u64 = 7;
        let root = foveonic::test_originals();
        let worker = TestWorker::new(foveonic::render::Engine::new().unwrap(), Default::default());
        worker.set_memory_preference(Some(8 * 1024 * 1024 * 1024), Default::default());
        worker.set_width_cap(width);
        let requests = |revision: u64| -> Vec<super::PreviewRequest> {
            FAMILY_FIXTURES
                .iter()
                .map(|name| {
                    let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
                    settings.parameters.processing_quality = ProcessingQuality::Speed;
                    settings.recipe.exposure = revision as f32 * 0.05;
                    if detail {
                        settings.parameters.preview_region = Some([256, 256, 768, 768]);
                    }
                    super::PreviewRequest {
                        detail,
                        framing_preview: false,
                        calibration: None,
                        rendition: Default::default(),
                        id: RequestId(revision),
                        path: root.join(format!("{name}.x3f")),
                        settings,
                        preview_scale: if detail {
                            Scale::NATIVE
                        } else {
                            Scale::new(8).unwrap()
                        },
                        output: "final".into(),
                        comparison: false,
                    }
                })
                .collect()
        };
        let deliver = |revision: u64| {
            if fresh {
                worker.clear();
            }
            let started = web_time::Instant::now();
            worker.show(requests(revision), &[]);
            let mut delivered = 0;
            while delivered < FAMILY_FIXTURES.len() {
                let reply = receive(&worker);
                if reply.request.id == RequestId(revision) {
                    reply.result.unwrap_rendered();
                    delivered += 1;
                }
            }
            started.elapsed().as_secs_f64() * 1000.
        };
        deliver(1);
        deliver(2);
        let mut trials: Vec<f64> = (0..TRIALS).map(|trial| deliver(3 + trial)).collect();
        trials.sort_by(f64::total_cmp);
        (
            trials[trials.len() / 2],
            worker.checks.widest.load(Ordering::Relaxed),
        )
    }

    /// Prints one line per work kind, view and width cap. `FOVEONIC_GROUP_WIDTHS`
    /// limits the family, so a caller can sample one cap's peak memory per process.
    #[test]
    #[ignore = "excluded: timing, not correctness; needs a GPU, an uncontended host and FOVEONIC_FIXTURE_DIR with every camera family"]
    fn group_latency_by_width() {
        let widths: Vec<usize> = std::env::var("FOVEONIC_GROUP_WIDTHS")
            .map(|widths| widths.split(',').map(|w| w.parse().unwrap()).collect())
            .unwrap_or_else(|_| vec![1, 2, 4, 8]);
        for fresh in [false, true] {
            for detail in [false, true] {
                for &width in &widths {
                    let (median, widest) = group_latency(width, detail, fresh);
                    println!(
                        "{}",
                        serde_json::json!({"work": if fresh {"fresh"} else {"warm"},
                            "view": if detail {"native_region"} else {"reduced"},
                            "width_cap": width, "widest": widest, "median_ms": median})
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn every_family_renders_identically_at_every_width() {
        for quality in [ProcessingQuality::Quality, ProcessingQuality::Speed] {
            let (serial, widest) = family_renders(1, quality);
            assert_eq!(widest, 1);
            for width in [2, 4, 8] {
                let (wide, widest) = family_renders(width, quality);
                assert!(widest > 1, "width {width} never ran jobs together");
                assert!(widest <= width as u64);
                assert_eq!(wide.len(), serial.len());
                for (key, pixels) in &serial {
                    assert!(
                        wide[key] == *pixels,
                        "{key:?} differs at width {width} in {quality:?}"
                    );
                }
            }
        }
    }

    fn merrill_request(
        revision: u64,
        settings: foveonic::render::RenderRequest,
    ) -> super::PreviewRequest {
        let root = foveonic::test_originals();
        super::PreviewRequest {
            detail: false,
            framing_preview: false,
            calibration: None,
            rendition: crate::editor::Rendition::Current,
            id: RequestId(revision),
            path: root.join("blue-parking-sign.x3f"),
            settings,
            preview_scale: Scale::new(8).unwrap(),
            output: "final".into(),
            comparison: false,
        }
    }

    fn last_recipe_dispatches(worker: &TestWorker) -> u64 {
        worker.checks.recipes.lock().unwrap().last().unwrap().1
    }

    /// Fit the target to what is retained now, so any further work is under pressure.
    fn tighten_target(worker: &TestWorker) {
        let retained = worker.memory_status().resources.total_bytes;
        worker.set_memory_preference(Some(retained), Default::default());
    }

    #[test]
    #[ignore = "gpu originals"]
    fn speculative_whole_image_waits_for_free_memory_and_keeps_the_edited_region_warm() {
        use std::sync::atomic::Ordering;
        let worker = TestWorker::new(foveonic::render::Engine::new().unwrap(), Default::default());
        worker.set_memory_preference(Some(4 * 1024 * 1024 * 1024), Default::default());
        let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
        settings.parameters.preview_region = Some([100, 100, 612, 612]);
        let refine = |revision: u64, settings: &foveonic::render::RenderRequest| {
            let mut first = merrill_request(revision, settings.clone());
            first.detail = true;
            first.preview_scale = Scale::NATIVE;
            // Without background completion only the patch is in use.
            worker.plan_images(vec![(first, false)]);
            let reply = receive(&worker);
            assert_eq!(reply.request.id, RequestId(revision));
            reply.result.unwrap_rendered();
        };
        refine(1, &settings);
        settings.recipe.exposure = 0.25;
        refine(3, &settings);
        let warm = last_recipe_dispatches(&worker);
        let loads = worker.checks.source_loads.load(Ordering::Relaxed);

        // The whole image needs more than the free memory, so it must not run.
        tighten_target(&worker);
        settings.recipe.exposure = 0.5;
        let mut first = merrill_request(5, settings.clone());
        first.detail = true;
        first.preview_scale = Scale::NATIVE;
        let mut whole = first.clone();
        whole.id = RequestId(4);
        whole.detail = false;
        whole.settings.parameters.preview_region = None;
        worker.plan_images(vec![(first, false), (whole, true)]);
        loop {
            let reply = receive(&worker);
            assert_ne!(
                reply.request.id.0, 4,
                "speculative work ran without free memory"
            );
            if reply.request.id == RequestId(5) {
                reply.result.unwrap_rendered();
                break;
            }
        }
        assert_eq!(worker.checks.source_loads.load(Ordering::Relaxed), loads);
        assert_eq!(
            last_recipe_dispatches(&worker),
            warm,
            "speculative work must not cost the edited region its restart inputs"
        );
    }

    #[test]
    #[ignore = "gpu originals"]
    fn before_render_keeps_the_current_edit_warm() {
        use std::sync::atomic::Ordering;
        let worker = TestWorker::new(foveonic::render::Engine::new().unwrap(), Default::default());
        worker.set_memory_preference(Some(4 * 1024 * 1024 * 1024), Default::default());
        let camera = foveonic::render::RenderRequest::new("Sunlight", "Standard");
        let mut current = camera.clone();
        let render = |request: super::PreviewRequest| {
            let revision = request.id;
            worker.submit(request);
            let reply = receive(&worker);
            assert_eq!(reply.request.id, revision);
            reply.result.unwrap_rendered();
        };
        render(merrill_request(1, current.clone()));
        current.recipe.exposure = 0.25;
        render(merrill_request(2, current.clone()));
        let warm = last_recipe_dispatches(&worker);
        let loads = worker.checks.source_loads.load(Ordering::Relaxed);

        tighten_target(&worker);
        let mut before = merrill_request(3, camera);
        before.rendition = crate::editor::Rendition::Camera;
        render(before);

        current.recipe.exposure = 0.5;
        render(merrill_request(4, current));
        assert_eq!(worker.checks.source_loads.load(Ordering::Relaxed), loads);
        assert_eq!(
            last_recipe_dispatches(&worker),
            warm,
            "a Before render must not cost the current edit its restart inputs"
        );
    }
}

#[cfg(test)]
mod color_pick_tests {
    use super::tests::TestWorker;
    use super::*;
    use crate::rendering::request::RequestId;
    #[test]
    #[ignore = "gpu originals"]
    fn original_color_pick_reuses_loaded_photo_and_keeps_creative_hsl_out_of_the_guide() {
        let path = foveonic::test_originals().join("blue-parking-sign.x3f");
        let source = foveonic::source::Source::open(&path).unwrap();
        let family = foveonic::render::family_of(&source.metadata).unwrap();
        let mut recipe = family
            .editing_defaults(&source.metadata.record, foveonic::render::Rendering::Color)
            .unwrap();
        let worker = TestWorker::new(Engine::new().unwrap(), egui::Context::default());
        let preview = |id, preview_scale| {
            worker.submit(PreviewRequest {
                detail: false,
                framing_preview: false,
                calibration: None,
                rendition: Default::default(),
                id,
                path: path.clone(),
                settings: recipe.clone().into_request(),
                preview_scale,
                output: "final".into(),
                comparison: false,
            });
            let reply = super::tests::receive(&worker);
            assert_eq!(reply.request.id, id);
            let frame = reply.result.unwrap_rendered();
            assert_eq!(
                frame.artifact.settings.parameters.working_scale,
                preview_scale
            );
        };
        let pick = |id, token, recipe: &foveonic::render::Recipe| {
            let began = web_time::Instant::now();
            worker.pick_color(
                ColorPickRequest {
                    tool: ColorPickTool::Basic,
                    token,
                    path: path.clone(),
                    recipe: recipe.clone(),
                    uv: [0.5, 0.5],
                },
                id,
                None,
            );
            let reply = loop {
                if let Update::ColorPick { reply, .. } = worker
                    .replies
                    .recv_timeout(std::time::Duration::from_secs(30))
                    .unwrap()
                {
                    break reply;
                }
            };
            assert_eq!(reply.token, token);
            assert_eq!(reply.path, path);
            eprintln!(
                "color pick {token}: {:.1} ms",
                began.elapsed().as_secs_f64() * 1000.
            );
            let weights = reply
                .sample
                .unwrap_or_else(|error| panic!("pick {token}: {error}"))
                .weights;
            assert!(
                (weights.iter().sum::<f32>() - 1.).abs() < 1e-5,
                "{weights:?}"
            );
            weights
        };

        preview(RequestId(1), Scale::new(2).unwrap());
        let expected = pick(RequestId(1), 1, &recipe);
        preview(RequestId(2), Scale::NATIVE);
        assert_eq!(pick(RequestId(2), 2, &recipe), expected);

        recipe.photographic.color_editor.master.hue = 0.8;
        recipe.photographic.color_editor.master.lightness = 0.7;
        assert_eq!(pick(RequestId(2), 3, &recipe), expected);
        recipe.white_balance.clear();
        recipe.color_mode.clear();
        pick(RequestId(2), 4, &recipe);
        recipe.rendering = foveonic::render::Rendering::Monochrome;
        pick(RequestId(2), 5, &recipe);
    }
}
