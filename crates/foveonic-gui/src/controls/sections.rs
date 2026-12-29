//! Arranges supported editing tools without changing their processing or saved image settings.
use super::common;
use crate::{
    multi_edit_controls::{self as panel, Targets},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::render::Recipe;

/// A switch addresses everyone who has it. Child rows edit the enabled subset.
/// If everyone bypasses the group, keep its configured values visible but disabled.
pub(super) struct Group {
    pub(super) all: Targets,
    pub(super) active: Targets,
}

impl Group {
    pub(super) fn for_switch(selection: &Targets, switch: &panel::Switch) -> Self {
        Self::new(selection.supporting(switch.field.id()), switch.enabled)
    }

    pub(super) fn new(all: Targets, enabled: impl Fn(&Recipe) -> bool) -> Self {
        let active = all.matching(enabled);
        Self { all, active }
    }

    pub(super) fn visible(&self) -> &Targets {
        if self.active.is_empty() {
            &self.all
        } else {
            &self.active
        }
    }

    pub(super) fn switch_value(&self) -> Option<bool> {
        let mixed = self.enabled() && self.active.len() < self.all.len();
        (!mixed).then_some(self.enabled())
    }

    pub(super) fn enabled(&self) -> bool {
        !self.active.is_empty()
    }
}

pub(super) fn section(
    ui: &mut egui::Ui,
    section: EditingSection,
    label: &str,
    switch: panel::Switch,
    draw: impl FnOnce(&mut egui::Ui, &Group) -> bool,
) -> bool {
    let selection = Targets::current(ui.ctx());
    let group = Group::for_switch(&selection, &switch);
    if group.all.is_empty() {
        ui.disable();
        return common::section_header(ui, section, label);
    }
    group.all.show(ui, |ui| {
        let changed = common::section_switch_with(
            ui,
            section,
            label,
            switch.field,
            group.switch_value(),
            |_, _| {},
        );
        changed | participant_rows(ui, group.visible(), |ui| draw(ui, &group))
    })
}

/// Narrow the current selection before asking the widget for values, bounds or edits.
pub(super) fn participant_rows(
    ui: &mut egui::Ui,
    group: &Targets,
    draw: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    if group.is_empty() {
        return false;
    }
    group.show(ui, draw)
}

/// Keep expansion across photos. The enclosed controls still belong to the selection.
pub(super) fn disclosure(ui: &mut egui::Ui, label: &str, contents: impl FnOnce(&mut egui::Ui)) {
    let id = egui::Id::unique(("editing disclosure", label));
    let selection = ui.scope_id();
    ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
        crate::widgets::disclosure(ui, egui::CollapsingHeader::new(label), |ui| {
            ui.push_id(selection, contents);
        });
    });
}

struct Placement {
    section: EditingSection,
    body: egui::Rect,
    divider: egui::Rect,
}

/// Hidden tools retain their order, but a drop must change the visible layout.
fn reordered(
    order: &[EditingSection],
    available: &[EditingSection],
    source: EditingSection,
    target: EditingSection,
    after: bool,
) -> Option<Vec<EditingSection>> {
    let mut next = order.to_vec();
    crate::editor::move_section(&mut next, source, target, after);
    let visible = |s: &&EditingSection| available.contains(s);
    if order.iter().filter(visible).eq(next.iter().filter(visible)) {
        None
    } else {
        Some(next)
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    order: &mut Vec<EditingSection>,
    range_preview: &mut Option<usize>,
    library: &crate::editor::Library,
) -> bool {
    ui.push_id(panel::selection_id(ui.ctx()), |ui| {
        let changed = common::rendering_controls(ui) | super::camera::color_mode(ui);
        let mix = crate::mixer::participants(ui.ctx());
        let available: Vec<_> = EditingSection::ALL
            .into_iter()
            .filter(|section| *section != EditingSection::Mix || !mix.is_empty())
            .collect();
        changed
            | arrange(
                ui,
                order,
                &available,
                library,
                |ui, section| match section {
                    EditingSection::HighlightRecovery => super::highlights::show(ui),
                    EditingSection::WhiteBalance => super::camera::white_balance(ui),
                    EditingSection::Mix => crate::mixer::show(ui, &mix),
                    EditingSection::Tone => super::tone::show(ui),
                    EditingSection::Saturation => super::saturation::show(ui),
                    EditingSection::Noise => super::noise::show(ui),
                    EditingSection::Detail => super::noise::detail(ui),
                    EditingSection::Sharpening => super::sharpening::show(ui),
                    EditingSection::Dehaze => super::dehaze::show(ui),
                    EditingSection::ColorEditor => super::color_editor::show(ui, range_preview),
                },
            )
    })
    .inner
}

fn arrange(
    ui: &mut egui::Ui,
    order: &mut Vec<EditingSection>,
    available: &[EditingSection],
    library: &crate::editor::Library,
    mut draw: impl FnMut(&mut egui::Ui, EditingSection) -> bool,
) -> bool {
    let mut changed = false;
    let mut placements = Vec::new();
    let spacing = ui.spacing().item_spacing.y;
    let gap = crate::widgets::section_spacing(ui);
    for section in order.iter().copied().filter(|s| available.contains(s)) {
        ui.spacing_mut().item_spacing.y = gap;
        let divider = ui.add(egui::Separator::default().spacing(0.)).rect;
        let response = ui.push_id(section, |ui| {
            ui.spacing_mut().item_spacing.y = spacing;
            let changed = draw(ui, section);
            crate::editor::header(
                ui,
                crate::editor::Scope::Tool(section),
                ui.min_rect(),
                library,
            );
            changed
        });
        ui.spacing_mut().item_spacing.y = spacing;
        changed |= response.inner;
        placements.push(Placement {
            section,
            body: response.response.rect,
            divider,
        });
    }
    if let (Some(source), Some(pointer), Some(first), Some(last)) = (
        egui::DragAndDrop::payload::<EditingSection>(ui.ctx()),
        ui.input(|i| i.pointer.hover_pos()),
        placements.first(),
        placements.last(),
    ) {
        let zone = placements
            .iter()
            .fold(first.divider, |rect, p| rect.union(p.body).union(p.divider));
        if zone.contains(pointer) && available.contains(&source) {
            let slot = placements
                .iter()
                .position(|p| pointer.y < p.body.center().y);
            let (target, after, y) = match slot {
                Some(index) => (
                    placements[index].section,
                    false,
                    placements[index].divider.center().y,
                ),
                None => (last.section, true, last.body.bottom()),
            };
            if let Some(next) = reordered(order, available, *source, target, after) {
                if crate::sections::drop_editing(ui, zone, y).is_some() {
                    *order = next;
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    changed
}

#[cfg(test)]
#[path = "sections_test.rs"]
mod tests;
