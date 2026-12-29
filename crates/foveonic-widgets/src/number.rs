//! Shows numeric ranges and reports entry, nudges and relative drags.
const VALUE_SIGNIFICANT_DIGITS: usize = 3;
/// What an automatic row's value box reads while Auto is on.
pub const AUTOMATIC_TEXT: &str = "auto";
pub const VALUE_DECIMAL_PLACES: usize = 2;

/// Photographic adjustment widgets and their layout measurements share this policy.
pub fn format_numeric_value(value: f64, integral: bool) -> String {
    if integral && value.abs() < 1000. {
        format!("{value:.0}")
    } else {
        format_parameter_value(value)
    }
}

/// Reserve every display form before a slider can change its adjacent readout.
fn numeric_field_width(
    ui: &egui::Ui,
    range: &std::ops::RangeInclusive<f64>,
    integral: bool,
) -> f32 {
    let font = ui.style().drag_value_text_style.resolve(ui.style());
    let largest = range.start().abs().max(range.end().abs());
    let large_sample = -1.23456789 * 10_f64.powi(largest.log10().floor() as i32);
    let text_width = [
        format_numeric_value(*range.start(), integral),
        format_numeric_value(*range.end(), integral),
        "-0.00".into(),
        "Multi".into(),
        AUTOMATIC_TEXT.into(),
        format_numeric_value(large_sample, integral),
    ]
    .into_iter()
    .map(|text| {
        ui.painter()
            .layout_no_wrap(text, font.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x
    })
    .fold(0., f32::max);
    (text_width + 2. * ui.spacing().button_padding.x).max(ui.spacing().interact_size.x)
}

/// Compact readouts use at most three significant digits and two decimal places.
/// Tiny values round to zero for display while the stored setting keeps its precision.
pub fn format_parameter_value(value: f64) -> String {
    if value.abs() < 0.5 * 10_f64.powi(-(VALUE_DECIMAL_PLACES as i32)) {
        return "0.00".into();
    }
    if !value.is_finite() {
        return value.to_string();
    }
    let (mantissa, exponent) = rounded_scientific(value);
    if !(-3..VALUE_SIGNIFICANT_DIGITS as i32).contains(&exponent) {
        return format!(
            "{}e{exponent}",
            mantissa.trim_end_matches('0').trim_end_matches('.')
        );
    }
    let decimals =
        ((VALUE_SIGNIFICANT_DIGITS as i32 - 1 - exponent) as usize).min(VALUE_DECIMAL_PLACES);
    format!("{value:.decimals$}")
}

/// The mantissa and exponent of `value` rounded to the shown significant digits.
/// Reading the exponent after rounding lets carries such as 9.999 -> 10.0
/// choose the correct number of decimal places too.
fn rounded_scientific(value: f64) -> (String, i32) {
    let scientific = format!(
        "{value:.precision$e}",
        precision = VALUE_SIGNIFICANT_DIGITS - 1
    );
    let (mantissa, exponent) = scientific.split_once('e').expect("formatted exponent");
    (mantissa.into(), exponent.parse().expect("numeric exponent"))
}

/// The place value of the last digit `format_numeric_value` shows for `value`.
pub fn last_shown_digit(value: f64, integral: bool) -> f64 {
    if integral && value.abs() < 1000. {
        return 1.;
    }
    let smallest = 10_f64.powi(-(VALUE_DECIMAL_PLACES as i32));
    if !value.is_finite() || value.abs() < 0.5 * smallest {
        return smallest;
    }
    let (_, exponent) = rounded_scientific(value);
    10_f64
        .powi(exponent - (VALUE_SIGNIFICANT_DIGITS as i32 - 1))
        .max(smallest)
}

/// The border of a selected control under the pointer.
pub fn selected_hover_border(visuals: &egui::Visuals) -> egui::Color32 {
    if visuals.dark_mode {
        egui::Color32::from_rgb(140, 190, 255)
    } else {
        egui::Color32::from_rgb(30, 80, 150)
    }
}

/// Draw the widgets that follow in `ui` as selected, like a selected button.
pub fn select_widgets(ui: &mut egui::Ui) {
    let selection = ui.visuals().selection;
    let hover = selected_hover_border(ui.visuals());
    let widgets = &mut ui.visuals_mut().widgets;
    for (widget, border) in [
        (&mut widgets.inactive, selection.stroke.color),
        (&mut widgets.hovered, hover),
        (&mut widgets.active, hover),
    ] {
        widget.bg_fill = selection.bg_fill;
        widget.weak_bg_fill = selection.bg_fill;
        widget.bg_stroke = egui::Stroke::new(1_f32, border);
        widget.fg_stroke.color = selection.stroke.color;
    }
}

/// Keep slider tracks distinct from both linked groups and the main panel.
pub fn slider_track_fill(visuals: &egui::Visuals) -> egui::Color32 {
    egui::Color32::from_gray(if visuals.dark_mode { 60 } else { 185 })
}

/// Up/Down nudges the shown digit before the last, which Option+Up/Down nudges.
const COARSE_NUDGE_FACTOR: f64 = 10.;

/// A focused value box's nudge from `value`: floats move by their shown
/// digits and land on them, stepped rows by whole steps, integers by one.
pub fn nudged(
    value: f64,
    coarse_nudges: f64,
    fine_nudges: f64,
    step: Option<f64>,
    integral: bool,
    bounds: [f64; 2],
) -> f64 {
    let next = match step {
        Some(step) => value + (coarse_nudges + fine_nudges) * step,
        None if integral => value + coarse_nudges + fine_nudges,
        None => {
            // Start from the shown value, so digits the box hides stay hidden.
            let last = last_shown_digit(value, false);
            let shown = (value / last).round() * last;
            let moved = shown + coarse_nudges * last * COARSE_NUDGE_FACTOR + fine_nudges * last;
            let grid = last_shown_digit(moved, false);
            (moved / grid).round() * grid
        }
    };
    next.clamp(bounds[0], bounds[1])
}

/// Typed text that asks for Auto.
fn is_automatic_text(text: &str) -> bool {
    let text = text.trim();
    text.eq_ignore_ascii_case(AUTOMATIC_TEXT) || text.eq_ignore_ascii_case("a")
}

/// A copy of egui's default number parser, which setting a custom parser drops.
fn parse_number(text: &str) -> Option<f64> {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '−' { '-' } else { c })
        .collect::<String>()
        .parse()
        .ok()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Automatic {
    pub on: bool,
    pub mixed: bool,
    pub known: bool,
    pub mark: Option<f64>,
}

/// The endpoints are sufficient for drawing. Only the editor holds individual starts.
#[derive(Clone, Copy)]
pub struct Number {
    pub extent: Option<[f64; 2]>,
    pub bounds: [f64; 2],
    pub step: Option<f64>,
    pub integral: bool,
    pub automatic: Option<Automatic>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// A value-box press has no offset until it becomes a drag. A track
    /// press can move the value immediately, including by zero.
    Drag {
        started: bool,
        offset: Option<f64>,
    },
    Nudge {
        coarse: f64,
        fine: f64,
    },
    Set(f64),
    Reset,
    ToggleAuto,
    Auto,
}

pub struct Response {
    pub track: egui::Response,
    pub readout: egui::Response,
    pub gesture: Option<Gesture>,
}

#[derive(Clone, Copy, Default)]
struct Clicks {
    press: Click,
    previous_plain: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Click {
    #[default]
    None,
    Ordinary,
    Auto,
    Reset,
}

// The track acts on press and the box on release. A frame can contain
// the end of one click and the beginning of another.
pub(super) fn clicks(response: &egui::Response, automatic: bool) -> (bool, Click) {
    let ctx = &response.ctx;
    if !response.hovered() && !ctx.is_being_dragged(response.id) {
        return (false, Click::None);
    }
    let mut state = ctx
        .data(|data| data.get_temp::<Clicks>(response.id))
        .unwrap_or_default();
    let mut completed = Click::None;
    ctx.input(|input| {
        let primary = egui::PointerButton::Primary;
        for event in &input.events {
            let egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            if *pressed {
                state.press = if automatic && modifiers.command {
                    Click::Auto
                } else {
                    Click::Ordinary
                };
            } else if input.pointer.primary_clicked() {
                // egui counts nearby clicks regardless of modifiers.
                let repeated = input.pointer.button_double_clicked(primary)
                    || input.pointer.button_triple_clicked(primary);
                if state.press == Click::Ordinary && repeated && state.previous_plain {
                    completed = Click::Reset;
                } else if completed != Click::Reset {
                    completed = state.press;
                }
                state.previous_plain = completed == Click::Ordinary;
            }
        }
    });
    ctx.data_mut(|data| data.insert_temp(response.id, state));
    (state.press == Click::Auto, completed)
}

const SCRUB_SPEED: f64 = 0.01;

// egui's shortcut matching also accepts Shift, which belongs to text selection.
fn nudges(input: &mut egui::InputState) -> (f64, f64) {
    let (mut coarse, mut fine) = (0., 0.);
    input.events.retain(|event| {
        let egui::Event::Key {
            key,
            modifiers,
            pressed: true,
            ..
        } = event
        else {
            return true;
        };
        let step = match key {
            egui::Key::ArrowUp => 1.,
            egui::Key::ArrowDown => -1.,
            _ => return true,
        };
        match *modifiers {
            egui::Modifiers::NONE => coarse += step,
            egui::Modifiers::ALT => fine += step,
            _ => return true,
        }
        false
    });
    (coarse, fine)
}

#[derive(Clone, Default)]
struct Draft {
    text: String,
    changed: bool,
}

impl Draft {
    fn start(ctx: &egui::Context, id: egui::Id, text: String) -> Self {
        // Start a fresh text undo history with the displayed value selected.
        let mut state = egui::text_edit::TextEditState::default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::select_all_str(&text)));
        state.store(ctx, id);
        Self {
            text,
            changed: false,
        }
    }

    fn assignment(&self, automatic: bool) -> Option<Gesture> {
        if !self.changed {
            None
        } else if automatic && is_automatic_text(&self.text) {
            Some(Gesture::Auto)
        } else {
            parse_number(&self.text)
                .filter(|v| v.is_finite())
                .map(Gesture::Set)
        }
    }
}

