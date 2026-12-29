//! Owns line and freehand rotation gestures within the shared photograph-tool lifecycle.

use crate::{
    photo_tools::{self, Tool},
    widgets::{self, ControlSize},
};
use eframe::egui;
use foveonic::{crop::Crop, rotation::Rotation};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Mode {
    #[default]
    Straighten,
    Freehand,
    Left,
    Right,
}
impl Mode {
    const ALL: [Self; 4] = [Self::Straighten, Self::Freehand, Self::Left, Self::Right];
    fn label(self) -> &'static str {
        match self {
            Self::Straighten => "Straighten",
            Self::Freehand => "Rotate Freehand",
            Self::Left => "Rotate Left",
            Self::Right => "Rotate Right",
        }
    }
    fn gesture(self) -> bool {
        matches!(self, Self::Straighten | Self::Freehand)
    }
    fn next(self) -> Self {
        Self::ALL[(Self::ALL.iter().position(|m| *m == self).unwrap() + 1) % Self::ALL.len()]
    }
    fn icon(self, painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
        self.outlined_icon(painter, rect, color, 0.);
    }
    fn outlined_icon(
        self,
        painter: &egui::Painter,
        rect: egui::Rect,
        color: egui::Color32,
        outline: f32,
    ) {
        let clockwise = matches!(self, Self::Freehand | Self::Right);
        let p = |x: f32, y: f32| {
            let x = if clockwise { x } else { 34. - x };
            rect.min + egui::vec2(x / 36., y / 36.) * rect.size()
        };
        let ring = egui::Stroke::new(rect.width() * 3.7 / 36., color);
        let detail = egui::Stroke::new(rect.width() * 1.8 / 36., color);
        let mut arc: Vec<_> = (0..=30)
            .map(|i| {
                let angle = (i as f32 * 9.).to_radians();
                p(17. + angle.cos() * 12.5, 20. + angle.sin() * 12.5)
            })
            .collect();
        arc.push(p(18.5, 7.5));
        if outline > 0. {
            painter.add(egui::Shape::line(
                arc.clone(),
                egui::Stroke::new(ring.width + outline * 2., egui::Color32::BLACK),
            ));
        }
        painter.add(egui::Shape::line(arc, ring));
        painter.add(egui::Shape::convex_polygon(
            vec![p(24.5, 7.5), p(18.5, 1.), p(18.5, 14.)],
            color,
            egui::Stroke::new(outline, egui::Color32::BLACK),
        ));
        let line = |points| {
            if outline > 0. {
                painter.line_segment(
                    points,
                    egui::Stroke::new(detail.width + outline * 2., egui::Color32::BLACK),
                );
            }
            painter.line_segment(points, detail);
        };
        match self {
            Self::Straighten => {
                line([p(11., 20.), p(23., 20.)]);
                line([p(17., 14.), p(17., 26.)]);
            }
            Self::Left | Self::Right => {
                line([p(27., 2.5), p(27., 12.5)]);
            }
            Self::Freehand => {}
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    FirstPress,
    AwaitingEnd,
    SecondPress,
}
#[derive(Clone)]
struct Gesture {
    phase: Phase,
    original: Rotation,
    draft: Rotation,
    start: egui::Pos2,
    end: egui::Pos2,
}
#[derive(Clone, Default)]
struct State {
    mode: Mode,
    /// The photo the gesture was started on. Every displayed photo runs the
    /// tool, and only this one may continue, show or finish the gesture.
    owner: Option<PathBuf>,
    gesture: Option<Gesture>,
    menu: bool,
}
fn state(ctx: &egui::Context) -> State {
    ctx.data_mut(|d| d.get_temp(egui::Id::unique("Rotate tool")))
        .unwrap_or_default()
}
fn store(ctx: &egui::Context, s: State) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("Rotate tool"), s));
}
pub fn active(ctx: &egui::Context) -> bool {
    photo_tools::selected(ctx) == Tool::Rotate
}
pub fn editing(ctx: &egui::Context) -> bool {
    let s = state(ctx);
    active(ctx) && s.mode.gesture()
}
pub fn menu_open(ctx: &egui::Context) -> bool {
    state(ctx).menu
}
pub fn displayed_photos(ctx: &egui::Context, paths: &[PathBuf]) {
    let mut s = state(ctx);
    if s.gesture.is_some() && !s.owner.as_ref().is_some_and(|owner| paths.contains(owner)) {
        s.gesture = None;
        store(ctx, s);
    }
}
pub(crate) fn cancel(ctx: &egui::Context) {
    let mut s = state(ctx);
    s.gesture = None;
    s.menu = false;
    store(ctx, s);
}
pub fn exit(ctx: &egui::Context) {
    cancel(ctx);
    photo_tools::release(ctx, Tool::Rotate);
}
pub fn escape(ctx: &egui::Context) {
    let mut s = state(ctx);
    if s.gesture.take().is_none() {
        exit(ctx);
    } else {
        store(ctx, s);
    }
}
pub fn invoke(ctx: &egui::Context) {
    activate(ctx, state(ctx).mode);
}
/// Quarter-turn tools act on the photograph under the pointer, never on selection.
pub fn click_turn(ctx: &egui::Context) -> Option<bool> {
    if !active(ctx) {
        return None;
    }
    match state(ctx).mode {
        Mode::Left => Some(false),
        Mode::Right => Some(true),
        _ => None,
    }
}
pub fn cycle(ctx: &egui::Context) {
    activate(ctx, state(ctx).mode.next());
}
pub(crate) fn activate(ctx: &egui::Context, mode: Mode) {
    photo_tools::select(ctx, Tool::Rotate);
    let mut s = state(ctx);
    s.mode = mode;
    store(ctx, s);
    ctx.request_repaint();
}
/// The rotation to draw on `path`: a freehand gesture's draft on the photo
/// being turned.
pub fn displayed(ctx: &egui::Context, path: &Path, rotation: Rotation) -> Rotation {
    let s = state(ctx);
    if s.mode == Mode::Freehand && s.owner.as_deref() == Some(path) {
        s.gesture.map_or(rotation, |d| d.draft)
    } else {
        rotation
    }
}

