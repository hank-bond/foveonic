//! Exercises shared Tone, Noise and Detail rows through the editor and per-photo writer.
use super::adjustment_reset::{double_click, load, point};
use super::*;
use foveonic::render::Rendering;
const MERRILL: &str = "SIGMA DP2 Merrill";
const QUATTRO: &str = "SIGMA sd Quattro";
const CLASSIC: &str = "SIGMA SD14";
fn track(p: &Panel, smooth: bool) -> egui::Pos2 {
    let rows = if smooth {
        p.texts("Smooth / Crisp")
    } else {
        [p.texts("Chroma"), p.texts("Chroma noise")].concat()
    };
    assert_eq!(
        rows.len(),
        1,
        "expected one row, smooth={smooth} focus={}",
        p.focus
    );
    egui::pos2(PANEL_SIZE.x - 150., rows[0].y)
}

fn paired(mono: usize, focus: usize) -> (Panel, [Recipe; 2]) {
    let mut r = photos();
    for (i, s) in r.iter_mut().enumerate() {
        s.detail.restoration.color_smooth_crisp = if i == mono { 1. / 6. } else { 0.5 };
        s.detail.restoration.monochrome_smooth_crisp =
            Some(if i == mono { 2. / 3. } else { 5. / 6. });
    }
    r[mono].rendering = Rendering::Monochrome;
    let mut p = Panel::with_models(r.clone(), [QUATTRO, QUATTRO]);
    p.focus = focus;
    load(&mut p);
    (p, r)
}

fn handles(p: &Panel, y: f32) -> Vec<egui::Pos2> {
    let mut x: Vec<_> = p
        .output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Circle(h) if (h.center.y - y).abs() < 2. => Some(h.center),
            _ => None,
        })
        .collect();
    x.sort_by(|a, b| a.x.total_cmp(&b.x));
    x
}

fn assert_both(p: &Panel, want: &[Recipe; 2]) {
    assert!(p.kept.is_empty());
    for (i, s) in want.iter().enumerate() {
        let actual = p.settings(i);
        assert_eq!(
            actual.detail.restoration, s.detail.restoration,
            "photo={i} focus={}",
            p.focus
        );
        assert_eq!(actual.noise.chroma, s.noise.chroma);
        assert_eq!(&actual, s);
    }
}

#[test]
fn smooth_crisp_reverses_in_one_batch_with_each_modes_own_start() {
    for mono in 0..2 {
        for focus in 0..2 {
            let (mut p, r) = paired(mono, focus);
            let pos = track(&p, true);
            let h = handles(&p, pos.y);
            assert_eq!(h.len(), 2, "{h:?}");
            let hi = h[1];
            let dx = hi - h[0];
            point(&mut p, hi, Some(true));
            point(&mut p, hi + dx, None);
            let mut want = r.clone();
            want[1 - mono].detail.restoration.color_smooth_crisp = 2. / 3.;
            let v = p
                .settings(mono)
                .detail
                .restoration
                .monochrome_smooth_crisp
                .unwrap();
            assert!((v - 5. / 6.).abs() < 1e-6);
            want[mono].detail.restoration.monochrome_smooth_crisp = Some(v);
            assert_eq!(p.batches, vec![vec![path(0), path(1)]]);
            assert_both(&p, &want);
            for (i, s) in want.iter().enumerate() {
                assert_eq!(p.saved(i), Some(s));
            }
            point(&mut p, hi + dx * 4., None);
            want[1 - mono].detail.restoration.color_smooth_crisp = 1.;
            want[mono].detail.restoration.monochrome_smooth_crisp = Some(1.);
            assert_both(&p, &want);
            point(&mut p, hi, None);
            point(&mut p, hi, Some(false));
            assert_both(&p, &r);
        }
    }
}

#[test]
fn smooth_crisp_resets_each_photos_active_field() {
    for mono in 0..2 {
        for focus in 0..2 {
            let (mut p, mut r) = paired(mono, focus);
            let pos = track(&p, true);
            double_click(&mut p, pos, false);
            r[1 - mono].detail.restoration.color_smooth_crisp = 0.5;
            r[mono].detail.restoration.monochrome_smooth_crisp = None;
            assert_both(&p, &r);
        }
    }
}

#[test]
fn focused_family_never_hides_a_neighbours_controls() {
    for other in [MERRILL, CLASSIC] {
        for order in 0..2 {
            for focus in 0..2 {
                for smooth in [true, false] {
                    let mut models = [QUATTRO, QUATTRO];
                    models[order] = other;
                    let mut r = photos();
                    for s in &mut r {
                        s.noise.chroma = 1;
                        s.detail.restoration.color_smooth_crisp = 0.;
                    }
                    r[order].noise.enabled = false;
                    let mut p = Panel::with_models(r.clone(), models);
                    p.focus = focus;
                    load(&mut p);
                    let pos = track(&p, smooth);
                    p.click(pos);
                    let i = 1 - order;
                    let s = p.settings(i);
                    if smooth {
                        assert_ne!(s.detail.restoration.color_smooth_crisp, 0.);
                        r[i].detail.restoration.color_smooth_crisp =
                            s.detail.restoration.color_smooth_crisp;
                    } else {
                        assert_ne!(s.noise.chroma, 1);
                        r[i].noise.chroma = s.noise.chroma;
                    }
                    assert_both(&p, &r);
                    assert!(p.saved(order).is_none());
                    assert_eq!(p.saved(i), Some(&r[i]));
                }
            }
        }
    }
}

