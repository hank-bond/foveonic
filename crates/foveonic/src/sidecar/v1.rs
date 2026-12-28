//! Moves version 1 editing choices into Noise and Detail, including partial recipes.

mod wire;

use crate::source::{MetadataSummary, ProcessingFamily, Result};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub(super) fn path(input: &Path) -> PathBuf {
    let mut name = input.file_name().unwrap_or_default().to_os_string();
    name.push(".foveonic.json");
    input
        .parent()
        .unwrap_or(Path::new(""))
        .join("foveonic")
        .join(name)
}

const MOVES: &[(&str, &str)] = &[
    ("/reconstruction/noise_enabled", "/noise/enabled"),
    ("/reconstruction/chroma", "/noise/chroma"),
    ("/reconstruction/luminance", "/noise/color_luminance"),
    ("/monochrome/noise", "/noise/monochrome_luminance"),
    ("/merrill_noise_method", "/noise/method"),
    ("/row_correction", "/noise/banding/row_correction"),
    ("/reconstruction/banding", "/noise/banding/color_amount"),
    ("/monochrome/banding", "/noise/banding/monochrome_amount"),
    ("/merrill_banding/enabled", "/noise/banding/enabled"),
    ("/merrill_banding/method", "/noise/banding/method"),
    ("/merrill_banding/rows", "/noise/banding/rows"),
    ("/merrill_banding/columns", "/noise/banding/columns"),
    ("/despeckle", "/noise/speckles/enabled"),
    ("/merrill_speckles/method", "/noise/speckles/method"),
    ("/merrill_speckles/threshold", "/noise/speckles/threshold"),
    ("/merrill_speckles/size", "/noise/speckles/size"),
    (
        "/neutralize_shadows/strength",
        "/noise/neutralize_shadows/strength",
    ),
    (
        "/neutralize_shadows/shadow_ev",
        "/noise/neutralize_shadows/shadow_ev",
    ),
    (
        "/neutralize_shadows/color_tolerance",
        "/noise/neutralize_shadows/color_tolerance",
    ),
    (
        "/neutralize_shadows/hue_width",
        "/noise/neutralize_shadows/hue_width",
    ),
    (
        "/reconstruction/detail",
        "/detail/restoration/color_smooth_crisp",
    ),
    (
        "/monochrome_smoothness",
        "/detail/restoration/monochrome_smooth_crisp",
    ),
    ("/sharpening_enabled", "/detail/sharpening/enabled"),
    ("/sharpen_amount", "/detail/sharpening/camera_amount"),
    (
        "/photographic/sharpening/method",
        "/detail/sharpening/method",
    ),
    (
        "/photographic/sharpening/amount",
        "/detail/sharpening/universal/amount",
    ),
    (
        "/photographic/sharpening/radius",
        "/detail/sharpening/universal/radius",
    ),
    (
        "/photographic/sharpening/threshold",
        "/detail/sharpening/universal/threshold",
    ),
    (
        "/photographic/sharpening/halo_suppression",
        "/detail/sharpening/universal/halo_suppression",
    ),
];
const RESTORATION: &[(&str, &str)] = &[
    ("detail_enabled", "enabled"),
    ("texture/fine", "texture/fine"),
    ("texture/coarse", "texture/coarse"),
    ("texture/fine_size", "texture/fine_size"),
    ("texture/coarse_size", "texture/coarse_size"),
];
const RETIRED: &[&str] = &["/repair", "/corrections_enabled", "/color_dq_gain"];

const QUATTRO_OFFSET: f32 = 2.;

fn put(mut into: &mut Value, path: &str, value: Value) {
    for key in path.split('/').skip(1) {
        into = &mut into[key];
    }
    *into = value;
}

// A folder can check the old file before the photo's camera is known.
// Validate the fields it supplies, leaving capture values for opening.
pub(super) fn readable(bytes: &[u8]) -> bool {
    let Ok(mut old) = wire::read(bytes) else {
        return false;
    };
    if old["reconstruction"].is_null() {
        old["reconstruction"] = wire::default_reconstruction();
    }
    old["sharpen_amount"] = Value::Null;
    move_fields(old, false)
        .and_then(|r| r.validate_values())
        .is_ok()
}

