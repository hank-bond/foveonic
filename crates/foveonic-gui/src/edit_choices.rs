//! Binds choice labels, marks, hover feedback and edits to the same participating photos.

use super::{push_for, show_feedback, Edit, FeedbackValue, Field, Target, Targets};
use crate::{help, widgets};
use eframe::egui;
use foveonic::render::{controls, family, Family, Recipe};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub struct Choice<T: 'static + ?Sized, Domain = &'static [T]> {
    pub(super) field: Field<T>,
    // A picked neutral has a saved anchor but no selected camera preset.
    pub(super) read: fn(&Target) -> Option<&T>,
    pub(super) label: fn(&T) -> &str,
    pub(super) domain: Domain,
}

pub type CameraChoice = Choice<str, fn(&dyn Family, &Recipe) -> bool>;

impl<T: Eq + Serialize + ?Sized, D> Choice<T, D> {
    fn text<'a>(&self, value: Option<&'a T>) -> &'a str {
        value.map_or("Custom", self.label)
    }

    fn show<R>(
        &self,
        ui: &mut egui::Ui,
        targets: &Targets,
        draw: impl FnOnce(&mut egui::Ui, &str, Option<&T>) -> R,
    ) -> R {
        let mut values = targets.iter().map(|t| (self.read)(t));
        let common = values
            .next()
            .filter(|first| values.all(|other| *first == other));
        let text = common.map_or("Multi", |value| self.text(value));
        self.field
            .show(ui, targets, |ui| draw(ui, text, common.flatten()))
    }

    fn combo(
        &self,
        ui: &mut egui::Ui,
        targets: &Targets,
        help_key: &str,
        label: Option<egui::Response>,
        width: f32,
        rows: impl FnOnce(&mut egui::Ui, Option<&T>) -> bool,
    ) -> (bool, f32) {
        let label_hovered = label.as_ref().is_some_and(super::shows_feedback);
        if let Some(label) = label {
            help::control(label, help_key);
        }
        self.show(ui, targets, |ui, text, selected| {
            let combo = egui::ComboBox::from_id_salt(self.field.id())
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .width(width.max(1.))
                .truncate()
                .selected_text(text);
            let result = widgets::dropdown_with_selection(ui, combo, |ui| rows(ui, selected));
            if label_hovered || super::shows_feedback(&result.response) {
                self.feedback(ui, targets);
            }
            let height = result.response.rect.height();
            help::control(result.response, help_key);
            (result.inner.unwrap_or(false), height)
        })
    }

    fn rows<'a>(
        &self,
        ui: &mut egui::Ui,
        targets: &Targets,
        selected: Option<&T>,
        options: impl IntoIterator<Item = (&'a T, Targets)>,
    ) -> bool {
        let mut groups = BTreeMap::new();
        for (option, supporters) in options {
            if supporters.is_empty() {
                continue;
            }
            let heading = (supporters.len() < targets.len()).then(|| {
                let families: BTreeSet<_> = supporters
                    .iter()
                    .filter_map(|t| t.camera.as_ref())
                    .map(|camera| family(camera.record().family).name())
                    .collect();
                families.into_iter().collect::<Vec<_>>().join(" + ")
            });
            groups
                .entry(heading)
                .or_insert_with(Vec::new)
                .push((option, supporters));
        }
        let mut changed = false;
        for (heading, group) in groups {
            let mut draw = |ui: &mut egui::Ui| {
                for (option, supporters) in &group {
                    changed |= self.option(ui, supporters, option, selected);
                }
            };
            if let Some(name) = heading {
                widgets::menu_choices(ui, &name, draw);
            } else {
                draw(ui);
            }
        }
        changed
    }

    fn option(
        &self,
        ui: &mut egui::Ui,
        targets: &Targets,
        option: &T,
        selected: Option<&T>,
    ) -> bool {
        let checked = selected == Some(option);
        let label = (self.label)(option);
        let response = widgets::menu_option(ui, label, checked);
        if response.clicked() {
            ui.close();
            return self.apply(ui, targets, option);
        } else if super::shows_feedback(&response) {
            self.feedback(ui, targets);
        }
        false
    }

    fn apply(&self, ui: &egui::Ui, targets: &Targets, option: &T) -> bool {
        let affected = targets.filter(|t| (self.read)(t) != Some(option));
        if affected.is_empty() {
            return false;
        }
        push_for(ui.ctx(), &affected, Edit::set(self.field, option));
        true
    }

    fn feedback(&self, ui: &egui::Ui, targets: &Targets) {
        show_feedback(ui.ctx(), targets, |t| {
            let text = self.text((self.read)(t));
            FeedbackValue::Label(text.to_owned())
        });
    }
}

