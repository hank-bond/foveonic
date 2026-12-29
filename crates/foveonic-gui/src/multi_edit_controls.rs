//! Draws mixed-value controls and prepares per-photo assignments for the shared recipe writer.

use crate::editor::Action;
use eframe::egui;
use foveonic::render::{controls, Recipe};
use foveonic::source::{Metadata, MetadataSummary};
use foveonic_widgets::{Automatic, Gesture, Number};
use serde::Serialize;
use serde_json::Value;
use std::{borrow::Cow, ops::RangeInclusive, path::PathBuf, sync::Arc};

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
    /// Choose a position using each photo's own slider limits.
    Nearest(f64),
    /// Submit the exact amount for validation, even outside the visible track.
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
    Fixed(Cow<'static, str>),
    ByRendering(controls::RenderingFields),
    ByCaptureOrientation {
        upright: String,
        quarter_turn: String,
    },
}

impl From<String> for Binding {
    fn from(pointer: String) -> Self {
        Self::Fixed(pointer.into())
    }
}

impl From<&str> for Binding {
    fn from(pointer: &str) -> Self {
        Self::from(pointer.to_owned())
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
            Self::ByRendering(fields) => fields.active(settings),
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
            Self::ByRendering(fields) => {
                check_path(fields.color);
                check_path(fields.monochrome);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Append {
        pointer: Binding,
        value: Value,
    },
    Remove {
        pointer: Binding,
        index: usize,
    },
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
pub struct Field<T: ?Sized>(&'static str, std::marker::PhantomData<fn() -> T>);
impl<T: ?Sized> Clone for Field<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: ?Sized> Copy for Field<T> {}
impl<T: ?Sized> Field<T> {
    pub fn id(self) -> &'static str {
        self.0
    }
    pub fn show<R>(
        self,
        ui: &mut egui::Ui,
        targets: &Targets,
        draw: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let editable = targets.iter().any(|t| t.offers(self.id()));
        #[cfg(test)]
        if editable && ui.is_enabled() {
            record_binding(ui.ctx(), self.id());
        }
        targets.show(ui, |ui| {
            with_property(ui, self.id().into(), Mapping::Identity, |ui| {
                ui.push_id(selection_id(ui.ctx()), |ui| {
                    if !editable {
                        ui.disable();
                    }
                    draw(ui)
                })
                .inner
            })
        })
    }

    const fn new(pointer: &'static str) -> Self {
        Self(pointer, std::marker::PhantomData)
    }
}
impl Edit {
    /// Set `field` to `value`.
    pub fn set<T: Serialize + ?Sized>(field: Field<T>, value: &T) -> Self {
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
            Self::Number {
                pointer, change, ..
            } => values
                .pointer(pointer.resolve(settings, record))
                .is_some_and(|v| {
                    v.is_number()
                        || (v.is_null()
                            && matches!(change, NumberChange::Set(_) | NumberChange::Nearest(_)))
                }),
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
            Self::Append { pointer, .. }
            | Self::Remove { pointer, .. }
            | Self::Number { pointer, .. }
            | Self::Reset { pointer, .. }
            | Self::Assign { pointer, .. }
            | Self::Optional { pointer, .. } => pointer,
        }
    }
}

/// A section header and its menu use the same bypass rule.
pub struct Switch {
    pub field: Field<bool>,
    pub enabled: fn(&Recipe) -> bool,
}

/// A numeric row names its amount and any separate Auto switch together.
pub struct Amount<T> {
    property: Property,
    automatic: Option<AutoEdit>,
    ty: std::marker::PhantomData<T>,
}
enum AutoEdit {
    Switch(Field<bool>),
    Optional,
}

impl<T> Amount<T> {
    pub fn input<S, D>(input: controls::Input<S, T, D>) -> Self {
        Self::new(input.id)
    }

    pub fn offered_by(&self, t: &Target) -> bool {
        t.offers(self.property.pointer.for_target(t))
    }

    const fn new(pointer: &'static str) -> Self {
        Self::bind(Binding::Fixed(Cow::Borrowed(pointer)))
    }

    const fn bind(binding: Binding) -> Self {
        Self {
            property: Property {
                pointer: binding,
                mapping: Mapping::Identity,
            },
            automatic: None,
            ty: std::marker::PhantomData,
        }
    }
    const fn mapped(mut self, mapping: Mapping) -> Self {
        self.property.mapping = mapping;
        self
    }
    const fn automatic(mut self, edit: AutoEdit) -> Self {
        self.automatic = Some(edit);
        self
    }
}

/// Fields that writers set as a whole.
pub mod field {
    use super::{Amount, AutoEdit, Binding, CameraChoice, Choice, Field, Mapping, Switch, Target};
    use foveonic::render::{
        controls, AdvancedColorControls, AutoExposureCompensation, BaseResponse,
        MerrillBandingControls, MerrillSpeckleControls, Noise, PhotographicMethod, Rendering,
        Restoration, Sharpening, WhiteBalanceBias,
    };
    use foveonic::render::{
        ColorFieldApproach, HighlightMode, MerrillBandingMethod, MerrillNoiseMethod,
        MerrillSpeckleMethod,
    };
    pub const RENDERING: Choice<Rendering> = Choice {
        field: Field::new("/rendering"),
        read: |t| Some(&t.settings.rendering),
        domain: &[Rendering::Color, Rendering::Monochrome],
        label: |mode| match mode {
            Rendering::Color => "Color",
            Rendering::Monochrome => "Monochrome",
        },
    };
    pub const WHITE_BALANCE: CameraChoice = Choice {
        field: Field::new(controls::WHITE_BALANCE),
        read: |t| {
            let s = &t.settings;
            s.white_balance_bias
                .neutral
                .is_none()
                .then(|| controls::camera_option_id(controls::WHITE_BALANCE, &s.white_balance))
        },
        label: |name| match name {
            "Custom" => "Custom (camera)",
            _ => foveonic::render::option_label(name),
        },
        domain: |family, s| family.white_balance_active(s),
    };
    pub const COLOR_MODE: CameraChoice = Choice {
        field: Field::new(controls::COLOR_MODE),
        read: |t| {
            Some(controls::camera_option_id(
                controls::COLOR_MODE,
                &t.settings.color_mode,
            ))
        },
        label: foveonic::render::option_label,
        domain: |family, s| family.color_mode_active(s),
    };
    pub const WARMTH: Amount<f32> = Amount::new("/white_balance_bias/warmth");
    pub const TINT: Amount<f32> = Amount::new("/white_balance_bias/tint");
    pub const WHITE_BALANCE_BIAS: Field<WhiteBalanceBias> = Field::new("/white_balance_bias");
    pub const DEHAZE_AMOUNT: Amount<f32> = Amount::new("/dehaze/amount");
    pub const DEHAZE_SHADOW: Field<Option<[f32; 3]>> = Field::new("/dehaze/shadow");
    pub const COLOR_RANGES: Field<AdvancedColorControls> =
        Field::new("/photographic/color_editor/advanced");
    pub const PREVENT_COLOR_CLIPPING: Switch = Switch {
        field: Field::new("/prevent_color_clipping"),
        enabled: |s| s.prevent_color_clipping,
    };
    pub const EXPOSURE: Amount<f32> =
        Amount::new(controls::EXPOSURE).automatic(AutoEdit::Switch(EXPOSURE_AUTO));
    pub const EXPOSURE_AUTO: Field<bool> = Field::new("/exposure_auto");
    pub const EXPOSURE_AUTO_COMPENSATION: Choice<AutoExposureCompensation> = Choice {
        field: Field::new("/exposure_auto_compensation"),
        read: |t| Some(&t.settings.exposure_auto_compensation),
        domain: &[
            AutoExposureCompensation::Bracket,
            AutoExposureCompensation::Dial,
            AutoExposureCompensation::Both,
        ],
        label: |source| match source {
            AutoExposureCompensation::Bracket => "Bracket",
            AutoExposureCompensation::Dial => "Dial",
            AutoExposureCompensation::Both => "Both",
        },
    };
    const fn method(
        pointer: &'static str,
        read: fn(&Target) -> Option<&PhotographicMethod>,
    ) -> Choice<PhotographicMethod> {
        Choice {
            field: Field::new(pointer),
            read,
            domain: &[PhotographicMethod::Reference, PhotographicMethod::Universal],
            label: |mode| mode.label(),
        }
    }
    pub const TONE_METHOD: Choice<PhotographicMethod> = method("/photographic/tone_method", |t| {
        Some(&t.settings.photographic.tone_method)
    });
    pub const SHARPENING_METHOD: Choice<PhotographicMethod> = method(Sharpening::METHOD.id, |t| {
        Some(&t.settings.detail.sharpening.method)
    });
    pub const CAMERA_SHARPENING: Amount<f32> =
        Amount::new(Sharpening::CAMERA_AMOUNT.id).automatic(AutoEdit::Optional);
    pub const BASE_RESPONSE: Choice<BaseResponse> = Choice {
        field: Field::new("/photographic/base_response"),
        read: |t| Some(&t.settings.photographic.base_response),
        domain: &[
            BaseResponse::Camera,
            BaseResponse::Natural,
            BaseResponse::Strong,
        ],
        label: |mode| mode.label(),
    };
    pub const CONTRAST: Amount<f64> = Amount::new("/tone/contrast");
    pub const SHADOWS: Amount<f64> = Amount::new("/tone/shadows");
    pub const HIGHLIGHTS: Amount<f64> = Amount::new("/tone/highlights");
    pub const HDR_SHADOWS: Amount<f32> = Amount::new("/tonal_ranges/shadows");
    pub const HDR_HIGHLIGHTS: Amount<f32> = Amount::new("/tonal_ranges/highlights");
    pub const HDR_BLACKS: Amount<f32> = Amount::new("/tonal_ranges/blacks");
    pub const HDR_WHITES: Amount<f32> = Amount::new("/tonal_ranges/whites");
    pub const BRIGHTNESS: Amount<f32> = Amount::new("/photographic/brightness");
    pub const CLARITY: Amount<f32> = Amount::new("/photographic/local_contrast");
    pub const TONE_ENABLED: Switch = Switch {
        field: Field::new("/tone_enabled"),
        enabled: |s| s.active_tone_method().is_some(),
    };
    pub const SATURATION_ENABLED: Switch = Switch {
        field: Field::new("/saturation_enabled"),
        enabled: |s| s.saturation_enabled,
    };
    pub const SATURATION_METHOD: Choice<PhotographicMethod> =
        method("/photographic/saturation_method", |t| {
            Some(&t.settings.photographic.saturation_method)
        });
    pub const CAMERA_SATURATION: Amount<f32> = Amount::new("/saturation");
    pub const UNIVERSAL_SATURATION: Amount<f32> =
        Amount::new("/photographic/perceptual/saturation").mapped(Mapping::Saturation);
    pub const SATURATION_CONTRAST: Amount<f32> = Amount::new("/photographic/perceptual/contrast");
    pub const SATURATION_BANDS: [Amount<f32>; 3] = [
        Amount::new("/photographic/perceptual/bands/0/saturation").mapped(Mapping::Saturation),
        Amount::new("/photographic/perceptual/bands/1/saturation").mapped(Mapping::Saturation),
        Amount::new("/photographic/perceptual/bands/2/saturation").mapped(Mapping::Saturation),
    ];
    pub const COLOR_EDITOR_ENABLED: Switch = Switch {
        field: Field::new("/color_editor_enabled"),
        enabled: |s| s.color_editor_enabled,
    };
    #[derive(Clone, Copy)]
    pub enum ColorRange {
        Band(usize),
        Master,
        Advanced(usize),
    }
    #[derive(Clone, Copy, Debug)]
    pub enum Channel {
        Hue,
        Saturation,
        Lightness,
    }
    impl Channel {
        pub const ALL: [Self; 3] = [Self::Hue, Self::Saturation, Self::Lightness];
        pub fn index(self) -> usize {
            self as usize
        }
        fn field(self, range: ColorRange) -> (String, Mapping) {
            let group = match range {
                ColorRange::Band(index) => format!("/photographic/color_editor/bands/{index}"),
                ColorRange::Master => "/photographic/color_editor/master".to_owned(),
                ColorRange::Advanced(index) => format!("{}/{index}/adjustment", COLOR_RANGES.id()),
            };
            let (member, mapping) = match self {
                Self::Hue => ("hue", Mapping::Identity),
                Self::Saturation => ("saturation", Mapping::Saturation),
                Self::Lightness => ("lightness", Mapping::Identity),
            };
            (format!("{group}/{member}"), mapping)
        }

        pub fn amount(self, range: ColorRange) -> Amount<f32> {
            let (pointer, mapping) = self.field(range);
            Amount::bind(pointer.into()).mapped(mapping)
        }

        fn limits(pointer: &str, mapping: Mapping) -> [f64; 2] {
            controls::color_range_amount(pointer)
                .expect("a color range member")
                .map(|v| mapping.control(v))
        }

        // The picker always starts a new range at neutral, even if the first
        // movement arrives in the same frame as the sample.
        pub fn picked_amount(self, index: usize, amount: f32) -> super::Edit {
            let (pointer, mapping) = self.field(ColorRange::Advanced(index));
            let [min, max] = Self::limits(&pointer, mapping);
            super::Edit::Assign {
                pointer: pointer.into(),
                value: mapping.stored(f64::from(amount).clamp(min, max)).into(),
            }
        }

        pub fn drag_band(
            self,
            index: usize,
            starts: impl Iterator<Item = f32>,
            offset: f32,
        ) -> super::Edit {
            let (pointer, mapping) = self.field(ColorRange::Band(index));
            let range = Self::limits(&pointer, mapping);
            super::Edit::Number {
                pointer: pointer.into(),
                change: super::NumberChange::Drag {
                    start: starts.map(|v| mapping.control(f64::from(v))).collect(),
                    offset: f64::from(offset),
                },
                range,
                mapping,
            }
        }
    }

    pub fn smoothness(index: usize) -> Amount<f32> {
        Amount::bind(format!("{}/{index}/smoothness", COLOR_RANGES.id()).into())
    }

    pub fn append_range(range: foveonic::render::AdvancedColorRange) -> super::Edit {
        super::Edit::Append {
            pointer: COLOR_RANGES.id().into(),
            value: serde_json::json!(range),
        }
    }

    pub fn add_range(ctx: &eframe::egui::Context) {
        super::push(
            ctx,
            append_range(foveonic::render::AdvancedColorRange::default()),
        );
    }

    pub fn remove_range(ctx: &eframe::egui::Context, index: usize) {
        super::push(
            ctx,
            super::Edit::Remove {
                pointer: COLOR_RANGES.id().into(),
                index,
            },
        );
    }

    pub enum RangeEdit<'a> {
        Enabled(bool),
        Name(&'a str),
        Selection {
            hue: f32,
            width: f32,
            saturation: [f32; 2],
        },
    }

    impl RangeEdit<'_> {
        pub fn apply(self, ctx: &eframe::egui::Context, targets: &super::Targets, index: usize) {
            let assign = |member: &str, value| {
                super::push_for(
                    ctx,
                    targets,
                    super::Edit::Assign {
                        pointer: format!("{}/{index}/{member}", COLOR_RANGES.id()).into(),
                        value,
                    },
                );
            };
            match self {
                Self::Enabled(enabled) => assign("enabled", enabled.into()),
                Self::Name(name) => assign("name", name.into()),
                Self::Selection {
                    hue,
                    width,
                    saturation,
                } => {
                    assign("hue", hue.into());
                    assign("width", width.into());
                    assign("saturation", serde_json::json!(saturation));
                }
            }
        }
    }

    pub const SHARPENING_ENABLED: Switch = Switch {
        field: Field::new(Sharpening::ENABLED.id),
        enabled: |s| s.detail.sharpening.enabled,
    };
    pub const NOISE_ENABLED: Switch = Switch {
        field: Field::new(Noise::ENABLED.id),
        enabled: |s| s.noise.enabled,
    };
    pub const DETAIL_ENABLED: Switch = Switch {
        field: Field::new(Restoration::ENABLED.id),
        enabled: |s| s.detail.restoration.enabled,
    };
    pub const NOISE_METHOD: Choice<MerrillNoiseMethod> = Choice {
        field: Field::new(Noise::METHOD.id),
        read: |t| Some(&t.settings.noise.method),
        domain: &[
            MerrillNoiseMethod::Reference,
            MerrillNoiseMethod::MultiscaleRows,
            MerrillNoiseMethod::MultiscaleRowsAndColumns,
        ],
        label: |method| match method {
            MerrillNoiseMethod::Reference => "Camera",
            MerrillNoiseMethod::MultiscaleRows => "Multiscale: Rows",
            MerrillNoiseMethod::MultiscaleRowsAndColumns => "Multiscale: Rows + Columns",
        },
    };
    pub const SPECKLES_ENABLED: Switch = Switch {
        field: Field::new(MerrillSpeckleControls::ENABLED.id),
        enabled: |s| s.noise.speckles.enabled,
    };
    pub const SPECKLE_METHOD: Choice<MerrillSpeckleMethod> = Choice {
        field: Field::new(MerrillSpeckleControls::METHOD.id),
        read: |t| Some(&t.settings.noise.speckles.method),
        domain: &[
            MerrillSpeckleMethod::Reference,
            MerrillSpeckleMethod::Compact,
        ],
        label: |method| match method {
            MerrillSpeckleMethod::Reference => "Camera",
            MerrillSpeckleMethod::Compact => "Compact",
        },
    };
    pub const SPECKLE_SIZE: Choice<u32> = Choice {
        field: Field::new(MerrillSpeckleControls::SIZE.id),
        read: |t| Some(&t.settings.noise.speckles.size),
        domain: &MerrillSpeckleControls::SIZES,
        label: |size| match size {
            3 => "3",
            5 => "5",
            7 => "7",
            _ => unreachable!("validated speckle size"),
        },
    };
    pub const HIGHLIGHT_RESTORATION: Switch = Switch {
        field: Field::new("/highlight_restoration"),
        enabled: |s| s.highlight_restoration,
    };
    pub const HIGHLIGHT_THRESHOLD: Amount<f32> =
        Amount::new("/highlight_threshold").automatic(AutoEdit::Optional);
    pub const SMOOTH_CRISP: Amount<f32> =
        Amount::bind(Binding::ByRendering(controls::SMOOTH_CRISP)).automatic(AutoEdit::Optional);
    pub const COLUMN_STRENGTH: Amount<u32> =
        Amount::bind(Binding::ByRendering(controls::COLUMN_STRENGTH));
    pub const COLOR_SELECTIVITY: Amount<f32> = Amount::new("/color_field/selectivity");
    const HIGHLIGHT_MODE: Field<HighlightMode> = Field::new("/highlight_mode");

    pub fn highlight_mode(target: &Target) -> &HighlightMode {
        if target.offers(HIGHLIGHT_MODE.id()) {
            &target.settings.highlight_mode
        } else {
            &HighlightMode::Classic
        }
    }

    pub fn highlight_label(mode: &HighlightMode) -> &'static str {
        match mode {
            HighlightMode::Classic => "Camera",
            HighlightMode::ColorField => "Color Field",
        }
    }

