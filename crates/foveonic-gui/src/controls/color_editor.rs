//! Selects color ranges for shared linear Hue, Saturation and Lightness adjustments.
use super::{
    common::{self, LabelColumn},
    sections::Group,
};
use crate::multi_edit_controls::{
    self as panel,
    field::{self, Channel, ColorRange},
    Adjustment, Targets,
};
use crate::preferences::EditingSection;
use eframe::egui;
use foveonic::render::{ColorEditorControls, Recipe};

const COLORS: [[u8; 3]; 8] = [
    [176, 72, 87],
    [190, 122, 61],
    [184, 171, 63],
    [104, 172, 69],
    [93, 180, 179],
    [66, 105, 178],
    [127, 55, 171],
    [177, 76, 144],
];

/// The Color Range tool. `range_preview` is the viewed Advanced range, which
/// only the Advanced list shows.
pub(super) fn show(ui: &mut egui::Ui, range_preview: &mut Option<usize>) -> bool {
    let switch = field::COLOR_EDITOR_ENABLED;
    let selection = Targets::current(ui.ctx());
    let group = Group::for_switch(&selection, &switch);
    if group.all.is_empty() {
        ui.disable();
        return common::section_header(ui, EditingSection::ColorEditor, "Color Range");
    }
    let mut state = crate::editor::advanced_color::state(ui.ctx());
    let previous = state.advanced;
    let single = selection.single();
    let mut changed = group.all.show(ui, |ui| {
        common::section_switch_with(
            ui,
            EditingSection::ColorEditor,
            "Color Range",
            switch.field,
            group.switch_value(),
            |ui, _| modes(ui, &mut state, group.enabled(), single.is_some()),
        )
    });
    let advanced = displayed(ui, previous, state.advanced);
    crate::editor::advanced_color::store(ui.ctx(), state);
    let visible = group.visible();
    let can_pick = crate::editor::direct_color::can_pick(
        advanced,
        panel::all_defaults_ready(ui.ctx()),
        selection.iter().map(|t| Some(&t.settings)),
    );
    changed |= visible.show(ui, |ui| {
        ui.add_enabled_ui(group.enabled(), |ui| {
            if let Some(photo) = single.filter(|_| advanced) {
                field::COLOR_RANGES.show(ui, visible, |ui| {
                    super::advanced_color::show(
                        ui,
                        visible,
                        &photo.settings.photographic.color_editor.advanced,
                        range_preview,
                        can_pick,
                    )
                })
            } else {
                let cleared = range_preview.take().is_some();
                basic(ui, visible, can_pick) || cleared
            }
        })
        .inner
    });
    changed
}

// When press and release arrive together the outgoing editor still needs
// its focus-loss event. Otherwise the press already committed its draft.
fn displayed<T>(ui: &egui::Ui, previous: T, current: T) -> T {
    if ui.input(|i| i.pointer.primary_pressed() && i.pointer.primary_released()) {
        previous
    } else {
        current
    }
}

