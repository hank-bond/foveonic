//! Exercises recipe resets and mixer gestures through the editor and per-photo writer.

use super::*;
use foveonic::render::{RecipeDefaults, Rendering};
use foveonic::source::ProcessingFamily;

pub(super) fn point(p: &mut Panel, pos: egui::Pos2, down: Option<bool>) {
    p.time += 0.02;
    let mut events = vec![egui::Event::PointerMoved(pos)];
    if let Some(pressed) = down {
        events.push(egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        });
    }
    p.frame(events);
}

pub(super) fn double_click(p: &mut Panel, pos: egui::Pos2, camera: bool) {
    p.time += 1.;
    let modifiers = egui::Modifiers {
        alt: camera,
        ..Default::default()
    };
    for pressed in [true, false, true, false] {
        p.time += 0.02;
        p.frame(vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers,
            },
        ]);
    }
}

pub(super) fn load(p: &mut Panel) {
    for (path, metadata) in &p.records {
        let photo = p.runtime.photos.get_mut(path).unwrap();
        photo.metadata = Some(metadata.clone());
        photo.prepare_defaults();
        assert!(photo.defaults.is_some());
    }
    p.frame(vec![]);
}

#[test]
fn sharpening_reset_restores_manual_or_auto_independently_of_focus_and_metadata_timing() {
    for focus in 0..2 {
        for ready in [false, true] {
            let mut original = photos();
            for s in &mut original {
                s.detail.sharpening.camera_amount = Some(2.);
                s.rendering = Rendering::Monochrome;
            }
            let mut panel =
                Panel::with_models(original.clone(), ["SIGMA DP2 Merrill", "SIGMA sd Quattro"]);
            panel.focus = focus;
            let mut defaults = RecipeDefaults::default();
            defaults.0.insert(
                ProcessingFamily::Merrill,
                [
                    (
                        foveonic::render::Sharpening::CAMERA_AMOUNT.id.into(),
                        serde_json::json!(0.),
                    ),
                    ("/exposure".into(), serde_json::json!(1.5)),
                    ("/rendering".into(), serde_json::json!("color")),
                ]
                .into(),
            );
            panel.sidecars.set_defaults(&defaults);
            if ready {
                load(&mut panel)
            } else {
                for photo in panel.runtime.photos.values_mut() {
                    photo.defaults = None;
                    photo.metadata = None;
                }
                panel.frame(vec![]);
            }
            let at = panel.sharpening_tracks()[0];
            double_click(&mut panel, at, false);
            original[0].detail.sharpening.camera_amount = Some(0.);
            original[1].detail.sharpening.camera_amount = None;
            for (i, s) in original.iter().enumerate() {
                assert_eq!(panel.settings(i), *s);
            }
            load(&mut panel);
            let at = panel.sharpening_tracks()[0];
            double_click(&mut panel, at, true);
            original[0].detail.sharpening.camera_amount = None;
            for (i, s) in original.iter().enumerate() {
                assert_eq!(panel.settings(i), *s);
            }
        }
    }
}

#[test]
fn exposure_restores_the_authored_choice_and_preserves_unrelated_overrides() {
    let original = photos();
    let mut p = Panel::new(original.clone());
    let mut defaults = RecipeDefaults::default();
    defaults.0.insert(
        ProcessingFamily::Merrill,
        [
            ("/exposure".into(), serde_json::json!(0.75)),
            ("/exposure_auto".into(), true.into()),
            ("/tone/contrast".into(), serde_json::json!(0.1)),
        ]
        .into(),
    );
    p.sidecars.set_defaults(&defaults);
    for at in [
        egui::pos2(PANEL_SIZE.x - 150., p.texts("Exposure")[0].y),
        exposure_value(&p),
    ] {
        for camera in [false, true] {
            double_click(&mut p, at, camera);
            for (i, s) in original.iter().enumerate() {
                let mut expected = s.clone();
                expected.exposure_auto = !camera;
                expected.exposure = if camera { 0. } else { 0.75 };
                assert_eq!(p.settings(i), expected);
            }
        }
    }
}

