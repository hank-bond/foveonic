//! Draws mixed-value controls and prepares per-photo assignments for the shared recipe writer.

use eframe::egui;
use foveonic::render::{controls, Recipe};
use foveonic::source::{Metadata, MetadataSummary};
use foveonic_widgets::{Automatic, Gesture, Number};
use serde::Serialize;
use serde_json::Value;
use std::{ops::RangeInclusive, path::PathBuf, sync::Arc};

#[derive(Clone, Debug, PartialEq)]
pub enum NumberChange {
    Drag {
        start: Arc<[f64]>,
        offset: f64,
    },
    Relative(f64),
    Nudge {
        coarse: f64,
        fine: f64,
        step: Option<f64>,
        integral: bool,
    },
    Set(f64),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub enum Mapping {
    #[default]
    Identity,
    Saturation,
}
impl Mapping {
    pub(crate) fn control(self, value: f64) -> f64 {
        match self {
            Self::Identity => value,
            Self::Saturation => f64::from(
                foveonic::render::PerceptualControls::saturation_to_control(value as f32),
            ),
        }
    }
    fn stored(self, value: f64) -> f64 {
        match self {
            Self::Identity => value,
            Self::Saturation => f64::from(
                foveonic::render::PerceptualControls::saturation_from_control(value as f32),
            ),
        }
    }
}
/// The recipe field a widget addresses on each participating photograph.
#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    Fixed(String),
    ByRendering {
        color: &'static str,
        monochrome: &'static str,
    },
    ByCaptureOrientation {
        upright: String,
        quarter_turn: String,
    },
}

impl From<String> for Binding {
    fn from(pointer: String) -> Self {
        Self::Fixed(pointer)
    }
}

impl From<&str> for Binding {
    fn from(pointer: &str) -> Self {
        Self::Fixed(pointer.to_owned())
    }
}

impl Binding {
    pub fn for_target(&self, target: &Target) -> &str {
        self.resolve(&target.settings, target.camera.as_ref().map(Camera::record))
    }

    pub fn resolve(&self, settings: &Recipe, record: Option<&MetadataSummary>) -> &str {
        match self {
            Self::Fixed(pointer) => pointer,
            Self::ByCaptureOrientation {
                upright,
                quarter_turn,
            } => {
                let capture = record.expect("orientation controls require a camera record");
                if capture.extent.orientation.is_multiple_of(180) {
                    upright
                } else {
                    quarter_turn
                }
            }
            Self::ByRendering { color, monochrome } => {
                if settings.is_monochrome() {
                    monochrome
                } else {
                    color
                }
            }
        }
    }