/// The rotate button and its menu. Returns whether the menu asked to reset
/// rotation, which applies to every editing target.
pub fn button(ui: &mut egui::Ui) -> bool {
    let mut reset = false;
    let mut s = state(ui.ctx());
    let mut chosen = None;
    let (button, menu) =
        widgets::split_icon_button(ui, "Rotate", active(ui.ctx()), ControlSize::Large, |ui| {
            for mode in Mode::ALL {
                if widgets::menu_icon_row(
                    ui,
                    mode.label(),
                    mode == s.mode,
                    |painter, rect, color| mode.icon(painter, rect, color),
                )
                .clicked()
                {
                    chosen = Some(mode);
                    ui.close_kind(egui::UiKind::Menu);
                }
            }
            ui.separator();
            if widgets::menu_option(ui, "Reset rotation", false).clicked() {
                reset = true;
                ui.close_kind(egui::UiKind::Menu);
            }
        });
    s.mode.icon(
        ui.painter(),
        widgets::icon_rect(ui, &button),
        widgets::visuals(ui, &button, active(ui.ctx())).text_color(),
    );
    if button
        .on_hover_text(format!(
            "{} (R) · Shift+R cycles rotation tools",
            s.mode.label()
        ))
        .clicked()
    {
        invoke(ui.ctx());
        s = state(ui.ctx());
    }
    if let Some(mode) = chosen {
        activate(ui.ctx(), mode);
        s = state(ui.ctx());
    }
    s.menu = menu.inner.is_some();
    store(ui.ctx(), s);
    reset
}

/// Reuse the selected toolbar glyph at the image pointer.
pub fn cursor(ui: &egui::Ui, response: &egui::Response) {
    if !active(ui.ctx()) || !response.hovered() || ui.input(|i| i.key_down(egui::Key::Space)) {
        return;
    }
    let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("rotation cursor"),
    ));
    let rect = egui::Rect::from_min_size(pointer - egui::vec2(6.5, 7.5), egui::Vec2::splat(14.));
    state(ui.ctx())
        .mode
        .outlined_icon(&painter, rect, egui::Color32::WHITE, 0.5);
}

fn angle(mode: Mode, original: f64, start: egui::Pos2, end: egui::Pos2, center: egui::Pos2) -> f64 {
    let delta = if mode == Mode::Straighten {
        let d = end - start;
        let line = f64::from(d.y.atan2(d.x).to_degrees());
        -((line + 45.).rem_euclid(90.) - 45.)
    } else {
        let a = start - center;
        let b = end - center;
        (f64::from(b.y.atan2(b.x) - a.y.atan2(a.x)).to_degrees() + 180.).rem_euclid(360.) - 180.
    };
    (original + delta).clamp(-45., 45.)
}

