//! Runs a three-pane photographic workspace with current-buffer inspection, separate UI preferences and per-X3F editing recipes.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use crate::rendering::request::RequestId;
use foveonic::priority::Priority;
use foveonic::render::ProcessingQuality;
mod actions;
mod activity;
mod application_settings;
mod automation;
mod batch;
mod browser;
mod chromaticity;
mod comparison_view;
mod controls;
mod crop_tool;
mod diagnostics;
mod display;
mod display_image;
mod display_motion;
mod editor;
mod export;
mod folder_loader;
mod framing;
mod help;
mod help_examples;
mod icon;
mod import_review;
mod information;
mod inspect;
mod loupe_tool;
mod loupe_view;
mod memory;
mod metadata;
mod mixer;
mod multi_edit_controls;
mod multi_edit_runtime;
mod navigator;
mod noise_calibration;
mod photo_tools;
mod photo_views;
mod preferences;
mod preview_image;
mod previews;
mod processing;
mod progress;
mod rendering;
mod rotate_tool;
mod scopes;
mod sections;
mod shortcuts;
mod sidecars;
mod smoke;
mod startup;
mod support;
mod timing;
mod toolbar;
mod viewport;
mod viewport_selection;
mod widgets;

use eframe::{egui, egui_wgpu, wgpu};
use foveonic::{
    render::{Engine, Settings},
    source::Metadata,
};
use preferences::{FolderMode, Section};
use rendering::{smart, worker};
use std::{path::PathBuf, sync::Arc};

const TOOLS_MIN_WIDTH: f32 = 300.;
const TOOLS_DEFAULT_WIDTH: f32 = 330.;

/// The state id of a workspace panel, which egui keys under the root `Ui`.
fn panel_id(ctx: &egui::Context, name: &str) -> egui::Id {
    ctx.viewport_id().root_ui_id().with(name)
}

/// Opening starts at selection, including recipe reads before worker submission.
struct Opening {
    _priority: foveonic::priority::Demand,
    began: std::time::Instant,
    /// The photo's settings have loaded.
    ready: bool,
}

struct App {
    context: egui::Context,
    diagnostics: diagnostics::Controller,
    comparison_selection: Option<viewport_selection::Request>,
    edit_selection: viewport_selection::Selection,
    multi_edit: multi_edit_runtime::Runtime,
    loupe: loupe_view::Loupe,
    comparison_layout: comparison_view::State,
    browser_selection: Arc<[PathBuf]>,
    viewport_selection: Vec<PathBuf>,
    /// Each viewport photo's view, the rendered images the app holds and what
    /// planning carries between frames.
    view_images: rendering::view_images::ViewImages<worker::RenderResult>,
    browser_selection_key: Option<(u64, Option<PathBuf>)>,
    editor_ui: editor::State,
    before: editor::Before,
    actions: Vec<actions::Edit>,
    settings_open: bool,
    processing_open: bool,
    opening: Option<Opening>,
    browser: browser::Browser,
    folder_loader: folder_loader::Loader,
    // Fields drop in order. A scenario's delivery hold must release before the
    // worker waits for its thread, which may be parked behind that hold.
    smoke: Option<smoke::Smoke>,
    worker: worker::Worker,
    sidecars: sidecars::Session,
    selected: Option<PathBuf>,
    /// The Color Editor range previewed on the selected photo. It is view
    /// state, so it never enters the photo's recipe.
    range_preview: Option<usize>,
    output: String,
    channel: i32,
    comparison: inspect::Comparison,
    /// Screen pixels per UI point this frame, which photo scales follow.
    pixels_per_point: f32,
    scope_images: Option<scopes::Images>,
    scope_snapshot: Option<worker::ScopeSnapshot>,
    scope_key: Option<worker::ScopeKey>,
    viewports: photo_views::PhotoViews,
    display_motion: display_motion::DisplayMotion,
    /// The window's size when last seen, to tell a resize from a steady window.
    window_size: Option<egui::Vec2>,
    navigator: navigator::Navigator,
    previews: previews::Previews,
    // Exports, import scans and calibration training pause behind
    // higher-priority work, so their owners wait for their threads after the
    // worker, navigator and previews release their priority demand. Training
    // holds Export demand that an import scan waits behind, so it ends first.
    noise_calibration: noise_calibration::State,
    import: import_review::Review,
    busy: bool,
    memory_key: Vec<u64>,
    memory_reply_epoch: u64,
    preferences: preferences::AppSettings,
    support_photo: Option<(Option<PathBuf>, RequestId)>,
    support_context_due: Option<std::time::Instant>,
    support_log_open: bool,
    activity: activity::Log,
    srgb_target: bool,
    display_target: display::Target,
    render_state: egui_wgpu::RenderState,
    last_frame: Option<std::time::Instant>,
    startup_ready: Option<std::time::Instant>,
}
impl Drop for App {
    fn drop(&mut self) {
        if std::thread::panicking() {
            if let Some(directory) = std::env::var_os("FOVEONIC_GUI_SMOKE_DIR") {
                self.diagnostics
                    .save_smoke_failure(PathBuf::from(directory).join("capture"));
            }
        } else if self.diagnostics.save_on_exit_enabled() {
            let state = self.diagnostic_state();
            self.diagnostics.set_end_state(state);
            if let Err(error) = self.diagnostics.save_on_exit() {
                eprintln!("Cannot save diagnostic capture on exit: {error}");
            }
        }
    }
}

/// What the scopes should measure for the current view.
enum WantedScopes<'a> {
    /// Nothing: several photos are edited, or no image is shown.
    Clear,
    /// The view cannot be measured yet; the last plots stay.
    Waiting,
    /// The key for the current view and the image it measures.
    Ready(worker::ScopeKey, &'a worker::RenderResult),
}
impl App {
    fn diagnostic_hardware(&self) -> serde_json::Value {
        let adapter = self.render_state.adapter.get_info();
        serde_json::json!({"adapter":adapter.name,"vendor":adapter.vendor,"device":adapter.device,
            "device_type":format!("{:?}",adapter.device_type),"backend":format!("{:?}",adapter.backend),
            "gpu_timestamps_available":timing::gpu_available(),"os":std::env::consts::OS,"arch":std::env::consts::ARCH})
    }
    fn diagnostic_state(&self) -> serde_json::Value {
        let mut photos = self.multi_edit.retained_paths();
        if let Some(path) = &self.selected {
            if !photos.contains(path) {
                photos.push(path.clone());
            }
        }
        let photos: Vec<_> = photos
            .iter()
            .map(|path| {
                let settings = self
                    .multi_edit
                    .settings(path)
                    .or_else(|| self.sidecars.requested_settings(path));
                serde_json::json!({"source":path.to_string_lossy(),
                    "photo":timing::context_for(0,0,path,"snapshot").photo,
                    "settings":settings})
            })
            .collect();
        serde_json::json!({"workspace_mode":if self.browser.import_mode {"import"} else {"browse"},
            "active_photo":self.selected.as_deref().map(|path|path.to_string_lossy()),"targets":self.edit_selection.paths().iter().map(|path|path.to_string_lossy()).collect::<Vec<_>>(),"photos":photos,
            "settings":self.selected_settings(),"processing_quality":self.preferences.value.processing_quality,
            "displayed":self.active_image().map(|frame|serde_json::json!({"source":frame.request.path.to_string_lossy(),
                "task":frame.diagnostic_task.id,"revision":frame.diagnostic_task.revision,
                "presentation_revision":frame.request.id,"artifact":frame.artifact.name,
                "scale":frame.artifact.settings.parameters.working_scale.divisor(),"purpose":frame.diagnostic_task.purpose})),
            "output":self.output,"rendition":format!("{:?}",self.before.active),
            "render_pending":self.worker.busy(),"opening":self.opening.is_some(),
            "disk_cache":self.preferences.value.disk_cache,
            "background_full_image_completion":self.preferences.value.background_full_image_completion,"memory_cache_bytes":self.preferences.value.memory_cache_bytes,"multi_edit_limit":self.preferences.value.multi_edit_limit,
            "render_concurrency":"automatic",
            "hardware":self.diagnostic_hardware()})
    }
    pub(crate) fn viewport(&self) -> &viewport::Viewport {
        self.viewports.view(self.selected.as_deref())
    }
    pub(crate) fn viewport_mut(&mut self) -> &mut viewport::Viewport {
        self.viewports.view_mut(self.selected.as_deref())
    }

    fn multi_photo_overview(&self) -> bool {
        multi_photo_overview(&self.browser_selection, self.selected.as_deref())
    }