type Mix = [f32; 3];
const CAP: [Mix; 2] = [[0.5, 0.25, 0.25], [0.25, 0.5, 0.25]];
fn triangle(p: &Panel) -> [egui::Pos2; 3] {
    let r = crate::mixer::response(&p.ctx).expect("mixer").rect;
    crate::chromaticity::corners(r)
}

fn vertex(p: &Panel, m: Mix) -> egui::Pos2 {
    let [a, b, c] = triangle(p);
    (a.to_vec2() * m[0] + b.to_vec2() * m[1] + c.to_vec2() * m[2]).to_pos2()
}

pub(super) fn capture(panel: &mut Panel, i: usize, values: &[(&str, &str)]) {
    let key = path(i);
    let mut metadata = (*panel.records[&key]).clone();
    let mut properties = metadata.record.properties.clone();
    for &(name, value) in values {
        properties.insert(format!("X3F_ADJUSTMENT_{name}"), value.into());
    }
    let mut record =
        foveonic::source::MetadataSummary::new(properties, Default::default()).unwrap();
    record.extent = metadata.record.extent;
    metadata.record = record;
    let calibration = std::mem::take(&mut metadata.calibration);
    panel
        .records
        .insert(key, Arc::new(metadata.calibrated(calibration)));
}

fn ready_mix(focus: usize) -> Panel {
    let mut original = photos();
    for photo in &mut original {
        photo.rendering = Rendering::Monochrome;
        photo.monochrome.mix = [0.25, 0.25, 0.5];
    }
    let mut p = Panel::with_models(original, ["SIGMA sd Quattro"; 2]);
    p.focus = focus;
    for i in 0..2 {
        capture(
            &mut p,
            i,
            &[
                ("MONO_MIX_RED", ["2", "1"][i]),
                ("MONO_MIX_GREEN", ["1", "2"][i]),
                ("MONO_MIX_BLUE", "1"),
            ],
        );
    }
    load(&mut p);
    p
}

fn mixes(p: &Panel) -> [Mix; 2] {
    [0, 1].map(|i| p.settings(i).monochrome.mix)
}

fn set_mixes(p: &mut Panel, values: [Mix; 2]) {
    for (i, mix) in values.into_iter().enumerate() {
        let mut s = p.settings(i);
        s.monochrome.mix = mix;
        p.runtime.photos.get_mut(&path(i)).unwrap().set_settings(s);
    }
    p.frame(vec![]);
}

const TILE: egui::Vec2 = egui::vec2(120., 112.);

pub(super) fn paint_tiles(ui: &egui::Ui, runtime: &Runtime) {
    for i in 0..runtime.photos.len() {
        let rect = egui::Rect::from_min_size(egui::pos2(i as f32 * TILE.x, 0.), TILE);
        let caption =
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 22.), rect.max);
        crate::comparison_view::paint_tile_frame(
            ui,
            rect,
            caption,
            &path(i),
            runtime.editing_paths.contains(&path(i)),
            runtime,
            None,
        );
    }
}

pub(super) fn tile_caption(p: &Panel, index: usize) -> &str {
    let tile = egui::Rect::from_min_size(egui::pos2(index as f32 * TILE.x, 0.), TILE);
    p.output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if shape.clip_rect == tile => Some(t.galley.text()),
            _ => None,
        })
        .expect("tile caption")
}

pub(super) fn tile_outline(p: &Panel, index: usize) -> egui::Stroke {
    let tile = egui::Rect::from_min_size(egui::pos2(index as f32 * TILE.x, 0.), TILE);
    p.output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect == tile => Some(r.stroke),
            _ => None,
        })
        .expect("tile outline")
}