impl Number {
    /// egui can still report a click on release after a cancelled press.
    pub fn cancel_click(ctx: &egui::Context, id: egui::Id) {
        ctx.data_mut(|d| d.remove::<Clicks>(id));
    }

    pub fn shared(&self) -> Option<f64> {
        self.extent
            .and_then(|[low, high]| (low == high).then_some(low))
    }

    pub fn mixed(&self) -> bool {
        self.extent.is_some_and(|[low, high]| low != high)
            || self.automatic.is_some_and(|a| a.mixed)
    }

    pub fn show(&self, ui: &mut egui::Ui) -> Response {
        let width = numeric_field_width(ui, &(self.bounds[0]..=self.bounds[1]), self.integral);
        ui.spacing_mut().slider_width =
            (ui.available_width() - width - ui.spacing().item_spacing.x).max(35.);
        let (track, change) = ui
            .scope(|ui| {
                ui.visuals_mut().widgets.inactive.bg_fill = slider_track_fill(ui.visuals());
                crate::track::track(
                    ui,
                    self.extent,
                    self.bounds,
                    self.step.or(self.integral.then_some(1.)),
                    self.automatic,
                )
            })
            .inner;
        let (readout, gesture) = ui
            .allocate_ui_with_layout(
                egui::vec2(width, ui.spacing().interact_size.y),
                egui::Layout::centered_and_justified(ui.layout().main_dir()),
                |ui| self.readout(ui, change),
            )
            .inner;
        Response {
            track,
            readout,
            gesture,
        }
    }

