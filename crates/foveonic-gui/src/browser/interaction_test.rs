//! Exercises workspace shortcuts, text focus, organizer selection, and virtualized scrolling with real egui input.

use super::*;
use crate::preferences::Organizer;
use crate::DiscardTextures as _;

struct Fixture {
    ctx: egui::Context,
    browser: Browser,
    selected: Option<PathBuf>,
    mode: Organizer,
    width: f32,
    header: bool,
    text: String,
    control_checked: bool,
    control_actions: usize,
    number: f64,
    preserve_viewport: Option<bool>,
    copied: Vec<String>,
    settings: bool,
    settings_actions: Vec<(crate::shortcuts::Action, Option<String>)>,
}

fn unrated() -> Fixture {
    let mut fixture = Fixture::new(Organizer::List);
    fixture.browser.import_mode = true;
    fixture.browser.show_ratings = true;
    fixture.browser.filter.rating = query::RatingFilter::Unrated;
    fixture.browser.query_dirty = true;
    fixture.select_first();
    fixture
}

fn key_press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn search_limits_browser_commands_and_preserves_the_comparison() {
    let mut f = Fixture::new(Organizer::List);
    f.header = true;
    f.width = 510.;
    f.select_first();
    for _ in 0..2 {
        f.frame(vec![key_press(
            egui::Key::ArrowRight,
            egui::Modifiers::SHIFT,
        )]);
    }
    let group = f.browser.files[..3].to_vec();
    let focus = group[2].clone();
    assert_eq!(f.selected.as_ref(), Some(&focus));
    let entry = f.ctx.read_response(search_id()).unwrap();
    f.click(entry.rect.center());
    f.frame(vec![egui::Event::Text("-01".into())]);
    assert_eq!(f.browser.processing_selection(Some(&focus)), group[1..2]);
    assert_eq!(f.browser.viewport_group(Some(&focus)), group);
    assert_eq!(f.selected.as_ref(), Some(&focus));
    f.frame(vec![egui::Event::Text("z".into())]);
    assert!(f.browser.processing_selection(Some(&focus)).is_empty());
    assert_eq!(f.browser.viewport_group(Some(&focus)), group);
    for _ in 0..4 {
        f.key(egui::Key::Backspace, false);
    }
    assert_eq!(f.browser.processing_selection(Some(&focus)), group);
}

#[test]
fn rating_a_group_advances_past_the_group_in_the_order_shown() {
    for stars in [false, true] {
        let mut f = unrated();
        for file in &f.browser.files {
            f.browser.records.entry(file.clone()).or_default();
        }
        f.browser.sort.field = Field::Rating;
        f.frame(vec![]);
        let group = f.browser.files[..4].to_vec();
        f.frame(vec![key_press(
            egui::Key::ArrowRight,
            egui::Modifiers::SHIFT,
        )]);
        let frame = f.frame(vec![key_press(
            egui::Key::ArrowRight,
            egui::Modifiers::SHIFT,
        )]);
        if stars {
            f.click(frame.stars[3]);
        } else {
            f.key(egui::Key::Num4, false);
        }
        f.frame(vec![]);
        assert!(group[..3].iter().all(|p| f.browser.rating(p).stars() == 4));
        assert_eq!(f.selected.as_ref(), Some(&group[3]));
        assert_eq!(
            f.browser.processing_selection(f.selected.as_deref()),
            group[3..]
        );
    }
}

#[test]
fn rapid_culling_uses_the_remaining_results_for_each_key() {
    for second in [egui::Key::Num5, egui::Key::ArrowRight] {
        let mut f = unrated();
        f.frame(vec![
            key_press(egui::Key::Num4, egui::Modifiers::NONE),
            key_press(second, egui::Modifiers::NONE),
        ]);
        f.frame(vec![]);
        assert_eq!(f.browser.rating(&f.browser.files[0]).stars(), 4);
        let expected = if second == egui::Key::Num5 { 5 } else { 0 };
        assert_eq!(f.browser.rating(&f.browser.files[1]).stars(), expected);
        assert_eq!(f.index(), Some(2));
    }
}

#[test]
fn navigation_after_rating_the_last_match_agrees_across_frames() {
    for same_frame in [false, true] {
        let mut f = unrated();
        f.browser.filter.text = "image-0".into();
        f.browser.query_dirty = true;
        for _ in 0..9 {
            f.key(egui::Key::ArrowRight, false);
        }
        let rate = key_press(egui::Key::Num5, egui::Modifiers::NONE);
        let navigate = key_press(egui::Key::ArrowRight, egui::Modifiers::NONE);
        if same_frame {
            f.frame(vec![rate, navigate]);
        } else {
            f.frame(vec![rate]);
            f.frame(vec![navigate]);
        }
        assert_eq!(f.index(), Some(0));
    }
}

#[test]
fn toggling_import_visibility_does_not_advance_a_photo_outside_the_search() {
    let mut f = unrated();
    for _ in 0..2 {
        f.frame(vec![key_press(
            egui::Key::ArrowRight,
            egui::Modifiers::SHIFT,
        )]);
    }
    let group = f.browser.files[..3].to_vec();
    f.browser.filter.text = "-01".into();
    f.browser.query_dirty = true;
    for _ in 0..2 {
        let eye = f.frame(vec![]).eye.unwrap().center();
        f.click(eye);
        assert_eq!(f.index(), Some(2));
        assert_eq!(f.browser.viewport_group(f.selected.as_deref()), group);
    }
}

#[test]
fn rating_the_last_match_clears_the_view_even_with_earlier_matches() {
    let mut f = unrated();
    f.browser.filter.text = "image-0".into();
    f.browser.query_dirty = true;
    for _ in 0..9 {
        f.key(egui::Key::ArrowRight, false);
    }
    assert_eq!(f.index(), Some(9));
    f.key(egui::Key::Num5, false);
    f.frame(vec![]);
    assert!(f.selected.is_none());
    assert!(f.browser.processing_selection(None).is_empty());
    f.frame(vec![key_press(egui::Key::A, egui::Modifiers::COMMAND)]);
    assert_eq!(f.index(), Some(0));
    assert_eq!(f.browser.processing_selection(None), f.browser.files[..9]);
}

#[test]
fn star_keys_rate_highlighted_photos_without_loading_and_respect_text_fields() {
    for mode in [Organizer::Icons, Organizer::List, Organizer::Large] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        fixture.select_first();
        fixture.key(egui::Key::Num4, false);
        let first = fixture.selected.clone().unwrap();
        assert_eq!(fixture.browser.rating(&first).stars(), 4);
        fixture.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        fixture.key(egui::Key::Num2, false);
        assert!(fixture
            .browser
            .files
            .iter()
            .all(|path| fixture.browser.rating(path).stars() == 2));
        assert_eq!(fixture.selected.as_ref(), Some(&first));
        let frame = fixture.frame(vec![]);
        fixture.click(frame.field.center());
        fixture.key(egui::Key::Num5, false);
        assert_eq!(fixture.browser.rating(&first).stars(), 2);
        fixture.click(frame.outside.center());
        fixture.key(egui::Key::Num0, false);
        assert!(fixture
            .browser
            .files
            .iter()
            .all(|path| fixture.browser.rating(path).stars() == 0));
        for (key, stars) in [
            (egui::Key::Num0, 0),
            (egui::Key::Num1, 1),
            (egui::Key::Num2, 2),
            (egui::Key::Num3, 3),
            (egui::Key::Num4, 4),
            (egui::Key::Num5, 5),
        ] {
            fixture.key(key, false);
            assert!(fixture
                .browser
                .files
                .iter()
                .all(|path| fixture.browser.rating(path).stars() == stars));
        }
        assert!(!fixture.browser.show_ratings);
    }
}