fn basic(ui: &mut egui::Ui, visible: &Targets, can_pick: bool) -> bool {
    let (mut selected, picked) = crate::editor::direct_color::selection(ui.ctx());
    let picking = crate::editor::direct_color::dragging(ui.ctx()) && picked.iter().any(|w| *w > 0.);
    let count = ColorEditorControls::LABELS.len() as f32;
    let gaps = (count - 1.) * ui.spacing().item_spacing.x;
    let padding = 2. * f32::from(crate::widgets::BUTTON_GROUP_MARGIN);
    let available = ui.available_width();
    let side = ((available - padding - gaps) / count)
        .min(ui.spacing().interact_size.y)
        .max(12.);
    let width = count * side + gaps + padding;
    ui.horizontal(|ui| {
        ui.add_space(((available - width) * 0.5).max(0.));
        ui.allocate_ui_with_layout(
            egui::vec2(width, side + padding),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                crate::widgets::button_group(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (index, label) in ColorEditorControls::LABELS.into_iter().enumerate() {
                            let (rect, response) = ui
                                .allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
                            if response.clicked() {
                                crate::editor::direct_color::select(ui.ctx(), index);
                                selected = displayed(ui, selected, index);
                            }
                            let visuals =
                                ui.style().interact_selectable(&response, selected == index);
                            let border = if selected == index {
                                egui::Stroke::new(2_f32, egui::Color32::WHITE)
                            } else {
                                visuals.bg_stroke
                            };
                            ui.painter().rect(
                                rect,
                                3.,
                                visuals.bg_fill,
                                border,
                                egui::StrokeKind::Inside,
                            );
                            let fill = rect.shrink(3.);
                            if picking && picked.get(index).is_none_or(|w| *w == 0.) {
                                // Keep only the affected swatches colored during the gesture.
                            } else if index < COLORS.len() {
                                ui.painter().rect_filled(
                                    fill,
                                    2.,
                                    egui::Color32::from_rgb(
                                        COLORS[index][0],
                                        COLORS[index][1],
                                        COLORS[index][2],
                                    ),
                                );
                            } else {
                                for (k, color) in COLORS.into_iter().enumerate() {
                                    let stripe = egui::Rect::from_min_max(
                                        egui::pos2(
                                            fill.left()
                                                + fill.width() * k as f32 / COLORS.len() as f32,
                                            fill.top(),
                                        ),
                                        egui::pos2(
                                            fill.left()
                                                + fill.width() * (k + 1) as f32
                                                    / COLORS.len() as f32,
                                            fill.bottom(),
                                        ),
                                    );
                                    ui.painter().rect_filled(
                                        stripe,
                                        0.,
                                        egui::Color32::from_rgb(color[0], color[1], color[2]),
                                    );
                                }
                            }
                            response.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::Role::Button,
                                    ui.is_enabled(),
                                    selected == index,
                                    label,
                                )
                            });
                            response.on_hover_text(label);
                        }
                    });
                })
            },
        );
    });
    let range = if selected == COLORS.len() {
        ColorRange::Master
    } else {
        ColorRange::Band(selected)
    };
    let changed = hsl(ui, visible, range);
    ui.add_enabled_ui(can_pick, crate::editor::direct_color::button);
    if visible.iter().all(|t| t.settings.is_monochrome()) {
        ui.weak("Lightness uses the original subject colors.");
    }
    changed
}

pub(super) fn hsl(ui: &mut egui::Ui, visible: &Targets, range: ColorRange) -> bool {
    let column = LabelColumn::new(ui);
    let color = Group::new(visible.clone(), |s: &Recipe| !s.is_monochrome());
    let advanced = matches!(range, ColorRange::Advanced(_));
    let mut changed = false;
    for (channel, label, basic_help, advanced_help) in [
        (Channel::Hue, "Hue", "Color Range Hue", "Advanced Hue"),
        (
            Channel::Saturation,
            "Saturation",
            "Color Range Saturation",
            "Advanced Saturation",
        ),
        (
            Channel::Lightness,
            "Lightness",
            "Color Range Lightness",
            "Advanced Lightness",
        ),
    ] {
        let shared = matches!(channel, Channel::Lightness);
        let targets = if shared { visible } else { color.visible() };
        let row = Adjustment::bound(targets, channel.amount(range));
        changed |= ui
            .add_enabled_ui(shared || color.enabled(), |ui| {
                common::draw_adjustment(
                    ui,
                    row,
                    if advanced { advanced_help } else { basic_help },
                    advanced.then_some(0.),
                    column.row_controls(label),
                )
                .1
                .changed
            })
            .inner;
    }
    changed
}

fn modes(
    ui: &mut egui::Ui,
    state: &mut crate::editor::advanced_color::State,
    enabled: bool,
    single: bool,
) {
    ui.add_enabled_ui(enabled, |ui| {
        crate::widgets::button_group(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = crate::widgets::MEDIUM_CONTROL_GAP;
                for (advanced, label) in [(false, "Basic"), (true, "Advanced")] {
                    let label = if advanced {
                        crate::widgets::fitting_button_label(
                            ui,
                            label,
                            "Adv.",
                            ui.available_width()
                                - crate::sections::EDITING_ACTIONS_WIDTH
                                - ui.spacing().item_spacing.x,
                        )
                    } else {
                        label
                    };
                    if ui
                        .add_enabled_ui(!advanced || single, |ui| {
                            crate::widgets::button_sized(
                                ui,
                                label,
                                state.advanced == advanced,
                                crate::widgets::ControlSize::Medium,
                            )
                        })
                        .inner
                        .on_disabled_hover_text(crate::editor::ONE_PHOTO_ONLY)
                        .clicked()
                        && state.advanced != advanced
                    {
                        state.advanced = advanced;
                        crate::editor::direct_color::exit(ui.ctx());
                    }
                }
            });
        });
    });
}