    /// React to application settings that changed since the last frame. This
    /// is the one place that compares earlier and current settings. Returns
    /// whether the change alters how photographs render, which leaves the
    /// Before view.
    fn apply_settings_change(
        &mut self,
        ctx: &egui::Context,
        previous: &preferences::Preferences,
    ) -> bool {
        let now = &self.preferences.value;
        if previous.display_gamut != now.display_gamut {
            viewport::set_gamut(&self.render_state, now.display_gamut);
        }
        if previous.disk_cache != now.disk_cache {
            self.worker.cache.configure(now.disk_cache.clone());
        }
        if previous.memory_cache_bytes != now.memory_cache_bytes {
            self.browser
                .set_thumbnail_budget(now.thumbnail_cache_bytes());
        }
        if previous.multi_edit_limit != now.multi_edit_limit {
            self.edit_selection
                .sync_browser(&self.browser_selection, now.multi_edit_limit);
        }
        let defaults_changed = previous.shared.editor.defaults != now.shared.editor.defaults;
        if defaults_changed {
            let defaults = &now.shared.editor.defaults;
            self.sidecars.set_defaults(defaults);
            self.worker.cache.configure_photo_defaults(defaults);
            self.import.set_defaults(
                defaults,
                &mut self.browser,
                now.processing_destination.as_deref(),
            );
        }
        let tuning_changed = previous.adaptive_tone_tuning != now.adaptive_tone_tuning;
        if defaults_changed || tuning_changed {
            self.browser.invalidate_previews();
            self.previews.invalidate();
        }
        self.support_context_due = Some(std::time::Instant::now() + SUPPORT_CONTEXT_DELAY);
        ctx.request_repaint_after(SUPPORT_CONTEXT_DELAY);
        tuning_changed
    }
    fn sync_browser_selection(&mut self) {
        let key = (self.browser.selection_generation(), self.selected.clone());
        let changed = self.browser_selection_key.as_ref() != Some(&key);
        if changed {
            self.browser_selection = self
                .browser
                .processing_selection(self.selected.as_deref())
                .into();
            self.browser_selection_key = Some(key);
        }
        if changed {
            self.edit_selection.sync_browser(
                &self.browser_selection,
                self.preferences.value.multi_edit_limit,
            );
        }
    }
    fn prepare(
        input: startup::Inputs,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Self, String> {
        let startup::Inputs {
            context,
            render_state: rs,
            mut preferences,
            target,
            path,
            surface_gate,
        } = input;
        let _context = foveonic::diagnostics::enter(foveonic::diagnostics::Context {
            purpose: "startup",
            ..Default::default()
        });
        let _prepare = foveonic::diagnostics::scope(
            foveonic::diagnostics::Category::Cpu,
            "startup.prepare_app",
        );
        let mut startup_profile = foveonic::profile::Profile::new(timing::mode());
        viewport::install(&rs, &surface_gate);
        let engine = Engine::from_device_with_progress(
            rs.device.clone(),
            rs.queue.clone(),
            rs.adapter.get_info().name,
            &mut startup_profile,
            &mut progress,
        )
        .map_err(|error| {
            foveonic::support::report_error("startup.engine", error.as_ref(), Default::default());
            error.to_string()
        })?;
        surface_gate.attach(engine.priority());
        let engine = if let Some(directory) = std::env::var_os("FOVEONIC_CALIBRATION_RESOURCES") {
            engine
                .with_calibration_resources(directory)
                .map_err(|error| {
                    foveonic::support::report_error(
                        "startup.calibration_resources",
                        error.as_ref(),
                        Default::default(),
                    );
                    error.to_string()
                })?
        } else {
            engine
        };
        let smoke = smoke::Smoke::from_env();
        if let Some(smoke) = &smoke {
            smoke.configure_cache(&mut preferences.value.disk_cache);
        }
        editor::direct_color::configure(&context, preferences.value.direct_color);
        if std::env::var_os("FOVEONIC_GUI_SMOKE_SMART").is_some() {
            preferences.value.processing_quality = ProcessingQuality::Quality;
        }
        viewport::set_gamut(&rs, preferences.value.display_gamut);
        let training_engine = engine.executor(foveonic::priority::Priority::Export);
        let batch_engine = engine.executor(foveonic::priority::Priority::Export);
        let worker = worker::Worker::new(engine, context.clone());
        let navigator =
            navigator::Navigator::new(rs.clone(), context.clone(), worker.cache.clone());
        let import = import_review::Review::new(
            batch_engine,
            worker.cache.clone(),
            context.clone(),
            Some(worker.trim_request()),
        );
        let previews = previews::Previews::new(rs.clone(), context.clone(), worker.cache.clone());
        let browser =
            browser::Browser::with_cache(context.clone(), Some(worker.cache.clone()), rs.clone());
        let noise_calibration = noise_calibration::State::new(
            training_engine,
            worker.cache.clone(),
            context.clone(),
            &mut preferences.value.noise_profile,
            worker.trim_request(),
        );
        worker.cache.configure_noise_calibration(
            noise_calibration
                .selected(preferences.value.noise_profile)
                .as_ref()
                .map(|p| p.signature().to_owned()),
        );
        // Everything below is set up from these settings, so they are the starting point.
        preferences.start_from_current();
        let mut app = Self {
            context: context.clone(),
            diagnostics: diagnostics::Controller::default(),
            noise_calibration,
            comparison_selection: None,
            edit_selection: Default::default(),
            multi_edit: Default::default(),
            loupe: Default::default(),
            comparison_layout: Default::default(),
            browser_selection: Arc::default(),
            viewport_selection: Vec::new(),
            view_images: Default::default(),
            browser_selection_key: None,
            editor_ui: Default::default(),
            before: Default::default(),
            actions: Vec::new(),
            import,
            settings_open: false,
            processing_open: false,
            opening: None,
            browser,
            folder_loader: folder_loader::Loader::new(context.clone()),
            previews,
            sidecars: sidecars::Session::new(
                context.clone(),
                std::env::var_os("FOVEONIC_GUI_SMOKE_DIR").is_none()
                    || std::env::var_os("FOVEONIC_GUI_SCENARIO_MANIFEST").is_some(),
                worker.cache.clone(),
            ),
            worker,
            selected: None,
            range_preview: None,
            output: "final".into(),
            channel: -1,
            comparison: Default::default(),
            pixels_per_point: 1.,
            scope_images: None,
            scope_snapshot: None,
            scope_key: None,
            viewports: Default::default(),
            display_motion: Default::default(),
            window_size: None,
            navigator,
            busy: false,
            memory_key: Vec::new(),
            memory_reply_epoch: 0,
            preferences,
            support_photo: None,
            support_context_due: None,
            support_log_open: false,
            activity: Default::default(),
            srgb_target: rs.target_format.is_srgb(),
            display_target: target,
            render_state: rs.clone(),
            smoke,
            last_frame: None,
            startup_ready: None,
        };
        app.import.set_noise_calibration(
            app.noise_calibration
                .selected(app.preferences.value.noise_profile),
        );
        app.worker
            .cache
            .configure(app.preferences.value.disk_cache.clone());
        // The settings panel shows cache usage and activity as they change.
        let repaint = context.clone();
        app.worker
            .cache
            .on_status_change(move || repaint.request_repaint());
        app.browser
            .set_thumbnail_budget(app.preferences.value.thumbnail_cache_bytes());
        app.sidecars
            .set_defaults(&app.preferences.value.shared.editor.defaults);
        app.worker
            .cache
            .configure_photo_defaults(&app.preferences.value.shared.editor.defaults);
        app.import.set_defaults(
            &app.preferences.value.shared.editor.defaults,
            &mut app.browser,
            app.preferences.value.processing_destination.as_deref(),
        );
        app.viewport_mut().zoom_snap = app.preferences.value.zoom_snap;
        app.update_memory();
        if let Some((path, mode)) = app.preferences.value.startup_request(path) {
            app.folder_loader.request(path, mode);
        }
        Ok(app)
    }
    fn open(&mut self, path: PathBuf, mode: FolderMode) {
        self.folder_loader
            .request(path, folder_loader::Mode::Fixed(mode));
    }
    fn receive_folder(&mut self) {
        let Some(reply) = self.folder_loader.receive() else {
            return;
        };
        let path = reply.path.clone();
        match self.browser.finish_open(reply) {
            Ok((selected, mode, canonical)) => {
                // Opening a folder ends in-memory per-photo state for photos
                // outside it. Preview work from before the open is discarded,
                // so a reopened folder retries its photos' previews.
                let browser = &self.browser;
                self.viewports.folder_opened(|path| browser.contains(path));
                self.worker
                    .cache
                    .folder_opened(|path| browser.contains(path));
                self.previews.invalidate();
                // The old source-write policy stays in force until discovery succeeds.
                self.browser.import_mode = mode == FolderMode::Import;
                self.sidecars.set_memory_only(self.browser.import_mode);
                // Held photos load their settings again once the new listing has
                // read their summaries, so loaded settings always have a known
                // family. This also drops Import review's in-memory edits.
                self.multi_edit.forget_settings(&mut self.sidecars);
                if let Some(folder) = canonical {
                    self.preferences.value.last_folder = Some(folder);
                    self.preferences.value.last_folder_mode = mode;
                }
                if let Some(path) = selected {
                    self.select(path, false);
                } else {
                    self.clear_selection();
                    self.activity.operation("No X3F files in this folder");
                }
                self.import.rescan(
                    &mut self.browser,
                    self.preferences.value.processing_destination.as_deref(),
                );
            }
            Err(error) => self.fail(format!("Cannot open {}: {error}", path.display())),
        }
    }
    fn clear_selection(&mut self) {
        self.before = Default::default();
        self.browser.invalidate_prefetch();
        self.view_images.issue_request_id();
        self.selected = None;
        self.edit_selection
            .sync_browser(&[], self.preferences.value.multi_edit_limit);
        self.multi_edit.clear();
        self.opening = None;
        self.sidecars.resolve_settings(&[]);
        self.scope_images = None;
        self.scope_snapshot = None;
        self.scope_key = None;
        self.busy = false;
        self.worker.clear_all();
        self.view_images.clear_images();
        self.viewport_mut().reset();
        viewport::clear(&self.render_state);
    }
    fn reusable_photograph(
        &self,
        path: &std::path::Path,
        frame: &worker::RenderResult,
        settings: &Settings,
    ) -> bool {
        frame.request.path == path
            && frame.is_photographic()
            && frame.processing_quality() == self.preferences.value.processing_quality
            && self
                .preferences
                .value
                .renders_edits(&frame.request.settings, settings)
            && frame.calibration_signature()
                == self
                    .noise_calibration
                    .selected(self.preferences.value.noise_profile)
                    .as_ref()
                    .map(|profile| profile.signature())
            && self
                .worker
                .cache
                .source_origin(path)
                .is_none_or(|origin| origin == frame.origin)
            && self
                .working_scale_for(path, self.preferences.value.processing_quality)
                .is_some_and(|scale| {
                    rendering::quality::accepts_scale(
                        scale,
                        frame.artifact.settings.parameters.working_scale,
                    )
                })
    }

    /// Select a photo. Its view is planned like any other, so existing images for
    /// its look are reused and work for photos that left the view stops by reconciling.
    fn select(&mut self, path: PathBuf, preserve_viewport: bool) {
        let carried = preserve_viewport.then(|| self.viewport().transform());
        if self.selected.as_ref() != Some(&path) || carried.is_some() {
            self.viewports.select(&path, carried);
        }
        self.multi_edit.selected(&path);
        if !self.edit_selection.contains(&path) {
            self.before.active = editor::Rendition::Current;
        }
        self.browser.invalidate_prefetch();
        timing::selected(self.view_images.issue_request_id().0, &path);
        let began = std::time::Instant::now();
        self.opening = Some(Opening {
            _priority: self.worker.cache.priority().demand(Priority::Viewport),
            began,
            ready: false,
        });
        self.selected = Some(path);
        self.range_preview = None;
        self.output = "final".into();
        self.channel = -1;
        self.scope_key = None;
        viewport::clear(&self.render_state);
    }
    /// Whether the selected photo's settings have loaded.
    pub(crate) fn selection_loaded(&self) -> bool {
        self.selected_settings().is_some()
    }
    /// The selected photo's settings, once loaded.
    pub(crate) fn selected_settings(&self) -> Option<&Settings> {
        self.multi_edit.settings(self.selected.as_deref()?)
    }
    /// The selected photo's camera family, once its summary is read.
    pub(crate) fn selected_family(&self) -> Option<foveonic::source::ProcessingFamily> {
        self.browser.family(self.selected.as_deref()?)
    }
    /// The selected photo's full metadata, once a render has read it.
    pub(crate) fn selected_metadata(&self) -> Option<Arc<Metadata>> {
        self.multi_edit.metadata(self.selected.as_deref()?)
    }
    /// Apply a change to these photos and drop their previews when it shows.
    pub(crate) fn edit_paths(
        &mut self,
        paths: &[PathBuf],
        change: &multi_edit_runtime::Change,
    ) -> bool {
        let changed = self.multi_edit.edit(
            paths,
            change,
            &|path| self.browser.family(path),
            &mut self.sidecars,
        );
        if changed {
            for path in paths {
                self.previews.invalidate_path(path);
            }
        }
        changed
    }
    /// Shared controls and shortcuts edit every photo in the editing selection.
    pub(crate) fn edit_editing(&mut self, change: &multi_edit_runtime::Change) -> bool {
        let paths = self.edit_selection.paths().to_vec();
        self.edit_paths(&paths, change)
    }
    /// Tools used by pointing edit the selected photo.
    pub(crate) fn edit_selected(&mut self, change: multi_edit_runtime::Change) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        self.edit_paths(&[path], &change)
    }
    /// Save a framing tool's crop and rotation for the photo it was used on.
    fn edit_framing(
        &mut self,
        path: &std::path::Path,
        crop: foveonic::crop::Crop,
        rotation: foveonic::rotation::Rotation,
    ) -> bool {
        use multi_edit_controls::{field, Edit};
        self.edit_paths(
            &[path.to_owned()],
            &multi_edit_runtime::Change::Fields(vec![
                Edit::set(field::CROP, &crop),
                Edit::set(field::ROTATION, &rotation),
            ]),
        )
    }
    /// Record when the selected photo's settings load.
    fn note_selection_ready(&mut self) {
        let Some(path) = self.selected.clone().filter(|_| self.selection_loaded()) else {
            return;
        };
        if let Some(opening) = self.opening.as_mut().filter(|opening| !opening.ready) {
            opening.ready = true;
            timing::selection_ready(self.view_images.last_request_id().0, &path, opening.began);
        }
    }
    pub(crate) fn navigator_source(&self) -> Option<&worker::RenderResult> {
        self.active_image()
    }
    /// The browser shows each photo's held photographic image. Following what is
    /// held, not what arrives, restores thumbnails after the browser forgets them,
    /// as when a folder is reopened while its images stay current.
    fn sync_browser_thumbnails(&mut self) {
        for frame in self
            .view_images
            .usable_images(|path| self.worker.cache.source_origin(path))
            .filter(|frame| frame.is_photographic())
        {
            let revision = frame.request.id.0;
            if !self.browser.needs_rendered(&frame.request.path, revision) {
                continue;
            }
            if let Some((thumbnail, preview)) = self.previews.snapshot(frame) {
                self.browser.rendered_texture(
                    frame.request.path.clone(),
                    revision,
                    thumbnail,
                    preview,
                );
            }
        }
    }
    fn sync_busy(&mut self) {
        self.busy = self.view_busy();
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let _scope = foveonic::diagnostics::scope(
            foveonic::diagnostics::Category::Coordinator,
            "ui.receive",
        );
        self.browser.receive(ctx);
        while let Ok(preview) = self.previews.replies.try_recv() {
            if self.previews.accepts(&preview)
                && preview.calibration_signature.as_deref()
                    == self
                        .noise_calibration
                        .selected(self.preferences.value.noise_profile)
                        .as_ref()
                        .map(|p| p.signature())
            {
                self.browser
                    .rendered(ctx, preview.path, preview.revision, preview.image);
            }
        }
        while let Ok(update) = self.worker.replies.try_recv() {
            let reply = match update {
                worker::Update::Image(reply) => {
                    self.memory_reply_epoch = self.memory_reply_epoch.wrapping_add(1);
                    *reply
                }
                worker::Update::ColorPick { reply, .. } => {
                    if !editor::white_balance::receive(ctx, &reply)
                        && !editor::dehaze::receive(ctx, &reply)
                    {
                        editor::direct_color::receive(ctx, reply);
                    }
                    continue;
                }
                worker::Update::Scopes { key, result, .. } => {
                    if !self.multi_edit.multiple()
                        && self
                            .navigator_source()
                            .into_iter()
                            .chain(self.active_patch())
                            .any(|frame| frame.request.id == key.request_id)
                        && self.scope_key == Some(key)
                    {
                        match result {
                            Ok(data) => {
                                self.scope_images = Some(scopes::Images::default());
                                self.scope_snapshot = Some(worker::ScopeSnapshot { key, data });
                                timing::event(key.request_id.0, "scopes_received");
                            }
                            Err(error) => {
                                if !self.busy {
                                    self.fail(format!("Scope analysis: {error}"));
                                }
                            }
                        }
                    }
                    continue;
                }
            };
            timing::task(
                &reply.stamp,
                "reply_dequeued",
                || serde_json::json!({"mailbox":"image_replies"}),
            );
            self.receive_image(ctx, reply);
        }
    }
    /// Store a result the coordinator accepted as an image in use, unless an
    /// image of the same kind is newer, and apply its side effects.
    fn receive_image(&mut self, ctx: &egui::Context, reply: worker::Reply) {
        let handling = reply
            .handling
            .unwrap_or(rendering::coordinator::ResultUpdate {
                current: false,
                accepted: false,
            });
        self.sync_busy();
        if handling.current && reply.request.rendition == editor::Rendition::Current {
            self.multi_edit.complete(
                &reply.request.path,
                reply.metadata.clone(),
                reply.numeric_settings.clone(),
                reply.reset_settings.clone(),
                &reply.settings,
            );
        }
        match reply.result {
            worker::RenderOutcome::Rendered(frame) if handling.accepted => {
                timing::image_received(
                    &reply.stamp,
                    handling.current,
                    frame.queued_at,
                    frame.milliseconds,
                );
                timing::task(&reply.stamp, "image_accepted", || {
                    serde_json::json!({"current":handling.current,
                    "scale":frame.artifact.settings.parameters.working_scale.divisor(),"artifact":frame.artifact.name,
                    "extent":frame.texture.description().extent})
                });
                if self.smoke.is_some() {
                    let visible = self.visible_region(&frame.request.path);
                    if let Some(smoke) = &mut self.smoke {
                        smoke.observe_admitted(&frame, handling.current, visible);
                    }
                }
                if handling.current
                    && self.selected.as_ref() == Some(&frame.request.path)
                    && frame.request.rendition == editor::Rendition::Current
                    && frame.artifact.settings.parameters.dehaze_estimate
                {
                    if let Some(settings) = self.selected_settings() {
                        editor::dehaze::set_estimate(ctx, settings, frame.artifact.dehaze_estimate);
                    }
                }
                let active = self.selected.as_ref() == Some(&frame.request.path);
                let whole = !frame.request.detail;
                if self.view_images.accept(*frame) && active {
                    if whole {
                        self.worker.whole_delivered(reply.request.id);
                    }
                    self.scope_key = None;
                    viewport::clear(&self.render_state);
                }
            }
            worker::RenderOutcome::Rendered(_) | worker::RenderOutcome::Cancelled => {}
            worker::RenderOutcome::Failed(error) => {
                assert!(
                    self.smoke
                        .as_ref()
                        .is_none_or(|smoke| smoke.expects_failure(&reply.request.path)),
                    "native smoke processing failed: {error}"
                );
                if handling.accepted {
                    self.view_images.fail(reply.request.clone());
                }
                if handling.current {
                    self.activity.error_reported(error);
                }
            }
        }
    }
    /// Any part of the display is moving.
    pub(crate) fn display_moving(&self) -> bool {
        self.display_motion.any()
    }