pub fn photo(
    ui: &mut egui::Ui,
    response: &egui::Response,
    path: &Path,
    image: egui::Rect,
    rotation: &mut Rotation,
    crop: &mut Crop,
) -> bool {
    let mut s = state(ui.ctx());
    cursor(ui, response);
    if !active(ui.ctx()) {
        return false;
    }
    if let Some(clockwise) = click_turn(ui.ctx()) {
        if !ui.input(|i| i.key_down(egui::Key::Space))
            && response.clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|p| image.contains(p))
        {
            rotation.turn(clockwise, crop);
            return true;
        }
        return false;
    }
    let owns = s.owner.as_deref() == Some(path);
    let mut gesture = if owns { s.gesture.take() } else { None };
    let pan = ui.input(|i| i.key_down(egui::Key::Space));
    if pan || gesture.as_ref().is_some_and(|d| d.original != *rotation) {
        gesture = None;
    }
    if !pan {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            if response.hovered()
                && image.contains(pos)
                && ui.input(|i| i.pointer.primary_pressed())
            {
                if let Some(drag) = gesture
                    .as_mut()
                    .filter(|d| s.mode == Mode::Straighten && d.phase == Phase::AwaitingEnd)
                {
                    drag.phase = Phase::SecondPress;
                } else {
                    gesture = Some(Gesture {
                        phase: Phase::FirstPress,
                        original: *rotation,
                        draft: *rotation,
                        start: pos,
                        end: pos,
                    });
                }
            }
            if ui.input(|i| i.pointer.primary_pressed())
                && (!response.hovered() || !image.contains(pos))
                && gesture
                    .as_ref()
                    .is_some_and(|d| d.phase == Phase::AwaitingEnd)
            {
                gesture = None;
            }
            if let Some(drag) = &mut gesture {
                drag.end = pos;
                let previous = drag.draft;
                drag.draft.degrees = angle(
                    s.mode,
                    drag.original.degrees,
                    drag.start,
                    pos,
                    image.center(),
                );
                if previous != drag.draft {
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    let mut changed = false;
    let completing_line = s.mode == Mode::Straighten
        && gesture
            .as_ref()
            .is_some_and(|d| d.phase == Phase::SecondPress && d.start.distance(d.end) > 3.);
    if !pan && response.double_clicked() && !completing_line {
        gesture = None;
        changed = !rotation.is_neutral();
        rotation.reset(crop);
    } else if ui.input(|i| i.pointer.primary_released()) {
        if let Some(drag) = &mut gesture {
            if s.mode == Mode::Straighten
                && drag.phase == Phase::FirstPress
                && drag.start.distance(drag.end) <= 3.
            {
                drag.phase = Phase::AwaitingEnd;
            } else if drag.phase != Phase::AwaitingEnd {
                let drag = gesture.take().unwrap();
                if drag.start.distance(drag.end) > 3. {
                    changed = *rotation != drag.draft;
                    *rotation = drag.draft;
                }
            }
        }
    }
    if owns || gesture.is_some() {
        s.gesture = gesture;
        s.owner = Some(path.to_owned());
        store(ui.ctx(), s);
    }
    changed
}

pub fn paint_guides(ui: &egui::Ui, path: &Path, canvas: egui::Rect, rotation: Rotation) {
    let s = state(ui.ctx());
    let gesture = s.gesture.filter(|_| s.owner.as_deref() == Some(path));
    let proposed = gesture.as_ref().map_or(rotation, |d| d.draft);
    let painter = ui.painter().with_clip_rect(canvas);
    if let Some(drag) = &gesture {
        if s.mode == Mode::Straighten {
            painter.line_segment(
                [drag.start, drag.end],
                egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
            );
        } else {
            for i in 1..12 {
                let f = i as f32 / 12.;
                painter.line_segment(
                    [
                        egui::pos2(canvas.left() + canvas.width() * f, canvas.top()),
                        egui::pos2(canvas.left() + canvas.width() * f, canvas.bottom()),
                    ],
                    egui::Stroke::new(1_f32, egui::Color32::from_white_alpha(90)),
                );
                painter.line_segment(
                    [
                        egui::pos2(canvas.left(), canvas.top() + canvas.height() * f),
                        egui::pos2(canvas.right(), canvas.top() + canvas.height() * f),
                    ],
                    egui::Stroke::new(1_f32, egui::Color32::from_white_alpha(90)),
                );
            }
        }
    }
    widgets::overlay_badge(ui, canvas, format!("Rotation {:+.2}°", proposed.degrees));
}

#[cfg(test)]
#[path = "rotate_tool_test.rs"]
mod tests;