#[test]
fn ratings_toggle_is_initially_off_and_preserves_reviews_and_selection_in_every_view() {
    for mode in [Organizer::Icons, Organizer::List, Organizer::Large] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        let frame = fixture.select_first();
        assert!(!fixture.browser.show_ratings);
        assert!(frame.stars.is_empty());
        if mode == Organizer::List {
            assert!(!frame.labels.iter().any(|label| label == "Rating"));
        }
        fixture.key(egui::Key::Num3, false);
        let selected = fixture.selected.clone().unwrap();
        let frame = fixture.frame(vec![]);
        let visible = fixture.click(frame.controls.ratings.rect.center());
        assert!(fixture.browser.show_ratings);
        assert_eq!(visible.stars.is_empty(), mode == Organizer::Icons);
        assert_eq!(fixture.selected.as_ref(), Some(&selected));
        if mode == Organizer::List {
            assert!(visible.labels.iter().any(|label| label == "Rating"));
        }
        let hidden = fixture.click(visible.controls.ratings.rect.center());
        assert!(!fixture.browser.show_ratings);
        assert!(hidden.stars.is_empty());
        assert_eq!(fixture.selected.as_ref(), Some(&selected));
        assert_eq!(fixture.browser.rating(&selected).stars(), 3);
        assert!(fixture.browser.marks.is_empty());
    }
}

#[test]
fn clicking_stars_rates_the_highlighted_set_without_reopening_or_import_picking() {
    for mode in [Organizer::List, Organizer::Large] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.show_ratings = true;
        fixture.browser.import_mode = true;
        fixture.select_first();
        let frame = fixture.frame(vec![egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        }]);
        let viewed = fixture.selected.clone();
        assert_eq!(fixture.browser.highlighted.len(), 2);
        fixture.click(frame.stars[3]);
        assert_eq!(fixture.selected, viewed);
        assert!(fixture
            .browser
            .processing_selection(viewed.as_deref())
            .iter()
            .all(|path| fixture.browser.rating(path).stars() == 4));
        assert!(fixture.browser.marks.is_empty());
        let frame = fixture.frame(vec![]);
        fixture.click(frame.stars[3]);
        assert!(fixture
            .browser
            .processing_selection(viewed.as_deref())
            .iter()
            .all(|path| fixture.browser.rating(path).stars() == 0));
        assert_eq!(fixture.selected, viewed);
    }
}

#[test]
fn query_order_is_shared_by_processing_and_navigation_without_reopening_the_view() {
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.browser.import_mode = true;
    fixture.select_first();
    let active = fixture.selected.clone().unwrap();
    let second = fixture.browser.files[1].clone();
    fixture.browser.rate(
        std::slice::from_ref(&second),
        foveonic::review::Rating::try_from(5).unwrap(),
    );
    fixture.browser.filter.rating = query::RatingFilter::AtLeast(3);
    fixture.browser.sort = Sort {
        field: Field::Rating,
        reverse: true,
    };
    fixture.browser.query_dirty = true;
    fixture.frame(vec![]);
    assert_eq!(fixture.selected.as_ref(), Some(&active));
    assert!(fixture
        .browser
        .processing_selection(Some(&active))
        .is_empty());
    fixture.key(egui::Key::ArrowRight, false);
    assert_eq!(fixture.selected.as_ref(), Some(&second));
    assert_eq!(
        fixture.browser.processing_selection(Some(&second)),
        [second]
    );
}

#[test]
fn large_view_rows_follow_oriented_dimensions_instead_of_stretching_images() {
    let mut fixture = Fixture::new(Organizer::Large);
    let path = fixture.browser.files[0].clone();
    fixture
        .browser
        .records
        .entry(path.clone())
        .or_default()
        .extent = Some([200, 300]);
    let portrait = fixture.browser.large_height(&path, 312.);
    fixture.browser.records.get_mut(&path).unwrap().extent = Some([300, 200]);
    let landscape = fixture.browser.large_height(&path, 312.);
    assert_eq!(portrait - landscape, 250.);
}

