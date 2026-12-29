//! Checks that a pick on one editing photo samples that photo and edits every editing photo.

use super::*;
use crate::DiscardTextures as _;
use crate::{
    multi_edit_runtime::{sidecars, Change, Interaction, Runtime},
    rendering::worker::ColorPickReply,
};
use foveonic::render::{ColorRangeSample, WhiteBalanceBias};
use std::sync::Arc;

const TILE: f32 = 200.;
const NEUTRAL: [f32; 4] = [1.1, 1., 0.7, 1.];

/// The editing photos, held by the editing store as in the app.
struct Photos {
    runtime: Runtime,
    session: sidecars::Session,
    editing: Vec<PathBuf>,
}
impl PickPhotos for Photos {
    fn settings(&self, path: &Path) -> Option<&Recipe> {
        self.runtime.settings(path)
    }
    fn editing(&self) -> &[PathBuf] {
        &self.editing
    }
    fn editable(&self) -> bool {
        self.runtime.can_sample()
    }
    fn edit(&mut self, interaction: Interaction, edits: Vec<Edit>) -> bool {
        // The browser still has no summary. The render supplied metadata with its numeric values.
        self.runtime
            .change(
                interaction,
                &self.editing,
                &Change::Fields(edits),
                &|_| None,
                &mut self.session,
            )
            .render_changed()
    }
}

/// Photos drawn side by side as viewport tiles and picked through `pick_on_photo`.
/// The last photo is drawn but outside the editing selection.
struct Tiles {
    ctx: egui::Context,
    photos: Photos,
    outside: PathBuf,
    /// Photos no longer drawn.
    hidden: Vec<PathBuf>,
    /// Photos whose drawn image does not show their current recipe.
    stale: Vec<PathBuf>,
    time: f64,
    cursor: egui::CursorIcon,
    requests: Vec<ColorPickRequest>,
}

impl Tiles {
    fn new(editing: Vec<Recipe>) -> Self {
        let metadata = Arc::new(crate::metadata::test_metadata(
            [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
        ));
        Self::with_camera(editing, metadata)
    }

    fn with_camera(editing: Vec<Recipe>, metadata: Arc<foveonic::source::Metadata>) -> Self {
        let ctx = egui::Context::default();
        let paths: Vec<_> = (0..editing.len())
            .map(|index| PathBuf::from(format!("{index}.x3f")))
            .collect();
        // The photo outside the editing selection is loaded too, as a displayed photo is.
        let outside = PathBuf::from("outside.x3f");
        let runtime = Runtime::rendered(
            paths
                .iter()
                .cloned()
                .zip(editing)
                .chain([(outside.clone(), Recipe::default())])
                .map(|(path, settings)| (path, settings.clone(), settings, Some(metadata.clone()))),
        );
        let session = sidecars::Session::new(
            ctx.clone(),
            false,
            Arc::new(foveonic::disk_cache::Cache::new()),
        );
        let mut tiles = Self {
            ctx,
            photos: Photos {
                runtime,
                session,
                editing: paths,
            },
            outside,
            hidden: Vec::new(),
            stale: Vec::new(),
            time: 0.,
            cursor: egui::CursorIcon::Default,
            requests: Vec::new(),
        };
        tiles.frame(vec![]);
        tiles
    }

    fn paths(&self) -> Vec<PathBuf> {
        let mut paths = self.photos.editing.clone();
        paths.push(self.outside.clone());
        paths
    }

    fn path(&self, index: usize) -> PathBuf {
        self.photos.editing[index].clone()
    }

    fn rect(index: usize) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(index as f32 * TILE, 0.), egui::vec2(TILE, TILE))
    }

    fn center(&self, path: &Path) -> egui::Pos2 {
        Self::rect(self.paths().iter().position(|p| p == path).unwrap()).center()
    }

    fn settings(&self, index: usize) -> &Recipe {
        self.photos
            .runtime
            .settings(&self.photos.editing[index])
            .unwrap()
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.1;
        let paths = self.paths();
        let ctx = self.ctx.clone();
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(paths.len() as f32 * TILE, TILE),
            )),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.photos
            .runtime
            .begin_input(&ctx, &mut input, &mut self.photos.session);
        for key in crate::shortcuts::capture(
            &ctx,
            &mut input,
            crate::shortcuts::Availability {
                browser: true,
                import: false,
                settings: true,
                viewport_hovered: true,
                framing_active: false,
            },
        ) {
            assert!(matches!(key.action, crate::shortcuts::Action::ExitTool));
            escape(&ctx);
        }
        let output = ctx
            .run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let pointer = ctx.input(|i| i.pointer.interact_pos());
                    let tiles: Vec<_> = paths
                        .iter()
                        .enumerate()
                        .filter(|(_, path)| !self.hidden.contains(path))
                        .map(|(index, path)| {
                            let rect = Self::rect(index);
                            let uv = pointer.filter(|pos| rect.contains(*pos)).map(|pos| {
                                let uv = (pos - rect.min) / TILE;
                                [uv.x, uv.y]
                            });
                            PickTile {
                                path: path.clone(),
                                response: ui.interact(
                                    rect,
                                    egui::Id::unique(path),
                                    egui::Sense::click_and_drag(),
                                ),
                                uv: uv.filter(|_| !self.stale.contains(path)),
                                allowed: true,
                            }
                        })
                        .collect();
                    let (_, request) = pick_on_photo(ui, &tiles, &mut self.photos);
                    self.requests.extend(request);
                });
            })
            .discard_textures();
        self.photos
            .runtime
            .end_input(&ctx, &mut self.photos.session);
        self.cursor = output.platform_output.cursor_icon;
    }

    fn press(&mut self, pos: egui::Pos2, pressed: bool) {
        self.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]);
    }

    fn hover(&mut self, pos: egui::Pos2) {
        self.frame(vec![egui::Event::PointerMoved(pos)]);
    }

    fn click(&mut self, pos: egui::Pos2) {
        let before = self.requests.len();
        self.hover(pos);
        self.press(pos, true);
        self.press(pos, false);
        assert_eq!(self.requests.len(), before + 1, "the click picks");
    }

    /// The worker's reply to the latest pick.
    fn reply(&self, sample: ColorRangeSample) -> ColorPickReply {
        let request = self.requests.last().unwrap();
        ColorPickReply {
            tool: request.tool,
            token: request.token,
            path: request.path.clone(),
            sample: Ok(sample),
        }
    }
}

