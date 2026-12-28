//! Checks that presets and family defaults saved as whole recipes become the control entries saved by version 2.

use super::*;
use crate::editor::{Scope, Section};
use foveonic::render::Recipe;
use foveonic::source::ProcessingFamily;
use serde_json::json;

/// The library 0.11.1 brought over unchanged from `settings.json`: for each
/// family a whole-editor preset "{family} newer look", a Tone preset "Shared
/// tone" and a Tone family default.
fn earlier_library() -> Value {
    serde_json::from_str::<Value>(crate::migrations::unversioned_settings_json::STEP.fixture)
        .unwrap()["editor"]
        .clone()
}

fn family(name: &str) -> ProcessingFamily {
    serde_json::from_value(json!(name)).unwrap()
}

/// What today's editor saves for a recipe of `family` over `scope`.
fn today(recipe: &Value, family_name: &str, scope: Scope) -> Value {
    let settings: Recipe = serde_json::from_value(recipe.clone()).unwrap();
    serde_json::to_value(scope.entries(&settings, family(family_name))).unwrap()
}

/// The fixture's presets and defaults arrive as the entries version 2
/// saves for the same recipe, family and scope. Its Tone presets of one
/// name from three families agree, so they arrive as one.
#[test]
fn whole_recipes_become_the_entries_version_two_saved() {
    let library = earlier_library();
    let converted = super::library(library.clone());
    let v2: Value =
        serde_json::from_str(crate::migrations::settings_v2_json::STEP.fixture).unwrap();
    let presets = converted["presets"].as_array().unwrap();
    for preset in library["presets"].as_array().unwrap() {
        let name = preset["name"].as_str().unwrap();
        let family = preset["family"].as_str().unwrap();
        let scope = match preset["scope"].get("Tool") {
            Some(section) => {
                Scope::Tool(serde_json::from_value::<Section>(section.clone()).unwrap())
            }
            None => Scope::All,
        };
        let settings = &preset["settings"];
        let expected = match scope {
            // The version 2 writer saved all offered controls in this fixture's defaults.
            // Whole-editor presets excluded framing and absent optional controls.
            Scope::All => Value::Object(
                v2["editor"]["defaults"][family]
                    .as_object()
                    .unwrap()
                    .keys()
                    .filter(|id| !matches!(id.as_str(), "/crop" | "/rotation"))
                    .filter_map(|id| {
                        let value = settings.pointer(id)?;
                        let value = if id == "/reconstruction" {
                            Value::Bool(!value.is_null())
                        } else {
                            value.clone()
                        };
                        Some((id.clone(), value))
                    })
                    .collect(),
            ),
            Scope::Tool(_) => today(settings, family, scope),
        };
        let arrived = presets
            .iter()
            .find(|arrived| arrived["name"] == name)
            .unwrap_or_else(|| panic!("{name} arrived"));
        assert_eq!(arrived["entries"], expected, "{name} {family}");
    }
    let names: Vec<_> = presets
        .iter()
        .map(|preset| preset["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names.iter().filter(|name| **name == "Shared tone").count(),
        1,
        "{names:?}"
    );
    tone_defaults_arrive_as_todays_entries(&library);
}

/// A saved file's Tone family default arrives as the entries today's editor
/// saves for it.
#[test]
fn a_saved_tone_default_becomes_the_entries_todays_editor_saves() {
    let saved = serde_json::from_str::<Value>(STEP.fixture).unwrap()["editor"].clone();
    tone_defaults_arrive_as_todays_entries(&saved);
}

fn tone_defaults_arrive_as_todays_entries(library: &Value) {
    let converted = super::library(library.clone());
    let families = library["defaults"]["families"].as_object().unwrap();
    assert!(!families.is_empty());
    for (family, recipe) in families {
        let tone = &recipe["tools"]["Tone"];
        assert_eq!(
            converted["defaults"][family],
            today(tone, family, Scope::Tool(Section::Tone))
        );
    }
}

/// A preset whose entries disagree with an earlier one of the same name
/// keeps its own under a name that says whose it was.
#[test]
fn presets_of_one_name_that_disagree_stay_apart() {
    let recipe = |exposure: f32| json!({"exposure": exposure, "tone": {"contrast": 0.2}});
    let tone = json!({"Tool": "Tone"});
    let library = json!({"presets": [
        {"name": "Look", "family": "Merrill", "scope": tone, "settings": recipe(0.5)},
        {"name": "Look", "family": "Quattro", "scope": tone, "settings": recipe(0.5)},
        {"name": "Look", "family": "Classic", "scope": tone, "settings": recipe(-1.)},
    ]});
    let converted = super::library(library);
    let presets = converted["presets"].as_array().unwrap();
    assert_eq!(presets.len(), 2);
    assert_eq!(presets[0]["name"], "Look");
    assert_eq!(presets[0]["entries"]["/exposure"], 0.5);
    assert_eq!(presets[1]["name"], "Look (Classic Tone)");
    assert_eq!(presets[1]["entries"]["/exposure"], -1.);
}

/// What today's settings hold wins, by preset name and by family.
#[test]
fn bringing_over_keeps_todays_presets_and_defaults() {
    let earlier = json!({"editor": earlier_library(), "multi_edit_limit": 3});
    let current = json!({
        "editor": {
            "presets": [{"name": "Shared tone", "entries": {"/exposure": 1.0}}],
            "defaults": {"Merrill": {"/exposure": 1.0}},
        },
        "multi_edit_limit": 8,
    });
    let brought = bring(Some(earlier), Some(current)).unwrap();
    assert_eq!(brought["multi_edit_limit"], 8);
    let presets = brought["editor"]["presets"].as_array().unwrap();
    let shared: Vec<_> = presets
        .iter()
        .filter(|preset| preset["name"] == "Shared tone")
        .collect();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0]["entries"], json!({"/exposure": 1.0}));
    assert!(presets
        .iter()
        .any(|preset| preset["name"] == "Quattro newer look"));
    assert_eq!(
        brought["editor"]["defaults"]["Merrill"],
        json!({"/exposure": 1.0})
    );
    assert!(brought["editor"]["defaults"].get("Quattro").is_some());
}

/// Presets of one name saved over different scopes stay apart even where
/// their shared entries agree: merged, a whole-editor preset of one family
/// would give its values to photos of another.
#[test]
fn presets_of_one_name_over_different_scopes_stay_apart() {
    let recipe = json!({"exposure": 0.5, "saturation": 0.6});
    let library = json!({"presets": [
        {"name": "Look", "family": "Merrill", "scope": {"Tool": "Tone"}, "settings": recipe},
        {"name": "Look", "family": "Quattro", "scope": "All", "settings": recipe},
    ]});
    let converted = super::library(library);
    let presets = converted["presets"].as_array().unwrap();
    assert_eq!(presets.len(), 2, "{presets:?}");
    assert_eq!(presets[0]["name"], "Look");
    assert!(presets[0]["entries"].get("/saturation").is_none());
    assert_eq!(presets[1]["name"], "Look (Quattro All)");
}

/// A preset or default of a family this version does not know is left out.
#[test]
fn unknown_families_are_left_out() {
    let recipe = json!({"exposure": 0.5});
    let library = json!({
        "presets": [
            {"name": "Odd", "family": "", "scope": "All", "settings": recipe},
            {"name": "Odd", "family": "Foveon", "scope": "All", "settings": recipe},
        ],
        "defaults": {"families": {"": {"all": recipe}, "Ödd": {"all": recipe}}},
    });
    let converted = super::library(library);
    assert_eq!(converted["presets"], json!([]));
    assert_eq!(converted["defaults"], json!({}));
}
