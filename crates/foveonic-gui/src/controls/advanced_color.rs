//! Composes the Advanced range wheel and saved adjustment list with shared controls.

use super::common::{self, LabelColumn};
use crate::{
    editor::{advanced_color as tool, direct_color},
    multi_edit_controls::{self as panel, field, Adjustment, Targets},
    widgets,
};
use eframe::egui;
#[cfg(test)]
use foveonic::render::Recipe;
use foveonic::render::{AdvancedColorRange, MAX_COLOR_RANGES};

pub(super) fn show(
    ui: &mut egui::Ui,
    targets: &Targets,
    ranges: &foveonic::render::AdvancedColorControls,
    range_preview: &mut Option<usize>,
    can_pick: bool,
) -> bool {
    let mut s = tool::state(ui.ctx());
    let mut changed = false;
    let count = ranges.count;
    s.selected = s.selected.min(count.saturating_sub(1));
    if let Some(mut after) = ranges.entries().get(s.selected).copied() {
        let wheel = ui.push_id(s.selected, |ui| super::color_wheel::show(ui, &mut after));
        panel::hover_participants(&wheel.response);
        if wheel.inner {
            field::RangeEdit::Selection {
                hue: after.hue,
                width: after.width,
                saturation: after.saturation,
            }
            .apply(ui.ctx(), targets, s.selected);
            changed = true;
        }
    } else {
        super::color_wheel::empty(ui);
    }
    ui.add_enabled_ui(count > 0, |ui| {
        let column = LabelColumn::new(ui);
        changed |= common::draw_adjustment(
            ui,
            Adjustment::bound(targets, field::smoothness(s.selected)),
            "Advanced Smoothness",
            Some(f64::from(AdvancedColorRange::default().smoothness)),
            column.row_controls("Smoothness"),
        )
        .1
        .changed;
        changed |= super::color_editor::hsl(ui, targets, field::ColorRange::Advanced(s.selected));
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("Advanced color edits")
        .max_height(140.)
        .show(ui, |ui| {
            ui.set_min_height(widgets::control_height(ui));
            if count == 0 {
                ui.weak("Pick a color in the photograph to create a range.");
            }
            for (i, range) in ranges.entries().iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = widgets::MEDIUM_CONTROL_GAP;
                    let mut checked = range.enabled;
                    let response =
                        widgets::checkbox_sized(ui, &mut checked, "", widgets::ControlSize::Medium)
                            .on_hover_text("Enable this edit");
                    panel::hover_participants(&response);
                    if response.changed() {
                        field::RangeEdit::Enabled(checked).apply(ui.ctx(), targets, i);
                        changed = true;
                    }
                    let eye = preview_eye(ui, range_preview, i);
                    changed |= eye.changed();
                    if eye.clicked() {
                        s.selected = i;
                    }
                    let color = egui::ecolor::Hsva::new(range.hue / 360., 0.65, 0.8, 1.).into();
                    widgets::swatch(ui, color, widgets::ControlSize::Medium);
                    let mut display = *range;
                    let response = range_name(ui, &mut s, i, &mut display);
                    panel::hover_participants(&response);
                    if display.name != range.name {
                        field::RangeEdit::Name(display.name.as_str()).apply(ui.ctx(), targets, i);
                    }
                });
            }
        });
    widgets::centered_control_row(ui, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let active = direct_color::advanced_active(ui.ctx());
            let button = ui
                .add_enabled_ui(can_pick, |ui| {
                    widgets::icon_button(
                        ui,
                        "Pick color range",
                        active,
                        widgets::ControlSize::Large,
                    )
                })
                .inner;
            widgets::eyedropper_icon(ui, &button, active);
            if button
                .on_hover_text(
                    "Click a color and drag to adjust it. Release to return to navigation.",
                )
                .clicked()
            {
                direct_color::toggle_advanced(ui.ctx());
            }
            let remove = ui
                .add_enabled_ui(count > 0, |ui| {
                    widgets::icon_button(
                        ui,
                        "Delete color range",
                        false,
                        widgets::ControlSize::Large,
                    )
                })
                .inner;
            ui.painter().text(
                remove.rect.center(),
                egui::Align2::CENTER_CENTER,
                "−",
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            );
            if remove.clicked() {
                direct_color::exit(ui.ctx());
                let removed = s.selected;
                field::remove_range(ui.ctx(), removed);
                *range_preview = range_preview.and_then(|i| {
                    if i == removed {
                        None
                    } else {
                        Some(i - usize::from(i > removed))
                    }
                });
                s.rename = None;
                s.selected = s.selected.min(count.saturating_sub(2));
                changed = true;
            }
            let add = ui
                .add_enabled_ui(count < MAX_COLOR_RANGES, |ui| {
                    widgets::icon_button(ui, "Add color range", false, widgets::ControlSize::Large)
                })
                .inner;
            ui.painter().text(
                add.rect.center(),
                egui::Align2::CENTER_CENTER,
                "+",
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            );
            if add.clicked() {
                direct_color::exit(ui.ctx());
                s.rename = None;
                s.selected = count;
                field::add_range(ui.ctx());
                changed = true;
            }
        });
    });
    let preview = range_preview.filter(|i| *i < count);
    changed |= preview != *range_preview;
    *range_preview = preview;

    tool::store(ui.ctx(), s);
    changed
}

