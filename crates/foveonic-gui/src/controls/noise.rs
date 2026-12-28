//! Composes Noise and Detail from the controls offered by the editing selection.
use super::common::{self, adjustment_row, LabelColumn, RowControls};
use super::sections::{rows, section, Group};
use crate::{
    help,
    multi_edit_controls::{self as panel, field, Binding, Targets},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::{
    noise::TextureControls,
    render::{
        BandingAxisControls, BandingBand, MerrillBandingControls, MerrillBandingMethod,
        MerrillNoiseMethod, MerrillSpeckleControls, Noise, Recipe, Restoration,
        ShadowNeutralizeControls,
    },
};

fn method_count(ui: &mut egui::Ui, group: &Targets, total: usize) {
    if group.len() < Targets::current(ui.ctx()).len() {
        ui.weak(format!("Method · {}/{total}", group.len()));
    }
}

pub(super) fn detail(ui: &mut egui::Ui) -> bool {
    section(
        ui,
        EditingSection::Detail,
        "Detail",
        field::DETAIL_ENABLED,
        |s| s.detail.restoration.enabled,
        |ui, group, total| {
            ui.add_enabled_ui(group.enabled(), |ui| {
                let visible = group.visible();
                let texture = visible.supporting(TextureControls::FINE.id);
                let mut changed = rows(ui, &texture, total, super::merrill::texture);
                let smooth = Binding::ByRendering {
                    color: Restoration::COLOR_SMOOTH_CRISP.id,
                    monochrome: Restoration::MONOCHROME_SMOOTH_CRISP.id,
                };
                let group = visible.filter(|t| t.offers(smooth.for_target(t)));
                changed |= rows(ui, &group, total, |ui, _| {
                    panel::field(ui, smooth, |ui| {
                        let mut value = panel::first_number(ui.ctx()).unwrap_or_default() as f32;
                        common::stepped_adjustment(
                            ui,
                            "Smooth / Crisp",
                            &mut value,
                            0. ..=1.,
                            0.5,
                            1. / 6.,
                        )
                    })
                });
                changed
            })
            .inner
        },
    )
}

pub(super) fn show(ui: &mut egui::Ui) -> bool {
    section(
        ui,
        EditingSection::Noise,
        "Noise",
        field::NOISE_ENABLED,
        |s| s.noise.enabled,
        noise_rows,
    )
}

fn noise_rows(ui: &mut egui::Ui, group: &Group, total: usize) -> bool {
    let mut changed = false;
    let column = LabelColumn::new(ui);
    let visible = group.visible();
    let method = visible.supporting(Noise::METHOD.id);
    let short = !method.is_empty();
    ui.add_enabled_ui(group.enabled(), |ui| {
        changed |= rows(ui, &method, total, |ui, s| noise_method(ui, s, column));
        let color = visible.matching(|s| !s.is_monochrome());
        let chroma = color.supporting(Noise::CHROMA.id);
        changed |= rows(ui, &chroma, total, |ui, s| {
            let mut changed = column.parameter(
                ui,
                Noise::CHROMA.id,
                (
                    "Chroma noise",
                    if short { "Chroma" } else { "Chroma noise" },
                ),
                &mut Noise::CHROMA.read(&s.noise),
                0..=4,
                2,
            );
            changed |= column.parameter(
                ui,
                Noise::COLOR_LUMINANCE.id,
                ("Luma noise", if short { "Luma" } else { "Luma noise" }),
                &mut Noise::COLOR_LUMINANCE.read(&s.noise),
                0..=4,
                2,
            );
            changed
        });
        let mono = visible
            .matching(Recipe::is_monochrome)
            .supporting(Noise::MONOCHROME_LUMINANCE.id);
        changed |= rows(ui, &mono, total, |ui, s| {
            column.parameter(
                ui,
                Noise::MONOCHROME_LUMINANCE.id,
                ("Mono noise", "Mono noise"),
                &mut Noise::MONOCHROME_LUMINANCE.read(&s.noise),
                0..=4,
                2,
            )
        });
        changed |= rows(
            ui,
            &color.supporting(ShadowNeutralizeControls::STRENGTH.id),
            total,
            |ui, s| neutralize_shadows(ui, s, column),
        );
    });
    let speckle = group.all.supporting(field::SPECKLES_ENABLED.id());
    let available = speckle.filter(|t| {
        t.camera
            .as_ref()
            .is_some_and(|m| t.settings.speckles_active(m.record().family))
    });
    let speckles_group = Group {
        all: speckle,
        active: available,
    };
    changed |= ui
        .add_enabled_ui(speckles_group.enabled(), |ui| {
            rows(ui, speckles_group.visible(), total, |ui, s| {
                speckles(ui, s, column, total)
            })
        })
        .inner;
    let band = visible.supporting(field::BANDING_ENABLED.id());
    changed |= ui
        .add_enabled_ui(group.enabled(), |ui| {
            rows(ui, &band, total, |ui, s| banding(ui, s, column, total))
        })
        .inner;
    changed
}

fn choice_menu<T: Copy + PartialEq + serde::Serialize>(
    ui: &mut egui::Ui,
    id: &str,
    help_key: &str,
    pointer: &str,
    selected: T,
    choices: &[(T, &str)],
) -> bool {
    let label = choices
        .iter()
        .find(|(value, _)| *value == selected)
        .unwrap()
        .1;
    crate::multi_edit_controls::choice(ui, pointer, selected, |ui, selected| {
        let combo = egui::ComboBox::from_id_salt(id)
            .width(ui.available_width())
            .truncate()
            .selected_text(label);
        let mut changed = false;
        let response = crate::widgets::dropdown(ui, combo, |ui| {
            for &(value, label) in choices {
                changed |= crate::widgets::menu_value(ui, selected, value, label).changed();
            }
        });
        help::control(response.response, help_key);
        changed
    })
}

fn noise_method(ui: &mut egui::Ui, settings: &Recipe, column: LabelColumn) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        help::control(column.label(ui, "Method"), "Merrill noise method");
        let methods = [
            (MerrillNoiseMethod::Reference, "Camera"),
            (MerrillNoiseMethod::MultiscaleRows, "Multiscale: Rows"),
            (
                MerrillNoiseMethod::MultiscaleRowsAndColumns,
                "Multiscale: Rows + Columns",
            ),
        ];
        changed |= choice_menu(
            ui,
            "merrill-noise-method",
            "Merrill noise method",
            Noise::METHOD.id,
            settings.noise.method,
            &methods,
        );
    });
    changed
}