#[test]
fn mixed_switches_enable_all_and_sliders_skip_bypassed_photos() {
    for off in 0..2 {
        for focus in 0..2 {
            for smooth in [true, false] {
                let mut r = photos();
                r[off].noise.enabled = false;
                r[off].detail.restoration.enabled = false;
                for s in &mut r {
                    s.noise.chroma = 1;
                    s.detail.restoration.color_smooth_crisp = 0.;
                }
                let mut p = Panel::with_models(r.clone(), [QUATTRO, QUATTRO]);
                p.focus = focus;
                load(&mut p);
                let pos = track(&p, smooth);
                p.click(pos);
                let i = 1 - off;
                let s = p.settings(i);
                if smooth {
                    assert_ne!(s.detail.restoration.color_smooth_crisp, 0.);
                    r[i].detail.restoration.color_smooth_crisp =
                        s.detail.restoration.color_smooth_crisp;
                } else {
                    assert_ne!(s.noise.chroma, 1);
                    r[i].noise.chroma = s.noise.chroma;
                }
                assert_both(&p, &r);
                assert!(p.saved(off).is_none());
                p.click(p.texts(if smooth { "Detail" } else { "Noise" })[0]);
                if smooth {
                    r[off].detail.restoration.enabled = true;
                } else {
                    r[off].noise.enabled = true;
                }
                assert_both(&p, &r);
            }
        }
    }
}

#[test]
fn reordering_stops_a_drag_before_it_can_move_a_different_photo() {
    let (mut p, _) = paired(1, 0);
    let y = track(&p, true).y;
    let h = handles(&p, y);
    let hi = h[1];
    let dx = hi - h[0];
    point(&mut p, hi, Some(true));
    point(&mut p, hi + dx, None);
    let before = [p.settings(0), p.settings(1)];
    p.runtime.editing_paths.reverse();
    point(&mut p, hi + dx * 2., None);
    point(&mut p, hi + dx * 2., Some(false));
    assert_both(&p, &before);
}

#[test]
fn chroma_clips_and_reverses_across_families() {
    for order in 0..2 {
        for focus in 0..2 {
            let mut models = [QUATTRO, QUATTRO];
            models[order] = MERRILL;
            let mut r = photos();
            r[0].noise.chroma = 1;
            r[1].noise.chroma = 2;
            let mut p = Panel::with_models(r.clone(), models);
            p.focus = focus;
            load(&mut p);
            let h = handles(&p, track(&p, false).y);
            assert_eq!(h.len(), 2);
            let hi = h[1];
            let dx = hi - h[0];
            point(&mut p, hi, Some(true));
            point(&mut p, hi + dx, None);
            let mut want = r.clone();
            want[0].noise.chroma = 2;
            want[1].noise.chroma = 3;
            assert_both(&p, &want);
            point(&mut p, hi - dx * 4., None);
            for w in &mut want {
                w.noise.chroma = 0;
            }
            assert_both(&p, &want);
            point(&mut p, hi, None);
            point(&mut p, hi, Some(false));
            assert_both(&p, &r);
        }
    }
}

#[test]
fn typed_amount_applies_even_when_the_first_photo_already_matches() {
    for amount in [0.5, 1.] {
        for mono in 0..2 {
            for focus in 0..2 {
                let (mut p, mut r) = paired(mono, focus);
                let y = track(&p, true).y;
                let pos = p
                    .texts("Multi")
                    .into_iter()
                    .find(|pt| (pt.y - y).abs() < 2.)
                    .unwrap();
                p.click(pos);
                p.frame(vec![egui::Event::Text(amount.to_string())]);
                p.frame(vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }]);
                p.frame(vec![]);
                r[mono].detail.restoration.monochrome_smooth_crisp = Some(amount);
                r[1 - mono].detail.restoration.color_smooth_crisp = amount;
                assert_both(&p, &r);
            }
        }
    }
}

#[test]
fn smooth_crisp_uses_the_capture_before_full_metadata() {
    for focus in 0..2 {
        let mut r = photos();
        r[0].detail.restoration.color_smooth_crisp = 1. / 3.;
        r[1].rendering = Rendering::Monochrome;
        r[1].detail.restoration.monochrome_smooth_crisp = None;
        let mut p = Panel::with_models(r.clone(), [QUATTRO, QUATTRO]);
        p.focus = focus;
        super::adjustment_reset::capture(&mut p, 1, &[("MONO_SMOOTHNESS", "0.16666667")]);
        for photo in p.runtime.photos.values_mut() {
            photo.metadata = None;
            photo.prepare_defaults();
        }
        p.frame(vec![]);
        let h = handles(&p, track(&p, true).y);
        assert_eq!(h.len(), 2);
        assert!(p.saved(0).is_none() && p.saved(1).is_none());
        let hi = h[1];
        let dx = hi - h[0];
        point(&mut p, hi, Some(true));
        point(&mut p, hi + dx, None);
        r[0].detail.restoration.color_smooth_crisp = 0.5;
        r[1].detail.restoration.monochrome_smooth_crisp = Some(1. / 3.);
        assert_both(&p, &r);
        point(&mut p, hi + dx, Some(false));
        load(&mut p);
        assert_both(&p, &r);
    }
}

#[test]
fn unrelated_pending_defaults_allow_chroma() {
    for focus in 0..2 {
        let mut r = photos();
        r[1].noise.chroma = 1;
        let mut p = Panel::with_models(r.clone(), [CLASSIC, QUATTRO]);
        p.focus = focus;
        load(&mut p);
        summary_only(&mut p, 0);
        let pos = track(&p, false);
        p.click(pos);
        r[1].noise.chroma = p.settings(1).noise.chroma;
        assert_ne!(r[1].noise.chroma, 1);
        assert_both(&p, &r);
        assert!(p.saved(0).is_none());
    }
}

#[test]
fn unavailable_focus_keeps_other_photos_controls() {
    for unreadable in [true, false] {
        for focus in 0..2 {
            for smooth in [false, true] {
                let mut r = photos();
                r[0].noise.chroma = 1;
                r[0].detail.restoration.color_smooth_crisp = 0.;
                let mut p = Panel::with_models(r.clone(), [QUATTRO, "SIGMA dp2 Quattro"]);
                p.focus = focus;
                if unreadable {
                    p.records.remove(&path(1));
                    let photo = p.runtime.photos.get_mut(&path(1)).unwrap();
                    photo.metadata = None;
                    photo.prepare_defaults();
                }
                p.frame(vec![]);
                p.frame(vec![]);
                let pos = track(&p, smooth);
                p.click(pos);
                if smooth {
                    r[0].detail.restoration.color_smooth_crisp =
                        p.settings(0).detail.restoration.color_smooth_crisp;
                    assert_ne!(r[0].detail.restoration.color_smooth_crisp, 0.);
                } else {
                    r[0].noise.chroma = p.settings(0).noise.chroma;
                    assert_ne!(r[0].noise.chroma, 1);
                }
                assert_both(&p, &r);
                assert!(p.saved(1).is_none());
            }
        }
    }
}

