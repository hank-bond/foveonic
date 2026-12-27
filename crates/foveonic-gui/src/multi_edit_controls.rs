//! Draws mixed-value controls and prepares per-photo assignments for the shared recipe writer.

use eframe::egui;
use foveonic::render::{controls, Recipe};
use foveonic::source::{Metadata, MetadataSummary};
use serde::Serialize;
use serde_json::Value;
use std::{ops::RangeInclusive, path::PathBuf, sync::Arc};

#[derive(Clone, Debug, PartialEq)]
pub enum NumberChange {
    Drag { start: Arc<[f64]>, offset: f64 },
    Relative(f64),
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
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Reset {
        pointer: String,
        camera: bool,
    },
    Optional {
        pointer: String,
        enabled: bool,
    },
    Number {
        pointer: String,
        change: NumberChange,
        range: [f64; 2],
        mapping: Mapping,
    },
    Assign {
        pointer: String,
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
    pub fn can_apply(&self, values: &Value) -> bool {
        match self {
            Self::Number { pointer, .. } => values.pointer(pointer).is_some_and(Value::is_number),
            Self::Optional {
                pointer,
                enabled: true,
            } => values.pointer(pointer).is_some_and(|v| !v.is_null()),
            _ => true,
        }
    }

    pub fn pointer(&self) -> &str {
        match self {
            Self::Number { pointer, .. }
            | Self::Reset { pointer, .. }
            | Self::Assign { pointer, .. }
            | Self::Optional { pointer, .. } => pointer,
        }
    }
}

/// Fields that writers set as a whole.
pub mod field {
    use super::Field;
    use foveonic::render::{
        AdvancedColorControls, AutoExposureCompensation, RepairThreshold, WhiteBalanceBias,
    };
    pub const WHITE_BALANCE_BIAS: Field<WhiteBalanceBias> = Field::new("/white_balance_bias");
    pub const DEHAZE_SHADOW: Field<Option<[f32; 3]>> = Field::new("/dehaze/shadow");
    pub const COLOR_RANGES: Field<AdvancedColorControls> =
        Field::new("/photographic/color_editor/advanced");
    pub const PREVENT_COLOR_CLIPPING: Field<bool> = Field::new("/prevent_color_clipping");
    pub const EXPOSURE: Field<f32> = Field::new("/exposure");
    pub const EXPOSURE_AUTO: Field<bool> = Field::new("/exposure_auto");
    pub const EXPOSURE_AUTO_COMPENSATION: Field<AutoExposureCompensation> =
        Field::new("/exposure_auto_compensation");
    pub const TONE_ENABLED: Field<bool> = Field::new("/tone_enabled");
    pub const SATURATION_ENABLED: Field<bool> = Field::new("/saturation_enabled");
    pub const COLOR_EDITOR_ENABLED: Field<bool> = Field::new("/color_editor_enabled");
    pub const SHARPENING_ENABLED: Field<bool> = Field::new(super::Recipe::SHARPENING_ENABLED.id);
    pub const CORRECTIONS_ENABLED: Field<bool> = Field::new("/corrections_enabled");
    pub const DESPECKLE: Field<bool> = Field::new("/despeckle");
    pub const HIGHLIGHT_RESTORATION: Field<bool> = Field::new("/highlight_restoration");
    pub const REPAIR: Field<Option<RepairThreshold>> = Field::new("/repair");
    pub const ROW_CORRECTION: Field<bool> = Field::new("/row_correction");
    pub const BANDING_ENABLED: Field<bool> = Field::new("/merrill_banding/enabled");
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
        if let Edit::Assign { pointer, value } = edit {
            if encoded.pointer(pointer).is_none() {
                if let Some((parent, key)) = pointer.rsplit_once('/') {
                    if let Some(object) = encoded.pointer_mut(parent).and_then(Value::as_object_mut)
                    {
                        object.insert(key.replace("~1", "/").replace("~0", "~"), value.clone());
                    }
                }
            }
        }
        let Some(slot) = encoded.pointer_mut(edit.pointer()) else {
            continue;
        };
        let next = match edit {
            Edit::Reset { pointer, camera } => {
                let recipe = crate::editor::reset_recipe(
                    record,
                    settings,
                    false,
                    (!camera).then_some(defaults),
                )
                .map_err(|error| controls::Skipped {
                    id: pointer.clone(),
                    value: Value::Null,
                    why: controls::Why::Invalid(error.to_string()),
                })?;
                if pointer == field::EXPOSURE.id() {
                    exposure_auto = Some(recipe.exposure_auto);
                }
                let mut recipe = serde_json::to_value(recipe).expect("a recipe serializes");
                let Some(value) = recipe.pointer_mut(pointer) else {
                    continue;
                };
                // Related controls can narrow the legal range independently on each photo.
                if let (Some(amount), Some(bounds)) = (
                    value.as_f64(),
                    crate::multi_edit_runtime::dependent_range(pointer, settings),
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
                pointer,
            } => {
                let Some(old) = slot.as_f64() else { continue };
                let start = match change {
                    NumberChange::Drag { start, .. } => start[index],
                    _ => old,
                };
                let bounds = crate::multi_edit_runtime::control_range(
                    pointer,
                    settings,
                    record,
                    Some(start),
                )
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
    let mut entries =
        controls::assignments(&encoded, record.family, edits.iter().map(Edit::pointer));
    if let Some(on) = exposure_auto {
        entries.insert(field::EXPOSURE_AUTO.id().into(), Value::Bool(on));
    }
    Ok(entries)
}

#[derive(Clone)]
struct Property {
    pointer: String,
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
        Self(
            self.0
                .iter()
                .filter(|target| {
                    target
                        .camera
                        .as_ref()
                        .is_some_and(|m| controls::offers(m.record().family, pointer))
                })
                .cloned()
                .collect(),
        )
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
    Some(targets.0.iter().fold(id(), |id, t| id.with(&t.path)))
}
pub fn control_range<T: egui::emath::Numeric>(
    ctx: &egui::Context,
    fallback: RangeInclusive<T>,
) -> RangeInclusive<T> {
    property(ctx)
        .and_then(|p| {
            let targets = Targets::current(ctx);
            targets
                .0
                .iter()
                .filter_map(|target| {
                    crate::multi_edit_runtime::control_range(
                        &p.pointer,
                        &target.settings,
                        target.camera.as_ref()?.record(),
                        target.number(&p.pointer),
                    )
                })
                .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
        })
        .map_or(fallback, |r| T::from_f64(r[0])..=T::from_f64(r[1]))
}
fn available(ctx: &egui::Context, pointer: &str) -> bool {
    if !active(ctx) || pointer.is_empty() {
        return true;
    }
    Targets::current(ctx).0.iter().all(|t| {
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
    ctx.data_mut(|data| {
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
    property(ctx).map(|property| (property.pointer, property.mapping))
}
pub fn different(ctx: &egui::Context, pointer: &str) -> bool {
    ctx.data_mut(|d| d.get_temp::<State>(id()))
        .is_some_and(|s| {
            let mut values = s.targets.0.iter().map(|t| t.values.pointer(pointer));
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
    property(ctx).is_some_and(|p| different(ctx, &p.pointer))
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
        reconstruction: Some(Default::default()),
        highlight_amount: Some(0.),
        highlight_threshold_ev: Some(0.),
        color_dq_gain: Some(0.),
        sharpen_amount: Some(0.),
        monochrome_smooth_crisp: Some(0.),
        ..Default::default()
    };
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
    if !active(ctx) {
        return;
    }
    check_path(edit.pointer());
    ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<State>(id());
        let paths: Vec<_> = s.targets.0.iter().map(|t| t.path.clone()).collect();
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
    pointer: impl Into<String>,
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
    pointer: impl Into<String>,
    mapping: Mapping,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    if !active(ui.ctx()) {
        return contents(ui);
    }
    let pointer = pointer.into();
    check_path(&pointer);
    #[cfg(test)]
    record_binding(ui.ctx(), &pointer);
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
    pointer: impl Into<String>,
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
pub fn automatic_photos(ctx: &egui::Context) -> Option<Vec<AutomaticValue>> {
    let pointer = property(ctx)?.pointer;
    Targets::current(ctx)
        .0
        .iter()
        .map(|t| t.automatic.get(&pointer).copied())
        .collect()
}
pub fn optional_current(ctx: &egui::Context, enabled: bool) {
    if let Some(p) = property(ctx) {
        optional(ctx, p.pointer, enabled);
    }
}
/// Match the photo that supplies a grouped row's manual setting.
pub fn first_number(ctx: &egui::Context) -> Option<f64> {
    let p = property(ctx)?;
    let value = Targets::current(ctx).first()?.number(&p.pointer)?;
    Some(p.mapping.control(value))
}
pub fn focused_value<T: serde::de::DeserializeOwned>(
    ctx: &egui::Context,
    field: Field<T>,
) -> Option<T> {
    let target = ctx.data_mut(|d| d.get_temp::<State>(id()))?.focused?;
    serde_json::from_value(target.numeric.pointer(field.id())?.clone()).ok()
}
pub fn optional(ctx: &egui::Context, pointer: impl Into<String>, enabled: bool) {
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
pub fn reset(ctx: &egui::Context, pointer: impl Into<String>) {
    push(
        ctx,
        Edit::Reset {
            pointer: pointer.into(),
            camera: ctx.input(|i| i.modifiers.alt),
        },
    );
}
pub fn assign(ctx: &egui::Context, pointer: impl Into<String>, value: impl Serialize) {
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
        .filter_map(|t| t.number(&p.pointer))
        .map(|v| p.mapping.control(v))
        .collect::<Vec<_>>();
    (numbers.len() == state.targets.len()).then_some((p, numbers))
}
pub fn number_mixed(ctx: &egui::Context) -> bool {
    numeric_values(ctx).is_some_and(|(_, values)| values[1..].iter().any(|v| *v != values[0]))
}

pub fn number(ctx: &egui::Context, change: NumberChange, range: [f64; 2]) {
    if let Some(p) = property(ctx) {
        push(
            ctx,
            Edit::Number {
                pointer: p.pointer,
                change,
                range,
                mapping: p.mapping,
            },
        );
    }
}

/// How an automatic row's slider shows Auto: blue handles while every photo
/// is in Auto, and a mark at the automatic value they share. Its sliders
/// leave a modifier press to toggle Auto instead of moving the value.
#[derive(Clone, Copy, Debug, Default)]
pub struct AutomaticMark {
    pub on: bool,
    pub value: Option<f64>,
}

/// The editing slider for one photo or several. The change is recorded as an
/// edit for each editing photo; saturated photos stay at their bound. Also
/// returns whether an automatic row's slider was pressed with Command, or
/// Ctrl elsewhere, which asks to toggle Auto.
pub fn slider<T: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut T,
    range: RangeInclusive<T>,
    default: T,
    step: Option<f64>,
    automatic: Option<AutomaticMark>,
) -> (egui::Response, bool) {
    let values = match numeric_values(ui.ctx()) {
        Some((_, numbers)) => numbers,
        None if active(ui.ctx()) && property(ui.ctx()).is_some() => Vec::new(),
        None => vec![value.to_f64()],
    };
    let bounds = [range.start().to_f64(), range.end().to_f64()];
    let step = step.or(T::INTEGRAL.then_some(1.));
    let (mut response, change, command_pressed) =
        selection_slider(ui, &values, bounds, step, default.to_f64(), automatic);
    if let Some(change) = change {
        *value = T::from_f64(change.applied(0, value.to_f64(), bounds));
        number(ui.ctx(), change, bounds);
        response.mark_changed();
    }
    (response, command_pressed)
}

impl NumberChange {
    /// Limit gestures to the track. The writer validates absolute assignments.
    fn applied(&self, index: usize, value: f64, bounds: [f64; 2]) -> f64 {
        match self {
            Self::Drag { start, offset: 0. } => return start[index],
            Self::Drag { start, offset } => start[index] + offset,
            Self::Relative(delta) => value + delta,
            Self::Set(value) => return *value,
        }
        .clamp(bounds[0], bounds[1])
    }
}

/// A slider handle's radius. It insets the track at both ends, and presses
/// within it of a handle grab the handle instead of moving it.
pub(crate) const HANDLE_RADIUS: f32 = 6.;
const TRACK_HEIGHT: f32 = 6.;
/// The automatic mark reaches this far above and below the track.
const AUTOMATIC_MARK_OVERHANG: f32 = 3.;
pub(crate) const AUTOMATIC_MARK_WIDTH: f32 = 2.;

/// Clamping can collapse all handles. Only the press values preserve their spacing.
#[derive(Clone)]
struct Drag {
    start: Arc<[f64]>,
    start_x: f32,
    bounds: [f64; 2],
    jump: f64,
    offset: f64,
}

/// Shows the photos' values as a range that collapses to one handle when they
/// agree. A press outside the range moves the nearer handle there and every
/// photo by the same offset, so with one photo it is an ordinary slider; a
/// press inside the range or on a handle grabs it. A drag then shifts every
/// photo by the pointer's travel, and a double-click resets. Changes snap to
/// `step`, or else to round values within a pixel, like egui's slider.
fn selection_slider(
    ui: &mut egui::Ui,
    values: &[f64],
    bounds: [f64; 2],
    step: Option<f64>,
    default: f64,
    automatic: Option<AutomaticMark>,
) -> (egui::Response, Option<NumberChange>, bool) {
    let mark = automatic.unwrap_or_default();
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // Sensing only drags lets a press move the value at once; sensing clicks too
    // would make egui wait to tell a click from a drag.
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.spacing().slider_width, ui.spacing().interact_size.y),
        egui::Sense::drag(),
    );
    // An authored amount can extend the track. Keep the press scale as it moves.
    let drag_id = response.id.with("drag");
    let bounds = if response.dragged() && !response.drag_started() {
        ui.data(|d| d.get_temp::<Drag>(drag_id))
            .map_or(bounds, |drag| drag.bounds)
    } else {
        bounds
    };
    let span = bounds[1] - bounds[0];
    if !values.is_empty() {
        response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), low, ""));
    }
    let track = egui::Rect::from_center_size(
        rect.center(),
        egui::vec2((rect.width() - 2. * HANDLE_RADIUS).max(1.), TRACK_HEIGHT),
    );
    // A legal amount can be outside the visible track. Only clip its position.
    let x = |v: f64| track.left() + ((v - bounds[0]) / span).clamp(0., 1.) as f32 * track.width();
    let value_at = |pos_x: f32| f64::from((pos_x - track.left()) / track.width()) * span;
    let half_pixel = span / f64::from(track.width()) * 0.5;
    let snap = |delta: f64| match step {
        Some(step) => (delta / step).round() * step,
        None => egui::emath::smart_aim::best_in_range_f64(delta - half_pixel, delta + half_pixel),
    };
    let color = ui.style().interact(&response).fg_stroke.color;
    let rounding = TRACK_HEIGHT / 2.;
    ui.painter().rect_filled(
        track,
        rounding,
        crate::widgets::slider_track_fill(ui.visuals()),
    );
    if !values.is_empty() {
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x(low), track.top()),
                egui::pos2(x(high), track.bottom()),
            ),
            rounding,
            ui.visuals().selection.bg_fill,
        );
    }
    let selected = ui.visuals().selection;
    if let Some(v) = mark.value {
        let x = x(v);
        ui.painter().vline(
            x,
            track.y_range().expand(AUTOMATIC_MARK_OVERHANG),
            egui::Stroke::new(AUTOMATIC_MARK_WIDTH, selected.stroke.color),
        );
    }
    let (fill, color) = if mark.on {
        (selected.bg_fill, selected.stroke.color)
    } else {
        (ui.visuals().widgets.inactive.bg_fill, color)
    };
    let handles: &[f64] = if values.is_empty() {
        &[]
    } else if x(low) == x(high) {
        &[low]
    } else {
        &[low, high]
    };
    for &v in handles {
        ui.painter().circle(
            egui::pos2(x(v), track.center().y),
            HANDLE_RADIUS,
            fill,
            egui::Stroke::new(1_f32, color),
        );
    }
    let double_clicked = response.hovered()
        && ui.input(|i| {
            i.pointer
                .button_double_clicked(egui::PointerButton::Primary)
        });
    // Modifier presses on an automatic row only toggle Auto, so quick ones
    // never reset. Without a recorded drag, moving on with the button down
    // changes nothing.
    let command = automatic.is_some() && ui.input(|input| input.modifiers.command);
    let command_pressed = command && response.drag_started();
    let change = if command_pressed {
        None
    } else if double_clicked && !command {
        if let Some(p) =
            property(ui.ctx()).filter(|p| !p.pointer.starts_with(field::COLOR_RANGES.id()))
        {
            reset(ui.ctx(), p.pointer);
            None
        } else {
            // User-created ranges have no corresponding range in a fresh recipe.
            Some(NumberChange::Set(default))
        }
    } else if values.is_empty() {
        // A recipe reset needs no starting amount. Relative edits do.
        None
    } else if response.drag_started() {
        response.interact_pointer_pos().and_then(|pos| {
            let jump = if pos.x < x(low) - HANDLE_RADIUS || pos.x > x(high) + HANDLE_RADIUS {
                let target = (bounds[0] + value_at(pos.x)).clamp(bounds[0], bounds[1]);
                snap(target - if target < low { low } else { high })
            } else {
                0.
            };
            let start: Arc<[f64]> = values.into();
            ui.data_mut(|d| {
                d.insert_temp(
                    drag_id,
                    Drag {
                        start: start.clone(),
                        start_x: pos.x,
                        bounds,
                        jump,
                        offset: jump,
                    },
                )
            });
            (jump != 0.).then_some(NumberChange::Drag {
                start,
                offset: jump,
            })
        })
    } else if response.dragged() {
        response.interact_pointer_pos().and_then(|pos| {
            ui.data_mut(|d| {
                let mut drag = d.get_temp::<Drag>(drag_id)?;
                let offset = drag.jump + snap(value_at(pos.x) - value_at(drag.start_x));
                if drag.offset == offset {
                    return None;
                }
                drag.offset = offset;
                let start = drag.start.clone();
                d.insert_temp(drag_id, drag);
                Some(NumberChange::Drag { start, offset })
            })
        })
    } else {
        None
    };
    if response.drag_stopped() {
        ui.data_mut(|d| d.remove::<Drag>(drag_id));
    }
    (response, change, command_pressed)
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
            "/reconstruction/chroma",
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
                edit.pointer()
            );
        }
        let mut edited = Recipe::default();
        assert!(apply(&mut edited, &edits));
        assert_eq!(edited, settings);
    }

    /// Draw a slider for `values` in [0, 1] with these events and return its rect and change.
    fn slider_frame(
        ctx: &egui::Context,
        values: &[f64],
        events: Vec<egui::Event>,
    ) -> (egui::Rect, Option<NumberChange>) {
        stepped_slider_frame(ctx, values, None, events)
    }
    fn stepped_slider_frame(
        ctx: &egui::Context,
        values: &[f64],
        step: Option<f64>,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, Option<NumberChange>) {
        let mut out = (egui::Rect::NOTHING, None);
        let _ = ctx
            .run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let (response, change, _) =
                            selection_slider(ui, values, [0., 1.], step, 0.5, None);
                        out = (response.rect, change);
                    });
                },
            )
            .discard_textures();
        out
    }
    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }
    /// The track position of `value`, matching the slider's 6-point inset.
    fn at(rect: egui::Rect, value: f32) -> egui::Pos2 {
        egui::pos2(
            rect.left() + 6. + (rect.width() - 12.) * value,
            rect.center().y,
        )
    }
    fn relative(change: Option<NumberChange>) -> f64 {
        match change {
            Some(NumberChange::Drag { offset, .. }) => offset,
            other => panic!("expected a relative change, got {other:?}"),
        }
    }

    #[test]
    fn a_press_moves_the_nearer_handle_at_once_and_every_photo_by_that_offset() {
        let ctx = egui::Context::default();
        let (rect, _) = slider_frame(&ctx, &[0.5], vec![]);
        let press = at(rect, 0.9);
        let (_, change) = slider_frame(
            &ctx,
            &[0.5],
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        assert!(
            (relative(change) - 0.4).abs() < 1e-3,
            "one photo jumps on press"
        );
        slider_frame(&ctx, &[0.9], vec![button(press, false)]);

        let range = [0.2, 0.6];
        let low_press = at(rect, 0.1);
        let (_, change) = slider_frame(
            &ctx,
            &range,
            vec![
                egui::Event::PointerMoved(low_press),
                button(low_press, true),
            ],
        );
        assert!(
            (relative(change) + 0.1).abs() < 1e-3,
            "the low handle is nearer, so every photo moves down by its offset"
        );
        let moved = at(rect, 0.3);
        let (_, change) = slider_frame(&ctx, &[0.1, 0.5], vec![egui::Event::PointerMoved(moved)]);
        assert!(
            (relative(change) - 0.1).abs() < 1e-3,
            "the drag includes the initial jump"
        );
        slider_frame(&ctx, &[0.3, 0.7], vec![button(moved, false)]);
    }

    #[test]
    fn an_outlying_handle_moves_to_the_press_position() {
        let ctx = egui::Context::default();
        let (rect, _) = slider_frame(&ctx, &[1.25], vec![]);
        let press = at(rect, 0.5);
        let (_, change) = slider_frame(
            &ctx,
            &[1.25],
            vec![egui::Event::PointerMoved(press), button(press, true)],
        );
        assert!((relative(change) + 0.75).abs() < 1e-3);
    }

    #[test]
    fn a_stepped_press_closer_than_half_a_step_changes_nothing() {
        let ctx = egui::Context::default();
        let slider = |events| stepped_slider_frame(&ctx, &[0.5], Some(0.25), events);
        let (rect, _) = slider(vec![]);
        let press = at(rect, 0.6);
        let (_, change) = slider(vec![egui::Event::PointerMoved(press), button(press, true)]);
        assert!(change.is_none(), "{change:?}");
    }

    #[test]
    fn a_press_inside_the_range_or_on_a_handle_does_not_move_it() {
        // A fresh context per case, so the two presses are not a double-click.
        for (values, point) in [(&[0.2, 0.6][..], 0.4), (&[0.5][..], 0.5)] {
            let ctx = egui::Context::default();
            let (rect, _) = slider_frame(&ctx, values, vec![]);
            let press = at(rect, point);
            let (_, change) = slider_frame(
                &ctx,
                values,
                vec![egui::Event::PointerMoved(press), button(press, true)],
            );
            assert!(change.is_none(), "{values:?} pressed at {point}");
            let (_, change) = slider_frame(&ctx, values, vec![button(press, false)]);
            assert!(change.is_none(), "{values:?} released at {point}");
        }
    }

    #[test]
    fn a_drag_shifts_every_photo_from_the_press_and_a_double_click_resets() {
        let ctx = egui::Context::default();
        let (rect, _) = slider_frame(&ctx, &[0.5], vec![]);
        let start = at(rect, 0.5);
        slider_frame(
            &ctx,
            &[0.5],
            vec![egui::Event::PointerMoved(start), button(start, true)],
        );
        let (_, change) =
            slider_frame(&ctx, &[0.5], vec![egui::Event::PointerMoved(at(rect, 0.7))]);
        assert!(
            (relative(change) - 0.2).abs() < 1e-3,
            "the drag moves by its travel"
        );
        slider_frame(&ctx, &[0.7], vec![button(at(rect, 0.7), false)]);
        let point = at(rect, 0.7);
        slider_frame(&ctx, &[0.7], vec![button(point, true)]);
        slider_frame(&ctx, &[0.7], vec![button(point, false)]);
        slider_frame(&ctx, &[0.7], vec![button(point, true)]);
        let (_, change) = slider_frame(&ctx, &[0.7], vec![button(point, false)]);
        assert!(matches!(change, Some(NumberChange::Set(v)) if v == 0.5));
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
            let mut value = a.exposure;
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
                                slider(ui, &mut value, -4. ..=4., 0., None, None);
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
            let mut value = photos[0].exposure;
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
                                slider(ui, &mut value, -4. ..=4., 0., Some(1.), None);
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