#[test]
fn responsive_header_stays_inside_the_pane_with_long_queries_and_import_counts() {
    for width in [220., 350., 600.] {
        for import in [false, true] {
            let context = egui::Context::default();
            crate::widgets::install_style(&context);
            let mut browser = Browser::new(context.clone());
            browser.files = (0..120)
                .map(|index| PathBuf::from(format!("photo-{index}.x3f")))
                .collect();
            browser.import_mode = import;
            browser.filter.text =
                "a long filename query that must scroll within its text field".into();
            let mut mode = Organizer::Icons;
            for _ in 0..3 {
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1000., 600.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::Panel::left("browser header bounds")
                            .exact_size(width)
                            .show(ui, |ui| {
                                let right = ui.max_rect().right();
                                browser.header(
                                    ui,
                                    &mut mode,
                                    ui.scope_id().with("organizer focus"),
                                );
                                assert!(
                                    ui.min_rect().right() <= right + 1.,
                                    "header overflow at width {width}, import {import}: {:?} versus {right}", ui.min_rect()
                                );
                            });
                    },
                ).discard_textures();
            }
        }
    }
}
struct ControlFrame {
    button: egui::Response,
    checkbox: egui::Response,
    slider: egui::Response,
    number: egui::Response,
    ratings: egui::Response,
}
struct Frame {
    focus: egui::Id,
    grid: egui::Rect,
    outside: egui::Rect,
    field: egui::Rect,
    offset: f32,
    markers: Vec<egui::Pos2>,
    stars: Vec<egui::Pos2>,
    eye: Option<egui::Rect>,
    controls: ControlFrame,
    labels: Vec<String>,
    green_border: bool,
    restore: Option<egui::Pos2>,
    copy_path: Option<egui::Pos2>,
    texts: Vec<(String, egui::Pos2)>,
    cursor: egui::CursorIcon,
}
impl Fixture {
    fn new(mode: Organizer) -> Self {
        let ctx = egui::Context::default();
        crate::widgets::install_style(&ctx);
        let mut browser = Browser::new(ctx.clone());
        browser.files = (0..60)
            .map(|i| PathBuf::from(format!("image-{i:02}.x3f")))
            .collect();
        browser.reindex_files();
        // These fixtures test interaction without asynchronous file reads.
        browser.cache = browser.files.iter().map(|p| (p.clone(), None)).collect();
        Self {
            ctx,
            browser,
            selected: None,
            mode,
            width: 350.,
            header: false,
            text: String::new(),
            control_checked: false,
            control_actions: 0,
            number: 0.5,
            preserve_viewport: None,
            copied: Vec::new(),
            settings: false,
            settings_actions: Vec::new(),
        }
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> Frame {
        self.preserve_viewport = None;
        let mut result = None;
        let modifiers = events
            .iter()
            .rev()
            .find_map(|event| match event {
                egui::Event::Key { modifiers, .. }
                | egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900., 400.),
            )),
            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                .chain(events)
                .collect(),
            ..Default::default()
        };
        let mut browser_actions = Vec::new();
        for invocation in crate::shortcuts::capture(
            &self.ctx,
            &mut input,
            crate::shortcuts::Availability {
                browser: !self.browser.files.is_empty(),
                import: self.browser.import_mode,
                settings: self.settings,
                viewport_hovered: false,
                framing_active: false,
            },
        ) {
            if let crate::shortcuts::Action::Browser(action) = invocation.action {
                browser_actions.push((action, invocation.modifiers));
            } else {
                self.settings_actions
                    .push((invocation.action, invocation.text));
            }
        }
        self.browser.set_actions(browser_actions);
        let output = self
            .ctx
            .run_ui(input, |ui| {
                let mut grid = egui::Rect::NOTHING;
                let mut focus = egui::Id::NULL;
                let mut offset = 0.;
                let mut eye = None;
                let mut controls = None;
                egui::Panel::top("test toolbar").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let button = ui.button("Action");
                        if button.clicked() {
                            self.control_actions += 1;
                        }
                        let checkbox = ui.checkbox(&mut self.control_checked, "Option");
                        let slider = ui
                            .add(egui::Slider::new(&mut self.number, 0.0..=1.0).show_value(false));
                        let number = ui.add(egui::DragValue::new(&mut self.number).speed(0.1));
                        let ratings = self.browser.ratings_button(ui);
                        controls = Some(ControlFrame {
                            button,
                            checkbox,
                            slider,
                            number,
                            ratings,
                        });
                    });
                });
                egui::Panel::left("test organizer")
                    .exact_size(self.width)
                    .show(ui, |ui| {
                        focus = ui.make_persistent_id("organizer focus");
                        if self.header {
                            self.browser.header(ui, &mut self.mode, focus);
                        } else if self.browser.import_mode {
                            eye = Some(self.browser.visibility_button(ui, focus).rect);
                        }
                        grid = ui.available_rect_before_wrap();
                        match self
                            .browser
                            .organizer(ui, self.selected.as_deref(), self.mode)
                        {
                            Navigation::Stay => {}
                            Navigation::Clear => self.selected = None,
                            Navigation::Open {
                                path,
                                preserve_viewport,
                            } => {
                                self.preserve_viewport = Some(preserve_viewport);
                                self.selected = Some(path);
                            }
                        }
                        offset = egui::scroll_area::State::load(
                            ui.ctx(),
                            ui.make_persistent_id(egui::IdSalt::new("organizer items")),
                        )
                        .unwrap_or_default()
                        .unclamped_offset()
                        .y;
                    });
                egui::CentralPanel::default().show(ui, |ui| {
                    let outside = ui.label("Click here without focusing another control").rect;
                    let field = ui.text_edit_singleline(&mut self.text).rect;
                    result = Some(Frame {
                        focus,
                        grid,
                        outside,
                        field,
                        offset,
                        markers: Vec::new(),
                        stars: Vec::new(),
                        eye,
                        controls: controls.take().unwrap(),
                        labels: Vec::new(),
                        green_border: false,
                        restore: None,
                        copy_path: None,
                        texts: Vec::new(),
                        cursor: egui::CursorIcon::Default,
                    });
                });
            })
            .discard_textures();
        let mut result = result.unwrap();
        result.cursor = output.platform_output.cursor_icon;
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied.push(text.clone());
            }
        }
        if self.mode == Organizer::List {
            result.grid.min.y += super::items::LIST_HEADER;
            // Layout indices start below the list header. A negative image
            // offset means part of that header is still visible above them.
            result.offset -= super::items::LIST_HEADER;
        }
        result.labels = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            })
            .collect();
        result.green_border = output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect) if rect.stroke.color == super::items::PICK_BORDER)
        });
        result.restore = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Restore for review" => {
                Some(text.pos + text.galley.size() / 2.)
            }
            _ => None,
        });
        result.copy_path = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Copy file path" => {
                Some(text.pos + text.galley.size() / 2.)
            }
            _ => None,
        });
        result.texts = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.job.text.clone(),
                    text.pos + text.galley.size() / 2.,
                )),
                _ => None,
            })
            .collect();
        result.markers = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if (rect.rect.width() - rect.rect.height()).abs() < 0.01
                        && rect.rect.width() < 20.
                        && rect.stroke.width > 0.
                        && result.grid.contains(rect.rect.center()) =>
                {
                    Some(rect.rect.center())
                }
                _ => None,
            })
            .collect();
        result.stars = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if matches!(text.galley.job.text.as_str(), "★" | "·") => {
                    Some(text.pos + text.galley.size() / 2.)
                }
                _ => None,
            })
            .collect();
        result
    }
    fn click(&mut self, pos: egui::Pos2) -> Frame {
        self.modified_click(pos, egui::Modifiers::NONE)
    }
    fn modified_click(&mut self, pos: egui::Pos2, modifiers: egui::Modifiers) -> Frame {
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                },
            ]);
        }
        self.frame(vec![])
    }
    fn key(&mut self, key: egui::Key, repeat: bool) -> Frame {
        self.frame(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: Default::default(),
        }])
    }
    fn index(&self) -> Option<usize> {
        self.selected
            .as_ref()
            .and_then(|p| self.browser.files.iter().position(|file| file == p))
    }
    fn focused(&self, frame: &Frame) -> bool {
        self.ctx.memory(|memory| memory.has_focus(frame.focus))
    }
    fn select_first(&mut self) -> Frame {
        self.frame(vec![]);
        let frame = self.frame(vec![]);
        self.click(frame.grid.min + egui::vec2(30., 20.))
    }
}

#[test]
fn arrow_geometry_handles_edges_partial_rows_and_empty_folders() {
    use egui::Key::*;
    for (current, count, columns, key, expected) in [
        (None, 0, 3, ArrowRight, None),
        (None, 8, 3, ArrowDown, Some(0)),
        (Some(0), 8, 3, ArrowLeft, Some(0)),
        (Some(0), 8, 3, ArrowUp, Some(0)),
        (Some(2), 8, 3, ArrowUp, Some(2)),
        (Some(6), 8, 3, ArrowDown, Some(6)),
        (Some(2), 8, 3, ArrowRight, Some(3)),
        (Some(5), 8, 3, ArrowDown, Some(7)),
        (Some(7), 8, 3, ArrowDown, Some(7)),
        (Some(7), 8, 3, ArrowRight, Some(7)),
        (Some(7), 8, 3, ArrowUp, Some(4)),
    ] {
        let files = (0..count)
            .map(|i| PathBuf::from(format!("{i}.x3f")))
            .collect::<Vec<_>>();
        let layout = folders::Layout::new(&files, None, columns, |_| GRID_TILE_HEIGHT, 20., 6.);
        assert_eq!(layout.arrow(current, key), expected);
    }
}

#[test]
fn review_shortcuts_require_import_mode_and_respect_text_focus_and_arrows_skip_hidden_files() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.select_first();
        let first = fixture.selected.clone().unwrap();
        fixture.key(egui::Key::Space, false);
        assert_eq!(fixture.browser.mark(&first), Mark::Unmarked);
        fixture.browser.import_mode = true;
        fixture.key(egui::Key::Space, false);
        assert_eq!(fixture.browser.mark(&first), Mark::Pick);
        let frame = fixture.frame(vec![]);
        fixture.click(frame.field.center());
        fixture.key(egui::Key::Space, false);
        fixture.key(egui::Key::Delete, false);
        assert_eq!(fixture.browser.mark(&first), Mark::Pick);
        fixture
            .browser
            .recorded_marks
            .insert(fixture.browser.files[1].clone(), Mark::Imported);
        fixture.browser.refresh_filter();
        let frame = fixture.frame(vec![]);
        fixture.click(frame.grid.min + egui::vec2(30., 20.));
        fixture.key(egui::Key::ArrowRight, false);
        assert_eq!(fixture.index(), Some(2));
    }
}