    fn check(&self) {
        match self {
            Self::Fixed(pointer) => check_path(pointer),
            Self::ByCaptureOrientation {
                upright,
                quarter_turn,
            } => {
                check_path(upright);
                check_path(quarter_turn);
            }
            Self::ByRendering { color, monochrome } => {
                check_path(color);
                check_path(monochrome);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Reset {
        pointer: Binding,
        camera: bool,
    },
    Optional {
        pointer: Binding,
        enabled: bool,
    },
    Number {
        pointer: Binding,
        change: NumberChange,
        range: [f64; 2],
        mapping: Mapping,
    },
    Assign {
        pointer: Binding,
        value: Value,
    },
}
/// A recipe field and the type of its value, so a writer names what it changes.
pub struct Field<T>(&'static str, std::marker::PhantomData<fn() -> T>);
impl<T> Clone for Field<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Field<T> {}
impl<T> Field<T> {
    pub fn id(self) -> &'static str {
        self.0
    }
    const fn new(pointer: &'static str) -> Self {
        Self(pointer, std::marker::PhantomData)
    }
}
impl Edit {
    /// Set `field` to `value`.
    pub fn set<T: Serialize>(field: Field<T>, value: &T) -> Self {
        Self::Assign {
            pointer: field.id().into(),
            value: serde_json::to_value(value).expect("recipe fields serialize"),
        }
    }
    pub fn can_apply(
        &self,
        values: &Value,
        settings: &Recipe,
        record: Option<&MetadataSummary>,
    ) -> bool {
        match self {
            Self::Number { pointer, .. } => values
                .pointer(pointer.resolve(settings, record))
                .is_some_and(Value::is_number),
            Self::Optional {
                pointer,
                enabled: true,
            } => values
                .pointer(pointer.resolve(settings, record))
                .is_some_and(|v| !v.is_null()),
            _ => true,
        }
    }

    pub fn binding(&self) -> &Binding {
        match self {
            Self::Number { pointer, .. }
            | Self::Reset { pointer, .. }
            | Self::Assign { pointer, .. }
            | Self::Optional { pointer, .. } => pointer,
        }
    }
}

/// A numeric row names its amount and any separate Auto switch together.
pub struct Amount<T> {
    field: Field<T>,
    switch: Option<Field<bool>>,
}
impl<T> Amount<T> {
    const fn new(pointer: &'static str) -> Self {
        Self {
            field: Field::new(pointer),
            switch: None,
        }
    }
}

/// Fields that writers set as a whole.
pub mod field {
    use super::{Amount, Field};
    use foveonic::render::{
        AdvancedColorControls, AutoExposureCompensation, MerrillBandingControls,
        MerrillSpeckleControls, Noise, Restoration, Sharpening, WhiteBalanceBias,
    };
    pub const WHITE_BALANCE_BIAS: Field<WhiteBalanceBias> = Field::new("/white_balance_bias");
    pub const DEHAZE_SHADOW: Field<Option<[f32; 3]>> = Field::new("/dehaze/shadow");
    pub const COLOR_RANGES: Field<AdvancedColorControls> =
        Field::new("/photographic/color_editor/advanced");
    pub const PREVENT_COLOR_CLIPPING: Field<bool> = Field::new("/prevent_color_clipping");
    pub const EXPOSURE: Amount<f32> = Amount {
        field: Field::new("/exposure"),
        switch: Some(EXPOSURE_AUTO),
    };
    pub const EXPOSURE_AUTO: Field<bool> = Field::new("/exposure_auto");
    pub const EXPOSURE_AUTO_COMPENSATION: Field<AutoExposureCompensation> =
        Field::new("/exposure_auto_compensation");
    pub const CONTRAST: Amount<f64> = Amount::new("/tone/contrast");
    pub const SHADOWS: Amount<f64> = Amount::new("/tone/shadows");
    pub const HIGHLIGHTS: Amount<f64> = Amount::new("/tone/highlights");
    pub const HDR_SHADOWS: Amount<f32> = Amount::new("/tonal_ranges/shadows");
    pub const HDR_HIGHLIGHTS: Amount<f32> = Amount::new("/tonal_ranges/highlights");
    pub const HDR_BLACKS: Amount<f32> = Amount::new("/tonal_ranges/blacks");
    pub const HDR_WHITES: Amount<f32> = Amount::new("/tonal_ranges/whites");
    pub const BRIGHTNESS: Amount<f32> = Amount::new("/photographic/brightness");
    pub const CLARITY: Amount<f32> = Amount::new("/photographic/local_contrast");
    pub const TONE_ENABLED: Field<bool> = Field::new("/tone_enabled");
    pub const SATURATION_ENABLED: Field<bool> = Field::new("/saturation_enabled");
    pub const COLOR_EDITOR_ENABLED: Field<bool> = Field::new("/color_editor_enabled");
    pub const SHARPENING_ENABLED: Field<bool> = Field::new(Sharpening::ENABLED.id);
    pub const NOISE_ENABLED: Field<bool> = Field::new(Noise::ENABLED.id);
    pub const DETAIL_ENABLED: Field<bool> = Field::new(Restoration::ENABLED.id);
    pub const SPECKLES_ENABLED: Field<bool> = Field::new(MerrillSpeckleControls::ENABLED.id);
    pub const HIGHLIGHT_RESTORATION: Field<bool> = Field::new("/highlight_restoration");
    pub const ROW_CORRECTION: Field<bool> = Field::new(MerrillBandingControls::ROW_CORRECTION.id);
    pub const BANDING_ENABLED: Field<bool> = Field::new(MerrillBandingControls::ENABLED.id);
}
/// Project ordered widget edits onto the complete controls they touch.
pub fn assignments(
    mut encoded: Value,
    edits: &[Edit],
    index: usize,
    settings: &Recipe,
    record: &MetadataSummary,
    defaults: &foveonic::render::RecipeDefaults,
) -> Result<controls::Entries, controls::Skipped> {
    let mut exposure_auto = None;
    for edit in edits {
        let pointer = edit.binding().resolve(settings, Some(record));
        if let Edit::Assign { value, .. } = edit {
            if encoded.pointer(pointer).is_none() {
                if let Some((parent, key)) = pointer.rsplit_once('/') {
                    if let Some(object) = encoded.pointer_mut(parent).and_then(Value::as_object_mut)
                    {
                        object.insert(key.replace("~1", "/").replace("~0", "~"), value.clone());
                    }
                }
            }
        }
        let Some(slot) = encoded.pointer_mut(pointer) else {
            continue;
        };
        let next = match edit {
            Edit::Reset { camera, .. } => {
                let (recipe, skipped) = crate::editor::reset_recipe(
                    record,
                    settings,
                    false,
                    (!camera).then_some(defaults),
                )
                .map_err(|error| controls::Skipped {
                    id: pointer.to_owned(),
                    value: Value::Null,
                    why: controls::Why::Invalid(error.to_string()),
                })?;
                if let Some(refused) = skipped.into_iter().find(|skip| skip.id == pointer) {
                    return Err(refused);
                }
                if pointer == field::EXPOSURE.field.id() {
                    exposure_auto = Some(recipe.exposure_auto);
                }
                let mut recipe = serde_json::to_value(recipe).expect("a recipe serializes");
                let Some(value) = recipe.pointer_mut(pointer) else {
                    continue;
                };
                // Related controls can narrow the legal range independently on each photo.
                if let (Some(amount), Some(bounds)) = (
                    value.as_f64(),
                    foveonic::render::controls::dependent_range(pointer, settings),
                ) {
                    let limited = amount.clamp(bounds[0], bounds[1]);
                    if limited != amount {
                        *value = if slot.is_u64() {
                            Value::from(limited as u64)
                        } else {
                            Value::from(limited)
                        };
                    }
                }
                value.take()
            }
            Edit::Optional { enabled: false, .. } => Value::Null,
            Edit::Optional { enabled: true, .. } => continue,
            Edit::Assign { value, .. } => value.clone(),
            Edit::Number {
                change,
                range,
                mapping,
                ..
            } => {
                let Some(old) = slot.as_f64() else { continue };
                let bounds = crate::multi_edit_runtime::control_range(pointer, settings, record)
                    .unwrap_or(*range);
                let value = change.applied(index, mapping.control(old), bounds);
                let value = mapping.stored(value);
                if !value.is_finite() {
                    continue;
                }
                if slot.is_u64() {
                    Value::from(value.round().max(0.) as u64)
                } else if slot.is_i64() {
                    Value::from(value.round() as i64)
                } else {
                    Value::from(value)
                }
            }
        };
        *slot = next;
    }
    let mut entries = controls::assignments(
        &encoded,
        record.family,
        edits
            .iter()
            .map(|edit| edit.binding().resolve(settings, Some(record))),
    );
    if let Some(on) = exposure_auto {
        entries.insert(field::EXPOSURE_AUTO.id().into(), Value::Bool(on));
    }
    Ok(entries)
}

#[derive(Clone)]
struct Property {
    pointer: Binding,
    mapping: Mapping,
}
pub enum Camera {
    Full(Arc<Metadata>),
    Summary(Box<MetadataSummary>),
}

impl Camera {
    pub fn record(&self) -> &MetadataSummary {
        match self {
            Self::Full(metadata) => &metadata.record,
            Self::Summary(record) => record,
        }
    }
}

/// Keep each photo's inputs together when a row edits part of the selection.
pub struct Target {
    pub path: PathBuf,
    pub settings: Recipe,
    values: Value,
    numeric: Value,
    pub camera: Option<Camera>,
    pub defaults_ready: bool,
    pub automatic: std::collections::BTreeMap<String, AutomaticValue>,
}

impl Target {
    pub fn offers(&self, pointer: &str) -> bool {
        self.camera
            .as_ref()
            .is_some_and(|m| controls::offers(m.record().family, pointer))
    }

    pub fn number(&self, pointer: &str) -> Option<f64> {
        self.numeric.pointer(pointer)?.as_f64()
    }

    pub fn new(path: PathBuf, settings: Recipe, numeric: &Recipe) -> Self {
        Self {
            path,
            values: serde_json::to_value(&settings).expect("a recipe serializes"),
            settings,
            numeric: serde_json::to_value(numeric).expect("numeric settings serialize"),
            camera: None,
            defaults_ready: true,
            automatic: Default::default(),
        }
    }
}

#[derive(Clone, Default)]
pub struct Targets(Arc<[Arc<Target>]>);

impl Targets {
    pub fn current(ctx: &egui::Context) -> Self {
        ctx.data_mut(|d| d.get_temp::<State>(id()))
            .map(|s| s.targets)
            .unwrap_or_default()
    }

    pub fn supporting(&self, pointer: &str) -> Self {
        self.filter(|t| t.offers(pointer))
    }

    pub fn matching(&self, accepts: impl Fn(&Recipe) -> bool) -> Self {
        self.filter(|target| accepts(&target.settings))
    }

    pub fn filter(&self, accepts: impl Fn(&Target) -> bool) -> Self {
        Self(self.0.iter().filter(|t| accepts(t)).cloned().collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Target> {
        self.0.iter().map(AsRef::as_ref)
    }

    pub fn subset(&self, indices: &[usize]) -> Self {
        Self(indices.iter().map(|&i| self.0[i].clone()).collect())
    }

    pub fn first(&self) -> Option<&Target> {
        self.0.first().map(AsRef::as_ref)
    }

    pub fn show<R>(&self, ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
        let replace = |ctx: &egui::Context, targets| {
            ctx.data_mut(|d| {
                std::mem::replace(
                    &mut d.get_temp_mut_or_default::<State>(id()).targets,
                    targets,
                )
            })
        };
        let previous = replace(ui.ctx(), self.clone());
        let result = draw(ui);
        replace(ui.ctx(), previous);
        result
    }
}

#[derive(Clone)]
pub struct Batch {
    pub paths: Vec<PathBuf>,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Default)]
struct State {
    focused: Option<Arc<Target>>,
    targets: Targets,
    mixed_override: Option<bool>,
    batches: Vec<Batch>,
    property: Option<Property>,
    choice_clicked: bool,
}
fn id() -> egui::Id {
    egui::Id::unique("viewport editing controls")
}
pub fn begin(ctx: &egui::Context, targets: Vec<Arc<Target>>, selected: Option<&std::path::Path>) {
    ctx.data_mut(|data| {
        data.insert_temp(
            id(),
            State {
                focused: selected
                    .and_then(|path| targets.iter().find(|target| target.path == path).cloned()),
                targets: Targets(targets.into()),
                ..Default::default()
            },
        )
    });
}

#[cfg(test)]
pub fn begin_with_numeric(ctx: &egui::Context, authored: Vec<Recipe>, numeric: Vec<Recipe>) {
    let targets = authored
        .into_iter()
        .zip(numeric)
        .enumerate()
        .map(|(index, (settings, numeric))| {
            Arc::new(Target::new(index.to_string().into(), settings, &numeric))
        })
        .collect();
    begin(ctx, targets, None);
}

/// Scope the entire widget, including egui's text edit and drag state, to its targets.
pub fn selection_id(ctx: &egui::Context) -> Option<egui::Id> {
    let targets = Targets::current(ctx);
    targets.first()?;
    let property = property(ctx);
    Some(targets.iter().fold(id(), |id, t| {
        let field = property.as_ref().map(|p| p.pointer.for_target(t));
        id.with((&t.path, field))
    }))
}
fn available(ctx: &egui::Context, binding: &Binding) -> bool {
    Targets::current(ctx).iter().all(|t| {
        let pointer = binding.for_target(t);
        if pointer.is_empty() {
            return true;
        }
        (t.values.pointer(pointer).is_some() || t.numeric.pointer(pointer).is_some())
            && t.camera
                .as_ref()
                .is_none_or(|m| controls::offers(m.record().family, pointer))
    })
}
/// With several photographs, offer only options every one of them has.
pub fn camera_choice_available(ctx: &egui::Context, pointer: &str, option: &str) -> bool {
    Targets::current(ctx).0.iter().all(|t| {
        t.camera
            .as_ref()
            .is_none_or(|m| controls::camera_offers(pointer, m.record(), option))
    })
}
pub fn finish_panel(ctx: &egui::Context) -> Vec<Batch> {
    let released = ctx.input(|i| !i.pointer.primary_down());
    ctx.data_mut(|data| {
        if released {
            data.remove::<Press>(press_id());
        }
        data.remove_temp::<State>(id())
            .map_or_else(Vec::new, |s| s.batches)
    })
}
#[cfg(test)]
pub fn finish(ctx: &egui::Context) -> Vec<Edit> {
    let mut batches = finish_panel(ctx);
    assert!(batches.len() <= 1);
    batches.pop().map_or_else(Vec::new, |batch| batch.edits)
}
pub fn active(ctx: &egui::Context) -> bool {
    !Targets::current(ctx).is_empty()
}
/// Sections using shared defaults wait for every participating photo’s metadata.
pub fn all_defaults_ready(ctx: &egui::Context) -> bool {
    Targets::current(ctx).0.iter().all(|t| t.defaults_ready)
}

pub fn several(ctx: &egui::Context) -> bool {
    Targets::current(ctx).len() > 1
}
fn property(ctx: &egui::Context) -> Option<Property> {
    ctx.data_mut(|d| d.get_temp::<State>(id()))?.property
}
pub(crate) fn observed_property(ctx: &egui::Context) -> Option<(String, Mapping)> {
    let p = property(ctx)?;
    Some((p.shared_pointer(&Targets::current(ctx))?, p.mapping))
}
impl Property {
    fn within_color_range(&self) -> bool {
        matches!(&self.pointer, Binding::Fixed(id) if id.starts_with(field::COLOR_RANGES.id()))
    }

    fn shared_pointer(&self, targets: &Targets) -> Option<String> {
        let mut fields = targets.iter().map(|t| self.pointer.for_target(t));
        let first = fields.next()?;
        fields.all(|field| field == first).then(|| first.to_owned())
    }
}
pub fn different(ctx: &egui::Context, pointer: &str) -> bool {
    different_by(ctx, |_| pointer)
}

fn different_by<'a>(ctx: &egui::Context, pointer: impl Fn(&Target) -> &'a str) -> bool {
    ctx.data_mut(|d| d.get_temp::<State>(id()))
        .is_some_and(|s| {
            let mut values = s.targets.0.iter().map(|t| t.values.pointer(pointer(t)));
            let first = values.next();
            first.is_some() && values.any(|v| Some(v) != first)
        })
}
pub fn mixed(ctx: &egui::Context) -> bool {
    if let Some(value) = ctx
        .data_mut(|d| d.get_temp::<State>(id()))
        .and_then(|s| s.mixed_override)
    {
        return value;
    }
    property(ctx).is_some_and(|p| different_by(ctx, |t| p.pointer.for_target(t)))
}
pub fn compound<R>(
    ui: &mut egui::Ui,
    pointers: &[&str],
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let Some(first) = pointers.first() else {
        return contents(ui);
    };
    field(ui, *first, |ui| {
        let previous = ui
            .ctx()
            .data_mut(|d| d.get_temp::<State>(id()))
            .and_then(|s| s.mixed_override);
        let mixed = pointers.iter().any(|p| different(ui.ctx(), p));
        if active(ui.ctx()) {
            ui.ctx().data_mut(|d| {
                let mut s = d.get_temp::<State>(id()).unwrap();
                s.mixed_override = Some(mixed);
                d.insert_temp(id(), s);
            });
        }
        let result = contents(ui);
        if active(ui.ctx()) {
            ui.ctx().data_mut(|d| {
                let mut s = d.get_temp::<State>(id()).unwrap();
                s.mixed_override = previous;
                d.insert_temp(id(), s);
            });
        }
        result
    })
}
pub fn choice_clicked(ctx: &egui::Context) {
    if active(ctx) && property(ctx).is_some() {
        ctx.data_mut(|d| {
            let mut s = d.get_temp::<State>(id()).unwrap();
            s.choice_clicked = true;
            d.insert_temp(id(), s);
        });
    }
}
/// A recipe with every optional group present, as JSON, so any path a
/// control may use resolves in it.
static EVERY_FIELD: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    let mut recipe = Recipe {
        highlight_amount: Some(0.),
        highlight_threshold_ev: Some(0.),
        ..Default::default()
    };
    recipe.detail.sharpening.camera_amount = Some(0.);
    recipe.detail.restoration.monochrome_smooth_crisp = Some(0.);
    recipe.dehaze.shadow = Some([0.; 3]);
    let ranges = &mut recipe.photographic.color_editor.advanced;
    ranges.count = 1;
    // An empty name is not saved, so name the entry to keep its path.
    ranges.ranges[0].name.push_str("named");
    serde_json::to_value(recipe).expect("a recipe serializes")
});

/// Panic on a path that names no recipe field or no control of the engine's
/// table. Such a control would draw disabled and drop its edits without a
/// sign, or be left out of presets and pastes, so it must fail in tests and
/// smoke runs instead. A list index stands for any entry.
fn check_path(pointer: &str) {
    static SMOKE_RUN: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("FOVEONIC_GUI_SMOKE_DIR").is_some());
    if !(cfg!(any(debug_assertions, test)) || *SMOKE_RUN) || pointer.is_empty() {
        return;
    }
    let any_entry: Vec<_> = pointer
        .split('/')
        .map(|part| {
            if part.parse::<usize>().is_ok() {
                "0"
            } else {
                part
            }
        })
        .collect();
    assert!(
        EVERY_FIELD.pointer(&any_entry.join("/")).is_some(),
        "{pointer} names no recipe field"
    );
    assert!(
        foveonic::source::ProcessingFamily::ALL
            .into_iter()
            .any(|family| foveonic::render::controls::offers(family, pointer)),
        "{pointer} is no control in the engine's table"
    );
}

