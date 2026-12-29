//! Edits layer proportions inside a fixed dashed triangle on a CIE xy guide.

use super::{push_for, show_feedback, Edit, FeedbackValue, Field, Targets};
use crate::automation;
use eframe::egui::{self, Color32, Pos2, Vec2};
use foveonic::render::controls::MONOCHROME_MIX;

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

const HIT_RADIUS: f32 = 9.;
const KEY_STEP: f32 = 2.;
type Mix = [f32; 3];
const MIX: Field<Mix> = Field::new(MONOCHROME_MIX.id);

#[derive(Clone)]
struct Dot {
    weights: Mix,
    members: Vec<usize>,
}

pub struct Mixer {
    targets: Targets,
    dots: Vec<Dot>,
}

pub fn participants(ctx: &egui::Context) -> Mixer {
    let targets = Targets::current(ctx)
        .supporting(MIX.id())
        .matching(|s| crate::editor::Scope::Tool(crate::editor::Section::Mix).applies_to(s));
    Mixer::bind(targets)
}

impl Mixer {
    fn bind(targets: Targets) -> Self {
        let mut dots: Vec<Dot> = Vec::new();
        for (index, target) in targets.iter().enumerate() {
            let weights = MONOCHROME_MIX.read(&target.settings);
            if let Some(dot) = dots.iter_mut().find(|dot| dot.weights == weights) {
                dot.members.push(index);
            } else {
                dots.push(Dot {
                    weights,
                    members: vec![index],
                });
            }
        }
        Self { targets, dots }
    }

    pub fn is_empty(&self) -> bool {
        self.dots.is_empty()
    }

    fn group(&self, dots: &[Dot]) -> Targets {
        match dots {
            [] => Targets::default(),
            [dot] => self.targets.subset(&dot.members),
            _ => self.targets.clone(),
        }
    }

    fn assign(&self, ctx: &egui::Context, dot: &Dot, value: Mix) -> bool {
        let targets = self.targets.subset(&dot.members);
        if targets
            .iter()
            .all(|t| MONOCHROME_MIX.read(&t.settings) == value)
        {
            return false;
        }
        push_for(ctx, &targets, Edit::set(MIX, &value));
        true
    }

    // A single input frame can contain both the press and its release.
    fn press(&self, response: &egui::Response, corners: [Pos2; 3]) -> Option<Press> {
        let ctx = &response.ctx;
        let row = response.id;
        let pass = ctx.cumulative_pass_nr();
        let previous = ctx
            .data_mut(|d| d.remove_temp::<Option<Press>>(id()))
            .flatten();
        if response.is_pointer_button_down_on() || response.clicked() {
            let origin = ctx.input(|i| {
                i.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
            });
            if let Some(origin) = origin {
                let dot = hit(corners, &self.dots, origin);
                return Some(Press {
                    pass,
                    row,
                    origin,
                    dots: dot.map_or(&self.dots[..], std::slice::from_ref).to_vec(),
                    on_dot: dot.is_some(),
                });
            }
        }
        let mut press = previous.filter(|p| p.row == row && p.pass + 1 == pass)?;
        press.pass = pass;
        Some(press)
    }

    fn edit(&self, response: &egui::Response, corners: [Pos2; 3], press: Option<&Press>) -> bool {
        let ctx = &response.ctx;
        let mut changed = false;
        if let Some(p) = press {
            if response.clicked() || response.dragged() {
                response.request_focus();
            }
            if response.double_clicked() {
                push_for(
                    ctx,
                    &self.group(&p.dots),
                    Edit::Reset {
                        pointer: MIX.id().into(),
                        camera: ctx.input(|i| i.modifiers.alt),
                    },
                );
                changed = true;
            } else if let Some(pos) = response.interact_pointer_pos() {
                if response.clicked() && self.targets.len() == 1 && !p.on_dot {
                    changed = self.assign(ctx, &p.dots[0], snap(corners, pos));
                } else if response.dragged() || response.drag_stopped() {
                    let delta = pos - p.origin;
                    for dot in &p.dots {
                        let value = if delta == Vec2::ZERO {
                            dot.weights
                        } else {
                            snap(corners, position(corners, dot.weights) + delta)
                        };
                        changed |= self.assign(ctx, dot, value);
                    }
                }
            }
        } else if response.has_focus() {
            let delta = ctx.input(nudge);
            if delta != Vec2::ZERO {
                for dot in &self.dots {
                    changed |= self.assign(
                        ctx,
                        dot,
                        mix_at(corners, position(corners, dot.weights) + delta),
                    );
                }
            }
        }
        changed
    }

