//! Composes Noise and Detail from the controls offered by the editing selection.
use super::common::{self, LabelColumn, RowControls};
use super::sections::{participant_rows, section, Group};
use crate::{
    help,
    multi_edit_controls::{field, Adjustment, Targets},
    preferences::EditingSection,
};
use eframe::egui;
use foveonic::{
    noise::TextureControls,
    render::{
        BandingAxisControls, MerrillBandingControls, MerrillBandingMethod, MerrillSpeckleControls,
        MerrillSpeckleMethod, Noise, Recipe, ShadowNeutralizeControls,
    },
};

pub(super) fn detail(ui: &mut egui::Ui) -> bool {
    section(
        ui,
        EditingSection::Detail,
        "Detail",
        field::DETAIL_ENABLED,
        |ui, group| {
            ui.add_enabled_ui(group.enabled(), |ui| {
                let visible = group.visible();
                let texture = visible.supporting(TextureControls::FINE.id);
                let mut changed = participant_rows(ui, &texture, |ui| texture_rows(ui, &texture));
                let smooth = visible.filter(|t| field::SMOOTH_CRISP.offered_by(t));
                changed |= participant_rows(ui, &smooth, |ui| {
                    common::draw_adjustment(
                        ui,
                        Adjustment::bound(&smooth, field::SMOOTH_CRISP),
                        "Smooth / Crisp",
                        None,
                        RowControls {
                            step: Some(1. / 6.),
                            ..Default::default()
                        },
                    )
                    .1
                    .changed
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
        noise_rows,
    )
}

fn noise_rows(ui: &mut egui::Ui, group: &Group) -> bool {
    let mut changed = false;
    let column = LabelColumn::new(ui);
    let visible = group.visible();
    let method = visible.supporting(Noise::METHOD.id);
    let short = !method.is_empty();
    ui.add_enabled_ui(group.enabled(), |ui| {
        if short {
            changed |= ui
                .horizontal(|ui| {
                    let label = column.label(ui, "Method");
                    field::NOISE_METHOD.dropdown(ui, &method, "Merrill noise method", Some(label))
                })
                .inner;
        }
        let color = visible.matching(|s| !s.is_monochrome());
        changed |= column.amount(
            ui,
            &color,
            Noise::CHROMA,
            (
                "Chroma noise",
                if short { "Chroma" } else { "Chroma noise" },
            ),
        );
        changed |= column.amount(
            ui,
            &color,
            Noise::COLOR_LUMINANCE,
            ("Luma noise", if short { "Luma" } else { "Luma noise" }),
        );
        let mono = visible.matching(Recipe::is_monochrome);
        changed |= column.amount(
            ui,
            &mono,
            Noise::MONOCHROME_LUMINANCE,
            ("Mono noise", "Mono noise"),
        );
        let shadows = color.supporting(ShadowNeutralizeControls::STRENGTH.id);
        changed |= participant_rows(ui, &shadows, |ui| neutralize_shadows(ui, &shadows, column));
    });

    // Classic can edit Speckles independently of the Noise switch.
    let all = group.all.supporting(field::SPECKLES_ENABLED.field.id());
    let active = all.filter(|t| {
        t.camera
            .as_ref()
            .is_some_and(|m| t.settings.speckles_active(m.record().family))
    });
    let available = Group { all, active };
    changed |= ui
        .add_enabled_ui(available.enabled(), |ui| {
            let targets = available.visible();
            participant_rows(ui, targets, |ui| speckles(ui, targets, column))
        })
        .inner;
    let band = Group::for_switch(visible, &field::BANDING_ENABLED);
    changed |= ui
        .add_enabled_ui(group.enabled(), |ui| {
            participant_rows(ui, &band.all, |ui| banding(ui, &band, column))
        })
        .inner;
    changed
}

fn neutralize_shadows(ui: &mut egui::Ui, targets: &Targets, column: LabelColumn) -> bool {
    use ShadowNeutralizeControls as Shadow;
    let mut changed = false;
    crate::widgets::parameter_group(ui, |ui| {
        changed |= column.amount(
            ui,
            targets,
            Shadow::STRENGTH,
            ("Neutralize shadows", "Neutralize"),
        );
        super::sections::disclosure(ui, "Neutral Range", |ui| {
            for (input, label) in [
                (Shadow::SHADOW_EV, "Shadow limit"),
                (Shadow::COLOR_TOLERANCE, "Color tolerance"),
                (Shadow::HUE_WIDTH, "Hue width"),
            ] {
                changed |= column.amount(ui, targets, input, (label, label));
            }
        });
    });
    changed
}

fn speckles(ui: &mut egui::Ui, all: &Targets, column: LabelColumn) -> bool {
    let switch = field::SPECKLES_ENABLED;
    let group = Group::for_switch(all, &switch);
    let toggle = |ui: &mut egui::Ui| {
        help::control(
            column.switch(ui, "Speckles", switch.field, group.switch_value()),
            "Speckles",
        )
        .changed()
    };
    let methods = group.all.supporting(MerrillSpeckleControls::METHOD.id);
    if methods.is_empty() {
        return toggle(ui);
    }
    let methods = Group::new(methods, switch.enabled);
    let visible = methods.visible();
    let mut changed = false;
    crate::widgets::parameter_group(ui, |ui| {
        ui.horizontal(|ui| {
            changed |= toggle(ui);
            changed |= ui
                .add_enabled_ui(methods.enabled(), |ui| {
                    field::SPECKLE_METHOD.dropdown(ui, visible, "Speckle method", None)
                })
                .inner;
        });
        ui.add_enabled_ui(methods.enabled(), |ui| {
            changed |= column.amount(
                ui,
                visible,
                MerrillSpeckleControls::THRESHOLD,
                ("Speckle threshold", "Threshold"),
            );
            let compact =
                visible.matching(|s| s.noise.speckles.method == MerrillSpeckleMethod::Compact);
            if !compact.is_empty() {
                changed |= ui
                    .horizontal(|ui| {
                        let label = column.label(ui, "Size");
                        field::SPECKLE_SIZE.dropdown(ui, &compact, "Speckle size", Some(label))
                    })
                    .inner;
            }
        });
    });
    changed
}

fn banding(ui: &mut egui::Ui, group: &Group, column: LabelColumn) -> bool {
    let visible = group.visible();
    let mut changed = false;
    crate::widgets::parameter_group(ui, |ui| {
        ui.horizontal(|ui| {
            changed |= help::control(
                column.switch(
                    ui,
                    "Banding",
                    field::BANDING_ENABLED.field,
                    group.switch_value(),
                ),
                "Banding enabled",
            )
            .changed();
            changed |= ui
                .add_enabled_ui(group.enabled(), |ui| {
                    field::BANDING_METHOD.dropdown(ui, visible, "Banding method", None)
                })
                .inner;
        });
        ui.add_enabled_ui(group.enabled(), |ui| {
            let camera =
                visible.matching(|s| s.noise.banding.method == MerrillBandingMethod::Reference);
            changed |= participant_rows(ui, &camera, |ui| {
                let mut changed = column.bound_number(
                    ui,
                    (
                        if camera.iter().all(|t| t.settings.is_monochrome()) {
                            "Mono banding"
                        } else {
                            "Banding noise"
                        },
                        "Column strength",
                    ),
                    Adjustment::bound(&camera, field::COLUMN_STRENGTH),
                );
                changed |= reference_row_offsets(ui, &camera);
                changed
            });
            let directional =
                visible.matching(|s| s.noise.banding.method == MerrillBandingMethod::Directional);
            changed |= participant_rows(ui, &directional, |ui| {
                let rows = MerrillBandingControls::ROWS.id;
                let columns = MerrillBandingControls::COLUMNS.id;
                let mut changed = false;
                for (label, upright, quarter_turn) in [
                    ("Horizontal bands", rows, columns),
                    ("Vertical bands", columns, rows),
                ] {
                    super::sections::disclosure(ui, label, |ui| {
                        changed |= band_axis(ui, &directional, column, upright, quarter_turn);
                    });
                }
                changed
            });
        });
    });
    changed
}

fn reference_row_offsets(ui: &mut egui::Ui, camera: &Targets) -> bool {
    let switch = field::ROW_CORRECTION;
    let group = Group::for_switch(camera, &switch);
    help::control(
        common::checkbox(
            ui,
            "Correct row offsets",
            switch.field,
            group.switch_value(),
        ),
        "Correct row offsets",
    )
    .changed()
}

fn band_axis(
    ui: &mut egui::Ui,
    targets: &Targets,
    column: LabelColumn,
    upright: &str,
    quarter_turn: &str,
) -> bool {
    let mut changed = false;
    for (index, label) in BandingAxisControls::LABELS.into_iter().enumerate() {
        let (strength, size) = field::band(upright, quarter_turn, index);
        ui.push_id(index, |ui| {
            crate::widgets::parameter_subgroup(ui, |ui| {
                changed |= column.bound_number(
                    ui,
                    ("Band strength", label),
                    Adjustment::bound(targets, strength),
                );
                changed |= common::draw_adjustment(
                    ui,
                    Adjustment::bound(targets, size),
                    "Band size",
                    None,
                    RowControls {
                        step: Some(2.),
                        step_origin: 1.,
                        ..column.row_controls("Size")
                    },
                )
                .1
                .changed;
            });
        });
    }
    changed
}

fn texture_rows(ui: &mut egui::Ui, targets: &Targets) -> bool {
    let mut changed = false;
    let column = common::LabelColumn::new(ui);
    for (amount, size, name, short, size_name) in [
        (
            TextureControls::FINE,
            TextureControls::FINE_SIZE,
            "Fine detail",
            "Fine",
            "Fine size",
        ),
        (
            TextureControls::COARSE,
            TextureControls::COARSE_SIZE,
            "Coarse detail",
            "Coarse",
            "Coarse size",
        ),
    ] {
        crate::widgets::parameter_group(ui, |ui| {
            changed |= column.amount(ui, targets, amount, (name, short));
            changed |= column.amount(ui, targets, size, (size_name, "Size"));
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
            multi_edit_controls::begin(ctx, targets);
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