fn push(ctx: &egui::Context, edit: Edit) {
    push_for(ctx, &Targets::current(ctx), edit)
}
fn push_for(ctx: &egui::Context, targets: &Targets, edit: Edit) {
    if targets.is_empty() {
        return;
    }
    edit.binding().check();
    ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<State>(id());
        let paths: Vec<_> = targets.iter().map(|t| t.path.clone()).collect();
        if let Some(batch) = s.batches.last_mut().filter(|b| b.paths == paths) {
            batch.edits.push(edit);
        } else {
            s.batches.push(Batch {
                paths,
                edits: vec![edit],
            });
        }
    });
}
pub fn field<R>(
    ui: &mut egui::Ui,
    pointer: impl Into<Binding>,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    mapped_field(ui, pointer, Mapping::Identity, contents)
}
#[cfg(test)]
pub fn record_binding(ctx: &egui::Context, pointer: &str) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<std::collections::BTreeSet<String>>(id())
            .insert(pointer.to_owned())
    });
}

#[cfg(test)]
pub fn bindings(ctx: &egui::Context) -> std::collections::BTreeSet<String> {
    ctx.data_mut(|d| d.get_temp(id()).unwrap_or_default())
}

pub fn mapped_field<R>(
    ui: &mut egui::Ui,
    pointer: impl Into<Binding>,
    mapping: Mapping,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    if !active(ui.ctx()) {
        return contents(ui);
    }
    let pointer = pointer.into();
    pointer.check();
    #[cfg(test)]
    for t in Targets::current(ui.ctx()).iter() {
        record_binding(ui.ctx(), pointer.for_target(t));
    }
    let enabled = available(ui.ctx(), &pointer);
    let previous = property(ui.ctx());
    if active(ui.ctx()) {
        ui.ctx().data_mut(|d| {
            let mut s = d.get_temp::<State>(id()).unwrap();
            s.property = Some(Property {
                pointer: pointer.clone(),
                mapping,
            });
            d.insert_temp(id(), s);
        });
    }
    let response = ui.add_enabled_ui(enabled, contents);
    if !enabled {
        response
            .response
            .on_disabled_hover_text("This adjustment is not shared by every selected photo.");
    }
    let result = response.inner;
    if active(ui.ctx()) {
        ui.ctx().data_mut(|d| {
            let mut s = d.get_temp::<State>(id()).unwrap();
            s.property = previous;
            d.insert_temp(id(), s);
        });
    }
    result
}
/// A choice drawn from `value`, the selected photo's. Choosing pushes the chosen value.
pub fn choice<T: Serialize, R>(
    ui: &mut egui::Ui,
    pointer: impl Into<Binding>,
    mut value: T,
    contents: impl FnOnce(&mut egui::Ui, &mut T) -> R,
) -> R {
    let value = &mut value;
    if !active(ui.ctx()) {
        return contents(ui, value);
    }
    field(ui, pointer, |ui| {
        let before = serde_json::to_value(&*value).ok();
        if active(ui.ctx()) {
            ui.ctx().data_mut(|d| {
                let mut s = d.get_temp::<State>(id()).unwrap();
                s.choice_clicked = false;
                d.insert_temp(id(), s);
            });
        }
        let result = contents(ui, value);
        let after = serde_json::to_value(&*value).ok();
        let clicked = ui
            .ctx()
            .data_mut(|d| d.get_temp::<State>(id()))
            .is_some_and(|s| s.choice_clicked);
        if before != after || clicked {
            if let (Some(value), Some(p)) = (after, property(ui.ctx())) {
                push(
                    ui.ctx(),
                    Edit::Assign {
                        pointer: p.pointer,
                        value,
                    },
                );
            }
        }
        result
    })
}
/// One editing photo's Auto choice for an automatic row and the value Auto
/// gives it, once known, in the control's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutomaticValue {
    pub on: bool,
    pub value: Option<f64>,
}
pub fn optional_current(ctx: &egui::Context, enabled: bool) {
    if let Some(p) = property(ctx) {
        optional(ctx, p.pointer, enabled);
    }
}
/// Match the photo that supplies a grouped row's manual setting.
pub fn first_number(ctx: &egui::Context) -> Option<f64> {
    let p = property(ctx)?;
    let targets = Targets::current(ctx);
    let t = targets.first()?;
    let value = t.number(p.pointer.for_target(t))?;
    Some(p.mapping.control(value))
}
pub fn focused_value<T: serde::de::DeserializeOwned>(
    ctx: &egui::Context,
    field: Field<T>,
) -> Option<T> {
    let target = ctx.data_mut(|d| d.get_temp::<State>(id()))?.focused?;
    serde_json::from_value(target.numeric.pointer(field.id())?.clone()).ok()
}
pub fn optional(ctx: &egui::Context, pointer: impl Into<Binding>, enabled: bool) {
    push(
        ctx,
        Edit::Optional {
            pointer: pointer.into(),
            enabled,
        },
    );
}
/// Set `field` to `value` on every editing photo.
pub fn set<T: Serialize>(ctx: &egui::Context, field: Field<T>, value: &T) {
    push(ctx, Edit::set(field, value));
}
pub fn reset(ctx: &egui::Context, pointer: impl Into<Binding>) {
    push(
        ctx,
        Edit::Reset {
            pointer: pointer.into(),
            camera: ctx.input(|i| i.modifiers.alt),
        },
    );
}
pub fn assign(ctx: &egui::Context, pointer: impl Into<Binding>, value: impl Serialize) {
    if let Ok(value) = serde_json::to_value(value) {
        push(
            ctx,
            Edit::Assign {
                pointer: pointer.into(),
                value,
            },
        );
    }
}
pub fn numeric_ready(ctx: &egui::Context) -> bool {
    if !active(ctx) || property(ctx).is_none() {
        return true;
    }
    numeric_values(ctx).is_some()
}