fn hover_group(p: &Panel) -> Vec<PathBuf> {
    let mut group = Vec::new();
    for i in 0..2 {
        let tile = egui::Rect::from_min_size(egui::pos2(i as f32 * TILE.x, 0.), TILE);
        let mut caption = false;
        for shape in &p.output.shapes {
            match &shape.shape {
                egui::Shape::Text(t) if shape.clip_rect == tile => {
                    caption = true;
                    if t.galley.job.text.ends_with('%') {
                        assert!(
                            tile.contains_rect(egui::Rect::from_min_size(t.pos, t.galley.size()))
                        );
                        group.push(path(i));
                    } else {
                        assert_eq!(
                            t.galley.job.text,
                            path(i).file_stem().unwrap().to_string_lossy()
                        );
                    }
                }
                _ => {}
            }
        }
        assert!(caption);
    }
    for i in 0..2 {
        let active = group.is_empty() || group.contains(&path(i));
        assert_eq!(tile_outline(p, i).width, if active { 3. } else { 1. });
    }
    group
}

#[test]
fn mixer_observes_and_drags_only_the_pressed_dot_through_a_merge() {
    crate::automation::enable();
    for focus in 0..3 {
        for reversed in [false, true] {
            let mut expected = [Recipe::default(), Recipe::default(), Recipe::default()];
            for (i, photo) in expected.iter_mut().enumerate() {
                photo.rendering = Rendering::Monochrome;
                photo.monochrome.mix = if i == 1 { [1., 0., 0.] } else { CAP[0] };
            }
            let mut p = Panel::with_models(
                expected.clone(),
                ["SIGMA DP2 Merrill", "SIGMA sd Quattro", "SIGMA sd Quattro"],
            );
            p.focus = focus;
            if reversed {
                p.runtime.editing_paths.reverse();
            }
            p.frame(vec![]);
            let start = vertex(&p, CAP[0]);
            let [red, green, _] = triangle(&p);
            point(&mut p, start, None);
            let snapshot = || crate::automation::snapshot().unwrap().mixer.unwrap();
            let mixer = snapshot();
            assert_eq!(mixer.pointer, "/monochrome/mix");
            assert!(mixer.enabled && !mixer.dragging);
            let active = if reversed {
                ["c.x3f", "a.x3f"]
            } else {
                ["a.x3f", "c.x3f"]
            };
            assert_eq!(mixer.active, active);
            assert_eq!(mixer.dots.len(), 2);
            assert_eq!(mixer.dots[0].weights, CAP[0]);
            assert_eq!(mixer.dots[0].photos, active);
            point(&mut p, start, Some(true));
            point(&mut p, red, None);
            p.frame(vec![]);
            let mixer = snapshot();
            assert!(mixer.dragging);
            assert_eq!(mixer.active, active);
            assert_eq!(mixer.dots.len(), 1);
            assert_eq!(mixer.dots[0].photos.len(), 3);
            assert_eq!(tile_caption(&p, 1), "b");
            point(&mut p, green, None);
            point(&mut p, green, Some(false));
            for (i, photo) in expected.iter_mut().enumerate() {
                if i != 1 {
                    photo.monochrome.mix = [0., 1., 0.];
                }
                assert_eq!(p.settings(i), *photo);
                assert_eq!(p.saved(i), (i != 1).then_some(&*photo));
            }
        }
    }
}

#[test]
fn mixer_accepts_a_single_click_with_press_and_release_in_one_frame() {
    let mut p = ready_mix(0);
    p.runtime.editing_paths = vec![path(0)];
    p.frame(vec![]);
    let pos = triangle(&p)[0];
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    p.frame(vec![
        egui::Event::PointerMoved(pos),
        button(true),
        button(false),
    ]);
    assert_eq!(p.settings(0).monochrome.mix, [1., 0., 0.]);
    assert!(p.saved(1).is_none());
}