pub(super) fn convert(bytes: &[u8], record: &MetadataSummary) -> Result<crate::render::Recipe> {
    let mut old = wire::read(bytes)?;
    let family = record.family;
    let mono = family == ProcessingFamily::Merrill && old["rendering"] == "monochrome";
    let present = !old["reconstruction"].is_null();
    if !present {
        let capture = crate::render::family(family).recorded_noise_controls(record)?;
        old["reconstruction"] = json!({
            "noise_enabled":capture.noise_enabled,
            "detail_enabled":capture.detail_enabled,
            "chroma":capture.chroma,
            "luminance":capture.luminance,
            "banding":capture.banding,
            "detail":capture.color_smooth_crisp,
            "texture":capture.texture,
        });
    }
    if family == ProcessingFamily::Classic || mono {
        old["reconstruction"]["noise_enabled"] = json!(mono || present);
    }
    if let Some(amount) = old["sharpen_amount"].as_f64() {
        // An amount outside the original family's domain was skipped on open.
        old["sharpen_amount"] = migrated_amount(amount as f32, family == ProcessingFamily::Quattro)
            .map_or(Value::Null, Value::from);
    }
    move_fields(old, mono)
}

fn migrated_amount(amount: f32, quattro: bool) -> Option<f32> {
    if quattro {
        (-2. ..=2.)
            .contains(&amount)
            .then_some(amount + QUATTRO_OFFSET)
    } else {
        (amount >= 0.).then_some(amount.min(4.))
    }
}

fn move_fields(mut old: Value, mono: bool) -> Result<crate::render::Recipe> {
    for &(from, to) in MOVES {
        let value = old.pointer_mut(from).expect("version 1 field").take();
        put(&mut old, to, value);
    }
    let active = if mono { "monochrome" } else { "reconstruction" };
    for &(from, to) in RESTORATION {
        let value = old[active]
            .pointer_mut(&format!("/{from}"))
            .expect("version 1 restoration")
            .take();
        put(&mut old, &format!("/detail/restoration/{to}"), value);
    }
    let fields = old.as_object_mut().unwrap();
    for path in RETIRED.iter().copied().chain(MOVES.iter().map(|m| m.0)) {
        let field = path[1..].split('/').next().unwrap();
        if !matches!(field, "photographic" | "monochrome") {
            fields.remove(field);
        }
    }
    old["photographic"]
        .as_object_mut()
        .unwrap()
        .remove("sharpening");
    old["monochrome"]
        .as_object_mut()
        .unwrap()
        .retain(|key, _| key == "mix");
    Ok(serde_json::from_value(old)?)
}

/// Move a partial version 1 edit from settings.v2.json. Only a family
/// default tells which camera scale a saved sharpening amount used.
pub fn convert_entries(entries: &mut Map<String, Value>, family: Option<&str>) {
    if let Some(amount) = entries.get("/sharpen_amount").and_then(Value::as_f64) {
        if let Some(converted) = migrated_amount(amount as f32, family == Some("Quattro")) {
            entries.insert("/sharpen_amount".into(), json!(converted));
        } else {
            entries.remove("/sharpen_amount");
        }
    }
    for &key in RETIRED {
        entries.remove(key);
    }
    let mono = entries
        .get("/rendering")
        .is_some_and(|mode| mode == "monochrome");
    if let Some(classic) = entries.remove("/reconstruction") {
        entries
            .entry("/reconstruction/noise_enabled")
            .or_insert(classic);
    }
    for &(from, to) in MOVES {
        if let Some(value) = entries.remove(from) {
            entries.insert(to.to_owned(), value);
        }
    }
    for &(from, to) in RESTORATION {
        let color = entries.remove(&format!("/reconstruction/{from}"));
        let gray = entries.remove(&format!("/monochrome/{from}"));
        if let Some(value) = if mono { gray.or(color) } else { color.or(gray) } {
            entries.insert(format!("/detail/restoration/{to}"), value);
        }
    }
}

#[cfg(test)]
#[path = "v1_test.rs"]
mod tests;