    pub const HIGHLIGHT_METHOD: Choice<HighlightMode> = Choice {
        field: HIGHLIGHT_MODE,
        read: |t| Some(highlight_mode(t)),
        domain: &[HighlightMode::Classic, HighlightMode::ColorField],
        label: highlight_label,
    };
    pub const COLOR_FIELD_SOLVE: Choice<ColorFieldApproach, [ColorFieldApproach; 2]> = Choice {
        field: Field::new("/color_field/approach"),
        read: |t| Some(&t.settings.color_field.approach),
        domain: [
            ColorFieldApproach::LocalGradient,
            ColorFieldApproach::Faithful,
        ],
        label: |approach| match approach {
            ColorFieldApproach::LocalGradient => "Local",
            ColorFieldApproach::Faithful => "Global",
        },
    };
    pub const ROW_CORRECTION: Switch = Switch {
        field: Field::new(MerrillBandingControls::ROW_CORRECTION.id),
        enabled: |s| s.noise.banding.row_correction,
    };
    pub const BANDING_ENABLED: Switch = Switch {
        field: Field::new(MerrillBandingControls::ENABLED.id),
        enabled: |s| s.noise.banding.enabled,
    };
    pub const BANDING_METHOD: Choice<MerrillBandingMethod> = Choice {
        field: Field::new(MerrillBandingControls::METHOD.id),
        read: |t| Some(&t.settings.noise.banding.method),
        domain: &[
            MerrillBandingMethod::Reference,
            MerrillBandingMethod::Directional,
        ],
        label: |method| match method {
            MerrillBandingMethod::Reference => "Camera",
            MerrillBandingMethod::Directional => "Directional",
        },
    };

