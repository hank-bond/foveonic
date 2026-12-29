//! Selects a neutral patch asynchronously and keeps Custom balance separate from camera presets.

use crate::{
    photo_tools::{self, PendingPick, Pick, Tool},
    rendering::worker::{ColorPickReply, ColorPickRequest, ColorPickTool},
};
use eframe::egui;
use foveonic::render::WhiteBalanceBias;
use std::path::{Path, PathBuf};

#[derive(Clone)]
struct Pending {
    token: u64,
    pick: PendingPick,
    result: Option<Result<WhiteBalanceBias, String>>,
}

#[derive(Clone, Default)]
struct State {
    token: u64,
    source: Option<PathBuf>,
    pending: Option<Pending>,
    pressed: Option<PendingPick>,
}
fn state(ctx: &egui::Context) -> State {
    ctx.data_mut(|d| d.get_temp(egui::Id::unique("White balance picker")))
        .unwrap_or_default()
}
fn store(ctx: &egui::Context, s: State) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("White balance picker"), s));
}
pub fn active(ctx: &egui::Context) -> bool {
    photo_tools::selected(ctx) == Tool::WhiteBalance
}
pub fn pending(ctx: &egui::Context) -> bool {
    state(ctx).pending.is_some()
}
/// The photo whose pick is waiting for its sample.
pub fn held_photo(ctx: &egui::Context) -> Option<PathBuf> {
    let s = state(ctx);
    s.pressed
        .or_else(|| s.pending.map(|p| p.pick))
        .map(|p| p.path)
}
pub(crate) fn cancel(ctx: &egui::Context) {
    let s = state(ctx);
    store(
        ctx,
        State {
            token: s.token + 1,
            source: s.source,
            ..Default::default()
        },
    );
}
pub fn exit(ctx: &egui::Context) {
    cancel(ctx);
    photo_tools::release(ctx, Tool::WhiteBalance);
}
pub fn source(ctx: &egui::Context, path: Option<&Path>) {
    if state(ctx).source.as_deref() != path {
        exit(ctx);
        let mut s = state(ctx);
        s.source = path.map(Path::to_owned);
        store(ctx, s);
    }
}
pub fn button(ui: &mut egui::Ui, height: f32) {
    let on = active(ui.ctx());
    let button = crate::widgets::icon_button_with_height(ui, "Pick white balance", on, height);
    crate::widgets::eyedropper_icon(ui, &button, on);
    if button
        .on_hover_text("Pick a neutral gray or white area in the photograph.")
        .clicked()
    {
        toggle(ui.ctx());
    }
}
pub fn toggle(ctx: &egui::Context) {
    photo_tools::select(
        ctx,
        if active(ctx) {
            Tool::Pointer
        } else {
            Tool::WhiteBalance
        },
    );
}
pub fn receive(ctx: &egui::Context, reply: &ColorPickReply) -> bool {
    if reply.tool != ColorPickTool::WhiteBalance {
        return false;
    }
    let mut s = state(ctx);
    if let Some(pending) = s
        .pending
        .as_mut()
        .filter(|p| p.token == reply.token && p.pick.path == reply.path)
    {
        pending.result = Some(
            reply
                .sample
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|sample| {
                    WhiteBalanceBias::from_sample([
                        sample.color[0],
                        sample.color[1],
                        sample.color[2],
                    ])
                    .map_err(|e| e.to_string())
                }),
        );
    }
    store(ctx, s);
    true
}
/// Returns the picked bias.
pub fn photo(
    ui: &egui::Ui,
    response: &egui::Response,
    uv: Option<[f32; 2]>,
    selection: Option<&Pick<'_>>,
) -> (Option<WhiteBalanceBias>, Option<ColorPickRequest>) {
    let mut s = state(ui.ctx());
    let Some(pick) = selection.filter(|p| !p.settings.is_monochrome()) else {
        s.pending = None;
        s.pressed = None;
        store(ui.ctx(), s);
        return (None, None);
    };
    s.pressed.take_if(|pressed| !pick.matches(pressed));
    if s.pending.as_ref().is_some_and(|p| !pick.matches(&p.pick)) {
        s.pending = None;
    }
    let mut picked = None;
    if let Some(result) = s.pending.as_mut().and_then(|p| p.result.take()) {
        s.pending = None;
        match result {
            Ok(balance) => {
                picked = Some(balance);
                crate::activity::communicate(
                    ui.ctx(),
                    crate::activity::Event::Operation("White balance selected.".into()),
                );
            }
            Err(error) => {
                crate::activity::communicate(ui.ctx(), crate::activity::Event::Error(error));
            }
        }
    }
    let pan = ui.input(|i| i.key_down(egui::Key::Space));
    if active(ui.ctx()) && response.hovered() && !pan {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let mut request = None;
    if active(ui.ctx()) && !pan && photo_tools::pick_pressed(response) {
        s.pressed = Some(pick.pending());
    }
    if ui.input(|i| i.pointer.primary_released()) {
        if let (Some(pressed), Some(uv)) =
            (s.pressed.take().filter(|_| response.clicked() && !pan), uv)
        {
            s.token += 1;
            s.pending = Some(Pending {
                token: s.token,
                pick: pressed,
                result: None,
            });
            crate::activity::communicate(
                ui.ctx(),
                crate::activity::Event::Operation("Selecting white balance…".into()),
            );
            request = Some(ColorPickRequest {
                tool: ColorPickTool::WhiteBalance,
                token: s.token,
                path: pick.path.to_owned(),
                recipe: pick.settings.clone(),
                uv,
            });
            photo_tools::release(ui.ctx(), Tool::WhiteBalance);
        }
    }
    store(ui.ctx(), s);
    (picked, request)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;
    use foveonic::render::Recipe;
    #[test]
    fn selecting_another_tool_cancels_a_disarmed_picker_and_its_late_reply() {
        let ctx = egui::Context::default();
        toggle(&ctx);
        let mut s = state(&ctx);
        s.pending = Some(Pending {
            token: s.token,
            pick: Pick::single(Path::new("photo.x3f"), &Recipe::default()).pending(),
            result: None,
        });
        let token = s.token;
        store(&ctx, s);
        photo_tools::release(&ctx, Tool::WhiteBalance);
        assert!(pending(&ctx));
        assert_eq!(photo_tools::selected(&ctx), Tool::Pointer);
        photo_tools::select(&ctx, Tool::Crop);
        receive(
            &ctx,
            &ColorPickReply {
                tool: ColorPickTool::WhiteBalance,
                token,
                path: "photo.x3f".into(),
                sample: Err("late reply".into()),
            },
        );
        assert!(!pending(&ctx));
        assert_eq!(photo_tools::selected(&ctx), Tool::Crop);
    }
    #[test]
    fn selection_waits_for_release_and_rejects_changed_settings() {
        for stale in [false, true] {
            let ctx = egui::Context::default();
            toggle(&ctx);
            let mut settings = Recipe::default();
            let mut tick = 0.;
            let mut frame = |settings: &mut Recipe, events: Vec<egui::Event>| {
                tick += 0.1;
                let mut result = (false, None);
                let _ = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(400., 300.),
                            )),
                            events,
                            time: Some(tick),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let (_, response) = ui.allocate_exact_size(
                                    ui.available_size(),
                                    egui::Sense::click_and_drag(),
                                );
                                let (picked, request) = photo(
                                    ui,
                                    &response,
                                    Some([0.5, 0.5]),
                                    Some(&Pick::single(Path::new("photo.x3f"), settings)),
                                );
                                // Apply the picked bias, as the store does.
                                if let Some(bias) = picked {
                                    settings.white_balance_bias = bias;
                                }
                                result = (picked.is_some(), request);
                            });
                        },
                    )
                    .discard_textures();
                result
            };
            let pos = egui::pos2(100., 100.);
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(&mut settings, vec![]);
            assert!(frame(
                &mut settings,
                vec![egui::Event::PointerMoved(pos), event(true)]
            )
            .1
            .is_none());
            assert!(active(&ctx));
            let request = frame(&mut settings, vec![event(false)]).1.unwrap();
            assert!(!active(&ctx));
            if stale {
                settings.exposure = 1.;
            }
            assert!(receive(
                &ctx,
                &ColorPickReply {
                    tool: ColorPickTool::WhiteBalance,
                    token: request.token,
                    path: request.path,
                    sample: Ok(foveonic::render::ColorRangeSample {
                        weights: [0.; 8],
                        color: [1.1, 1., 0.7, 1.]
                    })
                }
            ));
            assert_eq!(frame(&mut settings, vec![]).0, !stale);
            assert_eq!(settings.white_balance_bias.neutral.is_some(), !stale);
            assert!(!pending(&ctx));
            toggle(&ctx);
            crate::photo_tools::pointer(&ctx);
            assert!(!active(&ctx));
        }
    }
}
