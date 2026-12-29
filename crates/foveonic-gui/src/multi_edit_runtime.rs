//! Owns bounded photo settings and images with independent editing selection and render demand.

use crate::{
    browser::Summary,
    editor::Scope,
    multi_edit_controls::{self, Camera},
};
#[path = "sidecars.rs"]
pub(crate) mod sidecars;
use foveonic::{
    render::{
        controls::{self, Entries, Skipped, Why},
        Recipe,
    },
    source::{Metadata, MetadataSummary, SourceOrigin},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

#[cfg(test)]
const SHARPEN_AMOUNT: &str = foveonic::render::Sharpening::CAMERA_AMOUNT.id;

/// Answers a photo's summary, which the browser reads.
pub type SummaryOf<'a> = &'a dyn Fn(&Path) -> Option<&'a MetadataSummary>;

/// What an edit did to its photos.
#[derive(Default)]
pub struct Edited {
    pub changed_previews: Vec<PathBuf>,
    /// Values photos did not take, keeping their own.
    pub kept: Vec<Kept>,
}

impl Edited {
    fn replace(&mut self, path: &Path, photo: &mut Photo, settings: Recipe) {
        if !crate::rendering::matching::same_recipe(photo.settings.as_ref().unwrap(), &settings) {
            self.changed_previews.push(path.to_owned());
        }
        photo.set_settings(settings);
    }

    pub fn render_changed(&self) -> bool {
        !self.changed_previews.is_empty()
    }
}

/// A value a photo did not take, keeping its own.
pub type Kept = (PathBuf, Skipped);

/// Tells which values photos did not take because their camera lacks the
/// option or takes another range, one sentence for each value, counting each
/// photo once. A control a family does not offer is not mentioned: its
/// photos never show it.
pub fn kept_message(kept: &[Kept]) -> Option<String> {
    let mut photos = BTreeMap::<_, BTreeSet<_>>::new();
    for (path, skipped) in kept {
        if !skipped.why.reported() {
            continue;
        }
        let value = match &skipped.value {
            serde_json::Value::String(text) => foveonic::render::option_label(text).to_owned(),
            // A whole value, such as a curve, means nothing written out.
            serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
                "the pasted value".to_owned()
            }
            value => value.to_string(),
        };
        let why = match &skipped.why {
            Why::Invalid(why) => format!("{why} on"),
            _ => "is not available on".to_owned(),
        };
        // Sentences follow the table's order, as the panel shows controls.
        let place = controls::CONTROLS
            .iter()
            .position(|control| control.id == skipped.id);
        photos
            .entry((place, skipped.label().to_owned(), value, why))
            .or_default()
            .insert(path);
    }
    let sentences: Vec<_> = photos
        .into_iter()
        .map(|((_, label, value, why), paths)| {
            let photos = paths.len();
            let (photos, whose) = if photos == 1 {
                ("1 photo".to_owned(), "its camera")
            } else {
                (format!("{photos} photos"), "their cameras")
            };
            format!("Kept the current {label} on {photos}: {value} {why} {whose}.")
        })
        .collect();
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// Says that an opening photo's settings render As Shot's color mode as
/// Standard in place of the mode its file recorded, when they do.
fn standard_color_mode_message(
    path: &Path,
    settings: &Recipe,
    record: &MetadataSummary,
) -> Option<String> {
    let as_shot = settings.color_mode == foveonic::render::AS_SHOT
        && foveonic::render::family(record.family).color_mode_active(settings);
    if !as_shot || !foveonic::render::standard_replaces_recorded_color_mode(record) {
        return None;
    }
    let path = path.display();
    Some(match record.choices.color_mode.shown() {
        Some(recorded) => format!(
            "{path}: As Shot color mode uses Standard in place of the recorded {recorded}, which the camera does not offer"
        ),
        None => format!("{path}: As Shot color mode uses Standard because the file records no mode the camera names"),
    })
}

#[derive(Default)]
struct Photo {
    settings: Option<Recipe>,
    metadata: Option<Arc<Metadata>>,
    origin: Option<SourceOrigin>,
    defaults: Option<Recipe>,
    shadow: Option<(Recipe, [f32; 3])>,
}

impl Photo {
    fn set_settings(&mut self, settings: Recipe) {
        self.settings = Some(settings);
        self.prepare_defaults();
    }

    fn prepare_defaults(&mut self) {
        self.defaults = self
            .settings
            .as_ref()
            .zip(self.metadata.as_deref())
            .and_then(|(settings, metadata)| {
                foveonic::render::editing_defaults(settings, metadata).ok()
            });
    }

    fn record<'a>(&'a self, summary: Option<&'a MetadataSummary>) -> Option<&'a MetadataSummary> {
        self.metadata.as_ref().map(|m| &m.record).or(summary)
    }

    fn camera(&self, summary: Option<&MetadataSummary>) -> Option<Camera> {
        let record = self.record(summary)?;
        if !foveonic::render::family(record.family).editing_available(self.metadata.as_deref()) {
            return None;
        }
        Some(match &self.metadata {
            Some(metadata) => Camera::Full(metadata.clone()),
            None => Camera::Summary(Box::new(record.clone())),
        })
    }

    fn numeric_settings(&self, record: Option<&MetadataSummary>) -> Recipe {
        let mut values = foveonic::render::numeric_settings(
            self.settings.as_ref().unwrap(),
            record,
            self.defaults.as_ref(),
        );
        if values.dehaze.shadow.is_none() {
            values.dehaze.shadow = self.estimate();
        }
        values
    }

    fn edit_values(&self, summary: Option<&MetadataSummary>) -> serde_json::Value {
        let mut values = self.numeric_settings(self.record(summary));
        // Only edited controls are copied back. Leaving Auto without an estimate
        // starts from the manual color, which must never appear as a measurement.
        values.dehaze.shadow = values
            .dehaze
            .shadow
            .or_else(|| foveonic::render::DehazeControls::default().shadow);
        serde_json::to_value(values).expect("numeric settings serialize")
    }

    fn check_source(&mut self, current: Option<&SourceOrigin>) {
        if let (Some(current), Some(previous)) = (current, self.origin.as_ref()) {
            if current != previous {
                *self = Self {
                    settings: self.settings.take(),
                    ..Default::default()
                };
            }
        }
    }

    fn estimate(&self) -> Option<[f32; 3]> {
        let (basis, color) = self.shadow.as_ref()?;
        self.settings
            .as_ref()?
            .same_shadow_inputs(basis)
            .then_some(*color)
    }
}

/// One change to each target photo's settings.
pub enum Change {
    /// Field edits from the panel and tools.
    Fields(Vec<multi_edit_controls::Edit>),
    Frame(controls::Framing),
    /// A quarter turn, which turns the crop with the photo.
    Turn {
        clockwise: bool,
    },
    /// Control entries from a pasted recipe, a preset, a reset or a default,
    /// which each photo takes as far as its camera offers them. A scope
    /// limits them to the controls it holds for each photo's family.
    Apply {
        entries: Entries,
        within: Option<Scope>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interaction {
    Command,
    Drag,
}

impl Interaction {
    pub fn pointer(ctx: &eframe::egui::Context) -> Self {
        if ctx.input(|input| input.pointer.primary_down() || input.pointer.primary_released()) {
            Self::Drag
        } else {
            Self::Command
        }
    }
}

#[derive(Default)]
struct Gesture {
    originals: BTreeMap<PathBuf, Box<Recipe>>,
    // A cancelled or interrupted press cannot start another edit until release.
    interrupted: bool,
}

#[derive(Default)]
pub struct Runtime {
    gesture: Gesture,
    editing_paths: Vec<PathBuf>,
    /// Photos the viewport draws. Their settings are loaded so they can render.
    viewport: Vec<PathBuf>,
    // Several settings and frame snapshots make each photo large. Keep map
    // insertion and balancing from moving those records through the stack.
    photos: BTreeMap<PathBuf, Box<Photo>>,
    recent: Vec<PathBuf>,
}
impl Runtime {
    fn targets(&self) -> impl Iterator<Item = &Photo> {
        self.editing_paths
            .iter()
            .map(|path| self.photos[path].as_ref())
    }
    pub fn selected(&mut self, path: &Path) {
        if self.photos.contains_key(path) {
            self.recent.retain(|old| old != path);
            self.recent.push(path.to_owned());
        }
    }
    pub fn retained_paths(&self) -> Vec<PathBuf> {
        self.photos.keys().cloned().collect()
    }
    /// The loupe inspects a viewport photo: it counts as recently used.
    pub fn view_detail(&mut self, path: Option<&Path>) {
        if let Some(path) = path {
            self.selected(path);
        }
    }
    /// Load settings for the editing selection and every viewport photo, and keep
    /// recent photos as history while the total stays within `limit`. Loaded
    /// photos alone may exceed it; history is then empty.
    pub fn sync(
        &mut self,
        paths: &[PathBuf],
        viewport: &[PathBuf],
        limit: usize,
        sidecars: &mut sidecars::Session,
    ) -> bool {
        let loaded = loaded_paths(paths, viewport);
        let limit = limit.max(loaded.len());
        if self.editing_paths == paths && self.viewport == viewport && self.photos.len() <= limit {
            return false;
        }
        self.finish_drag(sidecars);
        self.editing_paths = paths.to_vec();
        self.viewport = viewport.to_vec();
        for path in &loaded {
            self.photos.entry(path.clone()).or_default();
            if !self.recent.contains(path) {
                self.recent.push(path.clone());
            }
        }
        while self.photos.len() > limit {
            let Some(index) = self.recent.iter().position(|path| !loaded.contains(path)) else {
                break;
            };
            let path = self.recent.remove(index);
            self.photos.remove(&path);
        }
        let missing = loaded
            .iter()
            .filter(|path| self.photos[*path].settings.is_none())
            .cloned()
            .collect::<Vec<_>>();
        sidecars.resolve_settings(&missing);
        true
    }
    /// Load resolved settings once each photo's summary is read, opened for
    /// the family it gives.
    pub fn resolve<'a>(
        &mut self,
        summary: impl Fn(&Path) -> Summary<'a>,
        sidecars: &mut sidecars::Session,
    ) {
        // Replies for photos no longer held are taken too, and dropped.
        let replies = sidecars.take_resolved(
            |path| !self.photos.contains_key(path) || !matches!(summary(path), Summary::Pending),
            |path| summary(path).read(),
        );
        for reply in replies {
            let Some(photo) = self.photos.get_mut(&reply.path) else {
                continue;
            };
            if photo.settings.is_some() {
                continue;
            }
            let settings = reply.settings;
            if let Some(record) = summary(&reply.path).read() {
                // The person sees Standard's look without being told, so only
                // the support log says the recorded mode was not used.
                if let Some(message) = standard_color_mode_message(&reply.path, &settings, record) {
                    foveonic::support::event(
                        foveonic::support::Level::Warning,
                        "recipe.as_shot_color_mode_replaced",
                        &message,
                        serde_json::json!({"source": reply.path.to_string_lossy()}),
                    );
                }
            }
            photo.set_settings(settings);
        }
    }
    pub fn multiple(&self) -> bool {
        self.editing_paths.len() > 1
    }
    pub fn ready(&self) -> bool {
        self.targets().all(|photo| photo.settings.is_some())
    }
    pub fn can_sample(&self) -> bool {
        !self.editing_paths.is_empty()
            && self
                .targets()
                .all(|photo| photo.settings.is_some() && photo.camera(None).is_some())
    }
    /// Smoke checks wait for preparation, even when an individual edit can start earlier.
    pub fn defaults_prepared(&self) -> bool {
        self.ready() && self.targets().all(|photo| photo.defaults.is_some())
    }
    #[cfg(test)]
    fn numeric_snapshots(&self) -> Vec<Recipe> {
        self.targets()
            .map(|photo| photo.numeric_settings(photo.metadata.as_ref().map(|m| &m.record)))
            .collect()
    }
    pub fn settings(&self, path: &Path) -> Option<&Recipe> {
        self.photos.get(path)?.settings.as_ref()
    }
    pub fn control_value(
        &self,
        path: &Path,
        pointer: &str,
        summary: Option<&MetadataSummary>,
    ) -> Option<f64> {
        let photo = self.photos.get(path)?;
        photo.settings.as_ref()?;
        photo.edit_values(summary).pointer(pointer)?.as_f64()
    }
    /// Start collecting the editing panel's edits, with what its controls need
    /// to know about every editing photo.
    pub fn begin_panel(&self, ctx: &eframe::egui::Context, summary_of: SummaryOf<'_>) {
        crate::editor::advanced_color::sync_selection(ctx, &self.editing_paths);
        let targets = self
            .editing_paths
            .iter()
            .map(|path| {
                let photo = &self.photos[path];
                let settings = photo.settings.as_ref()?;
                let camera = photo.camera(summary_of(path));
                let numeric = photo.numeric_settings(camera.as_ref().map(Camera::record));
                let mut target =
                    multi_edit_controls::Target::new(path.clone(), settings.clone(), &numeric);
                target.camera = camera;
                target.automatic = controls::CONTROLS
                    .iter()
                    .filter_map(|control| {
                        let (on, value) = control.automatic_number(
                            settings,
                            target.camera.as_ref()?.record(),
                            photo.defaults.as_ref(),
                        )?;
                        Some((
                            control.id.to_owned(),
                            multi_edit_controls::AutomaticValue {
                                on,
                                value: value.map(f64::from),
                            },
                        ))
                    })
                    .collect();
                Some(Arc::new(target))
            })
            .collect::<Option<Vec<_>>>();
        multi_edit_controls::begin(ctx, targets.unwrap_or_default());
    }
    pub fn record<'a>(
        &'a self,
        path: &Path,
        summary: Option<&'a MetadataSummary>,
    ) -> Option<&'a MetadataSummary> {
        self.photos.get(path)?.record(summary)
    }
    pub fn metadata(&self, path: &Path) -> Option<Arc<Metadata>> {
        let photo = self.photos.get(path)?;
        photo.settings.as_ref()?;
        photo.metadata.clone()
    }
    /// Apply `change` to each photo in `paths`, save what changed and report
    /// whether rendering changed and which values photos kept their own for.
    /// Every photo must have loaded settings.
    fn edit(
        &mut self,
        paths: &[PathBuf],
        change: &Change,
        summary_of: SummaryOf<'_>,
        sidecars: &mut sidecars::Session,
    ) -> Edited {
        self.change(Interaction::Command, paths, change, summary_of, sidecars)
    }

    pub(crate) fn reset(
        &mut self,
        paths: &[PathBuf],
        scope: Scope,
        defaults: Option<&foveonic::render::RecipeDefaults>,
        summary: SummaryOf,
        sidecars: &mut sidecars::Session,
    ) -> foveonic::source::Result<Edited> {
        let baselines = crate::editor::reset_baselines(self, summary, defaults, paths, scope)?;
        let mut result = Edited::default();
        for (path, entries) in paths.iter().zip(baselines) {
            let change = Change::Apply {
                entries,
                within: Some(scope),
            };
            let edited = self.edit(std::slice::from_ref(path), &change, summary, sidecars);
            result.kept.extend(edited.kept);
            result.changed_previews.extend(edited.changed_previews);
        }
        Ok(result)
    }

    pub(crate) fn finish_drag(&mut self, sidecars: &mut sidecars::Session) {
        if self.gesture.originals.is_empty() {
            return;
        }
        self.gesture.interrupted = true;
        for (path, start) in std::mem::take(&mut self.gesture.originals) {
            let live = self.settings(&path).unwrap();
            if live != start.as_ref() {
                sidecars.commit(path, live.clone());
            }
        }
    }

    pub(crate) fn begin_input(
        &mut self,
        ctx: &eframe::egui::Context,
        input: &mut eframe::egui::RawInput,
        sidecars: &mut sidecars::Session,
    ) -> Edited {
        use eframe::egui::{Event, Key, PointerButton};
        let mut edited = Edited::default();
        let mut released = false;
        input.events.retain(|event| {
            match event {
                Event::PointerButton {
                    button: PointerButton::Primary,
                    pressed,
                    ..
                } => {
                    released = !pressed;
                    // The widgets can still supply a last value on release. A new
                    // press, even in this frame, always starts a separate edit.
                    if *pressed {
                        self.finish_drag(sidecars);
                        self.gesture.interrupted = false;
                    }
                }
                Event::Key {
                    key: Key::Escape,
                    pressed: true,
                    ..
                } if !released => {
                    let slider = multi_edit_controls::cancel_press(ctx);
                    if slider || !self.gesture.originals.is_empty() {
                        self.gesture.interrupted = true;
                    }
                    for (path, start) in std::mem::take(&mut self.gesture.originals) {
                        self.photos.get_mut(&path).unwrap().set_settings(*start);
                        edited.changed_previews.push(path);
                    }
                    // A photo tool still needs Escape to end its own drag.
                    return !slider;
                }
                _ => {}
            }
            true
        });
        edited
    }

    pub(crate) fn end_input(
        &mut self,
        ctx: &eframe::egui::Context,
        sidecars: &mut sidecars::Session,
    ) {
        let (held, focused) = ctx.input(|i| (i.pointer.primary_down(), i.focused));
        if !held || !focused {
            self.finish_drag(sidecars);
            if !held {
                self.gesture.interrupted = false;
            }
        }
    }

    pub(crate) fn change(
        &mut self,
        interaction: Interaction,
        paths: &[PathBuf],
        change: &Change,
        summary_of: SummaryOf<'_>,
        sidecars: &mut sidecars::Session,
    ) -> Edited {
        match interaction {
            Interaction::Command => self.finish_drag(sidecars),
            Interaction::Drag if self.gesture.interrupted => return Edited::default(),
            Interaction::Drag => {}
        }
        let mut edited = Edited::default();
        if paths.is_empty() || paths.iter().any(|path| self.settings(path).is_none()) {
            return edited;
        }
        let (mut values, fields) = if let Change::Fields(edits) = change {
            let values: Vec<_> = paths
                .iter()
                .map(|path| self.photos[path].edit_values(summary_of(path)))
                .collect();
            let fields: Vec<_> = edits
                .iter()
                .filter(|edit| {
                    values.iter().zip(paths).all(|(v, path)| {
                        let photo = &self.photos[path];
                        edit.can_apply(
                            v,
                            photo.settings.as_ref().unwrap(),
                            photo.record(summary_of(path)),
                        )
                    })
                })
                .cloned()
                .collect();
            if fields.is_empty() {
                return edited;
            }
            (values, fields)
        } else {
            (Vec::new(), Vec::new())
        };
        for (index, path) in paths.iter().enumerate() {
            let photo = self.photos.get_mut(path).unwrap();
            let before = photo.settings.as_ref().unwrap();
            let (settings, skipped) = match change {
                Change::Fields(_) => {
                    let Some(record) = photo.record(summary_of(path)) else {
                        continue;
                    };
                    let entries = match multi_edit_controls::assignments(
                        values[index].take(),
                        &fields,
                        index,
                        before,
                        record,
                        sidecars.defaults(),
                    ) {
                        Ok(entries) => entries,
                        Err(skipped) => {
                            edited.kept.push((path.clone(), skipped));
                            continue;
                        }
                    };
                    controls::apply(&entries, before, record)
                }
                Change::Frame(value) => value.applied_to(before),
                Change::Turn { clockwise } => {
                    controls::Framing::turned(before, *clockwise).applied_to(before)
                }
                Change::Apply { entries, within } => {
                    let Some(record) = photo.record(summary_of(path)) else {
                        continue;
                    };
                    apply_within(entries, *within, before, record)
                }
            };
            edited
                .kept
                .extend(skipped.into_iter().map(|skip| (path.clone(), skip)));
            if &settings != before {
                match interaction {
                    Interaction::Command => sidecars.commit(path.clone(), settings.clone()),
                    Interaction::Drag => {
                        self.gesture
                            .originals
                            .entry(path.clone())
                            .or_insert_with(|| Box::new(before.clone()));
                    }
                }
                edited.replace(path, photo, settings);
            }
        }
        edited
    }
    /// Paste immediately on loaded photos. Keep the other targets out of the viewport cache.
    fn apply(
        &mut self,
        paths: &[PathBuf],
        entries: &Entries,
        summary_of: SummaryOf<'_>,
        sidecars: &mut sidecars::Session,
    ) -> Edited {
        self.finish_drag(sidecars);
        let mut edited = Edited::default();
        let entries = Arc::new(entries.clone());
        for path in paths {
            let Some(photo) = self.photos.get_mut(path).filter(|p| p.settings.is_some()) else {
                sidecars.queue_paste(path, entries.clone());
                continue;
            };
            let Some(record) = photo.record(summary_of(path)) else {
                sidecars.paste.warnings.push(format!(
                    "{}: Cannot paste settings without camera metadata",
                    path.display()
                ));
                continue;
            };
            if let Some(next) = paste(
                path,
                photo.settings.as_ref().unwrap(),
                record,
                &entries,
                sidecars,
            ) {
                edited.replace(path, photo, next);
            }
        }
        edited
    }
    /// The photo's settings are loaded or loading, so it can render.
    pub fn loaded(&self, path: &Path) -> bool {
        self.photos.contains_key(path)
    }
    pub fn set_metadata(&mut self, path: &Path, metadata: Arc<Metadata>, origin: SourceOrigin) {
        let Some(photo) = self.photos.get_mut(path) else {
            return;
        };
        if photo.origin.as_ref() == Some(&origin) {
            return;
        }
        photo.origin = Some(origin);
        photo.shadow = None;
        photo.metadata = Some(metadata);
        photo.prepare_defaults();
    }
    /// Retained and newly delivered frames carry the same editing information.
    pub fn receive_frame(&mut self, frame: &crate::rendering::worker::RenderResult) {
        if frame.request.rendition != crate::editor::Rendition::Current {
            return;
        }
        let path = &frame.request.path;
        self.set_metadata(path, frame.artifact.metadata.clone(), frame.origin.clone());
        if frame.artifact.settings.parameters.dehaze_estimate {
            self.receive_estimate(
                path,
                &frame.request.settings.recipe,
                frame.artifact.dehaze_estimate,
            );
        }
    }

    fn receive_estimate(&mut self, path: &Path, basis: &Recipe, color: Option<[f32; 3]>) {
        let Some(photo) = self.photos.get_mut(path) else {
            return;
        };
        if photo
            .settings
            .as_ref()
            .is_none_or(|current| current.dehaze_auto() && current.same_shadow_inputs(basis))
        {
            photo.shadow = color.map(|rgb| (basis.clone(), rgb));
        }
    }
    pub fn estimate(&self, path: &Path) -> Option<[f32; 3]> {
        self.photos.get(path)?.estimate()
    }
    pub fn clear(&mut self, sidecars: &mut sidecars::Session) {
        self.finish_drag(sidecars);
        *self = Self::default();
    }
    /// Reload every photo's settings, as when a folder is opened.
    pub fn forget_settings(&mut self, sidecars: &mut sidecars::Session) {
        for photo in self.photos.values_mut() {
            // Reopening reloads the sidecar, but a retained or failed render
            // may have no further work to deliver the same source again.
            photo.settings = None;
            photo.defaults = None;
        }
        sidecars.resolve_settings(&loaded_paths(&self.editing_paths, &self.viewport));
    }
}

