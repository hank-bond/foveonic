//! Runs declared native diagnostic cases through the existing application and capture controller.

use super::Smoke;
use crate::{
    multi_edit_controls::{Edit, Mapping, NumberChange},
    preferences::FolderMode,
    App,
};
use eframe::egui;
use foveonic::render::ProcessingQuality;
use foveonic::{profile::Mode, render::Recipe};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Weak;
use std::time::Duration;
use web_time::Instant;

/// How long a slider step waits for its control to scroll into view.
const SLIDER_REVEAL_TIMEOUT: Duration = Duration::from_secs(2);
// How long priming waits for an opened photo's cache entry before opening it again,
// and how often it opens a photo before leaving the scenario to time out.
const PRIME_ENTRY_WAIT: Duration = Duration::from_secs(10);
const PRIME_OPENS: usize = 3;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Case {
    Initial,
    WarmDisk,
    WarmEdit,
    CachedSwitch,
    RapidSupersession,
    MemoryPressure,
    SliderDrag,
    SelectionJourney,
    SelectionPressure,
    BackgroundEdit,
    TransitionJourney,
    LifecycleJourney,
    BrowserJourney,
    CollectionJourney,
    ChoiceJourney,
    SourceLoading,
    CacheWorkflow,
    Smoothness,
    ZoomPan,
    LoupePan,
}
impl Case {
    fn observes_controls(self) -> bool {
        matches!(
            self,
            Self::SliderDrag
                | Self::LifecycleJourney
                | Self::ChoiceJourney
                | Self::BackgroundEdit
                | Self::SourceLoading
        )
    }
    fn selection_journey(self) -> bool {
        matches!(self, Self::SelectionJourney | Self::SelectionPressure)
    }
    fn manual_exposure_journey(self) -> bool {
        self.selection_journey()
            || matches!(
                self,
                Self::BackgroundEdit
                    | Self::TransitionJourney
                    | Self::LifecycleJourney
                    | Self::BrowserJourney
                    | Self::CollectionJourney
                    | Self::ChoiceJourney
                    | Self::SourceLoading
                    | Self::CacheWorkflow
            )
    }
}
/// Write each photo's disk cache entry the way the app does, by opening it.
fn prime_disk_cache(cache: Arc<foveonic::disk_cache::Cache>, paths: Vec<PathBuf>) {
    foveonic::platform::thread::spawn(move || {
        for path in paths {
            // A busy cache writer drops an entry, so open again until it is there.
            for _ in 0..PRIME_OPENS {
                if cache.selection(&path).is_some() {
                    break;
                }
                let _ = cache.open(&path, foveonic::disk_cache::OpenFor::Display, |_| {});
                let deadline = Instant::now() + PRIME_ENTRY_WAIT;
                while cache.selection(&path).is_none() && Instant::now() < deadline {
                    foveonic::platform::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    });
}

fn default_folder_mode() -> FolderMode {
    FolderMode::Import
}
fn read_folder_mode<'de, D: serde::Deserializer<'de>>(input: D) -> Result<FolderMode, D::Error> {
    match String::deserialize(input)?.as_str() {
        "browse" => Ok(FolderMode::Browse),
        "import" => Ok(FolderMode::Import),
        _ => Err(serde::de::Error::custom(
            "folder_mode must be browse or import",
        )),
    }
}
#[derive(Deserialize)]
struct Config {
    name: Case,
    photo_count: usize,
    #[serde(default = "default_native_photo_count")]
    native_photo_count: usize,
    quality: ProcessingQuality,
    #[serde(deserialize_with = "read_mode")]
    mode: Mode,
    directory: PathBuf,
    sources: Vec<PathBuf>,
    capture_directory: PathBuf,
    repeats: usize,
    rapid_edits: usize,
    pressure_bytes: u64,
    timeout_seconds: u64,
    #[serde(default = "default_disk_cache_bytes")]
    disk_cache_bytes: u64,
    /// `None` leaves the target to the device, as the app's default does.
    #[serde(default)]
    memory_cache_bytes: Option<u64>,
    #[serde(default = "default_control_pointer")]
    control_pointer: String,
    #[serde(default = "default_drag_steps")]
    drag_steps: usize,
    #[serde(default = "default_drag_fraction")]
    drag_fraction: f32,
    #[serde(default)]
    drag_pattern: super::slider::Pattern,
    #[serde(default)]
    light_theme: bool,
    #[serde(default = "default_true")]
    mixed_values: bool,
    #[serde(default = "default_editing_section")]
    editing_section: crate::preferences::EditingSection,
    #[serde(default)]
    capture_images: bool,
    #[serde(default)]
    save_on_exit: bool,
    #[serde(default = "default_folder_mode", deserialize_with = "read_folder_mode")]
    folder_mode: FolderMode,
    #[serde(default)]
    exit_with_pending: bool,
    #[serde(default)]
    seed: u64,
    #[serde(default = "default_action_count")]
    action_count: usize,
    #[serde(default = "default_edit_kind")]
    edit_kind: String,
}
fn default_edit_kind() -> String {
    "exposure".into()
}
fn default_native_photo_count() -> usize {
    1
}
fn default_action_count() -> usize {
    8
}
fn default_editing_section() -> crate::preferences::EditingSection {
    crate::preferences::EditingSection::Tone
}
fn default_true() -> bool {
    true
}
fn default_control_pointer() -> String {
    "/exposure".into()
}
fn default_drag_steps() -> usize {
    12
}
fn default_drag_fraction() -> f32 {
    0.2
}
fn default_disk_cache_bytes() -> u64 {
    foveonic::disk_cache::Settings::default().max_bytes
}
fn read_mode<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Mode, D::Error> {
    String::deserialize(input)?
        .parse()
        .map_err(serde::de::Error::custom)
}
#[derive(Clone, Copy)]
enum Action {
    Initial,
    PrepareGrid,
    Edit(f64),
    Switch(usize),
    Remove,
    Readd,
    Rapid,
    Pressure,
    SliderDrag,
    SelectionJourney,
    Restore,
    Evict,
    Rebuild,
    BackgroundEdit,
    BackgroundWait,
    TransitionJourney,
    ChoiceJourney,
    SourceLoading,
    LifecycleJourney,
    BrowserJourney,
    CollectionJourney,
    CacheWorkflow,
    Smoothness,
    Pan,
}
impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Initial => "initial-selection",
            Self::PrepareGrid => "prepare-demand-grid",
            Self::Edit(_) => "warm-edit",
            Self::Switch(_) => "cached-switch",
            Self::Remove => "remove-pending",
            Self::Readd => "readd-pending",
            Self::Rapid => "rapid-supersession",
            Self::Pressure => "memory-pressure",
            Self::SliderDrag => "slider-drag",
            Self::SelectionJourney => "selection-journey",
            Self::Restore => "restore-selection",
            Self::Evict => "cache-eviction",
            Self::Rebuild => "evicted-edit",
            Self::BackgroundEdit => "background-edit",
            Self::BackgroundWait => "background-finish",
            Self::TransitionJourney => "transition-journey",
            Self::ChoiceJourney => "choice-journey",
            Self::SourceLoading => "source-loading",
            Self::LifecycleJourney => "lifecycle-journey",
            Self::BrowserJourney => "browser-journey",
            Self::CollectionJourney => "collection-journey",
            Self::CacheWorkflow => "cache-workflow",
            Self::Smoothness => "smoothness",
            Self::Pan => "pan",
        }
    }
    fn coverage(self) -> &'static str {
        match self {
            Self::Remove
            | Self::SourceLoading
            | Self::SelectionJourney
            | Self::Rebuild
            | Self::TransitionJourney
            | Self::LifecycleJourney
            | Self::BrowserJourney
            | Self::Smoothness
            | Self::Pan => "mixed",
            Self::Switch(_)
            | Self::Readd
            | Self::SliderDrag
            | Self::Restore
            | Self::ChoiceJourney => "input-dispatch",
            _ => "direct-command",
        }
    }
}
enum Phase {
    Setup,
    Folder,
    PrimingDisk,
    Starting,
    Running,
    Saving,
    Done,
}

struct ImageCapture {
    evidence: serde_json::Value,
    result: crate::channels::Receiver<Result<(), String>>,
    finished: bool,
}

pub(super) struct Scenario {
    config: Config,
    manifest: serde_json::Value,
    phase: Phase,
    paths: Vec<PathBuf>,
    expected: BTreeMap<PathBuf, Recipe>,
    targets: Vec<PathBuf>,
    cached: BTreeMap<PathBuf, Weak<foveonic::image::ImageTexture>>,
    actions: VecDeque<Action>,
    action: Option<Action>,
    step: u64,
    began: Instant,
    observed: BTreeMap<PathBuf, u64>,
    results: Vec<serde_json::Value>,
    rapid_left: usize,
    ready_time: Option<f64>,
    failed: Option<String>,
    drag: Option<super::slider::Drag>,
    /// Completed drags, in order; `drag` is the one in progress.
    drags: Vec<super::slider::Drag>,
    drag_checked: bool,
    drag_reveal_since: Option<Instant>,
    drag_layout: Option<([f32; 4], [f32; 4], usize)>,
    failure_screenshot: Option<Instant>,
    screenshot_finished: bool,
    /// Each target's settled image, taken in the frame the last step settled, so a
    /// later speculative full-size image cannot replace what is checked.
    final_images: Vec<(serde_json::Value, foveonic::inspection::Content)>,
    image_captures: Option<Vec<ImageCapture>>,
    journey: Option<super::selection::SelectionJourney>,
    background_edit: Option<super::background::BackgroundEdit>,
    transitions: Option<super::transitions::TransitionJourney>,
    choices: Option<super::choices::ChoiceJourney>,
    source_loading: Option<super::source_loading::SourceLoading>,
    lifecycle: Option<super::lifecycle::LifecycleJourney>,
    browser_journey: Option<super::browser_journey::BrowserJourney>,
    collection_journey: Option<super::collection::CollectionJourney>,
    cache_workflow: Option<super::cache_workflow::Driver>,
    smoothness: Option<super::smoothness::Driver>,
    pan: Option<super::pan::Driver>,
    feedback: Vec<super::journey::ImageFeedback>,
    retained_before: Vec<PathBuf>,
    eviction: Option<serde_json::Value>,
    rebuild_edited: bool,
    ui_started: Option<Instant>,
    ui_samples: Vec<serde_json::Value>,
    paint_stages: Vec<serde_json::Value>,
    geometry: serde_json::Value,
    shutdown_exposures: Vec<f32>,
    shutdown_pending: Option<serde_json::Value>,
    session: Option<SessionCase>,
    remaining: VecDeque<Scenario>,
}

