//! Composes the Advanced range wheel and saved adjustment list with shared controls.

use super::common::LabelColumn;
use crate::{
    editor::{advanced_color as tool, direct_color},
    multi_edit_controls::field,
    widgets,
};
use eframe::egui;
use foveonic::render::{AdvancedColorRange, Settings, MAX_COLOR_RANGES};

pub(super) fn show(
    ui: &mut egui::Ui,
    settings: &Settings,
    range_preview: &mut Option<usize>,
) -> bool {
    let mut s = tool::state(ui.ctx());
    let mut changed = false;
    let mono = settings.is_monochrome();
    let mut ranges = settings.photographic.color_editor.advanced;
    s.selected = s.selected.min(ranges.count.saturating_sub(1));
    let selected = ranges.count > 0;
    let pointer = format!("/photographic/color_editor/advanced/{}", s.selected);
    if selected {
        let before = ranges.ranges[s.selected];
        let edited = crate::multi_edit_controls::field(ui, format!("{pointer}/hue"), |ui| {
            ui.add_enabled_ui(crate::multi_edit_controls::numeric_ready(ui.ctx()), |ui| {
                super::color_wheel::show(ui, &mut ranges.ranges[s.selected])
            })
            .inner
        });
        if edited {
            let after = ranges.ranges[s.selected];
            if before.hue != after.hue {
                crate::multi_edit_controls::assign(ui.ctx(), format!("{pointer}/hue"), after.hue);
            }
            if before.width != after.width {
                crate::multi_edit_controls::assign(
                    ui.ctx(),
                    format!("{pointer}/width"),
                    after.width,
                );
            }
            if before.saturation != after.saturation {
                crate::multi_edit_controls::assign(
                    ui.ctx(),
                    format!("{pointer}/saturation"),
                    after.saturation,
                );
            }
        }
        changed |= edited;
    } else {
        super::color_wheel::empty(ui);
    }
    let mut placeholder = AdvancedColorRange::default();
    let r = if selected {
        &mut ranges.ranges[s.selected]
    } else {
        &mut placeholder
    };
    ui.add_enabled_ui(selected, |ui| {
        let column = LabelColumn::new(ui);
        changed |= crate::multi_edit_controls::field(ui, format!("{pointer}/smoothness"), |ui| {
            column.adjustment(
                ui,
                ("Advanced Smoothness", "Smoothness"),
                &mut r.smoothness,
                0. ..=1.,
                0.2,
            )
        });
        ui.add_enabled_ui(!mono, |ui| {
            changed |=
                crate::multi_edit_controls::field(ui, format!("{pointer}/adjustment/hue"), |ui| {
                    column.adjustment(
                        ui,
                        ("Advanced Hue", "Hue"),
                        &mut r.adjustment.hue,
                        -1. ..=1.,
                        0.,
                    )
                });
            changed |= crate::multi_edit_controls::mapped_field(
                ui,
                format!("{pointer}/adjustment/saturation"),
                crate::multi_edit_controls::Mapping::Saturation,
                |ui| {
                    column.saturation_adjustment(
                        ui,
                        ("Advanced Saturation", "Saturation"),
                        &mut r.adjustment.saturation,
                    )
                },
            );
        });
        changed |= crate::multi_edit_controls::field(
            ui,
            format!("{pointer}/adjustment/lightness"),
            |ui| {
                column.adjustment(
                    ui,
                    ("Advanced Lightness", "Lightness"),
                    &mut r.adjustment.lightness,
                    -1. ..=1.,
                    0.,
                )
            },
        );
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("Advanced color edits")
        .max_height(140.)
        .show(ui, |ui| {
            ui.set_min_height(widgets::control_height(ui));
            if ranges.count == 0 {
                ui.weak("Pick a color in the photograph to create a range.");
            }
            for i in 0..ranges.count {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = widgets::MEDIUM_CONTROL_GAP;
                    changed |= crate::multi_edit_controls::field(
                        ui,
                        format!("/photographic/color_editor/advanced/{i}/hue"),
                        |ui| {
                            ui.add_enabled_ui(
                                crate::multi_edit_controls::numeric_ready(ui.ctx()),
                                |ui| {
                                    crate::multi_edit_controls::choice(
                                        ui,
                                        format!("/photographic/color_editor/advanced/{i}/enabled"),
                                        ranges.ranges[i].enabled,
                                        |ui, enabled| {
                                            widgets::checkbox_sized(
                                                ui,
                                                enabled,
                                                "",
                                                widgets::ControlSize::Medium,
                                            )
                                            .on_hover_text("Enable this edit")
                                            .changed()
                                        },
                                    )
                                },
                            )
                            .inner
                        },
                    );
                    let eye = preview_eye(ui, range_preview, i);
                    changed |= eye.changed();
                    if eye.clicked() {
                        s.selected = i;
                    }
                    let color: egui::Color32 =
                        egui::ecolor::Hsva::new(ranges.ranges[i].hue / 360., 0.65, 0.8, 1.).into();
                    widgets::swatch(ui, color, widgets::ControlSize::Medium);
                    let before_name = ranges.ranges[i].name;
                    crate::multi_edit_controls::field(
                        ui,
                        format!("/photographic/color_editor/advanced/{i}/hue"),
                        |ui| {
                            ui.add_enabled_ui(
                                crate::multi_edit_controls::numeric_ready(ui.ctx()),
                                |ui| {
                                    let _ = range_name(ui, &mut s, i, &mut ranges.ranges[i]);
                                },
                            );
                        },
                    );
                    if ranges.ranges[i].name != before_name {
                        crate::multi_edit_controls::assign(
                            ui.ctx(),
                            format!("/photographic/color_editor/advanced/{i}/name"),
                            ranges.ranges[i].name.as_str(),
                        );
                    }
                });
            }
        });
    widgets::centered_control_row(ui, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let active = direct_color::advanced_active(ui.ctx());
            let button =
                widgets::icon_button(ui, "Pick color range", active, widgets::ControlSize::Large);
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
                .add_enabled_ui(ranges.count > 0 && !crate::multi_edit_controls::different(ui.ctx(), "/photographic/color_editor/advanced"), |ui| {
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
            let remove = remove.on_disabled_hover_text("Add and remove ranges together when the selected photographs have the same existing range list.");
            if remove.clicked() {
                direct_color::exit(ui.ctx());
                let removed = s.selected;
                ranges.remove(removed);
                crate::multi_edit_controls::set(ui.ctx(), field::COLOR_RANGES, &ranges);
                *range_preview = range_preview.and_then(|i| {
                    if i == removed {
                        None
                    } else {
                        Some(i - usize::from(i > removed))
                    }
                });
                s.rename = None;
                s.selected = s.selected.min(ranges.count.saturating_sub(1));
                changed = true;
            }
            let add = ui
                .add_enabled_ui(ranges.count < MAX_COLOR_RANGES && !crate::multi_edit_controls::different(ui.ctx(), "/photographic/color_editor/advanced"), |ui| {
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
            let add = add.on_disabled_hover_text("Add and remove ranges together when the selected photographs have the same existing range list.");
            if add.clicked() {
                direct_color::exit(ui.ctx());
                s.rename = None;
                s.selected = ranges.push(AdvancedColorRange::default()).unwrap();
                crate::multi_edit_controls::set(ui.ctx(), field::COLOR_RANGES, &ranges);
                changed = true;
            }
        });
    });
    let preview = range_preview.filter(|i| *i < ranges.count);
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
            && (response.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)))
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
        state.rename = None;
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
            let mut a = Settings::default();
            a.photographic.color_editor.advanced.push(range);
            let mut b = a.clone();
            b.photographic.color_editor.advanced.ranges[0].name = "Blue sky".try_into().unwrap();
            assert!(crate::rendering::matching::same_authored_edits(&a, &b));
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