fn neutralize_shadows(ui: &mut egui::Ui, settings: &Recipe, column: LabelColumn) -> bool {
    let controls = &settings.noise.neutralize_shadows;
    let defaults = ShadowNeutralizeControls::default();
    let row = |ui: &mut egui::Ui,
               input: foveonic::render::controls::Input<ShadowNeutralizeControls, f32>,
               labels,
               range| {
        column.parameter(
            ui,
            input.id,
            labels,
            &mut input.read(controls),
            range,
            input.read(&defaults),
        )
    };
    let mut changed = false;
    crate::widgets::parameter_group(ui, |ui| {
        changed |= row(
            ui,
            ShadowNeutralizeControls::STRENGTH,
            ("Neutralize shadows", "Neutralize"),
            ShadowNeutralizeControls::STRENGTH_RANGE,
        );
        crate::widgets::disclosure(
            ui,
            egui::CollapsingHeader::new("Neutral Range").id_salt("shadow-neutrality-options"),
            |ui| {
                changed |= row(
                    ui,
                    ShadowNeutralizeControls::SHADOW_EV,
                    ("Shadow limit", "Shadow limit"),
                    ShadowNeutralizeControls::SHADOW_EV_RANGE,
                );
                changed |= row(
                    ui,
                    ShadowNeutralizeControls::COLOR_TOLERANCE,
                    ("Color tolerance", "Color tolerance"),
                    ShadowNeutralizeControls::COLOR_TOLERANCE_RANGE,
                );
                changed |= row(
                    ui,
                    ShadowNeutralizeControls::HUE_WIDTH,
                    ("Hue width", "Hue width"),
                    ShadowNeutralizeControls::HUE_WIDTH_RANGE,
                );
            },
        );
    });
    changed
}

fn switch_state(ui: &egui::Ui, field: panel::Field<bool>, value: bool) -> Option<bool> {
    (!panel::different(ui.ctx(), field.id())).then_some(value)
}