fn neutral() -> ColorRangeSample {
    ColorRangeSample {
        weights: [0.; 8],
        color: NEUTRAL,
    }
}

pub(crate) fn picked_white_balance(
    metadata: &foveonic::source::Metadata,
    recipe: Recipe,
) -> Recipe {
    let mut tiles = Tiles::with_camera(vec![recipe], Arc::new(metadata.clone()));
    editor::white_balance::toggle(&tiles.ctx);
    let pos = tiles.center(&tiles.path(0));
    tiles.click(pos);
    editor::white_balance::receive(&tiles.ctx, &tiles.reply(neutral()));
    tiles.hover(pos);
    let picked = tiles.settings(0);
    assert!(picked.white_balance_bias.neutral.is_some());
    picked.clone()
}

#[test]
fn a_pending_pick_survives_frames_with_the_pointer_over_another_photo() {
    let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
    editor::white_balance::toggle(&tiles.ctx);
    let first = tiles.path(0);
    let second = tiles.path(1);
    tiles.click(tiles.center(&first));
    assert_eq!(tiles.requests[0].path, first);
    tiles.hover(tiles.center(&second));
    tiles.hover(tiles.center(&tiles.outside.clone()));
    assert!(editor::white_balance::pending(&tiles.ctx));
    editor::white_balance::receive(&tiles.ctx, &tiles.reply(neutral()));
    tiles.hover(tiles.center(&second));
    assert!(!editor::white_balance::pending(&tiles.ctx));
    assert!(tiles.settings(0).white_balance_bias.neutral.is_some());
    assert_eq!(
        tiles.settings(0).white_balance_bias,
        tiles.settings(1).white_balance_bias
    );
}

#[test]
fn a_white_balance_pick_reaches_every_photo_when_the_sampled_one_has_that_bias() {
    let bias = WhiteBalanceBias::from_sample([NEUTRAL[0], NEUTRAL[1], NEUTRAL[2]]).unwrap();
    let sampled = Recipe {
        white_balance_bias: bias,
        ..Default::default()
    };
    let mut tiles = Tiles::new(vec![sampled, Recipe::default()]);
    editor::white_balance::toggle(&tiles.ctx);
    let second = tiles.path(1);
    tiles.hover(tiles.center(&second));
    assert_eq!(tiles.cursor, egui::CursorIcon::Crosshair);
    tiles.click(tiles.center(&tiles.path(0)));
    assert_eq!(selected(&tiles.ctx), Tool::Pointer);
    editor::white_balance::receive(&tiles.ctx, &tiles.reply(neutral()));
    tiles.frame(vec![]);
    assert_eq!(tiles.settings(0).white_balance_bias, bias);
    assert_eq!(tiles.settings(1).white_balance_bias, bias);
}