#[test]
fn select_all_and_space_toggle_only_visible_eligible_photos_without_changing_the_viewed_photo() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        let imported = fixture.browser.files[1].clone();
        fixture
            .browser
            .recorded_marks
            .insert(imported.clone(), Mark::Imported);
        fixture.browser.refresh_filter();
        fixture.select_first();
        let active = fixture.selected.clone();
        fixture.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        assert_eq!(fixture.browser.highlighted.len(), 59);
        for check in [true, false] {
            fixture.key(egui::Key::Space, false);
            assert_eq!(
                fixture
                    .browser
                    .files
                    .iter()
                    .filter(|path| fixture.browser.mark(path) == Mark::Pick)
                    .count(),
                if check { 59 } else { 0 }
            );
            assert_eq!(fixture.selected, active);
            assert_eq!(fixture.browser.mark(&imported), Mark::Imported);
        }
        fixture
            .browser
            .marks
            .insert(fixture.browser.files[0].clone(), Mark::Pick);
        fixture.key(egui::Key::Space, false);
        assert_eq!(
            fixture
                .browser
                .files
                .iter()
                .filter(|path| fixture.browser.mark(path) == Mark::Pick)
                .count(),
            59
        );
    }
}

#[test]
fn checkbox_and_eye_clicks_do_not_select_or_reopen_a_photo_and_delete_unchecks_and_advances() {
    for mode in [Organizer::List, Organizer::Large] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        let frame = fixture.select_first();
        let first = fixture.selected.clone().unwrap();
        let checkbox = frame.markers[0];
        fixture.click(checkbox);
        assert_eq!(fixture.browser.mark(&first), Mark::Pick);
        assert_eq!(fixture.index(), Some(0));
        fixture.browser.hide_reviewed = false;
        fixture.key(egui::Key::Backspace, false);
        assert_eq!(fixture.browser.mark(&first), Mark::Hidden);
        assert!(fixture.browser.hide_reviewed);
        assert_eq!(fixture.index(), Some(1));
        assert_eq!(fixture.browser.files.len(), 60);
        let frame = fixture.frame(vec![]);
        let frame = fixture.click(frame.eye.unwrap().center());
        assert!(!fixture.browser.hide_reviewed);
        assert!(fixture.focused(&frame));
        let active = fixture.selected.clone();
        // The eye occupies the same caption position as the original checkbox.
        fixture.click(checkbox);
        assert_eq!(fixture.browser.mark(&first), Mark::Unmarked);
        assert_eq!(fixture.selected, active);
        fixture
            .browser
            .recorded_marks
            .insert(first.clone(), Mark::Imported);
        fixture.browser.marks.remove(&first);
        fixture.frame(vec![]);
        fixture.click(checkbox);
        assert_eq!(fixture.browser.mark(&first), Mark::Unmarked);
        assert_eq!(fixture.browser.recorded_marks[&first], Mark::Imported);
    }
}

#[test]
fn dense_grid_uses_pick_borders_and_can_restore_hidden_photos() {
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.browser.import_mode = true;
    fixture.browser.show_ratings = true;
    let frame = fixture.select_first();
    let first = fixture.selected.clone().unwrap();
    assert!(frame.stars.is_empty());
    assert!(frame.markers.is_empty());
    assert!(!frame.labels.iter().any(|label| label.starts_with("image-")));
    assert!(!frame.green_border);

    let frame = fixture.key(egui::Key::Space, false);
    assert_eq!(fixture.browser.mark(&first), Mark::Pick);
    assert!(frame.green_border);
    assert_eq!(fixture.selected.as_ref(), Some(&first));
    fixture.key(egui::Key::Backspace, false);
    assert_eq!(fixture.browser.mark(&first), Mark::Hidden);
    let frame = fixture.frame(vec![]);
    let frame = fixture.click(frame.eye.unwrap().center());
    let active = fixture.selected.clone();
    let point = frame.grid.min + egui::vec2(30., 20.);
    for pressed in [true, false] {
        fixture.frame(vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    let frame = fixture.frame(vec![]);
    fixture.click(frame.restore.expect("restore action in dense grid menu"));
    assert_eq!(fixture.browser.mark(&first), Mark::Unmarked);
    assert_eq!(fixture.selected, active);
}

#[test]
fn file_menus_copy_absolute_paths_without_changing_photo_selection_in_every_view() {
    for mode in [Organizer::Icons, Organizer::List, Organizer::Large] {
        for import in [false, true] {
            let mut fixture = Fixture::new(mode);
            fixture.browser.import_mode = import;
            let frame = fixture.select_first();
            let active = fixture.selected.clone();
            let point = frame.grid.min + egui::vec2(30., 20.);
            for pressed in [true, false] {
                fixture.frame(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            let frame = fixture.frame(vec![]);
            fixture.click(frame.copy_path.expect("file menu in every browser view"));
            assert_eq!(
                fixture.copied,
                vec![std::path::absolute(active.as_ref().unwrap())
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()]
            );
            assert_eq!(fixture.selected, active);
            assert!(fixture.browser.marks.is_empty());
        }
    }
}

#[test]
fn file_menus_copy_and_paste_settings_through_the_shortcut_path_for_selected_photos() {
    use crate::shortcuts::Action;
    let text = |frame: &Frame, label: &str| {
        frame
            .texts
            .iter()
            .find_map(|(text, pos)| (text == label).then_some(*pos))
    };
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.ctx.set_os(egui::os::OperatingSystem::Windows);
    fixture.settings = true;
    let frame = fixture.select_first();
    let first = frame.grid.min + egui::vec2(30., 20.);
    let second = frame.grid.min + egui::vec2(frame.grid.width() / 2. + 30., 20.);
    let open_menu = |fixture: &mut Fixture, pos| {
        for pressed in [true, false] {
            fixture.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        fixture.frame(vec![])
    };

    let menu = open_menu(&mut fixture, first);
    assert!(text(&menu, "Ctrl+Shift+C").is_some());
    assert!(text(&menu, "Ctrl+Shift+V").is_some());
    // The click's settling frame runs the request.
    fixture.click(text(&menu, "Copy settings").unwrap());
    assert_eq!(fixture.settings_actions, [(Action::CopySettings, None)]);

    let menu = open_menu(&mut fixture, first);
    fixture.click(text(&menu, "Paste settings").unwrap());
    fixture.frame(vec![egui::Event::Paste("recipe".into())]);
    assert_eq!(
        fixture.settings_actions[1..],
        [(Action::PasteSettings, Some("recipe".into()))]
    );

    // Settings commands do not act on a photo outside the selection.
    let menu = open_menu(&mut fixture, second);
    fixture.click(text(&menu, "Paste settings").unwrap());
    fixture.frame(vec![egui::Event::Paste("recipe".into())]);
    assert_eq!(fixture.settings_actions.len(), 2);
}

#[test]
fn command_and_shift_click_highlight_ranges_without_checking_them() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        let frame = fixture.select_first();
        let second = if mode == Organizer::Icons {
            frame.grid.min + egui::vec2(frame.grid.width() / 2. + 30., 20.)
        } else {
            frame.grid.min + egui::vec2(30., 66.)
        };
        fixture.modified_click(second, egui::Modifiers::COMMAND);
        assert_eq!(fixture.browser.highlighted.len(), 2);
        assert_eq!(fixture.index(), Some(1));
        let frame = fixture.frame(vec![]);
        fixture.modified_click(
            frame.grid.min + egui::vec2(30., 20.),
            egui::Modifiers::SHIFT,
        );
        assert_eq!(fixture.browser.highlighted.len(), 2);
        assert!(fixture.browser.marks.is_empty());
    }
}

#[test]
fn browse_processing_uses_highlights_in_browser_order_and_falls_back_to_the_view() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.select_first();
        fixture.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        assert_eq!(
            fixture
                .browser
                .processing_selection(fixture.selected.as_deref()),
            fixture.browser.files
        );
        fixture.browser.highlighted = [
            fixture.browser.files[9].clone(),
            fixture.browser.files[2].clone(),
        ]
        .into();
        assert_eq!(
            fixture
                .browser
                .processing_selection(fixture.selected.as_deref()),
            [
                fixture.browser.files[2].clone(),
                fixture.browser.files[9].clone()
            ]
        );
        fixture.browser.highlighted.clear();
        assert_eq!(
            fixture
                .browser
                .processing_selection(fixture.selected.as_deref()),
            [fixture.selected.clone().unwrap()]
        );
        assert!(fixture.browser.processing_selection(None).is_empty());
    }
}

#[test]
fn hiding_every_visible_photo_clears_the_active_selection() {
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.browser.import_mode = true;
    fixture.browser.files.truncate(1);
    fixture.select_first();
    fixture.key(egui::Key::Delete, false);
    assert!(fixture.selected.is_none());
}

#[test]
fn background_import_history_changes_do_not_move_the_viewed_photo() {
    for search in ["", "-01"] {
        let mut fixture = Fixture::new(Organizer::Icons);
        fixture.browser.import_mode = true;
        fixture.select_first();
        let active = fixture.selected.clone().unwrap();
        fixture.browser.filter.text = search.into();
        fixture.browser.query_dirty = true;
        fixture.frame(vec![]);
        fixture
            .browser
            .recorded_marks
            .insert(active.clone(), Mark::Imported);
        fixture.browser.refresh_filter();
        fixture.frame(vec![]);
        assert!(fixture.browser.excluded.contains(&active));
        assert_eq!(fixture.selected.as_ref(), Some(&active));
        let before = fixture.browser.selection_generation();
        let eye = fixture.frame(vec![]).eye.unwrap().center();
        assert!(fixture.browser.viewport_group(Some(&active)).is_empty());
        fixture.click(eye);
        assert_eq!(fixture.browser.viewport_group(Some(&active)), [active]);
        assert_ne!(before, fixture.browser.selection_generation());
    }
}

#[test]
fn clicking_an_image_gives_the_whole_organizer_persistent_arrow_focus() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        let frame = fixture.select_first();
        assert_eq!(fixture.index(), Some(0));
        assert!(fixture.focused(&frame));
        let stride = if mode == Organizer::Icons {
            super::icon_columns(frame.grid.width())
        } else {
            1
        };
        for repeat in [false, true, true] {
            let before = fixture.index().unwrap();
            let frame = fixture.key(egui::Key::ArrowDown, repeat);
            assert_eq!(fixture.index(), Some(before + stride));
            assert!(fixture.focused(&frame));
        }
        fixture.key(egui::Key::ArrowRight, false);
        assert_eq!(fixture.index(), Some(3 * stride + 1));
        fixture.key(egui::Key::ArrowLeft, false);
        let frame = fixture.key(egui::Key::ArrowUp, false);
        assert_eq!(fixture.index(), Some(2 * stride));
        assert!(fixture.focused(&frame));
        let frame = fixture.frame(vec![]); // asynchronous repaints must not steal focus
        assert!(fixture.focused(&frame));
    }
}