/// Apply the entries `within` holds for the photo's family to `settings`.
pub fn apply_within(
    entries: &Entries,
    within: Option<Scope>,
    settings: &Recipe,
    record: &MetadataSummary,
) -> (Recipe, Vec<Skipped>) {
    match within {
        None => controls::apply(entries, settings, record),
        Some(scope) if !scope.applies_to(settings) => (settings.clone(), Vec::new()),
        Some(scope) => {
            let mut held = entries.clone();
            held.retain(|id, _| scope.holds(id, record.family));
            controls::apply(&held, settings, record)
        }
    }
}

/// Apply one paste to one prepared recipe. Only a change needs a snapshot.
fn paste(
    path: &Path,
    current: &Recipe,
    record: &MetadataSummary,
    entries: &Entries,
    sidecars: &mut sidecars::Session,
) -> Option<Recipe> {
    let (next, kept) = apply_within(entries, None, current, record);
    sidecars.paste.applied.insert(path.to_owned());
    sidecars
        .paste
        .kept
        .extend(kept.into_iter().map(|skip| (path.to_owned(), skip)));
    if &next == current {
        return None;
    }
    sidecars.commit(path.to_owned(), next.clone());
    Some(next)
}

/// The photos whose settings stay loaded: the editing selection, then the
/// viewport photos outside it.
fn loaded_paths(editing: &[PathBuf], viewport: &[PathBuf]) -> Vec<PathBuf> {
    let mut loaded = editing.to_vec();
    loaded.extend(
        viewport
            .iter()
            .filter(|path| !editing.contains(path))
            .cloned(),
    );
    loaded
}

