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

    pub(super) fn enabled(&self) -> bool {
        !self.active.is_empty()
    }
}

pub(super) fn section(
    ui: &mut egui::Ui,
    section: EditingSection,
    label: &str,
    switch: panel::Field<bool>,
    enabled: impl Fn(&Recipe) -> bool,
    draw: impl FnOnce(&mut egui::Ui, &Group, usize) -> bool,
) -> bool {
    let selection = Targets::current(ui.ctx());
    let group = Group::new(selection.supporting(switch.id()), enabled);
    if group.all.is_empty() {
        ui.disable();
        return common::section_header(ui, section, label, None);
    }
    let mixed = group.enabled() && group.active.len() < group.all.len();
    group.all.show(ui, |ui| {
        let changed = common::section_switch_with(
            ui,
            section,
            label,
            switch,
            (!mixed).then_some(group.enabled()),
            |ui, _| {
                count(ui, &group.all, selection.len());
            },
        );
        changed
            | participant_rows(ui, group.visible(), selection.len(), |ui| {
                draw(ui, &group, selection.len())
            })
    })
}

fn count(ui: &mut egui::Ui, group: &Targets, total: usize) {
    if group.len() < total {
        ui.weak(format!("{}/{total}", group.len()));
    }
}

/// Narrow the current selection before asking the widget for values, bounds or edits.
pub(super) fn rows(
    ui: &mut egui::Ui,
    group: &Targets,
    total: usize,
    draw: impl FnOnce(&mut egui::Ui, &Recipe) -> bool,
) -> bool {
    participant_rows(ui, group, total, |ui| {
        draw(ui, &group.first().unwrap().settings)
    })
}

pub(super) fn participant_rows(
    ui: &mut egui::Ui,
    group: &Targets,
    total: usize,
    draw: impl FnOnce(&mut egui::Ui) -> bool,
) -> bool {
    if group.is_empty() {
        return false;
    }
    // Classic Speckles can stay active outside the enabled Noise selection.
    let current = Targets::current(ui.ctx());
    if group
        .iter()
        .map(|t| &t.path)
        .ne(current.iter().map(|t| &t.path))
    {
        count(ui, group, total);
    }
    group.show(ui, draw)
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

pub(super) fn other_photos(
    ui: &mut egui::Ui,
    settings: &foveonic::render::Recipe,
    order: &mut Vec<EditingSection>,
    menus: &mut crate::editor::Menus<'_>,
) -> bool {
    crate::multi_edit_controls::several(ui.ctx())
        && show(ui, settings, order, &[], menus, |_, _| false)
}

pub(super) fn show(
    ui: &mut egui::Ui,
    settings: &foveonic::render::Recipe,
    order: &mut Vec<EditingSection>,
    available: &[EditingSection],
    menus: &mut crate::editor::Menus<'_>,
    mut draw: impl FnMut(&mut egui::Ui, EditingSection) -> bool,
) -> bool {
    let mix = crate::mixer::participants(ui.ctx());
    let mut available = available.to_vec();
    available.extend([
        EditingSection::Tone,
        EditingSection::Noise,
        EditingSection::Detail,
        EditingSection::Sharpening,
    ]);
    if !mix.is_empty() {
        available.push(EditingSection::Mix);
    }
    arrange(ui, order, &available, menus, |ui, section| match section {
        EditingSection::Mix => crate::mixer::show(ui, &mix),
        EditingSection::Tone => super::tone::show(ui),
        EditingSection::Noise => super::noise::show(ui),
        EditingSection::Detail => super::noise::detail(ui),
        EditingSection::Sharpening => super::common::sharpening(ui, settings),
        _ => {
            if !crate::multi_edit_controls::all_defaults_ready(ui.ctx()) {
                ui.disable();
            }
            draw(ui, section)
        }
    })
}

fn arrange(
    ui: &mut egui::Ui,
    order: &mut Vec<EditingSection>,
    available: &[EditingSection],
    menus: &mut crate::editor::Menus<'_>,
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
            menus.header(ui, crate::editor::Scope::Tool(section), ui.min_rect());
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
