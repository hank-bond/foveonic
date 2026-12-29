//! Defines the application settings the app saves and the command line and macOS Finder extensions read: where they are kept, presets, family defaults, recipe sources and preview choices.

use crate::{
    render::{
        camera_settings_with,
        controls::{self, Entries, Skipped},
        ProcessingQuality, Recipe, RecipeDefaults,
    },
    source::{Metadata, MetadataSummary, ProcessingFamily, Result},
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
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
pub const FILE: &str = "settings.v4.json";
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

/// The folder where the app keeps its own files, this file among them, on
/// this platform: the folder `eframe` chose before core owned the rule, so
/// existing settings stay where they are. None where the platform has none.
/// Two known differences: Windows reads `APPDATA` where `eframe` asks the
/// system for the same folder, and on macOS an id with spaces keeps them,
/// as the Finder extensions' `macos_file` does.
pub fn storage_directory() -> Option<PathBuf> {
    let home = || std::env::home_dir().filter(|path| path.is_absolute());
    match std::env::consts::OS {
        "macos" => macos_file(&home()?, APP_ID).parent().map(Path::to_owned),
        "windows" => Some(
            PathBuf::from(std::env::var_os("APPDATA")?)
                .join(APP_ID)
                .join("data"),
        ),
        "linux" | "freebsd" | "netbsd" | "openbsd" | "dragonfly" => {
            let data = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .or_else(|| Some(home()?.join(".local/share")))?;
            Some(data.join(APP_ID.to_lowercase().replace(char::is_whitespace, "")))
        }
        _ => None,
    }
}

/// Where a conversion takes each photo's recipe from. Each gives control
/// entries over the photo's camera defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecipeSource {
    /// The camera's defaults alone.
    Camera,
    /// The app's defaults for the photo's family.
    Defaults,
    /// A preset, by name, over the app's defaults for the photo's family, as
    /// the app applies it to a photo opened without edits.
    Preset(String),
    /// The photo's own saved recipe, or the app's defaults without one, as
    /// the app opens it.
    Sidecar,
}

/// A named set of control entries. A preset made from part of the editor
/// holds only that part's controls. One saved from photos of several
/// families holds each family's own controls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub entries: Entries,
}

/// Named presets and camera-family defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub defaults: RecipeDefaults,
    pub presets: Vec<Preset>,
}
impl Library {
    /// Save `entries` under `name`. A preset of that name keeps its entries
    /// outside `saved`, the controls this save covers, such as another
    /// family's own controls.
    pub fn save(
        &mut self,
        name: &str,
        saved: impl Fn(&str) -> bool,
        entries: Entries,
    ) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err("preset name cannot be empty".into());
        }
        match self.preset_mut(name) {
            Some(preset) => {
                preset.entries.retain(|id, _| !saved(id));
                preset.entries.extend(entries);
            }
            None => self.presets.push(Preset {
                name: name.into(),
                entries,
            }),
        }
        Ok(())
    }
    pub fn preset(&self, name: &str) -> Option<&Preset> {
        self.presets.iter().find(|preset| preset.name == name)
    }
    /// The preset called `name`, or an error naming it.
    pub fn existing_preset(&self, name: &str) -> Result<&Preset> {
        self.preset(name)
            .ok_or_else(|| format!("no preset is called {name:?}").into())
    }
    /// Open the photo, then apply a named preset and explicit overrides in order.
    /// A refused choice leaves the preceding layer's accepted value intact.
    pub fn recipe_for(
        &self,
        source: &RecipeSource,
        record: &MetadataSummary,
        saved: Option<&Recipe>,
        overrides: &Entries,
    ) -> Result<(Recipe, Vec<Skipped>)> {
        let mut opening = match source {
            RecipeSource::Camera => Cow::Owned(Entries::new()),
            RecipeSource::Sidecar => self.defaults.opening(saved, record.family),
            RecipeSource::Defaults | RecipeSource::Preset(_) => {
                self.defaults.opening(None, record.family)
            }
        };
        // An explicit conversion mode selects the camera defaults before editing.
        if let Some(mode) = overrides.get("/rendering") {
            opening.to_mut().insert("/rendering".into(), mode.clone());
        }
        let (mut recipe, mut skipped) = camera_settings_with(&opening, record)?;
        let preset = match source {
            RecipeSource::Preset(name) => Some(&self.existing_preset(name)?.entries),
            _ => None,
        };
        for entries in preset
            .into_iter()
            .chain([overrides])
            .filter(|entries| !entries.is_empty())
        {
            skipped.retain(|skip| !entries.contains_key(&skip.id));
            let (next, refused) = controls::apply(entries, &recipe, record);
            recipe = next;
            skipped.extend(refused);
        }
        Ok((recipe, skipped))
    }
    fn preset_mut(&mut self, name: &str) -> Option<&mut Preset> {
        self.presets.iter_mut().find(|preset| preset.name == name)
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
    /// A preset, by name.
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
    pub fn preview_recipe(&self, metadata: &Metadata) -> Result<Recipe> {
        let record = &metadata.record;
        let source = match self.preview_choice(record.family) {
            PreviewRecipe::CameraDefaults => RecipeSource::Camera,
            PreviewRecipe::FamilyDefault => RecipeSource::Defaults,
            PreviewRecipe::Preset(name) => RecipeSource::Preset(name),
        };
        let (settings, _) = self
            .editor
            .recipe_for(&source, record, None, &Entries::new())?;
        // Camera defaults were never checked here, so a photo the check
        // would refuse, such as one without a recorded white balance,
        // keeps rendering its preview as before.
        if source != RecipeSource::Camera {
            settings.validate_for_camera(metadata)?;
        }
        Ok(settings)
    }
    /// The preset chosen for a family's previews, while it exists.
    fn preview_preset(&self, family: ProcessingFamily) -> Option<&Preset> {
        let Some(PreviewRecipe::Preset(name)) = self.finder_preview.recipes.get(&family) else {
            return None;
        };
        self.editor.preset(name)
    }
}
