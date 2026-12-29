//! Exercises shared camera, Tone, Noise and Detail rows through the editor and per-photo writer.
use super::adjustment_reset::{double_click, load, point, tile_caption, tile_outline};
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
fn smooth_crisp_auto_only_toggles_the_monochrome_participants() {
    for mono in 0..2 {
        for focus in 0..2 {
            let (mut p, mut want) = paired(mono, focus);
            super::adjustment_reset::capture(&mut p, mono, &[("MONO_SMOOTHNESS", "0.16666667")]);
            load(&mut p);
            p.command_click(track(&p, true));
            want[mono].detail.restoration.monochrome_smooth_crisp = None;
            assert_both(&p, &want);
            assert!(p.saved(1 - mono).is_none());
            p.command_click(track(&p, true));
            want[mono].detail.restoration.monochrome_smooth_crisp = Some(1. / 6.);
            assert_both(&p, &want);
            assert!(p.saved(1 - mono).is_none());
        }
    }
}

#[test]
fn smooth_crisp_auto_uses_the_capture_before_calibration() {
    let (mut p, mut want) = paired(1, 0);
    super::adjustment_reset::capture(&mut p, 1, &[("MONO_SMOOTHNESS", "0.16666667")]);
    summary_only(&mut p, 1);
    p.command_click(track(&p, true));
    want[1].detail.restoration.monochrome_smooth_crisp = None;
    assert_both(&p, &want);
    p.command_click(track(&p, true));
    want[1].detail.restoration.monochrome_smooth_crisp = Some(1. / 6.);
    assert_both(&p, &want);
}

#[test]
fn smooth_crisp_shows_the_capture_mark_only_with_shared_auto() {
    for modes in [[true, true], [true, false], [false, false]] {
        let mut r = photos();
        for (s, mono) in r.iter_mut().zip(modes) {
            if mono {
                s.rendering = Rendering::Monochrome;
            }
        }
        let mut p = Panel::with_models(r, [QUATTRO; 2]);
        load(&mut p);
        summary_only(&mut p, 0);
        assert_eq!(
            p.marks(track(&p, true).y),
            usize::from(modes == [true, true])
        );
    }
}

#[test]
fn smooth_crisp_auto_feedback_follows_the_modifier() {
    let (mut p, original) = paired(1, 0);
    p.show_tiles = true;
    let pos = track(&p, true);
    for modifiers in [egui::Modifiers::COMMAND, egui::Modifiers::NONE] {
        p.frame(vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::PointerMoved(pos),
        ]);
        assert_eq!(
            tile_outline(&p, 0).width,
            if modifiers.command { 1. } else { 3. }
        );
        assert_eq!(tile_outline(&p, 1).width, 3.);
    }
    assert_both(&p, &original);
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
            assert!(p.saved(0).is_none() && p.saved(1).is_none());
            point(&mut p, hi + dx * 4., None);
            want[1 - mono].detail.restoration.color_smooth_crisp = 1.;
            want[mono].detail.restoration.monochrome_smooth_crisp = Some(1.);
            assert_both(&p, &want);
            point(&mut p, hi, None);
            point(&mut p, hi, Some(false));
            assert_both(&p, &r);
            assert!(p.saved(0).is_none() && p.saved(1).is_none());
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
    for amount in [0.5_f32, 1., 2.] {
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
                let amount = amount.min(1.);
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
            let dx = (hi - h[0]) * 2.;
            point(&mut p, hi, Some(true));
            point(&mut p, hi + dx, None);
            r[mono].noise.banding.monochrome_amount = 3;
            r[1 - mono].noise.banding.color_amount = 4;
            assert_both(&p, &r);
            point(&mut p, hi + dx, Some(false));
            double_click(&mut p, hi, false);
            r[mono].noise.banding.monochrome_amount = 2;
            r[1 - mono].noise.banding.color_amount = 2;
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
fn mixed_sections_omit_participation_fractions() {
    let [a, b] = photos();
    let mut panel = Panel::with_models([a.clone(), b, a], [CLASSIC, MERRILL, QUATTRO]);
    load(&mut panel);
    assert!(panel.texts("1/2").is_empty());
    assert!(panel.texts("2/3").is_empty());
    assert!(panel.texts("1/3").is_empty());
}

#[test]
fn unsupported_detail_has_no_reset_action() {
    let mut panel = Panel::with_models(photos(), [CLASSIC; 2]);
    load(&mut panel);
    let y = panel.texts("Detail")[0].y;
    panel.click(egui::pos2(PANEL_SIZE.x - 65., y));
    assert!(panel.actions.is_empty());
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
        assert_eq!(slider.fields.len(), 2);
        for (i, field) in slider.fields.iter().enumerate() {
            assert_eq!(field.photo, path(i).to_string_lossy());
            assert_eq!(
                field.pointer,
                if modes[i] {
                    Restoration::MONOCHROME_SMOOTH_CRISP.id
                } else {
                    Restoration::COLOR_SMOOTH_CRISP.id
                }
            );
        }
        if modes[0] != modes[1] {
            let mut p = Panel::new(original);
            load(&mut p);
            let snapshot = crate::automation::snapshot().unwrap();
            let band = snapshot
                .controls
                .iter()
                .find(|c| c.label == "Banding noise")
                .unwrap();
            assert!(band.pointer.is_none());
            assert_eq!(band.fields.len(), 2);
            for (i, field) in band.fields.iter().enumerate() {
                use foveonic::render::MerrillBandingControls;
                assert_eq!(field.photo, path(i).to_string_lossy());
                assert_eq!(
                    field.pointer,
                    if modes[i] {
                        MerrillBandingControls::MONOCHROME_AMOUNT.id
                    } else {
                        MerrillBandingControls::COLOR_AMOUNT.id
                    }
                );
            }
        }
    }
}

#[test]
fn merrill_detail_edits_both_modes_but_shadow_neutralization_only_edits_color() {
    use foveonic::{noise::TextureControls, render::ShadowNeutralizeControls};
    crate::automation::enable();
    for mono in 0..2 {
        for focus in 0..2 {
            let color = 1 - mono;
            let mut recipes = photos();
            recipes[mono].rendering = Rendering::Monochrome;
            recipes[mono].detail.restoration.texture.fine = 0.5;
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            load(&mut p);
            p.click(p.texts("Neutral Range")[0]);
            p.frame(vec![]);
            let mut enter = |field: &str, participants: &[usize], text: &str| {
                let snapshot = crate::automation::snapshot().unwrap();
                let row = snapshot
                    .controls
                    .iter()
                    .find(|c| c.pointer.as_deref() == Some(field))
                    .unwrap();
                assert_eq!(row.fields.len(), participants.len());
                for (target, &i) in row.fields.iter().zip(participants) {
                    assert_eq!(target.photo, path(i).to_string_lossy());
                }
                let [x, y, right, bottom] = row.readout;
                p.click(egui::pos2((x + right) / 2., (y + bottom) / 2.));
                p.frame(vec![egui::Event::Text(text.into())]);
                p.frame(vec![entry_key(egui::Key::Enter)]);
                p.frame(vec![]);
            };
            enter(ShadowNeutralizeControls::SHADOW_EV.id, &[color], "-6");
            enter(TextureControls::FINE.id, &[0, 1], "1.5");
            enter(TextureControls::COARSE_SIZE.id, &[0, 1], "0.75");
            recipes[color].noise.neutralize_shadows.shadow_ev = -6.;
            for photo in &mut recipes {
                photo.detail.restoration.texture.fine = 1.5;
                photo.detail.restoration.texture.coarse_size = 0.75;
            }
            assert_both(&p, &recipes);
        }
    }
}

#[test]
fn sharpening_menu_follows_the_participants_across_families_and_focus() {
    use foveonic::render::{PhotographicMethod, Sharpening};
    crate::automation::enable();
    for focus in 0..2 {
        for universal in 0..2 {
            let mut recipes = photos();
            recipes[universal].detail.sharpening.method = PhotographicMethod::Universal;
            recipes[universal].detail.sharpening.camera_amount = Some(2.);
            recipes[1 - universal].detail.sharpening.camera_amount = Some(1.);
            let mut p = Panel::with_models(recipes.clone(), [MERRILL, QUATTRO]);
            p.focus = focus;
            p.frame(vec![]);
            let method = Sharpening::METHOD.id;
            open_mixed(&mut p, method, &["Camera", "Universal"]);
            p.click(choice_center(&observed_choice("menu", method, "Camera")));
            assert_eq!(p.batches, vec![vec![path(universal)]]);
            recipes[universal].detail.sharpening.method = PhotographicMethod::Reference;
            assert_both(&p, &recipes);
        }
    }
}

fn observed_row(pointer: &str) -> crate::automation::Control {
    crate::automation::snapshot()
        .unwrap()
        .controls
        .into_iter()
        .find(|row| row.pointer.as_deref() == Some(pointer))
        .unwrap_or_else(|| panic!("missing {pointer}"))
}

fn pending_sharpening() -> (Panel, egui::Pos2) {
    crate::automation::enable();
    let mut recipes = photos();
    recipes[0].detail.sharpening.camera_amount = None;
    recipes[1].detail.sharpening.camera_amount = Some(1.);
    let mut p = Panel::new(recipes);
    p.show_tiles = true;
    let photo = p.runtime.photos.get_mut(&path(0)).unwrap();
    photo.defaults = None;
    photo.metadata = None;
    p.frame(vec![]);
    let [x, y, right, bottom] =
        observed_row(foveonic::render::Sharpening::CAMERA_AMOUNT.id).readout;
    (p, egui::pos2((x + right) / 2., (y + bottom) / 2.))
}

#[test]
fn pending_sharpening_box_shows_participation_and_allows_reset_but_waits_to_scrub() {
    let (mut p, pos) = pending_sharpening();
    point(&mut p, pos, None);
    assert_eq!(tile_outline(&p, 0).width, 3.);
    assert_eq!(tile_outline(&p, 1).width, 3.);
    assert_eq!(tile_caption(&p, 1), "1.00");
    point(&mut p, pos, Some(true));
    point(&mut p, pos + egui::vec2(18., 0.), None);
    point(&mut p, pos + egui::vec2(18., 0.), Some(false));
    assert!(p.batches.is_empty());
    double_click(&mut p, pos, false);
    assert_eq!(p.batches, vec![vec![path(0), path(1)]]);
    assert_eq!(p.settings(1).detail.sharpening.camera_amount, None);
}

#[test]
fn pressing_the_pending_sharpening_track_discards_its_draft() {
    let (mut p, pos) = pending_sharpening();
    let track = p.sharpening_tracks()[0];
    p.click(pos);
    p.frame(vec![egui::Event::Text("2".into())]);
    p.click(track);
    p.frame(vec![entry_key(egui::Key::Enter)]);
    assert!(p.batches.is_empty());
    assert_eq!(p.settings(0).detail.sharpening.camera_amount, None);
    assert_eq!(p.settings(1).detail.sharpening.camera_amount, Some(1.));
}

#[test]
fn pending_sharpening_box_accepts_an_absolute_amount() {
    let (mut p, pos) = pending_sharpening();
    p.click(pos);
    p.frame(vec![egui::Event::Text("2".into())]);
    p.frame(vec![entry_key(egui::Key::Enter)]);
    for index in 0..2 {
        assert_eq!(p.settings(index).detail.sharpening.camera_amount, Some(2.));
    }
}

#[test]
fn an_invalid_sharpening_entry_keeps_auto_in_one_edit() {
    crate::automation::enable();
    let mut recipes = photos();
    for photo in &mut recipes {
        photo.detail.sharpening.camera_amount = None;
    }
    let mut p = Panel::new(recipes.clone());
    let [x, y, right, bottom] =
        observed_row(foveonic::render::Sharpening::CAMERA_AMOUNT.id).readout;
    p.click(egui::pos2((x + right) / 2., (y + bottom) / 2.));
    p.frame(vec![egui::Event::Text("5".into())]);
    p.frame(vec![entry_key(egui::Key::Enter)]);
    assert_eq!(p.kept.len(), 2);
    for (i, recipe) in recipes.iter().enumerate() {
        assert_eq!(p.settings(i).detail.sharpening, recipe.detail.sharpening);
        assert!(p.saved(i).is_none());
    }
    assert_eq!(p.batches, vec![vec![path(0), path(1)]]);
}