fn numeric_values(ctx: &egui::Context) -> Option<(Property, Vec<f64>)> {
    if !active(ctx) {
        return None;
    }
    let p = property(ctx)?;
    let state = ctx.data_mut(|d| d.get_temp::<State>(id()))?;
    let numbers = state
        .targets
        .0
        .iter()
        .filter_map(|t| t.number(p.pointer.for_target(t)))
        .map(|v| p.mapping.control(v))
        .collect::<Vec<_>>();
    (numbers.len() == state.targets.len()).then_some((p, numbers))
}

fn press_id() -> egui::Id {
    id().with("active numeric press")
}

#[derive(Clone)]
struct Press {
    pass: u64,
    row: egui::Id,
    start: Arc<[f64]>,
    offset: f64,
}

/// The ordered values are private to the editor. Painting and observation use the same range.
pub struct Adjustment {
    targets: Targets,
    property: Option<Property>,
    amounts: Vec<f64>,
    number: Number,
    auto_switch: Option<Field<bool>>,
}

impl Adjustment {
    pub fn bound<T: egui::emath::Numeric>(targets: &Targets, amount: Amount<T>) -> Self {
        let mut row = Self::bind(
            targets.clone(),
            Some(Property {
                pointer: amount.field.id().into(),
                mapping: Mapping::Identity,
            }),
            None,
            amount.switch.is_some(),
            T::INTEGRAL,
        );
        row.auto_switch = amount.switch;
        row
    }