impl<T: Eq + Serialize> Choice<T, [T; 2]> {
    pub fn checkbox(&self, ui: &mut egui::Ui, targets: &Targets, label: &str) -> bool {
        let [off, on] = &self.domain;
        self.show(ui, targets, |ui, _, selected| {
            let mut checked = selected == Some(on);
            let response = widgets::checkbox_state(
                ui,
                &mut checked,
                label,
                widgets::ControlSize::Small,
                selected.is_none(),
            );
            if super::shows_feedback(&response) {
                self.feedback(ui, targets);
            }
            help::control(response, label).changed()
                && self.apply(ui, targets, if checked { on } else { off })
        })
    }
}

impl<T: Eq + Serialize> Choice<T> {
    pub fn matching(&self, targets: &Targets, value: &T) -> Targets {
        targets.filter(|t| (self.read)(t) == Some(value))
    }

    pub fn options_in_order(&self) -> &'static [T] {
        self.domain
    }

    pub fn participants(&self, selection: &Targets) -> Targets {
        selection.supporting(self.field.id())
    }

    pub fn buttons(
        &self,
        ui: &mut egui::Ui,
        targets: &Targets,
        heading: egui::Response,
        draw: impl Fn(&mut egui::Ui, &T, &str, bool) -> egui::Response,
    ) -> bool {
        self.show(ui, targets, |ui, _, selected| {
            let mut changed = false;
            if super::shows_feedback(&heading) {
                self.feedback(ui, targets);
            }
            for value in self.domain {
                let label = (self.label)(value);
                let checked = selected == Some(value);
                let response = draw(ui, value, label, checked);
                crate::automation::choice(ui, "button", label, Some(checked), None, &response);
                if super::shows_feedback(&response) {
                    self.feedback(ui, targets);
                }
                if response.clicked() {
                    changed |= self.apply(ui, targets, value);
                }
            }
            changed
        })
    }

    pub fn dropdown(
        &self,
        ui: &mut egui::Ui,
        targets: &Targets,
        help: &str,
        label: Option<egui::Response>,
    ) -> bool {
        self.combo(
            ui,
            targets,
            help,
            label,
            ui.available_width(),
            |ui, selected| self.options(ui, targets, selected),
        )
        .0
    }

    pub fn menu(&self, ui: &mut egui::Ui, targets: &Targets, heading: &str) {
        self.show(ui, targets, |ui, _, selected| {
            widgets::menu_choices(ui, heading, |ui| {
                self.options(ui, targets, selected);
            });
        });
    }

    fn options(&self, ui: &mut egui::Ui, targets: &Targets, selected: Option<&T>) -> bool {
        // A fixed participant supports only the value it already uses.
        let options = self.domain.iter().map(|option| {
            let supporters =
                targets.filter(|t| t.offers(self.field.id()) || (self.read)(t) == Some(option));
            (option, supporters)
        });
        self.rows(ui, targets, selected, options)
    }
}

impl CameraChoice {
    pub fn participants(&self, selection: &Targets) -> Targets {
        selection.filter(|t| {
            t.camera.as_ref().is_some_and(|camera| {
                let record = camera.record();
                controls::offers(record.family, self.field.id())
                    && (self.domain)(family(record.family), &t.settings)
            })
        })
    }

    pub fn dropdown(
        &self,
        ui: &mut egui::Ui,
        targets: &Targets,
        help: &str,
        label: egui::Response,
        width: f32,
    ) -> (bool, f32) {
        let id = self.field.id();
        let offered = targets.iter().any(|t| {
            t.camera.as_ref().is_some_and(|m| {
                let current = (self.read)(t);
                controls::camera_options(id, m.record())
                    .into_iter()
                    .any(|name| Some(name) != current)
            })
        });
        ui.add_enabled_ui(offered, |ui| {
            self.combo(ui, targets, help, Some(label), width, |ui, selected| {
                ui.spacing_mut().item_spacing.y = 0.;
                self.rows(ui, targets, selected, camera_rows(id, targets))
            })
        })
        .inner
    }
}

fn camera_rows<'a>(id: &str, targets: &'a Targets) -> Vec<(&'a str, Targets)> {
    // Use the earliest offered position, then spelling to break conflicting camera orders.
    let mut options = BTreeMap::new();
    for (index, t) in targets.iter().enumerate() {
        let Some(camera) = &t.camera else { continue };
        for (position, name) in controls::camera_options(id, camera.record())
            .into_iter()
            .enumerate()
        {
            let entry = options.entry(name).or_insert((position, Vec::new()));
            entry.0 = entry.0.min(position);
            entry.1.push(index);
        }
    }
    let mut rows: Vec<_> = options.into_iter().collect();
    rows.sort_by_key(|(_, (position, _))| *position);
    rows.into_iter()
        .map(|(name, (_, indices))| (name, targets.subset(&indices)))
        .collect()
}
