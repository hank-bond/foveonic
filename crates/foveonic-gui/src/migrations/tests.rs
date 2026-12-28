//! Checks that what earlier versions saved arrives in today's settings, merged by key, and that the startup question saves either answer.

use super::*;
use crate::preferences::{AppSettings, Preferences, MIB};
use crate::DiscardTextures as _;
use eframe::egui;
use foveonic::source::ProcessingFamily::{self, Classic, Merrill, Quattro};
use serde_json::json;
use std::collections::HashMap;

const APP_RON: &str = unversioned_app_ron::STEP.fixture;
const SETTINGS_JSON: &str = unversioned_settings_json::STEP.fixture;

fn from_app_ron() -> Source {
    Source(&unversioned_app_ron::STEP)
}
fn from_settings_json() -> Source {
    Source(&unversioned_settings_json::STEP)
}

/// eframe's storage, held in memory.
#[derive(Default)]
pub(super) struct Storage(pub(super) HashMap<String, String>);
impl Storage {
    fn app_ron() -> Self {
        let mut storage = Self::default();
        let directory = tempfile::tempdir().unwrap();
        (unversioned_app_ron::STEP.place)(APP_RON, &mut storage, directory.path());
        storage
    }
}
impl eframe::Storage for Storage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

pub(super) fn earlier(
    storage: &Storage,
    settings_json: Option<serde_json::Value>,
) -> (Earlier, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    if let Some(settings) = settings_json {
        let file = serde_json::to_string(&settings).unwrap();
        (unversioned_settings_json::STEP.place)(&file, &mut Storage::default(), directory.path());
    }
    let found = Earlier::find(Some(storage), Some(directory.path()));
    (found, directory)
}

fn preferences(value: serde_json::Value) -> Preferences {
    serde_json::from_value(value).expect("today's settings read what was brought over")
}

/// The value a preset holds for a control.
fn preset<'a>(preferences: &'a Preferences, name: &str, id: &str) -> &'a serde_json::Value {
    let presets = &preferences.shared.editor.presets;
    let preset = presets
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("{name} is missing"));
    preset
        .entries
        .get(id)
        .unwrap_or_else(|| panic!("{name} holds no {id}"))
}

/// The value a family default gives a control, if any.
fn family_default<'a>(
    preferences: &'a Preferences,
    family: ProcessingFamily,
    id: &str,
) -> Option<&'a serde_json::Value> {
    preferences.shared.editor.defaults.entries(family).get(id)
}

#[test]
fn family_defaults_from_app_ron_apply_as_they_did_and_nothing_else_comes() {
    let (found, _directory) = earlier(&Storage::app_ron(), None);
    assert_eq!(found.sources(), [from_app_ron()]);
    let brought = preferences(found.bring_over(&found.sources(), None).unwrap());

    for family in [Merrill, Quattro, Classic] {
        assert_eq!(
            family_default(&brought, family, "/saturation"),
            Some(&json!(0.3))
        );
    }
    // Only Merrill's family default covers the whole editor.
    assert_eq!(
        family_default(&brought, Merrill, "/exposure"),
        Some(&json!(0.7))
    );
    assert_eq!(family_default(&brought, Quattro, "/exposure"), None);
    // Settings kept beside the presets in app.ron are not brought over.
    assert_eq!(
        brought.multi_edit_limit,
        Preferences::default().multi_edit_limit
    );
}

#[test]
fn settings_json_keeps_its_own_presets_and_defaults_when_app_ron_ones_join_it() {
    let mine = json!({"name": "Shared tone", "family": "Merrill", "scope": {"Tool": "Tone"},
        "settings": {"exposure": -1.0}});
    let settings_json = json!({
        "organizer": "List",
        "editor": {
            "presets": [mine],
            "defaults": {"families": {"Merrill": {"all": {"exposure": -1.0}, "tools": {}}}}
        }
    });
    let (found, _directory) = earlier(&Storage::app_ron(), Some(settings_json));
    assert_eq!(found.sources(), [from_app_ron(), from_settings_json()]);
    let brought = preferences(found.bring_over(&found.sources(), None).unwrap());

    assert_eq!(brought.organizer, crate::preferences::Organizer::List);
    assert_eq!(
        brought.shared.editor.presets.len(),
        9,
        "the same key is kept once"
    );
    // Merrill's own Shared tone disagrees with the others of that name.
    assert_eq!(preset(&brought, "Shared tone", "/exposure"), &json!(-1.0));
    assert_eq!(
        preset(&brought, "Shared tone (Quattro Tone)", "/exposure"),
        &json!(0.7)
    );
    assert_eq!(
        family_default(&brought, Merrill, "/exposure"),
        Some(&json!(-1.0))
    );
    assert_eq!(
        family_default(&brought, Classic, "/saturation"),
        Some(&json!(0.3))
    );
}

