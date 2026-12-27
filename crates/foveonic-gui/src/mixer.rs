//! Edits layer proportions inside a fixed dashed triangle on a CIE xy guide.

use eframe::egui::{self, Color32, Pos2, Vec2};

fn position(corners: [Pos2; 3], mix: [f32; 3]) -> Pos2 {
    (corners[0].to_vec2() * mix[0] + corners[1].to_vec2() * mix[1] + corners[2].to_vec2() * mix[2])
        .to_pos2()
}
fn barycentric(corners: [Pos2; 3], point: Pos2) -> [f32; 3] {
    let [a, b, c] = corners;
    let r = (b.y - c.y).mul_add(point.x - c.x, (c.x - b.x) * (point.y - c.y))
        / (b.y - c.y).mul_add(a.x - c.x, (c.x - b.x) * (a.y - c.y));
    let g = (c.y - a.y).mul_add(point.x - c.x, (a.x - c.x) * (point.y - c.y))
        / (b.y - c.y).mul_add(a.x - c.x, (c.x - b.x) * (a.y - c.y));
    [r, g, 1. - r - g]
}
fn mix_at(corners: [Pos2; 3], point: Pos2) -> [f32; 3] {
    let inside = barycentric(corners, point);
    if inside.iter().all(|v| *v >= 0.) {
        return inside;
    }
    // Project to the nearest triangle edge, not to a separately clamped rectangular control.
    let mut closest = corners[0];
    let mut distance = f32::INFINITY;
    for i in 0..3 {
        let start = corners[i];
        let edge = corners[(i + 1) % 3] - start;
        let projected = start + edge * ((point - start).dot(edge) / edge.length_sq()).clamp(0., 1.);
        if point.distance_sq(projected) < distance {
            closest = projected;
            distance = point.distance_sq(projected);
        }
    }
    let mix = barycentric(corners, closest).map(|v| v.max(0.));
    let sum = mix.iter().sum::<f32>();
    mix.map(|v| v / sum)
}

const MIX: &str = "/monochrome/mix";
const HIT_RADIUS: f32 = 9.;
const KEY_STEP: f32 = 2.;
type Mix = [f32; 3];

use crate::multi_edit_controls::{self as panel, Targets};
use std::path::Path;

pub fn participants(ctx: &egui::Context) -> Targets {
    Targets::current(ctx)
        .supporting(MIX)
        .matching(|s| crate::editor::Scope::Tool(crate::editor::Section::Mix).applies_to(s))
}

#[derive(Clone)]
struct Drag {
    origin: Pos2,
    start: Vec<Mix>,
    members: Vec<usize>,
}

fn hit(corners: [Pos2; 3], mixes: &[Mix], p: Pos2) -> Option<Mix> {
    let distance = |&v: &Mix| position(corners, v).distance_sq(p);
    mixes
        .iter()
        .copied()
        .filter(|v| distance(v) <= HIT_RADIUS * HIT_RADIUS)
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
}

fn members(mixes: &[Mix], point: Option<Mix>) -> Vec<usize> {
    (0..mixes.len())
        .filter(|&i| point.is_none_or(|v| v == mixes[i]))
        .collect()
}

fn snap(corners: [Pos2; 3], point: Pos2) -> Mix {
    if let Some(i) = corners.iter().position(|c| c.distance(point) <= HIT_RADIUS) {
        let mut pure = [0.; 3];
        pure[i] = 1.;
        pure
    } else {
        mix_at(corners, point)
    }
}

pub fn id() -> egui::Id {
    egui::Id::unique("monochrome mixer")
}

pub fn highlighted(ctx: &egui::Context, path: &Path) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<u64>(id().with(path))) == Some(pass)
}

pub fn percentages(mix: Mix) -> String {
    let [r, g, b] = mix.map(|v| crate::widgets::format_parameter_value(f64::from(v) * 100.));
    format!("R {r}%  G {g}%  B {b}%")
}

pub fn show(ui: &mut egui::Ui, targets: &Targets) -> bool {
    let total = Targets::current(ui.ctx()).len();
    targets.show(ui, |ui| {
        ui.add_enabled_ui(panel::all_defaults_ready(ui.ctx()), |ui| {
            draw(ui, targets, total)
        })
        .inner
    })
}