#[test]
fn mixed_noise_dropdowns_have_no_checkmark_and_only_change_the_photos_that_differ() {
    use foveonic::render::{MerrillBandingMethod, MerrillNoiseMethod, MerrillSpeckleMethod};
    crate::automation::enable();
    for focus in 0..2 {
        for other in 0..2 {
            let mut recipes = photos();
            let a = &mut recipes[other].noise;
            a.method = MerrillNoiseMethod::MultiscaleRows;
            a.banding.method = MerrillBandingMethod::Directional;
            a.speckles.method = MerrillSpeckleMethod::Compact;
            a.speckles.size = 7;
            let b = &mut recipes[1 - other].noise;
            b.method = MerrillNoiseMethod::Reference;
            b.banding.method = MerrillBandingMethod::Reference;
            b.speckles.method = MerrillSpeckleMethod::Reference;
            b.speckles.size = 3;
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            load(&mut p);
            for (field, options) in [
                (
                    "/noise/method",
                    &["Multiscale: Rows", "Camera", "Multiscale: Rows + Columns"][..],
                ),
                ("/noise/banding/method", &["Directional", "Camera"][..]),
                ("/noise/speckles/method", &["Compact", "Camera"][..]),
                ("/noise/speckles/size", &["7", "3", "5"][..]),
            ] {
                open_mixed(&mut p, field, options);
                p.click(choice_center(&observed_choice("menu", field, options[0])));
                assert_eq!(p.batches, vec![vec![path(1 - other)]]);
                p.frame(vec![]);
            }
            recipes[1 - other].noise = recipes[other].noise;
            assert_both(&p, &recipes);
        }
    }
}