#[test]
fn bringing_settings_over_into_current_ones_adds_only_what_is_missing() {
    let settings_json = json!({
        "organizer": "List",
        "memory_cache_bytes": 4096 * MIB,
        "editor": {"presets": [
            {"name": "Old", "family": "Quattro", "scope": "All", "settings": {}},
            {"name": "Mine", "family": "Merrill", "scope": "All", "settings": {"exposure": 2.0}}
        ]}
    });
    let mut current = Preferences {
        memory_cache_bytes: Some(3072 * MIB),
        ..Default::default()
    };
    current
        .shared
        .editor
        .save("Mine", |_| true, [("/exposure".into(), json!(0.0))].into())
        .unwrap();
    let (found, _directory) = earlier(&Storage::default(), Some(settings_json));
    let current_value = serde_json::to_value(&current).unwrap();
    let brought = preferences(
        found
            .bring_over(&[from_settings_json()], Some(current_value))
            .unwrap(),
    );

    assert_eq!(brought.memory_cache_bytes, current.memory_cache_bytes);
    assert_eq!(brought.organizer, current.organizer);
    let names: Vec<_> = brought
        .shared
        .editor
        .presets
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["Mine", "Old"]);
    assert_eq!(preset(&brought, "Mine", "/exposure"), &json!(0.0));
}

#[test]
fn nothing_earlier_brings_nothing() {
    let (found, _directory) = earlier(&Storage::default(), None);
    assert!(found.sources().is_empty());
    let current = json!({"organizer": "List"});
    assert_eq!(found.bring_over(&[], Some(current.clone())), Some(current));
}

#[test]
fn bringing_one_format_over_leaves_the_others_out() {
    let settings_json = json!({"editor": {"presets": [
        {"name": "Only in settings.json", "family": "Merrill", "scope": "All", "settings": {}}
    ]}});
    let (found, _directory) = earlier(&Storage::app_ron(), Some(settings_json));
    let current = serde_json::to_value(Preferences::default()).unwrap();
    let names = |chosen: &[Source]| -> Vec<String> {
        let brought = preferences(found.bring_over(chosen, Some(current.clone())).unwrap());
        brought
            .shared
            .editor
            .presets
            .into_iter()
            .map(|p| p.name)
            .collect()
    };

    let app_ron = names(&[from_app_ron()]);
    // Nine presets, two names of which three families shared.
    assert_eq!(app_ron.len(), 7, "{app_ron:?}");
    assert!(!app_ron.iter().any(|name| name == "Only in settings.json"));
    assert_eq!(names(&[from_settings_json()]), ["Only in settings.json"]);
}

#[test]
fn removing_a_source_forgets_it_and_deletes_what_it_was_read_from() {
    let mut storage = Storage::app_ron();
    let (mut found, directory) = earlier(&storage, Some(json!({"organizer": "List"})));
    found.remove(from_app_ron(), Some(&mut storage));
    found.remove(from_settings_json(), None);
    assert!(found.sources().is_empty());
    assert!(eframe::Storage::get_string(&storage, "ui.preferences").is_none());
    let file = directory.path().join("settings.json");
    let deadline = web_time::Instant::now() + std::time::Duration::from_secs(5);
    while file.exists() {
        assert!(web_time::Instant::now() < deadline, "settings.json remains");
        foveonic::platform::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// One drawn frame of the startup question: its texts with their positions,
/// and the choice the frame's input made.
struct Frame {
    texts: Vec<(String, egui::Pos2)>,
    chosen: Option<Choice>,
}

fn frame(ctx: &egui::Context, offer: &Offer, events: Vec<egui::Event>) -> Frame {
    let mut chosen = None;
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 600.),
                )),
                events,
                ..Default::default()
            },
            |ui| chosen = offer.dialog(ui.ctx()),
        )
        .discard_textures();
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some((
                text.galley.job.text.clone(),
                text.visual_bounding_rect().center(),
            )),
            _ => None,
        })
        .collect();
    Frame { texts, chosen }
}

