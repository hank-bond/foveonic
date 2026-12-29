//! Collects section actions, presets and defaults from header buttons and a named-preset dialog.

use super::{Action, Library, Scope, Section};
use crate::multi_edit_controls as panel;
use eframe::egui;
use foveonic::{
    render::{controls::Entries, Recipe},
    source::ProcessingFamily,
};

#[derive(Default)]
pub struct State {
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

fn participants(ctx: &egui::Context, scope: Scope) -> panel::Targets {
    panel::Targets::current(ctx)
        .filter(|target| target.camera.is_some() && scope.applies_to(&target.settings))
}

/// Overlay the reset and menu buttons before the section drag grip.
pub fn header(ui: &mut egui::Ui, scope: Scope, rect: egui::Rect, library: &Library) {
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
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(bounds).id_salt((
        format!("recipe actions {scope:?}"),
        panel::selection_id(ui.ctx()),
    )));
    let targets = participants(ui.ctx(), scope);
    let tone = scope == Scope::Tool(Section::Tone);
    if targets.is_empty() && !tone {
        ui.disable();
    }
    ui.set_min_size(bounds.size());
    ui.spacing_mut().item_spacing.x = gap;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!targets.is_empty(), |ui| {
            let (r, response) =
                ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
            crate::widgets::paint(ui, &response, false);
            let color = crate::widgets::visuals(ui, &response, false)
                .fg_stroke
                .color;
            let center = r.center();
            let mut points = vec![center + egui::vec2(-1.4, -1.8)];
            points.extend((0..=16).map(|i| {
                let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 16.;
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
            if tone {
                crate::automation::button("Reset Tone", &response);
            }
            if response.clicked() {
                panel::command(
                    ui.ctx(),
                    Action::Reset {
                        scope,
                        camera: ui.input(|i| i.modifiers.alt),
                        paths: targets.paths(),
                    },
                );
            }
            response.on_hover_text("Reset to defaults · Option/Alt-click for camera As Shot");
        });
        let menu = crate::widgets::menu_button(
            ui,
            egui::Button::new("").min_size(egui::Vec2::splat(side)),
            |ui| menu(ui, scope, library, &targets),
        )
        .response;
        if scope == Scope::All {
            crate::automation::button("Editing menu", &menu);
        } else if tone {
            crate::automation::button("Tone menu", &menu);
        } else if scope == Scope::Tool(Section::Saturation) {
            crate::automation::button("Saturation menu", &menu);
        }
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
}

fn calibration_available(targets: &panel::Targets, scope: Scope) -> bool {
    scope == Scope::Tool(Section::Noise)
        && targets.iter().any(|target| {
            target.camera.as_ref().is_some_and(|camera| {
                foveonic::render::family(camera.record().family).uses_cap_calibration()
            })
        })
}

fn menu(ui: &mut egui::Ui, scope: Scope, library: &Library, targets: &panel::Targets) {
    let tone = scope == Scope::Tool(Section::Tone);
    if tone {
        if ui.button("Adaptive limits…").clicked() {
            crate::application_settings::open_adaptive(ui.ctx());
            ui.close_kind(egui::UiKind::Menu);
        }
        ui.separator();
        crate::controls::source_menu(ui, targets);
    }
    if scope == Scope::All {
        crate::controls::saturation::clipping_policy(ui, targets);
    }
    let families: Vec<_> = ProcessingFamily::ALL
        .into_iter()
        .filter(|family| {
            targets.iter().any(|t| {
                t.camera
                    .as_ref()
                    .is_some_and(|c| c.record().family == *family)
            })
        })
        .collect();
    let calibration = calibration_available(targets, scope);
    if calibration && ui.button("Calibrate noise…").clicked() {
        panel::command(ui.ctx(), Action::NoiseCalibration);
        ui.close_kind(egui::UiKind::Menu);
    }
    if targets.is_empty() {
        return;
    }
    if scope == Scope::All {
        ui.separator();
    }
    let mut presets = listed(library, &families, scope).peekable();
    let has_presets = presets.peek().is_some();
    if (tone || calibration) && has_presets {
        ui.separator();
    }
    for (index, preset) in presets {
        ui.horizontal(|ui| {
            let response = ui.button(&preset.name);
            crate::automation::button(&preset.name, &response);
            if response.clicked() {
                panel::command(
                    ui.ctx(),
                    Action::Apply {
                        scope,
                        entries: preset.entries.clone(),
                        paths: targets.paths(),
                    },
                );
                ui.close_kind(egui::UiKind::Menu);
            }
            if ui
                .small_button("×")
                .on_hover_text("Delete preset")
                .clicked()
            {
                panel::command(ui.ctx(), Action::Delete(index));
                ui.close_kind(egui::UiKind::Menu);
            }
        });
    }
    if tone || calibration || has_presets {
        ui.separator();
    }
    let single = panel::Targets::current(ui.ctx()).single().is_some();
    let default_title = match families.as_slice() {
        [family] => format!(
            "Set as default for {}",
            foveonic::render::family(*family).name()
        ),
        _ => "Set as default".to_owned(),
    };
    for (title, action) in [
        ("Save preset…", Action::Save(scope)),
        (default_title.as_str(), Action::Default(scope)),
    ] {
        let response = ui
            .add_enabled(single, egui::Button::new(title))
            .on_disabled_hover_text(ONE_PHOTO_ONLY);
        crate::automation::button(title, &response);
        if response.clicked() {
            panel::command(ui.ctx(), action);
            ui.close_kind(egui::UiKind::Menu);
        }
    }
    if scope == Scope::All {
        for family in families {
            if library.defaults.configured(family)
                && ui
                    .button(format!(
                        "Clear defaults for {}",
                        foveonic::render::family(family).name()
                    ))
                    .clicked()
            {
                panel::command(ui.ctx(), Action::ClearDefaults(family));
                ui.close_kind(egui::UiKind::Menu);
            }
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
    fn editing_menu_waits_for_a_participant_but_not_for_defaults() {
        let ctx = egui::Context::default();
        crate::automation::enable();
        for model in [None, Some("SIGMA sd Quattro"), Some("SIGMA DP2 Merrill")] {
            let path = std::path::Path::new("photo");
            let metadata = model.map(|name| {
                std::sync::Arc::new(crate::metadata::test_metadata(
                    [("CAMMODEL".into(), name.into())].into(),
                ))
            });
            let mut runtime =
                crate::multi_edit_runtime::Runtime::rendered(metadata.into_iter().map(|m| {
                    (
                        path.to_owned(),
                        Recipe::default(),
                        Recipe::default(),
                        Some(m),
                    )
                }));
            if model.is_some() {
                runtime.unrendered(path);
            }
            ctx.run_ui(egui::RawInput::default(), |ui| {
                crate::automation::begin_frame(&ctx);
                runtime.begin_panel(&ctx, &|_| None);
                egui::CentralPanel::default().show(ui, |ui| {
                    header(ui, Scope::All, ui.max_rect(), &Library::default());
                });
            })
            .discard_textures();
            let view = crate::automation::snapshot().unwrap();
            let menu = view
                .buttons
                .iter()
                .find(|b| b.label == "Editing menu")
                .unwrap();
            assert_eq!(
                menu.enabled,
                model == Some("SIGMA DP2 Merrill"),
                "{model:?}"
            );
        }
    }

    #[test]
    fn clipping_policy_is_checked_in_the_parent_menu_for_every_family() {
        use crate::multi_edit_runtime::{Change, Runtime};
        for model in ["SIGMA SD14", "SIGMA DP2 Merrill", "SIGMA sd Quattro"] {
            for initial in [vec![true, false], vec![false, true], vec![true]] {
                let metadata = std::sync::Arc::new(if model == "SIGMA sd Quattro" {
                    crate::controls::tests::quattro_panel_metadata()
                } else {
                    crate::metadata::test_metadata([("CAMMODEL".into(), model.into())].into())
                });
                let mut runtime =
                    Runtime::rendered(initial.iter().enumerate().map(|(i, &enabled)| {
                        let settings = Recipe {
                            prevent_color_clipping: enabled,
                            ..Recipe::default()
                        };
                        (
                            i.to_string().into(),
                            settings.clone(),
                            settings,
                            Some(metadata.clone()),
                        )
                    }));
                let focus = std::path::Path::new("0");
                if initial.len() > 1 {
                    runtime.unrendered(focus);
                }
                crate::automation::enable();
                let ctx = egui::Context::default();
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
                                crate::automation::begin_frame(&ctx);
                                runtime.begin_panel(&ctx, &|_| None);
                                egui::CentralPanel::default().show(ui, |ui| {
                                    menu(
                                        ui,
                                        Scope::All,
                                        &library,
                                        &participants(ui.ctx(), Scope::All),
                                    );
                                });
                            },
                        )
                        .discard_textures();
                    if pressed.is_none() {
                        let observation = crate::automation::snapshot().unwrap();
                        let checkbox = observation
                            .choices
                            .iter()
                            .find(|c| c.label == "Prevent saturation clipping")
                            .unwrap_or_else(|| {
                                panic!("missing clipping switch for {model} {initial:?}")
                            });
                        assert_eq!(checkbox.checked, (initial.len() == 1).then_some(true));
                    }
                    for action in panel::finish_panel(&ctx) {
                        let Action::Fields { paths, edits, .. } = action else {
                            panic!("unexpected menu action")
                        };
                        runtime.edit_rendered(&paths, &Change::Fields(edits), &|_| None);
                    }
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
                for i in 0..initial.len() {
                    let photo = runtime
                        .settings(std::path::Path::new(&i.to_string()))
                        .unwrap();
                    assert_eq!(
                        photo.prevent_color_clipping,
                        initial.len() > 1,
                        "{model} {initial:?}"
                    );
                }
            }
        }
    }

    /// Click the menu item with this label and return the actions it pushed.
    fn click_item(models: &[&str], label: &str) -> Vec<Action> {
        let ctx = egui::Context::default();
        let mut library = Library::default();
        let runtime = crate::multi_edit_runtime::Runtime::rendered(models.iter().enumerate().map(
            |(i, &model)| {
                let metadata =
                    crate::metadata::test_metadata([("CAMMODEL".into(), model.into())].into());
                let family = metadata.record.family;
                library.defaults.0.insert(
                    family,
                    [("/exposure".into(), serde_json::json!(1.2))].into(),
                );
                (
                    i.to_string().into(),
                    Recipe::default(),
                    Recipe::default(),
                    Some(metadata.into()),
                )
            },
        ));
        runtime.begin_panel(&ctx, &|_| None);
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
                            menu(
                                ui,
                                Scope::All,
                                &library,
                                &participants(ui.ctx(), Scope::All),
                            );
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
        panel::finish_panel(&ctx).collect()
    }

    #[test]
    fn saving_one_photos_recipe_is_offered_only_when_one_photo_is_edited() {
        for label in ["Save preset…", "Set as default for Merrill"] {
            assert_eq!(
                click_item(&["SIGMA DP2 Merrill"], label).len(),
                1,
                "{label}"
            );
            assert!(
                click_item(&["SIGMA DP2 Merrill"; 2], label).is_empty(),
                "{label}"
            );
        }
    }

    #[test]
    fn clearing_defaults_targets_the_named_family_in_either_order() {
        use ProcessingFamily::{Classic, Merrill};
        let mut models = ["SIGMA DP2 Merrill", "SIGMA SD14"];
        for _ in 0..2 {
            for family in [Classic, Merrill] {
                let label = format!(
                    "Clear defaults for {}",
                    foveonic::render::family(family).name()
                );
                assert!(
                    matches!(click_item(&models, &label).as_slice(), [Action::ClearDefaults(target)] if *target == family)
                );
            }
            models.reverse();
        }
    }

    #[test]
    fn reset_buttons_keep_normal_and_option_camera_actions_distinct() {
        let ctx = egui::Context::default();
        for alt in [false, true] {
            panel::begin_with_numeric(&ctx, vec![Recipe::default()], vec![Recipe::default()]);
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
                                header(
                                    ui,
                                    Scope::All,
                                    egui::Rect::from_min_size(
                                        egui::pos2(0., 10.),
                                        egui::vec2(110., 20.),
                                    ),
                                    &Library::default(),
                                );
                            });
                        },
                    )
                    .discard_textures();
            }
            assert!(
                matches!(panel::finish_panel(&ctx).collect::<Vec<_>>().as_slice(), [Action::Reset{scope:Scope::All, camera,..}] if *camera == alt)
            );
        }
    }
}