#[test]
fn a_dehaze_pick_sets_every_photos_shadow_and_leaves_auto() {
    let mut manual = Recipe::default();
    manual.dehaze.shadow = Some([0.5; 3]);
    let mut tiles = Tiles::new(vec![Recipe::default(), manual]);
    editor::dehaze::toggle(&tiles.ctx);
    tiles.click(tiles.center(&tiles.path(1)));
    let reply = tiles.reply(ColorRangeSample {
        weights: [0.; 8],
        color: [0.1, 0.2, 0.3, 1.],
    });
    editor::dehaze::receive(&tiles.ctx, &reply);
    tiles.frame(vec![]);
    for index in 0..2 {
        assert_eq!(tiles.settings(index).dehaze.shadow, Some([0.1, 0.2, 0.3]));
    }
}

#[test]
fn a_pending_white_balance_pick_preserves_a_recipients_new_bias() {
    let bias = WhiteBalanceBias {
        warmth: 0.3,
        ..Default::default()
    };
    let sampled = Recipe {
        white_balance_bias: bias,
        ..Default::default()
    };
    let mut tiles = Tiles::new(vec![sampled.clone(), Recipe::default()]);
    editor::white_balance::toggle(&tiles.ctx);
    tiles.click(tiles.center(&tiles.path(0)));
    tiles.photos.edit(
        crate::multi_edit_runtime::Interaction::Command,
        vec![Edit::set(field::WHITE_BALANCE_BIAS, &bias)],
    );
    assert_eq!(tiles.settings(0), &sampled);
    assert_eq!(tiles.settings(1).white_balance_bias, bias);
    editor::white_balance::receive(&tiles.ctx, &tiles.reply(neutral()));
    tiles.frame(vec![]);
    assert_eq!(tiles.settings(1).white_balance_bias, bias);
    assert_eq!(tiles.settings(0), &sampled);
    assert!(!editor::white_balance::pending(&tiles.ctx));
}

#[test]
fn a_pending_dehaze_pick_preserves_a_recipients_new_shadow() {
    let shadow = Some([0.4; 3]);
    let mut sampled = Recipe::default();
    sampled.dehaze.shadow = shadow;
    let mut tiles = Tiles::new(vec![sampled.clone(), Recipe::default()]);
    editor::dehaze::toggle(&tiles.ctx);
    tiles.click(tiles.center(&tiles.path(0)));
    tiles.photos.edit(
        crate::multi_edit_runtime::Interaction::Command,
        vec![Edit::set(field::DEHAZE_SHADOW, &shadow)],
    );
    assert_eq!(tiles.settings(0), &sampled);
    assert_eq!(tiles.settings(1).dehaze.shadow, shadow);
    let reply = tiles.reply(ColorRangeSample {
        weights: [0.; 8],
        color: [0.1, 0.2, 0.3, 1.],
    });
    editor::dehaze::receive(&tiles.ctx, &reply);
    tiles.frame(vec![]);
    assert_eq!(tiles.settings(1).dehaze.shadow, shadow);
    assert_eq!(tiles.settings(0), &sampled);
    assert!(!editor::dehaze::pending(&tiles.ctx));
}

#[test]
fn a_basic_drag_offsets_each_photo_and_clamps_each_without_cancelling_itself() {
    let mut near_limit = Recipe::default();
    near_limit.photographic.color_editor.bands[0].hue = 0.9;
    near_limit.photographic.color_editor.bands[2].lightness = -0.4;
    let mut tiles = Tiles::new(vec![Recipe::default(), near_limit]);
    // Hue follows horizontal travel at the default gesture settings.
    editor::direct_color::toggle(&tiles.ctx);
    let anchor = tiles.center(&tiles.path(0));
    tiles.hover(anchor);
    tiles.press(anchor, true);
    let reply = tiles.reply([1., 0., 0., 0., 0., 0., 0., 0.].into());
    editor::direct_color::receive(&tiles.ctx, reply);
    let hue = |tiles: &Tiles, index| tiles.settings(index).photographic.color_editor.bands[0].hue;
    tiles.hover(anchor + egui::vec2(60., 0.));
    let first = hue(&tiles, 0);
    assert!(first > 0., "the drag moves the sampled photo");
    assert_eq!(hue(&tiles, 1), (0.9 + first).min(1.));
    // Each later frame continues the same drag from the store's recipe.
    tiles.hover(anchor + egui::vec2(120., 0.));
    assert!(editor::direct_color::dragging(&tiles.ctx));
    assert!((hue(&tiles, 0) - 2. * first).abs() < 1e-6);
    assert_eq!(hue(&tiles, 1), 1.);
    tiles.press(anchor + egui::vec2(120., 0.), false);
    assert!(!editor::direct_color::dragging(&tiles.ctx));
    assert_eq!(
        tiles.settings(1).photographic.color_editor.bands[2].lightness,
        -0.4
    );
}