    /// Whether a motion in force holds GPU work of this tier.
    fn gpu_held(&self, tier: Priority) -> bool {
        self.worker.cache.priority().gpu_held_until(tier).is_some()
    }

    /// Whether the window's inner size changed since the last frame.
    fn window_resized(&mut self, ctx: &egui::Context) -> bool {
        let size = ctx.input(|input| input.viewport().inner_rect.map(|rect| rect.size()));
        let previous = std::mem::replace(&mut self.window_size, size);
        size.is_some() && previous.is_some() && size != previous
    }

    fn update_display_motion(&mut self, ctx: &egui::Context) {
        let moved = display_motion::Moved {
            viewport: self.viewports.take_interacted(),
            loupe: self.loupe.take_moved(),
            browser_scrolled: self.browser.take_scrolled(),
            window_resized: self.window_resized(ctx),
        };
        let now = std::time::Instant::now();
        let resting =
            foveonic::priority::Motion::ALL.map(|kind| self.display_motion.until(kind).is_none());
        self.display_motion.observe(moved, now);
        // Name what arms each display motion, since only pointer moves are traced.
        for kind in foveonic::priority::Motion::ALL {
            if resting[kind.index()] && self.display_motion.until(kind).is_some() {
                foveonic::diagnostics::event(
                    foveonic::diagnostics::Category::Ui,
                    "display.motion_armed",
                    |fields| {
                        fields.str("motion", &format!("{kind:?}"));
                    },
                );
            }
        }
        if let Some(rest) = self.display_motion.next_rest() {
            ctx.request_repaint_after(rest.saturating_duration_since(now));
        }
        let worker = &self.worker;
        self.display_motion
            .state(|motion, until| worker.motion_until(motion, until));
    }