    pub fn current<T: egui::emath::Numeric>(
        ctx: &egui::Context,
        value: T,
        range: RangeInclusive<T>,
        automatic: bool,
    ) -> Self {
        Self::bind(
            Targets::current(ctx),
            property(ctx),
            Some((
                value.to_f64(),
                [range.start().to_f64(), range.end().to_f64()],
            )),
            automatic,
            T::INTEGRAL,
        )
    }

    fn bind(
        targets: Targets,
        property: Option<Property>,
        local: Option<(f64, [f64; 2])>,
        automatic: bool,
        integral: bool,
    ) -> Self {
        let mut bounds = None::<[f64; 2]>;
        let mut amounts = Vec::with_capacity(targets.len());
        let mut all_on = true;
        let mut any_on = false;
        let mut known = true;
        let mut mark = None;
        let mut same = true;
        if let Some(p) = &property {
            for t in targets.iter() {
                let id = p.pointer.for_target(t);
                if let Some(v) = t.number(id) {
                    amounts.push(p.mapping.control(v));
                }
                if let Some(range) = t.camera.as_ref().and_then(|camera| {
                    let record = camera.record();
                    crate::multi_edit_runtime::control_range(id, &t.settings, record).or_else(
                        || {
                            if local.is_some() {
                                return None;
                            }
                            controls::number_range(record.family, id).map(|r| r.map(f64::from))
                        },
                    )
                }) {
                    bounds =
                        Some(bounds.map_or(range, |[lo, hi]| [lo.min(range[0]), hi.max(range[1])]));
                }
                if automatic {
                    let state = t.automatic.get(id);
                    let on = state.is_some_and(|a| a.on);
                    all_on &= on;
                    any_on |= on;
                    let value = state.and_then(|a| a.value);
                    known &= value.is_some();
                    same &= mark.is_none() || mark == value;
                    mark = value;
                }
            }
            if amounts.len() != targets.len() {
                amounts.clear();
            }
        } else {
            amounts.extend(local.map(|(value, _)| value));
            known = false;
        }
        let auto = automatic.then_some(Automatic {
            on: all_on && any_on,
            mixed: any_on && !all_on,
            known,
            mark: mark.filter(|_| known && same),
        });
        let extent = amounts
            .iter()
            .copied()
            .map(|a| [a, a])
            .reduce(|[lo, hi], [v, _]| [lo.min(v), hi.max(v)]);
        Self {
            targets,
            property,
            amounts,
            auto_switch: None,
            number: Number {
                extent,
                bounds: bounds
                    .or_else(|| local.map(|(_, range)| range))
                    .expect("a numeric control declares its range"),
                step: None,
                integral,
                automatic: auto,
            },
        }
    }

    pub fn identity(&self) -> egui::Id {
        self.targets.iter().fold(id(), |id, t| {
            id.with((
                &t.path,
                self.property.as_ref().map(|p| p.pointer.for_target(t)),
            ))
        })
    }

