//! Handles browser highlighting, import checkboxes, and shared hidden-photo visibility.

use super::{Browser, Mark, Navigation};
use crate::{
    shortcuts::{self, Action},
    widgets,
};
use eframe::egui;
use std::path::{Path, PathBuf};

pub(super) const MARK_GUTTER: f32 = 24.;
const MARK_SIDE: f32 = 16.;

impl Browser {
    pub(super) fn file_menu(&mut self, response: &egui::Response, path: &Path) {
        response.context_menu(|ui| {
            if self.import_mode {
                let label = match self.mark(path) {
                    Mark::Pick => "Uncheck for import",
                    Mark::Unmarked => "Check for import",
                    Mark::Hidden | Mark::Imported => "Restore for review",
                };
                if ui.button(label).clicked() {
                    self.toggle_mark(path);
                    self.review_clicked = true;
                    ui.close_kind(egui::UiKind::Menu);
                }
                ui.separator();
            }
            // Settings commands act on the selection, so only its photos offer them.
            let selected = self.highlighted.contains(path);
            for (action, label) in [
                (Action::CopySettings, "Copy settings"),
                (Action::PasteSettings, "Paste settings"),
            ] {
                let item = egui::Button::new(label)
                    .shortcut_text(shortcuts::shortcut_text(ui.ctx(), action));
                // A browser gives its clipboard only to a paste shortcut, not to a click.
                let clickable = !(cfg!(browser) && action == Action::PasteSettings);
                let mut response = ui.add_enabled(selected && clickable, item);
                if !clickable {
                    response = response.on_disabled_hover_text("Paste with the keyboard shortcut");
                }
                if response.clicked() {
                    shortcuts::request(ui.ctx(), action);
                    ui.close_kind(egui::UiKind::Menu);
                }
            }
            ui.separator();
            let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
            if ui.button("Copy file path").clicked() {
                ui.ctx().copy_text(path.to_string_lossy().into_owned());
                ui.close_kind(egui::UiKind::Menu);
            }
            #[cfg(macos)]
            if ui.button("Show in Finder").clicked() {
                foveonic::platform::thread::spawn(move || {
                    match std::process::Command::new("open")
                        .arg("-R")
                        .arg(&path)
                        .status()
                    {
                        Ok(status) if status.success() => (),
                        result => {
                            eprintln!("Cannot reveal {} in Finder: {result:?}", path.display())
                        }
                    }
                });
                ui.close_kind(egui::UiKind::Menu);
            }
        });
    }
    pub fn visible_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.files
            .iter()
            .filter(|path| !self.excluded.contains(*path))
    }

    /// Browser commands act on matching photos, even when the viewport keeps a wider group.
    pub fn processing_selection(&self, active: Option<&Path>) -> Vec<PathBuf> {
        self.ordered_selection(active, |path| !self.excluded.contains(path))
    }

    pub fn viewport_group(&self, active: Option<&Path>) -> Vec<PathBuf> {
        self.ordered_selection(active, |path| !self.concealed(self.mark(path)))
    }

    pub(super) fn concealed(&self, mark: Mark) -> bool {
        self.import_mode && self.hide_reviewed && mark.hidden()
    }

    fn ordered_selection(
        &self,
        active: Option<&Path>,
        include: impl Fn(&Path) -> bool,
    ) -> Vec<PathBuf> {
        let mut paths: Vec<_> = if self.highlighted.len() == self.files.len() {
            self.files
                .iter()
                .filter(|path| self.highlighted.contains(*path) && include(path))
                .cloned()
                .collect()
        } else {
            let mut matches: Vec<_> = self
                .highlighted
                .iter()
                .filter(|path| self.contains(path) && include(path))
                .collect();
            matches.sort_unstable_by_key(|path| self.file_order[*path]);
            matches.into_iter().cloned().collect()
        };
        if paths.is_empty() {
            paths.extend(
                active
                    .filter(|path| self.contains(path) && include(path))
                    .map(Path::to_owned),
            );
        }
        paths
    }

    pub fn review_counts(&self) -> (usize, usize) {
        self.review_counts
    }

    pub fn refresh_filter(&mut self) {
        let mut counts = (0, 0);
        let mut excluded = std::collections::HashSet::new();
        let previous = self.highlighted.len();
        for path in &self.files {
            let mark = self.mark(path);
            counts.0 += usize::from(mark == Mark::Pick);
            counts.1 += usize::from(mark.hidden());
            if self.concealed(mark) {
                self.highlighted.remove(path);
            } else if self
                .filter
                .matches(path, self.root.as_deref(), self.records.get(path))
            {
                continue;
            }
            excluded.insert(path.clone());
        }
        // With no highlights, Import visibility decides whether the viewed photo
        // stands in for the group, even when search excludes it either way.
        if previous != self.highlighted.len() || self.highlighted.is_empty() {
            self.invalidate_selection();
        }
        self.review_counts = counts;
        if self.excluded != excluded {
            self.excluded = excluded;
            self.invalidate_organizer();
        }
    }

    pub fn visibility_button(&mut self, ui: &mut egui::Ui, focus: egui::Id) -> egui::Response {
        let side = widgets::ControlSize::Medium.side();
        let (rect, response) =
            ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
        if response.clicked() {
            self.hide_reviewed = !self.hide_reviewed;
            self.advance_hidden = self.hide_reviewed;
            self.refresh_filter();
            self.focus_requested = true;
            ui.memory_mut(|memory| memory.request_focus(focus));
        }
        widgets::paint(ui, &response, self.hide_reviewed);
        let color = widgets::visuals(ui, &response, self.hide_reviewed)
            .fg_stroke
            .color;
        crate::widgets::eye_icon(
            ui,
            egui::Rect::from_center_size(rect.center(), egui::vec2(MARK_SIDE, MARK_SIDE)),
            color,
            self.hide_reviewed,
        );
        response.on_hover_text(if self.hide_reviewed {
            "Imported and manually hidden photos are concealed. Click to show them."
        } else {
            "Showing imported and manually hidden photos. Click to conceal them."
        })
    }

    pub(super) fn review_control(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        caption: egui::Rect,
    ) -> egui::Rect {
        if !self.import_mode {
            return caption;
        }
        let hit = egui::Rect::from_min_max(
            caption.min,
            egui::pos2(caption.left() + MARK_GUTTER, caption.bottom()),
        );
        let response = ui.interact(
            hit,
            ui.make_persistent_id(("import mark", path)),
            egui::Sense::CLICK,
        );
        if response.clicked() {
            self.toggle_mark(path);
            self.review_clicked = true;
        }
        let mark = self.mark(path);
        let rect = egui::Rect::from_center_size(hit.center(), egui::Vec2::splat(MARK_SIDE));
        let visuals = widgets::visuals(ui, &response, false);
        if mark.hidden() {
            crate::widgets::eye_icon(ui, rect, visuals.fg_stroke.color, false);
        } else {
            ui.painter().rect(
                rect,
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
            if mark == Mark::Pick {
                let point = |x, y| rect.min + egui::vec2(x * rect.width(), y * rect.height());
                ui.painter().add(egui::Shape::line(
                    vec![point(0.22, 0.51), point(0.43, 0.72), point(0.79, 0.27)],
                    visuals.fg_stroke,
                ));
            }
        }
        response.on_hover_text(match mark {
            Mark::Imported => "Already imported. Click to make eligible again, unchecked. Import history is retained.",
            Mark::Hidden => "Hidden. Click to restore unchecked. Process saves this change.",
            Mark::Pick => "Checked for import. Click to uncheck.",
            Mark::Unmarked => "Check for import. Space toggles the highlighted photos.",
        });
        egui::Rect::from_min_max(egui::pos2(hit.right(), caption.top()), caption.max)
    }

    pub(super) fn toggle_mark(&mut self, path: &Path) {
        let next = if self.mark(path) == Mark::Unmarked {
            Mark::Pick
        } else {
            Mark::Unmarked
        };
        self.marks.insert(path.to_owned(), next);
        self.refresh_filter();
    }

    /// Start a new range at this photo: both its anchor and the cursor.
    pub(super) fn restart_range(&mut self, path: &Path) {
        self.anchor = Some(path.to_owned());
        self.cursor = Some(path.to_owned());
    }

    pub(super) fn highlight(&mut self, path: &Path, files: &[PathBuf], modifiers: egui::Modifiers) {
        self.selection_generation = self.selection_generation.wrapping_add(1);
        if modifiers.shift {
            let anchor = self
                .anchor
                .as_ref()
                .and_then(|anchor| files.iter().position(|p| p == anchor));
            let end = files.iter().position(|p| p == path);
            if let (Some(start), Some(end)) = (anchor, end) {
                if !modifiers.command {
                    self.highlighted.clear();
                }
                self.highlighted
                    .extend(files[start.min(end)..=start.max(end)].iter().cloned());
                self.cursor = Some(path.to_owned());
                return;
            }
        }
        if modifiers.command {
            if !self.highlighted.remove(path) {
                self.highlighted.insert(path.to_owned());
            }
        } else {
            self.highlighted.clear();
            self.highlighted.insert(path.to_owned());
        }
        self.restart_range(path);
    }

    pub(super) fn toggle_highlighted(&mut self, files: &[PathBuf]) {
        let eligible: Vec<_> = files
            .iter()
            .filter(|path| self.highlighted.contains(*path) && !self.mark(path).hidden())
            .collect();
        let check = eligible.iter().any(|path| self.mark(path) != Mark::Pick);
        for path in eligible {
            self.marks.insert(
                path.clone(),
                if check { Mark::Pick } else { Mark::Unmarked },
            );
        }
        self.refresh_filter();
    }

    pub(super) fn hide_highlighted(&mut self, files: &[PathBuf]) {
        let targets: Vec<_> = files
            .iter()
            .filter(|path| self.highlighted.contains(*path))
            .cloned()
            .collect();
        if targets.is_empty() {
            return;
        }
        for path in targets {
            self.marks.insert(path, Mark::Hidden);
        }
        self.hide_reviewed = true;
        self.advance_hidden = true;
        self.refresh_filter();
    }

    /// Rating can reorder the list, so advance in the order the user saw.
    pub(super) fn finish_rating(
        &mut self,
        files: &[PathBuf],
        selected: Option<&Path>,
        chosen: &mut Navigation,
    ) {
        self.apply_query();
        let Some(current) = chosen.current(selected) else {
            return;
        };
        if !self.excluded.contains(current) {
            return;
        }
        let Some(index) = files.iter().position(|p| p == current) else {
            return;
        };
        let next = files[index + 1..]
            .iter()
            .find(|path| !self.excluded.contains(*path));
        *chosen = self.advance_to(next.cloned());
    }

    pub(super) fn advance_to(&mut self, next: Option<PathBuf>) -> Navigation {
        self.highlighted.clear();
        self.invalidate_selection();
        self.anchor = next.clone();
        self.cursor = next.clone();
        match next {
            Some(path) => {
                self.highlighted.insert(path.clone());
                Navigation::Open {
                    path,
                    preserve_viewport: false,
                }
            }
            None => Navigation::Clear,
        }
    }

    pub(super) fn next_visible(&self, active: &Path) -> Option<PathBuf> {
        let index = self.files.iter().position(|path| path == active)?;
        self.files[index + 1..]
            .iter()
            .find(|path| !self.excluded.contains(*path))
            .or_else(|| {
                self.files[..index]
                    .iter()
                    .rev()
                    .find(|path| !self.excluded.contains(*path))
            })
            .cloned()
    }
}
