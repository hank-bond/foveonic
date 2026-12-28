//! Collects section actions, presets and defaults from header buttons and a named-preset dialog.

use super::{Library, Scope};
use eframe::egui;
use foveonic::{
    render::{controls::Entries, Recipe},
    source::ProcessingFamily,
};

pub enum Action {
    NoiseCalibration,
    AdaptiveLimits,
    PreventSaturationClipping(bool),
    ExposureAutoCompensation(foveonic::render::AutoExposureCompensation),
    Reset(Scope, bool),
    /// A preset's entries, with the scope whose menu offered it.
    Apply(Scope, Entries),
    Save(Scope),
    Default(Scope),
    ClearDefaults,
    Delete(usize),
}

#[derive(Default)]
pub struct State {
    pub actions: Vec<Action>,
    save: Option<Save>,
}
struct Save {
    scope: Scope,
    family: ProcessingFamily,
    entries: Entries,
    name: String,
    error: Option<String>,
    focused: bool,
}

/// Shown on actions that read one photo's recipe while several are edited.
pub const ONE_PHOTO_ONLY: &str = "Available when editing one photo.";

pub struct Menus<'a> {
    pub prevent_color_clipping: bool,
    pub exposure_auto_compensation: foveonic::render::AutoExposureCompensation,
    pub family: Option<ProcessingFamily>,
    /// Several photos are edited together, so one photo's recipe cannot be saved.
    pub several_photos: bool,
    pub library: &'a Library,
    pub state: &'a mut State,
}
impl Menus<'_> {
    /// Overlay the two reserved header slots immediately before the drag grip.
    pub fn header(&mut self, ui: &mut egui::Ui, scope: Scope, rect: egui::Rect) {
        let side = crate::widgets::ControlSize::Medium.side();
        let gap = crate::widgets::MEDIUM_CONTROL_GAP;
        let width = 2. * side + gap;
        let bounds = egui::Rect::from_center_size(
            egui::pos2(
                rect.right() - side - gap - width * 0.5,
                if scope == Scope::All {
                    rect.center().y
                } else {
                    rect.top() + crate::widgets::ControlSize::Medium.group_height() * 0.5
                },
            ),
            egui::vec2(width, side),
        );
        let mut overlay = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bounds)
                .id_salt(format!("recipe actions {scope:?}")),
        );
        // Header actions still apply to the entire editing selection.
        if !crate::multi_edit_controls::all_defaults_ready(ui.ctx()) {
            overlay.disable();
        }
        {
            let ui = &mut overlay;
            ui.set_min_size(bounds.size());
            ui.spacing_mut().item_spacing.x = gap;
            ui.horizontal(|ui| {
                ui.add_enabled_ui(self.family.is_some(), |ui| {
                    let (r, response) =
                        ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
                    crate::widgets::paint(ui, &response, false);
                    let color = crate::widgets::visuals(ui, &response, false)
                        .fg_stroke
                        .color;
                    let center = r.center();
                    let mut points = vec![center + egui::vec2(-1.4, -1.8)];
                    points.extend((0..=16).map(|i| {
                        let angle =
                            -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 16.;
                        center + egui::vec2(1.4, 0.8) + egui::vec2(angle.cos(), angle.sin()) * 2.6
                    }));
                    points.push(center + egui::vec2(-1.4, 3.4));
                    ui.painter()
                        .add(egui::Shape::line(points, egui::Stroke::new(1.5_f32, color)));
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![
                            center + egui::vec2(-4.6, -1.8),
                            center + egui::vec2(-1.4, -4.4),
                            center + egui::vec2(-1.4, 0.8),
                        ],
                        color,
                        egui::Stroke::NONE,
                    ));
                    if response.clicked() {
                        self.state
                            .actions
                            .push(Action::Reset(scope, ui.input(|i| i.modifiers.alt)));
                    }
                    response
                        .on_hover_text("Reset to defaults · Option/Alt-click for camera As Shot");
                    let menu = crate::widgets::menu_button(
                        ui,
                        egui::Button::new("").min_size(egui::Vec2::splat(side)),
                        |ui| self.menu(ui, scope),
                    )
                    .response;
                    let color = ui.style().interact(&menu).fg_stroke.color;
                    for y in [-3., 0., 3.] {
                        ui.painter().line_segment(
                            [
                                menu.rect.center() + egui::vec2(-4., y),
                                menu.rect.center() + egui::vec2(4., y),
                            ],
                            (1.2_f32, color),
                        );
                    }
                    menu.on_hover_text("Settings, presets and defaults");
                });
            });
        }
    }
    fn menu(&mut self, ui: &mut egui::Ui, scope: Scope) {
        let Some(family) = self.family else { return };
        let editing = scope == Scope::All;
        if editing {
            let mut protect = self.prevent_color_clipping;
            if crate::help::control(
                crate::widgets::checkbox(ui, &mut protect, "Prevent saturation clipping"),
                "Prevent color clipping",
            )
            .changed()
            {
                self.state
                    .actions
                    .push(Action::PreventSaturationClipping(protect));
                ui.close_kind(egui::UiKind::Menu);
            }
            ui.separator();
        }
        let tone = scope == Scope::Tool(super::Section::Tone);
        let calibration = foveonic::render::family(family).uses_cap_calibration()
            && scope == Scope::Tool(super::Section::Noise);
        let targets = crate::multi_edit_controls::Targets::current(ui.ctx());
        let families: Vec<_> = targets
            .iter()
            .filter_map(|t| Some(t.camera.as_ref()?.record().family))
            .collect();
        let mut presets = listed(self.library, &families, scope).peekable();
        let has_presets = presets.peek().is_some();
        if tone {
            if ui.button("Adaptive limits…").clicked() {
                self.state.actions.push(Action::AdaptiveLimits);
                ui.close_kind(egui::UiKind::Menu);
            }
            ui.separator();
        }
        if tone {
            use foveonic::render::AutoExposureCompensation::{Both, Bracket, Dial};
            let mut selected = self.exposure_auto_compensation;
            if crate::widgets::menu_choices(
                ui,
                "Auto exposure source",
                &mut selected,
                &[(Bracket, "Bracket"), (Dial, "Dial"), (Both, "Both")],
            ) {
                self.state
                    .actions
                    .push(Action::ExposureAutoCompensation(selected));
            }
        }
        if calibration && ui.button("Calibrate noise…").clicked() {
            self.state.actions.push(Action::NoiseCalibration);
            ui.close_kind(egui::UiKind::Menu);
        }
        if (tone || calibration) && has_presets {
            ui.separator();
        }
        for (index, preset) in presets {
            ui.horizontal(|ui| {
                if ui.button(&preset.name).clicked() {
                    self.state
                        .actions
                        .push(Action::Apply(scope, preset.entries.clone()));
                    ui.close_kind(egui::UiKind::Menu);
                }
                if ui
                    .small_button("×")
                    .on_hover_text("Delete preset")
                    .clicked()
                {
                    self.state.actions.push(Action::Delete(index));
                    ui.close_kind(egui::UiKind::Menu);
                }
            });
        }
        if tone || calibration || has_presets {
            ui.separator();
        }
        let family_name = foveonic::render::family(family).name();
        let default_title = format!("Set as default for {family_name}");
        for (title, action) in [
            ("Save preset…", Action::Save(scope)),
            (default_title.as_str(), Action::Default(scope)),
        ] {
            if ui
                .add_enabled(!self.several_photos, egui::Button::new(title))
                .on_disabled_hover_text(ONE_PHOTO_ONLY)
                .clicked()
            {
                self.state.actions.push(action);
                ui.close_kind(egui::UiKind::Menu);
            }
        }
        if scope == Scope::All
            && self.library.defaults.configured(family)
            && ui
                .button(format!("Clear defaults for {family_name}"))
                .clicked()
        {
            self.state.actions.push(Action::ClearDefaults);
            ui.close_kind(egui::UiKind::Menu);
        }
    }
}
/// List a preset once when any editing family offers it in this scope.
pub fn listed<'a>(
    library: &'a Library,
    families: &'a [ProcessingFamily],
    scope: Scope,
) -> impl Iterator<Item = (usize, &'a foveonic::shared_settings::Preset)> {
    library
        .presets
        .iter()
        .enumerate()
        .filter(move |(_, preset)| {
            families
                .iter()
                .any(|&family| Scope::of_preset(&preset.entries, family) == Some(scope))
        })
}

