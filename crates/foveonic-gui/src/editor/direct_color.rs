//! Routes on-image color gestures into existing range sliders using asynchronous guide picks.

use crate::{
    multi_edit_controls::{
        field::{self, Channel},
        Edit,
    },
    photo_tools::{self, PendingPick, Pick, Tool},
    rendering::worker::{ColorPickReply, ColorPickRequest, ColorPickTool},
};
use eframe::egui;
use foveonic::render::Recipe;
use std::path::PathBuf;

#[path = "direct_color_settings.rs"]
mod settings;
pub use settings::Configuration;
use settings::Gesture;

const POINTS_PER_UNIT: f32 = 300.;
const DRAG_THRESHOLD: f32 = 3.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Target {
    #[default]
    Basic,
    Advanced,
}
impl Target {
    fn tool(self) -> ColorPickTool {
        match self {
            Self::Basic => ColorPickTool::Basic,
            Self::Advanced => ColorPickTool::Advanced,
        }
    }
}

#[derive(Clone)]
struct Drag {
    target: Target,
    range: Option<usize>,
    token: u64,
    pick: PendingPick,
    anchor: egui::Pos2,
    position: egui::Pos2,
    configuration: Configuration,
    moved: bool,
    released: bool,
    amounts: [f32; 3],
    /// The amounts already sent as edits, once the first edit is sent.
    applied: Option<[f32; 3]>,
    starts: Vec<BandValues>,
    weights: Option<[f32; 8]>,
    sample: Option<Result<foveonic::render::ColorRangeSample, String>>,
}

#[derive(Clone, Default)]
struct State {
    target: Target,
    configuration_menu: bool,
    /// The photo whose right-click settings menu is open.
    context_menu: Option<PathBuf>,
    configuration: Configuration,
    generation: u64,
    selected: usize,
    weights: [f32; 8],
    drag: Option<Drag>,
}
fn id() -> egui::Id {
    egui::Id::unique("direct color tool")
}
fn state(ctx: &egui::Context) -> State {
    ctx.data_mut(|d| d.get_temp(id())).unwrap_or_default()
}
fn store(ctx: &egui::Context, state: State) {
    ctx.data_mut(|d| d.insert_temp(id(), state));
}

pub fn active(ctx: &egui::Context) -> bool {
    photo_tools::selected(ctx) == Tool::ColorRange
}
pub fn menu_open(ctx: &egui::Context) -> bool {
    let s = state(ctx);
    s.configuration_menu || s.context_menu.is_some()
}
/// Panel buttons and D both need a usable source for the sample.
pub fn can_pick<'a>(
    advanced: bool,
    ready: bool,
    mut photos: impl ExactSizeIterator<Item = Option<&'a Recipe>>,
) -> bool {
    ready
        && (!advanced || photos.len() == 1)
        && photos.any(|photo| photo.is_some_and(|s| s.color_editor_enabled))
}

pub fn toggle(ctx: &egui::Context) {
    toggle_target(ctx, Target::Basic);
}
pub fn toggle_advanced(ctx: &egui::Context) {
    toggle_target(ctx, Target::Advanced);
}
pub fn advanced_active(ctx: &egui::Context) -> bool {
    let s = state(ctx);
    active(ctx) && s.target == Target::Advanced
}

fn toggle_target(ctx: &egui::Context, target: Target) {
    let on = active(ctx) && state(ctx).target == target;
    photo_tools::select(ctx, if on { Tool::Pointer } else { Tool::ColorRange });
    let mut s = state(ctx);
    s.target = target;
    store(ctx, s);
}
pub(crate) fn cancel(ctx: &egui::Context) {
    super::advanced_color::cancel_rename(ctx);
    let mut s = state(ctx);
    s.drag = None;
    s.configuration_menu = false;
    s.context_menu = None;
    s.generation += 1;
    store(ctx, s);
}
pub fn exit(ctx: &egui::Context) {
    cancel(ctx);
    photo_tools::release(ctx, Tool::ColorRange);
}
pub fn selection(ctx: &egui::Context) -> (usize, [f32; 8]) {
    let s = state(ctx);
    (s.selected, s.weights)
}
pub fn select(ctx: &egui::Context, selected: usize) {
    let mut s = state(ctx);
    s.selected = selected;
    s.weights = [0.; 8];
    s.drag = None;
    s.generation += 1;
    store(ctx, s);
}
pub fn configuration(ctx: &egui::Context) -> Configuration {
    state(ctx).configuration
}
pub fn configure(ctx: &egui::Context, mut configuration: Configuration) {
    configuration.normalize();
    let mut s = state(ctx);
    s.configuration = configuration;
    store(ctx, s);
}
pub fn dragging(ctx: &egui::Context) -> bool {
    state(ctx).drag.is_some()
}
/// The photo whose drag or settings menu is in progress.
pub fn held_photo(ctx: &egui::Context) -> Option<PathBuf> {
    let s = state(ctx);
    s.drag.map(|drag| drag.pick.path).or(s.context_menu)
}
/// Accept the drag's own changes on every recipient before checking the next frame.
pub fn edited(ctx: &egui::Context, pick: &Pick<'_>) {
    let mut s = state(ctx);
    if let Some(drag) = &mut s.drag {
        drag.pick = pick.pending();
        store(ctx, s);
    }
}
pub fn button(ui: &mut egui::Ui) {
    let mut s = state(ui.ctx());
    let (toggle, opened) = settings::tools(ui, active(ui.ctx()), &mut s.configuration);
    s.configuration_menu = opened;
    store(ui.ctx(), s);
    if toggle {
        toggle_target(ui.ctx(), Target::Basic);
    }
}