#[test]
fn column_strength_follows_each_photos_active_mode_and_method() {
    for mono in 0..2 {
        for focus in 0..2 {
            let mut r = photos();
            r[mono].rendering = Rendering::Monochrome;
            r[mono].noise.banding.monochrome_amount = 1;
            r[mono].noise.banding.color_amount = 4;
            r[1 - mono].noise.banding.color_amount = 2;
            r[1 - mono].noise.banding.monochrome_amount = 0;
            let mut p = Panel::new(r.clone());
            p.focus = focus;
            load(&mut p);
            let h = handles(&p, p.texts("Column strength")[0].y);
            assert_eq!(h.len(), 2);
            let hi = h[1];
            let dx = hi - h[0];
            point(&mut p, hi, Some(true));
            point(&mut p, hi + dx, None);
            r[mono].noise.banding.monochrome_amount = 2;
            r[1 - mono].noise.banding.color_amount = 3;
            assert_both(&p, &r);
        }
    }
}

#[test]
fn classic_shares_only_the_speckles_switch_with_merrill() {
    for focus in 0..2 {
        let mut r = photos();
        r[0].noise.speckles.enabled = false;
        let mut p = Panel::with_models(r.clone(), [CLASSIC, MERRILL]);
        p.focus = focus;
        load(&mut p);
        let y = p.texts("Threshold")[0].y;
        p.click(egui::pos2(PANEL_SIZE.x - 150., y));
        let value = p.settings(1).noise.speckles.threshold;
        assert_ne!(value, r[1].noise.speckles.threshold);
        r[1].noise.speckles.threshold = value;
        assert_both(&p, &r);
        assert!(p.saved(0).is_none());
        p.click(p.texts("Speckles")[0]);
        r[0].noise.speckles.enabled = true;
        assert_both(&p, &r);
    }
}

#[test]
fn mixed_row_offsets_enable_both_in_either_order() {
    for off in 0..2 {
        let mut original = photos();
        original[off].noise.banding.row_correction = false;
        let mut panel = Panel::new(original.clone());
        load(&mut panel);
        panel.click(panel.texts("Correct row offsets")[0]);
        original[off].noise.banding.row_correction = true;
        assert_both(&panel, &original);
        assert!(panel.saved(1 - off).is_none());
    }
}

#[test]
fn subgroup_counts_use_the_whole_selection() {
    let [a, b] = photos();
    let mut panel = Panel::with_models([a.clone(), b, a], [CLASSIC, MERRILL, QUATTRO]);
    load(&mut panel);
    assert!(panel.texts("1/2").is_empty());
    assert!(!panel.texts("2/3").is_empty());
    assert!(panel.texts("1/3").len() >= 2);
}

#[test]
fn unsupported_detail_has_no_reset_action() {
    let mut panel = Panel::with_models(photos(), [CLASSIC; 2]);
    load(&mut panel);
    let y = panel.texts("Detail")[0].y;
    panel.click(egui::pos2(PANEL_SIZE.x - 65., y));
    assert!(panel.editor.actions.is_empty());
}

#[test]
fn observed_slider_names_and_fields_follow_the_participants() {
    use foveonic::render::Restoration;
    crate::automation::enable();
    for modes in [[false, false], [true, true], [true, false], [false, true]] {
        let mut original = photos();
        for (s, mono) in original.iter_mut().zip(modes) {
            if mono {
                s.rendering = Rendering::Monochrome;
            }
        }
        let mut p = Panel::with_models(original.clone(), [QUATTRO; 2]);
        load(&mut p);
        let snapshot = crate::automation::snapshot().unwrap();
        let mut sliders = snapshot
            .controls
            .iter()
            .filter(|c| c.label == "Smooth / Crisp");
        let slider = sliders.next().unwrap();
        let expected = if modes[0] != modes[1] {
            None
        } else if modes[0] {
            Some(Restoration::MONOCHROME_SMOOTH_CRISP.id)
        } else {
            Some(Restoration::COLOR_SMOOTH_CRISP.id)
        };
        assert_eq!(slider.pointer.as_deref(), expected);
        assert!(sliders.next().is_none());
        if modes[0] != modes[1] {
            let mut p = Panel::new(original);
            load(&mut p);
            let snapshot = crate::automation::snapshot().unwrap();
            assert!(snapshot
                .controls
                .iter()
                .any(|c| c.label == "Banding noise" && c.pointer.is_none()));
        }
    }
}

#[test]
fn mixed_methods_only_edit_their_own_photos() {
    use foveonic::render::{MerrillBandingMethod, MerrillSpeckleMethod};
    for direction in 0..2 {
        let mut r = photos();
        r[direction].noise.banding.method = MerrillBandingMethod::Directional;
        r[direction].noise.speckles.method = MerrillSpeckleMethod::Compact;
        r[direction].noise.speckles.size = 3;
        r[1 - direction].noise.speckles.method = MerrillSpeckleMethod::Reference;
        let mut p = Panel::new(r.clone());
        load(&mut p);
        assert_eq!(p.texts("Column strength").len(), 1);
        let start = p.texts("Speckles")[0].y;
        let end = p.texts("Banding")[0].y;
        let sizes: Vec<_> = p
            .texts("Size")
            .into_iter()
            .filter(|pos| (start..end).contains(&pos.y))
            .collect();
        assert_eq!(sizes.len(), 1);
        p.click(p.texts("Correct row offsets")[0]);
        r[1 - direction].noise.banding.row_correction = false;
        assert_both(&p, &r);
        assert!(p.saved(direction).is_none());
        p.click(egui::pos2(PANEL_SIZE.x - 65., sizes[0].y));
        p.frame(vec![]);
        p.click(p.texts("7")[0]);
        r[direction].noise.speckles.size = 7;
        assert_both(&p, &r);
    }
}

