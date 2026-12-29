//! Binds recovery switches, methods and thresholds to the photos that use them.

use super::{
    common::{self, LabelColumn},
    sections::{participant_rows, Group},
};
use crate::{
    help,
    multi_edit_controls::{field, Adjustment, Targets},
};
use eframe::egui;
use foveonic::render::{family, HighlightMode};

pub(super) fn show(ui: &mut egui::Ui) -> bool {
    let selection = Targets::current(ui.ctx());
    let switch = field::HIGHLIGHT_RESTORATION;
    let supported = selection
        .filter(|t| t.offers(switch.field.id()) || field::HIGHLIGHT_THRESHOLD.offered_by(t));
    if supported.is_empty() {
        ui.disable();
    }
    common::section_header(
        ui,
        crate::preferences::EditingSection::HighlightRecovery,
        "Highlight Recovery",
    );
    if supported.is_empty() {
        return false;
    }

    let applicable = supported.filter(|t| {
        !t.offers(switch.field.id())
            || t.camera
                .as_ref()
                .is_some_and(|m| family(m.record().family).highlights_active(&t.settings))
    });
    let eligible = applicable.supporting(switch.field.id());
    let can_toggle = !eligible.is_empty();
    let switches = if applicable.is_empty() {
        supported.supporting(switch.field.id())
    } else {
        eligible
    };
    let toggles = Group::new(switches, switch.enabled);
    let active =
        applicable.filter(|t| !t.offers(switch.field.id()) || (switch.enabled)(&t.settings));
    // When every photo bypasses recovery, preview what the switch would enable.
    let visible = if active.is_empty() {
        &toggles.all
    } else {
        &active
    };
    let threshold = visible.filter(|t| {
        field::HIGHLIGHT_THRESHOLD.offered_by(t)
            && field::highlight_mode(t) == &HighlightMode::Classic
    });
    let color = visible.filter(|t| field::highlight_mode(t) == &HighlightMode::ColorField);
    let show_headings = !threshold.is_empty() && !color.is_empty();
    let column = LabelColumn::new(ui);
    crate::widgets::parameter_group(ui, |ui| {
        let changed = ui
            .horizontal(|ui| {
                let toggled = participant_rows(ui, &toggles.all, |ui| {
                    ui.add_enabled_ui(can_toggle, |ui| {
                        let toggle =
                            column.switch(ui, "Highlights", switch.field, toggles.switch_value());
                        help::control(toggle, "Highlight correction").changed()
                    })
                    .inner
                });
                toggled
                    | ui.add_enabled_ui(!active.is_empty(), |ui| {
                        let label = toggles.all.is_empty().then(|| column.label(ui, "Method"));
                        field::HIGHLIGHT_METHOD.dropdown(ui, visible, "Highlight method", label)
                    })
                    .inner
            })
            .inner;
        changed
            | ui.add_enabled_ui(!active.is_empty(), |ui| {
                participant_rows(ui, &threshold, |ui| {
                    if show_headings {
                        ui.weak(field::highlight_label(&HighlightMode::Classic));
                    }
                    column.bound_number(
                        ui,
                        ("Highlight correction", "Threshold"),
                        Adjustment::bound(&threshold, field::HIGHLIGHT_THRESHOLD),
                    )
                }) | participant_rows(ui, &color, |ui| {
                    if show_headings {
                        ui.weak(field::highlight_label(&HighlightMode::ColorField));
                    }
                    column.bound_number(
                        ui,
                        ("Color-field highlights", "Selectivity"),
                        Adjustment::bound(&color, field::COLOR_SELECTIVITY),
                    ) | field::COLOR_FIELD_SOLVE.checkbox(ui, &color, "Global solve")
                })
            })
            .inner
    })
    .inner
}