    fn label(&self) -> String {
        if self.automatic.is_some_and(|a| a.on) {
            AUTOMATIC_TEXT.to_owned()
        } else if self.mixed() {
            "Multi".to_owned()
        } else if let Some(value) = self.shared() {
            format_numeric_value(value, self.integral)
        } else {
            "—".to_owned()
        }
    }

    fn readout(
        &self,
        ui: &mut egui::Ui,
        track: Option<Gesture>,
    ) -> (egui::Response, Option<Gesture>) {
        if self.automatic.is_some_and(|a| a.on) {
            select_widgets(ui);
        }
        let id = ui.next_auto_id();
        let mut draft = ui.data_mut(|d| d.remove_temp::<Draft>(id));
        // The track and box edit the same value. Taking the track supersedes
        // unfinished text, even when the initial displacement is zero.
        if track.is_some() || ui.ctx().read_response(id).is_none() {
            draft = None;
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        let editing = ui.is_enabled()
            && ui.memory_mut(|m| {
                m.interested_in_focus(id, ui.layer_id());
                m.has_focus(id)
            });
        let style = ui.style().drag_value_text_style.clone();
        let (response, coarse, fine) = if editing {
            let entry = draft.get_or_insert_with(|| Draft::start(ui.ctx(), id, self.label()));
            let (coarse, fine) = ui.input_mut(nudges);
            let response = ui.add(
                egui::TextEdit::singleline(&mut entry.text)
                    .id(id)
                    .align(ui.layout().align2())
                    .desired_width(0.)
                    .min_size(ui.spacing().interact_size)
                    .font(style),
            );
            entry.changed |= response.changed();
            (response, coarse, fine)
        } else {
            let response = ui
                .add(
                    egui::Button::new(egui::RichText::new(self.label()).text_style(style))
                        .min_size(ui.spacing().interact_size)
                        .sense(egui::Sense::click_and_drag()),
                )
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            (response, 0., 0.)
        };

        let (auto_press, click) = clicks(&response, self.automatic.is_some());
        let action = if track.is_some() {
            track
        } else if click == Click::Auto && response.clicked() {
            response.surrender_focus();
            Some(Gesture::ToggleAuto)
        } else if click == Click::Reset {
            response.surrender_focus();
            Some(Gesture::Reset)
        } else if !ui.is_enabled() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            None
        } else if let Some(entry) = draft {
            if coarse != 0. || fine != 0. {
                // On the first frame of entry egui has already scheduled
                // focus navigation for the arrow we just consumed.
                ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
                Some(match entry.assignment(self.automatic.is_some()) {
                    Some(Gesture::Set(value)) => Gesture::Set(nudged(
                        value,
                        coarse,
                        fine,
                        self.step,
                        self.integral,
                        self.bounds,
                    )),
                    _ => Gesture::Nudge { coarse, fine },
                })
            } else if ui.memory(|m| m.has_focus(id)) {
                ui.data_mut(|d| d.insert_temp(id, entry));
                None
            } else {
                entry.assignment(self.automatic.is_some())
            }
        } else if click == Click::Ordinary && response.clicked() {
            response.request_focus();
            // Shortcut routing checks for a focused text edit before the next frame draws.
            let entry = Draft::start(ui.ctx(), id, self.label());
            ui.data_mut(|d| d.insert_temp(id, entry));
            None
        } else if !auto_press && response.is_pointer_button_down_on() {
            let started = ui.input(|i| i.pointer.primary_pressed());
            let offset = response.total_drag_delta().map(|delta| {
                let speed = if self.integral { 1. } else { SCRUB_SPEED };
                let step = self.step.unwrap_or(speed);
                (f64::from(delta.x - delta.y) * speed / step).round() * step
            });
            Some(Gesture::Drag { started, offset })
        } else {
            None
        };
        (response, action)
    }
}
