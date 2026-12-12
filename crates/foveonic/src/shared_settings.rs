//! Defines the application settings the app saves and the macOS Finder extensions read: presets, family defaults and preview choices.

use crate::{
    render::{
        camera_settings, fitted_settings, EditScope, EditSection, ProcessingQuality,
        RecipeDefaults, Settings,
    },
    source::{Metadata, ProcessingFamily, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[cfg(test)]
#[path = "shared_settings_test.rs"]
mod tests;

/// The application's identity in storage folder names. The preview
/// extension's sandbox exception names the storage folder of this identity,
/// so a review bundle with its own `FOVEONIC_APP_ID` previews with camera defaults.
pub const DEFAULT_APP_ID: &str = "foveonic";
/// Separate review bundles can retain their own settings.
pub const APP_ID: &str = match option_env!("FOVEONIC_APP_ID") {
    Some(id) => id,
    None => DEFAULT_APP_ID,
};
/// The name carries the format version. The app reads only this file, and
/// brings settings from earlier versions' files over when the person asks.
pub const FILE: &str = "settings.v1.json";
/// Bounds an accidental or damaged file without limiting saved presets.
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// The macOS folder that holds application storage, below the user's home.
/// The preview extension's sandbox exception names the storage folder under it.
pub const MACOS_STORAGE: &str = "Library/Application Support";

/// The settings file of the application `id` on macOS. `home` must be the
/// user's real home folder, which a sandboxed extension reads from the
/// password database: its `HOME` is its own container.
pub fn macos_file(home: &Path, id: &str) -> PathBuf {
    home.join(MACOS_STORAGE).join(id).join(FILE)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub family: ProcessingFamily,
    pub scope: EditScope,
    pub settings: Settings,
}

/// Named presets and camera-family defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub defaults: RecipeDefaults,
    pub presets: Vec<Preset>,
}
impl Library {
    pub fn save(
        &mut self,
        family: ProcessingFamily,
        scope: EditScope,
        name: &str,
        settings: &Settings,
    ) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err("preset name cannot be empty".into());
        }
        settings.validate_values()?;
        let preset = Preset {
            name: name.into(),
            family,
            scope,
            settings: settings.photographic_recipe(),
        };
        if let Some(old) = self
            .presets
            .iter_mut()
            .find(|old| old.name == name && old.family == family && old.scope == scope)
        {
            *old = preset;
        } else {
            self.presets.push(preset);
        }
        Ok(())
    }
    pub fn choices(
        &self,
        family: ProcessingFamily,
        scope: EditScope,
    ) -> impl Iterator<Item = (usize, &Preset)> {
        self.presets.iter().enumerate().filter(move |(_, preset)| {
            preset.scope == scope
                && (preset.family == family
                    || matches!(
                        scope,
                        EditScope::Tool(
                            EditSection::Tone
                                | EditSection::Saturation
                                | EditSection::ColorEditor
                                | EditSection::Sharpening
                        )
                    ))
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewResolution {
    /// The reduced working size the Quick Look specification defines.
    #[default]
    Reduced,
    Full,
}

/// Which recipe a Finder preview renders a family's photographs with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewRecipe {
    #[default]
    CameraDefaults,
    FamilyDefault,
    /// A whole-editor preset of the family, by name.
    Preset(String),
}

/// How Finder's space-bar preview renders.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FinderPreview {
    pub resolution: PreviewResolution,
    pub quality: ProcessingQuality,
    pub recipes: BTreeMap<ProcessingFamily, PreviewRecipe>,
}
impl Default for FinderPreview {
    fn default() -> Self {
        Self {
            resolution: PreviewResolution::Reduced,
            quality: ProcessingQuality::Speed,
            recipes: BTreeMap::new(),
        }
    }
}

/// The part of the application settings the Finder extensions read. The
/// application's own settings hold it flattened, so the file has one shape.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharedSettings {
    pub editor: Library,
    pub finder_preview: FinderPreview,
}
impl SharedSettings {
    /// The saved settings, or the defaults when the file is missing or
    /// cannot be read. A preview must not fail because of its settings.
    pub fn load(path: &Path) -> Self {
        crate::json_file::load(path, MAX_BYTES)
            .ok()
            .flatten()
            .unwrap_or_default()
    }
    /// The recipe choice in effect for a family. A preset that no longer
    /// exists falls back to the camera's defaults.
    pub fn preview_choice(&self, family: ProcessingFamily) -> PreviewRecipe {
        match self.finder_preview.recipes.get(&family) {
            Some(PreviewRecipe::Preset(_)) if self.preview_preset(family).is_none() => {
                PreviewRecipe::CameraDefaults
            }
            choice => choice.cloned().unwrap_or_default(),
        }
    }
    /// The settings a Finder preview renders this photograph with, before
    /// preview size and quality. A chosen recipe this camera cannot use is an error.
    pub fn preview_recipe(&self, metadata: &Metadata) -> Result<Settings> {
        let record = &metadata.record;
        let family = record.family;
        let settings = match self.preview_choice(family) {
            PreviewRecipe::CameraDefaults => return camera_settings(record, None),
            PreviewRecipe::FamilyDefault => self.editor.defaults.for_record(record)?,
            PreviewRecipe::Preset(_) => {
                let preset = self.preview_preset(family).ok_or("preset not found")?;
                fitted_settings(record, |settings, family| {
                    EditScope::All.apply(&preset.settings, settings, family);
                })?
                .0
            }
        };
        settings.validate_for_camera(metadata)?;
        Ok(settings)
    }
    /// The whole-editor preset chosen for a family's previews, while it exists.
    fn preview_preset(&self, family: ProcessingFamily) -> Option<&Preset> {
        let Some(PreviewRecipe::Preset(name)) = self.finder_preview.recipes.get(&family) else {
            return None;
        };
        self.editor
            .choices(family, EditScope::All)
            .map(|(_, preset)| preset)
            .find(|preset| &preset.name == name)
    }
}