#[test]
fn mixer_uses_saved_weights_and_capture_while_recommendations_are_pending() {
    for focus in 0..2 {
        for reversed in [false, true] {
            let mut p = ready_mix(focus);
            if reversed {
                p.runtime.editing_paths.reverse();
            }
            p.runtime.unrendered(&path(1));
            p.frame(vec![]);
            let mut expected = [p.settings(0), p.settings(1)];
            let start = vertex(&p, expected[0].monochrome.mix);
            let end = triangle(&p)[0];
            point(&mut p, start, Some(true));
            point(&mut p, end, None);
            assert_eq!(hover_group(&p), [path(0), path(1)]);
            assert_eq!(tile_caption(&p, 1), "R100% G0% B0%");
            point(&mut p, end, Some(false));
            for photo in &mut expected {
                photo.monochrome.mix = [1., 0., 0.];
            }
            assert_eq!([p.settings(0), p.settings(1)], expected);
            double_click(&mut p, end, true);
            for (photo, mix) in expected.iter_mut().zip(CAP) {
                photo.monochrome.mix = mix;
            }
            assert_eq!([p.settings(0), p.settings(1)], expected);
        }
    }
}

#[test]
fn mixer_does_not_transfer_clicks_or_resume_old_drags_after_a_selection_change() {
    for drag in [false, true] {
        let mut p = ready_mix(0);
        let before = mixes(&p);
        p.runtime.editing_paths = vec![path(0)];
        p.frame(vec![]);
        let empty = triangle(&p)[0];
        point(&mut p, empty, Some(true));
        p.focus = 1;
        p.runtime.editing_paths = vec![path(1)];
        let end = if drag {
            empty + egui::vec2(10., 12.)
        } else {
            empty
        };
        if drag {
            p.frame(vec![]);
            p.focus = 0;
            p.runtime.editing_paths = vec![path(0)];
            point(&mut p, end, None);
        }
        point(&mut p, end, Some(false));
        assert_eq!(mixes(&p), before, "drag={drag}");
        assert!(p.saved(0).is_none() && p.saved(1).is_none());
    }
}

#[test]
fn mixer_drag_keeps_its_group_and_reverses_clipping() {
    for focus in 0..2 {
        let mut p = ready_mix(focus);
        set_mixes(&mut p, CAP);
        let a = vertex(&p, CAP[0]);
        let b = vertex(&p, CAP[1]);
        let empty = vertex(&p, [0.2, 0.2, 0.6]);
        point(&mut p, a, None);
        assert_eq!(hover_group(&p), vec![path(0)]);
        point(&mut p, b, None);
        assert_eq!(hover_group(&p), vec![path(1)]);
        point(&mut p, empty, Some(true));
        assert_eq!(mixes(&p), CAP);
        assert!(hover_group(&p).is_empty());
        let small = empty + egui::vec2(8., 9.);
        point(&mut p, small, None);
        for (i, mix) in CAP.into_iter().enumerate() {
            let moved = vertex(&p, mixes(&p)[i]) - vertex(&p, mix);
            assert!((moved - (small - empty)).length() < 0.001);
        }
        let far = empty + (triangle(&p)[0] - empty) * 10.;
        point(&mut p, far, None);
        assert_eq!(mixes(&p)[0], mixes(&p)[1]);
        assert!((mixes(&p)[0][0] - 1.).abs() < 1e-6);
        point(&mut p, empty, None);
        assert_eq!(mixes(&p), CAP);
        point(&mut p, empty, Some(false));
        assert_eq!(mixes(&p), CAP);
        point(&mut p, a, Some(true));
        point(&mut p, b, None);
        assert!(vertex(&p, mixes(&p)[0]).distance(b) < 0.001);
        point(&mut p, empty, None);
        assert_eq!(mixes(&p)[1], CAP[1]);
        assert!(vertex(&p, mixes(&p)[0]).distance(empty) < 0.001);
        point(&mut p, empty, Some(false));
        assert_eq!(p.focus, focus);
        assert_eq!(p.runtime.editing_paths, vec![path(0), path(1)]);
    }
}