#[test]
fn speckle_threshold_limits_follow_each_photos_method() {
    use foveonic::render::MerrillSpeckleMethod;
    for compact in 0..2 {
        for focus in 0..2 {
            let mut recipes = photos();
            recipes[compact].noise.speckles.method = MerrillSpeckleMethod::Compact;
            recipes[compact].noise.speckles.threshold = 2.;
            recipes[1 - compact].noise.speckles.method = MerrillSpeckleMethod::Reference;
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            load(&mut p);
            let start = p.texts("Speckles")[0].y;
            let end = p.texts("Banding")[0].y;
            let y = p
                .texts("Threshold")
                .into_iter()
                .find(|pt| (start..end).contains(&pt.y))
                .unwrap()
                .y;
            let pos = p
                .texts("Multi")
                .into_iter()
                .find(|pt| (pt.y - y).abs() < 2.)
                .unwrap();
            p.click(pos);
            p.frame(vec![egui::Event::Text("0.1".into())]);
            p.frame(vec![entry_key(egui::Key::Enter)]);
            recipes[compact].noise.speckles.threshold = 0.2;
            recipes[1 - compact].noise.speckles.threshold = 0.1;
            assert_both(&p, &recipes);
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
fn a_band_size_draft_changes_the_other_tracks_limits_before_the_press_in_either_order() {
    for (entry, text, press_x, expected) in [
        (1, "45", PANEL_SIZE.x - 115., [43, 45]),
        (0, "95", 160., [95, 97]),
    ] {
        let mut recipes = photos();
        for recipe in &mut recipes {
            recipe.noise.banding.method = foveonic::render::MerrillBandingMethod::Directional;
        }
        let mut p = Panel::new(recipes.clone());
        load(&mut p);
        let horizontal = p.texts("Horizontal bands")[0];
        p.click(horizontal);
        p.frame(vec![]);
        let sizes: Vec<_> = p
            .texts("Size")
            .into_iter()
            .filter(|t| t.y > horizontal.y)
            .collect();
        let value = recipes[0].noise.banding.rows.bands[entry].size;
        p.click(
            p.texts(&value.to_string())
                .into_iter()
                .find(|t| (t.y - sizes[entry].y).abs() < 2.)
                .unwrap(),
        );
        p.frame(vec![egui::Event::Text(text.into())]);
        p.click(egui::pos2(press_x, sizes[1 - entry].y));
        for recipe in &mut recipes {
            for (band, size) in recipe.noise.banding.rows.bands.iter_mut().zip(expected) {
                band.size = size;
            }
        }
        assert_both(&p, &recipes);
    }
}

#[test]
fn adjacent_bands_leave_a_visible_handle_when_only_one_size_is_valid() {
    let mut recipes = photos();
    for recipe in &mut recipes {
        let banding = &mut recipe.noise.banding;
        banding.method = foveonic::render::MerrillBandingMethod::Directional;
        banding.rows.bands[0].size = 3;
        banding.rows.bands[1].size = 5;
    }
    let mut panel = Panel::new(recipes.clone());
    load(&mut panel);
    let horizontal = panel.texts("Horizontal bands")[0];
    panel.click(horizontal);
    panel.frame(vec![]);
    let y = panel
        .texts("Size")
        .into_iter()
        .find(|pt| pt.y > horizontal.y)
        .unwrap()
        .y;
    let grips = handles(&panel, y);
    assert_eq!(grips.len(), 1);
    assert!(grips[0].x.is_finite());
    panel.click(egui::pos2(PANEL_SIZE.x - 150., y));
    assert_both(&panel, &recipes);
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
        panel.frame(vec![]);
        let readout = panel
            .texts("27")
            .into_iter()
            .find(|pt| (pt.y - size.y).abs() < 2.)
            .unwrap();
        panel.click(readout);
        panel.frame(vec![egui::Event::Text("45".into())]);
        panel.frame(vec![entry_key(egui::Key::Enter)]);
        expected[portrait].noise.banding.rows.bands[0].size = 37;
        expected[landscape].noise.banding.columns.bands[0].size = 45;
        assert_both(&panel, &expected);
    }
}

#[test]
fn unavailable_sections_keep_their_disabled_headings() {
    for (model, available) in [(MERRILL, true), ("SIGMA dp2 Quattro", false)] {
        let mut panel = Panel::with_models(photos(), [model; 2]);
        panel.frame(vec![]);
        for label in ["Sharpening", "Highlight Recovery"] {
            assert_eq!(panel.texts(label).len(), 1);
            let grip = egui::pos2(PANEL_SIZE.x - 18., panel.texts(label)[0].y);
            point(&mut panel, grip, None);
            assert_eq!(
                panel.output.platform_output.cursor_icon == egui::CursorIcon::Grab,
                available,
                "{model} {label}"
            );
        }
    }
}

#[test]
fn noise_hover_highlights_only_enabled_photos() {
    let mut recipes = photos();
    recipes[1].noise.enabled = false;
    let mut panel = Panel::new(recipes);
    load(&mut panel);
    panel.show_tiles = true;
    let row = panel.texts("Chroma")[0];
    point(&mut panel, egui::pos2(240., row.y), None);
    assert_eq!(tile_outline(&panel, 0).width, 3.);
    assert_eq!(tile_outline(&panel, 1).width, 1.);
    assert_eq!(tile_caption(&panel, 1), "b");
    point(&mut panel, egui::pos2(1., 1.), None);
    assert_eq!(tile_outline(&panel, 0), tile_outline(&panel, 1));
    assert_eq!(tile_outline(&panel, 1).width, 3.);
    panel.runtime.editing_paths = vec![path(0)];
    panel.frame(vec![]);
    let y = panel.texts("Chroma")[0].y;
    point(&mut panel, egui::pos2(240., y), None);
    assert_eq!(
        tile_outline(&panel, 1),
        egui::Stroke::new(1., egui::Color32::WHITE)
    );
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
        summary_only(&mut panel, 1);
        let y = panel.texts("Noise")[0].y;
        panel.click(egui::pos2(PANEL_SIZE.x - 42., y));
        panel.frame(vec![]);
        assert_eq!(panel.texts("Calibrate noise…").len(), 1, "focus {focus}");
        assert_eq!(panel.texts("Merrill rows").len(), 1, "focus {focus}");
        panel.click(panel.texts("Merrill rows")[0]);
        let Some(crate::editor::Action::Apply {
            scope,
            entries,
            paths,
        }) = panel.actions.pop()
        else {
            panic!("expected a preset")
        };
        panel.runtime.edit(
            &paths,
            &Change::Apply {
                entries,
                within: Some(scope),
            },
            &|p| panel.records.get(p).map(|m| &m.record),
            &mut panel.sidecars,
        );
        assert!(panel.saved(0).is_none());
        assert_eq!(
            panel.saved(1).unwrap().noise.method,
            foveonic::render::MerrillNoiseMethod::MultiscaleRows
        );
    }
}

#[test]
fn classic_speckles_mark_their_own_targets_when_noise_is_bypassed() {
    let mut recipes = photos();
    recipes[0].noise.enabled = false;
    let mut panel = Panel::with_models(recipes.clone(), [CLASSIC, QUATTRO]);
    load(&mut panel);
    let speckles = panel.texts("Speckles")[0];
    panel.show_tiles = true;
    point(&mut panel, speckles, None);
    assert_eq!(tile_outline(&panel, 0).width, 3.);
    assert_eq!(tile_outline(&panel, 1).width, 1.);

    let mut panel = Panel::with_models(recipes, [CLASSIC, MERRILL]);
    load(&mut panel);
    panel.show_tiles = true;
    let speckles = panel.texts("Speckles")[0];
    point(&mut panel, speckles, None);
    assert_eq!(tile_outline(&panel, 0).width, 3.);
    assert_eq!(tile_outline(&panel, 1).width, 3.);
}

fn summary_only(panel: &mut Panel, index: usize) {
    panel.runtime.without_metadata(&path(index));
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
                p.show_tiles = true;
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
                for i in 0..2 {
                    assert_eq!(
                        tile_outline(&p, i).width,
                        if Some(i) == bypassed { 1. } else { 3. }
                    );
                }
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
            p.show_tiles = true;
            let contrast = p.texts("Contrast")[0].y;
            for (heading, i) in [("Camera", camera), ("Universal", universal)] {
                let y = p
                    .texts(heading)
                    .into_iter()
                    .find(|pos| pos.y > contrast)
                    .unwrap()
                    .y;
                for label in ["Shadows", "Highlights"] {
                    let row = p.texts(label).into_iter().find(|pos| pos.y > y).unwrap();
                    let pos = egui::pos2(260., row.y);
                    point(&mut p, pos, None);
                    assert_eq!(tile_outline(&p, i).width, 3.);
                    assert_eq!(tile_outline(&p, 1 - i).width, 1.);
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
    p.frame(vec![entry_key(egui::Key::Escape)]);
    point(&mut p, pos, Some(false));
    for (index, recipe) in starts.iter().enumerate() {
        assert!(p.settings(index) == *recipe);
        assert!(p.saved(index) == Some(recipe));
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

fn observed_choice(kind: &str, field: &str, label: &str) -> crate::automation::Choice {
    crate::automation::snapshot()
        .unwrap()
        .choices
        .into_iter()
        .find(|c| c.kind == kind && c.pointer.as_deref() == Some(field) && c.label == label)
        .unwrap_or_else(|| panic!("missing {kind} {field} {label}"))
}

fn choice_center(row: &crate::automation::Choice) -> egui::Pos2 {
    let [x, y, right, bottom] = row.rect;
    egui::pos2((x + right) / 2., (y + bottom) / 2.)
}

fn open_mixed(p: &mut Panel, field: &str, options: &[&str]) {
    let row = observed_choice("dropdown", field, "");
    assert!(row.text.iter().any(|t| t.value == "Multi"));
    p.click(choice_center(&row));
    p.frame(vec![]);
    for label in options {
        assert_eq!(
            observed_choice("menu", field, label).checked,
            Some(false),
            "{label}"
        );
    }
}

#[test]
fn mixed_tone_choices_show_no_selection_and_only_write_changed_photos() {
    use foveonic::render::{
        BaseResponse,
        PhotographicMethod::{Reference, Universal},
    };
    crate::automation::enable();
    let method = "/photographic/tone_method";
    let adaptive = "/photographic/base_response";
    for focus in 0..2 {
        for universal in 0..2 {
            let mut recipes = photos();
            recipes[universal].photographic.tone_method = Universal;
            recipes[1 - universal].photographic.tone_method = Reference;
            recipes[universal].photographic.base_response = BaseResponse::Natural;
            recipes[1 - universal].photographic.base_response = BaseResponse::Strong;
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            load(&mut p);
            let row = observed_choice("dropdown", adaptive, "");
            assert!(row.text.iter().any(|t| t.value == "Natural"));
            open_mixed(&mut p, method, &["Camera", "Universal"]);
            let pos = choice_center(&observed_choice("menu", method, "Universal"));
            p.show_tiles = true;
            point(&mut p, pos, None);
            for (i, recipe) in recipes.iter().enumerate() {
                let x = 60. + 120. * i as f32;
                let label = recipe.photographic.tone_method.label();
                assert!(p
                    .texts(label)
                    .iter()
                    .any(|pt| (pt.x - x).abs() < 1. && pt.y < 112.));
            }
            assert_both(&p, &recipes);
            assert!(p.batches.is_empty());
            p.click(pos);
            assert!(!p
                .texts("Camera")
                .iter()
                .any(|pt| pt.y < 112. && pt.x < 220.));
            recipes[1 - universal].photographic.tone_method = Universal;
            assert_both(&p, &recipes);
            assert_eq!(p.batches, vec![vec![path(1 - universal)]]);
            p.frame(vec![]);
            open_mixed(&mut p, adaptive, &["Disabled", "Natural", "Strong"]);
            p.click(choice_center(&observed_choice("menu", adaptive, "Strong")));
            recipes[universal].photographic.base_response = BaseResponse::Strong;
            assert_both(&p, &recipes);
            assert_eq!(p.batches, vec![vec![path(universal)]]);
        }
    }
}

#[test]
fn auto_source_uses_the_tone_group_for_marks_and_writes() {
    use foveonic::render::AutoExposureCompensation::{Bracket, Dial};
    crate::automation::enable();
    for enabled in [[true, true], [false, true], [true, false], [false, false]] {
        for focus in 0..2 {
            let mut recipes = photos();
            for (r, on) in recipes.iter_mut().zip(enabled) {
                r.tone_enabled = on;
            }
            recipes[0].exposure_auto_compensation = Bracket;
            recipes[1].exposure_auto_compensation = if enabled.contains(&true) {
                Dial
            } else {
                Bracket
            };
            recipes[0].exposure_auto = true;
            recipes[1].exposure_auto = false;
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            load(&mut p);
            open_source(&mut p);
            let source = |label| observed_choice("menu", "/exposure_auto_compensation", label);
            for label in ["Bracket", "Dial", "Both"] {
                let choice = source(label);
                assert_eq!(choice.enabled, enabled.contains(&true));
                let selected = match enabled {
                    [true, true] => false,
                    [false, true] => label == "Dial",
                    _ => label == "Bracket",
                };
                assert_eq!(choice.checked, Some(selected));
            }
            p.click(choice_center(&source("Dial")));
            if enabled[0] {
                recipes[0].exposure_auto_compensation = Dial;
                assert_eq!(p.batches, vec![vec![path(0)]]);
            } else {
                assert!(p.batches.is_empty());
            }
            assert_both(&p, &recipes);
        }
    }
}

#[test]
fn tone_switch_observation_distinguishes_mixed_on_and_off() {
    crate::automation::enable();
    let mut recipes = photos();
    recipes[0].tone_enabled = false;
    let mut p = Panel::new(recipes);
    load(&mut p);
    let state = || {
        crate::automation::snapshot()
            .unwrap()
            .choices
            .into_iter()
            .find(|c| c.kind == "checkbox" && c.label == "Tone")
            .unwrap()
            .checked
    };
    assert_eq!(state(), None);
    for on in [true, false] {
        p.click(p.texts("Tone")[0]);
        p.frame(vec![]);
        assert_eq!(state(), Some(on));
        for i in 0..2 {
            assert_eq!(p.settings(i).tone_enabled, on);
        }
    }
}

fn open_source(panel: &mut Panel) {
    panel.click(egui::pos2(PANEL_SIZE.x - 42., panel.texts("Tone")[0].y));
    panel.frame(vec![]);
}

#[test]
fn tone_source_can_be_chosen_before_calibration() {
    crate::automation::enable();
    let mut p = Panel::new(photos());
    load(&mut p);
    summary_only(&mut p, 0);
    open_source(&mut p);
    let source = observed_choice("menu", "/exposure_auto_compensation", "Dial");
    p.click(choice_center(&source));
    for i in 0..2 {
        assert_eq!(
            p.settings(i).exposure_auto_compensation,
            foveonic::render::AutoExposureCompensation::Dial
        );
    }
}

#[test]
fn open_tone_menu_does_not_follow_selection_changes() {
    crate::automation::enable();
    let mut p = Panel::new(photos());
    load(&mut p);
    open_source(&mut p);
    observed_choice("menu", "/exposure_auto_compensation", "Dial");
    p.runtime.editing_paths.remove(1);
    p.frame(vec![]);
    assert!(!crate::automation::snapshot()
        .unwrap()
        .choices
        .iter()
        .any(|c| c.kind == "menu" && c.label == "Dial"));
}

#[test]
fn auto_source_edits_readable_photos_with_either_focus() {
    use foveonic::render::AutoExposureCompensation::Dial;
    crate::automation::enable();
    for focus in 0..2 {
        let mut recipes = photos();
        let mut p = Panel::new(recipes.clone());
        p.focus = focus;
        p.records.remove(&path(1));
        summary_only(&mut p, 1);
        p.frame(vec![]);
        open_source(&mut p);
        let source = observed_choice("menu", "/exposure_auto_compensation", "Dial");
        p.click(choice_center(&source));
        recipes[0].exposure_auto_compensation = Dial;
        assert_both(&p, &recipes);
        assert_eq!(p.batches, vec![vec![path(0)]]);
    }
}

const WB: &str = "/white_balance";

fn menu_options(field: &str) -> Vec<String> {
    crate::automation::snapshot()
        .unwrap()
        .choices
        .into_iter()
        .filter(|item| item.pointer.as_deref() == Some(field) && item.kind == "menu")
        .map(|item| item.label)
        .collect()
}

fn open_dropdown(p: &mut Panel, field: &str, label: &str) {
    let mode = observed_choice("dropdown", field, "");
    assert!(
        mode.text.iter().any(|t| t.value == label),
        "{field} expected {label}, got {:?}",
        mode.text
    );
    p.click(choice_center(&mode));
    p.frame(vec![]);
}

#[test]
fn choosing_the_current_anchor_replaces_only_the_picked_neutral() {
    crate::automation::enable();
    for picked in 0..2 {
        for focus in 0..2 {
            let mut recipes = photos();
            recipes[0].white_balance_bias.warmth = 0.3;
            recipes[1].white_balance_bias.tint = -0.2;
            recipes[picked].white_balance_bias.neutral = Some([1.1, 1., 0.7]);
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            load(&mut p);
            open_mixed(&mut p, WB, &["As Shot", "Sunlight", "Shade"]);
            p.click(choice_center(&observed_choice("menu", WB, "Sunlight")));
            recipes[picked].white_balance_bias.neutral = None;
            assert_both(&p, &recipes);
            assert_eq!(p.batches, vec![vec![path(picked)]]);
        }
    }
}

#[test]
fn picked_balances_and_camera_custom_have_distinct_identities() {
    crate::automation::enable();
    let mut recipes = photos();
    recipes[1].white_balance = "Shade".into();
    for s in &mut recipes {
        s.white_balance_bias.neutral = Some([1.1, 1., 0.7]);
    }
    let mut p = Panel::new(recipes.clone());
    for m in p.records.values_mut() {
        Arc::make_mut(m)
            .record
            .offers
            .white_balances
            .push("Custom".into());
    }
    load(&mut p);
    open_dropdown(&mut p, WB, "Custom");
    for label in ["As Shot", "Sunlight", "Shade", "Custom (camera)"] {
        assert_eq!(observed_choice("menu", WB, label).checked, Some(false));
    }
    p.click(choice_center(&observed_choice(
        "menu",
        WB,
        "Custom (camera)",
    )));
    for r in &mut recipes {
        r.white_balance = "Custom".into();
        r.white_balance_bias.neutral = None;
    }
    assert_both(&p, &recipes);
    p.frame(vec![]);
    open_dropdown(&mut p, WB, "Custom (camera)");
    assert_eq!(
        observed_choice("menu", WB, "Custom (camera)").checked,
        Some(true)
    );
}

#[test]
fn camera_options_are_stable_and_only_supporters_take_the_choice() {
    crate::automation::enable();
    for other_model in [CLASSIC, "SIGMA DP1 Merrill"] {
        for focus in 0..2 {
            for first in 0..2 {
                let mut recipes = photos();
                let mut models = [MERRILL; 2];
                models[1 - first] = other_model;
                let mut p = Panel::with_models(recipes.clone(), models);
                p.focus = focus;
                let offers = &mut Arc::make_mut(p.records.get_mut(&path(1 - first)).unwrap())
                    .record
                    .offers;
                offers.white_balances = vec!["Sunlight".into(), "Overcast".into()];
                load(&mut p);
                p.show_tiles = true;
                open_dropdown(&mut p, WB, "Sunlight");
                assert_eq!(
                    menu_options(WB),
                    ["As Shot", "Sunlight", "Overcast", "Shade"]
                );
                assert_eq!(p.texts("Merrill").len(), 1);
                if other_model == CLASSIC {
                    assert!(!p.texts("Classic").is_empty());
                    p.click(p.texts("Merrill")[0]);
                    assert!(p.batches.is_empty());
                    p.frame(vec![]);
                    assert_both(&p, &recipes);
                }
                let shade = choice_center(&observed_choice("menu", WB, "Shade"));
                point(&mut p, shade, None);
                let blue = tile_outline(&p, first);
                assert_eq!(blue.width, 3.);
                assert_eq!(
                    tile_outline(&p, 1 - first),
                    egui::Stroke::new(1., blue.color)
                );
                assert_eq!(tile_caption(&p, first), "Sunlight");
                assert_eq!(
                    tile_caption(&p, 1 - first),
                    if first == 0 { "b" } else { "a" }
                );
                point(&mut p, shade, Some(true));
                assert_eq!(tile_outline(&p, 1 - first).width, 1.);
                point(&mut p, shade, Some(false));
                assert_eq!(tile_outline(&p, 1 - first), blue);
                recipes[first].white_balance = "Shade".into();
                assert_both(&p, &recipes);
                assert_eq!(p.batches, vec![vec![path(first)]]);
                p.frame(vec![]);
                open_dropdown(&mut p, WB, "Multi");
                let shared = choice_center(&observed_choice("menu", WB, "Sunlight"));
                point(&mut p, shared, None);
                assert_eq!(tile_outline(&p, 0), blue);
                assert_eq!(tile_outline(&p, 1), blue);
                assert_eq!(tile_caption(&p, first), "Shade");
                assert_eq!(tile_caption(&p, 1 - first), "Sunlight");
                p.click(shared);
                recipes[first].white_balance = "Sunlight".into();
                assert_both(&p, &recipes);
                assert_eq!(p.batches, vec![vec![path(first)]]);
            }
        }
    }
}

#[test]
fn mode_and_offsets_each_follow_their_own_rendering_participants() {
    crate::automation::enable();
    for model in [CLASSIC, MERRILL, QUATTRO] {
        for focus in 0..2 {
            let mut recipes = photos();
            recipes[1].rendering = Rendering::Monochrome;
            recipes[1].white_balance_bias.warmth = 0.25;
            recipes[1].white_balance_bias.tint = -0.35;
            let mut p = Panel::with_models(recipes.clone(), [MERRILL, model]);
            p.focus = focus;
            load(&mut p);
            open_dropdown(&mut p, WB, "Sunlight");
            p.click(choice_center(&observed_choice("menu", WB, "Shade")));
            recipes[0].white_balance = "Shade".into();
            if model == MERRILL {
                recipes[1].white_balance = "Shade".into();
            }
            assert_both(&p, &recipes);
            p.frame(vec![]);
            for label in ["Warmth", "Tint"] {
                let y = p.texts(label)[0].y;
                p.click(egui::pos2(230., y));
                let bias = p.settings(0).white_balance_bias;
                if label == "Warmth" {
                    assert_ne!(bias.warmth, 0.);
                    recipes[0].white_balance_bias.warmth = bias.warmth;
                } else {
                    assert_ne!(bias.tint, 0.);
                    recipes[0].white_balance_bias.tint = bias.tint;
                }
                assert_both(&p, &recipes);
                p.frame(vec![]);
            }
        }
    }
}

#[test]
fn as_shot_is_shared_and_disagreeing_camera_order_is_stable() {
    crate::automation::enable();
    for reverse in [None, Some(0), Some(1)] {
        let mut recipes = photos();
        for r in &mut recipes {
            r.white_balance.clear();
        }
        let mut p = Panel::new(recipes.clone());
        for i in 0..2 {
            let record = &mut Arc::make_mut(p.records.get_mut(&path(i)).unwrap()).record;
            record.choices.white_balance.value = Ok(["Sunlight", "Shade"][i].into());
            if reverse == Some(i) {
                record.offers.white_balances.reverse();
            }
        }
        load(&mut p);
        open_dropdown(&mut p, WB, "As Shot");
        let options = menu_options(WB);
        if reverse.is_some() {
            assert_eq!(options, ["As Shot", "Shade", "Sunlight"]);
        } else {
            assert_eq!(options, ["As Shot", "Sunlight", "Shade"]);
        }
        let as_shot = observed_choice("menu", WB, "As Shot");
        assert_eq!(as_shot.checked, Some(true));
        p.click(choice_center(&as_shot));
        assert!(p.batches.is_empty());
        assert_both(&p, &recipes);
    }
}

#[test]
fn vivid_is_one_choice_across_cameras_and_keeps_each_calibration_key() {
    crate::automation::enable();
    let id = "/color_mode";
    for focus in 0..3 {
        let [a, b] = photos();
        let mut p = Panel::with_models([a.clone(), b, a], [CLASSIC, MERRILL, QUATTRO]);
        p.focus = focus;
        let keys = ["Vivid ", "Vivid", "Vivid"];
        for (i, key) in keys.iter().enumerate() {
            let record = &mut Arc::make_mut(p.records.get_mut(&path(i)).unwrap()).record;
            record.offers.color_modes = vec!["Standard".into(), (*key).into()];
        }
        load(&mut p);
        open_dropdown(&mut p, id, "Standard");
        assert_eq!(menu_options(id), ["As Shot", "Standard", "Vivid"]);
        p.click(choice_center(&observed_choice("menu", id, "Vivid")));
        for (i, key) in keys.iter().enumerate() {
            assert_eq!(p.settings(i).color_mode, *key);
        }
        p.frame(vec![]);
        open_dropdown(&mut p, id, "Vivid");
        let vivid = observed_choice("menu", id, "Vivid");
        assert_eq!(vivid.checked, Some(true));
        p.click(choice_center(&vivid));
        assert!(p.batches.is_empty());
    }
}

#[test]
fn color_mode_uses_the_same_camera_union_and_ignores_inactive_modes() {
    crate::automation::enable();
    for focus in 0..2 {
        for mono in [true, false] {
            let mut recipes = photos();
            if mono {
                recipes[0].rendering = Rendering::Monochrome;
            }
            let mut p = Panel::with_models(recipes.clone(), [MERRILL, CLASSIC]);
            p.focus = focus;
            let record = &mut Arc::make_mut(p.records.get_mut(&path(1)).unwrap()).record;
            record.offers.color_modes = vec!["Standard".into(), "Landscape".into()];
            load(&mut p);
            open_dropdown(&mut p, "/color_mode", "Standard");
            p.click(choice_center(&observed_choice(
                "menu",
                "/color_mode",
                "Landscape",
            )));
            recipes[1].color_mode = "Landscape".into();
            assert_both(&p, &recipes);
            assert_eq!(p.batches, vec![vec![path(1)]]);
        }
    }
}

#[test]
fn reselecting_a_partial_camera_option_keeps_the_picker_armed() {
    use crate::editor::white_balance;
    crate::automation::enable();
    let [mut a, b] = photos();
    a.white_balance = "Shade".into();
    let mut mono = b.clone();
    mono.rendering = Rendering::Monochrome;
    let recipes = [a, b, mono];
    let mut p = Panel::with_models(recipes.clone(), [MERRILL, MERRILL, CLASSIC]);
    Arc::make_mut(p.records.get_mut(&path(1)).unwrap())
        .record
        .offers
        .white_balances = vec!["Sunlight".into()];
    load(&mut p);
    white_balance::toggle(&p.ctx);
    open_dropdown(&mut p, WB, "Multi");
    p.click(choice_center(&observed_choice("menu", WB, "Shade")));
    assert!(white_balance::active(&p.ctx));
    assert!(p.batches.is_empty());
    for (i, recipe) in recipes.into_iter().enumerate() {
        assert_eq!(p.settings(i), recipe);
    }
}

#[test]
fn camera_preset_and_sampler_need_different_inputs() {
    crate::automation::enable();
    let picker_enabled = || {
        crate::automation::snapshot()
            .unwrap()
            .buttons
            .into_iter()
            .find(|b| b.label == "Pick white balance")
            .unwrap()
            .enabled
    };
    for focus in 0..2 {
        for unreadable in [true, false] {
            let mut p = Panel::new(photos());
            p.focus = focus;
            load(&mut p);
            assert!(picker_enabled());
            if unreadable {
                p.records.remove(&path(1));
            }
            summary_only(&mut p, 1);
            assert!(!picker_enabled());
            open_dropdown(&mut p, WB, "Sunlight");
            let shade = observed_choice("menu", WB, "Shade");
            p.click(choice_center(&shade));
            assert_eq!(p.settings(0).white_balance, "Shade");
            assert_eq!(
                p.settings(1).white_balance,
                if unreadable { "Sunlight" } else { "Shade" }
            );
        }
    }
}

#[test]
fn camera_with_only_as_shot_can_still_clear_a_picked_neutral() {
    crate::automation::enable();
    let mut recipes = photos();
    for r in &mut recipes {
        r.white_balance.clear();
        r.white_balance_bias.neutral = Some([1.1, 1., 0.7]);
        r.white_balance_bias.warmth = 0.2;
    }
    let mut p = Panel::new(recipes.clone());
    for m in p.records.values_mut() {
        Arc::make_mut(m).record.offers.white_balances.clear();
    }
    load(&mut p);
    open_dropdown(&mut p, WB, "Custom");
    p.click(choice_center(&observed_choice("menu", WB, "As Shot")));
    for r in &mut recipes {
        r.white_balance_bias.neutral = None;
    }
    assert_both(&p, &recipes);
}

#[test]
fn a_mode_shared_by_two_of_three_families_has_one_heading_and_one_action() {
    crate::automation::enable();
    for models in [[MERRILL, CLASSIC, QUATTRO], [QUATTRO, CLASSIC, MERRILL]] {
        let [a, b] = photos();
        let mut recipes = [a.clone(), b, a];
        let mut p = Panel::with_models(recipes.clone(), models);
        for i in [0, 2] {
            Arc::make_mut(p.records.get_mut(&path(i)).unwrap())
                .record
                .offers
                .color_modes
                .push("FCBlue".into());
        }
        load(&mut p);
        open_dropdown(&mut p, "/color_mode", "Standard");
        let heading = p.texts("Merrill + Quattro");
        assert_eq!(heading.len(), 1);
        let row = observed_choice("menu", "/color_mode", "FCBlue");
        assert!(p.texts("Standard").iter().any(|pos| pos.y < heading[0].y));
        assert!(choice_center(&row).y > heading[0].y);
        assert_eq!(
            menu_options("/color_mode")
                .iter()
                .filter(|s| *s == "FCBlue")
                .count(),
            1
        );
        p.click(choice_center(&row));
        for i in [0, 2] {
            recipes[i].color_mode = "FCBlue".into();
        }
        for (i, r) in recipes.into_iter().enumerate() {
            assert_eq!(p.settings(i), r);
        }
    }
}

#[test]
fn method_label_and_menu_emphasize_the_same_photos() {
    let mut p = Panel::with_models(photos(), [CLASSIC, MERRILL]);
    p.show_tiles = true;
    load(&mut p);
    let noise = p.texts("Noise")[0].y;
    let method = p
        .texts("Method")
        .into_iter()
        .filter(|p| p.y > noise)
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    for at in [egui::pos2(210., method.y), method] {
        point(&mut p, at, None);
        assert_eq!(tile_outline(&p, 0).width, 1., "at {at:?}");
        assert_eq!(tile_outline(&p, 1).width, 3.);
    }
}

#[test]
fn highlight_recovery_edits_each_supported_subset_from_any_focus() {
    crate::automation::enable();
    for focus in 0..4 {
        let [a, b] = photos();
        let mut recipes = [a.clone(), b.clone(), a, b];
        recipes[0].rendering = Rendering::Monochrome;
        recipes[2].highlight_threshold = Some(0.5);
        recipes[3].highlight_threshold = Some(0.2);
        let mut p = Panel::with_models(recipes.clone(), [CLASSIC, CLASSIC, MERRILL, QUATTRO]);
        p.focus = focus;
        p.show_tiles = true;
        load(&mut p);
        let row = |p: &Panel, label| {
            let header = p.texts("Highlight Recovery")[0].y;
            p.texts(label).into_iter().find(|r| r.y > header).unwrap()
        };
        let at = egui::pos2(PANEL_SIZE.x - 150., row(&p, "Threshold").y);
        point(&mut p, at, None);
        for i in 0..4 {
            assert_eq!(
                tile_outline(&p, i).width,
                if i >= 2 { 3. } else { 1. },
                "focus {focus}"
            );
        }
        point(&mut p, at, Some(true));
        assert_eq!(p.batches, vec![vec![path(2), path(3)]]);
        point(&mut p, at, Some(false));
        for index in [2, 3] {
            let updated = p.settings(index);
            assert_ne!(updated, recipes[index]);
            recipes[index].highlight_threshold = updated.highlight_threshold;
            assert_eq!(updated, recipes[index]);
        }
        p.click(row(&p, "Highlights"));
        for i in [1, 2] {
            recipes[i].highlight_restoration = false;
        }
        for (i, expected) in recipes.into_iter().enumerate() {
            assert_eq!(p.settings(i), expected);
        }
    }
}

#[test]
fn highlight_recovery_compares_only_active_methods_and_preserves_preferences() {
    use foveonic::render::{ColorFieldApproach, HighlightMode};
    crate::automation::enable();
    let [mut a, mut b] = photos();
    a.color_field.approach = ColorFieldApproach::LocalGradient;
    b.highlight_mode = HighlightMode::ColorField;
    let mut p = Panel::new([a.clone(), b.clone()]);
    load(&mut p);
    open_dropdown(&mut p, "/highlight_mode", "Multi");
    p.click(choice_center(&observed_choice(
        "menu",
        "/highlight_mode",
        "Camera",
    )));
    b.highlight_mode = HighlightMode::Classic;
    assert_eq!(p.batches, vec![vec![path(1)]]);
    assert_eq!(p.settings(0), a);
    assert_eq!(p.settings(1), b);
    p.frame(vec![]);
    open_dropdown(&mut p, "/highlight_mode", "Camera");
    assert_eq!(
        observed_choice("menu", "/highlight_mode", "Camera").checked,
        Some(true)
    );
    p.click(choice_center(&observed_choice(
        "menu",
        "/highlight_mode",
        "Color Field",
    )));
    a.highlight_mode = HighlightMode::ColorField;
    b.highlight_mode = HighlightMode::ColorField;
    assert_eq!(p.settings(0), a);
    assert_eq!(p.settings(1), b);
    p.frame(vec![]);
    assert_eq!(global_solve().checked, None);
}

fn global_solve() -> crate::automation::Choice {
    observed_choice("checkbox", "/color_field/approach", "Global solve")
}

#[test]
fn highlight_recovery_switch_shows_each_participants_value() {
    let [a, mut b] = photos();
    b.highlight_restoration = false;
    let mut p = Panel::with_models([a.clone(), b, a], [CLASSIC, MERRILL, QUATTRO]);
    p.show_tiles = true;
    load(&mut p);
    let switch = *p.texts("Highlights").last().unwrap();
    point(&mut p, switch, None);
    assert_eq!(tile_caption(&p, 0), "On");
    assert_eq!(tile_caption(&p, 1), "Off");
    assert_eq!(tile_caption(&p, 2), "c");
    assert_eq!(tile_outline(&p, 2).width, 1.);
    p.click(switch);
    assert!(p.settings(0).highlight_restoration);
    assert!(p.settings(1).highlight_restoration);
    assert!(p.saved(2).is_none());
}

#[test]
fn highlight_recovery_local_and_global_ignore_bypassed_photos() {
    use foveonic::render::{ColorFieldApproach, HighlightMode};
    crate::automation::enable();
    let [mut a, mut b] = photos();
    a.highlight_mode = HighlightMode::ColorField;
    a.color_field.approach = ColorFieldApproach::LocalGradient;
    a.highlight_threshold = Some(0.8125);
    a.color_field.selectivity = 0.6;
    b.highlight_mode = HighlightMode::ColorField;
    let mut bypassed = b.clone();
    bypassed.highlight_restoration = false;
    let mut p = Panel::with_models([a.clone(), bypassed.clone(), b.clone()], [MERRILL; 3]);
    p.focus = 1;
    p.show_tiles = true;
    load(&mut p);
    let id = "/highlight_mode";
    let method = observed_choice("dropdown", id, "");
    assert!(method.text.iter().any(|t| t.value == "Color Field"));
    let solve = global_solve();
    assert_eq!(solve.checked, None);
    let at = choice_center(&solve);
    point(&mut p, at, None);
    assert_eq!(tile_caption(&p, 0), "Local");
    assert_eq!(tile_outline(&p, 1).width, 1.);
    assert_eq!(tile_caption(&p, 2), "Global");
    p.click(at);
    assert_eq!(p.batches, vec![vec![path(0)]]);
    a.color_field.approach = ColorFieldApproach::Faithful;
    assert_eq!(p.settings(0), a);
    assert_eq!(p.settings(1), bypassed);
    assert_eq!(p.settings(2), b);
    p.frame(vec![]);
    assert_eq!(global_solve().checked, Some(true));
    p.click(at);
    assert_eq!(p.batches, vec![vec![path(0), path(2)]]);
    a.color_field.approach = ColorFieldApproach::LocalGradient;
    b.color_field.approach = ColorFieldApproach::LocalGradient;
    p.frame(vec![]);
    assert_eq!(global_solve().checked, Some(false));
    open_dropdown(&mut p, id, "Color Field");
    assert_eq!(
        observed_choice("menu", id, "Color Field").checked,
        Some(true)
    );
    let at = choice_center(&observed_choice("menu", id, "Camera"));
    point(&mut p, at, None);
    assert_eq!(tile_outline(&p, 0).width, 3.);
    assert_eq!(tile_outline(&p, 1).width, 1.);
    assert_eq!(tile_outline(&p, 2).width, 3.);
    p.click(at);
    assert_eq!(p.batches, vec![vec![path(0), path(2)]]);
    a.highlight_mode = HighlightMode::Classic;
    b.highlight_mode = HighlightMode::Classic;
    assert_eq!(p.settings(0), a);
    assert_eq!(p.settings(1), bypassed);
    assert_eq!(p.settings(2), b);
}

#[test]
fn highlight_recovery_mixed_solvers_leave_camera_preferences_alone() {
    use foveonic::render::{ColorFieldApproach, HighlightMode};
    crate::automation::enable();
    let [mut camera, mut global] = photos();
    camera.color_field.approach = ColorFieldApproach::LocalGradient;
    let mut local = camera.clone();
    local.highlight_mode = HighlightMode::ColorField;
    global.highlight_mode = HighlightMode::ColorField;
    let mut p = Panel::with_models([camera.clone(), local.clone(), global], [MERRILL; 3]);
    load(&mut p);
    let method = observed_choice("dropdown", "/highlight_mode", "");
    assert!(method.text.iter().any(|t| t.value == "Multi"));
    let solve = global_solve();
    assert_eq!(solve.checked, None);
    p.click(choice_center(&solve));
    local.color_field.approach = ColorFieldApproach::Faithful;
    assert_eq!(p.batches, vec![vec![path(1)]]);
    assert_eq!(p.settings(0), camera);
    assert_eq!(p.saved(1), Some(&local));
    assert!(p.saved(0).is_none() && p.saved(2).is_none());
}

#[test]
fn highlight_recovery_labels_only_the_visible_method_groups() {
    use foveonic::render::{ColorFieldApproach, HighlightMode};
    crate::automation::enable();
    let [mut field, quattro] = photos();
    field.highlight_mode = HighlightMode::ColorField;
    field.color_field.approach = ColorFieldApproach::LocalGradient;
    let mut p = Panel::with_models([field, quattro], [MERRILL, QUATTRO]);
    p.focus = 1;
    p.show_tiles = true;
    load(&mut p);

    let top = p.texts("Highlight Recovery")[0].y;
    let row = |label| {
        p.texts(label)
            .into_iter()
            .find(|pos| pos.y > top)
            .unwrap_or_else(|| panic!("missing {label} below Highlight Recovery"))
            .y
    };
    let threshold = row("Threshold");
    let selectivity = row("Selectivity");
    assert!((row("Highlights")..threshold).contains(&row("Camera")));
    assert!(p
        .texts("Color Field")
        .iter()
        .any(|pos| (threshold..selectivity).contains(&pos.y)));
    for (y, participant) in [(threshold, 1), (selectivity, 0)] {
        point(&mut p, egui::pos2(PANEL_SIZE.x - 150., y), None);
        assert_eq!(tile_outline(&p, participant).width, 3.);
        assert_eq!(tile_outline(&p, 1 - participant).width, 1.);
        assert!(p.batches.is_empty());
    }
    open_mixed(&mut p, "/highlight_mode", &["Camera", "Color Field"]);
    p.click(choice_center(&observed_choice(
        "menu",
        "/highlight_mode",
        "Camera",
    )));
    assert_eq!(p.batches, vec![vec![path(0)]]);
    p.frame(vec![]);
    let threshold = p
        .texts("Threshold")
        .into_iter()
        .find(|pos| pos.y > top)
        .unwrap();
    assert_eq!(
        p.texts("Camera")
            .iter()
            .filter(|pos| (top..threshold.y).contains(&pos.y))
            .count(),
        1
    );
    assert!(p.texts("Color Field").is_empty());
    assert!(p.texts("Selectivity").is_empty());
    assert!(p.texts("Global solve").is_empty());
    assert!(p.texts("Threshold").iter().any(|pos| pos.y > top));
}

#[test]
fn highlight_recovery_fixed_cameras_show_their_method_without_offering_edits() {
    use foveonic::render::HighlightMode;
    crate::automation::enable();
    for model in [QUATTRO, CLASSIC] {
        let [mut settings, _] = photos();
        settings.highlight_mode = HighlightMode::ColorField;
        let mut p = Panel::with_models([settings], [model]);
        load(&mut p);
        let mode = observed_choice("dropdown", "/highlight_mode", "");
        assert!(!mode.enabled);
        assert!(mode.text.iter().any(|t| t.value == "Camera"));
        assert!(p.texts("Selectivity").is_empty());
        assert!(p.texts("Global solve").is_empty());
        p.click(choice_center(&mode));
        assert!(p.batches.is_empty());
        assert!(p.saved(0).is_none());
    }
}

#[test]
fn highlight_recovery_disabled_method_matches_what_the_switch_will_enable() {
    use foveonic::render::{ColorFieldApproach, HighlightMode};
    crate::automation::enable();
    let [mut mono, mut field] = photos();
    mono.rendering = Rendering::Monochrome;
    field.highlight_restoration = false;
    field.highlight_mode = HighlightMode::ColorField;
    field.color_field.approach = ColorFieldApproach::LocalGradient;
    let mut p = Panel::with_models([mono, field], [CLASSIC, MERRILL]);
    load(&mut p);
    let method = || observed_choice("dropdown", "/highlight_mode", "");
    let before = method();
    assert!(!before.enabled);
    assert!(!global_solve().enabled);
    assert!(before.text.iter().any(|t| t.value == "Color Field"));
    let top = p.texts("Highlight Recovery")[0].y;
    p.click(
        p.texts("Highlights")
            .into_iter()
            .find(|pos| pos.y > top)
            .unwrap(),
    );
    assert_eq!(p.batches, vec![vec![path(1)]]);
    p.frame(vec![]);
    let after = method();
    assert!(after.enabled);
    assert!(global_solve().enabled);
    assert!(after.text.iter().any(|t| t.value == "Color Field"));
}

#[test]
fn highlight_recovery_camera_is_shared_and_color_field_only_targets_merrill() {
    crate::automation::enable();
    let id = "/highlight_mode";
    let [m, q] = photos();
    let mut p = Panel::with_models([q.clone(), m, q], [CLASSIC, MERRILL, QUATTRO]);
    p.show_tiles = true;
    load(&mut p);
    open_dropdown(&mut p, id, "Camera");
    let camera = observed_choice("menu", id, "Camera");
    assert_eq!(camera.checked, Some(true));
    point(&mut p, choice_center(&camera), None);
    for i in 0..3 {
        assert_eq!(tile_outline(&p, i).width, 3.);
    }
    assert!(!p.texts("Merrill").is_empty());
    assert!(p.batches.is_empty());
    let field = choice_center(&observed_choice("menu", id, "Color Field"));
    point(&mut p, field, None);
    for i in 0..3 {
        assert_eq!(tile_outline(&p, i).width, if i == 1 { 3. } else { 1. });
    }
    p.click(field);
    assert_eq!(p.batches, vec![vec![path(1)]]);
    p.frame(vec![]);
    let selectivity = p.texts("Selectivity")[0].y;
    let heading = p.texts("Color Field")[0].y;
    assert!(heading < selectivity);
    let solve = global_solve();
    assert_eq!(solve.checked, Some(true));
    p.click(choice_center(&solve));
    assert_eq!(p.batches, vec![vec![path(1)]]);
    p.frame(vec![]);
    assert_eq!(global_solve().checked, Some(false));
    assert!(p.texts("Threshold").iter().any(|pos| pos.y < heading));
    open_mixed(&mut p, id, &["Camera", "Color Field"]);
    p.click(choice_center(&observed_choice("menu", id, "Camera")));
    assert_eq!(p.batches, vec![vec![path(1)]]);
    assert!(p.saved(0).is_none() && p.saved(2).is_none());
}

#[test]
fn shared_threshold_skips_color_field_and_bypassed_photos() {
    use foveonic::render::HighlightMode;
    let [mut camera, mut field] = photos();
    camera.highlight_threshold = Some(0.5);
    field.highlight_mode = HighlightMode::ColorField;
    let mut off = camera.clone();
    off.highlight_restoration = false;
    let q = camera.clone();
    let mut p = Panel::with_models(
        [camera, field.clone(), off.clone(), q],
        [MERRILL, MERRILL, MERRILL, QUATTRO],
    );
    p.focus = 2;
    p.show_tiles = true;
    load(&mut p);
    let header = p.texts("Highlight Recovery")[0].y;
    let rows = p
        .texts("Threshold")
        .into_iter()
        .filter(|r| r.y > header)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1);
    let at = egui::pos2(PANEL_SIZE.x - 150., rows[0].y);
    point(&mut p, at, None);
    for i in 0..4 {
        assert_eq!(
            tile_outline(&p, i).width,
            if i == 0 || i == 3 { 3. } else { 1. }
        );
    }
    point(&mut p, at, Some(true));
    assert_eq!(p.batches, vec![vec![path(0), path(3)]]);
    point(&mut p, at, Some(false));
    assert_eq!(
        p.settings(0).highlight_threshold,
        p.settings(3).highlight_threshold
    );
    assert_ne!(p.settings(0).highlight_threshold, Some(0.5));
    assert_eq!(p.settings(1), field);
    assert_eq!(p.settings(2), off);
}

#[test]
fn shared_threshold_uses_each_cameras_auto_and_reset() {
    let [mut a, mut b] = photos();
    a.highlight_threshold = Some(0.25);
    b.highlight_threshold = Some(0.75);
    let mut p = Panel::with_models([a, b], [MERRILL, QUATTRO]);
    load(&mut p);
    let pos = egui::pos2(PANEL_SIZE.x - 150., p.texts("Threshold").last().unwrap().y);
    p.command_click(pos);
    for i in 0..2 {
        assert_eq!(p.settings(i).highlight_threshold, None);
    }
    p.command_click(pos);
    assert_eq!(p.settings(0).highlight_threshold, Some(0.5));
    assert_eq!(p.settings(1).highlight_threshold, Some(1.));
    double_click(&mut p, pos, false);
    for i in 0..2 {
        assert_eq!(p.settings(i).highlight_threshold, None);
    }
}

#[test]
fn saturation_methods_edit_only_their_own_photos_in_display_coordinates() {
    use foveonic::render::PhotographicMethod::{Reference, Universal};
    crate::automation::enable();
    let method = "/photographic/saturation_method";
    for focus in 0..2 {
        for universal in 0..2 {
            let camera = 1 - universal;
            let mut expected = photos();
            expected[camera].photographic.saturation_method = Reference;
            expected[universal].photographic.saturation_method = Universal;
            expected[universal].photographic.perceptual.saturation = 1.;
            let mut p = Panel::with_models(expected.clone(), [CLASSIC, QUATTRO]);
            p.focus = focus;
            p.show_tiles = true;
            load(&mut p);
            for (field, target, input) in [
                ("/saturation", camera, "3"),
                ("/photographic/perceptual/saturation", universal, "1.5"),
                ("/photographic/perceptual/contrast", universal, "0.5"),
                (
                    "/photographic/perceptual/bands/0/saturation",
                    universal,
                    "0.5",
                ),
                (
                    "/photographic/perceptual/bands/1/saturation",
                    universal,
                    "-0.5",
                ),
                (
                    "/photographic/perceptual/bands/2/saturation",
                    universal,
                    "0.25",
                ),
            ] {
                let row = observed_row(field);
                assert_eq!(row.fields.len(), 1);
                assert_eq!(row.fields[0].photo, path(target).to_string_lossy());
                assert_eq!(
                    row.range,
                    if target == camera {
                        [0., 2.]
                    } else {
                        [-1., 1.]
                    }
                );
                let [left, top, right, bottom] = row.readout;
                let pos = egui::pos2((left + right) / 2., (top + bottom) / 2.);
                point(&mut p, pos, None);
                assert_eq!(tile_outline(&p, target).width, 3.);
                assert_eq!(tile_outline(&p, 1 - target).width, 1.);
                if field == "/photographic/perceptual/saturation" {
                    assert_eq!(row.values, Some([0.5; 2]));
                    assert_eq!(tile_caption(&p, target), "0.50");
                }
                p.click(pos);
                p.frame(vec![egui::Event::Text(input.into())]);
                p.frame(vec![entry_key(egui::Key::Enter)]);
                assert_eq!(p.batches, vec![vec![path(target)]]);
                p.frame(vec![]);
            }
            expected[camera].saturation = 2.;
            let controls = &mut expected[universal].photographic.perceptual;
            controls.saturation = 2.;
            controls.contrast = 0.5;
            for (band, value) in controls.bands.iter_mut().zip([1., -0.5, 0.5]) {
                band.saturation = value;
            }
            assert_both(&p, &expected);
            open_mixed(&mut p, method, &["Camera", "Universal"]);
            p.click(choice_center(&observed_choice("menu", method, "Camera")));
            assert_eq!(p.batches, vec![vec![path(universal)]]);
            expected[universal].photographic.saturation_method = Reference;
            assert_both(&p, &expected);
        }
    }
}

#[test]
fn saturation_skips_monochrome_and_bypassed_photos() {
    crate::automation::enable();
    for focus in 0..2 {
        for excluded in 0..2 {
            for mono in [true, false] {
                let active = 1 - excluded;
                let mut expected = photos();
                for recipe in &mut expected {
                    recipe.photographic.saturation_method =
                        foveonic::render::PhotographicMethod::Reference;
                }
                if mono {
                    expected[excluded].rendering = Rendering::Monochrome;
                } else {
                    expected[excluded].saturation_enabled = false;
                }
                let mut p = Panel::new(expected.clone());
                p.focus = focus;
                load(&mut p);
                assert!(crate::automation::snapshot()
                    .unwrap()
                    .choices
                    .iter()
                    .any(|c| c.kind == "checkbox" && c.label == "Saturation"));
                let row = observed_row("/saturation");
                assert!(row.enabled);
                assert_eq!(row.fields.len(), 1);
                assert_eq!(row.fields[0].photo, path(active).to_string_lossy());
                let [x, y, right, bottom] = row.slider;
                let pos = egui::pos2(egui::lerp(x..=right, 0.8), (y + bottom) / 2.);
                point(&mut p, pos, Some(true));
                assert_eq!(p.batches, vec![vec![path(active)]]);
                point(&mut p, pos, Some(false));
                expected[active].saturation = p.settings(active).saturation;
                assert!(expected[active].saturation > 1.);
                assert_both(&p, &expected);
                double_click(&mut p, pos, false);
                expected[active].saturation = 1.;
                assert_both(&p, &expected);
                p.click(p.texts("Saturation")[0]);
                expected[active].saturation_enabled = !mono;
                expected[excluded].saturation_enabled = true;
                assert_both(&p, &expected);
                p.frame(vec![]);
                assert_eq!(observed_row("/saturation").enabled, !mono);
            }
        }
    }
}

#[test]
fn saturation_drag_crosses_neutral_and_returns_to_each_photos_start() {
    crate::automation::enable();
    for focus in 0..2 {
        for positive in 0..2 {
            let mut recipes = photos();
            for recipe in &mut recipes {
                recipe.photographic.saturation_method =
                    foveonic::render::PhotographicMethod::Universal;
            }
            recipes[positive].photographic.perceptual.saturation = 0.5;
            recipes[1 - positive].photographic.perceptual.saturation = -0.25;
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            load(&mut p);
            let row = observed_row("/photographic/perceptual/saturation");
            assert_eq!(row.values, Some([-0.25, 0.25]));
            let h = handles(&p, (row.slider[1] + row.slider[3]) / 2.);
            assert_eq!(h.len(), 2);
            let start = h[1];
            let end = start + (start - h[0]);
            point(&mut p, start, Some(true));
            point(&mut p, end, None);
            let mut expected = recipes.clone();
            expected[positive].photographic.perceptual.saturation = 1.5;
            expected[1 - positive].photographic.perceptual.saturation = 0.5;
            assert_both(&p, &expected);
            point(&mut p, start, None);
            point(&mut p, start, Some(false));
            assert_both(&p, &recipes);
        }
    }
}

#[test]
fn monochrome_keeps_the_saturation_heading_without_offering_color_edits() {
    crate::automation::enable();
    let mut recipes = photos();
    for recipe in &mut recipes {
        recipe.rendering = Rendering::Monochrome;
    }
    let mut p = Panel::with_models(recipes.clone(), [CLASSIC, MERRILL]);
    load(&mut p);
    p.click(p.texts("Saturation")[0]);
    assert_both(&p, &recipes);
    let view = crate::automation::snapshot().unwrap();
    assert!(!view
        .choices
        .iter()
        .any(|c| c.kind == "checkbox" && c.label == "Saturation"));
    assert!(!view
        .choices
        .iter()
        .any(|c| c.pointer.as_deref() == Some("/photographic/saturation_method")));
    assert!(!view
        .controls
        .iter()
        .any(|c| c.pointer.as_deref() == Some("/saturation")
            || c.pointer
                .as_deref()
                .is_some_and(|s| s.starts_with("/photographic/perceptual/"))));
}

#[test]
fn rendering_buttons_use_the_available_photos_even_before_auto_is_ready() {
    crate::automation::enable();
    for focus in 0..2 {
        for unreadable in [false, true] {
            let mut original = photos();
            original[1].rendering = Rendering::Monochrome;
            let mut p = Panel::new(original.clone());
            p.focus = focus;
            p.show_tiles = true;
            if unreadable {
                p.records.remove(&path(1));
            }
            summary_only(&mut p, 1);
            p.frame(vec![]);
            let at = p.texts("Monochrome")[0];
            point(&mut p, at, None);
            assert_eq!(tile_caption(&p, 0), "Color");
            assert_eq!(tile_outline(&p, 1).width, if unreadable { 1. } else { 3. });
            if !unreadable {
                assert_eq!(tile_caption(&p, 1), "Monochrome");
            }
            p.click(at);
            original[0].rendering = Rendering::Monochrome;
            assert_both(&p, &original);
            assert_eq!(p.batches, vec![vec![path(0)]]);
            assert!(p.saved(1).is_none());
        }
    }
}

#[test]
fn dehaze_strength_and_auto_work_before_calibration_but_the_picker_waits() {
    crate::automation::enable();
    for focus in 0..2 {
        let mut want = photos();
        want[0].dehaze.amount = -10.;
        want[1].dehaze.amount = 15.;
        let mut panel = Panel::new(want.clone());
        panel.focus = focus;
        load(&mut panel);
        summary_only(&mut panel, 1);
        let row = observed_row("/dehaze/amount");
        assert!(row.enabled);
        assert_eq!(row.values, Some([-10., 15.]));
        let [x, y, right, bottom] = row.readout;
        panel.click(egui::pos2((x + right) / 2., (y + bottom) / 2.));
        panel.frame(vec![
            egui::Event::Text("17".into()),
            entry_key(egui::Key::Enter),
        ]);
        for recipe in &mut want {
            recipe.dehaze.amount = 17.;
        }
        assert_both(&panel, &want);
        let swatch = button_center("Shadow tone");
        panel.click(panel.texts("A")[0]);
        for recipe in &mut want {
            recipe.dehaze.shadow = None;
        }
        assert_both(&panel, &want);
        assert!(!observed_button("Pick haze shadow tone").enabled);
        panel.click(swatch);
        let diagonals = panel.output.shapes.iter().filter(|shape| {
            matches!(&shape.shape, egui::Shape::LineSegment { points, .. }
                if points[0].lerp(points[1], 0.5).distance(swatch) < 1.)
        });
        assert_eq!(diagonals.count(), 2);
        assert!(!egui::Popup::is_any_open(&panel.ctx));
        assert_both(&panel, &want);
    }
}

#[test]
fn dehaze_mixed_auto_enables_all_then_keeps_each_estimate_or_manual_default() {
    crate::automation::enable();
    for auto in 0..2 {
        for focus in 0..2 {
            let mut want = photos();
            want[auto].dehaze.shadow = None;
            let rgb = [0.123456, 0.234567, 0.345678];
            want[1 - auto].dehaze.shadow = Some(rgb);
            let mut panel = Panel::new(want.clone());
            panel.focus = focus;
            panel
                .runtime
                .receive_estimate(&path(auto), &want[auto], Some(rgb));
            load(&mut panel);
            let row = observed_choice("auto", "/dehaze/shadow", "Shadow tone");
            assert_eq!(row.checked, None);
            assert!(row.text.iter().any(|t| t.value == "–"));
            let button = choice_center(&row);
            panel.click(button);
            want[1 - auto].dehaze.shadow = None;
            assert_eq!(panel.settings(auto).dehaze.shadow, None);
            assert_both(&panel, &want);
            assert!(panel.saved(auto).is_none());
            assert_eq!(panel.saved(1 - auto), Some(&want[1 - auto]));
            panel.frame(vec![]);
            assert_eq!(
                observed_choice("auto", "/dehaze/shadow", "Shadow tone").checked,
                Some(true)
            );
            panel.click(button);
            want[auto].dehaze.shadow = Some(rgb);
            want[1 - auto].dehaze.shadow = Some([0.5; 3]);
            assert_both(&panel, &want);
        }
    }
}

#[test]
fn dehaze_shadow_feedback_distinguishes_pending_auto_and_manual() {
    let mut recipes = photos();
    recipes[0].dehaze.shadow = None;
    let mut p = Panel::new(recipes.clone());
    p.show_tiles = true;
    load(&mut p);
    crate::automation::enable();
    p.frame(vec![]);
    let button = choice_center(&observed_choice("auto", "/dehaze/shadow", "Shadow tone"));
    point(&mut p, button, None);
    assert_eq!(tile_caption(&p, 0), "Auto");
    assert_eq!(tile_caption(&p, 1), "Manual");
    point(&mut p, button_center("Shadow tone"), None);
    assert_eq!(tile_caption(&p, 0), "Auto");
    assert_eq!(tile_caption(&p, 1), "#BCBCBC");
    assert_both(&p, &recipes);
}

fn observed_button(label: &str) -> crate::automation::Button {
    crate::automation::snapshot()
        .unwrap()
        .buttons
        .into_iter()
        .find(|b| b.label == label)
        .unwrap()
}

fn button_center(label: &str) -> egui::Pos2 {
    let [x, y, right, bottom] = observed_button(label).rect;
    egui::pos2((x + right) / 2., (y + bottom) / 2.)
}

#[test]
fn dehaze_swatch_starts_at_the_estimate_and_assigns_manual_color_to_pending_photos() {
    crate::automation::enable();
    let rgb = [0.12234, 0.3345, 0.5567];
    let [_, g, b] = rgb.map(egui::ecolor::gamma_u8_from_linear_f32);
    for ready in 0..2 {
        for focus in 0..2 {
            let mut recipes = photos();
            for recipe in &mut recipes {
                recipe.dehaze.shadow = None;
            }
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            p.runtime
                .receive_estimate(&path(ready), &recipes[ready], Some(rgb));
            load(&mut p);
            p.click(button_center("Shadow tone"));
            p.frame(vec![]);
            assert_both(&p, &recipes);
            assert!(p.saved(0).is_none() && p.saved(1).is_none());
            p.click(p.texts("R ")[0]);
            p.frame(vec![egui::Event::Text("220".into())]);
            p.frame(vec![entry_key(egui::Key::Enter)]);
            for recipe in &mut recipes {
                recipe.dehaze.shadow =
                    Some([220, g, b].map(egui::ecolor::linear_f32_from_gamma_u8));
            }
            assert_both(&p, &recipes);
        }
    }
}

#[test]
fn dehaze_mixed_swatch_applies_the_chosen_color_at_full_precision() {
    crate::automation::enable();
    let field = "/dehaze/shadow";
    let estimate = [0.125, 0.234567, 0.345678];
    let manual = [0.54, 0.43, 0.32];
    for auto in 0..2 {
        for focus in 0..2 {
            let mut recipes = photos();
            recipes[auto].dehaze.shadow = None;
            recipes[1 - auto].dehaze.shadow = Some(manual);
            let mut p = Panel::new(recipes.clone());
            p.focus = focus;
            p.show_tiles = true;
            p.runtime
                .receive_estimate(&path(auto), &recipes[auto], Some(estimate));
            load(&mut p);
            p.click(button_center("Shadow tone"));
            p.frame(vec![]);
            assert!(p.texts("R ").is_empty());
            assert_eq!(menu_options(field), ["#63859F", "#C2AF99"]);
            let (chosen, label) = if focus == auto {
                (manual, "#C2AF99")
            } else {
                (estimate, "#63859F")
            };
            let option = choice_center(&observed_choice("menu", field, label));
            point(&mut p, option, None);
            assert_eq!(tile_caption(&p, auto), "#63859F");
            assert_eq!(tile_caption(&p, 1 - auto), "#C2AF99");
            assert_both(&p, &recipes);
            assert!(p.saved(0).is_none() && p.saved(1).is_none());
            p.click(option);
            assert_eq!(p.batches, vec![vec![path(0), path(1)]]);
            for recipe in &mut recipes {
                recipe.dehaze.shadow = Some(chosen);
            }
            assert_both(&p, &recipes);
            p.frame(vec![]);
            p.click(button_center("Shadow tone"));
            p.frame(vec![]);
            assert_eq!(p.texts("R ").len(), 1);
            assert_both(&p, &recipes);
        }
    }
}

#[test]
fn dehaze_open_swatch_does_not_follow_a_changed_selection() {
    crate::automation::enable();
    let mut p = Panel::new(photos());
    load(&mut p);
    p.click(button_center("Shadow tone"));
    p.frame(vec![]);
    assert_eq!(p.texts("R ").len(), 1);
    p.runtime.editing_paths = vec![path(0)];
    p.frame(vec![]);
    assert!(p.texts("R ").is_empty());
}

#[test]
fn rendering_press_does_not_move_to_the_next_selection() {
    let original = photos();
    let mut p = Panel::new(original.clone());
    p.runtime.editing_paths = vec![path(0)];
    p.frame(vec![]);
    let at = p.texts("Monochrome")[0];
    point(&mut p, at, Some(true));
    p.focus = 1;
    p.runtime.editing_paths = vec![path(1)];
    point(&mut p, at, Some(false));
    assert!(p.batches.is_empty());
    assert_both(&p, &original);
}

#[test]
fn color_range_skips_bypassed_photos_for_bands_and_all_colors() {
    crate::automation::enable();
    for off in 0..2 {
        for focus in 0..2 {
            for (band, member) in [(0, "bands/0"), (8, "master")] {
                let mut original = photos();
                original[off].color_editor_enabled = false;
                let mut p = Panel::new(original.clone());
                p.focus = focus;
                p.show_tiles = true;
                crate::editor::direct_color::select(&p.ctx, band);
                load(&mut p);
                let row = observed_row(&format!("/photographic/color_editor/{member}/lightness"));
                let pos = egui::pos2(PANEL_SIZE.x - 150., p.texts("Lightness")[0].y);
                point(&mut p, pos, None);
                assert_eq!(tile_outline(&p, off).width, 1.);
                assert_eq!(tile_outline(&p, 1 - off).width, 3.);
                assert!(row.enabled);
                p.click(pos);
                let active = 1 - off;
                let read = p.settings(active).photographic.color_editor;
                let want = &mut original[active].photographic.color_editor;
                let (edited, expected) = if band == 8 {
                    (read.master, &mut want.master)
                } else {
                    (read.bands[band], &mut want.bands[band])
                };
                assert_ne!(edited.lightness, 0.);
                expected.lightness = edited.lightness;
                assert_both(&p, &original);
                assert!(p.saved(off).is_none());
                p.click(p.texts("Color Range")[0]);
                original[off].color_editor_enabled = true;
                assert_both(&p, &original);
            }
        }
    }
}

#[test]
fn color_range_hue_and_saturation_edit_color_only_but_lightness_edits_both_modes() {
    crate::automation::enable();
    for mono in 0..2 {
        for focus in 0..2 {
            let mut expected = photos();
            expected[mono].rendering = Rendering::Monochrome;
            let mut p = Panel::new(expected.clone());
            p.focus = focus;
            p.show_tiles = true;
            load(&mut p);
            for member in ["hue", "saturation", "lightness"] {
                let row = observed_row(&format!("/photographic/color_editor/bands/0/{member}"));
                let [left, top, right, bottom] = row.slider;
                let at = egui::pos2(left + (right - left) * 0.8, (top + bottom) * 0.5);
                let shared = member == "lightness";
                point(&mut p, at, None);
                assert_eq!(tile_outline(&p, mono).width, if shared { 3. } else { 1. });
                assert_eq!(tile_outline(&p, 1 - mono).width, 3.);
                assert_eq!(row.fields.len(), if shared { 2 } else { 1 });
                p.click(at);
                let band = p.settings(1 - mono).photographic.color_editor.bands[0];
                let color = &mut expected[1 - mono].photographic.color_editor.bands[0];
                match member {
                    "hue" => {
                        assert_ne!(band.hue, 0.);
                        color.hue = band.hue;
                    }
                    "saturation" => {
                        assert!(band.saturation > 1.);
                        color.saturation = band.saturation;
                    }
                    _ => {
                        assert_ne!(band.lightness, 0.);
                        color.lightness = band.lightness;
                        expected[mono].photographic.color_editor.bands[0].lightness =
                            band.lightness;
                    }
                }
                assert_both(&p, &expected);
            }
        }
    }
}

#[test]
fn advanced_requires_a_single_photo_even_for_identical_lists() {
    crate::automation::enable();
    for same in [false, true] {
        let mut expected = photos();
        for (i, recipe) in expected.iter_mut().enumerate() {
            let range = foveonic::render::AdvancedColorRange {
                hue: if same || i == 0 { 100. } else { 240. },
                ..Default::default()
            };
            recipe
                .photographic
                .color_editor
                .advanced
                .push(range)
                .unwrap();
        }
        let mut p = Panel::new(expected.clone());
        p.runtime.editing_paths = vec![path(0)];
        advanced(&mut p);
        load(&mut p);
        assert_eq!(p.texts("+").len(), 1);
        p.runtime.editing_paths.push(path(1));
        load(&mut p);
        let at = p
            .texts("Advanced")
            .into_iter()
            .chain(p.texts("Adv."))
            .next()
            .unwrap();
        p.click(at);
        p.frame(vec![]);
        assert!(p.texts("+").is_empty());
        assert!(p.texts("−").is_empty());
        assert!(!crate::editor::advanced_color::state(&p.ctx).advanced);
        assert!(observed_row("/photographic/color_editor/bands/0/lightness").enabled);
        assert_both(&p, &expected);
    }
}

#[test]
fn a_section_press_does_not_move_to_the_next_selection() {
    let original = photos();
    let mut p = Panel::new(original.clone());
    p.runtime.editing_paths = vec![path(0)];
    load(&mut p);
    let at = p.texts("Tone")[0];
    point(&mut p, at, Some(true));
    p.focus = 1;
    p.runtime.editing_paths = vec![path(1)];
    point(&mut p, at, Some(false));
    assert!(p.batches.is_empty());
    assert_both(&p, &original);
}

#[test]
fn an_advanced_delete_press_does_not_move_to_the_next_selection() {
    let mut original = photos();
    for recipe in &mut original {
        recipe
            .photographic
            .color_editor
            .advanced
            .push(Default::default())
            .unwrap();
    }
    let mut p = Panel::new(original.clone());
    p.runtime.editing_paths = vec![path(0)];
    advanced(&mut p);
    load(&mut p);
    let at = p.texts("−")[0];
    point(&mut p, at, Some(true));
    p.focus = 1;
    p.runtime.editing_paths = vec![path(1)];
    point(&mut p, at, Some(false));
    assert!(p.batches.is_empty());
    assert_both(&p, &original);
}

fn quick_click(p: &mut Panel, pos: egui::Pos2) {
    click_in_one_frame(p, pos);
    p.frame(vec![]);
}

fn click_in_one_frame(p: &mut Panel, pos: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Default::default(),
    };
    p.frame(vec![
        egui::Event::PointerMoved(pos),
        button(true),
        button(false),
    ]);
}

#[test]
fn a_basic_number_commits_to_its_original_band_on_a_quick_swatch_click() {
    crate::automation::enable();
    let mut p = Panel::new(photos());
    load(&mut p);
    let [x, y, x1, y1] = observed_row("/photographic/color_editor/bands/0/lightness").readout;
    p.click(egui::pos2((x + x1) / 2., (y + y1) / 2.));
    p.frame(vec![egui::Event::Text("0.4".into())]);
    let blue = p
        .output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_rgb(66, 105, 178) => {
                Some(rect.rect.center())
            }
            _ => None,
        })
        .unwrap();
    quick_click(&mut p, blue);
    assert!(observed_row("/photographic/color_editor/bands/5/lightness").enabled);
    for i in 0..2 {
        let bands = p.settings(i).photographic.color_editor.bands;
        assert_eq!(bands[0].lightness, 0.4);
        assert_eq!(bands[5].lightness, 0.);
    }
}

#[test]
fn a_range_number_commits_when_the_same_click_adds_or_switches_tabs() {
    for destination in ["Basic", "+"] {
        crate::automation::enable();
        let mut original = photos();
        original[0]
            .photographic
            .color_editor
            .advanced
            .push(Default::default())
            .unwrap();
        let mut p = Panel::new(original);
        p.runtime.editing_paths = vec![path(0)];
        advanced(&mut p);
        load(&mut p);
        let row = observed_row("/photographic/color_editor/advanced/0/adjustment/lightness");
        let [x, y, x1, y1] = row.readout;
        p.click(egui::pos2((x + x1) / 2., (y + y1) / 2.));
        p.frame(vec![egui::Event::Text("0.4".into())]);
        let pos = p.texts(destination)[0];
        quick_click(&mut p, pos);
        let list = p.settings(0).photographic.color_editor.advanced;
        assert_eq!(list.count, if destination == "+" { 2 } else { 1 });
        assert_eq!(list.ranges[0].adjustment.lightness, 0.4);
    }
}

#[test]
fn a_range_name_commits_when_a_quick_click_moves_to_basic_or_an_earlier_range() {
    for destination in ["Basic", "Range 1"] {
        let mut original = photos();
        let ranges = &mut original[0].photographic.color_editor.advanced;
        ranges.push(Default::default()).unwrap();
        ranges.push(Default::default()).unwrap();
        let mut p = Panel::new(original);
        p.runtime.editing_paths = vec![path(0)];
        advanced(&mut p);
        load(&mut p);
        let at = p.texts("Range 2")[0];
        double_click(&mut p, at, false);
        p.frame(vec![]);
        let text = egui::Event::Text("Sky".into());
        p.frame(vec![text]);
        let expected = crate::editor::advanced_color::state(&p.ctx)
            .rename
            .unwrap()
            .text;
        assert!(expected.contains("Sky"));
        let pos = p.texts(destination)[0];
        quick_click(&mut p, pos);
        assert_eq!(
            p.settings(0).photographic.color_editor.advanced.ranges[1]
                .name
                .as_str(),
            expected,
            "{destination}"
        );
    }
}

#[test]
fn a_fast_reset_receives_the_typed_value_first_even_when_the_header_draws_first() {
    use crate::editor::{Action, Scope, Section};
    crate::automation::enable();
    let mut panel = Panel::new(photos());
    load(&mut panel);
    panel.click(exposure_value(&panel));
    panel.frame(vec![egui::Event::Text("1.7".into())]);
    click_in_one_frame(&mut panel, button_center("Reset Tone"));
    assert!(matches!(
        panel.actions.as_slice(),
        [
            Action::Fields { .. },
            Action::Reset {
                scope: Scope::Tool(Section::Tone),
                camera: false,
                ..
            }
        ]
    ));
    for photo in 0..2 {
        assert_eq!(panel.settings(photo).exposure, 1.7);
    }
}

#[test]
fn adaptive_limits_opens_while_photo_defaults_are_pending() {
    crate::automation::enable();
    let mut panel = Panel::new(photos());
    load(&mut panel);
    summary_only(&mut panel, 1);
    assert!(!panel.runtime.defaults_prepared());
    panel.click(button_center("Tone menu"));
    panel.frame(vec![]);
    panel.click(panel.texts("Adaptive limits…")[0]);
    let mut prefs = Default::default();
    // The modal measures its contents on the first frame.
    for _ in 0..2 {
        panel.output = panel
            .ctx
            .run_ui(Default::default(), |ui| {
                crate::application_settings::adaptive(ui.ctx(), &mut prefs);
            })
            .discard_textures();
    }
    assert_eq!(panel.texts("Adaptive limits").len(), 1);
}

#[test]
fn sharpening_disclosure_survives_reordering_the_editing_photos() {
    let mut recipes = photos();
    for recipe in &mut recipes {
        recipe.detail.sharpening.method = foveonic::render::PhotographicMethod::Universal;
        recipe.detail.sharpening.enabled = true;
    }
    let mut panel = Panel::new(recipes);
    load(&mut panel);
    let y = panel.texts("Sharpening")[0].y;
    let advanced = panel
        .texts("Advanced")
        .into_iter()
        .find(|p| p.y > y)
        .unwrap();
    let thresholds = panel.texts("Threshold").len();
    panel.click(advanced);
    for _ in 0..2 {
        panel.time += 1.;
        panel.frame(vec![]);
        panel.frame(vec![]);
        assert_eq!(panel.texts("Threshold").len(), thresholds + 1);
        panel.runtime.editing_paths.reverse();
    }
}

#[test]
fn classic_mono_does_not_supply_a_disabled_switch_for_quattro_highlights() {
    crate::automation::enable();
    let mut recipes = photos();
    recipes[0].rendering = Rendering::Monochrome;
    recipes[0].highlight_restoration = false;
    let mut panel = Panel::with_models(recipes, [CLASSIC, QUATTRO]);
    load(&mut panel);
    let observed = crate::automation::snapshot().unwrap();
    assert!(!observed
        .choices
        .iter()
        .any(|c| c.pointer.as_deref() == Some("/highlight_restoration")));
    assert!(observed
        .controls
        .iter()
        .any(|c| c.pointer.as_deref() == Some("/highlight_threshold") && c.enabled));
}

#[test]
fn a_late_shadow_estimate_cannot_replace_the_pressed_color() {
    crate::automation::enable();
    let [a, b] = photos();
    let mut recipes = [a.clone(), b, a];
    recipes[0].dehaze.shadow = Some([0.125, 0.234567, 0.345678]);
    recipes[1].dehaze.shadow = Some([0.54, 0.43, 0.32]);
    recipes[2].dehaze.shadow = None;
    let mut panel = Panel::with_models(recipes.clone(), [MERRILL; 3]);
    load(&mut panel);
    panel.click(button_center("Shadow tone"));
    panel.frame(vec![]);
    let first = choice_center(&observed_choice("menu", "/dehaze/shadow", "#63859F"));
    point(&mut panel, first, Some(true));
    panel
        .runtime
        .receive_estimate(&path(2), &recipes[2], Some([0.1; 3]));
    point(&mut panel, first, Some(false));
    for (index, original) in recipes.iter().enumerate() {
        assert_eq!(panel.settings(index).dehaze.shadow, original.dehaze.shadow);
    }
}

#[test]
fn a_picker_press_cannot_arm_a_different_photo() {
    crate::automation::enable();
    for label in ["Pick white balance", "Direct color"] {
        let mut panel = Panel::new(photos());
        panel.runtime.editing_paths = vec![path(0)];
        load(&mut panel);
        let at = button_center(label);
        point(&mut panel, at, Some(true));
        panel.focus = 1;
        panel.runtime.editing_paths = vec![path(1)];
        point(&mut panel, at, Some(false));
        assert!(!crate::editor::white_balance::active(&panel.ctx), "{label}");
        assert!(!crate::editor::direct_color::active(&panel.ctx), "{label}");
    }
}

#[test]
fn escape_cancels_a_number_press_while_auto_is_pending() {
    use crate::photo_tools::{select, selected, Tool};

    let (mut panel, pos) = pending_sharpening();
    select(&panel.ctx, Tool::Loupe);
    point(&mut panel, pos, Some(true));
    panel.frame(vec![entry_key(egui::Key::Escape)]);
    point(&mut panel, pos, Some(false));
    assert_eq!(selected(&panel.ctx), Tool::Loupe);
    assert!(!panel.ctx.text_edit_focused());
    assert!(panel.batches.is_empty());
}

#[test]
fn escape_after_tabbing_to_a_number_belongs_to_the_entry() {
    use crate::photo_tools::{select, selected, Tool};

    let mut panel = Panel::new(photos());
    load(&mut panel);
    select(&panel.ctx, Tool::Loupe);
    panel.click(exposure_value(&panel));
    panel.frame(vec![entry_key(egui::Key::Tab)]);
    panel.frame(vec![entry_key(egui::Key::Escape)]);
    assert_eq!(selected(&panel.ctx), Tool::Loupe);
}

#[test]
fn escape_after_clicking_a_number_belongs_to_the_entry() {
    use crate::photo_tools::{select, selected, Tool};

    let mut panel = Panel::new(photos());
    load(&mut panel);
    select(&panel.ctx, Tool::Loupe);
    panel.click(exposure_value(&panel));
    panel.frame(vec![entry_key(egui::Key::Escape)]);
    assert_eq!(selected(&panel.ctx), Tool::Loupe);
    panel.frame(vec![entry_key(egui::Key::Escape)]);
    assert_eq!(selected(&panel.ctx), Tool::Pointer);
}

#[test]
fn escape_cancels_the_slider_before_the_selected_photo_tool() {
    use crate::photo_tools::{select, selected, Tool};

    for press in [exposure_track, exposure_value] {
        for (move_first, move_after) in [(false, false), (false, true), (true, true)] {
            let mut start = photos();
            start[0].exposure = -3.;
            start[1].exposure = 1.;
            let mut panel = Panel::new(start.clone());
            load(&mut panel);
            select(&panel.ctx, Tool::Loupe);
            let pos = press(&panel);
            point(&mut panel, pos, Some(true));
            assert_eq!(panel.settings(0).exposure, start[0].exposure);
            if move_first {
                point(&mut panel, pos + egui::vec2(25., 0.), None);
                assert_ne!(panel.settings(0).exposure, start[0].exposure);
            }
            panel.frame(vec![entry_key(egui::Key::Escape)]);
            let moved = if move_after {
                pos + egui::vec2(40., 0.)
            } else {
                pos
            };
            if move_after {
                point(&mut panel, moved, None);
            }
            point(&mut panel, moved, Some(false));
            for (index, recipe) in start.iter().enumerate() {
                assert_eq!(panel.settings(index), *recipe);
                assert!(panel.saved(index).is_none());
            }
            assert_eq!(selected(&panel.ctx), Tool::Loupe);
            panel.frame(vec![entry_key(egui::Key::Escape)]);
            assert_eq!(selected(&panel.ctx), Tool::Pointer);
        }
    }
}

#[test]
fn escape_restores_each_authored_exposure_without_saving_a_preview() {
    let mut start = photos();
    start[0].exposure_auto = true;
    start[1].exposure_auto = false;
    let mut panel = Panel::new(start.clone());
    load(&mut panel);
    let pos = exposure_track(&panel);
    point(&mut panel, pos, Some(true));
    let moved = pos + egui::vec2(25., 0.);
    point(&mut panel, moved, None);
    assert!(!panel.settings(0).exposure_auto);
    assert_ne!(panel.settings(1).exposure, start[1].exposure);
    panel.frame(vec![entry_key(egui::Key::Escape)]);
    point(&mut panel, moved + egui::vec2(15., 0.), None);
    point(&mut panel, moved, Some(false));
    for (index, recipe) in start.iter().enumerate() {
        assert!(panel.settings(index) == *recipe);
        assert!(panel.saved(index).is_none());
    }
}

#[test]
fn a_drag_commits_its_original_photos_on_release_focus_loss_or_navigation() {
    enum End {
        Release,
        FocusLoss,
        Navigate,
    }
    for end in [End::Release, End::FocusLoss, End::Navigate] {
        let mut p = Panel::new(photos());
        load(&mut p);
        let pos = exposure_track(&p);
        point(&mut p, pos, Some(true));
        let moved = pos + egui::vec2(20., 0.);
        point(&mut p, moved, None);
        let live = [p.settings(0), p.settings(1)];
        assert!(p.saved(0).is_none() && p.saved(1).is_none());
        match end {
            End::Release => point(&mut p, moved, Some(false)),
            End::FocusLoss => p.window_frame(vec![], false),
            End::Navigate => {
                p.runtime.sync(&[path(1)], &[path(1)], 1, &mut p.sidecars);
                assert!(!p.runtime.loaded(&path(0)));
            }
        }
        for (index, recipe) in live.iter().enumerate() {
            assert!(p.saved(index) == Some(recipe));
        }
    }
}

fn reset_tone_with_live_defaults(panel: &mut Panel) {
    use crate::editor::{Action, Scope, Section};
    assert!(observed_button("Reset Tone").enabled);
    click_in_one_frame(panel, button_center("Reset Tone"));
    let [Action::Reset {
        scope,
        camera,
        paths,
    }] = panel.actions.as_slice()
    else {
        panic!("expected a reset")
    };
    assert_eq!(*scope, Scope::Tool(Section::Tone));
    assert!(!camera);
    let mut defaults = foveonic::render::RecipeDefaults::default();
    let mut desired = photos()[0].clone();
    desired.exposure_auto = true;
    desired.tone.contrast = 0.25;
    let family = panel.records[&path(0)].record.family;
    crate::editor::set_default(
        defaults.0.entry(family).or_default(),
        *scope,
        &desired,
        family,
    );
    panel
        .runtime
        .reset(
            paths,
            *scope,
            Some(&defaults),
            &|p| panel.records.get(p).map(|m| &m.record),
            &mut panel.sidecars,
        )
        .unwrap();
}

#[test]
fn tone_reset_uses_live_defaults_for_each_photo_with_a_summary() {
    crate::automation::enable();
    for focus in 0..2 {
        let mut panel = Panel::new(photos());
        panel.focus = focus;
        load(&mut panel);
        summary_only(&mut panel, 1);
        reset_tone_with_live_defaults(&mut panel);
        for index in 0..2 {
            let saved = panel.saved(index).unwrap();
            assert!(saved.exposure_auto);
            assert_eq!(saved.tone.contrast, 0.25);
            assert_eq!(saved, &panel.settings(index));
        }
    }
}

#[test]
fn unavailable_sibling_excludes_itself_from_reset_and_blocks_whole_selection_picks() {
    crate::automation::enable();
    for focus in 0..2 {
        for unreadable in [false, true] {
            let mut panel = Panel::with_models(photos(), [MERRILL, "SIGMA dp2 Quattro"]);
            panel.focus = focus;
            load(&mut panel);
            if unreadable {
                panel.records.remove(&path(1));
                summary_only(&mut panel, 1);
            }
            assert!(!observed_button("Pick white balance").enabled);
            assert!(!panel.runtime.can_sample());
            reset_tone_with_live_defaults(&mut panel);
            assert_eq!(panel.saved(0).unwrap().tone.contrast, 0.25);
            assert_eq!(panel.settings(1), photos()[1]);
            assert!(panel.saved(1).is_none());
        }
    }
}