pub(crate) fn control_range(
    pointer: &str,
    settings: &Recipe,
    record: &MetadataSummary,
) -> Option<[f64; 2]> {
    if pointer == "/exposure" {
        let mut bounds =
            crate::controls::slider_span(record.family, pointer, crate::controls::EXPOSURE_SPAN);
        if let Some(calculated) = settings.recommended_exposure(record) {
            bounds[0] = bounds[0].min(calculated);
            bounds[1] = bounds[1].max(calculated);
        }
        Some(bounds.map(f64::from))
    } else if pointer == "/saturation" {
        let span = crate::controls::saturation::REFERENCE_SATURATION_RANGE;
        Some(
            crate::controls::slider_span(record.family, pointer, [*span.start(), *span.end()])
                .map(f64::from),
        )
    } else {
        controls::dependent_range(pointer, settings)
            .or_else(|| controls::number_range(record.family, pointer).map(|r| r.map(f64::from)))
    }
}

impl crate::App {
    /// Apply a change to these photos and drop their previews when it shows.
    pub(crate) fn edit_paths(&mut self, paths: &[PathBuf], change: &Change) -> bool {
        self.change_paths(Interaction::Command, paths, change)
    }

    pub(crate) fn change_paths(
        &mut self,
        interaction: Interaction,
        paths: &[PathBuf],
        change: &Change,
    ) -> bool {
        let edited = self.multi_edit.change(
            interaction,
            paths,
            change,
            &|path| self.browser.record(path),
            &mut self.sidecars,
        );
        self.finish_edit(edited)
    }

    pub(crate) fn finish_edit(&mut self, edited: Edited) -> bool {
        self.report_kept(&edited.kept);
        for path in &edited.changed_previews {
            self.previews.invalidate_path(path);
        }
        edited.render_changed()
    }

    pub(crate) fn paste_entries(&mut self, paths: &[PathBuf], entries: &Entries) -> Edited {
        self.multi_edit.apply(
            paths,
            entries,
            &|p| self.browser.record(p),
            &mut self.sidecars,
        )
    }
    pub(crate) fn sync_multi_edit(&mut self) {
        let _scope = foveonic::diagnostics::scope(
            foveonic::diagnostics::Category::Coordinator,
            "ui.multi_sync",
        );
        let viewport = self.viewport_photos();
        if self.multi_edit.sync(
            self.edit_selection.paths(),
            &viewport,
            self.preferences.value.multi_edit_limit,
            &mut self.sidecars,
        ) {
            if let Some(path) = self
                .selected
                .as_deref()
                .filter(|path| self.edit_selection.contains(path))
            {
                self.multi_edit.selected(path);
            }
        }
        let browser = &self.browser;
        self.multi_edit
            .resolve(|path| browser.summary(path), &mut self.sidecars);
        // A retained image can satisfy the selection without another worker reply.
        for path in self.edit_selection.paths() {
            let origin = self.worker.cache.source_origin(path);
            let Some(photo) = self.multi_edit.photos.get_mut(path) else {
                continue;
            };
            photo.check_source(origin.as_ref());
            if photo.settings.is_none() || photo.metadata.is_some() {
                continue;
            }
            let key = crate::rendering::rendered::ImageKey::current(path);
            if let Some(frame) = self.view_images.whole(&key, origin.as_ref()) {
                self.multi_edit.receive_frame(frame);
            }
        }
    }
}

#[cfg(test)]
pub(crate) struct TestEditor {
    pub photos: Runtime,
    pub session: sidecars::Session,
}