struct SessionCase {
    id: String,
    case_id: String,
    index: usize,
    count: usize,
    evidence_directory: PathBuf,
}
impl Scenario {
    pub(super) fn observe_admitted(
        &mut self,
        frame: &crate::rendering::worker::RenderResult,
        current: bool,
        visible: Option<[u32; 4]>,
    ) {
        if matches!(self.phase, Phase::Running) {
            if matches!(self.action, Some(Action::CacheWorkflow)) {
                if let Some(driver) = &mut self.cache_workflow {
                    driver.observe_admitted(&self.paths, frame, current, visible);
                }
            }
            if matches!(self.action, Some(Action::Smoothness)) {
                if let Some(driver) = &mut self.smoothness {
                    driver.observe_admitted(frame);
                }
            }
            if matches!(self.action, Some(Action::Pan)) {
                if let Some(driver) = &mut self.pan {
                    driver.observe_admitted(&self.paths, frame);
                }
            }
        }
    }
    pub(super) fn expects_failure(&self, path: &Path) -> bool {
        self.lifecycle
            .as_ref()
            .is_some_and(|journey| journey.expects_failure(path))
    }
    #[cfg(not(browser))]
    pub(super) fn is_reused_session(&self) -> bool {
        self.session.is_some()
    }
    pub(super) fn from_env() -> Option<Self> {
        let path = std::env::var_os("FOVEONIC_GUI_SCENARIO_MANIFEST")?;
        // Explicit scenario configuration is cold application setup, never a widget filesystem probe.
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).expect("cannot read scenario manifest"))
                .expect("invalid scenario manifest");
        if let Some(session) = manifest.get("session") {
            let (id, cases) = validate_session(session).expect("invalid slider session");
            let count = cases.len();
            let mut scenarios: VecDeque<_> = cases
                .into_iter()
                .enumerate()
                .map(|(index, manifest)| {
                    let case_id = manifest["case_id"].as_str().unwrap().to_owned();
                    let evidence_directory =
                        PathBuf::from(manifest["evidence_directory"].as_str().unwrap());
                    let mut scenario = Self::from_manifest(manifest);
                    scenario.session = Some(SessionCase {
                        id: id.clone(),
                        case_id,
                        index,
                        count,
                        evidence_directory,
                    });
                    scenario
                })
                .collect();
            let mut first = scenarios.pop_front().unwrap();
            first.remaining = scenarios;
            Some(first)
        } else {
            Some(Self::from_manifest(manifest))
        }
    }
    fn from_manifest(manifest: serde_json::Value) -> Self {
        let config: Config = serde_json::from_value(manifest["scenario"].clone())
            .expect("invalid scenario configuration");
        assert!(
            (1..=8).contains(&config.photo_count),
            "native scenario photo count must be one through eight"
        );
        assert_eq!(
            config.sources.len(),
            config.photo_count,
            "scenario inputs must match its photo count"
        );
        assert!(
            config.name != Case::CachedSwitch || config.photo_count >= 2,
            "cached switching needs at least two photographs"
        );
        assert!(
            config.name != Case::CacheWorkflow || config.photo_count >= 2,
            "cache workflow needs at least two photographs"
        );
        assert!(
            config.name != Case::CacheWorkflow
                || (1..=config.photo_count).contains(&config.native_photo_count),
            "cache workflow zooms between one and all of its photographs"
        );
        assert!(
            config.name != Case::SliderDrag
                || ((!config.mixed_values || config.photo_count >= 2)
                    && config.drag_steps >= 3
                    && (0.0..0.45).contains(&config.drag_fraction)
                    && config.control_pointer.starts_with('/')
                    && (!config.capture_images || config.repeats == 1)),
            "slider drag requires two photos for mixed values, a setting pointer, a usable gesture and one drag when capturing images"
        );
        assert!(
            config.repeats > 0 && config.rapid_edits > 0 && config.timeout_seconds > 0,
            "scenario repetition and timeout values must be positive"
        );
        assert!(
            !matches!(config.name, Case::BackgroundEdit | Case::BrowserJourney)
                || config.folder_mode == FolderMode::Import,
            "background-edit and browser-journey require Import mode, which has picks"
        );
        assert!(!config.exit_with_pending || (config.folder_mode == FolderMode::Browse && config.save_on_exit && config.mode != Mode::Off && !config.capture_images && (2..=8).contains(&config.photo_count) && matches!(config.name, Case::Initial | Case::WarmDisk)), "pending shutdown requires Browse, a saved capture, two to eight photos and an initial or warm-disk case");
        let shutdown_exposures = if config.exit_with_pending {
            manifest["inputs"]
                .as_array()
                .expect("declared inputs")
                .iter()
                .map(|input| {
                    assert_eq!(input["settings"]["exposure_auto"], false);
                    let exposure = input["settings"]["exposure"]
                        .as_f64()
                        .expect("declared manual exposure")
                        as f32;
                    assert!(
                        exposure.is_finite() && (-4.0..=3.75).contains(&exposure),
                        "pending shutdown exposure out of range"
                    );
                    exposure
                })
                .collect()
        } else {
            Vec::new()
        };
        assert!(
            !config.capture_images
                || config.name == Case::SliderDrag
                || config.name.manual_exposure_journey(),
            "image comparison requires an exposure or selection journey"
        );
        let exposures = if config.name.manual_exposure_journey() {
            assert!(
                config.photo_count >= 2,
                "selection journeys require at least two photographs"
            );
            let exposures = manifest["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|input| {
                    assert_eq!(input["settings"]["exposure_auto"], false);
                    input["settings"]["exposure"]
                        .as_f64()
                        .expect("declared exposure") as f32
                })
                .collect();
            exposures
        } else {
            Vec::new()
        };
        let journey = config
            .name
            .selection_journey()
            .then(|| super::selection::SelectionJourney::new(exposures.clone()));
        if config.name.selection_journey() {
            assert!(
                exposures
                    .iter()
                    .all(|value: &f32| value.is_finite() && (-3.625..=3.625).contains(value)),
                "selection journey exposure offsets must remain in range"
            );
        }
        if config.name == Case::CacheWorkflow {
            assert!(
                exposures
                    .iter()
                    .all(|value: &f32| value.is_finite() && (-4. ..=3.625).contains(value)),
                "cache workflow exposure offsets must remain in range"
            );
        }
        assert!(
            config.name != Case::TransitionJourney
                || super::transitions::valid_count(config.action_count),
            "transition action_count must be 1 through 64"
        );
        let transitions = (config.name == Case::TransitionJourney).then(|| {
            super::transitions::TransitionJourney::new(
                exposures.clone(),
                config.seed,
                config.action_count,
            )
        });
        let browser_journey = (config.name == Case::BrowserJourney).then(|| {
            super::browser_journey::BrowserJourney::new(exposures.clone(), config.sources.clone())
        });
        let collection_journey = (config.name == Case::CollectionJourney).then(|| {
            super::collection::CollectionJourney::new(
                config.sources.clone(),
                exposures.clone(),
                config
                    .capture_directory
                    .parent()
                    .unwrap()
                    .join("collection-inputs"),
            )
        });
        let choices = (config.name == Case::ChoiceJourney).then(|| {
            super::choices::ChoiceJourney::new(
                manifest["inputs"]
                    .as_array()
                    .expect("choice journey requires declared inputs"),
            )
            .expect("invalid choice journey fixture")
        });
        let background_edit = (config.name == Case::BackgroundEdit)
            .then(|| super::background::BackgroundEdit::new(exposures.clone()));
        let lifecycle = (config.name == Case::LifecycleJourney)
            .then(|| super::lifecycle::LifecycleJourney::new(exposures[0]));
        let source_loading = (config.name == Case::SourceLoading)
            .then(|| super::source_loading::SourceLoading::new(exposures.clone()));
        let cache_workflow = (config.name == Case::CacheWorkflow).then(|| {
            super::cache_workflow::Driver::new(exposures.clone(), config.native_photo_count)
        });
        let smoothness = (config.name == Case::Smoothness).then(super::smoothness::Driver::new);
        let pan = match config.name {
            Case::ZoomPan => Some(super::pan::Tool::Zoom),
            Case::LoupePan => Some(super::pan::Tool::Loupe),
            _ => None,
        }
        .map(|tool| super::pan::Driver::new(tool, config.photo_count));
        let feedback = (0..config.photo_count)
            .map(|_| super::journey::ImageFeedback::default())
            .collect();
        Self {
            paths: config.sources.clone(),
            config,
            source_loading,
            manifest,
            phase: Phase::Setup,
            expected: BTreeMap::new(),
            targets: vec![],
            cached: BTreeMap::new(),
            actions: VecDeque::new(),
            action: None,
            step: 0,
            began: Instant::now(),
            observed: BTreeMap::new(),
            results: vec![],
            rapid_left: 0,
            ready_time: None,
            failed: None,
            drag: None,
            drags: Vec::new(),
            drag_checked: false,
            drag_reveal_since: None,
            drag_layout: None,
            failure_screenshot: None,
            screenshot_finished: false,
            final_images: Vec::new(),
            image_captures: None,
            journey,
            background_edit,
            transitions,
            choices,
            lifecycle,
            browser_journey,
            collection_journey,
            cache_workflow,
            smoothness,
            pan,
            feedback,
            retained_before: Vec::new(),
            eviction: None,
            rebuild_edited: false,
            ui_started: None,
            ui_samples: Vec::new(),
            paint_stages: Vec::new(),
            geometry: serde_json::Value::Null,
            shutdown_exposures,
            shutdown_pending: None,
            session: None,
            remaining: VecDeque::new(),
        }
    }
    fn marker(&self, phase: &str, extra: serde_json::Value) {
        let mut fields = serde_json::json!({"scenario":self.manifest["scenario"]["name"],"action":self.action.map_or("setup",Action::name),"phase":phase,"step":self.step,"photo_count":self.targets.len(),"processing_quality":format!("{:?}",self.config.quality)});
        fields
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        crate::timing::scenario_step(
            "scenario.step",
            self.action.map_or("direct-command", Action::coverage),
            fields,
        );
    }
    pub(super) fn configure_cache(&self, settings: &mut foveonic::disk_cache::Settings) {
        settings.enabled = self.config.disk_cache_bytes > 0;
        settings.max_bytes = self.config.disk_cache_bytes;
    }
    /// Reused slider sessions advance UI-driven transitions immediately instead
    /// of waiting for the 20 ms fallback timer.
    fn request_next_frame(&self, ctx: &egui::Context) {
        if self.session.is_some() {
            ctx.request_repaint();
        }
    }
    pub(super) fn tick(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        previous_cpu_ms: Option<f64>,
    ) {
        ctx.request_repaint_after(Duration::from_millis(20));
        if matches!(self.phase, Phase::Setup) {
            if let Some(session) = &self.session {
                smoke.directory = session.evidence_directory.clone();
            }
        }
        if matches!(self.phase, Phase::Running) {
            self.observe_ui(app, ctx, smoke, previous_cpu_ms);
            if self.exposure_model().is_some() {
                for index in 0..self.paths.len() {
                    let desired = self.exposure_model().unwrap().exposures()[index];
                    let shown = self
                        .frame(app, &self.paths[index])
                        .filter(|frame| {
                            frame.request.rendition == crate::editor::Rendition::Current
                        })
                        .map(|frame| frame.artifact.settings.recipe.exposure);
                    if let Err(error) = self.feedback[index].observe(desired, shown) {
                        self.failed = Some(format!("photo {index}: {error}"));
                    }
                }
            }
        }
        if let Some(error) = app.diagnostics.error() {
            self.failed.get_or_insert_with(|| error.to_owned());
        }
        if !matches!(self.phase, Phase::Saving | Phase::Done)
            && self.began.elapsed() > Duration::from_secs(self.config.timeout_seconds)
        {
            self.failed
                .get_or_insert_with(|| format!("scenario step {} did not settle", self.step));
        }
        if self.failed.is_some() && !matches!(self.phase, Phase::Saving | Phase::Done) {
            if let Some(driver) = &mut self.smoothness {
                driver.release(app, ctx, smoke);
            }
            if let Some(driver) = &mut self.pan {
                driver.release(app, ctx);
            }
            self.finish(app, smoke);
        }
        match self.phase {
            Phase::Setup => {
                if app.view_busy() || !app.selection_loaded() || app.active_image().is_none() {
                    return;
                }
                app.preferences.value.multi_edit_limit = self.config.photo_count;
                app.preferences.value.memory_cache_bytes = self.config.memory_cache_bytes;
                app.preferences.value.processing_quality = self.config.quality;
                if matches!(
                    self.config.name,
                    Case::ChoiceJourney | Case::BackgroundEdit | Case::LifecycleJourney
                ) {
                    app.preferences.value.collapsed = [
                        crate::preferences::Section::Navigator,
                        crate::preferences::Section::Scopes,
                        crate::preferences::Section::Metadata,
                    ]
                    .into();
                    let section = if self.config.name == Case::ChoiceJourney {
                        crate::preferences::EditingSection::WhiteBalance
                    } else {
                        crate::preferences::EditingSection::Tone
                    };
                    app.preferences
                        .value
                        .editing_sections
                        .retain(|current| *current != section);
                    app.preferences.value.editing_sections.insert(0, section);
                }
                if self.config.name == Case::SliderDrag {
                    ctx.set_theme(if self.config.light_theme {
                        egui::Theme::Light
                    } else {
                        egui::Theme::Dark
                    });
                    app.preferences.value.collapsed = [
                        crate::preferences::Section::Navigator,
                        crate::preferences::Section::Scopes,
                        crate::preferences::Section::Metadata,
                    ]
                    .into();
                    app.preferences
                        .value
                        .editing_sections
                        .retain(|section| *section != self.config.editing_section);
                    app.preferences
                        .value
                        .editing_sections
                        .insert(0, self.config.editing_section);
                }
                app.open(self.config.directory.clone(), self.config.folder_mode);
                self.phase = Phase::Folder;
            }
            Phase::Folder => {
                if app.folder_loader.loading()
                    || app.browser.import_mode != (self.config.folder_mode == FolderMode::Import)
                {
                    return;
                }
                if !self.awaits_folder_render() {
                    self.begin_actions(app, ctx, smoke);
                    return;
                }
                if !app.selection_loaded() || app.view_busy() {
                    return;
                }
                if self.config.name != Case::Initial && self.config.disk_cache_bytes > 0 {
                    prime_disk_cache(app.worker.cache.clone(), self.paths.clone());
                }
                self.phase = Phase::PrimingDisk;
            }
            Phase::PrimingDisk => {
                if app.view_busy() || !app.selection_loaded() {
                    return;
                }
                if self.config.name != Case::Initial
                    && self.config.disk_cache_bytes > 0
                    && !self
                        .paths
                        .iter()
                        .all(|path| app.worker.cache.selection(path).is_some())
                {
                    return;
                }
                self.begin_actions(app, ctx, smoke);
            }
            Phase::Starting => {
                if app.diagnostics.active() {
                    self.next(app, ctx, smoke);
                }
            }
            Phase::Running => {
                if matches!(self.action, Some(Action::Smoothness)) {
                    let completed =
                        self.smoothness
                            .as_mut()
                            .unwrap()
                            .advance(app, ctx, smoke, &self.paths);
                    match completed {
                        Ok(false) => return,
                        Ok(true) => {
                            for path in &self.targets {
                                self.expected
                                    .insert(path.clone(), self.settings(app, path).clone());
                            }
                        }
                        Err(error) => {
                            if let Some(driver) = &mut self.smoothness {
                                driver.release(app, ctx, smoke);
                            }
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::Pan)) {
                    let completed =
                        self.pan
                            .as_mut()
                            .unwrap()
                            .advance(app, ctx, smoke, &self.paths);
                    match completed {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.pan.as_mut().unwrap().release(app, ctx);
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::CacheWorkflow)) {
                    let completed =
                        self.cache_workflow
                            .as_mut()
                            .unwrap()
                            .advance(app, ctx, smoke, &self.paths);
                    self.update_journey_expectations();
                    match completed {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::SourceLoading)) {
                    let result =
                        self.source_loading
                            .as_mut()
                            .unwrap()
                            .advance(app, ctx, smoke, &self.paths);
                    self.update_journey_expectations();
                    match result {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::ChoiceJourney)) {
                    match self.choices.as_mut().unwrap().advance(
                        app,
                        smoke,
                        &self.paths,
                        &mut self.expected,
                    ) {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::CollectionJourney)) {
                    match self.collection_journey.as_mut().unwrap().advance(app, ctx) {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::BrowserJourney)) {
                    let completed = self
                        .browser_journey
                        .as_mut()
                        .unwrap()
                        .advance(app, ctx, smoke);
                    self.update_journey_expectations();
                    match completed {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::LifecycleJourney)) {
                    let trial = self.config.capture_directory.parent().unwrap();
                    match self.lifecycle.as_mut().unwrap().advance(
                        app,
                        ctx,
                        smoke,
                        &self.paths,
                        trial,
                        &mut self.expected,
                    ) {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::TransitionJourney)) {
                    let completed =
                        self.transitions
                            .as_mut()
                            .unwrap()
                            .advance(app, ctx, smoke, &self.paths);
                    self.update_journey_expectations();
                    match completed {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::BackgroundEdit)) {
                    let destination = self
                        .config
                        .capture_directory
                        .parent()
                        .unwrap()
                        .join("background-output");
                    let completed = self.background_edit.as_mut().unwrap().advance(
                        app,
                        ctx,
                        &self.paths,
                        &destination,
                    );
                    self.update_journey_expectations();
                    match completed {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::BackgroundWait)) {
                    let progress = app.import.smoke_batch_progress();
                    if !progress.errors.is_empty() {
                        self.failed =
                            Some(format!("background export failed: {:?}", progress.errors));
                        self.finish(app, smoke);
                        return;
                    }
                    if progress.running {
                        return;
                    }
                    if progress.completed != 1 {
                        self.failed =
                            Some("background export did not complete one photograph".into());
                        self.finish(app, smoke);
                        return;
                    }
                }
                if matches!(self.action, Some(Action::SelectionJourney)) {
                    let completed =
                        self.journey
                            .as_mut()
                            .unwrap()
                            .advance(app, ctx, smoke, &self.paths);
                    self.update_journey_expectations();
                    match completed {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                            return;
                        }
                    }
                }
                if matches!(self.action, Some(Action::Evict)) && self.eviction.is_none() {
                    let after: Vec<_> = app
                        .worker
                        .memory_status()
                        .reduced_sources
                        .into_iter()
                        .map(|(path, _)| path)
                        .collect();
                    let source = self.retained_before.iter().find(|path| {
                        self.paths.contains(path)
                            && app.selected.as_ref() != Some(path)
                            && !after.contains(path)
                    });
                    let Some(source) = source else {
                        return;
                    };
                    self.eviction = Some(serde_json::json!({"evicted_source":source,
                        "retained_before":self.retained_before,"retained_after":after}));
                }
                if matches!(self.action, Some(Action::Rebuild)) && !self.rebuild_edited {
                    if !smoke.direct_events.is_empty() || app.edit_selection.paths() != self.targets
                    {
                        return;
                    }
                    self.journey.as_mut().unwrap().model.adjust_exposure(0.0625);
                    apply_exposure(app, 0.0625);
                    self.update_journey_expectations();
                    self.rebuild_edited = true;
                }
                if matches!(self.action, Some(Action::SliderDrag)) && self.drag.is_none() {
                    // Opening option groups and scrolling are navigation setup. Begin
                    // the gesture once its real drawn geometry has stopped moving.
                    if let Some(control) = crate::automation::snapshot().and_then(|snapshot| {
                        snapshot.controls.into_iter().find(|control| {
                            control.pointer.as_deref() == Some(self.config.control_pointer.as_str())
                                && control.visible
                        })
                    }) {
                        let stable =
                            self.drag_layout
                                .as_ref()
                                .map_or(0, |(slider, readout, count)| {
                                    if *slider == control.slider && *readout == control.readout {
                                        count + 1
                                    } else {
                                        0
                                    }
                                });
                        self.drag_layout = Some((control.slider, control.readout, stable));
                        if stable < 2 {
                            self.request_next_frame(ctx);
                            return;
                        }
                    }
                    let offscreen = crate::automation::snapshot().is_some_and(|snapshot| {
                        snapshot.controls.iter().any(|control| {
                            control.pointer.as_deref() == Some(self.config.control_pointer.as_str())
                                && !control.visible
                        })
                    });
                    // Opening option groups and scrolling take more frames on a slower
                    // or busier host, so wait for the control by time, not frame count.
                    if offscreen
                        && self
                            .drag_reveal_since
                            .get_or_insert_with(Instant::now)
                            .elapsed()
                            < SLIDER_REVEAL_TIMEOUT
                    {
                        self.request_next_frame(ctx);
                        return;
                    }
                    crate::automation::reveal(None);
                    match super::slider::Drag::start(
                        app,
                        &self.config.control_pointer,
                        self.config.drag_steps,
                        self.config.drag_fraction,
                        self.config.mixed_values,
                        self.config.drag_pattern,
                        if self.drags.len() % 2 == 1 {
                            super::slider::Direction::Backward
                        } else {
                            super::slider::Direction::Forward
                        },
                        &mut smoke.direct_events,
                    ) {
                        Ok(drag) => {
                            if self.session.is_some() {
                                // Give egui a complete hover frame at the new control before
                                // pressing, after the preceding case's pointer position.
                                prepend_session_hover(&mut smoke.direct_events);
                            }
                            self.drag = Some(drag);
                        }
                        Err(error) => {
                            self.failed = Some(error);
                            self.finish(app, smoke);
                        }
                    }
                    self.request_next_frame(ctx);
                    return;
                }
                if let Some(drag) = self.drag.as_mut() {
                    drag.observe(app);
                }
                if self.rapid_left > 0 {
                    for _ in 0..self.rapid_left.min(2) {
                        self.edit(app, 0.01);
                        self.rapid_left -= 1;
                    }
                    return;
                }
                if !smoke.direct_events.is_empty() {
                    return;
                }
                if matches!(self.action, Some(Action::SliderDrag)) && !self.drag_checked {
                    self.drag_checked = true;
                    if let Err(error) = self.drag.as_mut().expect("slider gesture started").check()
                    {
                        self.failed = Some(error);
                        self.finish(app, smoke);
                        return;
                    }
                    for path in &self.targets {
                        self.expected
                            .insert(path.clone(), self.settings(app, path).clone());
                    }
                }
                let targets_applied = app.edit_selection.paths() == self.targets;
                if !targets_applied {
                    return;
                }
                for path in &self.targets {
                    if !self.expected.contains_key(path) {
                        if let Some(settings) = app.multi_edit.settings(path) {
                            self.expected.insert(path.clone(), settings.clone());
                        }
                    }
                }
                for path in &self.targets {
                    if let Some(frame) = self
                        .frame(app, path)
                        .filter(|frame| self.matches(app, path, frame))
                    {
                        if !self.observed.contains_key(path) {
                            self.marker("current",serde_json::json!({"source":path,"task":frame.diagnostic_task.id,"revision":frame.diagnostic_task.revision,"photo":frame.diagnostic_identity(false).map(|identity|identity.context.photo),"presentation_revision":frame.request.id,"scale_divisor":frame.artifact.settings.parameters.working_scale.divisor(),"expected_scale_divisor":app.working_scale_for(path, self.expected_frame_quality()).map(|scale|scale.divisor())}));
                            self.observed.insert(path.clone(), frame.diagnostic_task.id);
                        }
                    }
                }
                if !self.ready(app) {
                    self.ready_time = None;
                    return;
                }
                if let Some(model) = self.exposure_model() {
                    let observed: Vec<_> = self
                        .paths
                        .iter()
                        .map(|path| self.settings(app, path).exposure)
                        .collect();
                    if let Err(error) = model.check_exposures(&observed) {
                        self.failed = Some(error);
                        self.finish(app, smoke);
                        return;
                    }
                }
                // Permit the completed image to reach native command encoding
                // before declaring the step settled. This is not screen scanout.
                let input_time = ctx.input(|input| input.time);
                if self.ready_time.is_none() {
                    self.ready_time = Some(input_time);
                    self.request_next_frame(ctx);
                    return;
                }
                if self.ready_time == Some(input_time) {
                    self.request_next_frame(ctx);
                    return;
                }
                if matches!(self.action, Some(Action::SliderDrag)) {
                    if let Err(error) = self.drag.as_mut().expect("slider gesture started").check()
                    {
                        self.failed = Some(error);
                        self.finish(app, smoke);
                        return;
                    }
                }
                let progress = app.worker.progress.snapshot();
                assert!(
                    progress.is_none_or(|progress| !progress.running()),
                    "scenario progress did not settle with desired renders"
                );
                if matches!(self.action, Some(Action::Switch(_))) {
                    for path in &self.targets {
                        let cached = self.cached[path]
                            .upgrade()
                            .expect("cached selection discarded its image");
                        assert!(
                            Arc::ptr_eq(&cached, &self.frame(app, path).unwrap().texture),
                            "unchanged selection replaced cached pixels"
                        );
                    }
                }
                self.marker(
                    "settled",
                    serde_json::json!({"worker_busy":false,"progress_running":false}),
                );
                let photos = self.targets.iter().map(|path| {
                    let frame = self.frame(app, path).unwrap();
                    let display_size_points = app.viewports.view(Some(path)).image_rectangles()
                        .map(|(_, image)| [image.width(), image.height()]);
                    let native_extent = frame.native_display_extent();
                    let pixels_per_point = ctx.pixels_per_point();
                    let display_density = display_size_points.map(|size| {
                        (size[0] / native_extent[0].max(1) as f32)
                            .max(size[1] / native_extent[1].max(1) as f32) * pixels_per_point
                    });
                    serde_json::json!({"source":path,"family":frame.artifact.metadata.record.family,
                        "processing_quality":frame.processing_quality(),
                        "requested_processing_quality":app.preferences.value.processing_quality,
                        "display_density":display_density,"display_size_points":display_size_points,
                        "native_extent":native_extent,"pixels_per_point":pixels_per_point,
                        "task":frame.diagnostic_task.id,"revision":frame.diagnostic_task.revision,
                        "presentation_revision":frame.request.id,"scale_divisor":frame.artifact.settings.parameters.working_scale.divisor(),
                        "worker_elapsed_ms":frame.milliseconds,
                        "settings":self.settings(app,path)})
                }).collect::<Vec<_>>();
                // The worker publishes memory from the trim after a delivery, so this reading can be one trim early.
                self.results.push(serde_json::json!({"step":self.step,"action":self.action.unwrap().name(),"coverage":self.action.unwrap().coverage(),"baseline_elapsed_ms":if self.config.mode==Mode::Off && !matches!(self.action,Some(Action::CacheWorkflow | Action::Smoothness | Action::Pan)) {Some(self.began.elapsed().as_secs_f64()*1000.)}else{None},"photos":photos,"retained":app.worker.memory_status().resources}));
                if matches!(self.action, Some(Action::PrepareGrid)) {
                    self.results.last_mut().unwrap()["exposure_delta"] = 0.125.into();
                }
                self.results.last_mut().unwrap()["geometry"] = self.geometry.clone();
                if matches!(self.action, Some(Action::SliderDrag)) {
                    self.results.last_mut().unwrap()["evidence"] =
                        drag_evidence_name(self.drags.len()).into();
                    self.drags.extend(self.drag.take());
                    self.drag_checked = false;
                    self.drag_layout = None;
                    self.drag_reveal_since = None;
                }
                if self.config.name == Case::BackgroundEdit {
                    let batch = app.import.smoke_batch_progress();
                    self.results.last_mut().unwrap()["background"] = serde_json::json!({
                        "running":batch.running,"completed":batch.completed,"total":batch.total,
                        "decisions_saved":batch.decisions_saved,"errors":batch.errors});
                }
                if matches!(
                    self.action,
                    Some(Action::Initial | Action::SelectionJourney)
                ) || (matches!(self.action, Some(Action::PrepareGrid))
                    && self.config.name == Case::CachedSwitch)
                {
                    for path in &self.paths {
                        self.cached.insert(
                            path.clone(),
                            Arc::downgrade(&self.frame(app, path).unwrap().texture),
                        );
                    }
                }
                self.next(app, ctx, smoke);
            }
            Phase::Saving => {
                if self.session.is_some()
                    && self.failed.is_none()
                    && self.began.elapsed() > Duration::from_secs(self.config.timeout_seconds)
                {
                    self.failed = Some("scenario image capture did not finish".into());
                }
                if self.failed.is_some()
                    && (self.config.name == Case::SliderDrag
                        || self.config.name.manual_exposure_journey())
                    && !self.screenshot_finished
                {
                    if self.failure_screenshot.is_none() {
                        self.failure_screenshot = Some(Instant::now());
                        smoke.request_screenshot(ctx, "slider-failure");
                        return;
                    }
                    let screenshot = smoke.screenshot("slider-failure");
                    if let Some(image) = screenshot {
                        std::fs::create_dir_all(&smoke.directory).unwrap();
                        let bytes: Vec<_> = image
                            .pixels
                            .iter()
                            .flat_map(|pixel| pixel.to_array())
                            .collect();
                        let _ = image::save_buffer(
                            smoke.directory.join("slider-failure.png"),
                            &bytes,
                            image.width() as u32,
                            image.height() as u32,
                            image::ColorType::Rgba8,
                        );
                        self.screenshot_finished = true;
                    } else if self
                        .failure_screenshot
                        .is_some_and(|began| began.elapsed() > Duration::from_secs(3))
                    {
                        self.screenshot_finished = true;
                    } else {
                        return;
                    }
                }
                if self.config.save_on_exit
                    || self.config.mode == Mode::Off
                    || app.diagnostics.last_saved().is_some()
                    || app.diagnostics.error().is_some()
                    || (!app.diagnostics.active()
                        && !app.diagnostics.starting()
                        && !app.diagnostics.saving()
                        && self.failed.is_some())
                {
                    if self.config.capture_images && self.failed.is_none() {
                        match self.capture_images(app, &smoke.directory) {
                            Ok(false) => return,
                            Ok(true) => {}
                            Err(error) => {
                                self.failed = Some(error);
                                return;
                            }
                        }
                    }
                    let captures: Vec<_> = self
                        .image_captures
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .filter(|capture| capture.finished)
                        .map(|capture| capture.evidence.clone())
                        .collect();
                    let mut result = serde_json::json!({
                        "schema_version":1,
                        "input_kind":if self.config.mode == Mode::Off { "baseline" } else { "native-perfetto-scenario" },
                        "scenario":self.manifest["scenario"],
                        "hardware":app.diagnostic_hardware(),
                        "disk_cache":app.preferences.value.disk_cache,
                        "memory_cache_bytes":app.preferences.value.memory_cache_bytes,
                        "passed":self.failed.is_none(),
                        "failure":self.failed,
                        "pending":self.failed.as_ref().map(|_|serde_json::json!({
                            "application":app.diagnostic_state(),
                            "action":self.action.map(Action::name),
                            "targets":self.targets.iter().map(|path|serde_json::json!({
                                "source":path,"expected_final":self.expected.get(path),
                                "editor_requested":app.multi_edit.settings(path),
                                "sidecar_requested":app.sidecars.requested_settings(path),
                                "frame":self.frame(app,path).map(|frame|serde_json::json!({
                                    "task":frame.diagnostic_task.id,"revision":frame.diagnostic_task.revision,
                                    "presentation_revision":frame.request.id,"requested":frame.request.settings.recipe,
                                    "scale_divisor":frame.artifact.settings.parameters.working_scale.divisor(),
                                    "current_view":app.shows_current_view(frame),
                                    "matches_expected_final":self.matches(app,path,frame),
                                })),
                            })).collect::<Vec<_>>(),
                        })),
                        "steps":self.results,
                        "image_captures":captures,
                        "geometry":self.geometry,
                        "ui_samples":self.ui_samples,
                        "paint_stages":self.paint_stages,
                        "journey":self.journey.as_ref().map(|journey|journey.evidence()),
                        "transitions":self.transitions.as_ref().map(|journey|journey.evidence()),
                        "choices":self.choices.as_ref().map(|journey|journey.evidence()),
                        "source_loading":self.source_loading.as_ref().map(|journey|journey.evidence()),
                        "browser_journey":self.browser_journey.as_ref().map(|journey|journey.evidence()),
                        "collection_journey":self.collection_journey.as_ref().map(|journey|journey.evidence()),
                        "cache_workflow":self.cache_workflow.as_ref().map(|journey|journey.evidence()),
                        "smoothness":self.smoothness.as_ref().map(|journey|journey.evidence()),
                        "pan":self.pan.as_ref().map(|journey|journey.evidence()),
                        "lifecycle":self.lifecycle.as_ref().map(|journey| {
                            let mut evidence = journey.evidence();
                            evidence["expected"] = serde_json::json!({"exposures":self.paths.iter()
                                .map(|path|self.expected[path].exposure).collect::<Vec<_>>()});
                            evidence
                        }),
                        "background":self.background_edit.as_ref().map(|background|background.evidence()),
                        "shutdown_pending":self.shutdown_pending,
                        "eviction":self.eviction,
                        "numerical_equality":"app image captures require separate fresh-render comparison",
                        "coverage":"egui input dispatch and declared direct application commands; physical input and screen presentation not measured",
                    });
                    if let Some(session) = &self.session {
                        result["session"] = serde_json::json!({
                            "id": session.id, "case_id": session.case_id,
                            "index": session.index, "count": session.count,
                            "pid": std::process::id(),
                        });
                    }
                    std::fs::create_dir_all(&smoke.directory).unwrap();
                    for (index, drag) in self.drags.iter().chain(&self.drag).enumerate() {
                        std::fs::write(
                            smoke.directory.join(drag_evidence_name(index)),
                            serde_json::to_vec_pretty(drag).unwrap(),
                        )
                        .unwrap();
                    }
                    if self.config.name == Case::SliderDrag
                        && self.drag.is_none()
                        && self.failed.is_some()
                    {
                        std::fs::write(
                            smoke.directory.join("slider-observation.json"),
                            serde_json::to_vec_pretty(&crate::automation::snapshot()).unwrap(),
                        )
                        .unwrap();
                    }
                    std::fs::write(
                        smoke.directory.join("scenario-result.json"),
                        serde_json::to_vec_pretty(&result).unwrap(),
                    )
                    .unwrap();
                    if self.failed.is_none() {
                        if let Some(mut next) = self.remaining.pop_front() {
                            next.remaining = std::mem::take(&mut self.remaining);
                            next.began = Instant::now();
                            smoke.direct_events.clear();
                            smoke.pointer_motion = None;
                            // The prior gesture is released, but egui retains its last
                            // pointer position and hover state across cases.
                            smoke
                                .direct_events
                                .push_back(vec![egui::Event::PointerGone]);
                            ctx.stop_dragging();
                            crate::automation::reveal(None);
                            ctx.data_mut(|data| data.clear());
                            *self = next;
                            self.request_next_frame(ctx);
                            return;
                        }
                    }
                    self.phase = Phase::Done;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Phase::Done => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }
    fn settings<'a>(&self, app: &'a App, path: &Path) -> &'a Recipe {
        app.multi_edit
            .settings(path)
            .expect("scenario photos have loaded settings")
    }

    fn observe_ui(
        &mut self,
        app: &App,
        ctx: &egui::Context,
        smoke: &Smoke,
        previous_cpu_ms: Option<f64>,
    ) {
        let Some(started) = self.ui_started else {
            return;
        };
        let window = ctx.viewport_rect().size();
        let viewport = crate::photo_tools::viewport_rect(ctx)
            .map(|rect| rect.size())
            .unwrap_or_default();
        self.geometry = serde_json::json!({"window_points":[window.x,window.y],
            "viewport_points":[viewport.x,viewport.y],"pixels_per_point":ctx.pixels_per_point()});
        let mut sample = serde_json::json!({"elapsed_ms":started.elapsed().as_secs_f64()*1000.,
            "pass":ctx.cumulative_pass_nr(),
            "previous_cpu_ms":previous_cpu_ms,
            "action":self.action.map_or("initial-selection",Action::name),"worker_busy":app.view_busy()});
        if self.session.is_some() && matches!(self.action, Some(Action::SliderDrag)) {
            let (position, down) = ctx.input(|input| {
                (
                    input.pointer.latest_pos().map(|pos| [pos.x, pos.y]),
                    input.pointer.primary_down(),
                )
            });
            let (dragged, hovered) = ctx.interaction_snapshot(|interaction| {
                (
                    interaction.dragged.map(|id| id.short_debug_format()),
                    interaction
                        .hovered
                        .iter()
                        .map(|id| id.short_debug_format())
                        .collect::<Vec<_>>(),
                )
            });
            sample["pointer"] = serde_json::json!({"position":position,"down":down,
                "dragged_widget":dragged,"hovered_widgets":hovered});
        }
        if self.config.name == Case::BackgroundEdit {
            let progress = app.import.smoke_batch_progress();
            sample["background_running"] = (progress.running && progress.decisions_saved).into();
        }
        if let Some(background) = &mut self.background_edit {
            background.observe_delivery(app, &self.paths);
        }
        self.ui_samples.push(sample);
        if let Some(observations) = &smoke.paint_observations {
            record_paint_timings(
                &mut self.paint_stages,
                started,
                observations.drain_paint_timings(),
            );
        }
    }

    fn exposure_model(&self) -> Option<&super::journey::ExposureJourney> {
        self.journey
            .as_ref()
            .map(|journey| &journey.model)
            .or_else(|| self.source_loading.as_ref().map(|journey| &journey.model))
            .or_else(|| self.transitions.as_ref().map(|journey| &journey.model))
            .or_else(|| self.cache_workflow.as_ref().map(|journey| &journey.model))
            .or_else(|| self.browser_journey.as_ref().map(|journey| &journey.model))
            .or_else(|| {
                self.background_edit
                    .as_ref()
                    .map(|background| &background.model)
            })
    }

    fn update_journey_expectations(&mut self) {
        let model = self
            .journey
            .as_ref()
            .map(|journey| &journey.model)
            .or_else(|| self.source_loading.as_ref().map(|journey| &journey.model))
            .or_else(|| self.transitions.as_ref().map(|journey| &journey.model))
            .or_else(|| self.cache_workflow.as_ref().map(|journey| &journey.model))
            .or_else(|| self.browser_journey.as_ref().map(|journey| &journey.model))
            .or_else(|| {
                self.background_edit
                    .as_ref()
                    .map(|background| &background.model)
            });
        if let Some((index, crop, rotation)) = self
            .transitions
            .as_ref()
            .and_then(|journey| journey.composition)
        {
            if let Some(settings) = self.expected.get_mut(&self.paths[index]) {
                settings.crop = crop;
                settings.rotation = rotation;
            }
        }
        if let Some(model) = model {
            for (path, exposure) in self.paths.iter().zip(model.exposures()) {
                if let Some(settings) = self.expected.get_mut(path) {
                    settings.exposure = *exposure;
                    settings.exposure_auto = false;
                }
            }
        }
    }

    fn snapshot_images(&mut self, app: &App) -> Result<(), String> {
        for path in &self.targets {
            let frame = self
                .frame(app, path)
                .ok_or("missing settled frame for capture")?;
            let Some(image) = frame.artifact.content.shown() else {
                return Err("settled frame does not contain an image".into());
            };
            let description = image.description();
            let view = image.view();
            let evidence = serde_json::json!({
                    "source":path,"task":frame.diagnostic_task.id,
                    "revision":frame.diagnostic_task.revision,
                    "settings":foveonic::profile::RenderSettingsSnapshot::from(image.settings()),
                    "extent":description.extent,"layout":format!("{:?}",description.layout),
                    "space":format!("{:?}",description.space),"linear_white":description.linear_white,
                    "view_baked":description.view_baked,"view_extent":view.extent,
                    "view_crop":view.crop,"view_rotation":view.rotation,
                    "endianness":if cfg!(target_endian="little") {"little"} else {"big"},
            });
            self.final_images
                .push((evidence, frame.artifact.content.clone()));
        }
        Ok(())
    }

    fn capture_images(&mut self, app: &App, directory: &Path) -> Result<bool, String> {
        if self.image_captures.is_none() {
            let mut captures = Vec::new();
            for (index, (mut evidence, image)) in std::mem::take(&mut self.final_images)
                .into_iter()
                .enumerate()
            {
                let destination = directory.join(format!("image-{index:02}.f32"));
                evidence["file"] = serde_json::json!(destination);
                captures.push(ImageCapture {
                    evidence,
                    result: app.worker.capture_image(image, destination),
                    finished: false,
                });
            }
            self.image_captures = Some(captures);
        }
        let captures = self.image_captures.as_mut().unwrap();
        for capture in captures.iter_mut().filter(|capture| !capture.finished) {
            match capture.result.try_recv() {
                Ok(Ok(())) => capture.finished = true,
                Ok(Err(error)) => return Err(format!("image capture failed: {error}")),
                Err(crate::channels::TryRecvError::Disconnected) => {
                    return Err("image capture worker stopped".into());
                }
                Err(crate::channels::TryRecvError::Empty) => {}
            }
        }
        Ok(captures.iter().all(|capture| capture.finished))
    }
    fn frame<'a>(
        &self,
        app: &'a App,
        path: &PathBuf,
    ) -> Option<&'a crate::rendering::worker::RenderResult> {
        if matches!(self.action, Some(Action::TransitionJourney)) {
            return super::transitions::TransitionJourney::smart_feedback(app, path, false);
        }
        app.active_image()
            .filter(|frame| frame.request.path == *path)
            .or_else(|| app.photo_layers(path)[0])
    }
    fn expected_frame_quality(&self) -> ProcessingQuality {
        // The transition sequence ends with Restore in Speed. Setup still uses
        // the configured quality, independently of that terminal expectation.
        if matches!(self.action, Some(Action::TransitionJourney)) {
            ProcessingQuality::Speed
        } else {
            self.config.quality
        }
    }
    fn matches(
        &self,
        app: &App,
        path: &PathBuf,
        frame: &crate::rendering::worker::RenderResult,
    ) -> bool {
        // An image already current for the view counts, as the planner reuses it.
        frame.request.rendition == crate::editor::Rendition::Current
            && (matches!(self.action, Some(Action::CacheWorkflow)) || app.shows_current_view(frame))
            && (matches!(self.action, Some(Action::CacheWorkflow))
                || frame.processing_quality() == self.expected_frame_quality()
                    && frame.artifact.settings.parameters.working_scale.divisor()
                        <= app
                            .preview_scale_for(path, self.expected_frame_quality())
                            .map_or(0, |scale| scale.divisor()))
            && app.preferences.value.renders_edits(
                &frame.request.settings,
                self.expected
                    .get(path)
                    .unwrap_or_else(|| self.settings(app, path)),
            )
    }
    fn ready(&self, app: &App) -> bool {
        !app.view_busy()
            // Coordinator idleness can become visible before the UI settles progress.
            && app.worker.progress.snapshot().is_none_or(|progress| !progress.running())
            && app.selection_loaded()
            && app.multi_edit.defaults_prepared()
            && self.targets.iter().all(|path| {
                self.frame(app, path)
                    .is_some_and(|frame| self.matches(app, path, frame))
            })
    }
    fn edit(&mut self, app: &mut App, delta: f64) {
        let changed = app.edit_selection.paths().to_vec();
        if let Some(journey) = &mut self.journey {
            journey.model.adjust_exposure(delta as f32);
        }
        if let Some(journey) = &mut self.source_loading {
            journey.model.adjust_exposure(delta as f32);
        }
        if self.config.name == Case::WarmEdit
            && matches!(self.action, Some(Action::Edit(_)))
            && self.config.edit_kind != "exposure"
        {
            apply_edit_kind(app, &self.config.edit_kind, delta);
        } else {
            apply_exposure(app, delta);
        }
        if self.journey.is_some() || self.source_loading.is_some() {
            self.update_journey_expectations();
        } else {
            for path in changed {
                self.expected
                    .insert(path.clone(), self.settings(app, &path).clone());
            }
        }
    }
    /// Reused slider sessions without a disk cache clear and select every target
    /// on the frame the folder listing lands, before any render submits. Waiting
    /// for the default single-photo render would only compute an image that gets
    /// dropped. Disk-cached sessions still wait because PrimingDisk opens every
    /// photo to write its disk cache entry after the folder render.
    fn awaits_folder_render(&self) -> bool {
        self.session.is_none() || self.config.disk_cache_bytes > 0
    }
    fn begin_actions(&mut self, app: &mut App, ctx: &egui::Context, smoke: &mut Smoke) {
        smoke.multi_paths = self.paths.clone();
        self.targets = self.paths.clone();
        self.actions.push_back(Action::Initial);
        // Traced warm-reuse checks prime the settled demand grid.
        // Off retains its natural first-edit workload for matched latency.
        if self.config.mode != Mode::Off
            && matches!(
                self.config.name,
                Case::WarmEdit | Case::CachedSwitch | Case::RapidSupersession | Case::SourceLoading
            )
        {
            self.actions.push_back(Action::PrepareGrid);
        }
        match self.config.name {
            Case::Initial | Case::WarmDisk => {}
            Case::WarmEdit => self.actions.extend(
                (0..self.config.repeats)
                    .map(|index| Action::Edit(if index % 2 == 0 { 0.25 } else { -0.25 })),
            ),
            Case::CachedSwitch => self.actions.extend([
                Action::Switch(0),
                Action::Switch(1),
                Action::Switch(0),
                Action::Readd,
                Action::Remove,
                Action::Readd,
            ]),
            Case::RapidSupersession => self.actions.push_back(Action::Rapid),
            Case::MemoryPressure => {
                self.actions.push_back(Action::Pressure);
                self.actions
                    .extend((0..self.config.repeats).map(|_| Action::Edit(0.01)));
            }
            Case::SliderDrag => self
                .actions
                .extend((0..self.config.repeats).map(|_| Action::SliderDrag)),
            Case::SelectionJourney => self.actions.extend([
                Action::PrepareGrid,
                Action::SelectionJourney,
                Action::Switch(0),
                Action::Switch(self.paths.len() - 1),
                Action::Restore,
            ]),
            Case::SelectionPressure => self.actions.extend([
                Action::PrepareGrid,
                Action::SelectionJourney,
                Action::Switch(0),
                Action::Evict,
                Action::Rebuild,
                Action::Restore,
            ]),
            Case::TransitionJourney => self.actions.push_back(Action::TransitionJourney),
            Case::ChoiceJourney => self.actions.push_back(Action::ChoiceJourney),
            Case::SourceLoading => self.actions.push_back(Action::SourceLoading),
            Case::LifecycleJourney => self.actions.push_back(Action::LifecycleJourney),
            Case::BrowserJourney => self.actions.push_back(Action::BrowserJourney),
            Case::CollectionJourney => self.actions.push_back(Action::CollectionJourney),
            Case::CacheWorkflow => self.actions.push_back(Action::CacheWorkflow),
            Case::Smoothness => self.actions.push_back(Action::Smoothness),
            Case::ZoomPan | Case::LoupePan => self.actions.push_back(Action::Pan),
            Case::BackgroundEdit => self
                .actions
                .extend([Action::BackgroundEdit, Action::BackgroundWait]),
        }
        if self.config.mode == Mode::Off {
            self.next(app, ctx, smoke);
        } else {
            app.diagnostics
                .start(self.config.mode, self.manifest.clone())
                .expect("cannot start scenario capture");
            app.diagnostics.set_start_state(app.diagnostic_state());
            self.phase = Phase::Starting;
        }
    }
    fn next(&mut self, app: &mut App, ctx: &egui::Context, smoke: &mut Smoke) {
        let Some(action) = self.actions.pop_front() else {
            if self.config.exit_with_pending && self.failed.is_none() {
                if let Err(error) = self.queue_shutdown_edit(app) {
                    self.failed = Some(error);
                }
                self.finish(app, smoke);
                self.tick(app, ctx, smoke, None);
                return;
            }
            self.finish(app, smoke);
            self.request_next_frame(ctx);
            return;
        };
        self.action = Some(action);
        self.step += 1;
        self.observed.clear();
        self.ready_time = None;
        self.began = Instant::now();
        if self.ui_started.is_none() {
            let started = Instant::now();
            self.ui_started = Some(started);
            if let Some(observations) = &smoke.paint_observations {
                observations.start_paint_recording();
            }
            if let Some(driver) = &mut self.smoothness {
                driver.set_origin(started);
            }
        }
        self.observe_ui(app, ctx, smoke, None);
        match action {
            Action::Initial => self.targets = self.paths.clone(),
            Action::SourceLoading => self.targets = self.paths[1..2].to_vec(),
            Action::Switch(index) => self.targets = vec![self.paths[index].clone()],
            Action::Remove => self.targets = vec![self.paths[0].clone()],
            Action::Readd => self.targets = self.paths[..2].to_vec(),
            Action::Restore => self.targets = self.paths.clone(),
            Action::Rebuild => {
                let source: PathBuf = serde_json::from_value(
                    self.eviction.as_ref().unwrap()["evicted_source"].clone(),
                )
                .unwrap();
                self.targets = vec![source];
            }
            _ => {}
        }
        if let Some(journey) = &mut self.journey {
            if !matches!(action, Action::SelectionJourney) {
                journey.model.select(
                    self.targets
                        .iter()
                        .map(|path| {
                            self.paths
                                .iter()
                                .position(|candidate| candidate == path)
                                .unwrap()
                        })
                        .collect(),
                );
            }
        }
        let mut expectation = serde_json::json!({});
        let may_rebuild = matches!(action, Action::Rebuild | Action::TransitionJourney)
            || (self.config.name == Case::SelectionPressure && matches!(action, Action::Restore))
            || matches!(
                action,
                Action::BackgroundEdit
                    | Action::BackgroundWait
                    | Action::TransitionJourney
                    | Action::LifecycleJourney
                    | Action::BrowserJourney
                    | Action::CollectionJourney
                    | Action::ChoiceJourney
                    | Action::CacheWorkflow
                    | Action::Smoothness
                    | Action::Pan
            );
        let target_reuse = self.config.name.selection_journey()
            && (matches!(action, Action::Switch(_))
                || (matches!(action, Action::Restore) && !may_rebuild));
        if !matches!(action, Action::Initial | Action::PrepareGrid)
            && !may_rebuild
            && !target_reuse
            && self.config.name != Case::MemoryPressure
        {
            expectation["expect_original_reads"] = 0.into();
        }
        if matches!(action, Action::Initial) && self.config.name != Case::Initial {
            // The photographic layout can resolve to a finer grid after its first
            // image. Setup acquisition counts are diagnostic, not minimal-I/O claims.
            expectation["initial_acquisition_counts"] = "diagnostic".into();
        }
        if matches!(action, Action::PrepareGrid) {
            expectation["exposure_delta"] = 0.125.into();
        }
        if matches!(action, Action::SourceLoading) {
            // A deliberately reacquires native input. B's edit must complete
            // before that held read is released.
            expectation["expect_original_reads"] = 1.into();
        }
        if matches!(action, Action::Switch(_)) {
            if !target_reuse {
                expectation["expect_photographic_dispatches"] = 0.into();
            }
            expectation["expected_work"] = "reuse".into();
        }
        if matches!(action, Action::Restore) && !may_rebuild {
            expectation["expected_work"] = "reuse".into();
        }
        if matches!(action, Action::Rebuild) {
            expectation
                .as_object_mut()
                .unwrap()
                .extend(self.eviction.as_ref().unwrap().as_object().unwrap().clone());
            expectation["expected_work"] = "rebuild".into();
        }
        self.marker("begin", expectation);
        match action {
            Action::Initial => {
                // Start cold: no work and no images to reuse.
                app.worker.clear_all();
                app.view_images.clear_images();
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::SelectAll,
                    egui::Modifiers::COMMAND,
                )]);
                if self.paths.len() == 1 {
                    app.submit_photos();
                }
                self.request_next_frame(ctx);
            }
            Action::Edit(delta) => {
                self.edit(app, delta);
            }
            Action::PrepareGrid => {
                self.edit(app, 0.125);
            }
            Action::Switch(index) => self.click(app, ctx, smoke, index, egui::Modifiers::NONE),
            Action::Remove => {
                self.edit(app, 0.125);
                self.click(app, ctx, smoke, 1, egui::Modifiers::ALT);
            }
            Action::Readd => self.click(app, ctx, smoke, 1, egui::Modifiers::ALT),
            Action::Rapid => {
                self.rapid_left = self.config.rapid_edits;
            }
            Action::Pressure => {
                app.preferences.value.memory_cache_bytes = Some(self.config.pressure_bytes);
            }
            Action::SliderDrag => {
                // Folder loading can still show the previous selection, which closes Advanced.
                let pointer = &self.config.control_pointer;
                if let Some(index) = pointer
                    .strip_prefix("/photographic/color_editor/bands/")
                    .and_then(|rest| rest.split('/').next())
                    .and_then(|index| index.parse().ok())
                {
                    crate::editor::direct_color::select(ctx, index);
                } else if pointer.starts_with("/photographic/color_editor/master/") {
                    crate::editor::direct_color::select(ctx, 8);
                } else if let Some(index) = pointer
                    .strip_prefix("/photographic/color_editor/advanced/")
                    .and_then(|rest| rest.split('/').next())
                    .and_then(|index| index.parse().ok())
                {
                    crate::editor::advanced_color::select(ctx, index);
                }
                crate::automation::reveal(Some(&self.config.control_pointer));
                self.request_next_frame(ctx);
            }
            Action::SelectionJourney
            | Action::TransitionJourney
            | Action::ChoiceJourney
            | Action::CacheWorkflow
            | Action::Smoothness
            | Action::Pan => {}
            Action::Restore => {
                let (first, last) = app.smoke_visual_range(&self.paths);
                self.click(app, ctx, smoke, first, egui::Modifiers::NONE);
                self.click(app, ctx, smoke, last, egui::Modifiers::SHIFT);
            }
            Action::Evict => {
                self.retained_before = app
                    .worker
                    .memory_status()
                    .reduced_sources
                    .into_iter()
                    .map(|(path, _)| path)
                    .collect();
                app.preferences.value.memory_cache_bytes = Some(self.config.pressure_bytes);
            }
            Action::Rebuild => {
                let index = self
                    .paths
                    .iter()
                    .position(|path| path == &self.targets[0])
                    .unwrap();
                self.click(app, ctx, smoke, index, egui::Modifiers::NONE);
            }
            Action::BackgroundEdit
            | Action::BackgroundWait
            | Action::LifecycleJourney
            | Action::BrowserJourney
            | Action::CollectionJourney => {}
            Action::SourceLoading => {}
        }
        self.phase = Phase::Running;
    }
    fn click(
        &self,
        app: &App,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        index: usize,
        modifiers: egui::Modifiers,
    ) {
        app.smoke_multi_click(ctx, smoke, index, modifiers);
    }
    fn queue_shutdown_edit(&mut self, app: &mut App) -> Result<(), String> {
        if app.browser.import_mode || app.edit_selection.paths() != self.paths {
            return Err("shutdown edit requires the complete Browse selection".into());
        }
        let mut photos = Vec::new();
        for (path, initial) in self.paths.iter().zip(&self.shutdown_exposures) {
            let settings = self.settings(app, path);
            if settings.exposure_auto || settings.exposure != *initial {
                return Err(format!(
                    "shutdown starting exposure differs for {}",
                    path.display()
                ));
            }
            let frame = self
                .frame(app, path)
                .ok_or("shutdown requires an existing frame")?;
            photos.push(serde_json::json!({"source":path,"initial_exposure":initial,
                "expected_exposure":*initial + 0.25_f32,"old_presented_revision":frame.request.id,
                "old_task_revision":frame.diagnostic_task.revision}));
        }
        let before = app.view_images.last_request_id();
        apply_exposure(app, 0.25);
        let after = app.view_images.last_request_id();
        if after <= before {
            return Err("shutdown edit did not advance the requested revision".into());
        }
        for (path, initial) in self.paths.iter().zip(&self.shutdown_exposures) {
            if self.settings(app, path).exposure != *initial + 0.25_f32 {
                return Err(format!(
                    "shutdown requested edit differs for {}",
                    path.display()
                ));
            }
        }
        let evidence = serde_json::json!({"delta":0.25,"requested_revision_before":before,
            "requested_revision_after":after,"photos":photos});
        crate::timing::scenario_step(
            "scenario.shutdown_pending",
            "direct-command",
            evidence.clone(),
        );
        self.shutdown_pending = Some(evidence);
        Ok(())
    }

    fn finish(&mut self, app: &mut App, smoke: &Smoke) {
        if let (Some(started), Some(observations)) = (self.ui_started, &smoke.paint_observations) {
            record_paint_timings(
                &mut self.paint_stages,
                started,
                observations.stop_paint_recording(),
            );
        }
        if self.config.capture_images && self.failed.is_none() {
            if let Err(error) = self.snapshot_images(app) {
                self.failed = Some(error);
            }
        }
        if let Some(journey) = &mut self.source_loading {
            journey.release();
        }
        if let Some(journey) = &mut self.transitions {
            journey.release();
        }
        if let Some(journey) = &mut self.journey {
            journey.release();
        }
        if let Some(error) = &self.failed {
            self.marker(
                "failed",
                serde_json::json!({"error":error,
                "expected_selection":self.targets,"actual_selection":app.edit_selection.paths(),
                "worker_busy":app.view_busy()}),
            );
        }
        if !self.config.save_on_exit && self.config.mode != Mode::Off && app.diagnostics.active() {
            app.diagnostics.set_end_state(app.diagnostic_state());
            app.diagnostics
                .stop_to(self.config.capture_directory.clone())
                .expect("cannot save scenario capture");
        }
        if self.session.is_some() {
            self.began = Instant::now();
        }
        self.phase = Phase::Saving;
    }
}