#[test]
fn first_arrow_after_click_does_not_transfer_focus_to_tools() {
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.frame(vec![]);
    let frame = fixture.frame(vec![]);
    let pos = frame.grid.min + egui::vec2(30., 20.);
    for pressed in [true, false] {
        fixture.frame(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]);
    }
    let frame = fixture.key(egui::Key::ArrowRight, false);
    assert_eq!(fixture.index(), Some(1));
    assert!(fixture.focused(&frame));
}

#[test]
fn keyboard_selection_scrolls_beyond_virtualized_rows_and_back() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.select_first();
        for _ in 0..60 {
            let frame = fixture.key(egui::Key::ArrowDown, true);
            let columns = if mode == Organizer::Icons {
                super::icon_columns(frame.grid.width())
            } else {
                1
            };
            let row = fixture.index().unwrap() / columns;
            let height = if mode == Organizer::Icons {
                super::items::dense_height(frame.grid.width() / columns as f32)
            } else {
                LIST_ROW_HEIGHT
            };
            let stride = height
                + if mode == Organizer::Icons {
                    0.
                } else {
                    fixture.ctx.global_style().spacing.item_spacing.y
                };
            let top = row as f32 * stride;
            let viewport_height = frame.grid.height()
                + if mode == Organizer::List {
                    super::items::LIST_HEADER
                } else {
                    0.
                };
            assert!(top >= frame.offset - 1.);
            assert!(
                top + height <= frame.offset + viewport_height + 1.,
                "mode={mode:?} row={row} top={top} height={height} offset={} viewport={}",
                frame.offset,
                frame.grid.height()
            );
            assert!(fixture.focused(&frame));
        }
        assert_eq!(
            fixture.index(),
            Some(if mode == Organizer::Icons {
                (59 / super::icon_columns(fixture.frame(vec![]).grid.width()))
                    * super::icon_columns(fixture.frame(vec![]).grid.width())
            } else {
                59
            })
        );
        for _ in 0..60 {
            fixture.key(egui::Key::ArrowUp, true);
        }
        assert_eq!(fixture.index(), Some(0));
        assert_eq!(
            fixture.frame(vec![]).offset,
            if mode == Organizer::List {
                -super::items::LIST_HEADER
            } else {
                0.
            }
        );
    }
}

#[test]
fn grid_arrows_follow_reflowed_columns_and_list_mode() {
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.select_first();
    fixture.key(egui::Key::ArrowDown, false);
    assert_eq!(fixture.index(), Some(3));
    fixture.width = 520.;
    fixture.frame(vec![]);
    fixture.frame(vec![]);
    fixture.key(egui::Key::ArrowDown, false);
    assert_eq!(fixture.index(), Some(8));
    fixture.mode = Organizer::List;
    fixture.key(egui::Key::ArrowDown, false);
    assert_eq!(fixture.index(), Some(9));
}

#[test]
fn workspace_shortcuts_survive_outside_clicks_but_respect_text_entry() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        let frame = fixture.select_first();
        let frame = fixture.click(frame.outside.center());
        assert!(!fixture.focused(&frame));
        fixture.key(egui::Key::ArrowRight, false);
        assert_eq!(fixture.index(), Some(1));
        let frame = fixture.select_first();
        fixture.click(frame.field.center());
        fixture.key(egui::Key::ArrowDown, false);
        assert_eq!(fixture.index(), Some(0));
        fixture.select_first();
        let frame = fixture.key(egui::Key::Tab, false);
        assert!(!fixture.focused(&frame));
        fixture.key(egui::Key::ArrowRight, false);
        // Leaving browser focus alone does not suspend workspace commands.
        assert_eq!(fixture.index(), Some(1));
    }
}

