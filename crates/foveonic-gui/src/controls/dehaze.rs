//! Presents Dehaze strength, automatic shadow tone, a color swatch and on-image picking.

use super::{common, sections::Group};
use crate::{
    automation, editor, help,
    multi_edit_controls::{self as panel, field, Adjustment, Target, Targets},
    preferences::EditingSection,
    widgets,
};
use eframe::egui;
use foveonic::render::Recipe;

pub(super) fn show(ui: &mut egui::Ui) -> bool {
    let selection = Targets::current(ui.ctx());
    let amount = selection.filter(|t| field::DEHAZE_AMOUNT.offered_by(t));
    let shadow = Group::new(
        selection.supporting(field::DEHAZE_SHADOW.id()),
        Recipe::dehaze_auto,
    );
    if amount.is_empty() && shadow.all.is_empty() {
        ui.disable();
        return common::section_header(ui, EditingSection::Dehaze, "Dehaze");
    }
    common::section_header(ui, EditingSection::Dehaze, "Dehaze");
    let can_pick = panel::all_defaults_ready(ui.ctx());
    widgets::parameter_group(ui, |ui| {
        let column = common::LabelColumn::new(ui);
        let mut changed = !amount.is_empty()
            && column.bound_number(
                ui,
                ("Dehaze", "Strength"),
                Adjustment::bound(&amount, field::DEHAZE_AMOUNT),
            );
        if !shadow.all.is_empty() {
            changed |= field::DEHAZE_SHADOW.show(ui, &shadow.all, |ui| {
                ui.horizontal(|ui| shadow_tone(ui, column, &shadow, can_pick))
                    .inner
            });
        }
        changed
    })
    .inner
}

fn shadow_tone(
    ui: &mut egui::Ui,
    column: common::LabelColumn,
    shadow: &Group,
    can_pick: bool,
) -> bool {
    panel::hover_labels(&column.label(ui, "Shadow tone"), color_label);
    let auto = shadow.switch_value();
    let button = widgets::auto_button(ui, auto);
    automation::choice(ui, "auto", "Shadow tone", auto, None, &button);
    panel::hover_labels(&button, |t| {
        if t.settings.dehaze_auto() {
            "Auto"
        } else {
            "Manual"
        }
        .into()
    });
    let toggle = help::attach(button, "Estimate the haze color from the whole photograph. Turn off to adjust this color manually.").clicked();
    let color = color_swatch(ui, &shadow.all);
    ui.add_enabled_ui(can_pick, |ui| {
        let active = editor::dehaze::active(ui.ctx());
        let button = widgets::icon_button(
            ui,
            "Pick haze shadow tone",
            active,
            widgets::ControlSize::Large,
        );
        widgets::eyedropper_icon(ui, &button, active);
        panel::hover_labels(&button, color_label);
        if help::control(button, "Haze shadow tone").clicked() {
            editor::dehaze::toggle(ui.ctx());
        }
    });
    if toggle {
        // Only an all-Auto selection freezes each photo's own estimate.
        panel::optional(ui.ctx(), field::DEHAZE_SHADOW, auto == Some(true));
    } else if let Some(color) = color {
        panel::set(ui.ctx(), field::DEHAZE_SHADOW, &Some(color));
    } else {
        return false;
    }
    editor::dehaze::exit(ui.ctx());
    true
}

fn color_label(target: &Target) -> String {
    target.shadow_color().map_or_else(|| "Auto".into(), hex)
}

fn hex(color: [f32; 3]) -> String {
    let [r, g, b] = color.map(egui::ecolor::gamma_u8_from_linear_f32);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// The picker edits display-encoded values. Choosing an existing color keeps its precision.
fn color_swatch(ui: &mut egui::Ui, targets: &Targets) -> Option<[f32; 3]> {
    let mut colors: Vec<_> = targets.iter().filter_map(Target::shadow_color).collect();
    let pending = colors.len() < targets.len();
    colors.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap());
    colors.dedup();
    let height = widgets::ControlSize::Large.side();
    let size = egui::vec2(2. * height, height);
    if colors.is_empty() {
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        pending_mark(ui, rect, egui::Color32::TRANSPARENT);
        panel::hover_labels(&response, color_label);
        response.on_hover_text("The automatic haze color is not available yet.");
        return None;
    }

    let mut chosen = None;
    let response = if let [color] = colors.as_slice() {
        let mut rgb = color.map(egui::ecolor::gamma_u8_from_linear_f32);
        let response = ui
            .scope(|ui| {
                ui.spacing_mut().interact_size = size;
                ui.color_edit_button_srgb(&mut rgb)
            })
            .inner;
        if response.changed() && rgb != [0; 3] {
            chosen = Some(rgb.map(egui::ecolor::linear_f32_from_gamma_u8));
        }
        response
    } else {
        let menu = widgets::menu_button(ui, egui::Button::new("").min_size(size), |ui| {
            ui.label("Apply to all photos");
            for &color in &colors {
                let label = hex(color);
                // Another estimate can insert a row between press and release.
                let row = ui
                    .push_id(color.map(f32::to_bits), |ui| {
                        widgets::menu_icon_row(ui, &label, false, |painter, rect, _| {
                            painter.rect_filled(rect, 2., display_color(color));
                        })
                    })
                    .inner;
                automation::choice(ui, "menu", &label, Some(false), None, &row);
                panel::hover_labels(&row, color_label);
                if row.clicked() {
                    chosen = Some(color);
                    ui.close();
                }
            }
        });
        let mut strip = menu.response.rect.shrink(1.);
        if pending {
            strip.max.x = strip.center().x;
        }
        let width = strip.width() / colors.len() as f32;
        for color in colors {
            strip.max.x = strip.min.x + width;
            ui.painter().rect_filled(strip, 0., display_color(color));
            strip.min.x += width;
        }
        menu.response
    };
    panel::hover_labels(&response, color_label);
    automation::button("Shadow tone", &response);
    if pending {
        let mut rect = response.rect;
        rect.min.x = rect.center().x;
        pending_mark(ui, rect, ui.visuals().panel_fill);
        response.on_hover_text(
            "Some automatic colors are unavailable. Set a manual haze color for all photos.",
        );
    } else {
        response.on_hover_text("Set a manual haze color");
    }
    chosen
}

fn display_color(color: [f32; 3]) -> egui::Color32 {
    let [r, g, b] = color.map(egui::ecolor::gamma_u8_from_linear_f32);
    egui::Color32::from_rgb(r, g, b)
}

fn pending_mark(ui: &egui::Ui, rect: egui::Rect, fill: egui::Color32) {
    let stroke = egui::Stroke::new(1_f32, ui.visuals().weak_text_color());
    ui.painter()
        .rect(rect, 2., fill, stroke, egui::StrokeKind::Inside);
    let corners = rect.shrink(0.5);
    ui.painter()
        .line_segment([corners.left_top(), corners.right_bottom()], stroke);
    ui.painter()
        .line_segment([corners.right_top(), corners.left_bottom()], stroke);
}