    pub fn band(upright: &str, quarter_turn: &str, index: usize) -> (Amount<f32>, Amount<u32>) {
        let binding = |member: &str| Binding::ByCaptureOrientation {
            upright: format!("{upright}/bands/{index}/{member}"),
            quarter_turn: format!("{quarter_turn}/bands/{index}/{member}"),
        };
        (
            Amount::bind(binding("strength")),
            Amount::bind(binding("size")),
        )
    }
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
            Edit::Append { value, .. } => {
                slot.as_array_mut()
                    .expect("a list control")
                    .push(value.clone());
                continue;
            }
            Edit::Remove { index, .. } => {
                slot.as_array_mut().expect("a list control").remove(*index);
                continue;
            }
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
                if pointer == controls::EXPOSURE {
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
                let old = slot.as_f64().map(|v| mapping.control(v));
                let bounds = crate::multi_edit_runtime::control_range(pointer, settings, record)
                    .map(|r| r.map(|v| mapping.control(v)))
                    .unwrap_or(*range);
                let Some(value) = change.applied(index, old, bounds) else {
                    continue;
                };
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

    pub fn shadow_color(&self) -> Option<[f32; 3]> {
        serde::Deserialize::deserialize(self.numeric.pointer(field::DEHAZE_SHADOW.id())?).ok()
    }

    pub fn new(path: PathBuf, settings: Recipe, numeric: &Recipe) -> Self {
        Self {
            path,
            values: serde_json::to_value(&settings).expect("a recipe serializes"),
            settings,
            numeric: serde_json::to_value(numeric).expect("numeric settings serialize"),
            camera: None,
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

    pub fn paths(&self) -> Vec<PathBuf> {
        self.iter().map(|t| t.path.clone()).collect()
    }

    pub fn can_sample(&self) -> bool {
        !self.is_empty()
            && self
                .iter()
                .all(|t| matches!(t.camera, Some(Camera::Full(_))))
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

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Target> {
        self.0.iter().map(AsRef::as_ref)
    }

    pub fn single(&self) -> Option<&Target> {
        match self.0.as_ref() {
            [target] => Some(target),
            _ => None,
        }
    }

    pub fn subset(&self, indices: &[usize]) -> Self {
        Self(indices.iter().map(|&i| self.0[i].clone()).collect())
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

#[derive(Clone, Default)]
struct State {
    targets: Targets,
    property: Option<Property>,
}

// Reading a widget's targets clones State. Keep queued edits out of those reads.
#[derive(Clone, Default)]
struct Pending {
    drafts: Vec<Action>,
    actions: Vec<Action>,
}

pub fn command(ctx: &egui::Context, action: Action) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Pending>(id())
            .actions
            .push(action)
    });
}

fn id() -> egui::Id {
    egui::Id::unique("viewport editing controls")
}
pub fn begin(ctx: &egui::Context, targets: Vec<Arc<Target>>) {
    ctx.data_mut(|data| {
        data.remove::<Pending>(id());
        data.insert_temp(
            id(),
            State {
                targets: Targets(targets.into()),
                property: None,
            },
        );
    });
}

#[cfg(test)]
pub fn begin_with_numeric(ctx: &egui::Context, authored: Vec<Recipe>, numeric: Vec<Recipe>) {
    let targets = authored
        .into_iter()
        .zip(numeric)
        .enumerate()
        .map(|(index, (settings, numeric))| {
            let mut target = Target::new(index.to_string().into(), settings, &numeric);
            let summary = foveonic::source::MetadataSummary::new(
                [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
                Default::default(),
            )
            .unwrap();
            target.camera = Some(Camera::Summary(Box::new(summary)));
            Arc::new(target)
        })
        .collect();
    begin(ctx, targets);
}

/// Scope the entire widget, including egui's text edit and drag state, to its targets.
pub fn selection_id(ctx: &egui::Context) -> Option<egui::Id> {
    let targets = Targets::current(ctx);
    if targets.is_empty() {
        return None;
    }
    let property = property(ctx);
    Some(targets.iter().fold(id(), |id, t| {
        let field = property.as_ref().map(|p| p.pointer.for_target(t));
        id.with((&t.path, field))
    }))
}
/// Text commits precede the gesture that ended editing, regardless of widget draw order.
pub fn finish_panel(ctx: &egui::Context) -> impl Iterator<Item = Action> {
    let released = ctx.input(|i| !i.pointer.primary_down());
    let pending = ctx.data_mut(|data| {
        if released {
            data.remove::<Press>(press_id());
        }
        data.remove::<State>(id());
        data.remove_temp::<Pending>(id()).unwrap_or_default()
    });
    pending.drafts.into_iter().chain(pending.actions)
}
#[cfg(test)]
pub fn finish(ctx: &egui::Context) -> Vec<Edit> {
    let mut actions = finish_panel(ctx);
    match (actions.next(), actions.next()) {
        (None, None) => Vec::new(),
        (Some(Action::Fields { edits, .. }), None) => edits,
        _ => panic!("expected at most one group of field edits"),
    }
}
pub fn active(ctx: &egui::Context) -> bool {
    !Targets::current(ctx).is_empty()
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
/// A recipe with every optional group present, as JSON, so any path a
/// control may use resolves in it.
static EVERY_FIELD: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    let mut recipe = Recipe {
        highlight_threshold: Some(0.5),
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
    enqueue(ctx, targets, edit, None);
}

fn enqueue(ctx: &egui::Context, targets: &Targets, edit: Edit, gesture: Option<Gesture>) {
    if targets.is_empty() {
        return;
    }
    use crate::multi_edit_runtime::Interaction;
    edit.binding().check();
    let interaction = match gesture {
        Some(Gesture::Drag { .. }) => Interaction::Drag,
        Some(_) => Interaction::Command,
        None => Interaction::pointer(ctx),
    };
    ctx.data_mut(|d| {
        let pending = d.get_temp_mut_or_default::<Pending>(id());
        let paths = targets.paths();
        if matches!(gesture, Some(Gesture::Set(_) | Gesture::Auto)) {
            pending.drafts.push(Action::Fields {
                interaction,
                paths,
                edits: vec![edit],
            });
            return;
        }
        if let Some(Action::Fields {
            paths: previous,
            interaction: prior,
            edits,
        }) = pending.actions.last_mut()
        {
            if *previous == paths && *prior == interaction {
                edits.push(edit);
                return;
            }
        }
        pending.actions.push(Action::Fields {
            interaction,
            paths,
            edits: vec![edit],
        });
    });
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

fn with_property<R>(
    ui: &mut egui::Ui,
    pointer: Binding,
    mapping: Mapping,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    pointer.check();
    let previous = ui.ctx().data_mut(|d| {
        let state = d.get_temp_mut_or_default::<State>(id());
        state.property.replace(Property { pointer, mapping })
    });
    let result = contents(ui);
    ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<State>(id()).property = previous;
    });
    result
}
#[path = "edit_choices.rs"]
mod choices;
#[path = "mixer.rs"]
pub(crate) mod mixer;
use choices::CameraChoice;
pub(crate) use choices::Choice;

/// One editing photo's Auto choice for an automatic row and the value Auto
/// gives it, once known, in the control's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutomaticValue {
    pub on: bool,
    pub value: Option<f64>,
}
pub fn optional<T>(ctx: &egui::Context, field: Field<Option<T>>, enabled: bool) {
    push(
        ctx,
        Edit::Optional {
            pointer: field.id().into(),
            enabled,
        },
    );
}
/// Set `field` to `value` on every editing photo.
pub fn set<T: Serialize>(ctx: &egui::Context, field: Field<T>, value: &T) {
    push(ctx, Edit::set(field, value));
}
fn press_id() -> egui::Id {
    id().with("active numeric press")
}

#[derive(Clone)]
struct Press {
    pass: u64,
    surface: egui::Id,
    start: Arc<[f64]>,
    offset: f64,
}

/// The slider owns the press even before the first movement changes a recipe.
pub fn cancel_press(ctx: &egui::Context) -> bool {
    let Some(press) = ctx.data(|data| data.get_temp::<Press>(press_id())) else {
        return false;
    };
    ctx.data_mut(|data| data.remove::<Press>(press_id()));
    Number::cancel_click(ctx, press.surface);
    true
}

/// The ordered values are private to the editor. Painting and observation use the same range.
pub struct Adjustment {
    targets: Targets,
    property: Option<Property>,
    amounts: Vec<f64>,
    number: Number,
    auto_edit: Option<AutoEdit>,
    auto_targets: Targets,
    auto_on: bool,
}

impl Adjustment {
    pub fn bound<T: egui::emath::Numeric>(targets: &Targets, amount: Amount<T>) -> Self {
        Self::bind(
            targets.clone(),
            Some(amount.property),
            None,
            amount.automatic,
            T::INTEGRAL,
        )
    }

    pub fn local<T: egui::emath::Numeric>(value: T, range: RangeInclusive<T>) -> Self {
        Self::bind(
            Targets::default(),
            None,
            Some((
                value.to_f64(),
                [range.start().to_f64(), range.end().to_f64()],
            )),
            None,
            T::INTEGRAL,
        )
    }

    fn bind(
        targets: Targets,
        property: Option<Property>,
        local: Option<(f64, [f64; 2])>,
        auto_edit: Option<AutoEdit>,
        integral: bool,
    ) -> Self {
        let mut bounds = None::<[f64; 2]>;
        let mut amounts = Vec::with_capacity(targets.len());
        let mut auto_targets = Vec::new();
        let mut all_on = true;
        let mut any_on = false;
        let mut known = true;
        let mut mark = None;
        let mut same = true;
        if let Some(p) = &property {
            for t in targets.0.iter() {
                let id = p.pointer.for_target(t);
                if let Some(v) = t.number(id) {
                    amounts.push(p.mapping.control(v));
                }
                if let Some(range) = t.camera.as_ref().and_then(|camera| {
                    crate::multi_edit_runtime::control_range(id, &t.settings, camera.record())
                }) {
                    let range = range.map(|v| p.mapping.control(v));
                    bounds =
                        Some(bounds.map_or(range, |[lo, hi]| [lo.min(range[0]), hi.max(range[1])]));
                }
                if auto_edit.is_some() {
                    let Some(state) = t.automatic.get(id) else {
                        continue;
                    };
                    auto_targets.push(t.clone());
                    all_on &= state.on;
                    any_on |= state.on;
                    let value = state.value;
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
        let auto_count = auto_targets.len();
        let all_auto = all_on && auto_count == targets.len();
        let auto = (auto_count > 0).then_some(Automatic {
            on: all_auto && any_on,
            mixed: any_on && !all_auto,
            known,
            mark: mark.filter(|_| known && same && auto_count == targets.len()),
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
            auto_edit,
            auto_targets: Targets(auto_targets.into()),
            auto_on: all_on && any_on,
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
        if ui.is_enabled() {
            if let Some(AutoEdit::Switch(field)) = &self.auto_edit {
                if self.number.automatic.is_some() {
                    record_binding(ui.ctx(), field.id());
                }
            }
            if let Some(p) = &self.property {
                for t in self.targets.iter() {
                    record_binding(ui.ctx(), p.pointer.for_target(t));
                }
            }
        }
        if crate::automation::enabled() {
            let fields = self
                .property
                .as_ref()
                .map(|p| {
                    self.targets
                        .iter()
                        .map(|t| crate::automation::PhotoField {
                            photo: t.path.to_string_lossy().into_owned(),
                            pointer: p.pointer.for_target(t).to_owned(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            crate::automation::control(
                ui,
                crate::automation::ControlInput {
                    label,
                    fields,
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
        let auto_gesture = self.auto_edit.is_some()
            && self.number.automatic.is_some()
            && !result.dragging
            && ui.input(|i| i.modifiers.command);
        let auto_press = auto_gesture
            && (slider.is_pointer_button_down_on() || readout.is_pointer_button_down_on());
        if ui.is_enabled()
            && (result.dragging || auto_press || (hovering && !ui.input(|i| i.pointer.any_down())))
        {
            if let Some(p) = &self.property {
                let targets = if auto_gesture {
                    &self.auto_targets
                } else {
                    &self.targets
                };
                show_feedback(ui.ctx(), targets, |t| FeedbackValue::Number {
                    pointer: p.pointer.for_target(t).to_owned(),
                    mapping: p.mapping,
                    integral: self.number.integral,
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
        surface: egui::Id,
        started: bool,
        offset: Option<f64>,
        result: &mut AdjustmentResult,
    ) -> Option<NumberChange> {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|data| {
            let mut press = if started {
                Press {
                    pass,
                    surface,
                    start: self.amounts.clone().into(),
                    offset: 0.,
                }
            } else {
                data.get_temp::<Press>(press_id())
                    .filter(|p| p.surface == surface && p.pass + 1 == pass)?
            };
            press.pass = pass;
            // A pending Auto amount can take focus but gives a drag no starting value.
            let offset = offset.filter(|_| !press.start.is_empty());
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
                let (Some(auto), Some(edit)) = (self.number.automatic, &self.auto_edit) else {
                    return result;
                };
                let turn_on = !self.auto_on;
                if turn_on && !auto.known
                    || !turn_on && (action != Gesture::ToggleAuto || self.amounts.is_empty())
                {
                    return result;
                }
                let edit = match edit {
                    AutoEdit::Switch(field) => Edit::set(*field, &turn_on),
                    AutoEdit::Optional => Edit::Optional {
                        pointer: self
                            .property
                            .as_ref()
                            .expect("bound amount")
                            .pointer
                            .clone(),
                        enabled: !turn_on,
                    },
                };
                enqueue(ctx, &self.auto_targets, edit, Some(action));
                result.changed = true;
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
                let surface = if output.readout.is_pointer_button_down_on() {
                    output.readout.id
                } else {
                    output.track.id
                };
                self.drag(ctx, surface, started, offset, &mut result)
            }
            Gesture::Nudge { coarse, fine } => Some(NumberChange::Nudge {
                coarse,
                fine,
                step: self.number.step,
                integral: self.number.integral,
            }),
            Gesture::Set(value) => Some(match self.number.step {
                Some(step) => {
                    NumberChange::Nearest(((value - origin) / step).round() * step + origin)
                }
                None if self.number.automatic.is_some() => NumberChange::Set(value),
                None => NumberChange::Nearest(value),
            }),
        };
        if let Some(change) = change {
            if let [value] = self.amounts.as_slice() {
                result.value = change
                    .applied(0, Some(*value), bounds)
                    .map(|v| v.clamp(bounds[0], bounds[1]));
            }
            if let Some(p) = &self.property {
                enqueue(
                    ctx,
                    &self.targets,
                    Edit::Number {
                        pointer: p.pointer.clone(),
                        mapping: p.mapping,
                        range: bounds,
                        change,
                    },
                    Some(action),
                );
                result.changed = true;
            }
        }
        result
    }
}
#[derive(Default)]
pub struct AdjustmentResult {
    dragging: bool,
    pub value: Option<f64>,
    pub changed: bool,
}

struct Feedback {
    pass: u64,
    values: std::collections::BTreeMap<PathBuf, FeedbackValue>,
}

enum FeedbackValue {
    Participant,
    Mix,
    Label(String),
    Number {
        pointer: String,
        mapping: Mapping,
        integral: bool,
    },
}

// Membership is independent of whether a live amount is available for the caption.
#[derive(Default)]
pub struct TileFeedback {
    pub subdued: bool,
    pub caption: Option<String>,
}

fn show_feedback(ctx: &egui::Context, targets: &Targets, value: impl Fn(&Target) -> FeedbackValue) {
    if targets.is_empty() {
        return;
    }
    let feedback = Feedback {
        pass: ctx.cumulative_pass_nr(),
        values: targets.iter().map(|t| (t.path.clone(), value(t))).collect(),
    };
    ctx.data_mut(|data| data.insert_temp(id().with("feedback"), Arc::new(feedback)));
}

fn shows_feedback(response: &egui::Response) -> bool {
    response.enabled()
        && (response.is_pointer_button_down_on()
            || (response.hovered() && !response.ctx.input(|i| i.pointer.any_down())))
}

pub fn hover_labels(response: &egui::Response, label: impl Fn(&Target) -> String) {
    if shows_feedback(response) {
        let ctx = &response.ctx;
        show_feedback(ctx, &Targets::current(ctx), |target| {
            FeedbackValue::Label(label(target))
        });
    }
}

pub fn hover_switch(response: &egui::Response, field: Field<bool>) {
    if shows_feedback(response) {
        let ctx = &response.ctx;
        show_feedback(ctx, &Targets::current(ctx), |target| {
            match target.values.pointer(field.id()).and_then(Value::as_bool) {
                Some(true) => FeedbackValue::Label("On".into()),
                Some(false) => FeedbackValue::Label("Off".into()),
                None => FeedbackValue::Participant,
            }
        });
    }
}

pub fn hover_participants(response: &egui::Response) {
    if shows_feedback(response) {
        let ctx = &response.ctx;
        show_feedback(ctx, &Targets::current(ctx), |_| FeedbackValue::Participant);
    }
}

pub fn feedback(
    ctx: &egui::Context,
    path: &std::path::Path,
    photos: &crate::multi_edit_runtime::Runtime,
    summary: Option<&MetadataSummary>,
) -> TileFeedback {
    let Some(active) = ctx
        .data(|d| d.get_temp::<Arc<Feedback>>(id().with("feedback")))
        .filter(|f| f.pass == ctx.cumulative_pass_nr())
    else {
        return TileFeedback::default();
    };
    let value = active.values.get(path);
    let caption = match value {
        Some(FeedbackValue::Label(label)) => Some(label.clone()),
        Some(FeedbackValue::Mix) => photos.settings(path).map(|photo| {
            let [r, g, b] = controls::MONOCHROME_MIX.read(photo).map(|v| v * 100.);
            format!("R{r:.0}% G{g:.0}% B{b:.0}%")
        }),
        Some(FeedbackValue::Number {
            pointer,
            mapping,
            integral,
        }) => photos
            .control_value(path, pointer, summary)
            .map(|v| crate::widgets::format_numeric_value(mapping.control(v), *integral)),
        Some(FeedbackValue::Participant) | None => None,
    };
    TileFeedback {
        subdued: value.is_none(),
        caption,
    }
}

impl NumberChange {
    /// Limit gestures to the track. The writer validates absolute assignments.
    fn applied(&self, index: usize, value: Option<f64>, bounds: [f64; 2]) -> Option<f64> {
        let amount = match self {
            Self::Drag { start, offset: 0. } => return Some(start[index]),
            Self::Drag { start, offset } => start[index] + offset,
            Self::Nudge {
                coarse,
                fine,
                step,
                integral,
            } => foveonic_widgets::nudged(value?, *coarse, *fine, *step, *integral, bounds),
            Self::Relative(delta) => value? + delta,
            Self::Nearest(value) => *value,
            Self::Set(value) => return Some(*value),
        };
        Some(amount.clamp(bounds[0], bounds[1]))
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
            "/highlight_threshold",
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
    fn fixed_choices_match_their_familys_saved_options() {
        use foveonic::source::ProcessingFamily::{self, Classic, Merrill, Quattro};
        fn check<T: Serialize>(choice: Choice<T>, families: &[ProcessingFamily]) {
            let control = controls::find(choice.field.id()).unwrap();
            let options = serde_json::to_value(choice.domain).unwrap();
            for &family in families {
                let Some(controls::Value::Choice(values)) = control.value_for(family) else {
                    panic!("expected fixed choices for {} in {family:?}", control.id);
                };
                let declared: Vec<_> = values.iter().map(|(_, saved)| *saved).collect();
                assert_eq!(options, serde_json::json!(declared), "{}", control.id);
            }
        }
        let all = &[Classic, Merrill, Quattro];
        check(field::RENDERING, all);
        check(field::TONE_METHOD, all);
        check(field::SHARPENING_METHOD, all);
        check(field::SATURATION_METHOD, all);
        check(field::BASE_RESPONSE, all);
        check(field::EXPOSURE_AUTO_COMPENSATION, all);
        check(field::HIGHLIGHT_METHOD, &[Merrill]);
        check(field::NOISE_METHOD, &[Merrill]);
        check(field::BANDING_METHOD, &[Merrill]);
        check(field::SPECKLE_METHOD, &[Merrill]);
        let solve = field::COLOR_FIELD_SOLVE;
        let control = controls::find(solve.field.id()).unwrap();
        let Some(controls::Value::Choice(values)) = control.value_for(Merrill) else {
            panic!("expected fixed solver choices");
        };
        assert_eq!(values.len(), solve.domain.len());
        for (_, saved) in values {
            let approach = serde_json::from_value(serde_json::json!(saved)).unwrap();
            assert!(solve.domain.contains(&approach));
        }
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
                field::PREVENT_COLOR_CLIPPING.field,
                &settings.prevent_color_clipping,
            ),
            Edit::set(
                field::EXPOSURE_AUTO_COMPENSATION.field,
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
                            let row =
                                Adjustment::bound(&Targets::current(ui.ctx()), field::EXPOSURE);
                            row.show(ui, "Exposure", None, false, None, 0.);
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
                            let row =
                                Adjustment::bound(&Targets::current(ui.ctx()), field::EXPOSURE);
                            row.show(ui, "Exposure", Some(1.), false, None, 0.);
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