#[test]
fn workspace_shortcuts_preempt_buttons_checkboxes_and_sliders_before_the_browser_draws() {
    for mode in [Organizer::Icons, Organizer::List] {
        for control in 0..3 {
            let mut fixture = Fixture::new(mode);
            fixture.browser.import_mode = true;
            let frame = fixture.select_first();
            let response = match control {
                0 => frame.controls.button,
                1 => frame.controls.checkbox,
                _ => frame.controls.slider,
            };
            fixture.click(response.rect.center());
            fixture
                .ctx
                .memory_mut(|memory| memory.request_focus(response.id));
            fixture.frame(vec![]);
            let before = (
                fixture.control_checked,
                fixture.control_actions,
                fixture.number,
            );
            fixture.key(egui::Key::Space, false);
            assert_eq!(fixture.browser.mark(&fixture.browser.files[0]), Mark::Pick);
            fixture.key(egui::Key::ArrowRight, false);
            assert_eq!(fixture.index(), Some(1));
            assert_eq!(
                (
                    fixture.control_checked,
                    fixture.control_actions,
                    fixture.number
                ),
                before
            );
            fixture
                .ctx
                .memory_mut(|memory| memory.request_focus(response.id));
            fixture.frame(vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }]);
            assert_eq!(fixture.browser.highlighted.len(), 60);
            fixture.key(egui::Key::Space, false);
            assert_eq!(fixture.browser.review_counts(), (60, 0));
            fixture.key(egui::Key::Delete, false);
            assert_eq!(fixture.browser.review_counts(), (0, 60));
            assert_eq!(fixture.selected, None);
            assert_eq!(
                (
                    fixture.control_checked,
                    fixture.control_actions,
                    fixture.number
                ),
                before
            );
        }
    }
}

#[test]
fn numeric_editors_keep_nudges_and_text_shortcuts_and_resume_review_on_enter() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        let frame = fixture.select_first();
        let first = fixture.selected.clone().unwrap();
        fixture.click(frame.controls.number.rect.center());
        let before = fixture.number;
        fixture.key(egui::Key::ArrowUp, false);
        assert!(fixture.number > before);
        assert_eq!(fixture.index(), Some(0));
        fixture.key(egui::Key::Space, false);
        fixture.key(egui::Key::Delete, false);
        assert_eq!(fixture.browser.mark(&first), Mark::Unmarked);
        fixture.frame(vec![egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
        assert_eq!(fixture.browser.highlighted.len(), 1);
        fixture.frame(vec![egui::Event::Text("0.75".into())]);
        fixture.key(egui::Key::Enter, false);
        assert_eq!(fixture.number, 0.75);
        fixture.key(egui::Key::Space, false);
        assert_eq!(fixture.browser.mark(&first), Mark::Pick);
    }
}

#[test]
fn cleared_browser_highlights_fall_back_to_the_current_photo_for_space() {
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.browser.import_mode = true;
    let frame = fixture.select_first();
    fixture.modified_click(
        frame.grid.min + egui::vec2(30., 20.),
        egui::Modifiers::COMMAND,
    );
    assert!(fixture.browser.highlighted.is_empty());
    assert_eq!(fixture.index(), Some(0));
    fixture.key(egui::Key::Space, false);
    assert_eq!(fixture.browser.mark(&fixture.browser.files[0]), Mark::Pick);
}

#[test]
fn shift_arrow_extends_the_photo_range_after_clicking_the_viewport() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        let frame = fixture.select_first();
        fixture.click(frame.outside.center());
        fixture.frame(vec![egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        }]);
        assert_eq!(fixture.index(), Some(1));
        assert_eq!(fixture.browser.highlighted.len(), 2);
        assert_eq!(fixture.preserve_viewport, Some(false));
        fixture.key(egui::Key::Space, false);
        assert_eq!(fixture.browser.review_counts(), (2, 0));
    }
}

#[test]
fn option_arrows_carry_viewport_policy_with_each_navigation_event() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        for key in [
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
        ] {
            fixture.selected = Some(fixture.browser.files[20].clone());
            let frame = fixture.frame(vec![]);
            fixture.click(frame.outside.center());
            for repeat in [false, true] {
                let previous = fixture.selected.clone();
                fixture.frame(vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat,
                    modifiers: egui::Modifiers::ALT,
                }]);
                assert_ne!(fixture.selected, previous);
                assert_eq!(fixture.preserve_viewport, Some(true));
                assert_eq!(fixture.browser.highlighted.len(), 1);
            }
            fixture.key(egui::Key::ArrowRight, false);
            assert_eq!(fixture.preserve_viewport, Some(false));
        }
    }
}

#[test]
fn open_menus_keep_their_keys_and_workspace_shortcuts_resume_when_closed() {
    let mut fixture = Fixture::new(Organizer::Icons);
    fixture.browser.import_mode = true;
    fixture.select_first();
    egui::Popup::open_id(&fixture.ctx, egui::Id::unique("test menu"));
    fixture.key(egui::Key::Space, false);
    egui::Popup::open_id(&fixture.ctx, egui::Id::unique("test menu"));
    fixture.key(egui::Key::ArrowRight, false);
    egui::Popup::open_id(&fixture.ctx, egui::Id::unique("test menu"));
    fixture.key(egui::Key::Delete, false);
    assert_eq!(fixture.index(), Some(0));
    assert_eq!(fixture.browser.review_counts(), (0, 0));
    egui::Popup::close_all(&fixture.ctx);
    fixture.key(egui::Key::Space, false);
    assert_eq!(fixture.browser.review_counts(), (1, 0));
}

#[test]
fn folder_groups_keep_one_selection_and_keyboard_range_across_directory_boundaries() {
    for mode in [Organizer::Icons, Organizer::List] {
        let mut fixture = Fixture::new(mode);
        fixture.browser.import_mode = true;
        fixture.browser.root = Some("card".into());
        fixture.browser.files = [
            "card/a.x3f",
            "card/DCIM/100SIGMA/a.x3f",
            "card/DCIM/100SIGMA/b.x3f",
            "card/DCIM/101SIGMA/a.x3f",
        ]
        .map(PathBuf::from)
        .to_vec();
        fixture.browser.reindex_files();
        fixture.browser.cache = fixture
            .browser
            .files
            .iter()
            .map(|path| (path.clone(), None))
            .collect();
        fixture.select_first();
        let frame = fixture.key(egui::Key::ArrowDown, false);
        assert_eq!(fixture.index(), Some(1));
        assert!(frame.labels.iter().any(|label| label == "DCIM/100SIGMA"));
        fixture.key(egui::Key::ArrowRight, false);
        fixture.key(egui::Key::ArrowDown, false);
        let frame = fixture.frame(vec![]);
        assert_eq!(fixture.index(), Some(3));
        assert!(frame.labels.iter().any(|label| label == "DCIM/101SIGMA"));
        fixture.frame(vec![egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        }]);
        fixture.key(egui::Key::Space, false);
        assert_eq!(fixture.browser.review_counts(), (2, 0));
        fixture.key(egui::Key::Delete, false);
        assert_eq!(fixture.browser.review_counts(), (0, 2));
        assert_eq!(fixture.index(), Some(1));
        let frame = fixture.frame(vec![]);
        assert!(!frame.labels.iter().any(|label| label == "DCIM/101SIGMA"));
    }
}