    pub fn show(
        mut self,
        ui: &mut egui::Ui,
        label: &str,
        step: Option<f64>,
        label_hovered: bool,
        default: Option<f64>,
        origin: f64,
    ) -> AdjustmentResult {
        self.number.step = step;
        let output = self.number.show(ui);
        let slider = &output.track;
        let readout = &output.readout;
        let result = self.apply(ui, &output, default, origin);
        #[cfg(test)]
        if let Some(p) = &self.property {
            for t in self.targets.iter() {
                record_binding(ui.ctx(), p.pointer.for_target(t));
            }
        }
        if crate::automation::enabled() {
            let pointer = self
                .property
                .as_ref()
                .and_then(|p| p.shared_pointer(&self.targets));
            crate::automation::control(
                ui,
                crate::automation::ControlInput {
                    label,
                    pointer,
                    mapping: self
                        .property
                        .as_ref()
                        .map_or(Mapping::Identity, |p| p.mapping),
                    slider,
                    readout,
                    values: self.number.extent,
                    range: self.number.bounds,
                    step: step.or(self.number.integral.then_some(1.)),
                    mixed: self.number.mixed(),
                    dragging: result.dragging,
                },
            );
        }
        let hovering = label_hovered || slider.hovered() || readout.hovered();
        if ui.is_enabled() && (result.dragging || (hovering && !ui.input(|i| i.pointer.any_down())))
        {
            if let Some(p) = &self.property {
                let pass = ui.ctx().cumulative_pass_nr();
                ui.data_mut(|data| {
                    for t in self.targets.iter() {
                        data.insert_temp(
                            feedback_id(&t.path),
                            Feedback {
                                pass,
                                pointer: p.pointer.for_target(t).to_owned(),
                                mapping: p.mapping,
                                integral: self.number.integral,
                            },
                        );
                    }
                });
            }
        }
        crate::help::control(output.track, label);
        crate::help::control(output.readout, label);
        result
    }

    // Both surfaces share one press. Only an uninterrupted series of frames
    // with the same participants can use the original amounts.
    fn drag(
        &self,
        ctx: &egui::Context,
        row: egui::Id,
        started: bool,
        offset: Option<f64>,
        result: &mut AdjustmentResult,
    ) -> Option<NumberChange> {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| {
            let mut press = if started && !self.amounts.is_empty() {
                Press {
                    pass,
                    row,
                    start: self.amounts.clone().into(),
                    offset: 0.,
                }
            } else {
                data.get_temp::<Press>(press_id())
                    .filter(|p| p.row == row && p.pass + 1 == pass)?
            };
            press.pass = pass;
            result.dragging = offset.is_some();
            let change = match offset {
                Some(offset) if offset != press.offset => {
                    press.offset = offset;
                    Some(NumberChange::Drag {
                        start: press.start.clone(),
                        offset,
                    })
                }
                _ => None,
            };
            data.insert_temp(press_id(), press);
            change
        })
    }

    fn apply(
        &self,
        ui: &egui::Ui,
        output: &foveonic_widgets::Response,
        default: Option<f64>,
        origin: f64,
    ) -> AdjustmentResult {
        let ctx = ui.ctx();
        let mut result = AdjustmentResult::default();
        let Some(action) = output.gesture.filter(|_| ui.is_enabled()) else {
            return result;
        };
        let bounds = self.number.bounds;
        let change = match action {
            Gesture::Auto | Gesture::ToggleAuto => {
                if let Some(a) = self.number.automatic {
                    if action == Gesture::ToggleAuto && a.on && !self.amounts.is_empty() {
                        result.automatic = Some(false);
                    } else if !a.on && a.known {
                        result.automatic = Some(true);
                    }
                }
                if let (Some(field), Some(on)) = (self.auto_switch, result.automatic) {
                    push_for(ctx, &self.targets, Edit::set(field, &on));
                    result.changed = true;
                }
                None
            }
            Gesture::Reset => match &self.property {
                Some(p) if !p.within_color_range() => {
                    push_for(
                        ctx,
                        &self.targets,
                        Edit::Reset {
                            pointer: p.pointer.clone(),
                            camera: ui.input(|i| i.modifiers.alt),
                        },
                    );
                    result.changed = true;
                    None
                }
                _ => default.map(NumberChange::Set),
            },
            Gesture::Drag { started, offset } => {
                self.drag(ctx, output.track.id, started, offset, &mut result)
            }
            Gesture::Nudge { coarse, fine } => Some(NumberChange::Nudge {
                coarse,
                fine,
                step: self.number.step,
                integral: self.number.integral,
            }),
            Gesture::Set(mut value) => {
                if let Some(step) = self.number.step {
                    value = ((value - origin) / step).round() * step + origin;
                }
                if self.number.automatic.is_none() {
                    value = value.clamp(bounds[0], bounds[1]);
                }
                Some(NumberChange::Set(value))
            }
        };
        if let Some(change) = change {
            if let [value] = self.amounts.as_slice() {
                result.value = Some(
                    change
                        .applied(0, *value, bounds)
                        .clamp(bounds[0], bounds[1]),
                );
            }
            if let Some(p) = &self.property {
                push_for(
                    ctx,
                    &self.targets,
                    Edit::Number {
                        pointer: p.pointer.clone(),
                        mapping: p.mapping,
                        range: bounds,
                        change,
                    },
                );
                result.changed = true;
            }
            if self.number.automatic.is_some_and(|a| a.mixed || a.on) {
                result.automatic = Some(false);
            }
        }
        result
    }
}
#[derive(Default)]
pub struct AdjustmentResult {
    dragging: bool,
    pub value: Option<f64>,
    pub automatic: Option<bool>,
    pub changed: bool,
}

#[derive(Clone)]
struct Feedback {
    pass: u64,
    pointer: String,
    mapping: Mapping,
    integral: bool,
}
fn feedback_id(path: &std::path::Path) -> egui::Id {
    id().with(("feedback", path))
}
pub fn feedback(
    ctx: &egui::Context,
    path: &std::path::Path,
    photos: &crate::multi_edit_runtime::Runtime,
    summary: Option<&MetadataSummary>,
) -> Option<String> {
    let info = ctx.data(|d| d.get_temp::<Feedback>(feedback_id(path)))?;
    if info.pass != ctx.cumulative_pass_nr() {
        return None;
    }
    let value = photos.control_value(path, &info.pointer, summary)?;
    Some(crate::widgets::format_numeric_value(
        info.mapping.control(value),
        info.integral,
    ))
}