#[test]
fn mixer_coincident_dots_share_a_drag_and_reset_individually() {
    for focus in 0..2 {
        let mut p = ready_mix(focus);
        let equal = vertex(&p, mixes(&p)[0]);
        point(&mut p, equal, None);
        assert_eq!(hover_group(&p), vec![path(0), path(1)]);
        let to = triangle(&p)[1];
        point(&mut p, equal, Some(true));
        point(&mut p, to, None);
        point(&mut p, to, Some(false));
        assert_eq!(mixes(&p), [[0., 1., 0.]; 2]);
        double_click(&mut p, to, false);
        assert_eq!(mixes(&p), CAP);
        let mut v = [[0., 0., 1.]; 2];
        v[focus] = CAP[focus];
        set_mixes(&mut p, v);
        let pos = vertex(&p, [0.2, 0.6, 0.2]);
        double_click(&mut p, pos, false);
        assert_eq!(mixes(&p), CAP);
        set_mixes(&mut p, [[1., 0., 0.], [0., 0., 1.]]);
        let pos = triangle(&p)[0];
        double_click(&mut p, pos, false);
        assert_eq!(mixes(&p), [CAP[0], [0., 0., 1.]]);
    }
}

#[test]
fn advanced_saturation_resets_only_the_selected_adjustment() {
    let mut original = photos();
    for (i, s) in original.iter_mut().enumerate() {
        let mut range = foveonic::render::AdvancedColorRange {
            hue: 100. + i as f32,
            ..Default::default()
        };
        range.adjustment.saturation = 1.5;
        range.adjustment.lightness = 0.4;
        let list = &mut s.photographic.color_editor.advanced;
        list.push(range).unwrap();
        list.push(Default::default()).unwrap();
    }
    for selected in 0..2 {
        let mut p = Panel::new(original.clone());
        p.focus = selected;
        p.runtime.editing_paths = vec![path(selected)];
        advanced(&mut p);
        let y = p.texts("Saturation").last().unwrap().y;
        double_click(&mut p, egui::pos2(PANEL_SIZE.x - 150., y), false);
        let mut expected = original.clone();
        expected[selected].photographic.color_editor.advanced.ranges[0]
            .adjustment
            .saturation = 0.;
        assert_eq!(p.settings(selected), expected[selected]);
        assert_eq!(p.settings(1 - selected), expected[1 - selected]);
    }
}

#[test]
fn noise_rows_require_a_participant_in_that_rendering() {
    let mut recipes = photos();
    recipes[1].rendering = Rendering::Monochrome;
    let mut p = Panel::with_models(recipes, ["SIGMA DP2 Merrill", "SIGMA SD14"]);
    p.frame(vec![]);
    p.frame(vec![]);
    assert!(!p.texts("Chroma").is_empty() || !p.texts("Chroma noise").is_empty());
    assert!(p.texts("Mono noise").is_empty());
}

#[test]
fn unsupported_photo_does_not_block_its_neighbors_noise_reset() {
    let mut recipes = photos();
    recipes[0].noise.chroma = 4;
    recipes[1].noise.enabled = false;
    let classic = recipes[1].clone();
    let mut p = Panel::with_models(recipes, ["SIGMA DP2 Merrill", "SIGMA SD14"]);
    load(&mut p);
    assert!(p.texts("1/2").is_empty());
    let at = egui::pos2(PANEL_SIZE.x - 150., p.texts("Chroma")[0].y);
    double_click(&mut p, at, false);
    assert_eq!(p.settings(0).noise.chroma, 2);
    assert_eq!(p.settings(1), classic);
    assert!(p.saved(1).is_none());
}

