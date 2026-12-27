//! Shares padded processing rows and a responsive right-aligned image-tool region.

use crate::{preferences::FolderMode, widgets};
use eframe::egui;
use foveonic::{render::Recipe, source::Metadata};

/// Export requires a photographic recipe, rather than an inspection-only source.
pub fn can_export(settings: &Recipe, metadata: Option<&Metadata>) -> bool {
    metadata.is_some_and(|metadata| {
        settings.validate_for_camera(metadata).is_ok()
            && foveonic::inspection::output_names(
                &settings.clone().into_request(),
                metadata.record.family,
                Some(metadata),
            )
            .contains(&"final")
    })
}

const GROUP_PADDING: i8 = 4;
const DESTINATION_MAX_WIDTH: f32 = 180.;

#[derive(Default)]
pub struct Actions {
    pub open_folder: Option<FolderMode>,
    pub destination: bool,
    pub settings: bool,
    pub process: bool,
}

pub struct State<'a> {
    pub process_blocker: Option<&'a str>,
    pub importing: bool,
    pub destination: Option<&'a std::path::Path>,
    pub destination_unavailable: bool,
}

fn container_frame() -> egui::Frame {
    egui::Frame::new()
        .inner_margin(GROUP_PADDING)
        .corner_radius(6)
}

pub fn container<R>(
    ui: &mut egui::Ui,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    container_frame().show(ui, contents)
}

/// Reserve group height so grouped and ungrouped controls share a centre.
pub fn row<R>(
    ui: &mut egui::Ui,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), widgets::button_group_height(ui)),
        egui::Layout::left_to_right(egui::Align::Center),
        contents,
    )
}

/// Keep the trailing group fixed while a narrow leading strip scrolls horizontally.
pub fn row_with_trailing(
    ui: &mut egui::Ui,
    trailing_width: f32,
    leading: impl FnOnce(&mut egui::Ui),
    trailing: impl FnOnce(&mut egui::Ui),
) {
    let available = ui.available_rect_before_wrap();
    let height = widgets::button_group_height(ui);
    let width = trailing_width.min(available.width());
    let mut start = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("row start")
            .max_rect(egui::Rect::from_min_size(
                available.min,
                egui::vec2(
                    (available.width() - width - ui.spacing().item_spacing.x).max(1.),
                    height,
                ),
            ))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    egui::ScrollArea::horizontal()
        .id_salt("row overflow")
        .auto_shrink([false, true])
        .show(&mut start, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), leading);
        });
    let mut end = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("row end")
            .max_rect(egui::Rect::from_min_size(
                egui::pos2(available.right() - width, available.top()),
                egui::vec2(width, height),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    trailing(&mut end);
    ui.advance_cursor_after_rect(start.min_rect().union(end.min_rect()));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Area {
    Processing,
    Tools,
}

/// Center one compact tool group, deriving its width from the same controls that draw it.
pub fn tool_group<R>(
    ui: &mut egui::Ui,
    widths: &[f32],
    draw: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let width = widths.iter().sum::<f32>()
        + ui.spacing().item_spacing.x * widths.len().saturating_sub(1) as f32
        + 2. * f32::from(widgets::BUTTON_GROUP_MARGIN);
    let rect = egui::Rect::from_center_size(
        ui.available_rect_before_wrap().center(),
        egui::vec2(width, widgets::ControlSize::Large.group_height()),
    );
    let mut group = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("image tools group")
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let result = widgets::button_group(&mut group, |ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), draw)
            .inner
    })
    .inner;
    ui.advance_cursor_after_rect(group.min_rect());
    result
}

