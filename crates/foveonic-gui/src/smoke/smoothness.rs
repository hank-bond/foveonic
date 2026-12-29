//! Drives timed pan, zoom and loupe motion both idle and under active GPU compute to measure UI hitching.

use super::{motion::Motion, Smoke};
use crate::{
    loupe_tool::{self, Options, Size, Zoom},
    photo_tools,
    rendering::worker::RenderResult,
    App,
};
use eframe::egui;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use web_time::{Duration, Instant};

const IDLE_MOTION_DURATION: Duration = Duration::from_secs(2);
const COMPUTE_MOTION_DURATION: Duration = Duration::from_millis(2500);
/// Let a triggered compute render get mid-flight on the GPU before motion starts,
/// so compute windows test interrupting active GPU work rather than pre-paused queues.
const COMPUTE_PRIME_DURATION: Duration = Duration::from_millis(25);
/// Minimum interval between re-triggered edits when GPU compute finishes early.
const COMPUTE_EDIT_INTERVAL: Duration = Duration::from_millis(250);
const PAN_IDLE_OFFSET_POINTS: f32 = 10.;
const PAN_COMPUTE_OFFSET_POINTS: f32 = 120.;
/// Small enough around Fit (~5% zoom) to stay within the cached Fit working grid.
const ZOOM_IDLE_AMPLITUDE_POINTS: f32 = 10.;
const ZOOM_COMPUTE_AMPLITUDE_POINTS: f32 = 150.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Start,
    FitReady,
    PanIdleSetup,
    PanIdlePress,
    PanIdleRun,
    PanIdleRelease,
    ZoomIdleSetup,
    ZoomIdleRun,
    PanComputeReset,
    PanComputeSetup,
    PanComputePress,
    PanComputePrime,
    PanComputeRun,
    PanComputeRelease,
    ZoomComputeSetup,
    ZoomComputePrime,
    ZoomComputeRun,
    LoupeSetup,
    LoupeWaitDetail,
    LoupePrime,
    LoupeRun,
    LoupeRelease,
    Restore,
    Done,
}

struct Window {
    name: &'static str,
    kind: &'static str,
    edits_triggered: usize,
    renders_admitted: usize,
}

pub(super) struct Driver {
    phase: Phase,
    origin: Option<Instant>,
    active_window: Option<Window>,
    windows: Vec<Value>,
    anchor: egui::Pos2,
    saved_background_completion: Option<bool>,
    saved_loupe: Option<Options>,
    edit_sign: f64,
    last_edit: Option<Instant>,
    prime_started: Option<Instant>,
}

impl Driver {
    pub(super) fn new() -> Self {
        Self {
            phase: Phase::Start,
            origin: None,
            active_window: None,
            windows: Vec::new(),
            anchor: egui::Pos2::ZERO,
            saved_background_completion: None,
            saved_loupe: None,
            edit_sign: 1.,
            last_edit: None,
            prime_started: None,
        }
    }

    pub(super) fn set_origin(&mut self, origin: Instant) {
        self.origin = Some(origin);
    }

    pub(super) fn release(&mut self, app: &mut App, ctx: &egui::Context, smoke: &mut Smoke) {
        smoke.pointer_motion = None;
        loupe_tool::cancel(ctx);
        photo_tools::pointer(ctx);
        if let Some(enabled) = self.saved_background_completion.take() {
            app.preferences.value.background_full_image_completion = enabled;
        }
        if let Some(options) = self.saved_loupe.take() {
            app.preferences.value.loupe = options;
        }
    }

    pub(super) fn observe_admitted(&mut self, _frame: &RenderResult) {
        if let Some(window) = &mut self.active_window {
            window.renders_admitted += 1;
        }
    }

    pub(super) fn evidence(&self) -> Value {
        json!({
            "schema_version": 1,
            "phase": format!("{:?}", self.phase),
            "windows": self.windows,
        })
    }

    fn ms_since_origin(&self, instant: Instant) -> f64 {
        self.origin.map_or(0., |origin| {
            instant.saturating_duration_since(origin).as_secs_f64() * 1000.
        })
    }

    fn start_window(
        &mut self,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        name: &'static str,
        kind: &'static str,
        motion: Motion,
    ) {
        self.active_window = Some(Window {
            name,
            kind,
            edits_triggered: 0,
            renders_admitted: 0,
        });
        smoke.pointer_motion = Some(motion);
        // Wake the next frame immediately so the scenario's 20 ms idle poll
        // does not inject a synthetic gap before Motion's first input frame.
        ctx.request_repaint();
    }