/// The question's texts once shown. A modal sizes itself in its first frame and draws nothing.
fn shown(ctx: &egui::Context, offer: &Offer) -> Vec<(String, egui::Pos2)> {
    frame(ctx, offer, Vec::new());
    frame(ctx, offer, Vec::new()).texts
}

/// Click the button `label` as a person would and return what that chose.
fn click(ctx: &egui::Context, offer: &Offer, label: &str) -> Choice {
    let at = shown(ctx, offer)
        .into_iter()
        .find(|(text, _)| text == label)
        .unwrap_or_else(|| panic!("{label} is not shown"))
        .1;
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, offer, vec![egui::Event::PointerMoved(at)]);
    frame(ctx, offer, vec![button(true)]);
    frame(ctx, offer, vec![button(false)])
        .chosen
        .unwrap_or_else(|| panic!("clicking {label} chose nothing"))
}

/// The startup question with app.ron's presets, and settings with no current file.
fn asked() -> (Offer, AppSettings, tempfile::TempDir) {
    let (found, _earlier) = earlier(&Storage::app_ron(), None);
    let directory = tempfile::tempdir().unwrap();
    let settings = AppSettings::at(Some(directory.path().join(foveonic::shared_settings::FILE)));
    assert!(!settings.loaded());
    (Offer::new(found, settings.loaded()), settings, directory)
}

/// Commit as the app does each frame, then read the settings as the next launch would.
fn next_launch(mut settings: AppSettings, directory: &tempfile::TempDir) -> AppSettings {
    settings.commit(false);
    drop(settings);
    AppSettings::at(Some(directory.path().join(foveonic::shared_settings::FILE)))
}

#[test]
fn bring_over_at_startup_saves_the_earlier_presets_and_is_not_asked_again() {
    let ctx = egui::Context::default();
    let (mut offer, mut settings, directory) = asked();
    let texts: Vec<_> = shown(&ctx, &offer)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert!(texts
        .iter()
        .any(|text| text.contains(from_app_ron().label())));

    let choice = click(&ctx, &offer, "Bring over");
    offer.apply(choice, &mut settings, None);
    assert!(shown(&ctx, &offer).is_empty(), "the question closes");

    let settings = next_launch(settings, &directory);
    assert!(settings.loaded());
    assert_eq!(settings.value.shared.editor.presets.len(), 7);
    let (found, _earlier) = earlier(&Storage::app_ron(), None);
    let again = Offer::new(found, settings.loaded());
    assert!(shown(&ctx, &again).is_empty(), "not asked again");
}

#[test]
fn start_fresh_saves_the_defaults_so_the_question_is_not_asked_again() {
    let ctx = egui::Context::default();
    let (mut offer, mut settings, directory) = asked();
    let choice = click(&ctx, &offer, "Start fresh");
    offer.apply(choice, &mut settings, None);
    assert!(shown(&ctx, &offer).is_empty(), "the question closes");

    let settings = next_launch(settings, &directory);
    assert!(settings.loaded());
    assert!(settings.value.shared.editor.presets.is_empty());
    let (found, _earlier) = earlier(&Storage::app_ron(), None);
    assert_eq!(
        found.sources(),
        [from_app_ron()],
        "Settings still lists them"
    );
    let again = Offer::new(found, settings.loaded());
    assert!(shown(&ctx, &again).is_empty(), "not asked again");
}

#[test]
fn bring_over_at_startup_keeps_settings_json_after_a_folder_opened_behind_the_question() {
    let (found, _earlier) = earlier(
        &Storage::default(),
        Some(serde_json::from_str(SETTINGS_JSON).unwrap()),
    );
    let directory = tempfile::tempdir().unwrap();
    let mut settings =
        AppSettings::at(Some(directory.path().join(foveonic::shared_settings::FILE)));
    let mut offer = Offer::new(found, settings.loaded());
    // A photograph opened from the Finder records its folder while the question is open.
    settings.value.last_folder = Some(directory.path().to_owned());
    settings.commit(false);

    offer.apply(
        Choice::BringOver(vec![from_settings_json()]),
        &mut settings,
        None,
    );
    let settings = next_launch(settings, &directory);
    assert_eq!(
        settings.value.organizer,
        crate::preferences::Organizer::List
    );
    assert_eq!(settings.value.multi_edit_limit, 5);
}