#[test]
fn directional_bands_follow_each_capture_even_after_an_editor_turn() {
    for portrait in 0..2 {
        let landscape = 1 - portrait;
        let mut expected = photos();
        for recipe in &mut expected {
            recipe.rotation.turns = 1;
            recipe.noise.banding.method = foveonic::render::MerrillBandingMethod::Directional;
            recipe.noise.banding.rows.bands[0].strength = 0.25;
            recipe.noise.banding.columns.bands[0].strength = 0.75;
            recipe.noise.banding.rows.bands[0].size = 13;
            recipe.noise.banding.columns.bands[0].size = 15;
        }
        expected[portrait].noise.banding.rows.bands[1].size = 39;
        expected[landscape].noise.banding.columns.bands[1].size = 55;
        let mut panel = Panel::new(expected.clone());
        for (i, orientation) in [(portrait, 90), (landscape, 180)] {
            let record = panel.records.get_mut(&path(i)).unwrap();
            Arc::make_mut(record).record.extent.orientation = orientation;
        }
        load(&mut panel);
        assert!(panel.texts("Rows").is_empty() && panel.texts("Columns").is_empty());
        for label in ["Horizontal bands", "Vertical bands"] {
            panel.click(panel.texts(label)[0]);
            panel.frame(vec![]);
        }
        let horizontal = panel.texts("Horizontal bands")[0].y;
        let vertical = panel.texts("Vertical bands")[0].y;
        let fine = panel
            .texts("Fine")
            .into_iter()
            .find(|p| horizontal < p.y && p.y < vertical)
            .unwrap();
        let strength = egui::pos2(PANEL_SIZE.x - 150., fine.y);
        double_click(&mut panel, strength, false);
        expected[portrait].noise.banding.columns.bands[0].strength = 1.;
        expected[landscape].noise.banding.rows.bands[0].strength = 1.;
        assert_both(&panel, &expected);

        let size = panel
            .texts("Size")
            .into_iter()
            .find(|p| p.y > vertical)
            .unwrap();
        // Fine must stop one odd step below Coarse on each photo's vertical axis.
        let grips = handles(&panel, size.y);
        assert_eq!(grips.len(), 2);
        let far_right = egui::pos2(PANEL_SIZE.x, size.y);
        point(&mut panel, grips[1], Some(true));
        point(&mut panel, far_right, None);
        point(&mut panel, far_right, Some(false));
        expected[portrait].noise.banding.rows.bands[0].size = 37;
        expected[landscape].noise.banding.columns.bands[0].size = 53;
        assert_both(&panel, &expected);
        for (i, recipe) in expected.iter().enumerate() {
            assert_eq!(panel.saved(i), Some(recipe));
        }
        double_click(&mut panel, egui::pos2(PANEL_SIZE.x - 150., size.y), false);
        expected[portrait].noise.banding.rows.bands[0].size = 27;
        expected[landscape].noise.banding.columns.bands[0].size = 27;
        assert_both(&panel, &expected);
    }
}

#[test]
fn unavailable_sharpening_keeps_its_section_heading() {
    let mut panel = Panel::with_models(photos(), ["SIGMA dp2 Quattro"; 2]);
    panel.frame(vec![]);
    assert_eq!(panel.texts("Sharpening").len(), 1);
}

#[test]
fn a_shared_subset_of_noise_rows_shows_one_count() {
    let mut recipes = photos();
    recipes[1].noise.enabled = false;
    let mut panel = Panel::new(recipes);
    load(&mut panel);
    assert_eq!(panel.texts("1/2").len(), 1);
}

#[test]
fn noise_menu_lists_a_merrill_preset_with_either_family_focused() {
    for focus in 0..2 {
        let mut panel = Panel::with_models(photos(), [QUATTRO, MERRILL]);
        panel.focus = focus;
        panel
            .library
            .save(
                "Merrill rows",
                |_| true,
                [(
                    "/noise/method".into(),
                    serde_json::json!(foveonic::render::MerrillNoiseMethod::MultiscaleRows),
                )]
                .into(),
            )
            .unwrap();
        load(&mut panel);
        let y = panel.texts("Noise")[0].y;
        panel.click(egui::pos2(PANEL_SIZE.x - 42., y));
        panel.frame(vec![]);
        assert_eq!(panel.texts("Merrill rows").len(), 1, "focus {focus}");
    }
}

#[test]
fn classic_speckles_mark_their_own_targets_when_noise_is_bypassed() {
    let mut recipes = photos();
    recipes[0].noise.enabled = false;
    let mut panel = Panel::with_models(recipes.clone(), [CLASSIC, QUATTRO]);
    load(&mut panel);
    let y = panel.texts("Speckles")[0].y;
    let labels = panel.texts("1/2");
    assert!(labels.iter().any(|pos| pos.y < y && y - pos.y < 32.));

    let mut panel = Panel::with_models(recipes, [CLASSIC, MERRILL]);
    load(&mut panel);
    assert!(panel.texts("2/2").is_empty());
    assert_eq!(panel.texts("Method · 1/2").len(), 1);
    assert!(panel.texts("Method · 1/2")[0].y < panel.texts("Speckles")[0].y);
}

fn summary_only(panel: &mut Panel, index: usize) {
    let photo = panel.runtime.photos.get_mut(&path(index)).unwrap();
    photo.metadata = None;
    photo.prepare_defaults();
    panel.frame(vec![]);
}

fn exposure_track(panel: &Panel) -> egui::Pos2 {
    let rows = panel.texts("Exposure");
    assert_eq!(rows.len(), 1);
    egui::pos2(260., rows[0].y)
}