    fn finish_window(&mut self, motion: Motion) {
        let (start_ms, end_ms) = match motion.bounds() {
            Some((started, ended)) => (self.ms_since_origin(started), self.ms_since_origin(ended)),
            None => {
                let now = self.ms_since_origin(Instant::now());
                (now, now)
            }
        };
        let samples = motion.sample_count();
        let motion_evidence = motion.evidence();
        if let Some(window) = self.active_window.take() {
            self.windows.push(json!({
                "name": window.name,
                "kind": window.kind,
                "start_ms": start_ms,
                "end_ms": end_ms,
                "duration_ms": (end_ms - start_ms).max(0.),
                "motion_samples": samples,
                "edits_triggered": window.edits_triggered,
                "renders_admitted": window.renders_admitted,
                "motion": motion_evidence,
            }));
        }
    }

    fn trigger_edit(&mut self, app: &mut App) {
        let delta = 0.25 * self.edit_sign;
        self.edit_sign = -self.edit_sign;
        super::scenarios::apply_exposure(app, delta);
        self.last_edit = Some(Instant::now());
        if let Some(window) = &mut self.active_window {
            window.edits_triggered += 1;
        }
    }

    fn maybe_retrigger_edit(&mut self, app: &mut App) {
        if !app.worker.busy()
            && app.multi_edit.defaults_prepared()
            && self
                .last_edit
                .is_none_or(|last| last.elapsed() >= COMPUTE_EDIT_INTERVAL)
        {
            self.trigger_edit(app);
        }
    }

    pub(super) fn photo_center(app: &App, path: &Path) -> Result<egui::Pos2, String> {
        app.viewports
            .view(Some(path))
            .image_rectangles()
            .map(|(canvas, image)| canvas.intersect(image).center())
            .ok_or_else(|| format!("smoothness photo is not drawn: {}", path.display()))
    }

    pub(super) fn zoom_to_200(
        app: &mut App,
        ctx: &egui::Context,
        path: &Path,
    ) -> Result<bool, String> {
        let Some(percent) = app
            .viewports
            .view(Some(path))
            .zoom_percent(ctx.pixels_per_point())
        else {
            return Ok(false);
        };
        if percent <= 0. {
            return Err("smoothness photo reported nonpositive zoom".into());
        }
        app.viewports.view_mut(Some(path)).zoom_by(200. / percent);
        app.submit_photos();
        Ok(true)
    }