#[cfg(test)]
impl TestEditor {
    pub(crate) fn paste_exposure(&mut self, path: &Path, exposure: f32) -> Edited {
        let entries = [("/exposure".into(), serde_json::json!(exposure))].into();
        let metadata = self.photos.metadata(path);
        self.photos.apply(
            &[path.to_owned()],
            &entries,
            &|_| metadata.as_ref().map(|m| &m.record),
            &mut self.session,
        )
    }
}

#[cfg(test)]
impl Runtime {
    pub(crate) fn edit_rendered(
        &mut self,
        paths: &[PathBuf],
        change: &Change,
        summary: SummaryOf<'_>,
    ) -> Edited {
        thread_local! {
            static SIDECARS: std::cell::RefCell<crate::sidecars::Session> = {
                let mut session = crate::sidecars::Session::new(
                    eframe::egui::Context::default(),
                    false,
                    std::sync::Arc::new(foveonic::disk_cache::Cache::new()),
                );
                session.set_memory_only(true);
                std::cell::RefCell::new(session)
            };
        }

        SIDECARS.with_borrow_mut(|session| self.edit(paths, change, summary, session))
    }

    /// Editing photos with prepared defaults, independent of image delivery.
    pub(crate) fn rendered(
        photos: impl IntoIterator<Item = (PathBuf, Recipe, Recipe, Option<Arc<Metadata>>)>,
    ) -> Self {
        let mut runtime = Self::default();
        for (path, settings, numeric, metadata) in photos {
            runtime.editing_paths.push(path.clone());
            runtime.recent.push(path.clone());
            runtime.photos.insert(
                path,
                Box::new(Photo {
                    settings: Some(settings),
                    metadata,
                    defaults: Some(numeric),
                    ..Default::default()
                }),
            );
        }
        runtime
    }
    pub(crate) fn without_metadata(&mut self, path: &Path) {
        let photo = self.photos.get_mut(path).unwrap();
        photo.metadata = None;
        photo.prepare_defaults();
    }
    pub(crate) fn unrendered(&mut self, path: &Path) {
        self.photos.get_mut(path).unwrap().defaults = None;
    }
}