fn draw(ui: &mut egui::Ui, targets: &Targets, total: usize) -> bool {
    let current: Vec<_> = targets.iter().map(|t| t.settings.monochrome.mix).collect();
    let mixed = current.windows(2).any(|w| w[0] != w[1]);

    ui.horizontal(|ui| {
        crate::help::control(ui.label("Color Mix"), "Color Mix");
        if targets.len() < total {
            ui.weak(format!("{}/{total}", targets.len()));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            crate::sections::editing_handle(ui, crate::preferences::EditingSection::Mix);
        });
    });
    if mixed {
        ui.small("Drag a dot to edit its photos, or drag empty space to move all.");
    } else {
        ui.small("Mix proportions");
    }
    let width = ui.available_width().min(280.);
    let (_, rect) = ui.allocate_space(Vec2::new(width, width * 0.90 / 0.80));
    let mut response = ui.interact(rect, id(), egui::Sense::click_and_drag());
    let corners = crate::chromaticity::corners(rect);
    let drag_id = response.id.with(panel::selection_id(ui.ctx()));
    let hovered = response.hover_pos().and_then(|p| hit(corners, &current, p));
    if response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
            let drag = Drag {
                origin,
                start: current.clone(),
                members: members(&current, hit(corners, &current, origin)),
            };
            ui.ctx().data_mut(|d| d.insert_temp(drag_id, drag));
        }
    }
    let drag = ui.ctx().data(|d| d.get_temp::<Drag>(drag_id));
    let active = if response.dragged() {
        drag.as_ref().map(|d| d.members.clone())
    } else {
        hovered.map(|v| members(&current, Some(v)))
    };
    if let Some(indices) = &active {
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx().data_mut(|data| {
            for target in targets.subset(indices).iter() {
                data.insert_temp(id().with(&target.path), pass);
            }
        });
    }
    if response.clicked() || response.dragged() {
        response.request_focus();
    }
    let mut changed = false;
    let mut assign = |i: usize, v: Mix| {
        if v != current[i] {
            targets
                .subset(&[i])
                .show(ui, |ui| panel::assign(ui.ctx(), MIX, v));
            changed = true;
        }
    };
    if let Some(p) = response.interact_pointer_pos() {
        if response.double_clicked() {
            let indices = members(&current, hit(corners, &current, p));
            targets
                .subset(&indices)
                .show(ui, |ui| panel::reset(ui.ctx(), MIX));
            changed = true;
        } else if response.clicked() && current.len() == 1 && hovered.is_none() {
            assign(0, snap(corners, p));
        } else if response.dragged() || response.drag_stopped() {
            if let Some(d) = &drag {
                let delta = p - d.origin;
                for &i in &d.members {
                    let start = d.start[i];
                    assign(
                        i,
                        if delta == Vec2::ZERO {
                            start
                        } else {
                            snap(corners, position(corners, start) + delta)
                        },
                    );
                }
            }
        }
    } else if response.has_focus() {
        let delta = response.ctx.input(|i| {
            Vec2::new(
                f32::from(i.key_pressed(egui::Key::ArrowRight))
                    - f32::from(i.key_pressed(egui::Key::ArrowLeft)),
                f32::from(i.key_pressed(egui::Key::ArrowDown))
                    - f32::from(i.key_pressed(egui::Key::ArrowUp)),
            )
        }) * KEY_STEP;
        if delta != Vec2::ZERO {
            for (i, &v) in current.iter().enumerate() {
                assign(i, mix_at(corners, position(corners, v) + delta));
            }
        }
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        ui.ctx().data_mut(|d| d.remove::<Drag>(drag_id));
    }
    crate::chromaticity::paint(ui, rect);
    let path = [corners[0], corners[1], corners[2], corners[0]];
    ui.painter().extend(egui::Shape::dashed_line(
        &path,
        egui::Stroke::new(3_f32, Color32::BLACK),
        6.,
        4.,
    ));
    ui.painter().extend(egui::Shape::dashed_line(
        &path,
        egui::Stroke::new(1.5_f32, Color32::WHITE),
        6.,
        4.,
    ));
    for (i, label) in ["R", "G", "B"].into_iter().enumerate() {
        let offset = (corners[i] - position(corners, [1. / 3.; 3])).normalized() * 12.;
        ui.painter().text(
            corners[i] + offset,
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.),
            ui.visuals().text_color(),
        );
    }
    for (i, &v) in current.iter().enumerate() {
        if current[..i].contains(&v) {
            continue;
        }
        let selected = active.as_ref().is_some_and(|group| group.contains(&i)) || !mixed;
        let at = position(corners, v);
        ui.painter().circle_filled(
            at,
            5.,
            if selected {
                Color32::WHITE
            } else {
                Color32::BLACK
            },
        );
        ui.painter().circle_stroke(
            at,
            5.,
            egui::Stroke::new(
                1.5,
                if selected {
                    Color32::BLACK
                } else {
                    Color32::WHITE
                },
            ),
        );
    }
    if changed {
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Slider, ui.is_enabled(), "Color Mix")
    });
    crate::help::control(response, "Color Mix");
    if let Some(value) = hovered.or_else(|| current.first().copied().filter(|_| !mixed)) {
        ui.label(percentages(value));
    } else {
        ui.label("Multi");
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;
    #[test]
    fn corners_center_edges_and_outside_are_valid_mixtures() {
        let corners = crate::chromaticity::corners(egui::Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(260., 275.),
        ));
        for i in 0..3 {
            let mut expected = [0.; 3];
            expected[i] = 1.;
            let actual = mix_at(corners, corners[i]);
            assert!(actual
                .into_iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 0.00001));
        }
        for mix in [
            [1. / 3.; 3],
            [0.5, 0.5, 0.],
            [0., 0.25, 0.75],
            [0.8, 0.1, 0.1],
        ] {
            let actual = mix_at(corners, position(corners, mix));
            for i in 0..3 {
                assert!((actual[i] - mix[i]).abs() < 0.00001);
            }
        }
        for point in [
            Pos2::new(-500., -500.),
            Pos2::new(800., 500.),
            Pos2::new(130., 800.),
        ] {
            let mix = mix_at(corners, point);
            assert!(mix.iter().all(|v| *v >= 0.));
            assert!((mix.iter().sum::<f32>() - 1.).abs() < 0.00001);
        }
    }
    #[test]
    fn drawing_the_guide_preserves_the_saved_layer_weights() {
        let context = egui::Context::default();
        let original = [0.72, 0.08, 0.20];
        let mut settings = foveonic::render::Recipe::default();
        settings.monochrome.mix = original;
        for _ in 0..3 {
            let _ = context
                .run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        panel::begin_with_numeric(
                            ui.ctx(),
                            vec![settings.clone()],
                            vec![settings.clone()],
                        );
                        assert!(!show(ui, &Targets::current(ui.ctx())));
                        assert!(panel::finish(ui.ctx()).is_empty());
                    });
                })
                .discard_textures();
        }
    }
}
