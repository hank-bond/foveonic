//! Times native detail through zoomed pans or loupe moves, and records when the background full-size image takes over.

use super::Smoke;
use crate::{
    loupe_tool::{self, Options, Size, Zoom},
    photo_tools,
    rendering::{request::RequestId, worker::RenderResult},
    App,
};
use eframe::egui;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use web_time::{Duration, Instant};

/// How long a person looks at a moved view before the next move: long enough
/// for the background full-size image to have a chance to finish.
const LOOK: Duration = Duration::from_secs(1);
/// Paused moves, each spread over a few frames, in native pixels.
const PAUSED_MOVES: usize = 12;
const PAUSED_MOVE_FRAMES: usize = 8;
const PAUSED_MOVE: egui::Vec2 = egui::vec2(130., 40.);
/// One continuous move back to the start, a small step every frame.
const FAST_MOVE_FRAMES: usize = 60;
const FAST_STEP: egui::Vec2 = egui::vec2(
    -PAUSED_MOVE.x * PAUSED_MOVES as f32 / FAST_MOVE_FRAMES as f32,
    -PAUSED_MOVE.y * PAUSED_MOVES as f32 / FAST_MOVE_FRAMES as f32,
);
/// The paused moves, then the fast one.
const MOVES: usize = PAUSED_MOVES + 1;
const LOUPE: Options = Options {
    size: Size::Large,
    zoom: Zoom::Percent200,
    centered: true,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Zoom,
    Loupe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Start,
    Fit,
    Open,
    /// The move `index` is queued; it ends when the queue empties.
    Moving(usize),
    /// Waiting until the moved view is covered.
    Covering(usize, Instant),
    Looking(usize, Instant),
    Close,
    Done,
}

pub(super) struct Driver {
    tool: Tool,
    step: Step,
    started: Instant,
    /// The first photo's anchor on screen and the pointer's offset from it.
    anchor: egui::Pos2,
    offset: egui::Vec2,
    /// Requests issued after this one were planned after the last move's input.
    moved_request: u64,
    /// The person's loupe options, put back on release.
    saved_loupe: Option<Options>,
    /// The latest request a delivered image answered.
    last_delivered: Option<RequestId>,
    /// Marked rows still waiting for a retained count that includes every
    /// image delivered before their mark.
    unread: Vec<(usize, Option<RequestId>)>,
    covered: Vec<bool>,
    rows: Vec<Value>,
}

impl Driver {
    pub fn new(tool: Tool, photos: usize) -> Self {
        Self {
            tool,
            step: Step::Start,
            started: Instant::now(),
            anchor: egui::Pos2::ZERO,
            offset: egui::Vec2::ZERO,
            moved_request: 0,
            saved_loupe: None,
            last_delivered: None,
            unread: Vec::new(),
            covered: vec![false; photos],
            rows: Vec::new(),
        }
    }

    pub fn evidence(&self) -> Value {
        json!({"schema":1,"tool":match self.tool { Tool::Zoom => "zoom", Tool::Loupe => "loupe" },
            "look_ms":LOOK.as_millis() as u64,"paused_move_native":[PAUSED_MOVE.x,PAUSED_MOVE.y],
            "fast_step_native":[FAST_STEP.x,FAST_STEP.y],"fast_frames":FAST_MOVE_FRAMES,
            "move_end":"the frame that injects the last input; the view changed in that frame or the one before",
            "pace":"moves advance one input per drawn frame, so a stalled frame stretches them; times are as fine as the scenario's frame polling",
            "rows":self.rows})
    }