pub fn receive(ctx: &egui::Context, reply: ColorPickReply) {
    let mut s = state(ctx);
    if let Some(drag) = &mut s.drag {
        if drag.token == reply.token
            && drag.pick.path == reply.path
            && drag.target.tool() == reply.tool
        {
            drag.sample = Some(reply.sample);
        }
    }
    store(ctx, s);
}

type BandValues = [[f32; 3]; 8];

fn band_values(settings: &Recipe) -> BandValues {
    settings
        .photographic
        .color_editor
        .bands
        .map(|band| [band.hue, band.saturation, band.lightness])
}

fn band_edits(
    starts: &[BandValues],
    weights: [f32; 8],
    channel: Channel,
    amount: f32,
) -> impl Iterator<Item = Edit> + '_ {
    weights
        .into_iter()
        .enumerate()
        .filter(|(_, weight)| *weight != 0.)
        .map(move |(band, weight)| {
            channel.drag_band(
                band,
                starts.iter().map(|bands| bands[band][channel.index()]),
                amount * weight,
            )
        })
}

/// The pointer response and normalized position use the viewport's actual painted geometry.
/// Pending picks retain the gesture baseline, including when the mouse is released first.
/// Basic edits every editing photo. Advanced adds a range to a single photo.
pub fn photo(
    ui: &egui::Ui,
    response: &egui::Response,
    uv: Option<[f32; 2]>,
    selection: Option<&Pick<'_>>,
) -> (Vec<Edit>, Option<ColorPickRequest>) {
    let mut s = state(ui.ctx());
    let Some(pick) = selection.filter(|p| {
        p.settings.color_editor_enabled
            && (s.target == Target::Basic || p.targets.len() == 1)
            && (active(ui.ctx()) || s.drag.is_some())
    }) else {
        s.drag = None;
        s.context_menu = None;
        store(ui.ctx(), s);
        return (Vec::new(), None);
    };
    let path = pick.path;
    let settings = pick.settings;
    let (down, position, alt, pan) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
            i.modifiers.alt,
            i.key_down(egui::Key::Space),
        )
    });
    if active(ui.ctx()) {
        response.context_menu(|ui| settings::controls(ui, &mut s.configuration));
    }
    s.context_menu = (active(ui.ctx()) && response.context_menu_opened()).then(|| path.to_owned());
    if active(ui.ctx()) && response.hovered() && !pan {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    if pan && active(ui.ctx()) {
        s.drag = None;
        store(ui.ctx(), s);
        return (Vec::new(), None);
    }
    let mut request = None;
    if s.drag.as_ref().is_some_and(|d| !pick.matches(&d.pick)) {
        s.drag = None;
    }
    // A fresh press is required after a recipe/photo change or while Space pans.
    let pressed = photo_tools::pick_pressed(response);
    if ui.input(|i| i.pointer.primary_pressed()) && !pressed {
        s.drag = None;
    }
    if active(ui.ctx()) && pressed && !pan {
        if let (Some(uv), Some(anchor)) = (uv, position) {
            s.generation += 1;
            s.drag = Some(Drag {
                token: s.generation,
                target: s.target,
                range: None,
                pick: pick.pending(),
                anchor,
                position: anchor,
                configuration: s.configuration,
                moved: false,
                released: false,
                amounts: [0.; 3],
                applied: None,
                starts: pick
                    .targets
                    .iter()
                    .map(|(_, recipe)| band_values(recipe))
                    .collect(),
                weights: None,
                sample: None,
            });
            crate::activity::communicate(
                ui.ctx(),
                crate::activity::Event::Operation("Selecting color…".into()),
            );
            request = Some(ColorPickRequest {
                tool: s.target.tool(),
                token: s.generation,
                path: path.to_owned(),
                recipe: settings.clone(),
                uv,
            });
        }
    }
    let mut edits = Vec::new();
    let mono = settings.is_monochrome();
    if let Some(drag) = &mut s.drag {
        if let Some(sample) = drag.sample.take() {
            let selected = sample.and_then(|sample| {
                s.weights = sample.weights;
                match drag.target {
                    Target::Basic => {
                        s.selected = sample
                            .weights
                            .iter()
                            .enumerate()
                            .filter(|(_, w)| **w > 0.)
                            .max_by(|a, b| a.1.total_cmp(b.1))
                            .map(|(i, _)| i)
                            .ok_or("No reliable color at this point")?;
                    }
                    Target::Advanced => {
                        if sample.color[2] <= 0.5 {
                            return Err("Choose a more colorful area".into());
                        }
                        let range = foveonic::render::AdvancedColorRange {
                            hue: sample.color[0],
                            saturation: [
                                (sample.color[1] - 0.25).max(0.),
                                (sample.color[1] + 0.25).min(1.),
                            ],
                            ..Default::default()
                        };
                        let index = settings.photographic.color_editor.advanced.count;
                        if index == foveonic::render::MAX_COLOR_RANGES {
                            return Err("The range list is full".into());
                        }
                        edits.push(field::append_range(range));
                        drag.range = Some(index);
                        super::advanced_color::select(ui.ctx(), index);
                    }
                }
                Ok(sample.weights)
            });
            drag.weights = Some(selected.clone().unwrap_or_default());
            crate::activity::communicate(
                ui.ctx(),
                match selected {
                    Ok(_) => crate::activity::Event::Operation("Color selected.".into()),
                    Err(message) => crate::activity::Event::Error(message),
                },
            );
        }
        let previous = drag.position;
        if !drag.released && (down || ui.input(|i| i.pointer.primary_released())) {
            if let Some(position) = position {
                drag.position = position;
            }
        }
        let total = drag.position - drag.anchor;
        let delta = if !drag.moved && total.length() > DRAG_THRESHOLD {
            drag.moved = true;
            total
        } else if drag.moved {
            drag.position - previous
        } else {
            egui::Vec2::ZERO
        };
        // Both axes contribute to the same gesture. Keep accumulated amounts
        // separate so Option can change assignments without losing earlier edits.
        for (horizontal, distance) in [(true, delta.x), (false, -delta.y)] {
            if let Some(channel) = drag
                .configuration
                .channel(Gesture::from_axis(horizontal, alt))
            {
                drag.amounts[channel.index()] +=
                    distance / POINTS_PER_UNIT * (drag.configuration.sensitivity / 50.);
            }
        }
        if let Some(weights) = drag.weights {
            let applied = drag.applied.unwrap_or_default();
            match drag.target {
                Target::Basic if drag.moved => {
                    for channel in Channel::ALL {
                        if !mono || matches!(channel, Channel::Lightness) {
                            let i = channel.index();
                            if drag.amounts[i] != applied[i] {
                                edits.extend(band_edits(
                                    &drag.starts,
                                    weights,
                                    channel,
                                    drag.amounts[i],
                                ));
                            }
                        }
                    }
                    drag.applied = Some(drag.amounts);
                }
                Target::Advanced if drag.applied != Some(drag.amounts) => {
                    if let Some(index) = drag.range {
                        for channel in Channel::ALL {
                            let i = channel.index();
                            if (!mono || matches!(channel, Channel::Lightness))
                                && drag.amounts[i] != applied[i]
                            {
                                edits.push(channel.picked_amount(index, drag.amounts[i]));
                            }
                        }
                        drag.applied = Some(drag.amounts);
                    }
                }
                _ => {}
            }
        }
        drag.released |= !down;
        if drag.released {
            photo_tools::release(ui.ctx(), Tool::ColorRange);
        }
        if drag.released && drag.weights.is_some() {
            s.drag = None;
        }
    }
    store(ui.ctx(), s);
    (edits, request)
}

#[cfg(test)]
#[path = "direct_color_test.rs"]
mod tests;
