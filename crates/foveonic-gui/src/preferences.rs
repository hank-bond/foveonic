//! Owns the application settings and their file: workspace, display, cache, processing choices, presets and family defaults.

use foveonic::render::ProcessingQuality;
pub use foveonic::shared_settings::APP_ID;
use foveonic::shared_settings::{FILE as SETTINGS_FILE, MAX_BYTES as MAX_SETTINGS_BYTES};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
pub const APP_NAME: &str = match option_env!("FOVEONIC_APP_NAME") {
    Some(name) => name,
    None => "Foveonic",
};
/// The window's identity on Linux desktops. It names the desktop entry,
/// AppStream metadata and icon. Storage keeps `APP_ID`.
#[cfg(not(browser))]
pub const DESKTOP_ID: &str = "app.foveonic.Foveonic";
/// Where settings that could not be read are kept, so the next save does not
/// replace the user's presets with defaults.
const UNREADABLE_FILE: &str = "settings.unreadable.json";

/// Whether the interface is light or dark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Appearance {
    /// Follows the system's light or dark setting.
    #[default]
    System,
    Light,
    Dark,
}
impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
    pub fn configure(self, ctx: &eframe::egui::Context) {
        use eframe::egui::ThemePreference;
        ctx.set_theme(match self {
            Self::System => ThemePreference::System,
            Self::Light => ThemePreference::Light,
            Self::Dark => ThemePreference::Dark,
        });
    }
}