    fn push_button(smoke: &mut Smoke, pos: egui::Pos2, pressed: bool) {
        smoke.direct_events.push_back(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        smoke.direct_events.push_back(vec![]);
    }

    pub(super) fn advance(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        paths: &[PathBuf],
    ) -> Result<bool, String> {
        if !smoke.direct_events.is_empty() {
            return Ok(false);
        }
        let target = paths
            .first()
            .ok_or("smoothness scenario requires at least one photo")?;
        match self.phase {
            Phase::Start => {
                if app.view_busy() || !app.multi_edit.defaults_prepared() {
                    return Ok(false);
                }
                self.saved_background_completion =
                    Some(app.preferences.value.background_full_image_completion);
                self.saved_loupe = Some(app.preferences.value.loupe);
                // Keep idle controls free of background full-image work.
                app.preferences.value.background_full_image_completion = false;
                photo_tools::pointer(ctx);
                for path in paths {
                    app.viewports.view_mut(Some(path)).reset();
                }
                app.submit_photos();
                self.phase = Phase::FitReady;
            }
            Phase::FitReady => {
                if app.view_busy() {
                    return Ok(false);
                }
                if !Self::zoom_to_200(app, ctx, target)? {
                    return Ok(false);
                }
                self.phase = Phase::PanIdleSetup;
            }
            Phase::PanIdleSetup => {
                if app.view_busy() {
                    return Ok(false);
                }
                self.anchor = Self::photo_center(app, target)?;
                Self::push_button(smoke, self.anchor, true);
                self.phase = Phase::PanIdlePress;
            }
            Phase::PanIdlePress => {
                self.start_window(
                    ctx,
                    smoke,
                    "pan-idle-control",
                    "control",
                    Motion::with_duration(
                        "pan-idle-control",
                        self.anchor,
                        egui::vec2(PAN_IDLE_OFFSET_POINTS, 0.),
                        IDLE_MOTION_DURATION,
                    ),
                );
                self.phase = Phase::PanIdleRun;
            }
            Phase::PanIdleRun => {
                if smoke.pointer_motion.as_ref().is_some_and(Motion::finished) {
                    let motion = smoke.pointer_motion.take().unwrap();
                    self.finish_window(motion);
                    Self::push_button(smoke, self.anchor, false);
                    self.phase = Phase::PanIdleRelease;
                }
            }
            Phase::PanIdleRelease => {
                for path in paths {
                    app.viewports.view_mut(Some(path)).reset();
                }
                app.submit_photos();
                self.phase = Phase::ZoomIdleSetup;
            }
            Phase::ZoomIdleSetup => {
                if app.view_busy() {
                    return Ok(false);
                }
                self.anchor = Self::photo_center(app, target)?;
                self.start_window(
                    ctx,
                    smoke,
                    "zoom-idle-control",
                    "control",
                    Motion::wheel(
                        "zoom-idle-control",
                        self.anchor,
                        ZOOM_IDLE_AMPLITUDE_POINTS,
                        IDLE_MOTION_DURATION,
                    ),
                );
                self.phase = Phase::ZoomIdleRun;
            }
            Phase::ZoomIdleRun => {
                if smoke.pointer_motion.as_ref().is_some_and(Motion::finished) {
                    let motion = smoke.pointer_motion.take().unwrap();
                    self.finish_window(motion);
                    for path in paths {
                        app.viewports.view_mut(Some(path)).reset();
                    }
                    app.preferences.value.background_full_image_completion = true;
                    app.submit_photos();
                    self.phase = Phase::PanComputeReset;
                }
            }
            Phase::PanComputeReset => {
                if app.view_busy() {
                    return Ok(false);
                }
                if !Self::zoom_to_200(app, ctx, target)? {
                    return Ok(false);
                }
                self.phase = Phase::PanComputeSetup;
            }
            Phase::PanComputeSetup => {
                if app.view_busy() || app.display_moving() || !app.multi_edit.defaults_prepared() {
                    return Ok(false);
                }
                self.anchor = Self::photo_center(app, target)?;
                Self::push_button(smoke, self.anchor, true);
                self.phase = Phase::PanComputePress;
            }
            Phase::PanComputePress => {
                self.trigger_edit(app);
                self.prime_started = Some(Instant::now());
                ctx.request_repaint();
                self.phase = Phase::PanComputePrime;
            }
            Phase::PanComputePrime => {
                let primed = self
                    .prime_started
                    .is_none_or(|started| started.elapsed() >= COMPUTE_PRIME_DURATION);
                if !primed {
                    ctx.request_repaint();
                    return Ok(false);
                }
                self.prime_started = None;
                self.start_window(
                    ctx,
                    smoke,
                    "pan-during-compute",
                    "compute",
                    Motion::with_duration(
                        "pan-during-compute",
                        self.anchor,
                        egui::vec2(PAN_COMPUTE_OFFSET_POINTS, 0.),
                        COMPUTE_MOTION_DURATION,
                    ),
                );
                if let Some(window) = &mut self.active_window {
                    window.edits_triggered += 1;
                }
                self.phase = Phase::PanComputeRun;
            }
            Phase::PanComputeRun => {
                if smoke.pointer_motion.as_ref().is_some_and(Motion::finished) {
                    let motion = smoke.pointer_motion.take().unwrap();
                    self.finish_window(motion);
                    Self::push_button(smoke, self.anchor, false);
                    self.phase = Phase::PanComputeRelease;
                } else {
                    self.maybe_retrigger_edit(app);
                }
            }
            Phase::PanComputeRelease => {
                for path in paths {
                    app.viewports.view_mut(Some(path)).reset();
                }
                app.submit_photos();
                self.phase = Phase::ZoomComputeSetup;
            }
            Phase::ZoomComputeSetup => {
                if app.view_busy() || app.display_moving() || !app.multi_edit.defaults_prepared() {
                    return Ok(false);
                }
                self.anchor = Self::photo_center(app, target)?;
                self.trigger_edit(app);
                self.prime_started = Some(Instant::now());
                ctx.request_repaint();
                self.phase = Phase::ZoomComputePrime;
            }
            Phase::ZoomComputePrime => {
                let primed = self
                    .prime_started
                    .is_none_or(|started| started.elapsed() >= COMPUTE_PRIME_DURATION);
                if !primed {
                    ctx.request_repaint();
                    return Ok(false);
                }
                self.prime_started = None;
                self.start_window(
                    ctx,
                    smoke,
                    "zoom-during-compute",
                    "compute",
                    Motion::wheel(
                        "zoom-during-compute",
                        self.anchor,
                        ZOOM_COMPUTE_AMPLITUDE_POINTS,
                        COMPUTE_MOTION_DURATION,
                    ),
                );
                if let Some(window) = &mut self.active_window {
                    window.edits_triggered += 1;
                }
                self.phase = Phase::ZoomComputeRun;
            }
            Phase::ZoomComputeRun => {
                if smoke.pointer_motion.as_ref().is_some_and(Motion::finished) {
                    let motion = smoke.pointer_motion.take().unwrap();
                    self.finish_window(motion);
                    for path in paths {
                        app.viewports.view_mut(Some(path)).reset();
                    }
                    app.preferences.value.background_full_image_completion = false;
                    // Invalidate any cached full-size native whole image so the loupe
                    // sweep must render real regional native patches as it crosses bounds.
                    if app.multi_edit.defaults_prepared() {
                        self.trigger_edit(app);
                    }
                    app.preferences.value.loupe = Options {
                        size: Size::Small,
                        zoom: Zoom::Percent200,
                        centered: true,
                    };
                    loupe_tool::activate(ctx);
                    app.submit_photos();
                    self.phase = Phase::LoupeSetup;
                } else {
                    self.maybe_retrigger_edit(app);
                }
            }
            Phase::LoupeSetup => {
                if app.view_busy() || app.display_moving() {
                    return Ok(false);
                }
                let view = app.viewports.view(Some(target));
                let center = view
                    .position_at_uv([0.5, 0.5])
                    .ok_or("loupe center is outside the photo")?;
                self.anchor = center;
                Self::push_button(smoke, center, true);
                self.phase = Phase::LoupeWaitDetail;
            }
            Phase::LoupeWaitDetail => {
                if app.view_busy() || app.display_moving() || !app.multi_edit.defaults_prepared() {
                    return Ok(false);
                }
                self.trigger_edit(app);
                self.prime_started = Some(Instant::now());
                ctx.request_repaint();
                self.phase = Phase::LoupePrime;
            }
            Phase::LoupePrime => {
                let primed = self
                    .prime_started
                    .is_none_or(|started| started.elapsed() >= COMPUTE_PRIME_DURATION);
                if !primed {
                    ctx.request_repaint();
                    return Ok(false);
                }
                self.prime_started = None;
                let view = app.viewports.view(Some(target));
                let center = view
                    .position_at_uv([0.5, 0.5])
                    .ok_or("loupe sweep center is outside the photo")?;
                let edge = view
                    .position_at_uv([0.85, 0.5])
                    .ok_or("loupe sweep edge is outside the photo")?;
                self.start_window(
                    ctx,
                    smoke,
                    "loupe-sweep-compute",
                    "compute",
                    Motion::with_duration(
                        "loupe-sweep-compute",
                        center,
                        edge - center,
                        COMPUTE_MOTION_DURATION,
                    ),
                );
                if let Some(window) = &mut self.active_window {
                    window.edits_triggered += 1;
                }
                self.phase = Phase::LoupeRun;
            }
            Phase::LoupeRun => {
                if smoke.pointer_motion.as_ref().is_some_and(Motion::finished) {
                    let motion = smoke.pointer_motion.take().unwrap();
                    self.finish_window(motion);
                    Self::push_button(smoke, self.anchor, false);
                    self.phase = Phase::LoupeRelease;
                }
            }
            Phase::LoupeRelease => {
                self.release(app, ctx, smoke);
                for path in paths {
                    app.viewports.view_mut(Some(path)).reset();
                }
                app.submit_photos();
                self.phase = Phase::Restore;
            }
            Phase::Restore => {
                if app.view_busy() {
                    return Ok(false);
                }
                self.phase = Phase::Done;
            }
            Phase::Done => return Ok(true),
        }
        Ok(false)
    }
}