#[test]
fn tone_drag_uses_enabled_photos_even_while_calibration_loads() {
    for focus in 0..2 {
        for bypassed in [None, Some(0), Some(1)] {
            for auto in [false, true] {
                let mut before = photos();
                for (i, s) in before.iter_mut().enumerate() {
                    s.tone_enabled = bypassed != Some(i);
                    s.exposure_auto = auto;
                }
                let mut p = Panel::new(before.clone());
                p.focus = focus;
                load(&mut p);
                summary_only(&mut p, 1);
                let start = exposure_track(&p);
                let end = start + egui::vec2(20., 0.);
                point(&mut p, start, Some(true));
                let pressed = [p.settings(0), p.settings(1)];
                assert_ne!(pressed, before);
                p.runtime
                    .set_metadata(&path(1), p.records[&path(1)].clone(), Default::default());
                p.frame(vec![]);
                assert_eq!([p.settings(0), p.settings(1)], pressed);
                point(&mut p, end, None);
                assert_ne!([p.settings(0), p.settings(1)], pressed);
                point(&mut p, end, Some(false));
                let mut offsets = Vec::new();
                for (i, mut expected) in before.into_iter().enumerate() {
                    if expected.tone_enabled {
                        let initial = expected.effective_exposure(&p.records[&path(i)].record);
                        expected.exposure = p.settings(i).exposure;
                        expected.exposure_auto = false;
                        assert_ne!(expected.exposure, initial);
                        offsets.push(expected.exposure - initial);
                    } else {
                        assert!(p.saved(i).is_none());
                    }
                    assert_eq!(p.settings(i), expected);
                }
                assert!(offsets.iter().all(|v| (v - offsets[0]).abs() < 0.001));
            }
        }
    }
}

#[test]
fn exposure_can_follow_and_leave_auto_before_calibration_arrives() {
    for focus in 0..2 {
        let mut p = Panel::new(photos());
        p.focus = focus;
        load(&mut p);
        summary_only(&mut p, 1);
        let at = exposure_track(&p);
        p.command_click(at);
        assert!(p.settings(0).exposure_auto && p.settings(1).exposure_auto);
        p.command_click(at);
        let edited = [p.settings(0), p.settings(1)];
        for (i, s) in edited.iter().enumerate() {
            assert!(!s.exposure_auto);
            assert_eq!(s.exposure, (i + 1) as f32);
        }
        p.runtime
            .set_metadata(&path(1), p.records[&path(1)].clone(), Default::default());
        p.frame(vec![]);
        assert_eq!([p.settings(0), p.settings(1)], edited);
    }
}

#[test]
fn missing_compensation_prevents_entering_auto_but_allows_leaving_it() {
    for auto in [false, true] {
        let mut expected = photos();
        for s in &mut expected {
            s.exposure_auto = auto;
        }
        let mut p = Panel::new(expected.clone());
        let meta = Arc::make_mut(p.records.get_mut(&path(1)).unwrap());
        let mut properties = meta.record.properties.clone();
        properties.remove("EXPCOMP");
        meta.record =
            foveonic::source::MetadataSummary::new(properties, Default::default()).unwrap();
        load(&mut p);
        let at = exposure_track(&p);
        assert_eq!(p.marks(at.y), 0);
        p.command_click(at);
        if auto {
            expected[0].exposure = 1.;
            expected[1].exposure = 0.;
            for s in &mut expected {
                s.exposure_auto = false;
            }
        }
        assert_eq!([p.settings(0), p.settings(1)], expected);
    }
}

#[test]
fn tone_still_edits_the_other_photo_when_focus_is_unreadable() {
    let mut p = Panel::new(photos());
    p.focus = 1;
    p.records.remove(&path(1));
    summary_only(&mut p, 1);
    p.frame(vec![]);
    p.click(exposure_track(&p));
    assert!(p.saved(0).is_some());
    assert!(p.saved(1).is_none());
}

#[test]
fn mixed_tone_methods_share_exposure_and_contrast_and_reset_each_methods_own_values() {
    use foveonic::render::PhotographicMethod::{Reference, Universal};
    for focus in 0..2 {
        for universal in 0..2 {
            let mut initial = photos();
            let camera = 1 - universal;
            initial[universal].photographic.tone_method = Universal;
            initial[camera].photographic.tone_method = Reference;
            let mut p = Panel::with_models(initial.clone(), [MERRILL, QUATTRO]);
            p.focus = focus;
            load(&mut p);
            assert_eq!(p.texts("Exposure").len(), 1);
            assert_eq!(p.texts("Contrast").len(), 1);
            let counts: Vec<_> = p
                .texts("1/2")
                .into_iter()
                .filter(|pos| pos.y > p.texts("Contrast")[0].y && pos.y < p.texts("Clarity")[0].y)
                .collect();
            assert_eq!(counts.len(), 2);
            for (heading, i) in [
                ("Camera adjustments", camera),
                ("Universal adjustments", universal),
            ] {
                let y = p.texts(heading)[0].y;
                for label in ["Shadows", "Highlights"] {
                    let row = p.texts(label).into_iter().find(|pos| pos.y > y).unwrap();
                    let pos = egui::pos2(260., row.y);
                    p.time += 1.;
                    p.click(pos);
                    let mut expected = initial.clone();
                    let s = p.settings(i);
                    match (i == universal, label) {
                        (true, "Shadows") => {
                            expected[i].tonal_ranges.shadows = s.tonal_ranges.shadows
                        }
                        (true, _) => {
                            expected[i].tonal_ranges.highlights = s.tonal_ranges.highlights
                        }
                        (false, "Shadows") => expected[i].tone.shadows = s.tone.shadows,
                        (false, _) => expected[i].tone.highlights = s.tone.highlights,
                    }
                    assert_ne!(expected, initial);
                    assert_eq!([p.settings(0), p.settings(1)], expected);
                    double_click(&mut p, pos, false);
                    assert_eq!([p.settings(0), p.settings(1)], initial);
                }
            }
            let brightness = p.texts("Brightness")[0];
            p.time += 1.;
            p.click(egui::pos2(260., brightness.y));
            assert_ne!(
                p.settings(universal).photographic.brightness,
                initial[universal].photographic.brightness
            );
            assert_eq!(p.settings(camera), initial[camera]);
        }
    }
}