    fn observe(&self, ui: &egui::Ui, response: &egui::Response, active: &Targets) {
        #[cfg(test)]
        super::record_binding(ui.ctx(), MIX.id());
        if automation::enabled() {
            let photos = |group: &Targets| {
                group
                    .iter()
                    .map(|t| t.path.to_string_lossy().into_owned())
                    .collect()
            };
            let dots = self
                .dots
                .iter()
                .map(|dot| automation::MixDot {
                    weights: dot.weights,
                    photos: photos(&self.targets.subset(&dot.members)),
                })
                .collect();
            automation::mixer(ui, response, MIX.id(), dots, photos(active));
        }
    }
}

#[derive(Clone)]
struct Press {
    row: egui::Id,
    pass: u64,
    origin: Pos2,
    dots: Vec<Dot>,
    on_dot: bool,
}

fn nudge(input: &egui::InputState) -> Vec2 {
    let mut delta = Vec2::ZERO;
    for event in &input.events {
        if let egui::Event::Key {
            key,
            modifiers: egui::Modifiers::NONE,
            pressed: true,
            ..
        } = event
        {
            match key {
                egui::Key::ArrowRight => delta.x += KEY_STEP,
                egui::Key::ArrowLeft => delta.x -= KEY_STEP,
                egui::Key::ArrowDown => delta.y += KEY_STEP,
                egui::Key::ArrowUp => delta.y -= KEY_STEP,
                _ => {}
            }
        }
    }
    delta
}

fn hit(corners: [Pos2; 3], dots: &[Dot], p: Pos2) -> Option<&Dot> {
    let distance = |dot: &Dot| position(corners, dot.weights).distance_sq(p);
    dots.iter()
        .filter(|dot| distance(dot) <= HIT_RADIUS * HIT_RADIUS)
        .min_by(|a, b| {
            distance(a)
                .total_cmp(&distance(b))
                .then_with(|| a.weights.partial_cmp(&b.weights).expect("finite weights"))
        })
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

fn id() -> egui::Id {
    egui::Id::unique("monochrome mixer")
}

pub fn response(ctx: &egui::Context) -> Option<egui::Response> {
    ctx.read_response(ctx.data(|data| data.get_temp::<egui::Id>(id()))?)
}

fn percentages(mix: Mix) -> String {
    let [r, g, b] = mix.map(|v| crate::widgets::format_parameter_value(f64::from(v) * 100.));
    format!("R {r}%  G {g}%  B {b}%")
}

pub fn show(ui: &mut egui::Ui, mixer: &Mixer) -> bool {
    let mixed = mixer.dots.len() > 1;
    ui.horizontal(|ui| {
        crate::help::control(ui.label("Color Mix"), "Color Mix");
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
    let ctx = ui.ctx();
    let row = mixer.targets.iter().fold(id(), |row, t| row.with(&t.path));
    ctx.data_mut(|data| data.insert_temp(id(), row));
    let mut response = ui.interact(rect, row, egui::Sense::click_and_drag());
    let corners = crate::chromaticity::corners(rect);
    let hovered = response
        .hover_pos()
        .and_then(|p| hit(corners, &mixer.dots, p));
    let press = mixer.press(&response, corners);
    let active = if let Some(p) = &press {
        if p.on_dot || response.dragged() {
            &p.dots[..]
        } else {
            &[]
        }
    } else if !ui.input(|i| i.pointer.any_down()) {
        hovered.map_or(&[][..], std::slice::from_ref)
    } else {
        &[]
    };
    let group = mixer.group(active);
    show_feedback(ctx, &group, |_| FeedbackValue::Mix);
    mixer.observe(ui, &response, &group);

    let changed = mixer.edit(&response, corners, press.as_ref());
    paint(ui, rect, corners, &mixer.dots, active);
    if let Some(p) = press.filter(|_| ui.input(|i| i.pointer.primary_down())) {
        ctx.data_mut(|data| data.insert_temp(id(), Some(p)));
    }
    if changed {
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Slider, ui.is_enabled(), "Color Mix")
    });
    crate::help::control(response, "Color Mix");
    if let Some(dot) = hovered.or_else(|| match &mixer.dots[..] {
        [only] => Some(only),
        _ => None,
    }) {
        ui.label(percentages(dot.weights));
    } else {
        ui.label("Multi");
    }
    changed
}

fn paint(ui: &egui::Ui, rect: egui::Rect, corners: [Pos2; 3], dots: &[Dot], active: &[Dot]) {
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
    for dot in dots {
        let selected = dots.len() == 1
            || active
                .iter()
                .any(|a| a.members.iter().any(|i| dot.members.contains(i)));
        let at = position(corners, dot.weights);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multi_edit_controls as panel;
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
                        assert!(!show(ui, &Mixer::bind(Targets::current(ui.ctx()))));
                        assert!(panel::finish(ui.ctx()).is_empty());
                    });
                })
                .discard_textures();
        }
    }
}