fn speckles(ui: &mut egui::Ui, settings: &Recipe, column: LabelColumn, total: usize) -> bool {
    use foveonic::render::MerrillSpeckleMethod;
    let all = Targets::current(ui.ctx());
    let methods = all.supporting(MerrillSpeckleControls::METHOD.id);
    let switch = |ui: &mut egui::Ui| {
        help::control(
            column.switch(
                ui,
                "Speckles",
                field::SPECKLES_ENABLED,
                switch_state(ui, field::SPECKLES_ENABLED, settings.noise.speckles.enabled),
            ),
            "Speckles",
        )
        .changed()
    };
    if methods.is_empty() {
        return switch(ui);
    }
    let mut changed = false;
    crate::widgets::parameter_group(ui, |ui| {
        let group = Group::new(methods, |s| s.noise.speckles.enabled);
        let visible = group.visible();
        method_count(ui, visible, total);
        ui.horizontal(|ui| {
            changed |= switch(ui);
            changed |= ui
                .add_enabled_ui(group.enabled(), |ui| {
                    visible.show(ui, |ui| {
                        let s = &visible.first().unwrap().settings;
                        choice_menu(
                            ui,
                            "speckle-method",
                            "Speckle method",
                            MerrillSpeckleControls::METHOD.id,
                            s.noise.speckles.method,
                            &[
                                (MerrillSpeckleMethod::Reference, "Camera"),
                                (MerrillSpeckleMethod::Compact, "Compact"),
                            ],
                        )
                    })
                })
                .inner;
        });
        ui.add_enabled_ui(group.enabled(), |ui| {
            visible.show(ui, |ui| {
                let s = &visible.first().unwrap().settings;
                let speckles = &s.noise.speckles;
                changed |= column.parameter(
                    ui,
                    MerrillSpeckleControls::THRESHOLD.id,
                    ("Speckle threshold", "Threshold"),
                    &mut MerrillSpeckleControls::THRESHOLD.read(speckles),
                    speckles.threshold_range(),
                    MerrillSpeckleControls::default().threshold,
                );
                let compact =
                    visible.matching(|s| s.noise.speckles.method == MerrillSpeckleMethod::Compact);
                changed |= rows(ui, &compact, total, |ui, s| {
                    ui.horizontal(|ui| {
                        help::control(column.label(ui, "Size"), "Speckle size");
                        choice_menu(
                            ui,
                            "speckle-size",
                            "Speckle size",
                            MerrillSpeckleControls::SIZE.id,
                            s.noise.speckles.size,
                            &[(3, "3"), (5, "5"), (7, "7")],
                        )
                    })
                    .inner
                });
            })
        });
    });
    changed
}

fn banding(ui: &mut egui::Ui, settings: &Recipe, column: LabelColumn, total: usize) -> bool {
    let all = Targets::current(ui.ctx());
    let group = Group::new(all, |s| s.noise.banding.enabled);
    let visible = group.visible();
    let mut changed = false;
    crate::widgets::parameter_group(ui, |ui| {
        method_count(ui, visible, total);
        ui.horizontal(|ui| {
            changed |= help::control(
                column.switch(
                    ui,
                    "Banding",
                    field::BANDING_ENABLED,
                    switch_state(ui, field::BANDING_ENABLED, settings.noise.banding.enabled),
                ),
                "Banding enabled",
            )
            .changed();
            changed |= ui
                .add_enabled_ui(group.enabled(), |ui| {
                    visible.show(ui, |ui| {
                        let s = &visible.first().unwrap().settings;
                        choice_menu(
                            ui,
                            "banding-method",
                            "Banding method",
                            MerrillBandingControls::METHOD.id,
                            s.noise.banding.method,
                            &[
                                (MerrillBandingMethod::Reference, "Camera"),
                                (MerrillBandingMethod::Directional, "Directional"),
                            ],
                        )
                    })
                })
                .inner;
        });
        ui.add_enabled_ui(group.enabled(), |ui| {
            visible.show(ui, |ui| {
                let camera =
                    visible.matching(|s| s.noise.banding.method == MerrillBandingMethod::Reference);
                changed |= rows(ui, &camera, total, |ui, s| {
                    let binding = Binding::ByRendering {
                        color: MerrillBandingControls::COLOR_AMOUNT.id,
                        monochrome: MerrillBandingControls::MONOCHROME_AMOUNT.id,
                    };
                    let mut changed = panel::field(ui, binding, |ui| {
                        let mut value = panel::first_number(ui.ctx()).unwrap_or_default() as u32;
                        column.adjustment(
                            ui,
                            (
                                if camera.iter().all(|t| t.settings.is_monochrome()) {
                                    "Mono banding"
                                } else {
                                    "Banding noise"
                                },
                                "Column strength",
                            ),
                            &mut value,
                            0..=4,
                            2,
                        )
                    });
                    changed |= reference_row_offsets(ui, s);
                    changed
                });
                let directional = visible
                    .matching(|s| s.noise.banding.method == MerrillBandingMethod::Directional);
                changed |= rows(ui, &directional, total, |ui, _| {
                    let rows = MerrillBandingControls::ROWS.id;
                    let columns = MerrillBandingControls::COLUMNS.id;
                    let mut changed = false;
                    for (label, upright, quarter_turn) in [
                        ("Horizontal bands", rows, columns),
                        ("Vertical bands", columns, rows),
                    ] {
                        crate::widgets::disclosure(ui, egui::CollapsingHeader::new(label), |ui| {
                            changed |= band_axis(ui, column, upright, quarter_turn);
                        });
                    }
                    changed
                });
            })
        });
    });
    changed
}