fn prepend_session_hover(events: &mut VecDeque<Vec<egui::Event>>) {
    let start = events
        .front()
        .and_then(|events| {
            events.iter().find_map(|event| match event {
                egui::Event::PointerMoved(position) => Some(*position),
                _ => None,
            })
        })
        .expect("slider gesture must begin with a pointer position");
    events.push_front(vec![egui::Event::PointerMoved(start)]);
}

// Validate the entire queue before the first case can touch the application.
fn validate_session(
    session: &serde_json::Value,
) -> Result<(String, Vec<serde_json::Value>), String> {
    fn path(value: &serde_json::Value, name: &str) -> Result<PathBuf, String> {
        let path = PathBuf::from(value.as_str().ok_or_else(|| format!("missing {name}"))?);
        if !path.is_absolute()
            || path.components().any(|part| {
                matches!(
                    part,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )
            })
        {
            return Err(format!("{name} must be an absolute normalized path"));
        }
        Ok(path)
    }
    fn resolved(path: &Path) -> Result<PathBuf, String> {
        let mut ancestor = path;
        while !ancestor.exists() {
            ancestor = ancestor.parent().ok_or("cannot resolve owned directory")?;
        }
        let root = std::fs::canonicalize(ancestor).map_err(|error| error.to_string())?;
        Ok(root.join(
            path.strip_prefix(ancestor)
                .map_err(|error| error.to_string())?,
        ))
    }
    let id = session["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("missing session id")?
        .to_owned();
    if session["kind"] != "slider-correctness" {
        return Err("unsupported session kind".into());
    }
    let cases = session["cases"]
        .as_array()
        .filter(|cases| !cases.is_empty() && cases.len() <= 1024)
        .ok_or("session must contain 1 through 1024 cases")?;
    let mut ids = BTreeSet::new();
    let mut owned = Vec::<PathBuf>::new();
    let mut selections = Vec::new();
    let mut group = None;
    for case in cases {
        let case_id = case["case_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("missing case id")?;
        if !ids.insert(case_id.to_owned()) {
            return Err("duplicate case id".into());
        }
        let config: Config =
            serde_json::from_value(case["scenario"].clone()).map_err(|error| error.to_string())?;
        if config.name != Case::SliderDrag
            || config.mode != Mode::Off
            || !config.capture_images
            || config.folder_mode != FolderMode::Import
            || config.save_on_exit
            || config.exit_with_pending
        {
            return Err("session requires slider-drag, off, image capture and Import without shutdown saving".into());
        }
        let current_group = (
            case["scenario"]["quality"].clone(),
            config.light_theme,
            config.disk_cache_bytes,
            config.memory_cache_bytes,
        );
        if group
            .as_ref()
            .is_some_and(|expected| *expected != current_group)
        {
            return Err("session configuration differs".into());
        }
        group = Some(current_group);
        let directory = path(&case["scenario"]["directory"], "input directory")?;
        let capture = path(&case["scenario"]["capture_directory"], "capture directory")?;
        let evidence = path(&case["evidence_directory"], "evidence directory")?;
        if [
            "scenario-result.json",
            "slider-drag.json",
            "slider-observation.json",
            "slider-failure.png",
        ]
        .iter()
        .any(|name| evidence.join(name).exists())
            || (0..config.photo_count)
                .any(|index| evidence.join(format!("image-{index:02}.f32")).exists())
        {
            return Err("session evidence already exists".into());
        }
        for candidate in [&directory, &capture, &evidence] {
            let candidate = resolved(candidate)?;
            if owned
                .iter()
                .any(|other| candidate.starts_with(other) || other.starts_with(&candidate))
            {
                return Err("session directories overlap".into());
            }
            owned.push(candidate);
        }
        let inputs = case["inputs"].as_array().ok_or("missing inputs")?;
        if inputs.is_empty()
            || inputs.len() != config.photo_count
            || inputs.len() != config.sources.len()
        {
            return Err("input count differs".into());
        }
        let mut identities = Vec::new();
        let mut staged_paths = BTreeSet::new();
        for (input, source) in inputs.iter().zip(&config.sources) {
            let staged = path(&input["staged_source"], "staged source")?;
            if staged != *source
                || staged.parent() != Some(directory.as_path())
                || !staged_paths.insert(staged.clone())
            {
                return Err("staged source does not belong to input directory".into());
            }
            let original = input["source"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("missing source identity")?;
            let hash = input["sha256"]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("invalid source hash")?;
            let length = input["length"]
                .as_u64()
                .filter(|length| *length > 0)
                .ok_or("missing source length")?;
            if !input["settings"].is_object() {
                return Err("missing input recipe".into());
            }
            identities.push((original.to_owned(), hash.to_owned(), length));
        }
        selections.push(identities);
    }
    let fixture = selections.iter().max_by_key(|row| row.len()).unwrap();
    if selections
        .iter()
        .any(|row| row != fixture && row.as_slice() != &fixture[..1])
    {
        return Err("session fixture identities or order differ".into());
    }
    Ok((id, cases.clone()))
}

fn enable_automation_for(case: Option<Case>) {
    if case.is_some_and(Case::observes_controls) {
        crate::automation::enable();
    }
}

impl App {
    /// Observe controls on the UI thread: scenarios that declare it, and
    /// direct steps, which press panel controls at their recorded positions.
    pub(crate) fn enable_smoke_automation(&self) {
        match self.smoke.as_ref().map(|smoke| smoke.scenario.as_ref()) {
            Some(None) => crate::automation::enable(),
            scenario => {
                enable_automation_for(scenario.flatten().map(|scenario| scenario.config.name))
            }
        }
    }
}

pub(super) const EXPOSURE_RANGE: [f64; 2] = [-4., 4.];

pub(super) fn apply_exposure(app: &mut App, delta: f64) {
    apply_edits(
        app,
        &[number_edit(
            "/exposure",
            NumberChange::Relative(delta),
            EXPOSURE_RANGE,
        )],
    );
}

fn apply_edit_kind(app: &mut App, kind: &str, delta: f64) {
    use foveonic::render::{Noise, Sharpening, UniversalSharpening};
    let hdr_limit = f64::from(foveonic::render::TonalRanges::MAX_AMOUNT);
    let sign = if delta >= 0. { 1. } else { -1. };
    let universal = serde_json::to_value(foveonic::render::PhotographicMethod::Universal)
        .expect("PhotographicMethod serializes");
    let assign = |pointer: &str, value: serde_json::Value| Edit::Assign {
        pointer: pointer.into(),
        value,
    };
    let edits: Vec<Edit> = match kind {
        "shadows" => vec![
            assign("/tone_enabled", serde_json::json!(true)),
            assign("/photographic/tone_method", universal),
            number_edit(
                "/tonal_ranges/shadows",
                NumberChange::Relative(0.25 * sign),
                [-hdr_limit, hdr_limit],
            ),
        ],
        "highlights" => vec![
            assign("/tone_enabled", serde_json::json!(true)),
            assign("/photographic/tone_method", universal),
            number_edit(
                "/tonal_ranges/highlights",
                NumberChange::Relative(0.25 * sign),
                [-hdr_limit, hdr_limit],
            ),
        ],
        "saturation" => vec![
            assign("/photographic/saturation_method", universal),
            number_edit(
                "/photographic/perceptual/saturation",
                NumberChange::Relative(0.15 * sign),
                [-1., 1.],
            ),
        ],
        "clarity" => vec![
            assign("/tone_enabled", serde_json::json!(true)),
            assign("/photographic/tone_method", universal),
            number_edit(
                "/photographic/local_contrast",
                NumberChange::Relative(0.15 * sign),
                [-1., 1.],
            ),
        ],
        "sharpen" => vec![
            assign(Sharpening::ENABLED.id, serde_json::json!(true)),
            assign(Sharpening::METHOD.id, universal),
            number_edit(
                UniversalSharpening::AMOUNT.id,
                NumberChange::Set(if delta >= 0. { 0.75 } else { 0.25 }),
                [0., 2.],
            ),
        ],
        "wb" => vec![number_edit(
            "/white_balance_bias/warmth",
            NumberChange::Relative(0.15 * sign),
            [-1., 1.],
        )],
        "noise" => vec![number_edit(
            Noise::CHROMA.id,
            NumberChange::Set(if delta >= 0. { 1. } else { 2. }),
            [0., 4.],
        )],
        _ => vec![number_edit(
            "/exposure",
            NumberChange::Relative(delta),
            EXPOSURE_RANGE,
        )],
    };
    apply_edits(app, &edits);
}

fn record_paint_timings(
    out: &mut Vec<serde_json::Value>,
    origin: Instant,
    timings: Vec<eframe::egui_wgpu::PaintTiming>,
) {
    for timing in timings {
        if timing.viewport != egui::ViewportId::ROOT {
            continue;
        }
        let stage = match timing.stage {
            eframe::egui_wgpu::PaintStage::SurfaceAcquire => "surface_acquire",
            eframe::egui_wgpu::PaintStage::QueueSubmit => "queue_submit",
            eframe::egui_wgpu::PaintStage::Present => "present",
        };
        let start_ms = timing
            .started
            .saturating_duration_since(origin)
            .as_secs_f64()
            * 1000.;
        let end_ms = timing
            .finished
            .saturating_duration_since(origin)
            .as_secs_f64()
            * 1000.;
        let duration_ms = timing
            .finished
            .saturating_duration_since(timing.started)
            .as_secs_f64()
            * 1000.;
        out.push(serde_json::json!({
            "pass": timing.pass,
            "stage": stage,
            "viewport": timing.viewport.0.value(),
            "start_ms": start_ms,
            "end_ms": end_ms,
            "duration_ms": duration_ms,
        }));
    }
}

pub(super) fn number_edit(pointer: &str, change: NumberChange, range: [f64; 2]) -> Edit {
    Edit::Number {
        pointer: pointer.into(),
        change,
        range,
        mapping: Mapping::Identity,
    }
}

/// Edits the editing selection as its controls do.
pub(super) fn apply_edits(app: &mut App, edits: &[Edit]) {
    assert!(
        app.multi_edit.defaults_prepared(),
        "edit before the editing selection was ready"
    );
    let paths = app.edit_selection.paths().to_vec();
    let change = crate::multi_edit_runtime::Change::Fields(edits.to_vec());
    assert!(app.edit_paths(&paths, &change), "edit changed no photo");
    app.submit_photos();
}

/// The evidence file of the slider drag at `index`; the first keeps the
/// single-drag name.
fn drag_evidence_name(index: usize) -> String {
    match index {
        0 => "slider-drag.json".into(),
        _ => format!("slider-drag-{}.json", index + 1),
    }
}

#[cfg(test)]
mod automation_tests {
    use super::{enable_automation_for, Case};
    use crate::DiscardTextures as _;

    fn session_case(root: &std::path::Path, id: &str) -> serde_json::Value {
        let base = root.join(id);
        let inputs = base.join("inputs");
        serde_json::json!({
            "case_id": id, "evidence_directory": base.join("evidence"),
            "scenario": {"name":"slider-drag", "photo_count":2, "quality":"quality", "mode":"off",
                "directory":inputs, "sources":[inputs.join("a.x3f"), inputs.join("b.x3f")],
                "capture_directory":base.join("capture"), "repeats":1, "rapid_edits":1,
                "pressure_bytes":0, "timeout_seconds":30, "capture_images":true},
            "inputs":[{"source":"/original/a.x3f", "staged_source":inputs.join("a.x3f"), "sha256":"a".repeat(64), "length":1, "settings":{}},
                      {"source":"/original/b.x3f", "staged_source":inputs.join("b.x3f"), "sha256":"b".repeat(64), "length":1, "settings":{}}]
        })
    }

    #[test]
    fn transition_terminal_quality_preserves_configured_setup_quality() {
        use foveonic::render::ProcessingQuality::{Quality, Speed};
        for configured in [Quality, Speed] {
            let root = tempfile::tempdir().unwrap();
            let mut manifest = session_case(root.path(), "policy");
            manifest["scenario"]["quality"] = serde_json::to_value(configured).unwrap();
            let mut scenario = super::Scenario::from_manifest(manifest);
            for action in [
                None,
                Some(super::Action::Initial),
                Some(super::Action::SliderDrag),
                Some(super::Action::CacheWorkflow),
            ] {
                scenario.action = action;
                assert_eq!(scenario.expected_frame_quality(), configured);
            }
            scenario.action = Some(super::Action::TransitionJourney);
            assert_eq!(scenario.expected_frame_quality(), Speed);
            assert_eq!(scenario.config.quality, configured);
            assert_eq!(
                scenario.manifest["scenario"]["quality"],
                serde_json::to_value(configured).unwrap()
            );
        }
    }

    #[test]
    fn slider_session_validates_queue_and_isolation() {
        let root = tempfile::tempdir().unwrap();
        let session = serde_json::json!({"id":"session", "kind":"slider-correctness", "cases":[session_case(root.path(), "one"), session_case(root.path(), "two")]});
        assert!(super::validate_session(&session).is_ok());
        let mut duplicate = session.clone();
        duplicate["cases"][1]["case_id"] = "one".into();
        assert!(super::validate_session(&duplicate).is_err());
        let mut overlap = session.clone();
        overlap["cases"][1]["evidence_directory"] =
            serde_json::to_value(root.path().join("one/inputs/nested")).unwrap();
        assert!(super::validate_session(&overlap).is_err());
        let mut reordered = session.clone();
        reordered["cases"][1]["inputs"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        reordered["cases"][1]["scenario"]["sources"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert!(super::validate_session(&reordered).is_err());
        for (field, value) in [
            ("mode", serde_json::json!("full")),
            ("capture_images", serde_json::json!(false)),
            ("folder_mode", serde_json::json!("browse")),
            ("save_on_exit", serde_json::json!(true)),
            ("light_theme", serde_json::json!(true)),
        ] {
            let mut changed = session.clone();
            changed["cases"][1]["scenario"][field] = value;
            assert!(
                super::validate_session(&changed).is_err(),
                "accepted {field}"
            );
        }
    }

    #[test]
    fn single_photo_slider_cases_use_the_same_first_source_as_the_group() {
        let root = tempfile::tempdir().unwrap();
        let mut single = session_case(root.path(), "single");
        single["inputs"].as_array_mut().unwrap().truncate(1);
        single["scenario"]["sources"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        single["scenario"]["photo_count"] = 1.into();
        single["scenario"]["mixed_values"] = false.into();
        super::Scenario::from_manifest(single.clone());
        let mut session = serde_json::json!({"id":"session", "kind":"slider-correctness", "cases":[single, session_case(root.path(), "pair")]});
        assert!(super::validate_session(&session).is_ok());
        session["cases"][0]["inputs"][0]["sha256"] = "c".repeat(64).into();
        assert!(super::validate_session(&session).is_err());
    }

    #[test]
    fn slider_session_retains_distinct_gestures_for_the_same_recipe() {
        let root = tempfile::tempdir().unwrap();
        let forward = session_case(root.path(), "forward");
        let mut scrub = session_case(root.path(), "scrub");
        scrub["scenario"]["drag_pattern"] = "scrub".into();
        scrub["scenario"]["drag_steps"] = 24.into();
        let session = serde_json::json!({
            "id":"session", "kind":"slider-correctness", "cases":[forward, scrub]
        });
        let (_, cases) = super::validate_session(&session).unwrap();
        assert_eq!(cases, session["cases"].as_array().unwrap().clone());
        assert_ne!(cases[0]["case_id"], cases[1]["case_id"]);
        assert_ne!(
            cases[0]["scenario"]["drag_pattern"],
            cases[1]["scenario"]["drag_pattern"]
        );
        assert_eq!(
            cases[0]["inputs"][0]["settings"],
            cases[1]["inputs"][0]["settings"]
        );
    }

    #[test]
    fn session_hover_frame_targets_new_control_before_drag() {
        use eframe::egui;
        use std::collections::VecDeque;

        fn frame(ctx: &egui::Context, time: f64, events: Vec<egui::Event>) -> (bool, bool) {
            let mut result = (false, false);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 400.),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = ctx
                .run_ui(raw, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.interact(
                            egui::Rect::from_min_max(egui::pos2(40., 40.), egui::pos2(160., 60.)),
                            egui::Id::unique("previous-control"),
                            egui::Sense::click_and_drag(),
                        );
                        let response = ui.interact(
                            egui::Rect::from_min_max(egui::pos2(40., 100.), egui::pos2(160., 120.)),
                            egui::Id::unique("new-control"),
                            egui::Sense::click_and_drag(),
                        );
                        result = (response.hovered(), response.dragged());
                    });
                })
                .discard_textures();
            result
        }
        let ctx = egui::Context::default();
        frame(&ctx, 0., vec![]);
        frame(
            &ctx,
            0.1,
            vec![egui::Event::PointerMoved(egui::pos2(100., 50.))],
        );
        frame(&ctx, 0.2, vec![egui::Event::PointerGone]);
        let start = egui::pos2(100., 110.);
        let end = egui::pos2(120., 110.);
        let button = |pressed| egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut events = VecDeque::from([
            vec![egui::Event::PointerMoved(start), button(true)],
            vec![egui::Event::PointerMoved(end)],
        ]);
        super::prepend_session_hover(&mut events);
        assert!(frame(&ctx, 0.3, events.pop_front().unwrap()).0);
        frame(&ctx, 0.4, events.pop_front().unwrap());
        assert!(frame(&ctx, 0.5, events.pop_front().unwrap()).1);
    }

    #[test]
    fn scenario_observers_are_enabled_only_on_the_handoff_thread() {
        let observers = [
            Case::SliderDrag,
            Case::LifecycleJourney,
            Case::ChoiceJourney,
            Case::BackgroundEdit,
            Case::SourceLoading,
        ];
        let others = [
            Case::Initial,
            Case::WarmDisk,
            Case::WarmEdit,
            Case::CachedSwitch,
            Case::RapidSupersession,
            Case::MemoryPressure,
            Case::SelectionJourney,
            Case::SelectionPressure,
            Case::TransitionJourney,
            Case::BrowserJourney,
            Case::CollectionJourney,
            Case::CacheWorkflow,
            Case::Smoothness,
            Case::ZoomPan,
            Case::LoupePan,
        ];
        for case in others {
            assert!(!case.observes_controls());
        }
        for case in observers {
            foveonic::platform::thread::spawn(move || {
                assert!(!crate::automation::enabled());
                let case = foveonic::platform::thread::spawn(move || {
                    assert!(!crate::automation::enabled());
                    case
                })
                .join()
                .unwrap();
                enable_automation_for(Some(case));
                assert!(crate::automation::snapshot().is_some());
                assert!(
                    !foveonic::platform::thread::spawn(crate::automation::enabled)
                        .join()
                        .unwrap()
                );
            })
            .join()
            .unwrap();
        }
        foveonic::platform::thread::spawn(|| {
            enable_automation_for(None);
            assert!(!crate::automation::enabled());
            enable_automation_for(Some(Case::WarmEdit));
            assert!(!crate::automation::enabled());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn reused_sessions_without_disk_cache_skip_the_single_photo_folder_render() {
        let root = tempfile::tempdir().unwrap();
        let mut manifest = session_case(root.path(), "one");
        manifest["scenario"]["disk_cache_bytes"] = 0.into();
        let standalone = super::Scenario::from_manifest(manifest.clone());
        assert!(standalone.awaits_folder_render());

        let mut reused = super::Scenario::from_manifest(manifest.clone());
        reused.session = Some(super::SessionCase {
            id: "session".into(),
            case_id: "one".into(),
            index: 0,
            count: 2,
            evidence_directory: root.path().join("one/evidence"),
        });
        assert!(!reused.awaits_folder_render());

        manifest["scenario"]["disk_cache_bytes"] = (1024 * 1024).into();
        let mut cached = super::Scenario::from_manifest(manifest);
        cached.session = reused.session;
        assert!(cached.awaits_folder_render());
    }
}