#[test]
fn mixed_tone_switch_enables_both_methods_without_changing_their_settings() {
    use foveonic::render::PhotographicMethod::{Reference, Universal};
    let mut recipes = photos();
    recipes[0].tone_enabled = false;
    recipes[0].photographic.tone_method = Universal;
    recipes[0].photographic.brightness = 0.6;
    recipes[1].photographic.tone_method = Reference;
    let mut p = Panel::with_models(recipes.clone(), [CLASSIC, MERRILL]);
    load(&mut p);
    assert!(p.texts("Brightness").is_empty());
    p.click(p.texts("Tone")[0]);
    recipes[0].tone_enabled = true;
    assert_eq!([p.settings(0), p.settings(1)], recipes);
    p.frame(vec![]);
    assert_eq!(p.texts("Brightness").len(), 1);
    p.click(egui::pos2(260., p.texts("Contrast")[0].y));
    for (i, original) in recipes.iter().enumerate() {
        assert_ne!(p.settings(i).tone.contrast, original.tone.contrast);
    }
}

fn entry_key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }
}

#[test]
fn exposure_box_drag_and_nudge_preserve_each_photos_start() {
    for focus in 0..2 {
        for reverse in [false, true] {
            for auto in [false, true] {
                for drag in [false, true] {
                    let mut expected = photos();
                    for (i, s) in expected.iter_mut().enumerate() {
                        s.exposure_auto = auto;
                        s.exposure = if auto { 0. } else { 1. + i as f32 };
                    }
                    let mut p = Panel::new(expected.clone());
                    p.focus = focus;
                    if reverse {
                        p.runtime.editing_paths.reverse();
                    }
                    load(&mut p);
                    let pos = exposure_value(&p);
                    if drag {
                        point(&mut p, pos, Some(true));
                        for dx in [10., 20.] {
                            point(&mut p, pos + egui::vec2(dx, 0.), None);
                        }
                        point(&mut p, pos + egui::vec2(20., 0.), Some(false));
                    } else {
                        p.click(pos);
                        p.frame(vec![entry_key(egui::Key::ArrowUp)]);
                        p.frame(vec![entry_key(egui::Key::Enter)]);
                    }
                    for (i, s) in expected.iter_mut().enumerate() {
                        s.exposure_auto = false;
                        s.exposure = i as f32 + if drag { 1.2 } else { 1.1 };
                        assert_eq!(
                            p.settings(i).exposure,
                            s.exposure,
                            "drag={drag}, reverse={reverse}, auto={auto}"
                        );
                    }
                    assert_both(&p, &expected);
                }
            }
        }
    }
}

#[test]
fn exposure_box_reverses_after_every_photo_clips() {
    let mut s = photos();
    for (i, r) in s.iter_mut().enumerate() {
        r.exposure_auto = false;
        r.exposure = 3.8 + i as f32 * 0.1;
    }
    let mut p = Panel::new(s.clone());
    load(&mut p);
    let pos = exposure_value(&p);
    point(&mut p, pos, Some(true));
    for dx in [10., 40.] {
        point(&mut p, pos + egui::vec2(dx, 0.), None);
    }
    assert_eq!([p.settings(0).exposure, p.settings(1).exposure], [4., 4.]);
    point(&mut p, pos, None);
    point(&mut p, pos, Some(false));
    assert_both(&p, &s);
}

#[test]
fn exposure_observation_and_tile_values_follow_the_same_participants() {
    crate::automation::enable();
    for bypass in [false, true] {
        let mut s = photos();
        s[1].tone_enabled = !bypass;
        let mut p = Panel::new(s);
        p.show_tiles = true;
        p.runtime.editing_paths.reverse();
        load(&mut p);
        summary_only(&mut p, 0);
        crate::automation::begin_frame(&p.ctx);
        let pos = exposure_track(&p);
        point(&mut p, pos, None);
        let observed = crate::automation::snapshot().unwrap();
        let row = observed
            .controls
            .iter()
            .find(|c| c.label == "Exposure")
            .unwrap();
        assert_eq!(row.pointer.as_deref(), Some("/exposure"));
        assert_eq!(row.mixed, !bypass);
        let low = if bypass { 0.5 } else { f64::from(-0.3_f32) };
        assert_eq!(row.values, Some([low, 0.5]));
        let caption = |p: &Panel, x: f32, value: &str| {
            p.texts(value)
                .iter()
                .any(|pos| (pos.x - x).abs() < 1. && pos.y < 112.)
        };
        assert!(caption(&p, 60., "0.50"));
        assert_eq!(caption(&p, 180., "-0.30"), !bypass);
        point(&mut p, pos, Some(true));
        point(&mut p, pos + egui::vec2(15., 0.), None);
        let amount = p.settings(0).exposure;
        assert_ne!(amount, 0.5);
        assert!(caption(
            &p,
            60.,
            &crate::widgets::format_numeric_value(amount.into(), false)
        ));
    }
}

#[test]
fn exposure_entry_commits_absolute_text_only_and_drops_a_detached_draft() {
    for enter in [true, false] {
        let mut s = photos();
        let mut p = Panel::new(s.clone());
        load(&mut p);
        p.click(exposure_value(&p));
        p.frame(vec![egui::Event::Text("1.7".into())]);
        assert_eq!(p.settings(0).exposure, s[0].exposure, "typing");
        assert_both(&p, &s);
        p.frame(vec![entry_key(if enter {
            egui::Key::Enter
        } else {
            egui::Key::Escape
        })]);
        if enter {
            for r in &mut s {
                r.exposure = 1.7;
            }
        }
        assert_eq!(p.settings(0).exposure, s[0].exposure, "enter={enter}");
        assert_both(&p, &s);
    }
    let s = photos();
    let mut p = Panel::new(s.clone());
    load(&mut p);
    p.click(exposure_value(&p));
    p.frame(vec![egui::Event::Text("1.7".into())]);
    p.runtime.editing_paths.reverse();
    p.frame(vec![]);
    p.runtime.editing_paths.reverse();
    p.frame(vec![]);
    p.frame(vec![entry_key(egui::Key::Enter)]);
    assert_both(&p, &s);
}