fn reference_row_offsets(ui: &mut egui::Ui, settings: &Recipe) -> bool {
    help::control(
        common::checkbox(
            ui,
            "Correct row offsets",
            field::ROW_CORRECTION,
            switch_state(
                ui,
                field::ROW_CORRECTION,
                settings.noise.banding.row_correction,
            ),
        ),
        "Correct row offsets",
    )
    .changed()
}

fn band_axis(ui: &mut egui::Ui, column: LabelColumn, upright: &str, quarter_turn: &str) -> bool {
    let mut changed = false;
    for (index, label) in BandingAxisControls::LABELS.into_iter().enumerate() {
        let binding = |field: &str| Binding::ByCaptureOrientation {
            upright: format!("{upright}/bands/{index}/{field}"),
            quarter_turn: format!("{quarter_turn}/bands/{index}/{field}"),
        };
        let default = BandingAxisControls::DEFAULT_BANDS[index];
        ui.push_id(index, |ui| {
            crate::widgets::parameter_subgroup(ui, |ui| {
                changed |= panel::field(ui, binding("strength"), |ui| {
                    let mut value = panel::first_number(ui.ctx()).unwrap_or_default() as f32;
                    column.adjustment(
                        ui,
                        ("Band strength", label),
                        &mut value,
                        BandingBand::STRENGTH_RANGE,
                        default.strength,
                    )
                });
                changed |= panel::field(ui, binding("size"), |ui| {
                    let mut value = panel::first_number(ui.ctx()).unwrap_or_default() as u32;
                    adjustment_row(
                        ui,
                        "Band size",
                        &mut value,
                        BandingBand::SIZE_RANGE,
                        default.size,
                        RowControls {
                            step: Some(2.),
                            step_origin: 1.,
                            ..column.row_controls("Size")
                        },
                    )
                });
            });
        });
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;

    #[test]
    fn mixed_chroma_drag_records_only_its_property_and_clamps_each_photo() {
        fn draw(
            ctx: &egui::Context,
            _active: &Recipe,
            targets: &[Recipe],
            time: f64,
            events: Vec<egui::Event>,
        ) -> (egui::FullOutput, Vec<crate::multi_edit_controls::Edit>) {
            use crate::multi_edit_controls::{self, Camera, Target};
            use std::sync::Arc;

            let camera = Arc::new(crate::metadata::test_metadata(
                [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
            ));
            let targets = targets
                .iter()
                .enumerate()
                .map(|(i, recipe)| {
                    let mut target = Target::new(i.to_string().into(), recipe.clone(), recipe);
                    target.camera = Some(Camera::Full(camera.clone()));
                    Arc::new(target)
                })
                .collect();
            multi_edit_controls::begin(ctx, targets, None);
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 1800.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            show(ui);
                        });
                    },
                )
                .discard_textures();
            (output, crate::multi_edit_controls::finish(ctx))
        }
        let ctx = egui::Context::default();
        crate::widgets::install_style(&ctx);
        let mut a = Recipe::new("Sunlight", "Standard");
        a.noise.chroma = 1;
        let mut b = a.clone();
        b.noise.chroma = 3;
        b.noise.color_luminance = 0;
        b.detail.restoration.texture.fine = 2.3;
        let mut active = a.clone();
        let (initial, edits) = draw(&ctx, &active, &[a.clone(), b.clone()], 0., vec![]);
        assert!(edits.is_empty());
        let track = initial
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.fill
                        == crate::widgets::slider_track_fill(&ctx.global_style().visuals)
                        && rect.rect.width() > 40.
                        && rect.rect.height() < 12. =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("chroma slider track");
        let start = track.center();
        let end = start + egui::vec2(track.width() * 0.3, 0.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut recorded = Vec::new();
        for (time, events) in [
            (
                0.1,
                vec![egui::Event::PointerMoved(start), button(start, true)],
            ),
            (0.2, vec![egui::Event::PointerMoved(end)]),
            (0.3, vec![button(end, false)]),
        ] {
            let (_, edits) = draw(&ctx, &active, &[a.clone(), b.clone()], time, events);
            for edit in &edits {
                assert_eq!(edit.binding().resolve(&a, None), "/noise/chroma");
            }
            crate::multi_edit_controls::apply(&mut a, &edits);
            crate::multi_edit_controls::apply_at(&mut b, &edits, 1);
            active = a.clone();
            recorded.extend(edits);
        }
        assert!(
            !recorded.is_empty(),
            "drag must emit an explicit property edit"
        );
        assert!(a.noise.chroma > 1);
        assert_eq!(b.noise.chroma, 4);
        assert_eq!(b.noise.color_luminance, 0);
        assert_eq!(b.detail.restoration.texture.fine, 2.3);
    }

    #[test]
    fn noise_grid_stays_aligned_through_groups_and_disclosures() {
        for em in [13., 18.] {
            for method in [
                MerrillBandingMethod::Reference,
                MerrillBandingMethod::Directional,
            ] {
                let ctx = egui::Context::default();
                crate::widgets::install_style(&ctx);
                ctx.global_style_mut(|s| {
                    s.text_styles
                        .insert(egui::TextStyle::Body, egui::FontId::proportional(em));
                });
                ctx.memory_mut(|m| m.set_everything_is_visible(true));
                let mut settings = Recipe::default();
                settings.noise.speckles.enabled = true;
                settings.noise.speckles.method = foveonic::render::MerrillSpeckleMethod::Reference;
                settings.noise.banding.method = method;
                let before = settings.clone();
                let output = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(600., 2000.),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let draw = |ui: &mut egui::Ui, _: &Recipe| show(ui);
                                assert!(!crate::controls::tests::unedited(
                                    ui, &settings, None, draw
                                ));
                            });
                        },
                    )
                    .discard_textures();
                assert_eq!(settings, before);
                let tracks: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.fill
                                == crate::widgets::slider_track_fill(
                                    &ctx.global_style().visuals,
                                )
                                && r.rect.width() > 40.
                                && r.rect.height() < 12. =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(tracks.len() >= 7, "missing tracks: {tracks:?}");
                let left = tracks[0].left();
                for track in &tracks {
                    assert!(
                        (track.left() - left).abs() < 0.1,
                        "{method:?}, {em}: tracks lost the shared column: {tracks:?}"
                    );
                }
                for track in &tracks {
                    assert!(
                        (track.right() - tracks[0].right()).abs() < 0.1,
                        "integer and decimal rows must share track lengths: {tracks:?}"
                    );
                }
                let methods: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.job.text == "Camera" => Some(t.pos.x),
                        _ => None,
                    })
                    .collect();
                assert!(methods.len() >= 2);
                assert!(methods.iter().all(|x| (*x - methods[0]).abs() < 0.1));
                assert!(methods[0] >= left && methods[0] < left + em);
                let title = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.job.text == "Noise" => Some(t),
                        _ => None,
                    })
                    .unwrap();
                let format = &title.galley.job.sections[0].format;
                assert!(format.font_id.size > em);
                assert_eq!(format.color, egui::Color32::from_gray(225));
            }
        }
    }
}