#[test]
fn settings_that_cannot_be_brought_over_say_why_and_leave_only_a_fresh_start() {
    let ctx = egui::Context::default();
    let (found, _earlier) = earlier(&Storage::default(), Some(json!({"organizer": 5})));
    let directory = tempfile::tempdir().unwrap();
    let mut settings =
        AppSettings::at(Some(directory.path().join(foveonic::shared_settings::FILE)));
    let mut offer = Offer::new(found, settings.loaded());

    let choice = click(&ctx, &offer, "Bring over");
    offer.apply(choice, &mut settings, None);
    let texts: Vec<_> = shown(&ctx, &offer)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert!(texts
        .iter()
        .any(|text| text.starts_with("They could not be brought over:")));
    assert!(!texts.iter().any(|text| text == "Bring over"));

    let choice = click(&ctx, &offer, "Start fresh");
    offer.apply(choice, &mut settings, None);
    assert!(shown(&ctx, &offer).is_empty(), "the question closes");
    assert!(next_launch(settings, &directory).loaded());
}

#[test]
fn opening_an_import_photo_waits_for_the_startup_choice() {
    use crate::{folder_loader::Loader, preferences::FolderMode, startup};
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let photo = root.join("photo.x3f");
    std::fs::write(&photo, []).unwrap();
    let mut previous: Value = serde_json::from_str(settings_v2_json::STEP.fixture).unwrap();
    previous["last_folder"] = json!(root);
    previous["last_folder_mode"] = json!("Import");
    let mut storage = Storage::default();
    (settings_v2_json::STEP.place)(&previous.to_string(), &mut storage, &root);
    let current = root.join(foveonic::shared_settings::FILE);
    let mut settings = AppSettings::at(Some(current.clone()));
    let mut offer = Offer::new(
        Earlier::find(Some(&storage), Some(&root)),
        settings.loaded(),
    );
    let ctx = egui::Context::default();
    let loader = Loader::new(ctx.clone(), true);
    let mut explicit = Some(photo.clone());
    startup::open_folder(&loader, &settings.value, &offer, &mut explicit);
    assert!(!loader.loading());
    assert!(!current.exists());

    let choice = click(&ctx, &offer, "Bring over");
    offer.apply(choice, &mut settings, None);
    startup::open_folder(&loader, &settings.value, &offer, &mut explicit);
    let deadline = web_time::Instant::now() + std::time::Duration::from_secs(5);
    let opened = loop {
        if let Some(ready) = loader.receive() {
            break ready;
        }
        assert!(web_time::Instant::now() < deadline);
        foveonic::platform::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(opened.path, photo);
    assert_eq!(opened.result.unwrap().1, FolderMode::Import);
    assert!(opened.earlier.is_empty());
}

#[test]
fn skipping_a_release_keeps_the_same_shared_preset_sharpening_scale() {
    use foveonic::{
        render::{controls, Recipe},
        source::Metadata,
    };
    let mut file: Value = serde_json::from_str(settings_v1_json::STEP.fixture).unwrap();
    let old: Value = serde_json::from_str(SETTINGS_JSON).unwrap();
    let quattro = old["editor"]["presets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Quattro newer look")
        .unwrap();
    let presets = file["editor"]["presets"].as_array_mut().unwrap();
    for amount in [-1, 0, 1] {
        let mut preset = quattro.clone();
        preset["name"] = json!(amount.to_string());
        preset["settings"]["sharpen_amount"] = json!(amount);
        presets.push(preset);
    }
    let directory = tempfile::tempdir().unwrap();
    let mut storage = Storage::default();
    (settings_v1_json::STEP.place)(&file.to_string(), &mut storage, directory.path());
    let found = Earlier::find(Some(&storage), Some(directory.path()));
    let migrated = preferences(found.bring_over(&found.sources(), None).unwrap());
    let record = Metadata::synthetic(Quattro, [1, 1], Default::default()).record;
    let mut start = Recipe::default();
    start.detail.sharpening.camera_amount = Some(3.5);
    for (name, expected) in [("-1", 3.5), ("0", 0.), ("1", 1.)] {
        let preset = migrated.shared.editor.existing_preset(name).unwrap();
        let (applied, _) = controls::apply(&preset.entries, &start, &record);
        assert_eq!(
            applied.detail.sharpening.camera_amount,
            Some(expected),
            "{name}"
        );
    }
}