#[test]
fn organizer_view_reuses_layout_and_updates_after_inputs_change() {
    let mut fixture = Fixture::new(Organizer::Large);
    fixture.frame(vec![]);
    let view = fixture.browser.organizer_view.as_ref().unwrap();
    let rows = view.layout.rows.as_ptr();
    let original_height = view.layout.height;
    fixture.frame(vec![]);
    assert_eq!(
        fixture
            .browser
            .organizer_view
            .as_ref()
            .unwrap()
            .layout
            .rows
            .as_ptr(),
        rows
    );

    let path = fixture.browser.files[0].clone();
    fixture.browser.records.entry(path).or_default().extent = Some([1, 2]);
    fixture.browser.query_dirty = true;
    fixture.frame(vec![]);
    assert!(
        fixture
            .browser
            .organizer_view
            .as_ref()
            .unwrap()
            .layout
            .height
            > original_height
    );
    fixture.browser.filter.text = "image-00".into();
    fixture.browser.query_dirty = true;
    fixture.frame(vec![]);
    assert_eq!(
        fixture.browser.organizer_view.as_ref().unwrap().files.len(),
        1
    );
    fixture.browser.filter.text.clear();
    fixture.browser.query_dirty = true;
    fixture.frame(vec![]);
    assert_eq!(
        fixture.browser.organizer_view.as_ref().unwrap().files.len(),
        60
    );
    let height = fixture
        .browser
        .organizer_view
        .as_ref()
        .unwrap()
        .layout
        .height;
    fixture.width = 500.;
    fixture.frame(vec![]);
    assert!(
        fixture
            .browser
            .organizer_view
            .as_ref()
            .unwrap()
            .layout
            .height
            > height
    );
    fixture.mode = Organizer::List;
    fixture.frame(vec![]);
    assert_eq!(
        fixture
            .browser
            .organizer_view
            .as_ref()
            .unwrap()
            .layout
            .rows
            .len(),
        60
    );
}

#[test]
#[ignore = "excluded: timing, not correctness; CPU timing of organizer frames"]
fn organizer_view_cpu_timing() {
    for count in [1_000, 10_000] {
        let mut fixture = Fixture::new(Organizer::List);
        fixture.browser.files = (0..count)
            .map(|i| PathBuf::from(format!("image-{i:05}.x3f")))
            .collect();
        fixture.browser.reindex_files();
        fixture.browser.cache = fixture
            .browser
            .files
            .iter()
            .map(|p| (p.clone(), None))
            .collect();
        fixture.frame(vec![]);
        let mut samples = [Vec::new(), Vec::new()];
        for batch in 0..6 {
            for rebuild in if batch % 2 == 0 {
                [true, false]
            } else {
                [false, true]
            } {
                let start = web_time::Instant::now();
                for _ in 0..50 {
                    if rebuild {
                        fixture.browser.organizer_view = None;
                    }
                    fixture.frame(vec![]);
                }
                samples[usize::from(rebuild)].push(start.elapsed() / 50);
            }
        }
        for (rebuild, times) in samples.iter_mut().enumerate() {
            times.sort();
            eprintln!(
                "organizer {count} rebuild={rebuild}: median {:?}, range {:?}–{:?}/frame",
                times[3], times[0], times[5]
            );
        }
    }
}

#[test]
fn cached_review_counts_follow_overrides_and_history_changes() {
    let mut fixture = Fixture::new(Organizer::List);
    let paths = fixture.browser.files[..3].to_vec();
    fixture
        .browser
        .recorded_marks
        .insert(paths[0].clone(), Mark::Imported);
    fixture
        .browser
        .recorded_marks
        .insert(paths[1].clone(), Mark::Hidden);
    fixture.browser.marks.insert(paths[0].clone(), Mark::Pick);
    fixture
        .browser
        .marks
        .insert(paths[1].clone(), Mark::Unmarked);
    fixture.browser.refresh_filter();
    assert_eq!(fixture.browser.review_counts(), (1, 0));
    fixture.browser.marks.remove(&paths[0]);
    fixture.browser.recorded_marks.remove(&paths[1]);
    fixture.browser.refresh_filter();
    assert_eq!(fixture.browser.review_counts(), (0, 1));
    fixture.browser.recorded_marks.clear();
    fixture.browser.refresh_filter();
    assert_eq!(fixture.browser.review_counts(), (0, 0));
}

#[test]
#[ignore = "excluded: timing, not correctness; CPU profile of the headless browser"]
fn browser_cpu_profile() {
    use std::hint::black_box;
    use web_time::Instant;
    for count in [1_000, 10_000, 50_000] {
        let mut browser = Browser::new(egui::Context::default());
        browser.files = (0..count)
            .map(|i| PathBuf::from(format!("card/{:03}/image-{i:05}.x3f", i / 1000)))
            .collect();
        browser.reindex_files();
        browser.import_mode = true;
        let selected = browser.files[count / 2].clone();
        browser.highlighted.insert(selected.clone());
        browser.marks.insert(selected.clone(), Mark::Pick);
        browser.refresh_filter();
        for operation in [
            "selection",
            "selection_scan",
            "selection_100",
            "selection_100_scan",
            "selection_all",
            "selection_all_scan",
            "counts",
            "counts_scan",
            "membership",
            "membership_scan",
            "filter",
            "index",
            "sort",
        ] {
            if operation.starts_with("selection_100") {
                browser.highlighted = browser.files.iter().take(100).cloned().collect();
            } else if operation.starts_with("selection_all") {
                browser.highlighted = browser.files.iter().cloned().collect();
            } else if operation == "counts" {
                browser.highlighted.clear();
                browser.highlighted.insert(selected.clone());
            }
            let iterations = if matches!(
                operation,
                "filter" | "index" | "sort" | "selection_all" | "selection_all_scan"
            ) {
                1
            } else {
                200
            };
            let mut samples = Vec::new();
            for batch in 0..8 {
                let start = Instant::now();
                for i in 0..iterations {
                    match operation {
                        "selection" | "selection_100" | "selection_all" => {
                            black_box(
                                black_box(&browser)
                                    .processing_selection(Some(black_box(&selected))),
                            );
                        }
                        "counts" => {
                            black_box(black_box(&browser).review_counts());
                        }
                        "membership" => {
                            black_box(
                                black_box(&browser.file_order).contains_key(black_box(&selected)),
                            );
                        }
                        "selection_scan" | "selection_100_scan" | "selection_all_scan" => {
                            black_box(
                                black_box(&browser)
                                    .files
                                    .iter()
                                    .filter(|p| {
                                        browser.highlighted.contains(*p)
                                            && !browser.excluded.contains(*p)
                                    })
                                    .cloned()
                                    .collect::<Vec<_>>(),
                            );
                        }
                        "counts_scan" => {
                            black_box(black_box(&browser).files.iter().fold(
                                (0usize, 0usize),
                                |(picked, hidden), p| {
                                    let mark = browser.mark(p);
                                    (
                                        picked + usize::from(mark == Mark::Pick),
                                        hidden + usize::from(mark.hidden()),
                                    )
                                },
                            ));
                        }
                        "membership_scan" => {
                            black_box(black_box(&browser.files).contains(black_box(&selected)));
                        }
                        "filter" => {
                            browser.marks.insert(
                                selected.clone(),
                                if (batch + i) % 2 == 0 {
                                    Mark::Pick
                                } else {
                                    Mark::Hidden
                                },
                            );
                            browser.refresh_filter();
                        }
                        "index" => {
                            browser.reindex_files();
                        }
                        "sort" => {
                            browser.sort.reverse = !browser.sort.reverse;
                            browser.apply_query();
                        }
                        _ => unreachable!(),
                    }
                }
                if batch > 0 {
                    samples.push(start.elapsed().as_nanos() / iterations as u128);
                }
            }
            samples.sort();
            eprintln!(
                "{}",
                serde_json::json!({"event":"browser_cpu", "paths":count, "operation":operation, "iterations_per_batch":iterations, "samples_ns":samples})
            );
        }
    }
}