#[cfg(test)]
#[path = "multi_edit_panel_test.rs"]
mod panel_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Section;
    use foveonic::source::ProcessingFamily;
    use multi_edit_controls::{Edit, Mapping, NumberChange};
    /// A Merrill photo's recipe as copied: its entries.
    fn copied(settings: &Recipe) -> Entries {
        controls::entries(settings, ProcessingFamily::Merrill)
    }
    /// A preset made from one section of a Merrill photo's recipe.
    fn preset(section: Section, settings: &Recipe) -> Change {
        Change::Apply {
            entries: copied(settings),
            within: Some(Scope::Tool(section)),
        }
    }
    fn session() -> sidecars::Session {
        let mut session = sidecars::Session::new(
            eframe::egui::Context::default(),
            false,
            Arc::new(foveonic::disk_cache::Cache::new()),
        );
        session.set_memory_only(true);
        session
    }
    fn number(pointer: &str, delta: f64, range: [f64; 2]) -> Edit {
        Edit::Number {
            pointer: pointer.into(),
            change: NumberChange::Relative(delta),
            range,
            mapping: Mapping::Identity,
        }
    }
    /// Edit the editing selection as the panel does.
    fn apply(runtime: &mut Runtime, edits: &[Edit], sidecars: &mut sidecars::Session) -> bool {
        apply_as(runtime, ProcessingFamily::Merrill, edits, sidecars)
    }
    /// The same, with every photo's summary giving `family`.
    fn apply_as(
        runtime: &mut Runtime,
        family: ProcessingFamily,
        edits: &[Edit],
        sidecars: &mut sidecars::Session,
    ) -> bool {
        let paths = runtime.editing_paths.clone();
        let change = Change::Fields(edits.to_vec());
        let record = summary(match family {
            ProcessingFamily::Classic => "SIGMA SD14",
            ProcessingFamily::Merrill => "SIGMA DP2 Merrill",
            ProcessingFamily::Quattro => "SIGMA dp2 Quattro",
        });
        let metadata: BTreeMap<_, _> = paths
            .iter()
            .filter_map(|p| runtime.metadata(p).map(|m| (p.clone(), m)))
            .collect();
        runtime
            .edit(
                &paths,
                &change,
                &|p| Some(metadata.get(p).map_or(&record, |m| &m.record)),
                sidecars,
            )
            .render_changed()
    }
    /// The summary of a Merrill offering the white balances and the color
    /// mode the test photos use.
    fn merrill() -> MetadataSummary {
        Metadata::synthetic(
            ProcessingFamily::Merrill,
            [1, 1],
            [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
        )
        .calibrated(foveonic::source::Calibration::offering(
            &["Sunlight", "Shade"],
            &["Standard"],
        ))
        .record
    }
    fn paste_report(sidecars: &mut sidecars::Session) -> sidecars::PasteReport {
        let deadline = web_time::Instant::now() + web_time::Duration::from_secs(5);
        while sidecars.applying() {
            sidecars.receive();
            assert!(
                web_time::Instant::now() < deadline,
                "the paste did not finish"
            );
            foveonic::platform::thread::sleep(web_time::Duration::from_millis(1));
        }
        sidecars.take_applied()
    }
    fn applied(sidecars: &mut sidecars::Session) -> (BTreeSet<PathBuf>, Vec<Kept>) {
        let report = paste_report(sidecars);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        (report.applied, report.kept)
    }
    fn summary(model: &str) -> foveonic::source::MetadataSummary {
        foveonic::source::MetadataSummary::new(
            [("CAMMODEL".into(), model.into())].into(),
            Default::default(),
        )
        .unwrap()
    }
    /// Two saved recipes without a noise group open against different captures.
    fn quattro_runtime() -> Runtime {
        let mut runtime = runtime();
        for (index, path) in runtime.editing_paths.iter().enumerate() {
            let photo = runtime.photos.get_mut(path).unwrap();
            let metadata = crate::metadata::test_metadata(
                [
                    ("CAMMODEL".into(), "SIGMA dp2 Quattro".into()),
                    (
                        "X3F_ADJUSTMENT_CHROMA_NOISE".into(),
                        ["0.25", "0.75"][index].into(),
                    ),
                ]
                .into(),
            );
            let (opened, skipped) = foveonic::render::RecipeDefaults::default()
                .open(None, &metadata.record)
                .unwrap();
            assert!(skipped.is_empty());
            photo.settings = Some(opened);
            photo.metadata = Some(Arc::new(metadata));
        }
        runtime
    }
    fn runtime() -> Runtime {
        let paths = vec![PathBuf::from("a.x3f"), PathBuf::from("b.x3f")];
        let mut runtime = Runtime {
            editing_paths: paths.clone(),
            recent: paths.clone(),
            ..Default::default()
        };
        for (index, path) in paths.into_iter().enumerate() {
            let mut settings =
                Recipe::new(if index == 0 { "Sunlight" } else { "Shade" }, "Standard");
            settings.exposure = if index == 0 { 3.8 } else { 1.2 };
            let mut numeric = settings.clone();
            numeric.detail.sharpening.camera_amount = Some(if index == 0 { 0.2 } else { 0.7 });
            numeric.noise.enabled = false;
            numeric.detail.restoration.enabled = false;
            numeric.noise.chroma = if index == 0 { 1 } else { 3 };
            runtime.photos.insert(
                path,
                Box::new(Photo {
                    settings: Some(settings),
                    defaults: Some(numeric),
                    ..Default::default()
                }),
            );
        }
        runtime
    }

    /// The session prepares settings for the photo's family as they load, so
    /// the runtime only waits for the summary. A file whose summary cannot
    /// be read still loads, so its render can report why it fails.
    #[test]
    fn settings_wait_for_the_summary_and_unreadable_files_still_load() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let a = PathBuf::from("a.x3f");
        runtime.photos.insert(a.clone(), Box::default());
        let saved = Recipe {
            exposure: 0.5,
            ..Default::default()
        };
        sidecars.commit(a.clone(), saved.clone());
        sidecars.resolve_settings(std::slice::from_ref(&a));
        runtime.resolve(|_| Summary::Pending, &mut sidecars);
        assert_eq!(runtime.settings(&a), None, "settings wait for the summary");
        let classic = summary("SIGMA SD14");
        runtime.resolve(|_| Summary::Read(&classic), &mut sidecars);
        assert_eq!(runtime.settings(&a), Some(&saved));

        let unreadable = PathBuf::from("unreadable.x3f");
        runtime.photos.insert(unreadable.clone(), Box::default());
        sidecars.commit(unreadable.clone(), saved.clone());
        sidecars.resolve_settings(std::slice::from_ref(&unreadable));
        runtime.resolve(|_| Summary::Unreadable, &mut sidecars);
        assert_eq!(runtime.settings(&unreadable), Some(&saved));
    }

    #[test]
    fn four_turns_restore_each_loaded_photo_without_camera_summaries() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let paths = runtime.editing_paths.clone();
        let mut originals = Vec::new();
        for (index, path) in paths.iter().enumerate() {
            let settings = runtime
                .photos
                .get_mut(path)
                .unwrap()
                .settings
                .as_mut()
                .unwrap();
            settings.crop.bounds = [0.125, 0.25, 0.75, if index == 0 { 0.5 } else { 0.875 }];

            originals.push(settings.clone());
        }
        for _ in 0..4 {
            let result = runtime.edit(
                &paths,
                &Change::Turn { clockwise: true },
                &|_| None,
                &mut sidecars,
            );
            assert!(result.render_changed());
            assert!(result.kept.is_empty());
        }
        for (path, original) in paths.iter().zip(&originals) {
            assert_eq!(runtime.settings(path), Some(original));
            assert_eq!(sidecars.requested_settings(path), Some(original));
        }
    }

    #[test]
    fn mix_preset_edits_only_monochrome_participants() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let paths = runtime.editing_paths.clone();
        let record = merrill();
        let color = runtime.settings(&paths[0]).unwrap().clone();
        let mut mono = color.clone();
        mono.rendering = foveonic::render::Rendering::Monochrome;
        runtime
            .photos
            .get_mut(&paths[1])
            .unwrap()
            .set_settings(mono.clone());
        mono.monochrome.mix = [0.1, 0.2, 0.7];
        let change = preset(Section::Mix, &mono);
        runtime.edit(&paths, &change, &|_| Some(&record), &mut sidecars);
        assert_eq!(runtime.settings(&paths[1]), Some(&mono));
        assert_eq!(runtime.settings(&paths[0]), Some(&color));
        assert!(sidecars.requested_settings(&paths[0]).is_none());
    }

    #[test]
    fn turns_scopes_and_pasted_recipes_save_each_target() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let paths = runtime.editing_paths.clone();
        let merrill = merrill();
        let merrill: SummaryOf = &|_| Some(&merrill);
        assert!(runtime
            .edit(
                &paths[..1],
                &Change::Turn { clockwise: true },
                merrill,
                &mut sidecars
            )
            .render_changed());
        assert_eq!(runtime.settings(&paths[0]).unwrap().rotation.turns, 1);
        assert_eq!(runtime.settings(&paths[1]).unwrap().rotation.turns, 0);

        let source = Recipe {
            exposure: 0.5,
            ..Default::default()
        };
        let tone = preset(Section::Tone, &source);
        assert!(runtime
            .edit(&paths, &tone, merrill, &mut sidecars)
            .render_changed());
        for path in &paths {
            let settings = runtime.settings(path).unwrap();
            assert_eq!(settings.exposure, 0.5);
            assert_eq!(sidecars.requested_settings(path), Some(settings));
        }
        assert_eq!(
            runtime.settings(&paths[0]).unwrap().rotation.turns,
            1,
            "a scope keeps the photo's framing"
        );

        let pasted = Recipe {
            saturation: 0.25,
            ..Default::default()
        };
        let replace = copied(&pasted);
        assert!(runtime
            .apply(&paths[1..], &replace, merrill, &mut sidecars)
            .render_changed());
        assert_eq!(runtime.settings(&paths[1]), Some(&pasted));
        assert!(
            !runtime
                .apply(&paths[1..], &replace, merrill, &mut sidecars)
                .render_changed(),
            "the same recipe changes nothing"
        );
    }

    /// Paste and presets apply what each photo's camera offers. A choice it
    /// does not offer keeps the photo's own, and the edit says which.
    #[test]
    fn a_choice_the_camera_does_not_offer_keeps_each_photos_own() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let paths = runtime.editing_paths.clone();
        let merrill = merrill();
        let merrill: SummaryOf = &|_| Some(&merrill);
        let mut pasted = Recipe::new("AutoLSP", "Cinema");
        pasted.exposure = 0.5;
        runtime.apply(&paths, &copied(&pasted), merrill, &mut sidecars);
        let (_, kept) = applied(&mut sidecars);
        for (path, white_balance) in paths.iter().zip(["Sunlight", "Shade"]) {
            let settings = runtime.settings(path).unwrap();
            assert_eq!(settings.white_balance, white_balance);
            assert_eq!(settings.color_mode, "Standard");
            assert_eq!(settings.exposure, 0.5);
            assert_eq!(sidecars.requested_settings(path), Some(settings));
        }
        assert_eq!(
            kept_message(&kept).unwrap(),
            "Kept the current white balance on 2 photos: AutoLSP is not available on their cameras. \
             Kept the current color mode on 2 photos: Cinema is not available on their cameras."
        );

        let preset = preset(Section::WhiteBalance, &Recipe::new("AutoLSP", "Standard"));
        let edited = runtime.edit(&paths[..1], &preset, merrill, &mut sidecars);
        assert_eq!(
            runtime.settings(&paths[0]).unwrap().white_balance,
            "Sunlight"
        );
        assert_eq!(
            kept_message(&edited.kept).unwrap(),
            "Kept the current white balance on 1 photo: AutoLSP is not available on its camera."
        );
    }

    /// A photo whose settings are not loaded keeps its saved choice too, and
    /// a second paste before the first is applied keeps the first's, counting
    /// the photo once.
    #[test]
    #[ignore = "originals"]
    fn a_photo_whose_settings_are_not_loaded_keeps_its_saved_choice() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("blue-parking-sign.x3f");
        std::fs::copy(
            foveonic::test_originals().join("blue-parking-sign.x3f"),
            &path,
        )
        .unwrap();
        let saved = Recipe::new("Shade", "Vivid");
        foveonic::sidecar::save(&path, &saved).unwrap();
        let mut sidecars = sidecars::Session::new(
            eframe::egui::Context::default(),
            true,
            Arc::new(foveonic::disk_cache::Cache::new()),
        );
        let mut runtime = Runtime::default();
        let mut paste = |sidecars: &mut sidecars::Session, white_balance, color_mode, exposure| {
            let mut pasted = Recipe::new(white_balance, color_mode);
            pasted.exposure = exposure;
            let edited = runtime.apply(
                std::slice::from_ref(&path),
                &copied(&pasted),
                &|_| None,
                sidecars,
            );
            assert!(
                edited.kept.is_empty(),
                "the paste reports when all photos are ready"
            );
        };
        paste(&mut sidecars, "AutoLSP", "Cinema", 0.5);
        let (first, kept) = applied(&mut sidecars);
        assert_eq!(first, BTreeSet::from([path.clone()]));
        assert_eq!(
            kept_message(&kept).unwrap(),
            "Kept the current white balance on 1 photo: AutoLSP is not available on its camera. \
             Kept the current color mode on 1 photo: Cinema is not available on its camera."
        );
        let settings = sidecars.requested_settings(&path).unwrap();
        assert_eq!(
            (
                settings.white_balance.as_str(),
                settings.color_mode.as_str()
            ),
            ("Shade", "Vivid")
        );
        assert_eq!(settings.exposure, 0.5);

        paste(&mut sidecars, "Sunlight", "Standard", 0.75);
        paste(&mut sidecars, "AutoLSP", "Cinema", 1.);
        let (_, kept) = applied(&mut sidecars);
        assert_eq!(kept.len(), 2, "both choices of the second paste are kept");
        let settings = sidecars.requested_settings(&path).unwrap();
        assert_eq!(
            (
                settings.white_balance.as_str(),
                settings.color_mode.as_str()
            ),
            ("Sunlight", "Standard")
        );
        assert_eq!(settings.exposure, 1.);

        // The same choice kept twice on one photo is still one photo.
        paste(&mut sidecars, "AutoLSP", "Cinema", 1.25);
        paste(&mut sidecars, "AutoLSP", "Cinema", 1.5);
        let (_, kept) = applied(&mut sidecars);
        assert_eq!(
            kept_message(&kept).unwrap(),
            "Kept the current white balance on 1 photo: AutoLSP is not available on its camera. \
             Kept the current color mode on 1 photo: Cinema is not available on its camera."
        );
        let settings = sidecars.requested_settings(&path).unwrap().clone();
        drop(sidecars);
        assert_eq!(
            foveonic::sidecar::load(&path).unwrap().recipe(),
            Some(settings)
        );
    }

    /// An opening photo rendering As Shot's color mode as Standard in place of
    /// its recorded mode says which, and one using the recorded mode says nothing.
    #[test]
    fn opening_says_when_as_shot_color_mode_stands_in_standard() {
        let record = |mode: &str| {
            Metadata::synthetic(
                ProcessingFamily::Merrill,
                [1, 1],
                [
                    ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
                    ("CM_DESC".into(), mode.into()),
                ]
                .into(),
            )
            .calibrated(foveonic::source::Calibration::offering(
                &["Sunlight"],
                &["Standard"],
            ))
            .record
        };
        let path = Path::new("a.x3f");
        let as_shot = Recipe::new("Sunlight", foveonic::render::AS_SHOT);
        assert_eq!(
            standard_color_mode_message(path, &as_shot, &record("Vivid")).unwrap(),
            "a.x3f: As Shot color mode uses Standard in place of the recorded Vivid, which the camera does not offer"
        );
        assert!(standard_color_mode_message(path, &as_shot, &record("Standard")).is_none());
        let monochrome = Recipe {
            rendering: foveonic::render::Rendering::Monochrome,
            ..as_shot.clone()
        };
        assert!(standard_color_mode_message(path, &monochrome, &record("Vivid")).is_none());
        let named = Recipe::new("Sunlight", "Standard");
        assert!(standard_color_mode_message(path, &named, &record("Vivid")).is_none());
    }

    /// A paste to loaded and unloaded photos reports its kept choices once
    /// the unloaded ones are ready, and an edit made meanwhile
    /// reports its own at once rather than joining the paste's.
    #[test]
    #[ignore = "originals"]
    fn a_paste_reports_only_its_own_kept_choices_once_every_photo_has_it() {
        let directory = tempfile::tempdir().unwrap();
        let unloaded = directory.path().join("blue-parking-sign.x3f");
        std::fs::copy(
            foveonic::test_originals().join("blue-parking-sign.x3f"),
            &unloaded,
        )
        .unwrap();
        let mut runtime = runtime();
        let mut sidecars = session();
        let loaded = runtime.editing_paths[0].clone();
        let merrill = merrill();
        let summary_of: SummaryOf = &|path| (path == loaded).then_some(&merrill);
        let pasted = Recipe::new("AutoLSP", "Standard");
        let paste = runtime.apply(
            &[loaded.clone(), unloaded.clone()],
            &copied(&pasted),
            summary_of,
            &mut sidecars,
        );
        assert!(
            paste.kept.is_empty(),
            "the paste reports when every photo has it"
        );

        let preset = preset(
            Section::WhiteBalance,
            &Recipe::new("Incandescent", "Standard"),
        );
        let edit = runtime.edit(
            std::slice::from_ref(&loaded),
            &preset,
            summary_of,
            &mut sidecars,
        );
        assert_eq!(
            kept_message(&edit.kept).unwrap(),
            "Kept the current white balance on 1 photo: Incandescent is not available on its camera."
        );

        let (applied_paths, kept) = applied(&mut sidecars);
        assert_eq!(applied_paths, BTreeSet::from([loaded, unloaded]));
        assert_eq!(
            kept_message(&kept).unwrap(),
            "Kept the current white balance on 2 photos: AutoLSP is not available on their cameras."
        );
    }

    /// Pasted entries reach what the photo's family offers. A photo without
    /// a summary has no family to take them for, so it keeps its settings.
    #[test]
    fn pasted_entries_follow_the_family_the_lookup_gives() {
        let merrill_only = Recipe {
            noise: foveonic::render::Noise {
                method: foveonic::render::MerrillNoiseMethod::MultiscaleRows,
                ..Default::default()
            },
            ..Default::default()
        };
        let pasted = copied(&merrill_only);
        let paths = runtime().editing_paths.clone();
        for (model, taken) in [
            (Some("SIGMA DP2 Merrill"), true),
            (Some("SIGMA SD14"), false),
            (None, false),
        ] {
            let mut runtime = runtime();
            let mut sidecars = session();
            let record = model.map(summary);
            runtime.apply(&paths[..1], &pasted, &|_| record.as_ref(), &mut sidecars);
            let settings = runtime.settings(&paths[0]).unwrap();
            assert_eq!(
                settings.noise.method == merrill_only.noise.method,
                taken,
                "{model:?}"
            );
        }
    }

    #[test]
    #[ignore = "originals"]
    fn a_recipe_pasted_while_settings_reload_is_applied_when_they_load() {
        let mut sidecars = session();
        let a = foveonic::test_originals().join("sd14.x3f");
        let classic = foveonic::render::read_summary(&a).unwrap();
        let mut runtime = Runtime::default();
        runtime.sync(std::slice::from_ref(&a), &[], 1, &mut sidecars);
        // Opening a folder reloads settings, which wait for each summary.
        runtime.forget_settings(&mut sidecars);
        let merrill_only = Recipe {
            exposure: 0.75,
            noise: foveonic::render::Noise {
                method: foveonic::render::MerrillNoiseMethod::MultiscaleRows,
                ..Default::default()
            },
            ..Default::default()
        };
        runtime.apply(
            std::slice::from_ref(&a),
            &copied(&merrill_only),
            &|_| None,
            &mut sidecars,
        );
        assert_eq!(runtime.settings(&a), None);
        applied(&mut sidecars);
        sidecars.resolve_settings(std::slice::from_ref(&a));
        runtime.resolve(|_| Summary::Read(&classic), &mut sidecars);
        assert_eq!(runtime.settings(&a).unwrap().exposure, 0.75);
        assert_eq!(
            runtime.settings(&a).unwrap().noise.method,
            foveonic::render::MerrillNoiseMethod::Reference
        );
    }

    #[test]
    fn edits_need_every_target_loaded() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let unloaded = PathBuf::from("c.x3f");
        runtime.photos.insert(unloaded.clone(), Box::default());
        let before = runtime.settings(Path::new("a.x3f")).cloned();
        let paths = [PathBuf::from("a.x3f"), unloaded];
        let merrill = merrill();
        assert!(!runtime
            .edit(
                &paths,
                &Change::Turn { clockwise: true },
                &|_| Some(&merrill),
                &mut sidecars
            )
            .render_changed());
        assert_eq!(runtime.settings(&paths[0]).cloned(), before);
        assert_eq!(sidecars.requested_settings(&paths[0]), None);
    }

    /// A recipe copied from a Quattro photo holds no Merrill controls, so
    /// pasting it onto a Merrill photo changes what both offer and keeps the
    /// Merrill photo's own.
    #[test]
    fn pasting_another_familys_recipe_keeps_the_photos_own_family_controls() {
        use foveonic::render::{HighlightMode, MerrillBandingMethod, MerrillNoiseMethod};
        let mut runtime = runtime();
        let mut sidecars = session();
        let target = runtime.editing_paths[..1].to_vec();
        let own = {
            let settings = runtime.photos.get_mut(&target[0]).unwrap();
            let settings = settings.settings.as_mut().unwrap();
            settings.noise.method = MerrillNoiseMethod::MultiscaleRows;
            settings.noise.banding.method = MerrillBandingMethod::Directional;
            settings.noise.neutralize_shadows.strength = 0.5;
            settings.highlight_mode = HighlightMode::ColorField;
            settings.color_field.selectivity = 0.3;
            settings.highlight_threshold = Some(0.625);
            settings.clone()
        };
        let mut quattro = Recipe::new("Sunlight", "Standard");
        quattro.exposure = 0.5;
        quattro.highlight_threshold = Some(0.8);
        foveonic::render::family(ProcessingFamily::Quattro).normalize(&mut quattro);
        let merrill = merrill();
        let copied = controls::entries(&quattro, ProcessingFamily::Quattro);
        runtime.apply(&target, &copied, &|_| Some(&merrill), &mut sidecars);
        let pasted = runtime.settings(&target[0]).unwrap();
        assert_eq!(pasted.exposure, 0.5, "what both families offer is pasted");
        assert_eq!(pasted.noise.method, own.noise.method);
        assert_eq!(pasted.noise.banding, own.noise.banding);
        assert_eq!(
            pasted.noise.neutralize_shadows,
            own.noise.neutralize_shadows
        );
        assert_eq!(pasted.highlight_mode, own.highlight_mode);
        assert_eq!(pasted.color_field, own.color_field);
        assert_eq!(pasted.highlight_threshold, quattro.highlight_threshold);
    }

    #[test]
    fn a_loaded_photo_without_camera_metadata_cannot_take_a_paste() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let path = runtime.editing_paths[0].clone();
        let before = runtime.settings(&path).cloned();
        runtime.apply(
            std::slice::from_ref(&path),
            &copied(&Recipe::default()),
            &|_| None,
            &mut sidecars,
        );
        let report = sidecars.take_applied();
        assert!(report.applied.is_empty());
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(runtime.settings(&path), before.as_ref());
    }

    /// Loaded photos take a paste immediately. A photo whose summary cannot
    /// be read keeps its settings.
    #[test]
    fn a_paste_reaches_loaded_photos_now_and_leaves_an_unreadable_unloaded_photo_as_it_was() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let loaded = PathBuf::from("a.x3f");
        let unloaded = PathBuf::from("c.x3f");
        runtime.photos.insert(unloaded.clone(), Box::default());
        let pasted = Recipe {
            saturation: 0.25,
            ..Recipe::new("Sunlight", "Standard")
        };
        let merrill = merrill();
        assert!(runtime
            .apply(
                &[loaded.clone(), unloaded.clone()],
                &copied(&pasted),
                &|_| Some(&merrill),
                &mut sidecars
            )
            .render_changed());
        assert_eq!(runtime.settings(&loaded).unwrap().saturation, 0.25);
        assert_eq!(runtime.settings(&unloaded), None);
        let report = paste_report(&mut sidecars);
        assert_eq!(report.applied, BTreeSet::from([loaded]));
        assert_eq!(report.warnings.len(), 1);
        assert!(report.warnings[0].contains("c.x3f"));
        assert!(sidecars.requested_settings(&unloaded).is_none());
        sidecars.resolve_settings(std::slice::from_ref(&unloaded));
        let read = summary("SIGMA DP2 Merrill");
        let deadline = web_time::Instant::now() + web_time::Duration::from_secs(5);
        while runtime.settings(&unloaded).is_none() {
            sidecars.receive();
            runtime.resolve(|_| Summary::Read(&read), &mut sidecars);
            assert!(
                web_time::Instant::now() < deadline,
                "unopened photo did not load"
            );
            foveonic::platform::thread::yield_now();
        }
        let expected = sidecars.defaults().open(None, &read).unwrap().0;
        assert_eq!(runtime.settings(&unloaded), Some(&expected));
    }

    #[test]
    fn multi_photo_range_names_are_saved_without_rendering() {
        let mut runtime = runtime();
        let paths = runtime.editing_paths.clone();
        for path in &paths {
            runtime
                .photos
                .get_mut(path)
                .unwrap()
                .settings
                .as_mut()
                .unwrap()
                .photographic
                .color_editor
                .advanced
                .push(Default::default());
        }
        let mut sidecars = session();
        let rename = Edit::Assign {
            pointer: "/photographic/color_editor/advanced/0/name".into(),
            value: serde_json::json!("Petals"),
        };
        assert!(!apply(&mut runtime, &[rename], &mut sidecars));
        for path in &paths {
            let settings = runtime.settings(path).unwrap();
            assert_eq!(
                settings.photographic.color_editor.advanced.ranges[0]
                    .name
                    .as_str(),
                "Petals"
            );
            assert_eq!(sidecars.requested_settings(path), Some(settings));
        }
        assert!(apply(
            &mut runtime,
            &[number("/exposure", 0.1, [-4., 4.])],
            &mut sidecars
        ));
    }

    #[test]
    fn forgotten_review_edits_reload_instead_of_lingering() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let a = PathBuf::from("a.x3f");
        assert!(apply(
            &mut runtime,
            &[number("/exposure", 0.1, [-4., 4.])],
            &mut sidecars
        ));
        let edited = runtime.settings(&a).unwrap().clone();
        sidecars.set_memory_only(false);
        runtime.forget_settings(&mut sidecars);
        assert!(!runtime.ready(), "settings reload before editing resumes");
        let deadline = web_time::Instant::now() + std::time::Duration::from_secs(5);
        let merrill = summary("SIGMA DP2 Merrill");
        while !runtime.ready() {
            sidecars.receive();
            runtime.resolve(|_| Summary::Read(&merrill), &mut sidecars);
            assert!(
                web_time::Instant::now() < deadline,
                "settings did not reload"
            );
            foveonic::platform::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_ne!(runtime.settings(&a), Some(&edited));
        let camera = foveonic::render::camera_settings(&merrill, None).unwrap();
        assert_eq!(
            runtime.settings(&a),
            Some(&camera),
            "a session without recipes reloads the camera's defaults"
        );
    }

    #[test]
    fn every_viewport_photo_is_loaded_and_only_photos_off_screen_are_evicted() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let [a, b, c, d] = ["a.x3f", "b.x3f", "c.x3f", "d.x3f"].map(PathBuf::from);
        // Editing A while the viewport also shows C and D, with history for one more.
        runtime.sync(
            std::slice::from_ref(&a),
            &[a.clone(), c.clone(), d.clone()],
            1,
            &mut sidecars,
        );
        for path in [&a, &c, &d] {
            assert!(
                runtime.photos.contains_key(path),
                "{path:?} is on screen, so its settings load"
            );
        }
        assert!(
            !runtime.photos.contains_key(&b),
            "B is off screen and beyond the history limit"
        );
        assert!(runtime.loaded(&c) && runtime.loaded(&d));
    }

    #[test]
    fn subset_switches_retain_recent_photos_and_evict_only_inactive_lru() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let a = PathBuf::from("a.x3f");
        let b = PathBuf::from("b.x3f");
        let c = PathBuf::from("c.x3f");
        let original = runtime.settings(&a).unwrap().clone();
        runtime.sync(std::slice::from_ref(&b), &[], 2, &mut sidecars);
        runtime.selected(&b);
        runtime.sync(std::slice::from_ref(&a), &[], 2, &mut sidecars);
        runtime.selected(&a);
        assert_eq!(runtime.settings(&a), Some(&original));
        assert!(runtime.settings(&b).is_some());
        assert_eq!(runtime.photos.len(), 2);

        runtime.sync(std::slice::from_ref(&c), &[], 2, &mut sidecars);
        assert!(
            runtime.settings(&a).is_some(),
            "A was selected most recently"
        );
        assert!(!runtime.photos.contains_key(&b));
        assert!(
            runtime.photos.contains_key(&c),
            "current targets are protected"
        );
        assert_eq!(runtime.photos.len(), 2);
    }

    #[test]
    fn inactive_retained_photos_do_not_block_or_receive_edits() {
        let mut runtime = runtime();
        let mut sidecars = session();
        let inactive = PathBuf::from("inactive.x3f");
        runtime.photos.insert(inactive.clone(), Box::default());
        assert!(runtime.defaults_prepared());
        assert!(runtime.ready());
        assert_eq!(runtime.numeric_snapshots().len(), 2);
        assert!(apply(
            &mut runtime,
            &[number("/exposure", 0.1, [-4., 4.])],
            &mut sidecars
        ));
        assert!(runtime.photos[&inactive].settings.is_none());
    }

    #[test]
    fn relative_edits_clamp_independently_and_preserve_unrelated_authored_values() {
        let mut runtime = runtime();
        let mut session = session();
        assert!(apply(
            &mut runtime,
            &[number("/exposure", 0.5, [-4., 4.])],
            &mut session
        ));
        assert_eq!(runtime.settings(Path::new("a.x3f")).unwrap().exposure, 4.);
        assert!((runtime.settings(Path::new("b.x3f")).unwrap().exposure - 1.7).abs() < 1e-6);
        for (path, balance) in [("a.x3f", "Sunlight"), ("b.x3f", "Shade")] {
            let settings = runtime.settings(Path::new(path)).unwrap();
            assert_eq!(settings.white_balance, balance);
            assert!(settings.detail.sharpening.camera_amount.is_none());
            assert_eq!(settings.noise, Default::default());
            assert_eq!(session.requested_settings(Path::new(path)), Some(settings));
        }
    }
    #[test]
    fn an_explicit_amount_wins_when_the_row_also_leaves_auto() {
        let mut runtime = runtime();
        let edits = [
            Edit::Number {
                pointer: "/detail/sharpening/camera_amount".into(),
                change: NumberChange::Set(1.25),
                range: [0., 2.],
                mapping: Mapping::Identity,
            },
            Edit::Optional {
                pointer: "/detail/sharpening/camera_amount".into(),
                enabled: true,
            },
        ];
        assert!(apply(&mut runtime, &edits, &mut session()));
        for path in &runtime.editing_paths {
            assert_eq!(
                runtime
                    .settings(path)
                    .unwrap()
                    .detail
                    .sharpening
                    .camera_amount,
                Some(1.25)
            );
        }
    }

    #[test]
    fn returning_to_the_press_restores_legal_merrill_ev_beyond_the_track() {
        let mut runtime = runtime();
        runtime
            .photos
            .get_mut(Path::new("a.x3f"))
            .unwrap()
            .settings
            .as_mut()
            .unwrap()
            .exposure = 7.8;
        let mut session = session();
        for offset in [-5., 0.] {
            let edit = Edit::Number {
                pointer: "/exposure".into(),
                change: NumberChange::Drag {
                    start: Arc::from([7.8, 1.2]),
                    offset,
                },
                range: [-4., 4.],
                mapping: Mapping::Identity,
            };
            assert!(apply(&mut runtime, &[edit], &mut session));
        }
        assert_eq!(runtime.settings(Path::new("a.x3f")).unwrap().exposure, 7.8);
    }

    #[test]
    fn optional_numbers_materialize_each_photos_effective_value_only_when_edited() {
        let mut runtime = quattro_runtime();
        let mut session = session();
        assert!(apply_as(
            &mut runtime,
            ProcessingFamily::Quattro,
            &[number("/detail/sharpening/camera_amount", 0.1, [0., 3.])],
            &mut session
        ));
        assert!(
            (runtime
                .settings(Path::new("a.x3f"))
                .unwrap()
                .detail
                .sharpening
                .camera_amount
                .unwrap()
                - 0.3)
                .abs()
                < 1e-6
        );
        assert!(
            (runtime
                .settings(Path::new("b.x3f"))
                .unwrap()
                .detail
                .sharpening
                .camera_amount
                .unwrap()
                - 0.8)
                .abs()
                < 1e-6
        );
        assert!(apply_as(
            &mut runtime,
            ProcessingFamily::Quattro,
            &[number("/noise/chroma", 1., [0., 4.])],
            &mut session
        ));
        assert_eq!(
            runtime.settings(Path::new("a.x3f")).unwrap().noise.chroma,
            2
        );
        assert_eq!(
            runtime.settings(Path::new("b.x3f")).unwrap().noise.chroma,
            4
        );
        let numeric = runtime.numeric_snapshots();
        assert_eq!(numeric[0].noise.chroma, 2);
        assert_eq!(numeric[1].noise.chroma, 4);
    }
    #[test]
    fn noise_toggle_preserves_each_photos_camera_values() {
        let mut runtime = quattro_runtime();
        let mut session = session();
        for (pointer, enabled) in [
            ("/noise/enabled", false),
            ("/detail/restoration/enabled", false),
            ("/noise/enabled", true),
        ] {
            assert!(apply_as(
                &mut runtime,
                ProcessingFamily::Quattro,
                &[Edit::Assign {
                    pointer: pointer.into(),
                    value: enabled.into()
                }],
                &mut session
            ));
        }
        for (path, chroma) in [("a.x3f", 1), ("b.x3f", 3)] {
            let controls = runtime.settings(Path::new(path)).unwrap();
            assert!(controls.noise.enabled);
            assert!(!controls.detail.restoration.enabled);
            assert_eq!(controls.noise.chroma, chroma);
        }
    }

    #[test]
    fn optional_controls_use_each_photos_defaults_and_automatic_shadow_estimate() {
        let mut runtime = runtime();
        for (path, color) in [("a.x3f", [0.1, 0.2, 0.3]), ("b.x3f", [0.6, 0.5, 0.4])] {
            let photo = runtime.photos.get_mut(Path::new(path)).unwrap();
            photo.settings.as_mut().unwrap().dehaze.shadow = None;
            let basis = photo.settings.clone().unwrap();
            runtime.receive_estimate(Path::new(path), &basis, Some(color));
        }
        let edits = [
            Edit::Optional {
                pointer: "/detail/sharpening/camera_amount".into(),
                enabled: true,
            },
            Edit::Optional {
                pointer: "/dehaze/shadow".into(),
                enabled: true,
            },
        ];
        assert!(apply(&mut runtime, &edits, &mut session()));
        for (path, amount, color) in [
            ("a.x3f", 0.2, [0.1, 0.2, 0.3]),
            ("b.x3f", 0.7, [0.6, 0.5, 0.4]),
        ] {
            let settings = runtime.settings(Path::new(path)).unwrap();
            assert_eq!(settings.detail.sharpening.camera_amount, Some(amount));
            assert_eq!(settings.dehaze.shadow, Some(color));
        }
        assert!(apply(
            &mut runtime,
            &[Edit::Optional {
                pointer: "/detail/sharpening/camera_amount".into(),
                enabled: false
            }],
            &mut session()
        ));
        assert!(runtime.photos.values().all(|photo| photo
            .settings
            .as_ref()
            .unwrap()
            .detail
            .sharpening
            .camera_amount
            .is_none()));
    }

    #[test]
    fn freezing_the_automatic_shadow_accepts_an_estimate_rendered_at_speed() {
        let mut runtime = runtime();
        for (path, color) in [("a.x3f", [0.1, 0.2, 0.3]), ("b.x3f", [0.6, 0.5, 0.4])] {
            let photo = runtime.photos.get_mut(Path::new(path)).unwrap();
            photo.metadata = Some(Arc::new(crate::metadata::test_metadata(
                [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
            )));
            photo.settings.as_mut().unwrap().dehaze.shadow = None;
            // The reply that brought the estimate rendered the view at Speed.
            let mut basis = photo.settings.clone().unwrap().into_request();
            basis.parameters.processing_quality = foveonic::render::ProcessingQuality::Speed;
            runtime.receive_estimate(Path::new(path), &basis.recipe, Some(color));
        }
        let freeze = Edit::Optional {
            pointer: "/dehaze/shadow".into(),
            enabled: true,
        };
        assert!(apply(&mut runtime, &[freeze], &mut session()));
        for (path, color) in [("a.x3f", [0.1, 0.2, 0.3]), ("b.x3f", [0.6, 0.5, 0.4])] {
            assert_eq!(
                runtime.settings(Path::new(path)).unwrap().dehaze.shadow,
                Some(color)
            );
        }
    }

    #[test]
    fn mixed_camera_edits_clamp_to_each_targets_supported_range() {
        let mut runtime = runtime();
        for (path, model, exposure) in [
            ("a.x3f", "SIGMA sd Quattro", 3.9),
            ("b.x3f", "SIGMA DP2 Merrill", 2.9),
        ] {
            let photo = runtime.photos.get_mut(Path::new(path)).unwrap();
            photo.metadata = Some(Arc::new(crate::metadata::test_metadata(
                [("CAMMODEL".into(), model.into())].into(),
            )));
            let settings = photo.settings.as_mut().unwrap();
            settings.exposure = exposure;
            settings.detail.sharpening.camera_amount = Some(0.25);
        }
        assert!(apply(
            &mut runtime,
            &[
                number("/exposure", 0.5, [-4., 4.]),
                number("/detail/sharpening/camera_amount", -0.5, [-2., 2.]),
            ],
            &mut session()
        ));
        let quattro = runtime.settings(Path::new("a.x3f")).unwrap();
        let merrill = runtime.settings(Path::new("b.x3f")).unwrap();
        assert_eq!((quattro.exposure, merrill.exposure), (4., 3.4));
        assert_eq!(quattro.detail.sharpening.camera_amount, Some(0.));
        assert_eq!(merrill.detail.sharpening.camera_amount, Some(0.));
    }

    #[test]
    fn pending_metadata_blocks_only_dependent_manual_actions() {
        let mut runtime = runtime();
        for photo in runtime.photos.values_mut() {
            photo.metadata = Some(Arc::new(crate::metadata::test_metadata(
                [("CAMMODEL".into(), "SIGMA sd Quattro".into())].into(),
            )));
            photo.defaults = None;
            photo.settings.as_mut().unwrap().exposure = 0.;
            photo.settings.as_mut().unwrap().rendering = foveonic::render::Rendering::Monochrome;
        }
        assert!(!runtime.targets().all(|photo| photo
            .numeric_settings(None)
            .detail
            .sharpening
            .camera_amount
            .is_some()));
        let off = Edit::Optional {
            pointer: "/detail/sharpening/camera_amount".into(),
            enabled: true,
        };
        assert!(!apply(
            &mut runtime,
            std::slice::from_ref(&off),
            &mut session()
        ));
        assert!(runtime.photos.values().all(|photo| photo
            .settings
            .as_ref()
            .unwrap()
            .detail
            .sharpening
            .camera_amount
            .is_none()));
        assert!(apply(
            &mut runtime,
            &[number("/exposure", 0.25, [-2., 2.])],
            &mut session()
        ));
        for photo in runtime.photos.values_mut() {
            let mut defaults = Recipe::default();
            defaults.detail.sharpening.camera_amount = Some(1.3);
            photo.defaults = Some(defaults);
        }
        assert!(runtime.targets().all(|photo| photo
            .numeric_settings(None)
            .detail
            .sharpening
            .camera_amount
            .is_some()));
        assert!(apply(&mut runtime, &[off], &mut session()));
        assert!(runtime.photos.values().all(|photo| photo
            .settings
            .as_ref()
            .unwrap()
            .detail
            .sharpening
            .camera_amount
            == Some(1.3)));
    }

    #[test]
    fn automatic_manual_round_trip_uses_automatic_default_not_the_previous_manual_value() {
        let mut runtime = runtime();
        for photo in runtime.photos.values_mut() {
            photo
                .settings
                .as_mut()
                .unwrap()
                .detail
                .sharpening
                .camera_amount = None;
            let mut defaults = Recipe::default();
            defaults.detail.sharpening.camera_amount = Some(0.25);
            photo.defaults = Some(defaults);
        }
        assert!(apply(
            &mut runtime,
            &[Edit::Optional {
                pointer: "/detail/sharpening/camera_amount".into(),
                enabled: true
            }],
            &mut session()
        ));
        assert!(runtime.photos.values().all(|photo| photo
            .settings
            .as_ref()
            .unwrap()
            .detail
            .sharpening
            .camera_amount
            == Some(0.25)));
    }

    #[test]
    fn missing_calibration_leaves_exposure_editable() {
        let mut runtime = runtime();
        for photo in runtime.photos.values_mut() {
            photo.metadata = Some(Arc::new(crate::metadata::test_metadata(
                [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
            )));
            let mut s = photo.settings.clone().unwrap();
            s.white_balance = "Overcast".into();
            photo.set_settings(s);
        }
        assert!(!runtime.targets().all(|photo| photo
            .numeric_settings(None)
            .detail
            .sharpening
            .camera_amount
            .is_some()));
        assert!(apply(
            &mut runtime,
            &[number("/exposure", -0.25, [-4., 4.])],
            &mut session()
        ));
    }

    #[test]
    fn captured_reset_values_remain_individual() {
        let mut runtime = quattro_runtime();
        for photo in runtime.photos.values_mut() {
            photo.settings.as_mut().unwrap().noise.chroma = 4;
        }
        let edit = Edit::Reset {
            pointer: "/noise/chroma".into(),
            camera: false,
        };
        assert!(apply_as(
            &mut runtime,
            ProcessingFamily::Quattro,
            &[edit],
            &mut session()
        ));
        assert_eq!(
            runtime.settings(Path::new("a.x3f")).unwrap().noise.chroma,
            1
        );
        assert_eq!(
            runtime.settings(Path::new("b.x3f")).unwrap().noise.chroma,
            3
        );
    }

    #[test]
    fn automatic_exposure_shows_and_edits_each_captures_computed_value() {
        let mut runtime = runtime();
        for (path, compensation) in [("a.x3f", "-1"), ("b.x3f", "-2")] {
            let photo = runtime.photos.get_mut(Path::new(path)).unwrap();
            photo.metadata = Some(Arc::new(crate::metadata::test_metadata(
                [
                    ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
                    ("EXPCOMP".into(), compensation.into()),
                ]
                .into(),
            )));
            photo.settings.as_mut().unwrap().exposure_auto = true;
        }
        let snapshots = runtime.numeric_snapshots();
        assert_eq!(snapshots[0].exposure, 1.);
        assert_eq!(snapshots[1].exposure, 2.);
        assert!(apply(
            &mut runtime,
            &[number("/exposure", 0.5, [-4., 4.])],
            &mut session()
        ));
        assert_eq!(runtime.settings(Path::new("a.x3f")).unwrap().exposure, 1.5);
        assert_eq!(runtime.settings(Path::new("b.x3f")).unwrap().exposure, 2.5);
        assert!(runtime.photos.values().all(|photo| !photo
            .settings
            .as_ref()
            .unwrap()
            .exposure_auto));
    }
    #[test]
    fn exposure_drag_uses_the_effective_value_even_without_a_recommendation() {
        let mut runtime = runtime();
        for (path, compensation) in [("a.x3f", None), ("b.x3f", Some("-1"))] {
            let mut properties = std::collections::BTreeMap::<String, String>::new();
            properties.insert("CAMMODEL".into(), "SIGMA DP2 Merrill".into());
            if let Some(compensation) = compensation {
                properties.insert("EXPCOMP".into(), compensation.into());
            }
            let photo = runtime.photos.get_mut(Path::new(path)).unwrap();
            photo.metadata = Some(Arc::new(crate::metadata::test_metadata(
                properties.into_iter().collect(),
            )));
            photo.settings.as_mut().unwrap().exposure_auto = true;
        }
        assert!(apply(
            &mut runtime,
            &[number("/exposure", 0.5, [-4., 4.])],
            &mut session()
        ));
        for (path, expected) in [("a.x3f", 0.5), ("b.x3f", 1.5)] {
            let settings = runtime.settings(Path::new(path)).unwrap();
            assert_eq!(settings.exposure, expected);
            assert!(!settings.exposure_auto);
        }
    }
}