#[test]
fn an_advanced_pick_requires_one_photo_even_when_the_range_lists_match() {
    let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
    editor::direct_color::toggle_advanced(&tiles.ctx);
    let pos = tiles.center(&tiles.path(0));
    tiles.hover(pos);
    assert_ne!(tiles.cursor, egui::CursorIcon::Crosshair);
    tiles.press(pos, true);
    tiles.press(pos, false);
    assert!(tiles.requests.is_empty());
    assert!(!editor::direct_color::dragging(&tiles.ctx));
}

#[test]
fn a_photo_outside_the_editing_selection_gets_no_pick() {
    let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
    editor::white_balance::toggle(&tiles.ctx);
    let outside = tiles.center(&tiles.outside.clone());
    tiles.hover(outside);
    assert_ne!(tiles.cursor, egui::CursorIcon::Crosshair);
    tiles.press(outside, true);
    tiles.press(outside, false);
    assert!(tiles.requests.is_empty());
    assert!(editor::white_balance::active(&tiles.ctx));
}

#[test]
fn a_dehaze_press_on_a_stale_image_leaves_the_tool_armed() {
    let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
    tiles.stale.push(tiles.path(0));
    editor::dehaze::toggle(&tiles.ctx);
    let pos = tiles.center(&tiles.path(0));
    tiles.hover(pos);
    tiles.press(pos, true);
    tiles.press(pos, false);
    assert!(tiles.requests.is_empty());
    assert!(editor::dehaze::active(&tiles.ctx));
    tiles.stale.clear();
    tiles.click(pos);
    assert!(!editor::dehaze::active(&tiles.ctx));
}

#[test]
fn a_photo_leaving_mid_gesture_frees_the_tool_for_another_photo() {
    let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
    editor::direct_color::toggle(&tiles.ctx);
    let first = tiles.center(&tiles.path(0));
    tiles.hover(first);
    tiles.press(first, true);
    assert_eq!(tiles.requests.len(), 1);
    tiles.hidden.push(tiles.path(0));
    tiles.hover(first);
    assert!(!editor::direct_color::dragging(&tiles.ctx));
    tiles.press(first, false);
    assert!(editor::direct_color::active(&tiles.ctx));
    let second = tiles.center(&tiles.path(1));
    tiles.hover(second);
    tiles.press(second, true);
    assert_eq!(tiles.requests.len(), 2);
    assert_eq!(tiles.requests[1].path, tiles.path(1));
}

#[test]
fn a_pick_waits_for_camera_metadata_on_every_recipient() {
    let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
    tiles.photos.runtime.without_metadata(&tiles.path(1));
    editor::white_balance::toggle(&tiles.ctx);
    let pos = tiles.center(&tiles.path(0));
    tiles.hover(pos);
    assert_ne!(tiles.cursor, egui::CursorIcon::Crosshair);
    tiles.press(pos, true);
    tiles.press(pos, false);
    assert!(tiles.requests.is_empty());
    assert!(editor::white_balance::active(&tiles.ctx));
}

#[test]
fn a_monochrome_photo_gets_no_white_balance_pick() {
    let monochrome = Recipe {
        rendering: foveonic::render::Rendering::Monochrome,
        ..Default::default()
    };
    let mut tiles = Tiles::new(vec![monochrome, Recipe::default()]);
    editor::white_balance::toggle(&tiles.ctx);
    let pos = tiles.center(&tiles.path(0));
    tiles.hover(pos);
    tiles.press(pos, true);
    tiles.press(pos, false);
    assert!(tiles.requests.is_empty());
    tiles.click(tiles.center(&tiles.path(1)));
}