    /// What the scopes should measure for the current view. The harness asks
    /// this too, since a held update leaves `scope_key` naming an earlier view.
    fn wanted_scopes(&self) -> WantedScopes<'_> {
        if self.multi_edit.multiple() {
            return WantedScopes::Clear;
        }
        let visible = self
            .selected
            .as_deref()
            .and_then(|path| self.visible_region(path));
        let detail = self.active_patch().filter(|detail| {
            self.preferences.value.scope_viewport
                && visible.is_some_and(|visible| smart::contains(detail.detail_region(), visible))
        });
        let Some(frame) = detail.or_else(|| self.navigator_source()) else {
            return WantedScopes::Clear;
        };
        let Some(image) = frame.artifact.content.shown() else {
            return WantedScopes::Waiting;
        };
        let region = if self.preferences.value.scope_viewport {
            if frame.request.framing_preview {
                // Drafts only move the texture. Analyze the visible part of the saved framing.
                let [l, t, r, b] = frame
                    .request
                    .settings
                    .rotation
                    .framing_bounds(frame.camera_extent(), frame.request.settings.crop)
                    .map(|v| v as f32);
                let framing = egui::Rect::from_min_max(egui::pos2(l, t), egui::pos2(r, b));
                let visible = self.viewport().visible_uv().intersect(framing);
                if !visible.is_positive() {
                    return WantedScopes::Waiting;
                }
                let min = (visible.min - framing.min) / framing.size();
                let max = (visible.max - framing.min) / framing.size();
                let [w, h] = image.view().extent;
                Some([
                    (min.x * w as f32).floor().max(0.) as u32,
                    (min.y * h as f32).floor().max(0.) as u32,
                    ((max.x * w as f32).ceil() as u32).min(w),
                    ((max.y * h as f32).ceil() as u32).min(h),
                ])
            } else if let Some(rect) = frame.artifact.settings.parameters.preview_region {
                let visible = visible.unwrap();
                Some([
                    visible[0] - rect[0],
                    visible[1] - rect[1],
                    visible[2] - rect[0],
                    visible[3] - rect[1],
                ])
            } else {
                let Some(pixels) = self
                    .viewport()
                    .visible_pixels_for(frame.texture.description().extent)
                else {
                    return WantedScopes::Waiting;
                };
                Some(pixels.bounds())
            }
        } else {
            None
        };
        let key = worker::ScopeKey {
            request_id: frame.request.id,
            region,
        };
        WantedScopes::Ready(key, frame)
    }

    fn update_scopes(&mut self) {
        if self.gpu_held(Priority::Auxiliary) {
            return;
        }
        let (key, frame) = match self.wanted_scopes() {
            WantedScopes::Clear => {
                self.scope_key = None;
                return;
            }
            WantedScopes::Waiting => return,
            WantedScopes::Ready(key, _) if self.scope_key == Some(key) => return,
            WantedScopes::Ready(key, frame) => (key, frame),
        };
        // Keep the previous plots visible while the worker prepares their replacement.
        self.worker.submit_scopes(worker::ScopeRequest {
            key,
            image: frame.artifact.content.clone(),
            photo: foveonic::diagnostics::photo_id(&frame.request.path),
            parent_render_task: frame.diagnostic_task.id,
            parent_render_revision: frame.diagnostic_task.revision,
        });
        self.scope_key = Some(key);
    }
    fn process(&mut self) {
        self.import.submit(
            self.preferences.value.adaptive_tone_tuning,
            &self.browser,
            &self.sidecars,
            if self.browser.import_mode {
                &self.preferences.value.import_processing
            } else {
                &self.preferences.value.browse_processing
            },
        );
    }
    fn toolbar(&mut self, ui: &mut egui::Ui) -> bool {
        let _scope =
            foveonic::diagnostics::scope(foveonic::diagnostics::Category::Ui, "ui.toolbar");
        let mut changed = false;
        self.import
            .prepare_browse(&self.browser, self.selected.as_deref());
        toolbar::container(ui, |ui| {
            let pane_left =
                egui::containers::panel::PanelState::load(ui.ctx(), panel_id(ui.ctx(), "settings"))
                    .map_or(
                        ui.ctx().viewport_rect().right() - TOOLS_DEFAULT_WIDTH,
                        |state| state.outer_rect.left(),
                    );
            let tools_width = ui.available_rect_before_wrap().right() - pane_left;
            toolbar::split(ui, tools_width, |ui, area| {
                if area == toolbar::Area::Tools {
                    changed |= self.photo_toolbar(ui);
                    return;
                }
                let export_ready = self.selected_settings().is_some_and(|settings| {
                    toolbar::can_export(settings, self.selected_metadata().as_deref())
                });
                let only_current = self
                    .browser
                    .processing_selection(self.selected.as_deref())
                    .as_slice()
                    == self.selected.as_slice();
                let process_blocker = self.import.process_blocker(&self.browser).or_else(|| {
                    (!self.browser.import_mode && only_current && !export_ready).then_some(
                        "Waiting for a valid photo recipe. Check Log for edit or camera-setting errors.",
                    )
                });
                let actions = toolbar::show(
                    ui,
                    toolbar::State {
                        process_blocker,
                        importing: self.browser.import_mode,
                        destination: self.preferences.value.processing_destination.as_deref(),
                        destination_unavailable: self.import.destination_unavailable(
                            ui.ctx(),
                            self.preferences.value.processing_destination.as_deref(),
                        ),
                    },
                );
                if let Some(mode) = actions.open_folder {
                    let title = match mode {
                        FolderMode::Browse => "Browse folder",
                        FolderMode::Import => "Import from folder",
                    };
                    let mut dialog = rfd::FileDialog::new().set_title(title);
                    if let Some(folder) = &self.preferences.value.last_folder {
                        dialog = dialog.set_directory(folder);
                    }
                    if let Some(path) = dialog.pick_folder() {
                        self.open(path, mode);
                    }
                }
                if actions.destination {
                    let mut dialog = rfd::FileDialog::new().set_title("Processing destination");
                    if let Some(path) = self.preferences.value.processing_destination.as_deref() {
                        dialog = dialog.set_directory(path);
                    }
                    if let Some(path) = dialog.pick_folder() {
                        self.preferences.value.processing_destination = Some(path);
                        self.import.rescan(
                            &mut self.browser,
                            self.preferences.value.processing_destination.as_deref(),
                        );
                    }
                }
                if actions.settings {
                    self.processing_open = true;
                }
                if actions.process {
                    self.process();
                }
                if widgets::button(ui, "Settings", self.settings_open, egui::Vec2::ZERO).clicked() {
                    self.settings_open = !self.settings_open;
                }
                self.toolbar_status(ui);
            });
        });
        processing::show(
            ui.ctx(),
            &mut self.processing_open,
            if self.browser.import_mode {
                FolderMode::Import
            } else {
                FolderMode::Browse
            },
            if self.browser.import_mode {
                &mut self.preferences.value.import_processing
            } else {
                &mut self.preferences.value.browse_processing
            },
        );
        changed
    }
    fn fail(&mut self, message: impl Into<String>) {
        self.activity.error(message);
    }
    fn toolbar_status(&mut self, ui: &mut egui::Ui) {
        self.import.publish_activity(ui.ctx(), &mut self.activity);
        self.activity.receive(ui.ctx());
        self.activity
            .observe(activity::Origin::Edits, self.sidecars.warnings());
        if self.sidecars.warning().is_some()
            && self.sidecars.can_retry()
            && widgets::button(ui, "Retry saving edits", false, egui::Vec2::ZERO).clicked()
        {
            self.sidecars.retry();
        }
        self.activity.button(ui);
        self.activity.status(ui);
    }

    /// Apply a tile click from the last frame before anything reads the
    /// selection, so the photo it selects is laid out before it is planned.
    fn apply_tile_selection(&mut self) -> bool {
        let Some(request) = self.comparison_selection.take() else {
            return false;
        };
        let clicked = request.path.clone();
        let selection_changed = self.edit_selection.apply_viewport(
            request,
            self.preferences.value.multi_edit_limit,
            &self.viewport_selection,
        );
        timing::emit("viewport.selection.applied", || {
            serde_json::json!({"source":clicked,"photo":foveonic::diagnostics::photo_id(&clicked),
                "changed":selection_changed,"targets":self.edit_selection.paths()})
        });
        self.sync_multi_edit();
        let active = if self.edit_selection.contains(&clicked) {
            Some(clicked)
        } else if self
            .selected
            .as_deref()
            .is_some_and(|path| self.edit_selection.contains(path))
        {
            self.selected.clone()
        } else {
            self.edit_selection.paths().first().cloned()
        };
        if let Some(path) = active.filter(|path| self.selected.as_ref() != Some(path)) {
            self.select(path, false);
        }
        true
    }
    /// Whether an armed framing tool can work: photos show their current
    /// final photograph. It needs no selection, since Crop and Rotate are
    /// worked directly on one photo at a time.
    fn framing_preview_active(&self) -> bool {
        photo_tools::framing(&self.context) && self.framing_condition()
    }
    /// Photos show their current final photograph, which is what gets framed.
    fn framing_condition(&self) -> bool {
        self.output == "final"
            && self.before.active == editor::Rendition::Current
            && !self.comparison.requested()
    }
    /// Whether this displayed photo shows the armed framing tool.
    pub(crate) fn frames(&self, path: &std::path::Path) -> bool {
        self.framing_preview_active()
            && self.viewport_selection.iter().any(|shown| shown == path)
            && self.multi_edit.settings(path).is_some()
    }

    /// A photo's unrotated frame, from its drawn image or its metadata.
    fn camera_extent(&self, path: &std::path::Path) -> Option<[u32; 2]> {
        self.photo_layers(path)[0]
            .map(worker::RenderResult::camera_extent)
            .or_else(|| Some(self.multi_edit.metadata(path)?.record.extent.shown()))
    }

    /// The tool bar's Crop and Rotate menus act on the editing selection, as
    /// every control outside the photo does. Each photo keeps its own ratio and
    /// is fitted within its own frame.
    fn photo_toolbar(&mut self, ui: &mut egui::Ui) -> bool {
        let framing = self.framing_condition();
        let targets: Vec<_> = self
            .edit_selection
            .paths()
            .iter()
            .filter_map(|path| {
                let settings = self.multi_edit.settings(path)?;
                Some((
                    path.clone(),
                    settings.crop,
                    settings.rotation,
                    self.camera_extent(path)?,
                ))
            })
            .collect();
        let marked = targets
            .first()
            .map(|(_, crop, ..)| crop.aspect)
            .filter(|aspect| targets.iter().all(|(_, crop, ..)| crop.aspect == *aspect));
        let Some(chosen) = photo_tools::show(
            ui,
            marked,
            // A menu choice reaches every editing target or none, so it waits
            // until all of them have loaded.
            framing
                && !self.viewport_selection.is_empty()
                && targets.len() == self.edit_selection.paths().len(),
            &mut self.preferences.value.crop_ratios,
            &mut self.preferences.value.loupe,
        ) else {
            return false;
        };
        let mut changed = false;
        for (path, mut crop, mut rotation, camera) in targets {
            match chosen {
                photo_tools::Framing::Crop(action) => {
                    crop_tool::apply(action, &mut crop, rotation.extent(camera));
                }
                photo_tools::Framing::ResetRotation => rotation.reset(&mut crop),
            }
            changed |= self.edit_framing(&path, crop, rotation);
        }
        changed
    }
    /// Draw `section`. The Editing section draws the selected photo's settings
    /// and pushes its edits for the editing selection.
    fn section_body(&mut self, ui: &mut egui::Ui, section: Section) -> bool {
        // With several photos edited, the navigator and scopes keep their size
        // and say why they are empty, so the sections below do not move.
        let several = self.multi_edit.multiple();
        let unavailable = several.then_some(editor::ONE_PHOTO_ONLY);
        match section {
            Section::Navigator => {
                let mapping = self.displayed_mapping();
                let texture = self
                    .navigator_source()
                    .filter(|_| !several)
                    .map(|frame| self.navigator.image(frame, mapping));
                let preview = self
                    .selected
                    .as_ref()
                    .filter(|_| !several)
                    .and_then(|p| self.browser.thumbnail(p));
                let viewport = self.viewports.view_mut(self.selected.as_deref());
                viewport.zoom_snap = self.preferences.value.zoom_snap;
                ui.add_enabled_ui(!several, |ui| {
                    viewport.navigator(ui, texture, preview.as_ref(), unavailable);
                });
                self.preferences.value.zoom_snap = viewport.zoom_snap;
                false
            }
            Section::Scopes => {
                ui.add_enabled_ui(!several, |ui| {
                    scopes::controls(
                        ui,
                        &mut self.preferences.value.scope,
                        &mut self.preferences.value.scope_viewport,
                    );
                    scopes::show(
                        ui,
                        self.preferences.value.scope,
                        self.scope_snapshot
                            .as_ref()
                            .filter(|_| !several)
                            .map(|snapshot| &snapshot.data),
                        self.scope_images.as_mut(),
                        unavailable.unwrap_or(scopes::WAITING),
                    );
                });
                false
            }
            Section::Editing => {
                let mut changed = false;
                ui.add_enabled_ui(
                    self.selection_loaded()
                        && !self.edit_selection.paths().is_empty()
                        && self.multi_edit.editable_ready(),
                    |ui| {
                        let summary = self
                            .selected
                            .as_deref()
                            .map(|path| self.browser.summary(path));
                        let metadata = self.selected_metadata();
                        let family = self.selected_family();
                        let placeholder = Settings::default();
                        let settings = self
                            .selected
                            .as_deref()
                            .and_then(|path| self.multi_edit.settings(path))
                            .unwrap_or(&placeholder);
                        let exposure_auto_compensation = settings.exposure_auto_compensation;
                        let prevent_color_clipping = settings.prevent_color_clipping;
                        changed = controls::processing(
                            ui,
                            settings,
                            &mut self.range_preview,
                            metadata.as_deref(),
                            summary,
                            &mut self.preferences.value.editing_sections,
                            &mut editor::Menus {
                                exposure_auto_compensation,
                                prevent_color_clipping,
                                family,
                                several_photos: self.multi_edit.multiple(),
                                library: &self.preferences.value.shared.editor,
                                state: &mut self.editor_ui,
                            },
                        );
                    },
                );
                changed
            }
            Section::Metadata => {
                metadata::show(ui, self.selected_metadata().as_deref());
                false
            }
        }
    }
    fn tools(&mut self, ui: &mut egui::Ui) -> bool {
        let _scope = foveonic::diagnostics::scope(foveonic::diagnostics::Category::Ui, "ui.editor");
        let mut changed = false;
        let mut movement = None;
        egui::ScrollArea::vertical()
            .id_salt("tool sections")
            .show(ui, |ui| {
                for section in self.preferences.value.sections.clone() {
                    ui.add_space(sections::SECTION_GAP);
                    ui.push_id(section.title(), |ui| {
                        let collapsed = self.preferences.value.collapsed.contains(&section);
                        let mut response = sections::header(ui, section, collapsed);
                        if section == Section::Navigator {
                            response = help::attach(response, &help::navigator(ui.ctx().os()));
                        }
                        let header = response.rect;
                        if section == Section::Editing {
                            editor::Menus {
                                prevent_color_clipping: self
                                    .selected_settings()
                                    .is_some_and(|settings| settings.prevent_color_clipping),
                                exposure_auto_compensation: self
                                    .selected_settings()
                                    .map(|settings| settings.exposure_auto_compensation)
                                    .unwrap_or_default(),
                                family: self.selected_family().filter(|_| self.selection_loaded()),
                                several_photos: self.multi_edit.multiple(),
                                library: &self.preferences.value.shared.editor,
                                state: &mut self.editor_ui,
                            }
                            .header(ui, editor::Scope::All, header);
                        }
                        if response.clicked() {
                            self.preferences.value.toggle(section);
                        }
                        if !self.preferences.value.collapsed.contains(&section) {
                            ui.add_space(6.);
                            changed |= egui::Frame::new()
                                .inner_margin(egui::Margin::symmetric(
                                    sections::CONTENT_HORIZONTAL_PADDING,
                                    0,
                                ))
                                .show(ui, |ui| self.section_body(ui, section))
                                .inner;
                        }
                        if let Some((source, after)) = sections::drop(ui, header) {
                            movement = Some((source, section, after));
                        }
                    });
                }
            });
        if let Some((source, target, after)) = movement {
            self.preferences.value.move_section(source, target, after);
        }
        changed |= self.apply_editor_actions(ui.ctx());
        changed
    }
    fn displayed_mapping(&self) -> viewport::Mapping {
        self.mapping_for(self.active_image())
    }
    /// How a photo's image is mapped for display. The chosen channel and
    /// comparison apply only once the image shows the chosen output: an image
    /// of an older request would show its samples with the wrong meaning.
    fn mapping_for(&self, image: Option<&worker::RenderResult>) -> viewport::Mapping {
        if self.before.active != editor::Rendition::Current {
            return viewport::Mapping::normal(-1);
        }
        let shows_output = image.is_some_and(|image| image.request.output == self.output);
        let channel = if shows_output { self.channel } else { -1 };
        let has_pair = shows_output && image.is_some_and(|image| image.comparison.is_some());
        let mut mapping = self.comparison.mapping(channel, has_pair);
        if let Some(image) = image {
            let description = image.texture.description();
            if matches!(description.space, foveonic::image::Space::LinearRgb(_)) {
                mapping.signal_scale = 4095. / description.linear_white as f32;
            }
        }
        mapping
    }
    fn central(&mut self, ui: &mut egui::Ui) -> bool {
        let shown_pair = self
            .active_image()
            .map(|frame| (frame.request.output.clone(), frame.comparison.is_some()));
        let _scope =
            foveonic::diagnostics::scope(foveonic::diagnostics::Category::Ui, "ui.viewport");
        let mut changed = false;
        let pair_width = 2. * widgets::ControlSize::Medium.side()
            + widgets::MEDIUM_CONTROL_GAP
            + 2. * f32::from(widgets::BUTTON_GROUP_MARGIN);
        // The arrangement switch appears beside the background switch while
        // several photographs are displayed.
        let arranged = self.multi_photo_overview();
        let trailing_width = if arranged {
            2. * pair_width + ui.spacing().item_spacing.x
        } else {
            pair_width
        };
        let placeholder = Settings::default();
        let settings = self
            .selected
            .as_deref()
            .and_then(|path| self.multi_edit.settings(path))
            .unwrap_or(&placeholder);
        let metadata = self.selected_metadata();
        let family = self.selected_family();
        toolbar::row_with_trailing(
            ui,
            trailing_width,
            |ui| {
                changed |=
                    inspect::processing_quality(ui, &mut self.preferences.value.processing_quality);
                widgets::button_group(ui, |ui| {
                    widgets::centered_control_row(ui, |ui| {
                        ui.weak("Inspect");
                        ui.scope(|ui| {
                            changed |= inspect::show(
                                ui,
                                settings,
                                &mut self.output,
                                &mut self.channel,
                                metadata.as_deref(),
                                family,
                            );
                            let requested = self.comparison.show(
                                ui,
                                settings,
                                &self.output,
                                self.channel,
                                metadata.as_deref(),
                                family,
                            );
                            let has_pair =
                                shown_pair.as_ref().is_some_and(|(output, comparison)| {
                                    *output == self.output && *comparison
                                });
                            changed |= requested && (self.busy || !has_pair);
                        });
                    });
                });
            },
            |ui| {
                if arranged {
                    inspect::arrangement(ui, &mut self.preferences.value.equal_viewport_grid);
                }
                inspect::background(ui, &mut self.preferences.value.white_viewport_background);
            },
        );
        if crop_tool::active(ui.ctx()) && !self.framing_preview_active() {
            crop_tool::exit(ui.ctx());
        }
        if rotate_tool::active(ui.ctx()) && !self.framing_preview_active() {
            rotate_tool::exit(ui.ctx());
        }
        let mapping = self.displayed_mapping();
        if mapping.difference_gain > 0. {
            let frame = self.active_image().unwrap();
            let input = frame.comparison.as_ref().unwrap().input;
            let (range, units) = if matches!(
                frame.texture.description().space,
                foveonic::image::Space::ToneMappedRgb(_)
            ) {
                (1., "linear")
            } else if matches!(
                frame.texture.description().space,
                foveonic::image::Space::SensorRgb
                    | foveonic::image::Space::SensorBlue
                    | foveonic::image::Space::CorrectedSensorRgb
                    | foveonic::image::Space::CorrectedSensorBlue
            ) {
                (16383., "codes")
            } else {
                (frame.texture.description().linear_white as f32, "codes")
            };
            ui.add(
                egui::Label::new(format!(
                    "Δ {} − {input} · dark − / gray 0 / light + · ±{:.3} {units} · scopes: output",
                    frame.request.output,
                    range / mapping.difference_gain,
                ))
                .wrap(),
            );
        } else {
            let name = self
                .active_image()
                .map_or("preview", |frame| frame.request.output.as_str());
            let label = if self.comparison.difference {
                Some(format!("Difference pending. Showing {name}."))
            } else if self.comparison.input {
                Some(if mapping.input {
                    let input = self
                        .active_image()
                        .unwrap()
                        .comparison
                        .as_ref()
                        .unwrap()
                        .input;
                    format!("Input · {input} · scopes: output")
                } else {
                    format!("Input pending. Showing {name}.")
                })
            } else if self.active_image().is_some_and(|frame| {
                foveonic::inspection::comparison_input(
                    &frame.artifact.settings,
                    frame.artifact.metadata.record.family,
                    &frame.request.output,
                    Some(&frame.artifact.metadata),
                )
                .is_some()
            }) {
                Some(format!("Output · {name} · scopes: output"))
            } else {
                None
            };
            if let Some(label) = label {
                // Keep one line on both sides so flickering cannot resize the canvas.
                ui.add(egui::Label::new(label).truncate());
            }
        }
        ui.add_space(3.);
        let height =
            (ui.available_height() - information::HEIGHT - ui.spacing().item_spacing.y).max(0.);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_height(height);
                let canvas = egui::Rect::from_min_size(
                    ui.cursor().min,
                    egui::vec2(ui.available_width(), height),
                );
                photo_tools::set_viewport_rect(ui.ctx(), canvas);
                ui.painter().rect_filled(
                    canvas,
                    0.,
                    if self.preferences.value.white_viewport_background {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::BLACK
                    },
                );
                let paths = self.browser_selection.clone();
                self.viewport_selection.clear();
                if self.multi_photo_overview() {
                    changed |= self.comparison_view(ui, &paths);
                } else {
                    self.viewport_selection
                        .extend(self.selected.iter().cloned());
                    if let Some(path) = self.selected.clone() {
                        changed |= self.show_photo(&path, ui);
                        self.before_badge(&path, ui, canvas);
                    } else {
                        self.show_no_photo(ui);
                    }
                }
                changed |= self.pick_on_photo(ui);
                self.show_loupe(ui, mapping);
            },
        );
        let path = self
            .active_image()
            .map(|f| &f.request.path)
            .or(self.selected.as_ref());
        let filename = path
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let summary = path.and_then(|path| self.browser.summary(path).read());
        information::show(ui, summary, &filename, self.viewport().visible_pixels());
        changed
    }

    /// Whether tools may act on this displayed editing photo: it shows its
    /// current final output, without inspection or comparison.
    fn photo_interaction_available(&self, path: &std::path::Path) -> bool {
        let image = self.photo_layers(path)[0];
        let mapping = self.mapping_for(image);
        self.edit_selection.contains(path)
            && self.viewport_selection.iter().any(|shown| shown == path)
            && self.multi_edit.settings(path).is_some()
            && self.before.active == editor::Rendition::Current
            && self.output == "final"
            && !mapping.input
            && mapping.difference_gain == 0.
            && image.is_some_and(|f| {
                !f.request.framing_preview
                    && f.request.path == path
                    && f.request.output == "final"
                    && f.request.rendition == editor::Rendition::Current
            })
    }

    /// Run the pick tools on the photos drawn this frame.
    fn pick_on_photo(&mut self, ui: &egui::Ui) -> bool {
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let tiles: Vec<_> = self
            .viewport_selection
            .iter()
            .filter_map(|path| {
                let (response, uv) = self.viewports.view(Some(path)).pointer(pointer)?;
                // Existing gestures can continue while their render catches up. Start a
                // new pick only from an image that represents the current authored recipe.
                let current = self.photo_layers(path)[0]
                    .zip(self.multi_edit.settings(path))
                    .is_some_and(|(image, settings)| {
                        self.preferences
                            .value
                            .renders_edits(&image.request.settings, settings)
                    });
                Some(photo_tools::PickTile {
                    path: path.clone(),
                    response,
                    uv: uv.filter(|_| current),
                    allowed: self.photo_interaction_available(path),
                })
            })
            .collect();
        let (changed, request) = photo_tools::pick_on_photo(ui, &tiles, self);
        if let Some(request) = request {
            if let Some(image) = self.photo_layers(&request.path)[0] {
                let (id, origin) = (image.request.id, image.origin.clone());
                self.worker.pick_color(request, id, Some(origin));
            }
        }
        changed
    }

    fn show_no_photo(&mut self, ui: &mut egui::Ui) {
        ui.centered_and_justified(|ui| {
            let message = if self.browser.files.is_empty() {
                "Open a folder of X3F photographs"
            } else {
                "No visible photographs"
            };
            ui.label(egui::RichText::new(message).color(
                if self.preferences.value.white_viewport_background {
                    egui::Color32::DARK_GRAY
                } else {
                    egui::Color32::LIGHT_GRAY
                },
            ));
        });
    }
    /// Draw one displayed photo and take the armed framing tool's gesture on
    /// it. Every displayed photo is drawn here, so none is treated differently
    /// for having been selected.
    fn show_photo(&mut self, path: &std::path::Path, ui: &mut egui::Ui) -> bool {
        let target = self.edit_selection.contains(path);
        let framing_active = self.frames(path);
        let crop_active = framing_active && crop_tool::active(ui.ctx());
        let (crop, rotation) = self
            .multi_edit
            .settings(path)
            .map(|settings| (settings.crop, settings.rotation))
            .unwrap_or_default();
        let [image, patch] = self.photo_layers(path);
        let mapping = self.mapping_for(image);
        let framed = image.filter(|frame| framing_active && frame.request.framing_preview);
        let framing = framed.map(|frame| framing::Presentation {
            rotation: rotate_tool::displayed(ui.ctx(), path, rotation),
            native_extent: frame.camera_extent(),
        });
        let native = framed.map(worker::RenderResult::camera_extent);
        let content = image.map(|frame| {
            (
                frame.view(mapping.input).clone(),
                frame.display_extent(mapping.input),
                frame.comparison.as_ref().map(|c| c.texture.clone()),
                frame.diagnostic_identity(mapping.input),
                frame.display_window(false),
            )
        });
        let detail = patch.map(|detail| viewport::ImageLayer {
            texture: detail.texture.clone(),
            coverage: detail.detail_region(),
            identity: detail.diagnostic_identity(false),
        });
        let preview = if content.is_some() {
            None
        } else if target {
            self.browser.preview(path)
        } else {
            self.browser.thumbnail(path)
        }
        .map(|preview| (preview.texture.clone(), preview.native_extent));
        let editing = photo_tools::takes_pointer(ui.ctx());
        let group_target = target && self.edit_selection.paths().len() > 1;
        let (zoom_snap, srgb_target) = (self.preferences.value.zoom_snap, self.srgb_target);
        let viewport = self.viewports.view_mut(Some(path));
        viewport.group_target = group_target;
        viewport.framing = framing;
        viewport.editing = editing;
        viewport.zoom_snap = zoom_snap;
        if let Some((texture, extent, comparison, identity, window)) = content {
            viewport.show(
                ui,
                texture,
                framing.map_or(extent, framing::Presentation::extent),
                comparison,
                mapping,
                srgb_target,
                identity,
            );
            if let Some(layer) = detail {
                viewport.show_region(ui, layer, window, mapping, srgb_target);
            }
        } else if let Some((texture, native_extent)) = preview {
            let crop = if crop_active {
                Default::default()
            } else {
                crop
            };
            viewport.show_preview(ui, &texture, native_extent, crop);
        } else {
            viewport.show_empty(ui);
        }
        let Some(native) = native else {
            return false;
        };
        let viewport = self.viewports.view(Some(path));
        let Some((response, _)) = viewport.pointer(ui.input(|i| i.pointer.interact_pos())) else {
            return false;
        };
        let Some(rectangles) = viewport.image_rectangles() else {
            return false;
        };
        let (mut crop, mut rotation) = (crop, rotation);
        let framed = framing::photo(
            ui,
            &response,
            path,
            rectangles,
            native,
            &mut crop,
            &mut rotation,
        );
        framed && self.edit_framing(path, crop, rotation)
    }
}
impl photo_tools::PickPhotos for App {
    fn settings(&self, path: &std::path::Path) -> Option<&Settings> {
        self.multi_edit.settings(path)
    }
    fn editing(&self) -> &[PathBuf] {
        self.edit_selection.paths()
    }
    fn editable(&self) -> bool {
        self.multi_edit.editable_ready()
    }
    fn edit(&mut self, edits: Vec<multi_edit_controls::Edit>) -> bool {
        self.edit_editing(&multi_edit_runtime::Change::Fields(edits))
    }
}
impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if let Some(smoke) = &mut self.smoke {
            smoke.receive_screenshots();
            smoke.prepare_input(input, ctx);
        }
        timing::pointer_input(input, photo_tools::selects_photos(ctx));
        self.capture_actions(ctx, input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        display_image::free_retired(&self.render_state);
        self.pixels_per_point = ctx.pixels_per_point();
        self.diagnostics.poll(ctx);
        let _update = timing::Span::new(self.view_images.last_request_id().0, "ui_update");
        if let Some(ready) = self.startup_ready.take() {
            foveonic::support::event(
                foveonic::support::Level::Info,
                "startup.ready",
                "Workspace ready",
                serde_json::Value::Null,
            );
            timing::emit(
                "startup",
                || serde_json::json!({"phase":"first_update", "since_constructed_ms": ready.elapsed().as_secs_f64() * 1000.}),
            );
        }
        let began = std::time::Instant::now();
        if timing::enabled() {
            let gap = self
                .last_frame
                .replace(began)
                .map(|last| began.duration_since(last).as_secs_f64() * 1000.);
            timing::native_frame(
                self.active_image().map_or(0, |image| image.request.id.0),
                frame.info().cpu_usage,
                gap,
                self.busy,
            );
        }
        self.receive_folder();
        self.import.update(&mut self.browser);
        photo_tools::source(ctx, self.selected.as_deref());
        photo_tools::displayed(ctx, &self.viewport_selection);
        self.sidecars.receive();
        if self
            .smoke
            .as_ref()
            .is_some_and(smoke::Smoke::preview_pending)
        {
            self.browser.receive(ctx);
        } else {
            self.receive(ctx);
        }
        self.noise_calibration
            .poll(&mut self.preferences.value.noise_profile);
        self.noise_calibration
            .show(ctx, &mut self.preferences.value.noise_profile);
        if self.noise_calibration.take_changed() {
            let selected = self
                .noise_calibration
                .selected(self.preferences.value.noise_profile);
            self.worker
                .cache
                .configure_noise_calibration(selected.as_ref().map(|p| p.signature().to_owned()));
            self.import.set_noise_calibration(selected);
            self.browser.invalidate_previews();
            self.previews.invalidate();
        }
        let tile_selected = self.apply_tile_selection();
        self.smoke_tick(ctx, frame.info().cpu_usage);
        automation::begin_frame(ctx);
        editor::advanced_color::sync_photo(ctx, self.selected.as_deref());
        let toolbar_changed = egui::Panel::top("toolbar")
            .show(ui, |ui| self.toolbar(ui))
            .inner;
        let capture_action = application_settings::show(
            ui,
            &mut self.settings_open,
            &mut self.preferences.value,
            &self.worker.cache,
            self.display_target.managed(),
            self.worker.memory_status(),
            &mut self.diagnostics,
        );
        if let Some(action) = capture_action {
            let result = match action {
                diagnostics::Action::Start(mode) => {
                    let state = self.diagnostic_state();
                    self.diagnostics
                        .start(mode, serde_json::json!({"entry":"manual"}))
                        .map(|()| self.diagnostics.set_start_state(state))
                }
                diagnostics::Action::Mark(label) => {
                    self.diagnostics.mark(
                        &label,
                        serde_json::json!({"source":self.selected,"revision":self.view_images.last_request_id()}),
                    );
                    Ok(())
                }
                diagnostics::Action::StopSave(directory) => {
                    let state = self.diagnostic_state();
                    self.diagnostics.set_end_state(state);
                    self.diagnostics.stop_manual_to(directory)
                }
            };
            if let Err(error) = result {
                self.diagnostics.fail(error);
            }
        }
        application_settings::adaptive(ctx, &mut self.preferences.value);
        let mut select = None;
        let screenshot = smoke::screenshot_active().then(smoke::screenshot_recipe);
        let organizer_minimum = browser::minimum_panel_width(&ctx.global_style());
        let organizer_limit =
            (ui.available_rect_before_wrap().width() - 540.).clamp(organizer_minimum, 650.);
        let mut organizer_frame = egui::Frame::side_top_panel(&ctx.global_style());
        organizer_frame.inner_margin.bottom = 0;
        egui::Panel::left("organizer")
            .frame(organizer_frame)
            .default_size(
                screenshot
                    .as_ref()
                    .map_or(230., |recipe| recipe.organizer_width),
            )
            .size_range(organizer_minimum..=organizer_limit)
            .resizable(true)
            .show(ui, |ui| {
                egui::Panel::bottom("browser progress")
                    .frame(egui::Frame::NONE)
                    .exact_size(information::HEIGHT)
                    .show(ui, |ui| {
                        progress::show(
                            ui,
                            self.worker.progress.snapshot(),
                            !smoke::screenshot_active(),
                        );
                    });
                let browser_focus = ui.make_persistent_id("organizer focus");
                self.browser.sort = self.preferences.value.browser_sort;
                self.browser.show_ratings = self.preferences.value.browser_show_ratings;
                self.browser
                    .header(ui, &mut self.preferences.value.organizer, browser_focus);
                ui.separator();
                select = self.browser.organizer(
                    ui,
                    self.selected.as_deref(),
                    self.preferences.value.organizer,
                );
                self.preferences.value.browser_sort = self.browser.sort;
                self.preferences.value.browser_show_ratings = self.browser.show_ratings;
            });
        let actions_changed = self.dispatch_actions(ctx);
        let mut changed = actions_changed || toolbar_changed;
        self.sync_browser_selection();
        if self
            .selected
            .as_deref()
            .is_some_and(|path| !self.edit_selection.contains(path))
        {
            if let Some(path) = self.edit_selection.paths().first().cloned() {
                self.select(path, false);
            }
        }
        // Apply selection before the viewport draws, so a newly selected photo
        // is laid out, and its visible region known, before it is planned.
        let selection_applied = if std::mem::take(&mut self.browser.clear_selection) {
            self.clear_selection();
            true
        } else if let Some(selection) = select {
            let path = if self.edit_selection.contains(&selection.path) {
                selection.path
            } else {
                self.edit_selection
                    .paths()
                    .first()
                    .cloned()
                    .unwrap_or(selection.path)
            };
            self.select(path, selection.preserve_viewport);
            true
        } else {
            false
        };
        self.sync_multi_edit();
        self.note_selection_ready();
        self.multi_edit.begin_panel(ctx);
        let tools_limit =
            (ui.available_rect_before_wrap().width() - 240.).clamp(TOOLS_MIN_WIDTH, 600.);
        let settings_panel = egui::Panel::right("settings")
            .default_size(
                screenshot
                    .as_ref()
                    .map_or(TOOLS_DEFAULT_WIDTH, |recipe| recipe.tools_width),
            )
            .size_range(TOOLS_MIN_WIDTH..=tools_limit)
            .resizable(true)
            .show(ui, |ui| {
                changed |= self.tools(ui);
            });
        automation::panel(settings_panel.response.rect);
        let edits = multi_edit_controls::finish(ctx);
        if !edits.is_empty() {
            // Controls drew the settings before these edits.
            ctx.request_repaint();
        }
        if self.multi_edit.editable_ready() {
            changed |= self.edit_editing(&multi_edit_runtime::Change::Fields(edits));
        }
        let mut viewport_frame = egui::Frame::central_panel(&ctx.global_style());
        // The information row owns its vertical spacing down to the window edge.
        viewport_frame.inner_margin.bottom = 0;
        egui::CentralPanel::default()
            .frame(viewport_frame)
            .show(ui, |ui| {
                changed |= self.central(ui);
            });
        self.browser.finish_previews();
        if photo_tools::take_view_change(ctx) {
            self.viewport_mut().reset();
            changed = true;
        }
        self.preferences.value.direct_color = editor::direct_color::configuration(ctx);
        // The values follow a drag every frame. Their files wait for its end.
        let editing = ctx.input(sidecars::edit_in_progress);
        // Every control has drawn by now, so this frame's changes take effect in it.
        if let Some(previous) = self.preferences.commit(editing) {
            changed |= self.apply_settings_change(ctx, &previous);
        }
        // A tile click this frame selects next frame; it must not leave Before now.
        let tile_clicked = self.comparison_selection.is_some();
        if changed && !selection_applied && !tile_selected && !tile_clicked {
            self.exit_before();
        }
        self.update_display_motion(ctx);
        self.submit_photos();
        if let Some(paths) = self.browser.take_prefetch_order(self.selected.as_deref()) {
            self.worker
                .cache
                .prefetch_window(paths, self.selected.clone());
        }
        self.editor_ui
            .dialog(ctx, &mut self.preferences.value.shared.editor);
        let support_photo = (self.selected.clone(), self.view_images.last_request_id());
        let source_changed = self
            .support_photo
            .as_ref()
            .is_none_or(|previous| previous.0 != self.selected);
        if self.support_photo.as_ref() != Some(&support_photo) {
            self.support_photo = Some(support_photo);
            self.support_context_due = Some(std::time::Instant::now() + SUPPORT_CONTEXT_DELAY);
            ctx.request_repaint_after(SUPPORT_CONTEXT_DELAY);
        }
        let opened = self.activity.is_open() && !self.support_log_open;
        if source_changed
            || opened
            || self
                .support_context_due
                .is_some_and(|due| std::time::Instant::now() >= due)
        {
            foveonic::support::update_context(
                "preferences",
                self.preferences.value.support_context(),
            );
            foveonic::support::update_context(
                "requested_workspace",
                serde_json::json!({
                    "source":self.selected.as_deref().map(crate::support::path),"revision":self.view_images.last_request_id(),
                    "settings":self.selected_settings().map(foveonic::support::settings_snapshot),"range_preview":self.range_preview,"quality":self.preferences.value.processing_quality,"output":self.output,
                }),
            );
            self.support_context_due = None;
        }
        self.support_log_open = self.activity.is_open();
        self.activity.show(ctx);
        self.update_scopes();
        self.smoke_check_scope_retention();
        self.smoke_check_settings_applied();
        self.smoke_multi_check_pick_cursor(ctx);
        self.sync_busy();
        self.sync_browser_thumbnails();
        let mapping = self.displayed_mapping();
        let active = self.active_key();
        let frame = active
            .as_ref()
            .and_then(|(key, origin)| self.view_images.whole(key, origin.as_ref()));
        // Previews and the navigator draw on the display's device from this
        // thread, so they ask the gate here before starting: previews run
        // ahead of need, the navigator is auxiliary.
        let [previews_held, navigator_held] = [Priority::Speculative, Priority::Auxiliary]
            .map(|tier| self.busy || self.gpu_held(tier));
        self.previews.update(frame, previews_held, ctx);
        let navigator_source = frame.filter(|_| !self.multi_edit.multiple());
        self.navigator
            .update(navigator_source, mapping, navigator_held, ctx);
        self.update_memory();
        self.sidecars.commit(editing);
    }
}
/// How long the support log waits for settings and the photo to stop changing.
const SUPPORT_CONTEXT_DELAY: std::time::Duration = std::time::Duration::from_millis(500);
fn multi_photo_overview(paths: &[PathBuf], active: Option<&std::path::Path>) -> bool {
    paths.len() > 1 && active.is_some_and(|active| paths.iter().any(|path| path == active))
}
fn main() -> std::process::ExitCode {
    let guard = support::initialize();
    let result = run();
    if let Err(error) = &result {
        foveonic::support::report_error("application.run", error, Default::default());
        let message = format!(
            "{error}\n\nSupport logs: {}",
            guard.log_directory().display()
        );
        #[cfg(target_os = "windows")]
        show_startup_error(&message);
        #[cfg(not(target_os = "windows"))]
        eprintln!("{message}");
    }
    let success = result.is_ok() && !support::startup_failed();
    support::shutdown(guard, success);
    if success {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(target_os = "windows")]
fn show_startup_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let text: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "Foveonic".encode_utf16().chain(Some(0)).collect();
    // The pointers remain valid for the duration of this synchronous call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn run() -> eframe::Result {
    let startup_began = std::time::Instant::now();
    timing::configure().map_err(eframe::Error::AppCreation)?;
    let mut path = None;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--help" => {
                println!("foveonic-gui [X3F_OR_FOLDER]");
                return Ok(());
            }
            _ => {
                if path.is_some() || arg.starts_with('-') {
                    let message = format!("Unexpected argument: {arg}");
                    return Err(eframe::Error::AppCreation(
                        std::io::Error::new(std::io::ErrorKind::InvalidInput, message).into(),
                    ));
                }
                path = Some(PathBuf::from(arg));
            }
        }
    }
    let startup_observations = startup::Observations::new(startup_began);
    foveonic::support::update_context(
        "startup_request",
        serde_json::json!({"source":path.as_deref().map(|path|path.to_string_lossy())}),
    );
    startup_observations.record(
        "startup.entry_to_arguments",
        startup_began,
        std::time::Instant::now(),
    );
    let startup_capture = startup::Capture::new(startup_observations.clone())
        .map_err(|error| eframe::Error::AppCreation(error.into()))?;
    let options_began = std::time::Instant::now();
    let setup = egui_wgpu::WgpuSetupCreateNew {
        #[cfg(target_os = "windows")]
        instance_descriptor: foveonic::gpu_instance_descriptor(),
        device_descriptor: Arc::new(|adapter| wgpu::DeviceDescriptor {
            label: Some("Shared GUI/image device"),
            required_features: foveonic::gpu_device_features(adapter.features()),
            required_limits: adapter.limits(),
            memory_hints: foveonic::gpu_memory_hints(&adapter.get_info()),
            ..Default::default()
        }),
        ..egui_wgpu::WgpuSetupCreateNew::without_display_handle()
    };
    let background = std::env::var_os("FOVEONIC_GUI_SCENARIO_BACKGROUND").is_some();
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id(preferences::DESKTOP_ID)
        .with_inner_size(if smoke::screenshot_active() {
            smoke::screenshot_recipe().window_size
        } else {
            [1440., 1000.]
        })
        .with_min_inner_size([1000., 600.]);
    // macOS takes the Dock icon, with its dark appearance, from the app bundle.
    // An empty icon tells eframe not to replace it with egui's own.
    #[cfg(target_os = "macos")]
    {
        viewport = viewport.with_icon(egui::IconData::default());
    }
    #[cfg(not(target_os = "macos"))]
    {
        viewport = viewport.with_icon(icon::window_icon());
    }
    if background {
        viewport = viewport
            .with_active(false)
            .with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    #[cfg(target_os = "macos")]
    let event_loop_builder = background.then(|| {
        Box::new(|builder: &mut eframe::EventLoopBuilder<_>| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        }) as eframe::EventLoopBuilderHook
    });
    #[cfg(not(target_os = "macos"))]
    let event_loop_builder = None;
    let workspace_viewport = Arc::new(std::sync::Mutex::new(None));
    let surface_gate = display::SurfaceGate::default();
    let options = eframe::NativeOptions {
        window_builder: Some({
            let workspace = workspace_viewport.clone();
            Box::new(move |viewport| {
                *workspace.lock().unwrap() = Some(viewport.clone());
                startup::compact_window(viewport)
            })
        }),
        renderer: eframe::Renderer::Wgpu,
        // eframe would otherwise name its storage folder after the window ID.
        persistence_path: preferences::storage_directory().map(|d| d.join("app.ron")),
        viewport,
        event_loop_builder,
        wgpu_options: display::configure(
            egui_wgpu::WgpuConfiguration {
                wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
                on_paint_stage: Some({
                    let observations = startup_observations.clone();
                    Arc::new(move |value| observations.paint(value))
                }),
                on_surface_status: {
                    let observations = startup_observations.clone();
                    let upstream = egui_wgpu::WgpuConfiguration::default().on_surface_status;
                    Arc::new(move |status| {
                        if matches!(status, wgpu::CurrentSurfaceTexture::Occluded) {
                            observations.occluded();
                        }
                        upstream(status)
                    })
                },
                on_setup_stage: timing::requested_mode().map(|_| {
                    let observations = startup_observations.clone();
                    Arc::new(move |value| observations.setup(value))
                        as Arc<dyn Fn(egui_wgpu::SetupTiming) + Send + Sync>
                }),
                ..Default::default()
            },
            &surface_gate,
        ),
        ..Default::default()
    };
    startup_observations.record(
        "startup.window_options",
        options_began,
        std::time::Instant::now(),
    );
    foveonic::support::event(
        foveonic::support::Level::Info,
        "startup.graphics",
        "Creating native window and GPU device",
        serde_json::Value::Null,
    );
    eframe::run_native(
        preferences::APP_NAME,
        options,
        Box::new(move |cc| {
            let workspace = workspace_viewport
                .lock()
                .unwrap()
                .take()
                .expect("native workspace viewport");
            Ok(Box::new(startup::Startup::new(
                cc,
                path,
                startup_capture,
                startup_observations,
                workspace,
                surface_gate,
            )?))
        }),
    )
}
/// Headless test frames have no renderer to upload egui's texture changes to.
#[cfg(test)]
trait DiscardTextures {
    fn discard_textures(self) -> Self;
}
#[cfg(test)]
impl DiscardTextures for egui::FullOutput {
    fn discard_textures(mut self) -> Self {
        self.textures_delta.clear();
        self
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn restored_recipes_normalize_unavailable_inspection_before_rendering() {
        let settings = foveonic::render::Settings::new("Sunlight", "Standard");
        let mut output = "noise.layers".to_owned();
        let mut channel = 2;
        super::inspect::normalize(
            &settings,
            &mut output,
            &mut channel,
            None,
            Some(foveonic::source::ProcessingFamily::Merrill),
        );
        assert_eq!((&*output, channel), ("final", -1));
        output = "calibration.layers".into();
        channel = 1;
        super::inspect::normalize(
            &settings,
            &mut output,
            &mut channel,
            None,
            Some(foveonic::source::ProcessingFamily::Merrill),
        );
        assert_eq!((&*output, channel), ("calibration.layers", 1));
    }
}