/// Keep a tool region at the right edge and wrap before it when processing controls need room.
pub fn split(ui: &mut egui::Ui, tools_width: f32, mut draw: impl FnMut(&mut egui::Ui, Area)) {
    let height = widgets::button_group_height(ui);
    let available = ui.available_rect_before_wrap();
    let tools_width = tools_width.min(available.width());
    let gap = ui.spacing().item_spacing;
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut processing = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("processing row")
            .max_rect(egui::Rect::from_min_size(
                available.min,
                egui::vec2((available.width() - tools_width - gap.x).max(1.), height),
            ))
            .layout(layout),
    );
    row(&mut processing, |ui| draw(ui, Area::Processing));
    let used = processing.min_rect();
    let y = if used.right() + gap.x + tools_width <= available.right() + 0.01 {
        used.top()
    } else {
        used.bottom() + gap.y
    };
    let tools_rect = egui::Rect::from_min_size(
        egui::pos2(available.right() - tools_width, y),
        egui::vec2(tools_width, height),
    );
    ui.painter().vline(
        tools_rect.left(),
        tools_rect.y_range(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    let mut tools = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("photo tools")
            .max_rect(tools_rect)
            .layout(layout),
    );
    row(&mut tools, |ui| draw(ui, Area::Tools));
    ui.advance_cursor_after_rect(used.union(tools.min_rect()));
}

/// Keep status text in the row's remaining width and retain full details on hover.
pub fn status(ui: &mut egui::Ui, message: &str) -> egui::Response {
    let line = message.lines().collect::<Vec<_>>().join(" · ");
    let text = egui::RichText::new(line);
    let text = text.weak();
    // epaint rounds wrap widths to whole points, so a truncated label given a
    // fractional width can end up to half a point past the row and wrap the toolbar.
    ui.allocate_ui(egui::vec2(ui.available_width().floor(), 0.), |ui| {
        ui.add(egui::Label::new(text).truncate())
    })
    .inner
    .on_hover_text(message)
}