#[test]
fn focused_mixer_stops_editing_when_participants_change() {
    let mut p = ready_mix(0);
    p.runtime.editing_paths = vec![path(0)];
    set_mixes(&mut p, [[1., 0., 0.]; 2]);
    let r = triangle(&p)[0];
    point(&mut p, r, Some(true));
    point(&mut p, r, Some(false));
    let before = mixes(&p);
    assert!(crate::mixer::response(&p.ctx).unwrap().has_focus());
    p.runtime.editing_paths.push(path(1));
    p.runtime.unrendered(&path(1));
    p.frame(vec![egui::Event::Key {
        key: egui::Key::ArrowLeft,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }]);
    assert_eq!(mixes(&p), before);
}

#[test]
fn focused_mixer_nudges_every_dot_only_with_plain_arrows() {
    let mut p = ready_mix(0);
    let original = [[1., 0., 0.], CAP[1]];
    set_mixes(&mut p, original);
    p.click(triangle(&p)[0]);
    for modifiers in [
        egui::Modifiers::ALT.plus(egui::Modifiers::SHIFT),
        egui::Modifiers::NONE,
    ] {
        let mut input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowLeft,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let actions = crate::shortcuts::capture(
            &p.ctx,
            &mut input,
            crate::shortcuts::Availability {
                browser: true,
                import: false,
                settings: true,
                viewport_hovered: false,
                framing_active: false,
            },
        );
        assert!(actions.is_empty());
        p.frame(input.events);
        if modifiers.is_none() {
            assert!(mixes(&p)[0][0] < 1.);
            assert!(vertex(&p, mixes(&p)[1]).x < vertex(&p, original[1]).x);
        } else {
            assert_eq!(mixes(&p), original);
        }
    }
}

#[test]
fn reset_together_matches_resetting_each_photo_alone() {
    let run = |focus: usize, solo: bool| {
        let mut p = ready_mix(focus);
        let mut start = [[0.25, 0.25, 0.5]; 2];
        start[0] = CAP[0];
        set_mixes(&mut p, start);
        if solo {
            p.runtime.editing_paths = vec![path(focus)];
        }
        p.frame(vec![]);
        let pos = vertex(&p, [0.2, 0.6, 0.2]);
        double_click(&mut p, pos, false);
        if !solo {
            assert!(p.saved(0).is_none());
            assert_eq!(p.saved(1), Some(&p.settings(1)));
        }
        [p.settings(0), p.settings(1)]
    };
    let solo = [0, 1].map(|i| run(i, true)[i].clone());
    for i in 0..2 {
        let result = run(i, false);
        assert_eq!(result, solo);
    }
}

#[test]
fn mixer_preserves_unsupported_and_inactive_recipes() {
    for model in ["SIGMA DP2 Merrill", "SIGMA SD14", "unreadable"] {
        for focus in 0..2 {
            let mut s = photos();
            s[focus].rendering = foveonic::render::Rendering::Monochrome;
            s[focus].monochrome.mix = CAP[0];
            s[1 - focus].monochrome.mix = CAP[1];
            if model == "SIGMA SD14" {
                s[1 - focus].rendering = foveonic::render::Rendering::Monochrome;
            }
            let mut models = [if model == "unreadable" {
                "SIGMA DP2 Merrill"
            } else {
                model
            }; 2];
            models[focus] = "SIGMA DP2 Merrill";
            let mut p = Panel::with_models(s.clone(), models);
            p.focus = 1 - focus;
            if model == "unreadable" {
                p.records.remove(&path(p.focus));
                let excluded = p.runtime.photos.get_mut(&path(p.focus)).unwrap();
                excluded.metadata = None;
                excluded.defaults = None;
            }
            p.frame(vec![]);
            p.frame(vec![]);
            assert!(p.texts("1/2").is_empty());
            let empty = vertex(&p, CAP[1]);
            point(&mut p, empty, None);
            assert!(hover_group(&p).is_empty());
            let start = vertex(&p, [0.25, 0.25, 0.5]);
            point(&mut p, start, Some(true));
            let end = start + egui::vec2(14., 8.);
            point(&mut p, end, None);
            point(&mut p, end, Some(false));
            assert_ne!(p.settings(focus).monochrome.mix, CAP[0]);
            assert_eq!(p.settings(1 - focus), s[1 - focus]);
            assert!(p.saved(1 - focus).is_none());
        }
    }
}