fn range_name(
    ui: &mut egui::Ui,
    state: &mut tool::State,
    index: usize,
    range: &mut AdvancedColorRange,
) -> egui::Response {
    if let Some(rename) = state.rename.as_mut().filter(|rename| rename.index == index) {
        let width = ui.available_width();
        let margin = egui::Margin::symmetric(ui.spacing().button_padding.x.round() as i8, 1);
        let response = ui.add(
            egui::TextEdit::singleline(&mut rename.text)
                .font(egui::TextStyle::Body)
                .margin(margin)
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(width)
                .min_size(egui::vec2(width, widgets::ControlSize::Medium.side()))
                .id_salt(("range name", index))
                .char_limit(foveonic::render::MAX_COLOR_RANGE_NAME_CHARS),
        );
        let first_frame = std::mem::take(&mut rename.focus);
        if first_frame {
            response.request_focus();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            state.rename = None;
        } else if !first_frame
            && (response.lost_focus()
                || response.clicked_elsewhere()
                || ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            let rename = state.rename.take().unwrap();
            // This is metadata only. The existing sidecar change detector saves
            // it, while no image-edit signal schedules another render.
            range.name = rename.text.trim().try_into().expect("bounded range name");
        }
        return response;
    }
    let label = if range.name.is_empty() {
        format!("Range {}", index + 1)
    } else {
        range.name.to_string()
    };
    let response = widgets::selectable_row(
        ui,
        &label,
        state.selected == index,
        widgets::ControlSize::Medium,
    )
    .on_hover_text("Double-click to rename");
    if response.clicked() {
        direct_color::exit(ui.ctx());
        state.selected = index;
    }
    if response.double_clicked() {
        state.rename = Some(tool::Rename {
            index,
            text: label,
            focus: true,
        });
    }
    response
}

fn preview_eye(ui: &mut egui::Ui, preview: &mut Option<usize>, index: usize) -> egui::Response {
    let active = *preview == Some(index);
    let mut response =
        widgets::eye_button(ui, "View color range", active).on_hover_text(if active {
            "Stop viewing this range"
        } else {
            "View this color range"
        });
    if response.clicked() {
        *preview = (!active).then_some(index);
        response.mark_changed();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;
    fn event(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        }
    }
    fn frame(
        ctx: &egui::Context,
        state: &mut tool::State,
        range: &mut AdvancedColorRange,
        time: f64,
        events: Vec<egui::Event>,
    ) -> (egui::Response, egui::Response) {
        let mut result = None;
        let _ = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(420., 300.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let name = range_name(ui, state, 0, range);
                        let other = ui.button("Other control");
                        result = Some((name, other));
                    });
                },
            )
            .discard_textures();
        result.unwrap()
    }
    #[test]
    fn double_click_renames_and_enter_or_click_away_commits() {
        for click_away in [false, true] {
            let ctx = egui::Context::default();
            crate::widgets::install_style(&ctx);
            let mut state = tool::State::default();
            let mut range = AdvancedColorRange::default();
            let position = frame(&ctx, &mut state, &mut range, 0., vec![])
                .0
                .rect
                .center();
            for (time, pressed) in [(0.1, true), (0.15, false), (0.2, true), (0.25, false)] {
                frame(
                    &ctx,
                    &mut state,
                    &mut range,
                    time,
                    vec![
                        egui::Event::PointerMoved(position),
                        event(position, pressed),
                    ],
                );
            }
            assert!(state.rename.is_some());
            frame(&ctx, &mut state, &mut range, 0.3, vec![]);
            state.rename.as_mut().unwrap().text = "Sky".into();
            let (_, other) = frame(&ctx, &mut state, &mut range, 0.4, vec![]);
            let events = if click_away {
                vec![
                    egui::Event::PointerMoved(other.rect.center()),
                    event(other.rect.center(), true),
                ]
            } else {
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }]
            };
            frame(&ctx, &mut state, &mut range, 0.5, events);
            assert_eq!(range.name.as_str(), "Sky");
            assert!(state.rename.is_none());
            let mut a = Recipe::default();
            a.photographic.color_editor.advanced.push(range);
            let mut b = a.clone();
            b.photographic.color_editor.advanced.ranges[0].name = "Blue sky".try_into().unwrap();
            assert!(crate::rendering::matching::same_recipe(&a, &b));
        }
    }
    #[test]
    fn preview_eyes_are_exclusive_and_toggle_back_to_none() {
        let ctx = egui::Context::default();
        let mut preview = None;
        let mut draw = |time, events| {
            let mut rects = Vec::new();
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(420., 300.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            for index in 0..2 {
                                rects.push(preview_eye(ui, &mut preview, index).rect);
                            }
                        });
                    },
                )
                .discard_textures();
            (rects, preview)
        };
        let (rects, value) = draw(0., vec![]);
        assert_eq!(value, None);
        for (step, (index, expected)) in [(0, Some(0)), (1, Some(1)), (1, None)]
            .into_iter()
            .enumerate()
        {
            let p = rects[index].center();
            let time = 1. + step as f64;
            draw(time, vec![egui::Event::PointerMoved(p), event(p, true)]);
            assert_eq!(draw(time + 0.1, vec![event(p, false)]).1, expected);
        }
    }
}