/// Return actions so folder dialogs and processing stay owned by the app.
pub fn show(ui: &mut egui::Ui, state: State<'_>) -> Actions {
    let mut actions = Actions::default();
    widgets::button_group(ui, |ui| {
        ui.horizontal_top(|ui| {
            for (mode, label, help) in [
                (
                    FolderMode::Browse,
                    "Browse…",
                    "Open a folder and save edits beside its originals.",
                ),
                (
                    FolderMode::Import,
                    "Import…",
                    "Open a folder for import. Source edits stay temporary and are saved only with imported originals.",
                ),
            ] {
                let selected = state.importing == (mode == FolderMode::Import);
                if widgets::button(ui, label, selected, egui::Vec2::ZERO)
                    .on_hover_text(help)
                    .clicked()
                {
                    actions.open_folder = Some(mode);
                }
            }
        });
    });
    let label = state.destination.map_or_else(
        || "Destination…".into(),
        |path| {
            format!(
                "Destination: {}",
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
            )
        },
    );
    let destination_unavailable = state.destination.is_some() && state.destination_unavailable;
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = widgets::button_padding(ui);
            let width = egui::WidgetText::from(label.as_str())
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Button,
                )
                .size()
                .x
                + 2. * widgets::button_padding(ui).x;
            let button = widgets::notice_style(
                ui,
                label.as_str(),
                destination_unavailable.then_some(widgets::Tint::Error),
            )
            .truncate();
            ui.add_sized(
                egui::vec2(
                    width.min(DESTINATION_MAX_WIDTH),
                    widgets::control_height(ui),
                ),
                button,
            )
        })
        .inner;
    crate::automation::button(&label, &response);
    let destination_help = state.destination.map_or_else(
        || "Choose the output folder".into(),
        |path| {
            if destination_unavailable {
                format!("Destination folder unavailable\n{}", path.display())
            } else {
                path.display().to_string()
            }
        },
    );
    actions.destination = response.on_hover_text(destination_help).clicked();
    actions.settings =
        widgets::button(ui, "Processing settings…", false, egui::Vec2::ZERO).clicked();
    actions.process = ui
        .add_enabled_ui(state.process_blocker.is_none(), |ui| {
            let help = if state.importing {
                "Process picked photos and save hidden decisions using Import settings."
            } else {
                "Process all highlighted photos using Browse settings."
            };
            widgets::button(ui, "Process", false, egui::Vec2::ZERO)
                .on_hover_text(help)
                .on_disabled_hover_text(state.process_blocker.unwrap_or_default())
        })
        .inner
        .clicked();
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;

    #[test]
    fn background_group_stays_on_the_first_row_at_the_right_edge_and_both_buttons_work() {
        for width in [300., 1000.] {
            let ctx = egui::Context::default();
            widgets::install_style(&ctx);
            let mut white = false;
            let mut frame = |time, events| {
                let mut first = egui::Rect::NOTHING;
                let mut group = egui::Rect::NOTHING;
                let _ = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 200.),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let right = ui.available_rect_before_wrap().right();
                                row_with_trailing(
                                    ui,
                                    50.,
                                    |ui| {
                                        widgets::button_group(ui, |ui| {
                                            widgets::centered_control_row(ui, |ui| {
                                                first = widgets::button(
                                                    ui,
                                                    "Preview",
                                                    false,
                                                    egui::Vec2::ZERO,
                                                )
                                                .rect;
                                            });
                                        });
                                        widgets::button_group(ui, |ui| {
                                            widgets::centered_control_row(ui, |ui| {
                                                widgets::button(
                                                    ui,
                                                    "Inspect Input Output Difference",
                                                    false,
                                                    egui::Vec2::ZERO,
                                                );
                                            });
                                        });
                                    },
                                    |ui| {
                                        group = crate::inspect::background(ui, &mut white).rect;
                                    },
                                );
                                assert!((group.right() - right).abs() < 1.);
                                assert!((group.center().y - first.center().y).abs() < 1.);
                            });
                        },
                    )
                    .discard_textures();
                (group, white)
            };
            let (group, _) = frame(0., vec![]);
            let sun = group.left_center() + egui::vec2(13., 0.);
            let moon = group.right_center() - egui::vec2(13., 0.);
            for (time, point, expected) in [(1., sun, true), (2., moon, false)] {
                let event = |pressed| egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(time, vec![egui::Event::PointerMoved(point), event(true)]);
                assert_eq!(frame(time + 0.1, vec![event(false)]).1, expected);
            }
        }
    }

    #[test]
    fn tool_region_stays_right_aligned_and_wraps_after_processing() {
        for width in [650., 1200.] {
            let ctx = egui::Context::default();
            let mut processing = egui::Rect::NOTHING;
            let mut tools = egui::Rect::NOTHING;
            let mut available = egui::Rect::NOTHING;
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 200.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            available = ui.available_rect_before_wrap();
                            split(ui, 300., |ui, area| {
                                let rect = ui
                                    .allocate_exact_size(
                                        egui::vec2(
                                            if area == Area::Processing { 500. } else { 300. },
                                            28.,
                                        ),
                                        egui::Sense::hover(),
                                    )
                                    .0;
                                match area {
                                    Area::Processing => processing = rect,
                                    Area::Tools => tools = rect,
                                }
                            });
                        });
                    },
                )
                .discard_textures();
            assert!(
                (tools.right() - available.right()).abs() < 0.01,
                "{width}: {tools:?}"
            );
            if width < 800. {
                assert!(tools.top() >= processing.bottom());
            } else {
                assert!((tools.center().y - processing.center().y).abs() < 0.01);
            }
        }
    }
    #[test]
    fn export_requires_a_supported_photographic_output() {
        use foveonic::source::{Matrix, MatrixEncoding, PropertyList};
        let settings = Recipe::new("Sunlight", "Standard");
        let mut metadata = Metadata::synthetic(
            foveonic::source::ProcessingFamily::Quattro,
            [5888, 3776],
            [("CAMMODEL".into(), "SIGMA sd Quattro".into())].into(),
        )
        .calibrated(foveonic::source::Calibration {
            processing_version: Some([3, 1, 2, 0]),
            ..Default::default()
        });
        for (name, value) in [("CAMERAID", 40.), ("CaptureISO", 100.)] {
            metadata.calibration.matrices.insert(
                name.into(),
                Matrix {
                    encoding: MatrixEncoding::Float32,
                    representation: "test",
                    dimensions: vec![1],
                    values: vec![value],
                },
            );
        }
        assert!(!can_export(&settings, None));
        assert!(
            !can_export(&settings, Some(&metadata)),
            "the camera offers no named choice"
        );
        for (key, value) in [("WB_DESC", "Sunlight"), ("CM_DESC", "Standard")] {
            metadata.record.properties.insert(key.into(), value.into());
        }
        for (key, name) in [
            ("WhiteBalanceGains", "Sunlight"),
            ("ColorModeCompensations", "Standard"),
        ] {
            metadata.calibration.lists.insert(
                key.into(),
                PropertyList::new(vec![(name.into(), "recorded".into())]).unwrap(),
            );
        }
        // The record names its choices when the metadata is described.
        let described =
            |metadata: &Metadata| metadata.clone().calibrated(metadata.calibration.clone());
        metadata = described(&metadata);
        let as_shot = Recipe::new(foveonic::render::AS_SHOT, foveonic::render::AS_SHOT);
        assert!(can_export(&as_shot, Some(&metadata)));
        metadata.record.properties.remove("WB_DESC");
        metadata = described(&metadata);
        assert!(!can_export(&as_shot, Some(&metadata)));
        assert!(can_export(&settings, Some(&metadata)));
        let mut mono = settings.clone();
        mono.rendering = foveonic::render::Rendering::Monochrome;
        assert!(can_export(&mono, Some(&metadata)));
        metadata.record.extent.stored[0] /= 2;
        assert!(!can_export(&settings, Some(&metadata)), "reduced input");
        metadata.record.extent.stored[0] *= 2;
        metadata.calibration.processing_version = Some([4, 0, 1, 0]);
        metadata
            .record
            .properties
            .insert("CAMMODEL".into(), "SIGMA sd Quattro H".into());
        assert!(!can_export(&settings, Some(&metadata)), "Tiger inspection");
    }

    #[test]
    fn inner_and_outer_containers_have_the_same_four_pixel_padding() {
        let ctx = egui::Context::default();
        let mut outer = egui::Rect::NOTHING;
        let mut inner = egui::Rect::NOTHING;
        let mut button = egui::Rect::NOTHING;
        let output = ctx
            .run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    outer = container(ui, |ui| {
                        inner = widgets::button_group(ui, |ui| {
                            button = widgets::button(ui, "Padding", false, egui::Vec2::ZERO).rect;
                        })
                        .response
                        .rect;
                    })
                    .response
                    .rect;
                });
            })
            .discard_textures();
        for (parent, child) in [(outer, inner), (inner, button)] {
            for gap in [
                child.left() - parent.left(),
                child.top() - parent.top(),
                parent.right() - child.right(),
                parent.bottom() - child.bottom(),
            ] {
                assert!((gap - 4.).abs() < 0.01);
            }
        }
        for shape in &output.shapes {
            if let egui::Shape::Rect(rect) = &shape.shape {
                if rect.rect == outer {
                    assert_eq!(rect.stroke.width, 0.);
                    assert_eq!(rect.fill, egui::Color32::TRANSPARENT);
                }
            }
        }
    }

    #[test]
    fn long_multiline_status_stays_after_settings_without_growing_the_toolbar() {
        for width in [220., 520.] {
            let ctx = egui::Context::default();
            let mut baseline_height: Option<f32> = None;
            for message in [
                "",
                "Checking import history…\nProcessing error: /Volumes/missing-drive/a/very/long/destination/path/photo.X3F could not be opened",
            ] {
                let mut settings = egui::Rect::NOTHING;
                let mut status = egui::Rect::NOTHING;
                let mut toolbar = egui::Rect::NOTHING;
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 200.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            toolbar = row(ui, |ui| {
                                settings =
                                    widgets::button(ui, "Settings", false, egui::Vec2::ZERO).rect;
                                status = super::status(ui, message).rect;
                            })
                            .response
                            .rect;
                        });
                    },
                ).discard_textures();
                assert!(status.left() >= settings.right());
                assert!(status.right() <= toolbar.right() + 0.01);
                if let Some(height) = baseline_height {
                    assert!((toolbar.height() - height).abs() < 0.01);
                } else {
                    baseline_height = Some(toolbar.height());
                }
                for shape in output.shapes {
                    if let egui::Shape::Text(text) = shape.shape {
                        assert_eq!(text.galley.rows.len(), 1, "status wrapped to another row");
                    }
                }
            }
        }
    }

    fn text_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .next_back()
            .unwrap()
    }

    fn frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        ready: bool,
        importing: bool,
    ) -> (Actions, egui::FullOutput) {
        let mut actions = Actions::default();
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200., 300.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        container(ui, |ui| {
                            row(ui, |ui| {
                                actions = show(
                                    ui,
                                    State {
                                        process_blocker: (!ready).then_some("Not ready"),
                                        importing,
                                        destination: None,
                                        destination_unavailable: false,
                                    },
                                );
                            });
                        });
                    });
                },
            )
            .discard_textures();
        (actions, output)
    }

    #[test]
    fn both_modes_share_one_row_and_process_obeys_readiness() {
        for importing in [false, true] {
            for ready in [true, false] {
                let ctx = egui::Context::default();
                widgets::install_style(&ctx);
                frame(&ctx, vec![], ready, importing);
                let (_, output) = frame(&ctx, vec![], ready, importing);
                let y = text_center(&output, "Browse…").y;
                for label in ["Import…", "Destination…", "Processing settings…", "Process"] {
                    let point = text_center(&output, label);
                    assert!((point.y - y).abs() < 1., "{label}");
                    let pointer = |pressed| egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    };
                    frame(
                        &ctx,
                        vec![egui::Event::PointerMoved(point), pointer(true)],
                        ready,
                        importing,
                    );
                    let (actions, _) = frame(&ctx, vec![pointer(false)], ready, importing);
                    assert_eq!(actions.process, ready && label == "Process");
                    assert_eq!(actions.settings, label == "Processing settings…");
                    assert_eq!(actions.destination, label == "Destination…");
                    assert_eq!(
                        actions.open_folder,
                        (label == "Import…").then_some(FolderMode::Import)
                    );
                }
            }
        }
    }

    /// Resizing a window steps through every physical pixel width. The range
    /// only needs enough widths to land a truncated status on fractional room.
    #[test]
    fn long_status_keeps_tools_on_one_row_at_every_window_pixel_size() {
        let mut wrapped = Vec::new();
        for pixels_per_point in [1., 1.5, 2.] {
            let ctx = egui::Context::default();
            widgets::install_style(&ctx);
            ctx.set_pixels_per_point(pixels_per_point);
            for pixels in 1800..1840 {
                let width = pixels as f32 / pixels_per_point;
                let mut processing = egui::Rect::NOTHING;
                let mut tools = egui::Rect::NOTHING;
                let _ = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 400.),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                split(ui, 300., |ui, area| match area {
                                    Area::Processing => {
                                        widgets::button(ui, "Settings", false, egui::Vec2::ZERO);
                                        processing =
                                            status(ui, &"A long status message ".repeat(20)).rect;
                                    }
                                    Area::Tools => {
                                        tools =
                                            widgets::button(ui, "Crop", false, egui::Vec2::ZERO)
                                                .rect;
                                    }
                                });
                            });
                        },
                    )
                    .discard_textures();
                if tools.top() >= processing.bottom() {
                    wrapped.push((pixels_per_point, pixels));
                }
            }
        }
        assert!(
            wrapped.is_empty(),
            "tools wrapped below status at {wrapped:?}"
        );
    }
}