#[test]
fn a_pick_reaches_an_editing_photo_that_is_not_drawn() {
    let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
    tiles.hidden.push(tiles.path(1));
    editor::dehaze::toggle(&tiles.ctx);
    tiles.click(tiles.center(&tiles.path(0)));
    let reply = tiles.reply(ColorRangeSample {
        weights: [0.; 8],
        color: [0.1, 0.2, 0.3, 1.],
    });
    editor::dehaze::receive(&tiles.ctx, &reply);
    tiles.frame(vec![]);
    assert_eq!(tiles.settings(1).dehaze.shadow, Some([0.1, 0.2, 0.3]));
}

#[test]
fn an_advanced_pick_adds_and_adjusts_a_range_on_one_photo() {
    let mut tiles = Tiles::new(vec![Recipe::default()]);
    editor::direct_color::toggle_advanced(&tiles.ctx);
    let pos = tiles.center(&tiles.path(0));
    tiles.hover(pos);
    tiles.press(pos, true);
    let reply = tiles.reply(ColorRangeSample {
        color: [240., 0.7, 1., 0.],
        weights: [1.; 8],
    });
    editor::direct_color::receive(&tiles.ctx, reply);
    tiles.hover(pos + egui::vec2(30., -30.));
    tiles.press(pos + egui::vec2(60., -30.), false);
    let advanced = tiles.settings(0).photographic.color_editor.advanced;
    assert_eq!(advanced.count, 1);
    assert_eq!(advanced.ranges[0].hue, 240.);
    assert_eq!(advanced.ranges[0].adjustment.hue, 0.2);
    assert_eq!(advanced.ranges[0].adjustment.lightness, 0.1);
}

#[test]
fn a_direct_drag_recovers_each_start_when_reversing_after_clipping() {
    for source in 0..2 {
        let mut near_limit = Recipe::default();
        near_limit.photographic.color_editor.bands[0].hue = 0.9;
        let originals = [Recipe::default(), near_limit];
        let mut tiles = Tiles::new(originals.to_vec());
        editor::direct_color::toggle(&tiles.ctx);
        let anchor = tiles.center(&tiles.path(source));
        tiles.hover(anchor);
        tiles.press(anchor, true);
        editor::direct_color::receive(
            &tiles.ctx,
            tiles.reply([1., 0., 0., 0., 0., 0., 0., 0.].into()),
        );
        tiles.hover(anchor + egui::vec2(90., 0.));
        assert_eq!(tiles.settings(1).photographic.color_editor.bands[0].hue, 1.);
        tiles.hover(anchor);
        for (index, original) in originals.iter().enumerate() {
            assert_eq!(
                tiles.settings(index).photographic.color_editor.bands[0].hue,
                original.photographic.color_editor.bands[0].hue
            );
            assert_eq!(tiles.settings(index), original);
        }
        tiles.press(anchor, false);
    }
}

#[test]
fn a_pending_pick_cannot_follow_a_changed_editing_group() {
    for tool in [Tool::WhiteBalance, Tool::Dehaze, Tool::ColorRange] {
        let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
        let other = tiles.photos.editing.pop().unwrap();
        if tool == Tool::ColorRange {
            editor::direct_color::toggle_advanced(&tiles.ctx);
        } else {
            select(&tiles.ctx, tool);
        }
        tiles.click(tiles.center(&tiles.path(0)));
        tiles.photos.editing.push(other);
        let before = tiles.settings(0).clone();
        let reply = tiles.reply(ColorRangeSample {
            color: [0.8, 0.7, 1., 1.],
            weights: [1.; 8],
        });
        match tool {
            Tool::WhiteBalance => {
                editor::white_balance::receive(&tiles.ctx, &reply);
            }
            Tool::Dehaze => {
                editor::dehaze::receive(&tiles.ctx, &reply);
            }
            _ => editor::direct_color::receive(&tiles.ctx, reply),
        }
        tiles.frame(vec![]);
        assert!(tiles.settings(0) == &before, "{tool:?}");
    }
}