#[test]
fn returning_to_the_selection_does_not_resume_an_old_exposure_drag() {
    crate::automation::enable();
    for readout in [false, true] {
        let mut p = Panel::new(photos());
        p.show_tiles = true;
        load(&mut p);
        let pos = if readout {
            exposure_value(&p)
        } else {
            exposure_track(&p)
        };
        point(&mut p, pos, Some(true));
        point(&mut p, pos + egui::vec2(20., 0.), None);
        let held = [p.settings(0), p.settings(1)];
        p.runtime.editing_paths.reverse();
        point(&mut p, pos + egui::vec2(30., 0.), None);
        p.runtime.editing_paths.reverse();
        let end = pos + egui::vec2(60., 50.);
        point(&mut p, end, None);
        let snapshot = crate::automation::snapshot().unwrap();
        let row = snapshot
            .controls
            .iter()
            .find(|c| c.label == "Exposure")
            .unwrap();
        assert!(!row.dragging);
        let filename = path(0);
        assert!(!p
            .texts(filename.file_stem().unwrap().to_str().unwrap())
            .is_empty());
        point(&mut p, end, Some(false));
        assert_both(&p, &held);
    }
}

#[test]
fn holding_the_exposure_readout_still_after_dragging_sends_no_more_edits() {
    let mut p = Panel::new(photos());
    load(&mut p);
    let pos = exposure_value(&p);
    point(&mut p, pos, Some(true));
    let end = pos + egui::vec2(20., 0.);
    point(&mut p, end, None);
    assert!(!p.batches.is_empty());
    p.frame(vec![]);
    assert!(p.batches.is_empty());
    point(&mut p, end, Some(false));
}

#[test]
fn a_new_exposure_press_can_share_a_frame_with_the_previous_release() {
    let mut p = Panel::new(photos());
    load(&mut p);
    let pos = exposure_track(&p);
    point(&mut p, pos, Some(true));
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Default::default(),
    };
    p.frame(vec![button(false), button(true)]);
    let starts = [p.settings(0), p.settings(1)];
    point(&mut p, pos + egui::vec2(30., 0.), None);
    for (i, s) in starts.iter().enumerate() {
        assert!(p.settings(i).exposure > s.exposure);
    }
}

#[test]
fn exposure_box_text_selection_never_scrubs_the_photos() {
    crate::automation::enable();
    let mut s = photos();
    let mut p = Panel::new(s.clone());
    let pos = exposure_value(&p);
    p.click(pos);
    p.frame(vec![egui::Event::Text("1.7".into())]);
    point(&mut p, pos - egui::vec2(17., 0.), Some(true));
    point(&mut p, pos + egui::vec2(17., 0.), None);
    assert_both(&p, &s);
    assert!(p.batches.is_empty());
    assert!(
        !crate::automation::snapshot()
            .unwrap()
            .controls
            .iter()
            .find(|row| row.label == "Exposure")
            .unwrap()
            .dragging
    );
    point(&mut p, pos + egui::vec2(17., 0.), Some(false));
    p.frame(vec![egui::Event::Text("2".into())]);
    p.frame(vec![entry_key(egui::Key::Enter)]);
    for r in &mut s {
        r.exposure = 2.;
    }
    assert_both(&p, &s);
}

#[test]
fn exposure_box_double_click_from_display_resets_and_releases_focus() {
    let mut s = photos();
    let mut p = Panel::new(s.clone());
    load(&mut p);
    let pos = exposure_value(&p);
    double_click(&mut p, pos, false);
    p.frame(vec![]);
    for r in &mut s {
        r.exposure = 0.;
    }
    assert_both(&p, &s);
    assert!(!p.ctx.egui_wants_keyboard_input());
}

#[test]
fn exposure_box_commands_end_the_draft() {
    for auto in [true, false] {
        let mut s = photos();
        let mut p = Panel::new(s.clone());
        load(&mut p);
        let pos = exposure_value(&p);
        p.click(pos);
        p.frame(vec![egui::Event::Text("1.7".into())]);
        if auto {
            p.command_click(pos);
            for r in &mut s {
                r.exposure_auto = true;
            }
        } else {
            double_click(&mut p, pos, false);
            for r in &mut s {
                r.exposure = 0.;
            }
        }
        p.frame(vec![]);
        assert_both(&p, &s);
        assert!(!p.ctx.egui_wants_keyboard_input());
        assert!(p.texts("1.7").is_empty());
        p.click(pos);
        let mut undo = entry_key(egui::Key::Z);
        if let egui::Event::Key { modifiers, .. } = &mut undo {
            *modifiers = egui::Modifiers::COMMAND;
        }
        p.frame(vec![undo]);
        p.frame(vec![entry_key(egui::Key::Enter)]);
        assert_both(&p, &s);
    }
}

#[test]
fn exposure_box_nudges_the_text_even_when_both_events_arrive_together() {
    for together in [true, false] {
        let mut s = photos();
        let mut p = Panel::new(s.clone());
        p.click(exposure_value(&p));
        let mut input = vec![egui::Event::Text("1.7".into())];
        if !together {
            p.frame(std::mem::take(&mut input));
        }
        input.push(entry_key(egui::Key::ArrowUp));
        p.frame(input);
        for r in &mut s {
            r.exposure = 1.8;
        }
        assert_both(&p, &s);
        p.frame(vec![]);
        p.frame(vec![entry_key(egui::Key::Enter)]);
        assert_both(&p, &s);
    }
}

#[test]
fn exposure_box_drag_keeps_its_meaning_when_command_changes() {
    let mut s = photos();
    s[1].exposure = -0.25;
    let mut p = Panel::new(s.clone());
    let pos = exposure_value(&p);
    point(&mut p, pos, Some(true));
    for (dx, modifiers) in [
        (10., egui::Modifiers::NONE),
        (20., egui::Modifiers::COMMAND),
        (30., egui::Modifiers::NONE),
    ] {
        p.frame(vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(pos + egui::vec2(dx, 0.)),
        ]);
        for (i, r) in s.iter_mut().enumerate() {
            r.exposure = (if i == 0 { 50. } else { -25. } + dx) / 100.;
        }
        assert_both(&p, &s);
    }
}

#[test]
fn exposure_box_tab_commits_then_selects_the_next_value() {
    let mut s = photos();
    let mut p = Panel::new(s.clone());
    p.click(exposure_value(&p));
    p.frame(vec![egui::Event::Text("1.7".into())]);
    p.frame(vec![entry_key(egui::Key::Tab)]);
    p.frame(vec![]);
    assert!(p.ctx.text_edit_focused());
    for r in &mut s {
        r.exposure = 1.7;
    }
    assert_both(&p, &s);
    p.frame(vec![egui::Event::Text("0.25".into())]);
    p.frame(vec![entry_key(egui::Key::Enter)]);
    for r in &mut s {
        r.tone.contrast = 0.25;
    }
    assert_both(&p, &s);
}