#[test]
#[ignore = "excluded: timing, not correctness; profile of local folder discovery"]
fn browser_discovery_profile() {
    use std::hint::black_box;
    use web_time::Instant;
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let local = repo.join(".local");
    std::fs::create_dir_all(&local).unwrap();
    let fixture = tempfile::Builder::new()
        .prefix("browser-profile-")
        .tempdir_in(local)
        .unwrap();
    for (folders, per_folder) in [(1, 1_000), (100, 100)] {
        let root = fixture.path().join(format!("{folders}-{per_folder}"));
        std::fs::create_dir(&root).unwrap();
        for folder in 0..folders {
            let directory = root.join(format!("folder-{folder:03}"));
            std::fs::create_dir(&directory).unwrap();
            for file in 0..per_folder {
                std::fs::File::create(directory.join(format!("photo-{file:05}.x3f"))).unwrap();
            }
        }
        let mut browser = Browser::new(egui::Context::default());
        for operation in ["discover", "browser_open"] {
            let mut samples = Vec::new();
            for trial in 0..6 {
                let start = Instant::now();
                if operation == "discover" {
                    assert_eq!(
                        black_box(super::folders::discover(&root).unwrap()).len(),
                        folders * per_folder
                    );
                } else {
                    browser.open(black_box(&root)).unwrap();
                    assert_eq!(browser.files.len(), folders * per_folder);
                }
                let elapsed = start.elapsed().as_nanos();
                if trial > 0 {
                    samples.push(elapsed);
                }
            }
            samples.sort();
            eprintln!(
                "{}",
                serde_json::json!({"event":"browser_discovery", "directories":folders + 1, "paths":folders * per_folder, "operation":operation, "samples_ns":samples})
            );
        }
    }
}

#[test]
fn full_selection_respects_exclusion_and_fallback_with_stale_highlights() {
    let mut fixture = Fixture::new(Organizer::List);
    let paths = fixture.browser.files.clone();
    fixture.browser.highlighted = paths.iter().cloned().collect();
    fixture.browser.excluded.insert(paths[1].clone());
    assert_eq!(
        fixture.browser.processing_selection(Some(&paths[0])),
        paths
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 1)
            .map(|(_, path)| path.clone())
            .collect::<Vec<_>>()
    );
    fixture.browser.highlighted = (0..paths.len())
        .map(|i| PathBuf::from(format!("stale-{i}.x3f")))
        .collect();
    assert_eq!(
        fixture.browser.processing_selection(Some(&paths[0])),
        vec![paths[0].clone()]
    );
    assert!(fixture
        .browser
        .processing_selection(Some(&paths[1]))
        .is_empty());
}

#[test]
#[ignore = "excluded: timing, not correctness; profile of folder snapshot installation"]
fn browser_snapshot_profile() {
    use web_time::Instant;
    for count in [1_000, 10_000] {
        let files: Vec<_> = (0..count)
            .map(|i| PathBuf::from(format!("missing/{:03}/image-{i:05}.x3f", i / 1000)))
            .collect();
        let mut browser = Browser::new(egui::Context::default());
        let mut samples = Vec::new();
        for trial in 0..6 {
            let owned = files.clone();
            let start = Instant::now();
            browser.open_discovered("missing".into(), owned);
            let elapsed = start.elapsed().as_nanos();
            if trial > 0 {
                samples.push(elapsed);
            }
        }
        samples.sort();
        eprintln!(
            "{}",
            serde_json::json!({"event":"browser_snapshot", "paths":count, "operation":"install", "samples_ns":samples})
        );
    }
}

#[test]
fn viewport_tools_leave_browser_selection_and_pointer_behavior_ordinary() {
    for mode in [Organizer::Icons, Organizer::List, Organizer::Large] {
        for tool in [
            crate::photo_tools::Tool::Rotate,
            crate::photo_tools::Tool::Crop,
            crate::photo_tools::Tool::Pointer,
            crate::photo_tools::Tool::Loupe,
            crate::photo_tools::Tool::WhiteBalance,
        ] {
            let mut fixture = Fixture::new(mode);
            let frame = fixture.select_first();
            let paths = fixture.browser.files[..2].to_vec();
            fixture.browser.highlighted = paths.iter().cloned().collect();
            let active = fixture.selected.clone();
            crate::photo_tools::select(&fixture.ctx, tool);
            if tool == crate::photo_tools::Tool::Rotate {
                crate::rotate_tool::activate(&fixture.ctx, crate::rotate_tool::Mode::Left);
            }
            let point = frame.grid.min + egui::vec2(30., 20.);
            for pressed in [true, false] {
                fixture.frame(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            assert_eq!(fixture.selected, active);
            assert_eq!(
                fixture.browser.highlighted,
                [paths[0].clone()].into_iter().collect()
            );
            assert_eq!(crate::photo_tools::selected(&fixture.ctx), tool);
            let hover = fixture.frame(vec![egui::Event::PointerMoved(point)]);
            assert_eq!(hover.cursor, egui::CursorIcon::Default);
        }
    }
}

#[test]
fn shift_down_keeps_extending_when_the_app_selects_another_photo() {
    let mut fixture = Fixture::new(Organizer::List);
    fixture.select_first();
    let shift_down = || {
        vec![egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        }]
    };
    for _ in 0..8 {
        fixture.frame(shift_down());
    }
    assert_eq!(fixture.browser.highlighted.len(), 9);
    // Beyond the editing limit the app selects the first edited photo instead.
    fixture.selected = Some(fixture.browser.files[0].clone());
    fixture.frame(vec![]);
    fixture.frame(shift_down());
    assert_eq!(
        fixture.browser.highlighted.len(),
        10,
        "the range keeps growing from the browser's own cursor"
    );
}

#[test]
fn capture_properties_count_once_read_and_give_the_recorded_size() {
    let mut fixture = Fixture::new(Organizer::Large);
    let path = fixture.browser.files[0].clone();
    // A thumbnail can create the record before its metadata summary arrives.
    fixture
        .browser
        .records
        .entry(path.clone())
        .or_default()
        .extent = Some([640, 426]);
    assert!(fixture.browser.summary(&path).read().is_none());
    let summary = foveonic::source::MetadataSummary::new(
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
        foveonic::source::Extent {
            size: [2268, 1512],
            ..Default::default()
        },
    )
    .unwrap();
    fixture.browser.records.get_mut(&path).unwrap().summary = Some(summary.clone());
    fixture.browser.metadata_loaded.insert(path.clone());
    assert_eq!(fixture.browser.summary(&path).read(), Some(&summary));
    let entry = &fixture.browser.records[&path];
    assert_eq!(
        entry.number(query::Field::Width),
        Some(2268.),
        "width is the photo's, not its preview's"
    );
}
