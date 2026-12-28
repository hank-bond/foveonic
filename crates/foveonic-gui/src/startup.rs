//! Presents a responsive loading window while one worker prepares the photographic application, and fails a test launch that is not ready in time.

use crate::{diagnostics, display, preferences, timing, widgets, App};
#[cfg(not(browser))]
use eframe::wgpu;
use eframe::{egui, egui_wgpu};
use foveonic::diagnostics as trace;
use foveonic::platform::sync::{mpsc, Condvar, Mutex};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use web_time::Instant;

#[cfg(test)]
#[path = "startup_test.rs"]
mod tests;

#[cfg(not(browser))]
pub const WINDOW_SIZE: egui::Vec2 = egui::vec2(560., 200.);

/// Warm launches on the test hosts reached the workspace within 1.7 s. A test
/// launch still not ready after this is usually waiting for something that is
/// not coming, such as frames from a compositor that has stopped asking for
/// them, so it fails rather than waits. A slower host sets its own limit.
#[cfg(not(browser))]
const READY_LIMIT: Duration = Duration::from_secs(15);
/// A test host's own limit in whole seconds, which the coordinator sets from
/// the host's registry entry.
#[cfg(not(browser))]
const LIMIT_VARIABLE: &str = "FOVEONIC_STARTUP_LIMIT_SECONDS";