#[test]
fn reset_uses_each_photos_own_band_size_limits() {
    for coarse in [[11, 119], [119, 11]] {
        let mut original = photos();
        for (i, s) in original.iter_mut().enumerate() {
            s.noise.banding.method = foveonic::render::MerrillBandingMethod::Directional;
            s.noise.banding.rows.bands[0].size = 3;
            s.noise.banding.rows.bands[1].size = coarse[i];
        }
        let mut p = Panel::new(original);
        load(&mut p);
        let paths = p.runtime.editing_paths.clone();
        let e = multi_edit_controls::Edit::Reset {
            pointer: "/noise/banding/rows/bands/0/size".into(),
            camera: false,
        };
        p.runtime.edit(
            &paths,
            &Change::Fields(vec![e]),
            &|k| p.records.get(k).map(|m| &m.record),
            &mut p.sidecars,
        );
        assert_eq!(
            [0, 1].map(|i| p.settings(i).noise.banding.rows.bands[0].size),
            coarse.map(|v| 27.min(v - 2))
        );
    }
}

#[test]
fn noise_resets_use_the_capture_and_only_the_active_rendering() {
    for focus in 0..2 {
        for (label, mono) in [("Chroma", false), ("Luma", false), ("Mono noise", true)] {
            for mixed in [false, true] {
                let mut original = photos();
                for (i, s) in original.iter_mut().enumerate() {
                    if mono != (mixed && i != focus) {
                        s.rendering = Rendering::Monochrome;
                    }
                    s.noise.chroma = 4;
                    s.noise.color_luminance = 4;
                    s.noise.monochrome_luminance = 4;
                }
                let mut p =
                    Panel::with_models(original.clone(), ["SIGMA DP2 Merrill", "SIGMA sd Quattro"]);
                p.focus = focus;
                capture(
                    &mut p,
                    1,
                    &[
                        ("CHROMA_NOISE", "0.75"),
                        ("LUMINANCE_NOISE", "0.75"),
                        ("MONO_LUMINANCE_NOISE", "0.75"),
                    ],
                );
                load(&mut p);
                let at = egui::pos2(PANEL_SIZE.x - 150., p.texts(label)[0].y);
                double_click(&mut p, at, false);
                for (i, s) in original.iter_mut().enumerate() {
                    if !mixed || i == focus {
                        let value = [2, 3][i];
                        match label {
                            "Chroma" => s.noise.chroma = value,
                            "Luma" => s.noise.color_luminance = value,
                            _ => s.noise.monochrome_luminance = value,
                        }
                    }
                    assert!(
                        p.settings(i) == *s,
                        "{label:?} focus={focus} mixed={mixed} photo={i}"
                    );
                }
            }
        }
    }
}

#[test]
fn pending_auto_can_restore_a_manual_amount_at_the_upper_limit() {
    for pending in [true, false] {
        let mut original = photos();
        for s in &mut original {
            s.detail.sharpening.camera_amount = if pending { None } else { Some(1.) };
        }
        let mut p = Panel::new(original);
        let mut defaults = RecipeDefaults::default();
        defaults.0.insert(
            ProcessingFamily::Merrill,
            [(SHARPEN_AMOUNT.into(), serde_json::json!(4.))].into(),
        );
        p.sidecars.set_defaults(&defaults);
        if pending {
            for photo in p.runtime.photos.values_mut() {
                photo.defaults = None;
                photo.metadata = None;
            }
        }
        p.frame(vec![]);
        let at = p.sharpening_tracks()[0];
        double_click(&mut p, at, false);
        assert_eq!(
            p.settings(0).detail.sharpening.camera_amount,
            Some(4.),
            "pending={pending}"
        );
    }
}