    fn ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.
    }

    /// Every delivered image, so full-size arrivals can be placed among the moves.
    pub fn observe_admitted(&mut self, paths: &[PathBuf], frame: &RenderResult) {
        let Some(photo) = paths.iter().position(|path| path == &frame.request.path) else {
            return;
        };
        self.last_delivered = self.last_delivered.max(Some(frame.request.id));
        let during = match self.step {
            // The clock starts once Fit is ready.
            Step::Start | Step::Fit => return,
            Step::Open => "open".into(),
            Step::Moving(index) | Step::Covering(index, _) => format!("move-{index}"),
            Step::Looking(next, _) => format!("look-{next}"),
            Step::Close | Step::Done => "close".into(),
        };
        let elapsed = self.ms();
        self.rows.push(json!({"event":"delivered","photo":photo,"kind":kind(frame),
            "elapsed_ms":elapsed,"during":during,"request":frame.request.id.0,
            "worker_ms":frame.milliseconds,"region":frame.artifact.settings.parameters.preview_region}));
    }

    /// The worker publishes the retained count only after it has delivered a
    /// render, so a row's count is filled in once the worker publishes one
    /// that covers the last image delivered before the mark.
    fn mark(&mut self, event: &str, app: &App, extra: Value) {
        let mut row = json!({"event":event,"elapsed_ms":self.ms()});
        if let (Some(row), Value::Object(extra)) = (row.as_object_mut(), extra) {
            row.extend(extra);
        }
        self.rows.push(row);
        self.unread.push((self.rows.len() - 1, self.last_delivered));
        self.read_retained(app);
    }

    /// Fills in each marked row whose retained count is now current. With no
    /// image delivered yet (`None`), any published count is current.
    fn read_retained(&mut self, app: &App) {
        let memory = app.worker.memory_status();
        let rows = &mut self.rows;
        self.unread.retain(|&(row, after)| {
            let current = after.is_none_or(|request| memory.counts(request));
            if current {
                rows[row]["retained"] = json!(memory.resources);
            }
            !current
        });
    }

    /// The image that shows the first photo's current view in full detail.
    fn covering<'a>(&self, app: &'a App, path: &Path) -> Option<&'a RenderResult> {
        let detail =
            |frame: &&RenderResult| frame.artifact.settings.parameters.working_scale.is_native();
        match self.tool {
            Tool::Zoom => {
                let visible = super::cache_workflow::Driver::visible(app, path)?;
                app.photo_layers(path)
                    .into_iter()
                    .flatten()
                    .filter(detail)
                    .find(|frame| crate::rendering::smart::contains(frame.detail_region(), visible))
            }
            Tool::Loupe => {
                let visible = app.loupe_geometry()?.visible;
                app.loupe_image(path, visible)
                    .filter(detail)
                    .filter(|frame| {
                        crate::rendering::smart::contains(frame.detail_region(), visible)
                    })
            }
        }
    }

    fn full_size(app: &App, path: &Path) -> bool {
        app.current_image(path)
            .is_some_and(|frame| frame.artifact.settings.parameters.working_scale.is_native())
    }

    /// Native pixels to points for the first photo, as shown now.
    fn points(app: &App, path: &Path, native: egui::Vec2) -> Result<egui::Vec2, String> {
        let (_, image) = app
            .viewports
            .view(Some(path))
            .image_rectangles()
            .ok_or("photo is not drawn")?;
        let window = app
            .current_image(path)
            .ok_or("photo has no image")?
            .display_window(false);
        Ok(native * (image.width() / (window[2] - window[0]) as f32))
    }

    fn queue_move(
        &mut self,
        app: &App,
        smoke: &mut Smoke,
        path: &Path,
        index: usize,
    ) -> Result<(), String> {
        let (frames, step) = if index < PAUSED_MOVES {
            (PAUSED_MOVE_FRAMES, PAUSED_MOVE / PAUSED_MOVE_FRAMES as f32)
        } else {
            (FAST_MOVE_FRAMES, FAST_STEP)
        };
        let step = Self::points(app, path, step)?;
        let start = self.anchor + self.offset;
        if self.tool == Tool::Zoom {
            smoke.direct_events.push_back(press(start, true));
        }
        for frame in 1..=frames {
            smoke
                .direct_events
                .push_back(vec![egui::Event::PointerMoved(start + step * frame as f32)]);
        }
        match self.tool {
            // Each drag starts again from the anchor.
            Tool::Zoom => smoke
                .direct_events
                .push_back(press(start + step * frames as f32, false)),
            Tool::Loupe => self.offset += step * frames as f32,
        }
        self.step = Step::Moving(index);
        Ok(())
    }

    pub fn release(&mut self, app: &mut App, ctx: &egui::Context) {
        loupe_tool::cancel(ctx);
        photo_tools::pointer(ctx);
        if let Some(options) = self.saved_loupe.take() {
            app.preferences.value.loupe = options;
        }
    }

    pub fn advance(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        paths: &[PathBuf],
    ) -> Result<bool, String> {
        self.read_retained(app);
        if !smoke.direct_events.is_empty() {
            return Ok(false);
        }
        let first = &paths[0];
        match self.step {
            Step::Start => {
                photo_tools::pointer(ctx);
                for path in paths {
                    app.viewports.view_mut(Some(path)).reset();
                }
                app.submit_photos();
                self.step = Step::Fit;
            }
            Step::Fit => {
                if app.view_busy() || paths.iter().any(|path| app.current_image(path).is_none()) {
                    return Ok(false);
                }
                self.started = Instant::now();
                self.mark("open", app, json!({}));
                self.anchor = super::smoothness::Driver::photo_center(app, first)?;
                match self.tool {
                    Tool::Zoom => {
                        for path in paths {
                            if !super::smoothness::Driver::zoom_to_200(app, ctx, path)? {
                                return Err("photo has no zoom".into());
                            }
                        }
                    }
                    Tool::Loupe => {
                        self.saved_loupe = Some(app.preferences.value.loupe);
                        app.preferences.value.loupe = LOUPE;
                        loupe_tool::activate(ctx);
                        smoke.direct_events.push_back(press(self.anchor, true));
                    }
                }
                self.step = Step::Open;
            }
            Step::Open => {
                // Zoomed, every photo opens; under the loupe, only the first.
                let opened = match self.tool {
                    Tool::Zoom => paths.len(),
                    Tool::Loupe => 1,
                };
                for (index, path) in paths.iter().take(opened).enumerate() {
                    if self.covered[index] {
                        continue;
                    }
                    let Some(frame) = self.covering(app, path) else {
                        continue;
                    };
                    let since = self.ms();
                    self.covered[index] = true;
                    self.rows
                        .push(json!({"event":"opened","photo":index,"elapsed_ms":since,
                        "covered_by":kind(frame),"request":frame.request.id.0}));
                }
                if self.covered[..opened].iter().all(|covered| *covered) {
                    self.mark("covered", app, json!({"move":"open"}));
                    self.step = Step::Looking(0, Instant::now());
                }
            }
            Step::Moving(index) => {
                let full_size: Vec<bool> = paths
                    .iter()
                    .map(|path| Self::full_size(app, path))
                    .collect();
                self.moved_request = app.view_images.last_request_id().0;
                self.rows
                    .push(json!({"event":"moved","move":index,"elapsed_ms":self.ms(),
                    "full_size_current":full_size}));
                self.step = Step::Covering(index, Instant::now());
            }
            Step::Covering(index, moved) => {
                let Some(frame) = self.covering(app, first) else {
                    return Ok(false);
                };
                let row = json!({"move":index,"since_move_ms":moved.elapsed().as_secs_f64()*1000.,
                    "covered_by":kind(frame),"request":frame.request.id.0,
                    "planned_after_move":frame.request.id.0 > self.moved_request});
                self.mark("covered", app, row);
                self.step = Step::Looking(index + 1, Instant::now());
            }
            Step::Looking(next, since) => {
                if since.elapsed() < LOOK {
                    return Ok(false);
                }
                if next < MOVES {
                    self.queue_move(app, smoke, first, next)?;
                } else {
                    self.mark("close", app, json!({}));
                    match self.tool {
                        Tool::Zoom => {
                            for path in paths {
                                app.viewports.view_mut(Some(path)).reset();
                            }
                            app.submit_photos();
                        }
                        Tool::Loupe => smoke
                            .direct_events
                            .push_back(press(self.anchor + self.offset, false)),
                    }
                    self.step = Step::Close;
                }
            }
            Step::Close => {
                if app.view_busy() || paths.iter().any(|path| app.current_image(path).is_none()) {
                    return Ok(false);
                }
                self.mark("fit-current", app, json!({}));
                self.release(app, ctx);
                self.step = Step::Done;
            }
            // The steps never wait for a count, so the timings stay as they were.
            Step::Done => return Ok(self.unread.is_empty()),
        }
        Ok(false)
    }
}

fn kind(frame: &RenderResult) -> &'static str {
    let parameters = &frame.artifact.settings.parameters;
    match (
        parameters.preview_region,
        parameters.working_scale.is_native(),
    ) {
        (Some(_), _) => "patch",
        (None, true) => "full-size",
        (None, false) => "whole",
    }
}

fn press(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}