#[test]
fn exposure_box_keyboard_selection_leaves_the_draft_in_the_field() {
    let s = photos();
    let mut p = Panel::new(s.clone());
    p.click(exposure_value(&p));
    p.frame(vec![egui::Event::Text("1.7".into())]);
    let mut select = entry_key(egui::Key::ArrowUp);
    if let egui::Event::Key { modifiers, .. } = &mut select {
        *modifiers = egui::Modifiers::SHIFT;
    }
    p.frame(vec![select]);
    assert_both(&p, &s);
    p.frame(vec![entry_key(egui::Key::Escape)]);
    assert_both(&p, &s);
}

#[test]
fn exposure_box_preserves_unfinished_text_while_another_window_is_active() {
    let s = photos();
    let mut p = Panel::new(s.clone());
    p.click(exposure_value(&p));
    p.frame(vec![egui::Event::Text("1.7".into())]);
    p.window_frame(vec![egui::Event::WindowFocused(false)], false);
    assert_both(&p, &s);
    p.frame(vec![egui::Event::WindowFocused(true)]);
    assert!(!p.texts("1.7").is_empty());
    p.frame(vec![entry_key(egui::Key::Escape)]);
    assert_both(&p, &s);
}

#[test]
fn taking_the_exposure_track_discards_the_same_rows_draft() {
    for (movement, together) in [(0., false), (20., false), (0., true)] {
        let s = photos();
        let mut p = Panel::new(s.clone());
        load(&mut p);
        let pos = exposure_value(&p);
        let handle = p
            .output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(c) if (c.center.y - pos.y).abs() < 2. => Some(c.center),
                _ => None,
            })
            .unwrap();
        p.click(pos);
        p.frame(vec![egui::Event::Text("1.7".into())]);
        if together {
            let button = |pressed| egui::Event::PointerButton {
                pos: handle,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            p.frame(vec![
                egui::Event::PointerMoved(handle),
                button(true),
                button(false),
            ]);
        } else {
            point(&mut p, handle, Some(true));
            assert_both(&p, &s);
            assert!(p.batches.is_empty());
            let end = handle + egui::vec2(movement, 0.);
            point(&mut p, end, None);
            point(&mut p, end, Some(false));
        }
        assert!(!p.ctx.egui_wants_keyboard_input());
        p.frame(vec![entry_key(egui::Key::Enter)]);
        if movement == 0. {
            assert_both(&p, &s);
        } else {
            let shifts = [0, 1].map(|i| p.settings(i).exposure - s[i].exposure);
            assert!(shifts[0] > 0. && (shifts[0] - shifts[1]).abs() < 1e-6);
        }
    }
}

#[test]
fn exposure_box_repeated_immediate_arrows_keep_adjusting_the_field() {
    let mut p = Panel::new(photos());
    p.click(exposure_value(&p));
    for _ in 0..3 {
        p.frame(vec![entry_key(egui::Key::ArrowUp)]);
    }
    assert_eq!([p.settings(0).exposure, p.settings(1).exposure], [0.8, 0.]);
}

#[test]
fn automatic_click_cannot_be_the_first_half_of_a_reset() {
    for (readout, release_early) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut p = Panel::new(photos());
        load(&mut p);
        let pos = if readout {
            exposure_value(&p)
        } else {
            exposure_track(&p)
        };
        let click = |p: &mut Panel, modifiers| {
            for pressed in [true, false] {
                let modifiers = if !pressed && release_early {
                    egui::Modifiers::NONE
                } else {
                    modifiers
                };
                p.frame(vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ]);
            }
        };
        click(&mut p, egui::Modifiers::COMMAND);
        assert!(p.settings(0).exposure_auto && p.settings(1).exposure_auto);
        click(&mut p, egui::Modifiers::NONE);
        if readout {
            assert!(p.settings(0).exposure_auto && p.settings(1).exposure_auto);
        } else {
            assert_ne!(p.settings(0).exposure, p.settings(1).exposure);
        }
        click(&mut p, egui::Modifiers::NONE);
        assert_eq!([p.settings(0).exposure, p.settings(1).exposure], [0., 0.]);
        assert!(!p.settings(0).exposure_auto && !p.settings(1).exposure_auto);
    }
}

#[test]
fn two_clicks_can_share_a_frame_between_release_and_press() {
    for (readout, auto) in [
        (false, egui::Modifiers::COMMAND),
        (false, egui::Modifiers::NONE),
        (true, egui::Modifiers::COMMAND),
        (true, egui::Modifiers::NONE),
    ] {
        let mut p = Panel::new(photos());
        load(&mut p);
        let pos = if readout {
            exposure_value(&p)
        } else {
            exposure_track(&p)
        };
        let button = |pressed, modifiers| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers,
        };
        let plain = egui::Modifiers::NONE;
        p.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::ModifiersChanged(auto),
            button(true, auto),
        ]);
        p.frame(vec![
            button(false, auto),
            egui::Event::ModifiersChanged(plain),
            button(true, plain),
        ]);
        let pressed = [p.settings(0), p.settings(1)];
        assert_ne!(pressed[0].exposure, pressed[1].exposure);
        for photo in &pressed {
            assert_eq!(photo.exposure_auto, readout && auto.command);
        }
        p.frame(vec![button(false, plain)]);
        if auto.command {
            assert_both(&p, &pressed);
        } else {
            assert_eq!([p.settings(0).exposure, p.settings(1).exposure], [0., 0.]);
        }
    }
}

#[test]
fn both_releases_of_a_double_click_can_arrive_together() {
    let mut p = Panel::new(photos());
    let pos = exposure_track(&p);
    p.click(pos);
    p.time += 1.;
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    p.frame(vec![button(true)]);
    p.frame(vec![button(false), button(true), button(false)]);
    assert_eq!([p.settings(0).exposure, p.settings(1).exposure], [0., 0.]);
}
