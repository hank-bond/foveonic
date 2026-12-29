//! Paints one track for the selection and measures displacement from the press.
use crate::number::{clicks, Click};
use crate::{Automatic, Gesture};
/// A slider handle's radius. It insets the track at both ends, and presses
/// within it of a handle grab the handle instead of moving it.
pub const HANDLE_RADIUS: f32 = 6.;
const TRACK_HEIGHT: f32 = 6.;
/// The automatic mark reaches this far above and below the track.
const AUTOMATIC_MARK_OVERHANG: f32 = 3.;
pub const AUTOMATIC_MARK_WIDTH: f32 = 2.;

/// Preserve the press scale while values move and handles merge.
#[derive(Clone)]
struct Drag {
    start_x: f32,
    bounds: [f64; 2],
    jump: f64,
}

/// Shows the photos' values as a range that collapses to one handle when they
/// agree. A press outside the range moves the nearer handle there and every
/// photo by the same offset, so with one photo it is an ordinary slider; a
/// press inside the range or on a handle grabs it. A drag then shifts every
/// photo by the pointer's travel, and a double-click resets. Changes snap to
/// `step`, or else to round values within a pixel, like egui's slider.
pub fn track(
    ui: &mut egui::Ui,
    extent: Option<[f64; 2]>,
    bounds: [f64; 2],
    step: Option<f64>,
    automatic: Option<Automatic>,
) -> (egui::Response, Option<Gesture>) {
    let mark = automatic.unwrap_or_default();
    let [low, high] = extent.unwrap_or_default();
    // Sensing only drags lets a press move the value at once; sensing clicks too
    // would make egui wait to tell a click from a drag.
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.spacing().slider_width, ui.spacing().interact_size.y),
        // The adjacent value box owns keyboard adjustments for this row.
        egui::Sense::DRAG,
    );
    // A complete click within one frame never becomes an egui drag.
    let pressed = ui.input(|i| i.pointer.primary_pressed())
        && (ui.ctx().is_being_dragged(response.id)
            || (response.hovered() && ui.input(|i| i.pointer.primary_clicked())));
    let drag_id = response.id.with("drag");
    if pressed {
        ui.data_mut(|d| d.remove::<Drag>(drag_id));
    }
    let bounds = if response.dragged() && !pressed {
        ui.data(|d| d.get_temp::<Drag>(drag_id))
            .map_or(bounds, |drag| drag.bounds)
    } else {
        bounds
    };
    let span = bounds[1] - bounds[0];
    response.widget_info(|| match extent {
        Some([lo, hi]) if lo == hi => egui::WidgetInfo::slider(ui.is_enabled(), lo, ""),
        Some(_) => egui::WidgetInfo::labeled(egui::Role::Slider, ui.is_enabled(), "Multi"),
        None => egui::WidgetInfo::labeled(egui::Role::Slider, false, "Pending"),
    });
    let track = egui::Rect::from_center_size(
        rect.center(),
        egui::vec2((rect.width() - 2. * HANDLE_RADIUS).max(1.), TRACK_HEIGHT),
    );
    // A legal amount can be outside the visible track. Only clip its position.
    let x = |v: f64| {
        if span == 0. {
            track.center().x
        } else {
            track.left() + ((v - bounds[0]) / span).clamp(0., 1.) as f32 * track.width()
        }
    };
    let value_at = |pos_x: f32| f64::from((pos_x - track.left()) / track.width()) * span;
    let half_pixel = span / f64::from(track.width()) * 0.5;
    let snap = |delta: f64| match step {
        Some(step) => (delta / step).round() * step,
        None => egui::emath::smart_aim::best_in_range_f64(delta - half_pixel, delta + half_pixel),
    };
    let color = ui.style().interact(&response).fg_stroke.color;
    let rounding = TRACK_HEIGHT / 2.;
    ui.painter()
        .rect_filled(track, rounding, crate::slider_track_fill(ui.visuals()));
    if extent.is_some() {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x(low), track.top()),
                egui::pos2(x(high), track.bottom()),
            ),
            rounding,
            ui.visuals().selection.bg_fill,
        );
    }
    let selected = ui.visuals().selection;
    if let Some(v) = mark.mark {
        let x = x(v);
        ui.painter().vline(
            x,
            track.y_range().expand(AUTOMATIC_MARK_OVERHANG),
            egui::Stroke::new(AUTOMATIC_MARK_WIDTH, selected.stroke.color),
        );
    }
    let (fill, color) = if mark.on {
        (selected.bg_fill, selected.stroke.color)
    } else {
        (ui.visuals().widgets.inactive.bg_fill, color)
    };
    let handles: &[f64] = if extent.is_none() {
        &[]
    } else if x(low) == x(high) {
        &[low]
    } else {
        &[low, high]
    };
    for &v in handles {
        ui.painter().circle(
            egui::pos2(x(v), track.center().y),
            HANDLE_RADIUS,
            fill,
            egui::Stroke::new(1_f32, color),
        );
    }
    let (auto_press, click) = clicks(&response, automatic.is_some());
    let change = if auto_press && pressed {
        Some(Gesture::ToggleAuto)
    } else if click == Click::Reset {
        Some(Gesture::Reset)
    } else if extent.is_none() {
        // Taking the track discards the box draft even while the amount is pending.
        pressed.then_some(Gesture::Drag {
            started: true,
            offset: None,
        })
    } else if pressed {
        ui.input(|i| {
            i.pointer
                .press_origin()
                .or_else(|| i.pointer.interact_pos())
        })
        .map(|pos| {
            let jump = if pos.x < x(low) - HANDLE_RADIUS || pos.x > x(high) + HANDLE_RADIUS {
                let target = (bounds[0] + value_at(pos.x)).clamp(bounds[0], bounds[1]);
                snap(target - if target < low { low } else { high })
            } else {
                0.
            };
            ui.data_mut(|d| {
                d.insert_temp(
                    drag_id,
                    Drag {
                        start_x: pos.x,
                        bounds,
                        jump,
                    },
                )
            });
            Gesture::Drag {
                started: true,
                offset: Some(jump),
            }
        })
    } else if response.dragged() {
        response.interact_pointer_pos().and_then(|pos| {
            let drag = ui.data(|d| d.get_temp::<Drag>(drag_id))?;
            Some(Gesture::Drag {
                started: false,
                offset: Some(drag.jump + snap(value_at(pos.x) - value_at(drag.start_x))),
            })
        })
    } else {
        None
    };
    if response.drag_stopped() {
        ui.data_mut(|d| d.remove::<Drag>(drag_id));
    }
    (response, change)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Draw a slider for `values` in [0, 1] with these events and return its rect and change.
    fn slider_frame(
        ctx: &egui::Context,
        values: &[f64],
        events: Vec<egui::Event>,
    ) -> (egui::Rect, Option<Gesture>) {
        stepped_slider_frame(ctx, values, None, events)
    }
    fn stepped_slider_frame(
        ctx: &egui::Context,
        values: &[f64],
        step: Option<f64>,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, Option<Gesture>) {
        let mut out = (egui::Rect::NOTHING, None);
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let extent = values
                        .iter()
                        .copied()
                        .map(|v| [v, v])
                        .reduce(|[lo, hi], [v, _]| [lo.min(v), hi.max(v)]);
                    let (response, change) = track(ui, extent, [0., 1.], step, None);
                    out = (response.rect, change);
                });
            },
        )
        .textures_delta
        .clear();
        out
    }
    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    /// The track position of `value`, matching the slider's 6-point inset.
    fn at(rect: egui::Rect, value: f32) -> egui::Pos2 {
        egui::pos2(
            rect.left() + 6. + (rect.width() - 12.) * value,
            rect.center().y,
        )
    }
    fn relative(change: Option<Gesture>) -> f64 {
        match change {
            Some(Gesture::Drag {
                offset: Some(offset),
                ..
            }) => offset,
            other => panic!("expected a relative change, got {other:?}"),
        }
    }

    #[test]
    fn a_press_moves_the_nearer_handle_at_once_and_every_photo_by_that_offset() {
        let ctx = egui::Context::default();
        let (rect, _) = slider_frame(&ctx, &[0.5], vec![]);
        let press = at(rect, 0.9);
        let (_, change) = slider_frame(
            &ctx,
            &[0.5],
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        assert!(
            (relative(change) - 0.4).abs() < 1e-3,
            "one photo jumps on press"
        );
        slider_frame(&ctx, &[0.9], vec![button(press, false)]);

        let range = [0.2, 0.6];
        let low_press = at(rect, 0.1);
        let (_, change) = slider_frame(
            &ctx,
            &range,
            vec![
                egui::Event::PointerMoved(low_press),
                button(low_press, true),
            ],
        );
        assert!(
            (relative(change) + 0.1).abs() < 1e-3,
            "the low handle is nearer, so every photo moves down by its offset"
        );
        let moved = at(rect, 0.3);
        let (_, change) = slider_frame(&ctx, &[0.1, 0.5], vec![egui::Event::PointerMoved(moved)]);
        assert!(
            (relative(change) - 0.1).abs() < 1e-3,
            "the drag includes the initial jump"
        );
        slider_frame(&ctx, &[0.3, 0.7], vec![button(moved, false)]);
    }

    #[test]
    fn an_outlying_handle_moves_to_the_press_position() {
        let ctx = egui::Context::default();
        let (rect, _) = slider_frame(&ctx, &[1.25], vec![]);
        let press = at(rect, 0.5);
        let (_, change) = slider_frame(
            &ctx,
            &[1.25],
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        assert!((relative(change) + 0.75).abs() < 1e-3);
    }

    #[test]
    fn a_stepped_press_closer_than_half_a_step_changes_nothing() {
        let ctx = egui::Context::default();
        let slider = |events| stepped_slider_frame(&ctx, &[0.5], Some(0.25), events);
        let (rect, _) = slider(vec![]);
        let press = at(rect, 0.6);
        let (_, change) = slider(vec![egui::Event::PointerMoved(press), button(press, true)]);
        assert_eq!(relative(change), 0.);
    }

    #[test]
    fn a_press_inside_the_range_or_on_a_handle_does_not_move_it() {
        // A fresh context per case, so the two presses are not a double-click.
        for (values, point) in [(&[0.2, 0.6][..], 0.4), (&[0.5][..], 0.5)] {
            let ctx = egui::Context::default();
            let (rect, _) = slider_frame(&ctx, values, vec![]);
            let press = at(rect, point);
            let (_, change) = slider_frame(
                &ctx,
                values,
                vec![egui::Event::PointerMoved(press), button(press, true)],
            );
            assert_eq!(relative(change), 0.);
            let (_, change) = slider_frame(&ctx, values, vec![button(press, false)]);
            assert!(change.is_none(), "{values:?} released at {point}");
        }
    }

    #[test]
    fn a_drag_shifts_every_photo_from_the_press_and_a_double_click_resets() {
        let ctx = egui::Context::default();
        let (rect, _) = slider_frame(&ctx, &[0.5], vec![]);
        let start = at(rect, 0.5);
        slider_frame(
            &ctx,
            &[0.5],
            vec![egui::Event::PointerMoved(start), button(start, true)],
        );
        let (_, change) =
            slider_frame(&ctx, &[0.5], vec![egui::Event::PointerMoved(at(rect, 0.7))]);
        assert!(
            (relative(change) - 0.2).abs() < 1e-3,
            "the drag moves by its travel"
        );
        slider_frame(&ctx, &[0.7], vec![button(at(rect, 0.7), false)]);
        let point = at(rect, 0.7);
        slider_frame(&ctx, &[0.7], vec![button(point, true)]);
        slider_frame(&ctx, &[0.7], vec![button(point, false)]);
        slider_frame(&ctx, &[0.7], vec![button(point, true)]);
        let (_, change) = slider_frame(&ctx, &[0.7], vec![button(point, false)]);
        assert!(matches!(change, Some(Gesture::Reset)));
    }
}