/// Application display limits. The window always remains host color managed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisplayGamut {
    #[default]
    Monitor,
    AdobeRgb,
    Srgb,
    #[serde(rename = "prophoto-rgb")]
    ProPhotoRgb,
}
impl DisplayGamut {
    pub const ALL: [Self; 4] = [Self::Monitor, Self::Srgb, Self::AdobeRgb, Self::ProPhotoRgb];
    pub fn label(self) -> &'static str {
        match self {
            Self::Monitor => "Monitor",
            Self::AdobeRgb => "Adobe RGB",
            Self::Srgb => "sRGB",
            Self::ProPhotoRgb => "ProPhoto RGB (ROMM)",
        }
    }
    pub fn transform(self) -> eframe::egui_wgpu::ColorTransform {
        use foveonic::color_space::{ColorSpace, TiffColorSpace};
        let destination = match self {
            Self::Monitor => return Default::default(),
            Self::AdobeRgb => TiffColorSpace::AdobeRgb,
            Self::Srgb => TiffColorSpace::Srgb,
            Self::ProPhotoRgb => TiffColorSpace::ProPhotoRgb,
        };
        eframe::egui_wgpu::ColorTransform::new(
            destination.transform(ColorSpace::Srgb),
            TiffColorSpace::Srgb.transform(destination.into()),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Organizer {
    #[default]
    Icons,
    List,
    Large,
}
/// Source-write policy chosen when opening a folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FolderMode {
    #[default]
    Browse,
    Import,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Scope {
    #[default]
    Histogram,
    Parade,
    Waveform,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ZoomPreset {
    Percent100,
    #[default]
    Percent200,
    Percent400,
}
impl ZoomPreset {
    pub const ALL: [Self; 3] = [Self::Percent100, Self::Percent200, Self::Percent400];

    pub fn multiple(self) -> f32 {
        match self {
            Self::Percent100 => 1.,
            Self::Percent200 => 2.,
            Self::Percent400 => 4.,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Percent100 => "100%",
            Self::Percent200 => "200%",
            Self::Percent400 => "400%",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Section {
    Navigator,
    Scopes,
    Editing,
    Metadata,
}
impl Section {
    pub const ALL: [Self; 4] = [Self::Navigator, Self::Scopes, Self::Editing, Self::Metadata];
    pub fn title(self) -> &'static str {
        match self {
            Self::Navigator => "Navigator",
            Self::Scopes => "Scopes",
            Self::Editing => "Editing",
            Self::Metadata => "Metadata",
        }
    }
}
pub use crate::editor::Section as EditingSection;

pub const DEFAULT_MULTI_EDIT_LIMIT: usize = 8;

pub const MIB: u64 = 1024 * 1024;
/// The target has no upper bound, so large machines can raise it freely.
pub const MIN_MEMORY_CACHE_BYTES: u64 = 64 * MIB;
/// Thumbnails' share of memory while the memory cache is Automatic.
pub const DEFAULT_THUMBNAIL_BYTES: u64 = 512 * MIB;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub last_folder: Option<std::path::PathBuf>,
    pub last_folder_mode: FolderMode,
    pub processing_destination: Option<std::path::PathBuf>,
    pub browse_processing: crate::processing::Settings,
    pub import_processing: crate::processing::Settings,
    pub organizer: Organizer,
    pub browser_sort: crate::browser::Sort,
    pub browser_show_ratings: bool,
    /// Presets, family defaults and Finder preview choices, which the macOS
    /// Finder extensions read from the same file.
    #[serde(flatten)]
    pub shared: foveonic::shared_settings::SharedSettings,
    pub direct_color: crate::editor::direct_color::Configuration,
    pub crop_ratios: Vec<crate::crop_tool::NamedRatio>,
    pub scope: Scope,
    pub scope_viewport: bool,
    pub zoom_snap: ZoomPreset,
    pub loupe: crate::loupe_tool::Options,
    pub processing_quality: ProcessingQuality,
    pub white_viewport_background: bool,
    /// Several displayed photographs share equal tiles instead of the
    /// arrangement that shows them largest.
    pub equal_viewport_grid: bool,
    pub disk_cache: foveonic::disk_cache::Settings,
    /// `None` leaves the target to the device (`MemoryTarget::for_device`).
    pub memory_cache_bytes: Option<u64>,
    pub background_full_image_completion: bool,
    pub multi_edit_limit: usize,
    pub noise_profile: crate::noise_calibration::Slot,
    pub display_gamut: crate::preferences::DisplayGamut,
    pub appearance: Appearance,
    pub help_popovers: crate::help::Popovers,
    /// An ICC file the window converts to while the host does not convert it.
    pub display_profile: Option<std::path::PathBuf>,
    /// Settings notices the person dismissed. They never return.
    pub dismissed_notices: BTreeSet<crate::application_settings::Notice>,
    pub adaptive_tone_tuning: foveonic::render::AdaptiveToneTuning,
    pub sections: Vec<Section>,
    pub editing_sections: Vec<EditingSection>,
    pub collapsed: BTreeSet<Section>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            last_folder: None,
            last_folder_mode: FolderMode::Browse,
            processing_destination: None,
            browse_processing: Default::default(),
            import_processing: Default::default(),
            organizer: Organizer::Icons,
            browser_sort: Default::default(),
            browser_show_ratings: false,
            shared: Default::default(),
            direct_color: Default::default(),
            crop_ratios: Vec::new(),
            scope: Scope::Histogram,
            scope_viewport: true,
            zoom_snap: ZoomPreset::default(),
            loupe: Default::default(),
            processing_quality: ProcessingQuality::Speed,
            white_viewport_background: false,
            equal_viewport_grid: false,
            disk_cache: Default::default(),
            memory_cache_bytes: None,
            background_full_image_completion: true,
            multi_edit_limit: DEFAULT_MULTI_EDIT_LIMIT,
            noise_profile: Default::default(),
            display_gamut: Default::default(),
            appearance: Default::default(),
            help_popovers: Default::default(),
            display_profile: None,
            dismissed_notices: BTreeSet::new(),
            adaptive_tone_tuning: Default::default(),
            sections: Section::ALL.to_vec(),
            editing_sections: EditingSection::ALL.to_vec(),
            collapsed: BTreeSet::new(),
        }
    }
}
impl Preferences {
    /// The authored recipe with the workspace settings every render uses.
    pub fn with_workspace_settings(
        &self,
        authored: &foveonic::render::Recipe,
    ) -> foveonic::render::RenderRequest {
        foveonic::render::RenderRequest {
            recipe: authored.clone(),
            parameters: foveonic::render::RenderParameters {
                adaptive_tone_tuning: self.adaptive_tone_tuning,
                processing_quality: self.processing_quality,
                ..Default::default()
            },
        }
    }

    /// Whether an image rendered with `rendered` shows the `authored` edits under
    /// these preferences. Rendered settings carry workspace values and processing
    /// geometry the authored recipe does not, so they are compared as edits.
    pub fn renders_edits(
        &self,
        rendered: &foveonic::render::RenderRequest,
        authored: &foveonic::render::Recipe,
    ) -> bool {
        crate::rendering::matching::same_preview_content(
            rendered,
            &self.with_workspace_settings(authored),
        )
    }

    /// The saved settings, or `None` when they cannot be read.
    fn parse(saved: &[u8]) -> Option<Self> {
        serde_json::from_slice(saved)
            .inspect_err(|error| {
                foveonic::support::report_error("preferences.parse", error, Default::default());
                foveonic::support::event(
                    foveonic::support::Level::Warning,
                    "preferences.fallback",
                    "Preferences could not be read. Using application defaults.",
                    serde_json::json!({"file":SETTINGS_FILE}),
                );
            })
            .ok()
    }
    /// The parsed settings made valid, or the defaults when there are none.
    fn restored(parsed: Option<Self>) -> Self {
        let mut result = parsed.unwrap_or_default();
        result.normalize();
        result
    }
    fn encode(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("application settings serialize")
    }
    pub fn support_context(&self) -> serde_json::Value {
        let mut preferences = self.clone();
        preferences.last_folder = preferences
            .last_folder
            .as_deref()
            .map(|path| std::path::PathBuf::from(crate::support::path(path)));
        preferences.processing_destination = preferences
            .processing_destination
            .as_deref()
            .map(|path| std::path::PathBuf::from(crate::support::path(path)));
        serde_json::to_value(preferences).unwrap_or_default()
    }
    fn normalize(&mut self) {
        self.multi_edit_limit = self.multi_edit_limit.max(1);
        if self.adaptive_tone_tuning.validate().is_err() {
            self.adaptive_tone_tuning = Default::default();
        }
        self.direct_color.normalize();
        self.memory_cache_bytes = self
            .memory_cache_bytes
            .map(|bytes| bytes.max(MIN_MEMORY_CACHE_BYTES));
        crate::editor::normalize_sections(&mut self.editing_sections);
        let mut seen = BTreeSet::new();
        self.sections.retain(|s| seen.insert(*s));
        for section in Section::ALL {
            if seen.insert(section) {
                self.sections.push(section);
            }
        }
    }
    /// Browser thumbnails share the master cache target rather than introducing
    /// an independently growing memory allowance.
    pub fn thumbnail_cache_bytes(&self) -> u64 {
        self.memory_cache_bytes
            .map_or(DEFAULT_THUMBNAIL_BYTES, |bytes| {
                bytes.max(MIN_MEMORY_CACHE_BYTES) / 4
            })
    }
    /// Resolve startup intent without probing the filesystem on the UI thread.
    pub fn startup_request(
        &self,
        explicit: Option<std::path::PathBuf>,
    ) -> Option<(std::path::PathBuf, crate::folder_loader::Mode)> {
        if let Some(path) = explicit {
            Some((
                path,
                crate::folder_loader::Mode::Explicit {
                    previous_folder: self.last_folder.clone(),
                    previous_mode: self.last_folder_mode,
                },
            ))
        } else {
            self.last_folder.clone().map(|path| {
                (
                    path,
                    crate::folder_loader::Mode::Fixed(self.last_folder_mode),
                )
            })
        }
    }
    pub fn move_section(&mut self, source: Section, target: Section, after: bool) {
        if source == target {
            return;
        }
        self.sections.retain(|s| *s != source);
        let index = self.sections.iter().position(|s| *s == target).unwrap() + usize::from(after);
        self.sections.insert(index, source);
    }
    pub fn toggle(&mut self, section: Section) {
        if !self.collapsed.remove(&section) {
            self.collapsed.insert(section);
        }
    }
}
/// Owns the application settings and their file. Widgets edit `value` in
/// place every frame. `commit` is the one place a change is noticed: it hands
/// back the earlier value for whatever reacts to the change, and saves the
/// file once the edit has settled.
pub struct AppSettings {
    pub value: Preferences,
    /// The value at the last `commit`.
    seen: Preferences,
    unsaved: bool,
    /// Settings in the current format were read from the file at startup.
    loaded: bool,
    writer: Option<Writer>,
}
impl AppSettings {
    pub fn load() -> Self {
        Self::at(crate::host::storage_directory().map(|directory| directory.join(SETTINGS_FILE)))
    }
    pub(crate) fn at(path: Option<std::path::PathBuf>) -> Self {
        let saved = path.as_deref().map_or(Ok(None), |path| {
            foveonic::json_file::read(path, MAX_SETTINGS_BYTES)
        });
        let parsed = match &saved {
            Ok(saved) => saved.as_deref().map(Preferences::parse),
            Err(error) => {
                foveonic::support::report_error("preferences.read", error, Default::default());
                Some(None)
            }
        };
        if let (Some(None), Some(path)) = (&parsed, &path) {
            if let Err(error) = std::fs::rename(path, path.with_file_name(UNREADABLE_FILE)) {
                foveonic::support::report_error(
                    "preferences.keep_unreadable",
                    &error,
                    Default::default(),
                );
            }
        }
        let parsed = parsed.flatten();
        let loaded = parsed.is_some();
        let value = Preferences::restored(parsed);
        Self {
            seen: value.clone(),
            value,
            unsaved: false,
            loaded,
            writer: path.map(Writer::new),
        }
    }
    /// Whether settings in the current format were read from the file at startup.
    pub fn loaded(&self) -> bool {
        self.loaded
    }
    /// Replace the settings with `value`, the JSON form the file holds. The
    /// next `commit` reports the change, as it reports any other, and saves it.
    pub fn replace_with(&mut self, value: serde_json::Value) -> Result<(), serde_json::Error> {
        self.value = Preferences::restored(Some(serde_json::from_value(value)?));
        self.unsaved = true;
        Ok(())
    }
    /// Save the settings at the next `commit`, even when they have not changed.
    pub fn save_soon(&mut self) {
        self.unsaved = true;
    }
    /// Call once a frame. Returns the value at the last call when it has
    /// changed since. A changed value is saved as soon as `editing` says no
    /// drag is still changing it. A drag that ends where it began is saved
    /// too: telling would need a copy of the drag's starting value, and the
    /// extra write is harmless.
    pub fn commit(&mut self, editing: bool) -> Option<Preferences> {
        let previous = (self.value != self.seen).then(|| {
            self.unsaved = true;
            std::mem::replace(&mut self.seen, self.value.clone())
        });
        if self.unsaved && !editing {
            self.unsaved = false;
            if let Some(writer) = &self.writer {
                writer.write(self.value.encode());
            }
        }
        previous
    }
    /// Take the current value as the starting point: changes made while
    /// starting up are neither reported by `commit` nor saved on their own.
    pub fn start_from_current(&mut self) {
        self.seen = self.value.clone();
    }
}
impl Drop for AppSettings {
    fn drop(&mut self) {
        self.commit(false);
    }
}

/// Writes the settings file off the UI thread, since a synced write can take
/// tens of milliseconds. Only the newest waiting contents are written, and
/// dropping the writer finishes the last write.
struct Writer {
    contents: Option<foveonic::platform::sync::mpsc::Sender<Vec<u8>>>,
    thread: Option<foveonic::platform::thread::JoinHandle<()>>,
}
impl Writer {
    fn new(path: std::path::PathBuf) -> Self {
        let (contents, waiting) = foveonic::platform::sync::mpsc::channel::<Vec<u8>>();
        let thread = foveonic::platform::thread::spawn(move || {
            while let Ok(mut bytes) = waiting.recv() {
                while let Ok(newer) = waiting.try_recv() {
                    bytes = newer;
                }
                let result = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| foveonic::json_file::replace(&path, &bytes));
                if let Err(error) = result {
                    foveonic::support::report_error(
                        "preferences.save",
                        &error,
                        foveonic::support::OperationContext {
                            destination: Some(path.display().to_string()),
                            ..Default::default()
                        },
                    );
                }
            }
        });
        Self {
            contents: Some(contents),
            thread: Some(thread),
        }
    }
    fn write(&self, bytes: Vec<u8>) {
        let _ = self.contents.as_ref().expect("open until drop").send(bytes);
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.contents = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn an_image_rendered_under_speed_or_custom_tuning_still_shows_the_edits() {
        let authored = foveonic::render::Recipe::new("", "");
        let mut preferences = super::Preferences {
            processing_quality: foveonic::render::ProcessingQuality::Speed,
            ..Default::default()
        };
        preferences.adaptive_tone_tuning.strong.shadows = 0.3;
        let rendered = preferences.with_workspace_settings(&authored);
        assert_eq!(rendered.recipe, authored);
        assert_eq!(
            rendered.parameters.processing_quality,
            foveonic::render::ProcessingQuality::Speed
        );
        assert_eq!(
            rendered.parameters.adaptive_tone_tuning,
            preferences.adaptive_tone_tuning
        );
        assert!(preferences.renders_edits(&rendered, &authored));
        let mut edited = authored.clone();
        edited.exposure += 0.5;
        assert!(!preferences.renders_edits(&rendered, &edited));
    }
    use super::*;
    /// The settings file's contents between two runs of the application.
    #[derive(Default)]
    struct Storage(Option<Vec<u8>>);
    impl Storage {
        fn holding(text: &str) -> Self {
            Self(Some(text.into()))
        }
        fn load(&self) -> Preferences {
            Preferences::restored(self.0.as_deref().and_then(Preferences::parse))
        }
        fn save(&mut self, preferences: &Preferences) {
            self.0 = Some(preferences.encode());
        }
        fn text(&self) -> &str {
            std::str::from_utf8(self.0.as_deref().unwrap()).unwrap()
        }
    }
    #[test]
    fn a_change_is_saved_once_its_drag_ends_and_is_there_after_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nested").join(SETTINGS_FILE);
        let mut settings = AppSettings::at(Some(path.clone()));
        assert_eq!(settings.value, Preferences::default());
        settings.commit(false);
        settings.value.multi_edit_limit = 3;
        settings.commit(true);
        drop(settings.writer.take());
        assert!(!path.exists(), "nothing is written unchanged or mid-drag");

        let mut settings = AppSettings::at(Some(path.clone()));
        settings.value.multi_edit_limit = 3;
        settings.commit(true);
        settings.value.multi_edit_limit = 5;
        settings.commit(false);
        drop(settings);
        assert_eq!(
            AppSettings::at(Some(path.clone())).value.multi_edit_limit,
            5
        );

        std::fs::remove_file(&path).unwrap();
        let mut settings = AppSettings::at(Some(path.clone()));
        let start = settings.value.multi_edit_limit;
        settings.value.multi_edit_limit = 9;
        settings.commit(true);
        settings.value.multi_edit_limit = start;
        settings.commit(true);
        settings.commit(false);
        drop(settings.writer.take());
        assert!(
            path.exists(),
            "a drag that returns to its start still saves"
        );

        let mut settings = AppSettings::at(Some(path.clone()));
        settings.value.multi_edit_limit = 7;
        drop(settings);
        assert_eq!(
            AppSettings::at(Some(path)).value.multi_edit_limit,
            7,
            "closing saves a change that never settled"
        );
    }
    #[test]
    fn a_change_is_reported_once_with_the_value_before_it() {
        let mut settings = AppSettings::at(None);
        assert_eq!(settings.commit(false), None);
        settings.value.multi_edit_limit = 3;
        settings.value.scope = Scope::Parade;
        assert_eq!(settings.commit(true), Some(Preferences::default()));
        assert_eq!(settings.commit(true), None, "one report per change");
        let dragged = settings.value.clone();
        settings.value.multi_edit_limit = 4;
        assert_eq!(
            settings.commit(false),
            Some(dragged),
            "each frame of a drag reports the frame before"
        );

        settings.value.multi_edit_limit = 9;
        settings.start_from_current();
        assert_eq!(settings.commit(false), None);
        assert!(!settings.unsaved, "startup overrides are not saved alone");
    }
    #[test]
    fn startup_overrides_are_saved_only_with_a_later_change() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE);
        let mut settings = AppSettings::at(Some(path.clone()));
        settings.value.multi_edit_limit = 9;
        settings.start_from_current();
        settings.commit(false);
        drop(settings);
        assert!(!path.exists());

        let mut settings = AppSettings::at(Some(path.clone()));
        settings.value.multi_edit_limit = 9;
        settings.start_from_current();
        settings.value.scope = Scope::Parade;
        drop(settings);
        let saved = AppSettings::at(Some(path)).value.clone();
        assert_eq!((saved.multi_edit_limit, saved.scope), (9, Scope::Parade));
    }
    #[test]
    fn the_writer_ends_with_the_newest_contents_and_leaves_nothing_else() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE);
        let writer = Writer::new(path.clone());
        for contents in 0..200 {
            writer.write(contents.to_string().into_bytes());
        }
        drop(writer);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "199");
        let names: Vec<_> = std::fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [SETTINGS_FILE], "no temporary file stays behind");
    }
    #[test]
    fn a_write_that_fails_keeps_the_application_running_and_later_writes_working() {
        let directory = tempfile::tempdir().unwrap();
        // A file where the settings folder should be: nothing can be written inside it.
        let blocked = directory.path().join("blocked");
        std::fs::write(&blocked, b"").unwrap();
        let path = blocked.join(SETTINGS_FILE);
        let mut settings = AppSettings::at(Some(path.clone()));
        settings.value.multi_edit_limit = 3;
        settings.commit(false);
        settings.value.multi_edit_limit = 4;
        settings.commit(false);
        assert_eq!(
            settings.value.multi_edit_limit, 4,
            "the value is kept in memory"
        );

        // Once the folder can exist, the next change is saved.
        std::fs::remove_file(&blocked).unwrap();
        settings.value.multi_edit_limit = 5;
        drop(settings);
        assert_eq!(AppSettings::at(Some(path)).value.multi_edit_limit, 5);
    }
    #[test]
    fn unreadable_settings_are_kept_aside_instead_of_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE);
        std::fs::write(&path, r#"{"multi_edit_limit":"many"}"#).unwrap();
        let mut settings = AppSettings::at(Some(path.clone()));
        assert_eq!(settings.value, Preferences::default());
        settings.value.multi_edit_limit = 4;
        drop(settings);
        assert_eq!(AppSettings::at(Some(path)).value.multi_edit_limit, 4);
        assert_eq!(
            std::fs::read_to_string(directory.path().join(UNREADABLE_FILE)).unwrap(),
            r#"{"multi_edit_limit":"many"}"#
        );
    }
    #[test]
    fn unknown_fields_do_not_reset_other_saved_settings() {
        let restored = Storage::holding(
            r#"{"organizer":"List","unknown":6,"disk_cache":{"max_bytes":5,"unknown":true}}"#,
        )
        .load();
        assert_eq!(restored.organizer, Organizer::List);
        assert_eq!(restored.disk_cache.max_bytes, 5);
        let earlier = Storage::holding(r#"{"decode_cache":{"max_bytes":5}}"#).load();
        assert_eq!(earlier.disk_cache, Preferences::default().disk_cache);
    }
    #[test]
    fn background_completion_setting_survives_restart_and_preserves_existing_default() {
        let mut store = Storage::holding(r#"{"scope":"Histogram"}"#);
        assert!(store.load().background_full_image_completion);
        let prefs = Preferences {
            background_full_image_completion: false,
            ..Default::default()
        };
        store.save(&prefs);
        assert!(!store.load().background_full_image_completion);
    }
    #[test]
    fn display_gamut_defaults_for_existing_preferences_and_survives_restart() {
        let mut store = Storage::holding(r#"{"scope":"Histogram"}"#);
        assert_eq!(
            store.load().display_gamut,
            crate::preferences::DisplayGamut::Monitor
        );
        for gamut in crate::preferences::DisplayGamut::ALL {
            let prefs = Preferences {
                display_gamut: gamut,
                ..Default::default()
            };
            store.save(&prefs);
            assert_eq!(store.load().display_gamut, gamut);
        }
    }
    #[test]
    fn appearance_defaults_to_the_system_and_survives_restart() {
        let mut store = Storage::holding(r#"{"scope":"Histogram"}"#);
        assert_eq!(store.load().appearance, Appearance::System);
        for appearance in Appearance::ALL {
            let prefs = Preferences {
                appearance,
                ..Default::default()
            };
            store.save(&prefs);
            assert_eq!(store.load().appearance, appearance);
        }
    }
    #[test]
    fn a_system_that_reports_no_appearance_gets_light_and_a_choice_overrides_the_system() {
        let ctx = eframe::egui::Context::default();
        // Set as follow_system does, without starting its Linux desktop reader.
        ctx.options_mut(|options| options.fallback_theme = crate::host::appearance::UNREPORTED);
        Appearance::System.configure(&ctx);
        assert_eq!(ctx.theme(), eframe::egui::Theme::Light);
        Appearance::Dark.configure(&ctx);
        assert_eq!(ctx.theme(), eframe::egui::Theme::Dark);
        // The host reports the system's theme with each frame's input.
        let input = eframe::egui::RawInput {
            system_theme: Some(eframe::egui::Theme::Dark),
            ..Default::default()
        };
        ctx.run_ui(input, |_| {}).textures_delta.clear();
        Appearance::Light.configure(&ctx);
        assert_eq!(ctx.theme(), eframe::egui::Theme::Light);
        Appearance::System.configure(&ctx);
        assert_eq!(
            ctx.theme(),
            eframe::egui::Theme::Dark,
            "System follows the system"
        );
    }
    #[test]
    fn help_popovers_default_to_hover_and_survive_restart() {
        use crate::help::Popovers;
        let mut store = Storage::holding(r#"{"scope":"Histogram"}"#);
        assert_eq!(store.load().help_popovers, Popovers::OnHover);
        for popovers in Popovers::ALL {
            let prefs = Preferences {
                help_popovers: popovers,
                ..Default::default()
            };
            store.save(&prefs);
            assert_eq!(store.load().help_popovers, popovers);
        }
    }
    #[test]
    fn display_profile_defaults_to_none_and_survives_restart() {
        let mut store = Storage::holding(r#"{"scope":"Histogram"}"#);
        assert_eq!(store.load().display_profile, None);
        let path = std::path::PathBuf::from("monitor.icc");
        store.save(&Preferences {
            display_profile: Some(path.clone()),
            ..Default::default()
        });
        assert_eq!(store.load().display_profile, Some(path));
    }
    #[test]
    fn dismissed_notices_survive_restart() {
        let mut store = Storage::holding(r#"{"scope":"Histogram"}"#);
        assert!(store.load().dismissed_notices.is_empty());
        let notice = crate::application_settings::Notice::DisplayProfile;
        store.save(&Preferences {
            dismissed_notices: [notice].into(),
            ..Default::default()
        });
        assert!(store.load().dismissed_notices.contains(&notice));
    }
    #[test]
    fn startup_request_preserves_remembered_mode_and_explicit_precedence() {
        let folder = std::path::PathBuf::from("card");
        let prefs = Preferences {
            last_folder: Some(folder.clone()),
            last_folder_mode: FolderMode::Import,
            ..Default::default()
        };
        let mut store = Storage::default();
        store.save(&prefs);
        let loaded = store.load();
        assert_eq!(
            loaded.startup_request(None),
            Some((
                folder.clone(),
                crate::folder_loader::Mode::Fixed(FolderMode::Import)
            ))
        );
        let explicit = std::path::PathBuf::from("explicit.x3f");
        assert_eq!(
            loaded.startup_request(Some(explicit.clone())),
            Some((
                explicit,
                crate::folder_loader::Mode::Explicit {
                    previous_folder: Some(folder),
                    previous_mode: FolderMode::Import
                }
            ))
        );
        store = Storage::holding(r#"{"last_folder":"card"}"#);
        assert_eq!(store.load().last_folder_mode, FolderMode::Browse);
    }

    /// Only the step from the unversioned settings file reads a saved 2 GiB
    /// as Automatic, so a 2 GiB chosen now stays a choice.
    #[test]
    fn a_saved_2_gib_memory_cache_stays_a_choice() {
        let mut storage = Storage::default();
        storage.save(&Preferences {
            memory_cache_bytes: Some(2048 * MIB),
            ..Default::default()
        });
        assert_eq!(storage.load().memory_cache_bytes, Some(2048 * MIB));
    }
    #[test]
    fn editing_target_limit_defaults_and_persists_separately_from_memory_settings() {
        let mut store = Storage::holding(r#"{"organizer":"List"}"#);
        assert_eq!(store.load().multi_edit_limit, 8);
        let prefs = Preferences {
            multi_edit_limit: 13,
            ..Default::default()
        };
        store.save(&prefs);
        let restored = store.load();
        assert_eq!(restored, prefs);
        assert_eq!(restored.thumbnail_cache_bytes(), DEFAULT_THUMBNAIL_BYTES);
        assert_eq!(restored.disk_cache, Preferences::default().disk_cache);
        store = Storage::holding(r#"{"multi_edit_limit":0}"#);
        assert_eq!(store.load().multi_edit_limit, 1);
    }

    #[test]
    fn processing_destination_survives_restart_independently_of_the_source_folder() {
        let mut store = Storage::holding(r#"{"organizer":"List"}"#);
        assert_eq!(store.load().processing_destination, None);
        store = Storage::holding(r#"{"processing_destination":"photos/remembered"}"#);
        assert_eq!(
            store.load().processing_destination,
            Some("photos/remembered".into())
        );
        let prefs = Preferences {
            last_folder: Some("card/DCIM".into()),
            processing_destination: Some("photos/selected".into()),
            ..Default::default()
        };
        store.save(&prefs);
        assert_eq!(store.load(), prefs);
    }
    #[test]
    fn processing_choices_default_to_dng_and_remain_independent_across_restart() {
        use foveonic::output::Format;
        use foveonic::render::TiffColorSpace;
        let mut store = Storage::holding(r#"{"organizer":"List"}"#);
        let mut prefs = store.load();
        assert_eq!(prefs.browse_processing.format, Format::Dng);
        assert_eq!(prefs.import_processing.format, Format::Dng);
        assert!(!prefs.import_processing.copy_only);
        prefs.browse_processing.format = Format::Tiff;
        prefs.browse_processing.tiff_color_space = Some(TiffColorSpace::AdobeRgb);
        prefs.import_processing.copy_only = true;
        store.save(&prefs);
        let restored = store.load();
        assert_eq!(restored, prefs);
        assert_eq!(restored.import_processing.format, Format::Dng);
        assert_eq!(restored.import_processing.tiff_color_space, None);
    }

    #[test]
    fn loupe_options_default_and_persist_without_a_transient_gesture() {
        use crate::loupe_tool::{Options, Size, Zoom};
        let mut store = Storage::holding(r#"{"scope":"Histogram"}"#);
        assert_eq!(store.load().loupe, Options::default());
        for size in Size::ALL {
            for zoom in Zoom::ALL {
                let options = Options {
                    size,
                    zoom,
                    centered: true,
                };
                let prefs = Preferences {
                    loupe: options,
                    ..Default::default()
                };
                store.save(&prefs);
                assert_eq!(store.load().loupe, options);
            }
        }
        assert!(serde_json::from_str::<Options>(r#"{"zoom":"percent300"}"#).is_err());
    }

    #[test]
    fn zoom_snap_defaults_to_200_and_survives_restart() {
        assert_eq!(
            Preferences::restored(None).zoom_snap,
            ZoomPreset::Percent200
        );
        let mut store = Storage::holding(r#"{"scope":"Parade"}"#);
        let loaded = store.load();
        assert_eq!(loaded.scope, Scope::Parade);
        assert_eq!(loaded.zoom_snap, ZoomPreset::Percent200);
        for zoom_snap in ZoomPreset::ALL {
            let prefs = Preferences {
                scope: loaded.scope,
                zoom_snap,
                ..Default::default()
            };
            store.save(&prefs);
            assert_eq!(store.load(), prefs);
        }
    }

    #[test]
    fn scope_viewport_defaults_on_and_explicit_off_survives_restart() {
        let mut store = Storage::holding(r#"{"scope":"Waveform"}"#);
        assert!(store.load().scope_viewport);
        let prefs = Preferences {
            scope_viewport: false,
            ..Default::default()
        };
        store.save(&prefs);
        assert_eq!(store.load(), prefs);
    }

    #[test]
    fn layout_round_trip_and_reorder() {
        let mut prefs = Preferences {
            organizer: Organizer::List,
            scope: Scope::Parade,
            ..Default::default()
        };
        prefs.move_section(Section::Navigator, Section::Metadata, true);
        prefs.toggle(Section::Editing);
        assert_eq!(
            prefs.sections,
            [
                Section::Scopes,
                Section::Editing,
                Section::Metadata,
                Section::Navigator
            ]
        );
        let mut store = Storage::default();
        store.save(&prefs);
        assert_eq!(store.load(), prefs);
        let text = store.text();
        assert!(!text.contains("exposure") && !text.contains("white_balance"));
    }

    #[test]
    fn browser_view_and_numeric_sort_survive_restart_without_persisting_queries() {
        assert!(!Preferences::default().browser_show_ratings);
        let mut store = Storage::default();
        let prefs = Preferences {
            organizer: Organizer::Large,
            browser_show_ratings: true,
            browser_sort: crate::browser::Sort {
                field: crate::browser::Field::Iso,
                reverse: true,
            },
            ..Default::default()
        };
        store.save(&prefs);
        assert_eq!(store.load(), prefs);
        assert!(!store.text().contains("ratings.json"));
    }
    #[test]
    fn missing_corrupt_or_duplicate_preferences_use_complete_layout() {
        assert_eq!(Preferences::restored(None), Preferences::default());
        let mut store = Storage::holding(r#"invalid"#);
        assert_eq!(store.load(), Preferences::default());
        store = Storage::holding(r#"{"sections":["Metadata","Metadata"]}"#);
        let prefs = store.load();
        assert_eq!(
            prefs.sections,
            [
                Section::Metadata,
                Section::Navigator,
                Section::Scopes,
                Section::Editing
            ]
        );
    }
    #[test]
    fn named_section_presets_and_family_defaults_survive_application_storage() {
        let mut prefs = Preferences::default();
        let recipe = foveonic::render::Recipe {
            exposure: 0.4,
            ..Default::default()
        };
        let family = foveonic::source::ProcessingFamily::Merrill;
        let entries = crate::editor::Scope::All.entries(&recipe, family);
        prefs
            .shared
            .editor
            .save("Portrait", |_| true, entries)
            .unwrap();
        let tone = crate::editor::Scope::Tool(crate::editor::Section::Tone);
        prefs
            .shared
            .editor
            .defaults
            .0
            .insert(family, tone.entries(&recipe, family));
        let mut storage = Storage::default();
        storage.save(&prefs);
        assert_eq!(storage.load(), prefs);
    }
    #[test]
    fn the_finder_extensions_read_their_part_from_the_saved_file() {
        use foveonic::shared_settings::{PreviewRecipe, PreviewResolution, SharedSettings};
        use foveonic::source::ProcessingFamily::Merrill;
        let mut prefs = Preferences {
            organizer: Organizer::List,
            ..Default::default()
        };
        let recipe = foveonic::render::Recipe::default();
        let entries = crate::editor::Scope::All.entries(&recipe, Merrill);
        let editor = &mut prefs.shared.editor;
        editor.save("Portrait", |_| true, entries.clone()).unwrap();
        editor.defaults.0.insert(Merrill, entries);
        prefs.shared.finder_preview.resolution = PreviewResolution::Full;
        prefs
            .shared
            .finder_preview
            .recipes
            .insert(Merrill, PreviewRecipe::Preset("Portrait".into()));

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE);
        let mut settings = AppSettings::at(Some(path.clone()));
        settings.value = prefs.clone();
        drop(settings);
        assert_eq!(SharedSettings::load(&path), prefs.shared);
        assert_eq!(AppSettings::at(Some(path)).value, prefs);
    }
    #[test]
    fn the_saved_names_the_finder_extensions_read_are_fixed() {
        use foveonic::shared_settings::{PreviewRecipe, PreviewResolution, SharedSettings};
        use foveonic::source::ProcessingFamily::Merrill;
        // Written out, so renaming a field cannot orphan saved presets unnoticed.
        let saved = r#"{
            "organizer": "List",
            "a_later_setting": 1,
            "editor": {"presets": [
                {"name": "X", "entries": {"/exposure": 0.5}}
            ]},
            "finder_preview": {
                "resolution": "Full",
                "quality": "quality",
                "recipes": {"Merrill": {"Preset": "X"}}
            }
        }"#;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SETTINGS_FILE);
        std::fs::write(&path, saved).unwrap();
        let preferences = Preferences::parse(saved.as_bytes()).unwrap();
        let shared = SharedSettings::load(&path);
        assert_eq!(preferences.shared, shared);
        assert_eq!(preferences.organizer, Organizer::List);
        assert_eq!(shared.editor.presets[0].name, "X");
        assert_eq!(shared.finder_preview.resolution, PreviewResolution::Full);
        assert_eq!(
            shared.finder_preview.quality,
            foveonic::render::ProcessingQuality::Quality
        );
        assert_eq!(
            shared.preview_choice(Merrill),
            PreviewRecipe::Preset("X".into())
        );
        let written = serde_json::to_value(Preferences::default()).unwrap();
        assert!(written.get("editor").is_some() && written.get("finder_preview").is_some());
        assert!(written.get("shared").is_none());
    }
    /// Core names the folder the app has always used, which `eframe` chose.
    #[test]
    fn settings_stay_in_the_folder_eframe_chose() {
        assert_eq!(
            foveonic::shared_settings::storage_directory(),
            eframe::storage_dir(APP_ID)
        );
    }
    #[cfg(macos)]
    #[test]
    fn settings_are_saved_where_the_finder_extensions_look() {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap();
        assert_eq!(
            foveonic::shared_settings::storage_directory()
                .map(|directory| directory.join(SETTINGS_FILE)),
            Some(foveonic::shared_settings::macos_file(&home, APP_ID))
        );
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    #[test]
    fn master_memory_defaults_round_trips_and_bounds_thumbnail_share() {
        let old: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(old.memory_cache_bytes, None);
        assert_eq!(old.thumbnail_cache_bytes(), 512 * MIB);
        let prefs = Preferences {
            memory_cache_bytes: Some(1024 * MIB),
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&prefs).unwrap();
        let loaded: Preferences = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(loaded, prefs);
        assert_eq!(loaded.thumbnail_cache_bytes(), 256 * MIB);
        assert!(!String::from_utf8(bytes)
            .unwrap()
            .contains("thumbnail_cache_bytes"));
        let mut invalid = Preferences {
            memory_cache_bytes: Some(0),
            ..Default::default()
        };
        invalid.normalize();
        assert_eq!(invalid.memory_cache_bytes, Some(MIN_MEMORY_CACHE_BYTES));
        invalid.memory_cache_bytes = Some(u64::MAX);
        invalid.normalize();
        assert_eq!(
            invalid.memory_cache_bytes,
            Some(u64::MAX),
            "the target has no upper bound"
        );
    }
    #[test]
    fn processing_quality_defaults_to_speed_and_round_trips_as_workspace_state() {
        assert_eq!(
            Preferences::default().processing_quality,
            ProcessingQuality::Speed
        );
        let prefs = Preferences {
            processing_quality: ProcessingQuality::Quality,
            white_viewport_background: true,
            ..Default::default()
        };
        let bytes = serde_json::to_vec(&prefs).unwrap();
        assert_eq!(
            serde_json::from_slice::<Preferences>(&bytes).unwrap(),
            prefs
        );
    }
    #[test]
    fn processing_and_cache_configuration_roundtrip_without_changing_photo_settings() {
        let prefs = Preferences {
            processing_quality: ProcessingQuality::Quality,
            disk_cache: foveonic::disk_cache::Settings {
                enabled: false,
                max_bytes: 5_000_000_000,
            },
            ..Default::default()
        };
        let encoded = serde_json::to_vec(&prefs).unwrap();
        assert_eq!(
            serde_json::from_slice::<Preferences>(&encoded).unwrap(),
            prefs
        );
        let settings = foveonic::render::Recipe::new("Sunlight", "Standard");
        assert!(
            !String::from_utf8(foveonic::sidecar::encode(&settings).unwrap())
                .unwrap()
                .contains("disk_cache")
        );
    }
}

#[cfg(test)]
mod editing_order_tests {
    use super::*;
    #[test]
    fn editing_order_round_trips_and_restores_missing_hidden_sections() {
        let mut prefs = Preferences::default();
        assert_eq!(
            prefs.editing_sections[2..5],
            [
                EditingSection::Tone,
                EditingSection::Saturation,
                EditingSection::ColorEditor
            ]
        );
        crate::editor::move_section(
            &mut prefs.editing_sections,
            EditingSection::ColorEditor,
            EditingSection::Corrections,
            true,
        );
        let saved = serde_json::to_vec(&prefs).unwrap();
        let mut restored: Preferences = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.editing_sections, prefs.editing_sections);
        restored.editing_sections = vec![
            EditingSection::ColorEditor,
            EditingSection::Tone,
            EditingSection::ColorEditor,
        ];
        restored.normalize();
        assert_eq!(restored.editing_sections.len(), EditingSection::ALL.len());
        assert_eq!(
            &restored.editing_sections[..3],
            &[
                EditingSection::WhiteBalance,
                EditingSection::ColorEditor,
                EditingSection::Tone
            ]
        );
    }
}