/// The limit `value` of [`LIMIT_VARIABLE`] names, or [`READY_LIMIT`] when it
/// names none.
#[cfg(not(browser))]
fn ready_limit(value: Option<&std::ffi::OsStr>) -> Duration {
    value
        .and_then(|value| value.to_str()?.parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map_or(READY_LIMIT, Duration::from_secs)
}

// Eframe 0.32 writes this opaque value before App::save. Preserve it while the
// loading window is visible so its temporary geometry cannot replace the workspace.
const WINDOW_STORAGE_KEY: &str = "window";
struct Window {
    workspace: egui::ViewportBuilder,
    saved: String,
    positioned: bool,
    workspace_position: Option<egui::Pos2>,
    resizing_from: Option<egui::Vec2>,
}
impl Window {
    fn new(workspace: egui::ViewportBuilder, storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            workspace,
            // Storage has no removal API. An empty value reloads as no settings.
            saved: storage
                .and_then(|storage| storage.get_string(WINDOW_STORAGE_KEY))
                .unwrap_or_default(),
            positioned: false,
            workspace_position: None,
            resizing_from: None,
        }
    }
    /// A window that opens on a requested monitor fills it instead of being
    /// centered on the active one.
    #[cfg(not(browser))]
    fn open_on_requested(&mut self, frame: &eframe::Frame) {
        if self.positioned || crate::host::monitor::requested().is_none() {
            return;
        }
        self.positioned = true;
        if let Err(error) = crate::host::monitor::open_on_requested(frame) {
            refuse(&error);
        }
    }
    fn place(&mut self, context: &egui::Context) {
        if std::mem::replace(&mut self.positioned, true) {
            return;
        }
        if let Some(command) = egui::ViewportCommand::center_on_screen(context) {
            if self.workspace.position.is_some() {
                // Snapshot the actual outer position. The builder contains an
                // inner position on macOS and cannot be replayed as an outer one.
                self.workspace_position =
                    context.input(|input| input.viewport().outer_rect.map(|rect| rect.min));
            }
            context.send_viewport_cmd(command);
        }
    }
    fn commands(&self) -> Vec<egui::ViewportCommand> {
        use egui::ViewportCommand as Command;
        let mut commands = vec![
            Command::Resizable(self.workspace.resizable.unwrap_or(true)),
            // On Wayland, winit's `set_resizable(false)` stores the compact size
            // as the maximum and `set_resizable(true)` re-applies it. A larger
            // minimum is then a fatal protocol error, so clear the maximum first.
            Command::MaxInnerSize(
                self.workspace
                    .max_inner_size
                    .unwrap_or(egui::Vec2::INFINITY),
            ),
            Command::MinInnerSize(self.workspace.min_inner_size.unwrap_or_default()),
            Command::InnerSize(
                self.workspace
                    .inner_size
                    .unwrap_or(egui::vec2(1440., 1000.)),
            ),
        ];
        if let Some(position) = self.workspace_position {
            commands.push(Command::OuterPosition(position));
        }
        // The compact window is created neither maximized nor fullscreen.
        // Unsetting either mode anyway makes KWin answer with the compact size,
        // which replaces the workspace size requested above.
        if self.workspace.maximized == Some(true) {
            commands.push(Command::Maximized(true));
        }
        if self.workspace.fullscreen == Some(true) {
            commands.push(Command::Fullscreen(true));
        }
        commands
    }
    fn restore(&mut self, context: &egui::Context) {
        // A window on a requested monitor keeps filling it.
        if crate::host::monitor::requested().is_some() {
            return;
        }
        self.resizing_from =
            context.input(|input| input.viewport().inner_rect.map(|rect| rect.size()));
        if self.workspace.position.is_none() {
            // On first launch, expand around the loading window's center rather
            // than keeping its small-window origin and extending offscreen.
            self.workspace_position = context.input(|input| {
                let viewport = input.viewport();
                Some(
                    viewport.outer_rect?.min
                        + (viewport.inner_rect?.size() - self.workspace.inner_size?) / 2.,
                )
            });
        }
        self.fit(context, |outer| {
            work_area(context.pixels_per_point(), outer)
        });
        for command in self.commands() {
            context.send_viewport_cmd(command);
        }
    }
    /// Keep the workspace inside the monitor area that the taskbar leaves free.
    /// Eframe and winit place windows against the whole monitor.
    fn fit(
        &mut self,
        context: &egui::Context,
        work_area: impl FnOnce(egui::Rect) -> Option<egui::Rect>,
    ) {
        let frame = context.input(|input| {
            let viewport = input.viewport();
            Some(viewport.outer_rect?.size() - viewport.inner_rect?.size())
        });
        let (Some(frame), Some(position), Some(inner_size)) =
            (frame, self.workspace_position, self.workspace.inner_size)
        else {
            return;
        };
        let outer = egui::Rect::from_min_size(position, inner_size + frame);
        let Some(area) = work_area(outer) else {
            return;
        };
        let fitted = fit_within(outer, area);
        self.workspace_position = Some(fitted.min);
        self.workspace.inner_size = Some(fitted.size() - frame);
        // On a screen smaller than the minimum window, the free area wins so the
        // whole window stays clear of the taskbar.
        if let Some(minimum) = self.workspace.min_inner_size {
            self.workspace.min_inner_size = Some(minimum.min(area.size() - frame));
        }
    }
    fn observe_size(&mut self, size: Option<egui::Vec2>) {
        if size.is_some() && size != self.resizing_from {
            self.resizing_from = None;
        }
    }
    fn preserve(&self, storage: &mut dyn eframe::Storage) {
        storage.set_string(WINDOW_STORAGE_KEY, self.saved.clone());
    }
}

/// Shrink a window that is larger than the area, then move it inside.
/// Fractional scales leave `area.max - size` a rounding error from `area.min`,
/// so the top-left wins rather than clamping between crossed bounds.
fn fit_within(window: egui::Rect, area: egui::Rect) -> egui::Rect {
    let size = window.size().min(area.size());
    let min = window.min.min(area.max - size).max(area.min);
    egui::Rect::from_min_size(min, size)
}