#[test]
fn a_pending_advanced_pick_preserves_a_new_range() {
    let mut tiles = Tiles::new(vec![Recipe::default()]);
    editor::direct_color::toggle_advanced(&tiles.ctx);
    tiles.click(tiles.center(&tiles.path(0)));
    let mut ranges = foveonic::render::AdvancedColorControls::default();
    ranges.push(Default::default());
    tiles.photos.runtime.edit_rendered(
        &[tiles.path(0)],
        &Change::Fields(vec![Edit::set(field::COLOR_RANGES, &ranges)]),
        &|_| None,
    );
    assert_eq!(
        tiles.settings(0).photographic.color_editor.advanced.count,
        1
    );
    let reply = tiles.reply(ColorRangeSample {
        color: [30., 0.7, 1., 1.],
        weights: [1.; 8],
    });
    editor::direct_color::receive(&tiles.ctx, reply);
    tiles.frame(vec![]);
    assert_eq!(tiles.settings(0).photographic.color_editor.advanced, ranges);
}

#[test]
fn a_direct_drag_uses_the_clicked_rendering_and_reaches_even_bypassed_recipients() {
    for mono in [false, true] {
        let mut recipes = vec![Recipe::default(); 3];
        recipes[1].rendering = foveonic::render::Rendering::Monochrome;
        recipes[2].color_editor_enabled = false;
        let mut tiles = Tiles::new(recipes);
        editor::direct_color::toggle(&tiles.ctx);
        let bypassed = tiles.center(&tiles.path(2));
        tiles.hover(bypassed);
        assert_ne!(tiles.cursor, egui::CursorIcon::Crosshair);
        tiles.press(bypassed, true);
        tiles.press(bypassed, false);
        assert!(tiles.requests.is_empty());
        assert!(editor::direct_color::active(&tiles.ctx));
        let anchor = tiles.center(&tiles.path(usize::from(mono)));
        tiles.hover(anchor);
        tiles.press(anchor, true);
        editor::direct_color::receive(
            &tiles.ctx,
            tiles.reply([1., 0., 0., 0., 0., 0., 0., 0.].into()),
        );
        tiles.press(anchor + egui::vec2(60., -30.), false);
        for i in 0..3 {
            let band = tiles.settings(i).photographic.color_editor.bands[0];
            assert_eq!(band.hue, if mono { 0. } else { 0.2 });
            assert_eq!(band.lightness, 0.1);
        }
        assert!(!tiles.settings(2).color_editor_enabled);
    }
}

#[test]
fn a_white_balance_click_cannot_follow_a_selection_change_before_release() {
    for restore in [false, true] {
        let mut tiles = Tiles::new(vec![Recipe::default(); 2]);
        let second = tiles.photos.editing.pop().unwrap();
        select(&tiles.ctx, Tool::WhiteBalance);
        let at = tiles.center(&tiles.path(0));
        tiles.hover(at);
        tiles.press(at, true);
        tiles.photos.editing.push(second);
        if restore {
            tiles.hover(at);
            tiles.photos.editing.pop();
        }
        tiles.press(at, false);
        assert!(tiles.requests.is_empty());
    }
}

#[test]
fn a_press_and_release_in_one_frame_pick_once() {
    for tool in [Tool::WhiteBalance, Tool::Dehaze, Tool::ColorRange] {
        let mut tiles = Tiles::new(vec![Recipe::default()]);
        select(&tiles.ctx, tool);
        let pos = tiles.center(&tiles.path(0));
        tiles.hover(pos);
        let event = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        tiles.frame(vec![
            egui::Event::PointerMoved(pos),
            event(true),
            event(false),
        ]);
        assert_eq!(tiles.requests.len(), 1, "{tool:?}");
        assert_eq!(selected(&tiles.ctx), Tool::Pointer, "{tool:?}");
    }
}

#[test]
fn escape_cancels_the_sampled_drag_and_returns_to_navigation() {
    let mut tiles = Tiles::new(vec![Recipe::default()]);
    editor::direct_color::toggle(&tiles.ctx);
    let anchor = tiles.center(&tiles.path(0));
    tiles.hover(anchor);
    tiles.press(anchor, true);
    let reply = tiles.reply([1., 0., 0., 0., 0., 0., 0., 0.].into());
    editor::direct_color::receive(&tiles.ctx, reply);
    tiles.hover(anchor + egui::vec2(60., 0.));
    assert!(tiles.settings(0).photographic.color_editor.bands[0].hue > 0.);
    tiles.frame(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }]);
    tiles.press(anchor, false);
    assert!(tiles.settings(0) == &Recipe::default());
    assert!(tiles
        .photos
        .session
        .requested_settings(&tiles.path(0))
        .is_none());
    assert!(selects_photos(&tiles.ctx));
}