impl NumberChange {
    /// Limit gestures to the track. The writer validates absolute assignments.
    fn applied(&self, index: usize, value: f64, bounds: [f64; 2]) -> f64 {
        match self {
            Self::Drag { start, offset: 0. } => return start[index],
            Self::Drag { start, offset } => start[index] + offset,
            Self::Nudge {
                coarse,
                fine,
                step,
                integral,
            } => foveonic_widgets::nudged(value, *coarse, *fine, *step, *integral, bounds),
            Self::Relative(delta) => value + delta,
            Self::Set(value) => return *value,
        }
        .clamp(bounds[0], bounds[1])
    }
}

#[cfg(test)]
pub fn apply(settings: &mut Recipe, edits: &[Edit]) -> bool {
    apply_at(settings, edits, 0)
}

#[cfg(test)]
pub fn apply_at(settings: &mut Recipe, edits: &[Edit], index: usize) -> bool {
    let record =
        crate::metadata::test_metadata([("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into())
            .calibrated(foveonic::source::Calibration::offering(
                &["Sunlight", "Shade"],
                &["Standard", "Vivid"],
            ))
            .record;
    let entries = assignments(
        serde_json::to_value(&*settings).unwrap(),
        edits,
        index,
        settings,
        &record,
        &Default::default(),
    )
    .unwrap();
    let (result, skipped) = controls::apply(&entries, settings, &record);
    assert!(skipped.is_empty(), "{skipped:?}");
    let changed = result != *settings;
    *settings = result;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiscardTextures as _;

    #[test]
    fn paths_of_optional_groups_and_any_list_entry_name_recipe_fields() {
        for path in [
            "/exposure",
            "/noise/chroma",
            "/dehaze/shadow",
            "/highlight_amount",
            "/photographic/color_editor/advanced/0/name",
            "/photographic/color_editor/advanced/7/name",
        ] {
            check_path(path);
        }
    }

    #[test]
    #[should_panic(expected = "/exposur names no recipe field")]
    fn a_misspelt_path_fails_instead_of_disabling_its_control() {
        check_path("/exposur");
    }

    #[test]
    #[should_panic(expected = "names no recipe field")]
    fn a_path_into_a_group_that_was_renamed_fails() {
        check_path("/photographic/no_such_control");
    }

    #[test]
    fn every_named_field_sets_its_recipe_value() {
        let mut settings = Recipe::default();
        settings.white_balance_bias.warmth = 0.3;
        settings.dehaze.shadow = Some([0.1, 0.2, 0.3]);
        settings
            .photographic
            .color_editor
            .advanced
            .push(foveonic::render::AdvancedColorRange {
                hue: 40.,
                ..Default::default()
            });
        settings.prevent_color_clipping = !settings.prevent_color_clipping;
        settings.exposure_auto_compensation = foveonic::render::AutoExposureCompensation::Dial;
        let edits = [
            Edit::set(field::WHITE_BALANCE_BIAS, &settings.white_balance_bias),
            Edit::set(field::DEHAZE_SHADOW, &settings.dehaze.shadow),
            Edit::set(
                field::COLOR_RANGES,
                &settings.photographic.color_editor.advanced,
            ),
            Edit::set(
                field::PREVENT_COLOR_CLIPPING,
                &settings.prevent_color_clipping,
            ),
            Edit::set(
                field::EXPOSURE_AUTO_COMPENSATION,
                &settings.exposure_auto_compensation,
            ),
        ];
        for edit in &edits {
            let mut edited = Recipe::default();
            assert!(
                apply(&mut edited, std::slice::from_ref(edit)),
                "{}",
                edit.binding().resolve(&edited, None)
            );
        }
        let mut edited = Recipe::default();
        assert!(apply(&mut edited, &edits));
        assert_eq!(edited, settings);
    }

    #[test]
    fn relative_edits_compress_at_limits_and_preserve_unrelated_settings() {
        let mut a = Recipe::new("Sunlight", "Standard");
        let mut b = a.clone();
        a.exposure = 4.;
        b.exposure = 1.;
        b.saturation = 0.4;
        let edit = Edit::Number {
            pointer: "/exposure".into(),
            change: NumberChange::Relative(1.),
            range: [-4., 4.],
            mapping: Mapping::Identity,
        };
        assert!(!apply(&mut a, std::slice::from_ref(&edit)));
        assert!(apply(&mut b, std::slice::from_ref(&edit)));
        assert_eq!((a.exposure, b.exposure), (4., 2.));
        assert_eq!(b.saturation, 0.4);
        apply(
            &mut b,
            &[Edit::Reset {
                pointer: "/exposure".into(),
                camera: false,
            }],
        );
        assert_eq!(b.exposure, 0.);
    }
    #[test]
    fn assign_preserves_workspace_policy() {
        use foveonic::render::{ProcessingQuality, RenderParameters, Scale, TiffColorSpace};
        let reduced = RenderParameters {
            working_scale: Scale::new(2).unwrap(),
            dehaze_estimate: true,
            ..Default::default()
        };
        let regional = RenderParameters {
            processing_quality: ProcessingQuality::Speed,
            preview_region: Some([16, 16, 32, 32]),
            patch_storage: Some([0, 0, 80, 80]),
            ..Default::default()
        };
        let export = RenderParameters {
            output_size: Some([600, 400]),
            tiff_color_space: Some(TiffColorSpace::ProPhotoRgb),
            ..Default::default()
        };
        for parameters in [reduced, regional, export] {
            let mut s = foveonic::render::RenderRequest::new("Sunlight", "Standard");
            s.parameters = parameters.clone();
            assert!(apply(
                &mut s.recipe,
                &[Edit::Assign {
                    pointer: "/color_mode".into(),
                    value: Value::from("Vivid")
                }]
            ));
            assert_eq!(s.recipe.color_mode, "Vivid");
            assert_eq!(s.parameters, parameters);
        }
    }
    #[test]
    fn live_group_drag_moves_other_photos_when_active_is_already_at_limit() {
        let ctx = egui::Context::default();
        let mut a = Recipe::new("Sunlight", "Standard");
        a.exposure = 4.;
        let mut b = a.clone();
        b.exposure = 1.;
        b.saturation = 0.3;
        let draw = |time: f64, events: Vec<egui::Event>, a: &Recipe, b: &Recipe| {
            let mut edits = Vec::new();
            let value = a.exposure;
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(420., 90.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        begin_with_numeric(
                            &ctx,
                            vec![a.clone(), b.clone()],
                            vec![a.clone(), b.clone()],
                        );
                        egui::CentralPanel::default().show(ui, |ui| {
                            ui.spacing_mut().slider_width = 300.;
                            field(ui, "/exposure", |ui| {
                                let row = Adjustment::current(ui.ctx(), value, -4. ..=4., false);
                                row.show(ui, "Exposure", None, false, None, 0.);
                            });
                        });
                        edits = finish(&ctx);
                    },
                )
                .discard_textures();
            edits
        };
        assert!(draw(0., vec![], &a, &b).is_empty());
        let at = egui::pos2(214., 18.);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(
            1.,
            vec![egui::Event::PointerMoved(at), button(true)],
            &a,
            &b,
        );
        let edits = draw(
            1.1,
            vec![egui::Event::PointerMoved(at + egui::vec2(30., 0.))],
            &a,
            &b,
        );
        assert!(
            matches!(edits.as_slice(),[Edit::Number {change:NumberChange::Drag {offset,..},..}] if *offset>0.)
        );
        assert!(!apply(&mut a, &edits));
        assert!(apply_at(&mut b, &edits, 1));
        assert_eq!(a.exposure, 4.);
        assert!(b.exposure > 1. && b.exposure < 4.);
        assert_eq!(b.saturation, 0.3);
        let previous = b.exposure;
        let edits = draw(
            1.2,
            vec![egui::Event::PointerMoved(at + egui::vec2(60., 0.))],
            &a,
            &b,
        );
        assert!(
            matches!(edits.as_slice(),[Edit::Number {change:NumberChange::Drag {offset,..},..}] if *offset>0.),
            "each frame of a sustained drag must contribute its pointer movement"
        );
        assert!(apply_at(&mut b, &edits, 1));
        assert!(b.exposure > previous);
        let previous = b.exposure;
        let edits = draw(
            1.3,
            vec![egui::Event::PointerMoved(at + egui::vec2(30., 0.))],
            &a,
            &b,
        );
        assert!(!apply_at(&mut a, &edits, 0));
        assert!(apply_at(&mut b, &edits, 1));
        assert!(b.exposure < previous);
    }

    #[test]
    fn stepped_group_drag_accumulates_small_movements_and_reverses() {
        let ctx = egui::Context::default();
        let mut photos = [
            Recipe::new("Sunlight", "Standard"),
            Recipe::new("Sunlight", "Standard"),
        ];
        photos[1].exposure = -1.;
        let frame = |time: f64, events: Vec<egui::Event>, photos: &mut [Recipe; 2]| {
            let mut edits = Vec::new();
            let value = photos[0].exposure;
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(420., 90.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        begin_with_numeric(&ctx, photos.to_vec(), photos.to_vec());
                        egui::CentralPanel::default().show(ui, |ui| {
                            ui.spacing_mut().slider_width = 300.;
                            field(ui, "/exposure", |ui| {
                                let row = Adjustment::current(ui.ctx(), value, -4. ..=4., false);
                                row.show(ui, "Exposure", Some(1.), false, None, 0.);
                            });
                        });
                        edits = finish(&ctx);
                    },
                )
                .discard_textures();
            for (index, photo) in photos.iter_mut().enumerate() {
                apply_at(photo, &edits, index);
            }
        };
        frame(0., vec![], &mut photos);
        let start = egui::pos2(160., 18.);
        frame(
            1.,
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            &mut photos,
        );
        for index in 1..=6 {
            frame(
                1. + f64::from(index) * 0.1,
                vec![egui::Event::PointerMoved(
                    start + egui::vec2(index as f32 * 4., 0.),
                )],
                &mut photos,
            );
        }
        assert_eq!([photos[0].exposure, photos[1].exposure], [1., 0.]);
        for index in (0..6).rev() {
            frame(
                2. + f64::from(6 - index) * 0.1,
                vec![egui::Event::PointerMoved(
                    start + egui::vec2(index as f32 * 4., 0.),
                )],
                &mut photos,
            );
        }
        assert_eq!([photos[0].exposure, photos[1].exposure], [0., -1.]);
    }
    #[test]
    fn group_reset_and_explicit_assignment_share_values_without_overwriting_other_edits() {
        let mut a = Recipe::new("Sunlight", "Standard");
        let mut b = a.clone();
        a.exposure = -2.;
        b.exposure = 3.;
        b.tone.contrast = 0.4;
        let reset = Edit::Reset {
            pointer: "/exposure".into(),
            camera: false,
        };
        for s in [&mut a, &mut b] {
            assert!(apply(s, std::slice::from_ref(&reset)));
            assert_eq!(s.exposure, 0.);
        }
        let set = Edit::Number {
            pointer: "/exposure".into(),
            change: NumberChange::Set(1.25),
            range: [-4., 4.],
            mapping: Mapping::Identity,
        };
        for s in [&mut a, &mut b] {
            assert!(apply(s, std::slice::from_ref(&set)));
            assert_eq!(s.exposure, 1.25);
        }
        assert_eq!(b.tone.contrast, 0.4);
    }
    #[test]
    fn optional_range_names_insert_and_clear_without_copying_adjustments() {
        let mut source = Recipe::new("Sunlight", "Standard");
        source
            .photographic
            .color_editor
            .advanced
            .push(Default::default())
            .unwrap();
        let mut target = source.clone();
        target.photographic.color_editor.advanced.ranges[0]
            .adjustment
            .lightness = 0.3;
        let name = "/photographic/color_editor/advanced/0/name";
        let rename = Edit::Assign {
            pointer: name.into(),
            value: Value::from("Sky"),
        };
        assert!(apply(&mut source, std::slice::from_ref(&rename)));
        assert!(apply(&mut target, std::slice::from_ref(&rename)));
        assert_eq!(
            target.photographic.color_editor.advanced.ranges[0]
                .name
                .as_str(),
            "Sky"
        );
        assert_eq!(
            target.photographic.color_editor.advanced.ranges[0]
                .adjustment
                .lightness,
            0.3
        );
        // The name field pushes the cleared name, which saved recipes omit.
        let clear = Edit::Assign {
            pointer: name.into(),
            value: Value::from(""),
        };
        assert!(apply(&mut target, std::slice::from_ref(&clear)));
        let saved: Recipe = serde_json::from_value(serde_json::to_value(&target).unwrap()).unwrap();
        assert_eq!(
            saved.photographic.color_editor.advanced,
            target.photographic.color_editor.advanced
        );
        assert!(target.photographic.color_editor.advanced.ranges[0]
            .name
            .is_empty());
        assert_eq!(
            target.photographic.color_editor.advanced.ranges[0]
                .adjustment
                .lightness,
            0.3
        );
    }
}