/// The free area, in points, of the monitor nearest to a window rectangle.
/// Tests supply their own area so results do not depend on the test machine's monitor.
#[cfg(all(windows, not(test)))]
fn work_area(pixels_per_point: f32, window: egui::Rect) -> Option<egui::Rect> {
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    };
    let pixels = |points: f32| (points * pixels_per_point).round() as i32;
    let window = RECT {
        left: pixels(window.left()),
        top: pixels(window.top()),
        right: pixels(window.right()),
        bottom: pixels(window.bottom()),
    };
    let empty = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: empty,
        rcWork: empty,
        dwFlags: 0,
    };
    // SAFETY: both pointers refer to live locals, and `cbSize` states the
    // size of the structure the call fills.
    let found = unsafe {
        GetMonitorInfoW(
            MonitorFromRect(&window, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
    };
    let points = |pixels: i32| pixels as f32 / pixels_per_point;
    let work = monitor.rcWork;
    (found != 0).then(|| {
        egui::Rect::from_min_max(
            egui::pos2(points(work.left), points(work.top)),
            egui::pos2(points(work.right), points(work.bottom)),
        )
    })
}

/// Placement on other platforms is unchanged.
#[cfg(any(not(windows), test))]
fn work_area(_pixels_per_point: f32, _window: egui::Rect) -> Option<egui::Rect> {
    None
}

/// Ends a launch that cannot open on the monitor it names, rather than run
/// on another, such as a test on a monitor that a person is watching.
#[cfg(not(browser))]
fn refuse(error: &str) -> ! {
    let message = format!("Opening on the requested monitor: {error}");
    crate::support::startup_failure(&message);
    eprintln!("{message}");
    std::process::exit(MONITOR_REFUSED);
}

/// The exit status of a launch that [`refuse`] ends.
#[cfg(not(browser))]
const MONITOR_REFUSED: i32 = 3;

/// The native hook receives the already restored and monitor-clamped workspace.
#[cfg(not(browser))]
pub fn compact_window(workspace: egui::ViewportBuilder) -> egui::ViewportBuilder {
    workspace
        .with_inner_size(WINDOW_SIZE)
        .with_min_inner_size(WINDOW_SIZE)
        .with_fullscreen(false)
        .with_maximized(false)
        .with_resizable(false)
}

pub(crate) struct Inputs {
    pub context: egui::Context,
    pub render_state: egui_wgpu::RenderState,
    pub preferences: preferences::AppSettings,
    pub earlier: crate::migrations::Offer,
    pub display: display::Status,
    pub path: Option<PathBuf>,
    pub queue_order: display::QueueOrder,
    pub smoke: Option<crate::smoke::Smoke>,
}

#[derive(Clone, Copy, Default)]
struct Progress {
    completed: usize,
    total: usize,
}

/// Spawns the preparation thread. Only the work it runs moves to that thread,
/// so the launcher itself needs no `Send` bound.
type Launch<T> = Box<
    dyn FnOnce(
        Arc<Mutex<Progress>>,
        mpsc::SyncSender<Result<T, String>>,
        egui::Context,
    ) -> std::io::Result<()>,
>;
struct Preparation<T> {
    launch: Option<Launch<T>>,
    receiver: Option<mpsc::Receiver<Result<T, String>>>,
    progress: Arc<Mutex<Progress>>,
}
impl<T: foveonic::platform::MaybeSend + 'static> Preparation<T> {
    fn new(
        work: impl FnOnce(Arc<Mutex<Progress>>) -> Result<T, String>
            + foveonic::platform::MaybeSend
            + 'static,
    ) -> Self {
        Self {
            launch: Some(Box::new(move |progress, sender, context| {
                foveonic::platform::thread::Builder::new()
                    .name("graphics-startup".into())
                    .spawn(move || {
                        let result = work(progress);
                        let _ = sender.send(result);
                        context.request_repaint();
                    })
                    .map(drop)
            })),
            receiver: None,
            progress: Arc::default(),
        }
    }
    fn start_if_ready(
        &mut self,
        window_settled: bool,
        recorder_ready: bool,
        context: &egui::Context,
    ) -> Result<(), String> {
        if !window_settled || !recorder_ready {
            return Ok(());
        }
        let Some(launch) = self.launch.take() else {
            return Ok(());
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        launch(self.progress.clone(), sender, context.clone()).map_err(|error| {
            foveonic::support::report_error(
                "startup.spawn_preparation",
                &error,
                Default::default(),
            );
            format!("Cannot start graphics preparation: {error}")
        })?;
        self.receiver = Some(receiver);
        Ok(())
    }
    fn receive(&mut self) -> Option<Result<T, String>> {
        match self.receiver.as_ref()?.try_recv() {
            Ok(result) => {
                self.receiver = None;
                Some(result)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                foveonic::support::event(
                    foveonic::support::Level::Error,
                    "startup.worker_disconnected",
                    "Graphics preparation stopped unexpectedly",
                    serde_json::Value::Null,
                );
                self.receiver = None;
                Some(Err(
                    "Graphics engine preparation stopped unexpectedly.".into()
                ))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Readiness {
    Waiting,
    Ready,
    Ended,
}

struct Observation {
    name: &'static str,
    started: Instant,
    finished: Instant,
}
pub(crate) struct Observations {
    began: Instant,
    requested: bool,
    pending: Mutex<Vec<Observation>>,
    presented: AtomicBool,
    occluded: AtomicBool,
    readiness: Mutex<Readiness>,
    readiness_changed: Condvar,
    // Read only by the native host; the browser has no window or startup surface.
    #[cfg_attr(browser, allow(dead_code))]
    surface_problem: Mutex<Option<String>>,
    // Read only by the native host; the browser has no window or startup surface.
    #[cfg_attr(browser, allow(dead_code))]
    last_paint_stage: Mutex<Option<egui_wgpu::PaintStage>>,
    recording_paint: AtomicBool,
    paint_samples: Mutex<Vec<egui_wgpu::PaintTiming>>,
}
impl Observations {
    pub fn new(began: Instant) -> Arc<Self> {
        Arc::new(Self {
            began,
            requested: timing::requested_mode().is_some(),
            pending: Mutex::new(Vec::new()),
            presented: AtomicBool::new(false),
            occluded: AtomicBool::new(false),
            readiness: Mutex::new(Readiness::Waiting),
            readiness_changed: Condvar::new(),
            surface_problem: Mutex::new(None),
            last_paint_stage: Mutex::new(None),
            recording_paint: AtomicBool::new(false),
            paint_samples: Mutex::new(Vec::new()),
        })
    }
    pub(crate) fn start_paint_recording(&self) {
        self.paint_samples.lock().unwrap().clear();
        self.recording_paint.store(true, Ordering::Release);
    }
    pub(crate) fn drain_paint_timings(&self) -> Vec<egui_wgpu::PaintTiming> {
        if !self.recording_paint.load(Ordering::Acquire) {
            return Vec::new();
        }
        std::mem::take(&mut *self.paint_samples.lock().unwrap())
    }
    pub(crate) fn stop_paint_recording(&self) -> Vec<egui_wgpu::PaintTiming> {
        self.recording_paint.store(false, Ordering::Release);
        std::mem::take(&mut *self.paint_samples.lock().unwrap())
    }
    pub(super) fn record(&self, name: &'static str, started: Instant, finished: Instant) {
        if self.requested && !self.is_ready() {
            self.pending.lock().unwrap().push(Observation {
                name,
                started,
                finished,
            });
        }
    }
    #[cfg(not(browser))]
    pub fn setup(&self, value: egui_wgpu::SetupTiming) {
        let name = match value.stage {
            egui_wgpu::SetupStage::Instance => "startup.graphics_instance",
            egui_wgpu::SetupStage::AdapterEnumeration => "startup.adapter_enumeration",
            egui_wgpu::SetupStage::AdapterSelection => "startup.adapter_selection",
            egui_wgpu::SetupStage::Device => "startup.graphics_device",
            egui_wgpu::SetupStage::Renderer => "startup.ui_renderer",
            egui_wgpu::SetupStage::SurfaceCreation => "startup.surface_create",
            egui_wgpu::SetupStage::SurfaceConfiguration => "startup.surface_configure",
        };
        self.record(name, value.started, value.finished);
    }
    /// Called only when the surface gave no frame. Occluded means the window cannot be seen, for
    /// example behind the macOS lock screen, so startup has nothing to wait for.
    #[cfg(not(browser))]
    pub fn surface_status(&self, status: &wgpu::CurrentSurfaceTexture) {
        if matches!(status, wgpu::CurrentSurfaceTexture::Occluded) {
            self.occluded.store(true, Ordering::Release);
        }
        *self.surface_problem.lock().unwrap() = Some(format!("{status:?}"));
    }
    #[cfg(not(browser))]
    pub fn paint(&self, value: egui_wgpu::PaintTiming) {
        timing::paint_stage(value);
        if value.viewport == egui::ViewportId::ROOT {
            *self.last_paint_stage.lock().unwrap() = Some(value.stage);
        }
        if self.recording_paint.load(Ordering::Acquire) {
            self.paint_samples.lock().unwrap().push(value);
        }
        if matches!(value.stage, egui_wgpu::PaintStage::Present)
            && value.viewport == egui::ViewportId::ROOT
            && !self.presented.swap(true, Ordering::AcqRel)
        {
            self.record("startup.entry_to_first_present", self.began, value.finished);
            foveonic::support::event(
                foveonic::support::Level::Info,
                "startup.first_present",
                "First application window presented",
                serde_json::Value::Null,
            );
        }
    }
    fn is_ready(&self) -> bool {
        *self.readiness.lock().unwrap() == Readiness::Ready
    }
    fn settle(&self, readiness: Readiness) {
        let mut current = self.readiness.lock().unwrap();
        if *current == Readiness::Waiting {
            *current = readiness;
            self.readiness_changed.notify_all();
        }
    }
    fn mark_ready(&self) {
        self.settle(Readiness::Ready);
    }
    /// Ends the watch: startup failed and shows its error, or the process is leaving.
    fn end_watch(&self) {
        self.settle(Readiness::Ended);
    }
    /// Waits until `limit` after launch. Returns what startup had seen if it was still waiting.
    #[cfg(not(browser))]
    fn wait_ready(&self, limit: Duration) -> Option<serde_json::Value> {
        let readiness = self.readiness.lock().unwrap();
        let remaining = limit.saturating_sub(self.began.elapsed());
        let waiting = *self
            .readiness_changed
            .wait_timeout_while(readiness, remaining, |readiness| {
                *readiness == Readiness::Waiting
            })
            .unwrap()
            .0
            == Readiness::Waiting;
        waiting.then(|| {
            serde_json::json!({
                "elapsed_ms": self.began.elapsed().as_millis(),
                "first_present": self.presented.load(Ordering::Acquire),
                "occluded": self.occluded.load(Ordering::Acquire),
                "last_surface_problem": *self.surface_problem.lock().unwrap(),
                "last_paint_stage": self.last_paint_stage.lock().unwrap().map(|stage| format!("{stage:?}")),
            })
        })
    }
    fn flush(&self) {
        if !trace::enabled() {
            return;
        }
        for value in self.pending.lock().unwrap().drain(..) {
            trace::elapsed_interval(
                trace::Category::Ui,
                value.name,
                value.started,
                value.finished,
                |fields| {
                    fields.str("measurement", "host_elapsed");
                },
            );
        }
    }
}

/// Fails a test launch that is not ready within its [`ready_limit`] of process entry.
/// Nothing else ends a startup whose window never draws, and the waiting UI
/// thread cannot check. The watch ends when the returned guard drops.
#[cfg(not(browser))]
pub(crate) fn watch(observations: Arc<Observations>) -> Watch {
    let limit = ready_limit(std::env::var_os(LIMIT_VARIABLE).as_deref());
    watch_with(observations, limit, |seen| {
        crate::support::fail_and_exit(|| {
            foveonic::support::event(
                foveonic::support::Level::Error,
                "startup.timed_out",
                "The workspace was not ready in time",
                seen,
            );
        });
    })
}
#[cfg(not(browser))]
fn watch_with(
    observations: Arc<Observations>,
    limit: Duration,
    expire: impl FnOnce(serde_json::Value) + Send + 'static,
) -> Watch {
    let watched = observations.clone();
    let spawned = foveonic::platform::thread::Builder::new()
        .name("startup-watch".into())
        .spawn(move || {
            if let Some(seen) = watched.wait_ready(limit) {
                expire(seen);
            }
        });
    if let Err(error) = spawned {
        foveonic::support::report_error("startup.spawn_watch", &error, Default::default());
    }
    Watch(observations)
}
/// Ends the startup watch when native startup returns, for example while a
/// startup error is shown before exit.
#[must_use = "dropping the guard ends the watch"]
#[cfg(not(browser))]
pub(crate) struct Watch(Arc<Observations>);
#[cfg(not(browser))]
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.end_watch();
    }
}

/// Keeps one startup recording owned even when native framework setup fails.
pub(crate) struct Capture {
    controller: Option<diagnostics::Controller>,
    observations: Arc<Observations>,
}
impl Capture {
    pub fn new(observations: Arc<Observations>) -> Result<Self, String> {
        let mut controller = diagnostics::Controller::default();
        if let Some(mode) = timing::requested_mode() {
            controller.start(
                mode,
                serde_json::json!({"entry":"process_startup", "pre_main_included":false}),
            )?;
        }
        Ok(Self {
            controller: Some(controller),
            observations,
        })
    }
    fn controller(&mut self) -> &mut diagnostics::Controller {
        self.controller.as_mut().unwrap()
    }
    fn take(&mut self) -> diagnostics::Controller {
        self.controller.take().unwrap()
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(controller) = self
            .controller
            .as_mut()
            .filter(|controller| controller.save_on_exit_enabled())
        {
            controller.set_end_state(serde_json::json!({"startup":"closed_before_ready"}));
            let saved = controller.wait_for_start().and_then(|()| {
                self.observations.flush();
                controller.save_on_exit()
            });
            if let Err(error) = saved {
                eprintln!("Cannot save startup capture: {error}");
            }
        }
    }
}

pub(crate) struct Startup {
    preparation: Preparation<Box<App>>,
    app: Option<Box<App>>,
    error: Option<String>,
    display: display::Host,
    window: Window,
    icons: [egui::TextureHandle; 2],
    capture: Capture,
    observations: Arc<Observations>,
}
impl Startup {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        path: Option<PathBuf>,
        mut capture: Capture,
        observations: Arc<Observations>,
        workspace: egui::ViewportBuilder,
        queue_order: display::QueueOrder,
        final_pass: display::FinalPass,
        smoke: Option<crate::smoke::Smoke>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        observations.record(
            "startup.entry_to_app_creator",
            observations.began,
            Instant::now(),
        );
        let rs = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("wgpu renderer unavailable")?;
        crate::support::selected_gpu(rs);
        foveonic::support::event(
            foveonic::support::Level::Info,
            "startup.graphics_ready",
            "Native window and GPU device ready",
            serde_json::Value::Null,
        );
        timing::check_gpu_features(rs.device.features())?;
        crate::display_image::install_upload_error_handler(&rs.device);
        let display = display::Host::new(cc, final_pass)?;
        let window = Window::new(workspace, cc.storage);
        let icons = crate::icon::startup_icons(&cc.egui_ctx);
        let preferences = preferences::AppSettings::load();
        foveonic::support::update_context("preferences", preferences.value.support_context());
        let earlier = crate::migrations::Offer::new(
            crate::migrations::Earlier::find(
                cc.storage,
                crate::host::storage_directory().as_deref(),
            ),
            preferences.loaded(),
        );
        crate::migrations::clean_up();
        widgets::install_style(&cc.egui_ctx);
        crate::host::appearance::follow_system(&cc.egui_ctx);
        preferences.value.appearance.configure(&cc.egui_ctx);
        if crate::smoke::screenshot_active() {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
        } else if std::env::var_os("FOVEONIC_GUI_SMOKE_DIR").is_some()
            && std::env::var_os("FOVEONIC_GUI_SMOKE_LIGHT").is_some()
        {
            cc.egui_ctx.set_theme(egui::Theme::Light);
        }
        capture.controller().set_configuration(serde_json::json!({"entry":"process_startup", "pre_main_included":false,
            "adapter":rs.adapter.get_info().name,"gpu_timestamps_available":timing::gpu_available(),"display_format":format!("{:?}",rs.target_format)}));
        let inputs = Inputs {
            context: cc.egui_ctx.clone(),
            render_state: rs.clone(),
            preferences,
            earlier,
            display: display.status().clone(),
            path,
            queue_order,
            smoke,
        };
        let observed = observations.clone();
        let preparation = Preparation::new(move |progress| {
            foveonic::support::event(
                foveonic::support::Level::Info,
                "startup.prepare",
                "Preparing photographic workspace",
                serde_json::Value::Null,
            );
            let began = Instant::now();
            let mut reported_quarter = None;
            let app = App::prepare(inputs, |completed, total| {
                *progress.lock().unwrap() = Progress { completed, total };
                let quarter = completed.saturating_mul(4) / total.max(1);
                if reported_quarter != Some(quarter) {
                    reported_quarter = Some(quarter);
                    foveonic::support::event(
                        foveonic::support::Level::Info,
                        "startup.preparation_progress",
                        "Preparing graphics programs",
                        serde_json::json!({"completed":completed,"total":total}),
                    );
                }
            });
            observed.record("startup.prepare_workspace", began, Instant::now());
            // Keep App behind a pointer on Windows' smaller main-thread stack.
            app.map(Box::new)
        });
        Ok(Self {
            preparation,
            app: None,
            error: None,
            display,
            window,
            icons,
            capture,
            observations,
        })
    }
}
impl eframe::App for Startup {
    fn raw_input_hook(&mut self, context: &egui::Context, input: &mut egui::RawInput) {
        if let Some(app) = &mut self.app {
            app.raw_input_hook(context, input);
        }
    }
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // A window on a requested monitor is not the person's workspace.
        if self.app.is_none()
            || self.window.resizing_from.is_some()
            || crate::host::monitor::requested().is_some()
        {
            self.window.preserve(storage);
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let context = &ui.ctx().clone();
        #[cfg(not(browser))]
        self.window.open_on_requested(frame);
        self.window.place(context);
        let profile = self
            .app
            .as_ref()
            .and_then(|app| app.preferences.value.display_profile.clone());
        let display_error = self
            .display
            .refresh(context, frame, profile.as_deref())
            .err()
            .map(|error| format!("Display color management: {error}"));
        if let Some(app) = &mut self.app {
            app.display_status = self.display.status().clone();
            let size = context.input(|input| input.viewport().inner_rect.map(|rect| rect.size()));
            self.window.observe_size(size);
            // Window managers may ignore or cap resize requests. The workspace
            // uses the available geometry and never waits for a resize event.
            if !self.observations.is_ready() {
                self.observations.record(
                    "startup.entry_to_ready",
                    self.observations.began,
                    Instant::now(),
                );
                self.observations.flush();
                self.observations.mark_ready();
                #[cfg(not(browser))]
                if let Err(error) = crate::host::monitor::on_requested(frame) {
                    refuse(&error);
                }
                #[cfg(not(browser))]
                {
                    let mut fields = crate::host::monitor::current(frame);
                    fields["requested"] = crate::host::monitor::requested().into();
                    foveonic::support::event(
                        foveonic::support::Level::Info,
                        "startup.monitor",
                        "The window is ready on its monitor",
                        fields,
                    );
                }
                if app.diagnostics.active() {
                    app.diagnostics.set_start_state(app.diagnostic_state());
                }
            }
            app.activity
                .observe_reported(crate::activity::Origin::Display, display_error);
            app.ui(ui, frame);
            return;
        }
        self.capture.controller().poll(context);
        self.observations.flush();
        if self.error.is_none() {
            // An occluded window presents nothing, so it has nothing to wait for.
            if let Err(error) = self.preparation.start_if_ready(
                !crate::host::REPORTS_PRESENT
                    || self.observations.presented.load(Ordering::Acquire)
                    || self.observations.occluded.load(Ordering::Acquire),
                !self.capture.controller().starting(),
                context,
            ) {
                crate::support::startup_failure(&error);
                self.observations.end_watch();
                self.error = Some(error);
            }
            if let Some(result) = self.preparation.receive() {
                match result {
                    Ok(mut app) => {
                        // Control observations are thread-local and must start on the UI thread.
                        app.enable_smoke_automation();
                        app.diagnostics = self.capture.take();
                        app.attach_smoke_observations(self.observations.clone());
                        app.startup_ready = Some(Instant::now());
                        self.window.restore(context);
                        self.app = Some(app);
                        context.request_repaint();
                    }
                    Err(error) => {
                        crate::support::startup_failure(&error);
                        self.observations.end_watch();
                        self.error = Some(error);
                    }
                }
            }
        }
        self.show_loading(ui);
    }
}

impl Startup {
    fn show_loading(&self, ui: &mut egui::Ui) {
        let progress = *self.preparation.progress.lock().unwrap();
        loading_panel(ui, &self.icons, progress, self.error.as_deref());
        if self.error.is_none() {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }
}

fn loading_panel(
    ui: &mut egui::Ui,
    icons: &[egui::TextureHandle; 2],
    progress: Progress,
    error: Option<&str>,
) {
    let context = &ui.ctx().clone();
    egui::CentralPanel::default()
        .frame(egui::Frame::central_panel(&context.global_style()).inner_margin(24))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 24.;
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let icon = &icons[usize::from(context.theme() == egui::Theme::Dark)];
                ui.add(
                    egui::Image::new(icon)
                        .fit_to_exact_size(egui::vec2(128., 128.))
                        .alt_text("Foveonic"),
                );
                let content_height = if error.is_some() { 128. } else { 96. };
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), content_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.label(
                            egui::RichText::new(preferences::APP_NAME)
                                .size(24.)
                                .strong(),
                        );
                        ui.add_space(10.);
                        if let Some(error) = error {
                            egui::ScrollArea::vertical().max_height(64.).show(ui, |ui| {
                                ui.label("The graphics engine could not be prepared.");
                                ui.label(error);
                                if let Some(log) = foveonic::support::handle() {
                                    let status = log.status();
                                    ui.add(
                                        egui::Label::new(format!(
                                            "Support logs: {}",
                                            status.directory.display()
                                        ))
                                        .wrap()
                                        .selectable(true),
                                    );
                                    if let Some(error) = status.persistence_error {
                                        ui.label(format!("Logs could not be fully saved: {error}"));
                                    }
                                }
                            });
                            if ui.button("Close").clicked() {
                                context.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        } else {
                            ui.label(if progress.total == 0 {
                                "Preparing graphics engine…"
                            } else if progress.completed == progress.total {
                                "Finishing setup…"
                            } else {
                                "Preparing graphics programs…"
                            });
                            ui.add_space(8.);
                            let fraction = if progress.total == 0 {
                                0.
                            } else {
                                progress.completed as f32 / progress.total as f32
                            };
                            let mut bar = egui::ProgressBar::new(fraction)
                                .desired_width(ui.available_width());
                            if progress.total > 0 {
                                bar = bar
                                    .text(format!("{} / {}", progress.completed, progress.total));
                            }
                            ui.add(bar);
                        }
                    },
                );
            });
        });
}

pub(super) fn open_folder(
    loader: &crate::folder_loader::Loader,
    preferences: &preferences::Preferences,
    earlier: &crate::migrations::Offer,
    explicit: &mut Option<PathBuf>,
) {
    // Even an explicit photo may belong to a remembered Import folder.
    if earlier.asking() {
        return;
    }
    if let Some((path, mode)) = preferences.startup_request(explicit.take()) {
        loader.request(path, mode);
    }
}