impl State {
    pub fn start_save(&mut self, family: ProcessingFamily, scope: Scope, settings: &Recipe) {
        self.save = Some(Save {
            family,
            scope,
            entries: scope.entries(settings, family),
            name: String::new(),
            error: None,
            focused: false,
        });
    }
    pub fn dialog(&mut self, ctx: &egui::Context, library: &mut Library) {
        let Some(save) = &mut self.save else { return };
        let mut close = false;
        egui::Modal::new(egui::Id::unique("save recipe preset")).show(ctx, |ui| {
            ui.heading("Save preset");
            let name = ui.text_edit_singleline(&mut save.name);
            if !save.focused {
                name.request_focus();
                save.focused = true;
            }
            if let Some(error) = &save.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !save.name.trim().is_empty(),
                        egui::Button::new(if library.preset(save.name.trim()).is_some() {
                            "Add to"
                        } else {
                            "Save"
                        }),
                    )
                    .clicked()
                {
                    let (family, scope) = (save.family, save.scope);
                    let covered = |id: &str| scope.holds(id, family);
                    match library.save(&save.name, covered, save.entries.clone()) {
                        Ok(()) => close = true,
                        Err(error) => save.error = Some(error.to_string()),
                    }
                }
                close |= ui.button("Cancel").clicked();
            });
        });
        close |= ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if close {
            self.save = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;
    #[test]
    fn a_section_lists_each_applicable_preset_once_in_either_order() {
        use ProcessingFamily::{Merrill, Quattro};
        let mut library = Library::default();
        let entries = [("/noise/method".into(), serde_json::json!("MultiscaleRows"))].into();
        library.save("Rows", |_| true, entries).unwrap();
        let noise = Scope::Tool(super::super::Section::Noise);
        assert_eq!(listed(&library, &[Quattro], noise).count(), 0);
        for families in [[Quattro, Merrill], [Merrill, Quattro], [Merrill, Merrill]] {
            assert_eq!(listed(&library, &families, noise).count(), 1);
            assert_eq!(listed(&library, &families, Scope::All).count(), 0);
        }
    }

    #[test]
    fn clipping_policy_is_checked_in_the_parent_menu_for_every_family() {
        for family in ProcessingFamily::ALL {
            let ctx = egui::Context::default();
            let mut state = State::default();
            let library = Library::default();
            let mut point = egui::Pos2::ZERO;
            for (time, pressed) in [(0., None), (1., Some(true)), (1.1, Some(false))] {
                let output = ctx
                    .run_ui(
                        egui::RawInput {
                            time: Some(time),
                            events: pressed
                                .map(|pressed| {
                                    vec![
                                        egui::Event::PointerMoved(point),
                                        egui::Event::PointerButton {
                                            pos: point,
                                            button: egui::PointerButton::Primary,
                                            pressed,
                                            modifiers: Default::default(),
                                        },
                                    ]
                                })
                                .unwrap_or_default(),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                Menus {
                                    prevent_color_clipping: true,
                                    exposure_auto_compensation: Default::default(),
                                    family: Some(family),
                                    several_photos: false,
                                    library: &library,
                                    state: &mut state,
                                }
                                .menu(ui, Scope::All);
                            });
                        },
                    )
                    .discard_textures();
                point = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.galley.job.text == "Prevent saturation clipping" =>
                        {
                            Some(text.pos + text.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .expect("shared policy belongs in Editing");
            }
            assert!(matches!(
                state.actions.as_slice(),
                [Action::PreventSaturationClipping(false)]
            ));
        }
    }

    /// Click the menu item with this label and return the actions it pushed.
    fn click_item(several_photos: bool, label: &str) -> Vec<Action> {
        let ctx = egui::Context::default();
        let mut state = State::default();
        let library = Library::default();
        let mut point = egui::Pos2::ZERO;
        for (time, pressed) in [(0., None), (1., Some(true)), (1.1, Some(false))] {
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        time: Some(time),
                        events: pressed
                            .map(|pressed| {
                                vec![
                                    egui::Event::PointerMoved(point),
                                    egui::Event::PointerButton {
                                        pos: point,
                                        button: egui::PointerButton::Primary,
                                        pressed,
                                        modifiers: Default::default(),
                                    },
                                ]
                            })
                            .unwrap_or_default(),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            Menus {
                                prevent_color_clipping: true,
                                exposure_auto_compensation: Default::default(),
                                family: Some(ProcessingFamily::Merrill),
                                several_photos,
                                library: &library,
                                state: &mut state,
                            }
                            .menu(ui, Scope::All);
                        });
                    },
                )
                .discard_textures();
            point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("the menu shows the item");
        }
        std::mem::take(&mut state.actions)
    }

    #[test]
    fn saving_one_photos_recipe_is_offered_only_when_one_photo_is_edited() {
        for label in ["Save preset…", "Set as default for Merrill"] {
            assert_eq!(click_item(false, label).len(), 1, "{label}");
            assert!(click_item(true, label).is_empty(), "{label}");
        }
        // Actions that reach every edited photo stay available.
        assert_eq!(click_item(true, "Prevent saturation clipping").len(), 1);
    }

    #[test]
    fn reset_buttons_keep_normal_and_option_camera_actions_distinct() {
        let ctx = egui::Context::default();
        for alt in [false, true] {
            let mut state = State::default();
            for pressed in [None, Some(true), Some(false)] {
                let modifiers = egui::Modifiers {
                    alt,
                    ..Default::default()
                };
                let p = egui::pos2(50., 20.);
                let _ = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(200., 100.),
                            )),
                            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                                .chain(pressed.into_iter().flat_map(|pressed| {
                                    [
                                        egui::Event::PointerMoved(p),
                                        egui::Event::PointerButton {
                                            pos: p,
                                            button: egui::PointerButton::Primary,
                                            pressed,
                                            modifiers,
                                        },
                                    ]
                                }))
                                .collect(),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                Menus {
                                    prevent_color_clipping: true,
                                    exposure_auto_compensation: Default::default(),
                                    family: Some(ProcessingFamily::Merrill),
                                    several_photos: false,
                                    library: &Library::default(),
                                    state: &mut state,
                                }
                                .header(
                                    ui,
                                    Scope::All,
                                    egui::Rect::from_min_size(
                                        egui::pos2(0., 10.),
                                        egui::vec2(110., 20.),
                                    ),
                                );
                            });
                        },
                    )
                    .discard_textures();
            }
            assert!(
                matches!(state.actions.as_slice(), [Action::Reset(Scope::All, camera)] if *camera == alt)
            );
        }
    }
}
