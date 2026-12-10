//! Configures display, appearance, help popovers, editing targets, retained memory, background disk reuse and Finder previews independently of photographic edits.

use crate::{preferences, widgets};
use eframe::egui;
use foveonic::disk_cache::Cache;

const BYTES_PER_GB: f64 = 1_000_000_000.;
const CACHE_BUDGET_GB: std::ops::RangeInclusive<f64> = 0.1..=1000.;
const BUDGET_DRAG_STEP_GB: f64 = 0.5;
const STATUS_REFRESH: std::time::Duration = std::time::Duration::from_millis(250);
const WINDOW_WIDTH: f32 = 360.;
const DISPLAY_GAMUT_WIDTH: f32 = 180.;
const DISPLAY_PROFILE_NOTICE_TITLE: &str = "Colors may look too strong on some screens";
const DISPLAY_PROFILE_NOTICE: &str = "Foveonic can't tell which color profile your screen uses, so photos are shown as sRGB. If they look more saturated here than in other apps, choose your screen's profile file (.icc or .icm) below.";
const LINUX_DISPLAY_PROFILE_NOTICE: &str = "If your desktop already applies one, leave this empty.";
const LINUX_PROFILE_NOTE: &str =
    "Leave this empty if your desktop already applies your monitor profile.";
const NO_PROFILE_ASSIGNED: &str =
    "Your screen has no color profile assigned, so colors are shown as sRGB.";
/// Windows 11 24H2 moved profile assignment into Settings.
const WINDOWS_ASSIGN_PROFILE: &str = "Assign one in Windows Settings > System > Display > Color profile, or in Color Management on older Windows.";
const WINDOW_CENTER_OFFSET: egui::Vec2 = egui::vec2(190., 240.);

/// What the person chose in Settings this frame.
#[derive(Default)]
pub struct Chosen {
    pub capture: Option<crate::diagnostics::Action>,
    pub earlier: Option<crate::migrations::Choice>,
}

/// Centers the window on the part of `ui` that panels have not taken.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &egui::Ui,
    open: &mut bool,
    preferences: &mut preferences::Preferences,
    earlier: &crate::migrations::Offer,
    cache: &Cache,
    display: &crate::display::Status,
    memory: crate::rendering::worker::MemoryStatus,
    diagnostics: &mut crate::diagnostics::Controller,
) -> Chosen {
    let ctx = ui.ctx();
    let available = ui.available_rect_before_wrap();
    let mut chosen = Chosen::default();
    egui::Window::new("Settings")
        .open(open)
        .resizable(false)
        .default_width(WINDOW_WIDTH)
        .default_pos(available.center() - WINDOW_CENTER_OFFSET)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height((available.height()-100.).max(200.)).show(ui, |ui| {
            ui.heading("Display");
            let gamut = &mut preferences.display_gamut;
            ui.horizontal(|ui| {
                ui.label("Gamut");
                let combo = egui::ComboBox::from_id_salt("display-gamut")
                    .width(DISPLAY_GAMUT_WIDTH).selected_text(gamut.label());
                widgets::dropdown(ui, combo, |ui| {
                    for option in crate::preferences::DisplayGamut::ALL {
                        ui.selectable_value(gamut, option, option.label());
                    }
                });
            });
            ui.weak("Monitor uses the display's active color profile.");
            ui.weak("The other choices limit photo colors before display.")
                .on_hover_text("Applies to the viewport, navigator and browser previews. Saved edits and TIFF/DNG output are unchanged.");
            display_profile(ui, preferences, display);
            ui.separator();
            appearance(ui, &mut preferences.appearance);
            ui.separator();
            help_popovers(ui, &mut preferences.help_popovers);
            ui.separator();
            ui.heading("Memory");
            ui.horizontal(|ui| {
                ui.label("Cache memory");
                let mut automatic = preferences.memory_cache_bytes.is_none();
                if ui.checkbox(&mut automatic, "Automatic").changed() {
                    // Start from what Automatic stands for here, so switching it off changes nothing.
                    let current = memory.automatic_preference_bytes
                        .unwrap_or(foveonic::render::DEFAULT_COMBINED_TARGET_BYTES);
                    preferences.memory_cache_bytes = (!automatic).then_some(current);
                }
                if let Some(bytes) = &mut preferences.memory_cache_bytes {
                    let mut mb = *bytes / preferences::MIB;
                    if ui.add(widgets::count_drag_value(&mut mb)
                        .range(preferences::MIN_MEMORY_CACHE_BYTES / preferences::MIB..=u64::MAX / preferences::MIB)
                        .speed(64.).suffix(" MB")).changed() {
                        *bytes = mb * preferences::MIB;
                    }
                }
            }).response.on_hover_text(memory_help(&foveonic::platform::CAPABILITIES));

            ui.label(format!("Retained data: {:.0} MB", memory.resources.total_bytes as f64 / preferences::MIB as f64))
                .on_hover_text("Known photo samples, display images and caches. Temporary processing and graphics-driver allocations are additional.");
            if memory.over_target_bytes > 0 {
                ui.weak(format!("{:.0} MB above the cache target", memory.over_target_bytes as f64 / preferences::MIB as f64));
            }
            ui.horizontal(|ui| {
                ui.label("Maximum editing targets");
                ui.add(widgets::count_drag_value(&mut preferences.multi_edit_limit)
                    .range(1..=usize::MAX).speed(1.));
            }).response.on_hover_text("The maximum number of viewport-selected photographs that receive editor changes. Browser selection remains unlimited.");
            ui.weak("The editing count is independent of cache memory.");
            ui.separator();
            ui.heading("Background processing");
            widgets::checkbox(ui, &mut preferences.background_full_image_completion,
                "Complete full images while idle")
                .on_hover_text("Prepare the rest of a zoomed photograph only after viewport, navigator, scopes and browser thumbnails finish. Turn this off to reduce battery use.");
            // Without a temporary directory, as in a browser, there is no disk cache to configure.
            if foveonic::disk_cache::available() {
                let settings = &mut preferences.disk_cache;
                ui.separator();
                ui.heading("Disk");
                widgets::checkbox(ui, &mut settings.enabled, "Enable disk cache");
                ui.add_enabled_ui(settings.enabled, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Disk space");
                        let mut gb = settings.max_bytes as f64 / BYTES_PER_GB;
                        let budget = crate::widgets::drag_value(&mut gb)
                            .range(CACHE_BUDGET_GB)
                            .speed(BUDGET_DRAG_STEP_GB)
                            .suffix(" GB");
                        if ui.add(budget).changed() {
                            settings.max_bytes = (gb * BYTES_PER_GB).round() as u64;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Look behind");
                        ui.add(
                            crate::widgets::drag_value(&mut settings.prefetch_behind)
                                .range(0..=usize::MAX)
                                .speed(1.),
                        );
                        ui.label("Look ahead");
                        ui.add(
                            crate::widgets::drag_value(&mut settings.prefetch_ahead)
                                .range(0..=usize::MAX)
                                .speed(1.),
                        );
                    })
                    .response
                    .on_hover_text(concat!(
                        "Read capture details and previews of these nearby photos ahead, ",
                        "following the visible browser order. Zero disables reading ahead in that direction.",
                    ));
                });
                ui.separator();
                let status = cache.status();
                let noun = if status.entries == 1 {
                    "photograph"
                } else {
                    "photographs"
                };
                let activity = if status.reading_ahead {
                    " · reading neighbors"
                } else if status.writing {
                    " · writing"
                } else {
                    ""
                };
                ui.label(format!(
                    "{:.2} GB · {} {noun}{activity}",
                    status.bytes as f64 / BYTES_PER_GB,
                    status.entries,
                ));
                if widgets::button(ui, "Clear cache", false, egui::Vec2::ZERO).clicked() {
                    cache.clear();
                }
                ui.weak("Temporary storage only. Entries expire after reboot.")
                    .on_hover_text(cache.directory().display().to_string());
                ui.weak("Capture details and display previews share this space limit.");
                ui.weak("Nearby photos' capture details and previews are read ahead in the background.");
            }
            // Only macOS has the Finder preview extension that reads these.
            if cfg!(macos) {
                ui.separator();
                finder_previews(ui, &mut preferences.shared);
            }
            chosen.earlier = earlier.settings_group(ui);
            ui.separator();
            ui.collapsing("Diagnostics", |ui| {
                chosen.capture = diagnostics.controls(ui);
            });
            });
        });
    if *open {
        ctx.request_repaint_after(STATUS_REFRESH);
    }
    chosen
}

fn appearance(ui: &mut egui::Ui, appearance: &mut crate::preferences::Appearance) {
    ui.heading("Appearance");
    ui.horizontal(|ui| {
        ui.label("Theme");
        for option in crate::preferences::Appearance::ALL {
            ui.selectable_value(appearance, option, option.label());
        }
    });
    ui.weak(
        "System follows your computer's light or dark setting, and is light where it has none.",
    );
}

fn help_popovers(ui: &mut egui::Ui, popovers: &mut crate::help::Popovers) {
    ui.heading("Help");
    ui.horizontal(|ui| {
        ui.label("Popovers");
        for option in crate::help::Popovers::ALL {
            ui.selectable_value(popovers, option, option.label(ui.ctx().os()));
        }
    });
    ui.weak("When explanations of editing, inspection, scope and navigator controls appear.");
}

const CAMERA_DEFAULTS: &str = "Camera defaults";
const FAMILY_DEFAULT: &str = "Family default";

/// How Finder's space-bar preview renders, and with which recipe for each camera family.
fn finder_previews(ui: &mut egui::Ui, shared: &mut foveonic::shared_settings::SharedSettings) {
    use foveonic::render::ProcessingQuality;
    use foveonic::shared_settings::{PreviewRecipe, PreviewResolution};
    ui.heading("Finder previews");
    let preview = &mut shared.finder_preview;
    ui.horizontal(|ui| {
        ui.label("Size");
        for (resolution, label) in [
            (PreviewResolution::Reduced, "Reduced"),
            (PreviewResolution::Full, "Full size"),
        ] {
            ui.selectable_value(&mut preview.resolution, resolution, label);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Processing");
        for (quality, label) in [
            (ProcessingQuality::Speed, "Speed"),
            (ProcessingQuality::Quality, "Quality"),
        ] {
            ui.selectable_value(&mut preview.quality, quality, label);
        }
    });
    // A grid, so the three dropdowns line up whatever the family names' widths.
    egui::Grid::new("finder-preview-recipes").show(ui, |ui| {
        for family in foveonic::source::ProcessingFamily::ALL {
            let name = foveonic::render::family(family).name();
            let current = shared.preview_choice(family);
            let mut chosen = current.clone();
            ui.label(name);
            {
                let combo = egui::ComboBox::from_id_salt(("finder-preview-recipe", name))
                    .width(DISPLAY_GAMUT_WIDTH)
                    .truncate()
                    .selected_text(match &current {
                        PreviewRecipe::CameraDefaults => CAMERA_DEFAULTS,
                        PreviewRecipe::FamilyDefault => FAMILY_DEFAULT,
                        PreviewRecipe::Preset(name) => name,
                    });
                widgets::dropdown(ui, combo, |ui| {
                    ui.selectable_value(
                        &mut chosen,
                        PreviewRecipe::CameraDefaults,
                        CAMERA_DEFAULTS,
                    );
                    ui.selectable_value(&mut chosen, PreviewRecipe::FamilyDefault, FAMILY_DEFAULT);
                    for (_, preset) in shared.editor.choices(family, crate::editor::Scope::All) {
                        let choice = PreviewRecipe::Preset(preset.name.clone());
                        ui.selectable_value(&mut chosen, choice, &preset.name);
                    }
                });
            }
            ui.end_row();
            if chosen != current {
                shared.finder_preview.recipes.insert(family, chosen);
            }
        }
    });
    ui.weak("Used when you press Space on a photograph in Finder.")
        .on_hover_text("Full size and Quality take longer and use more memory. A family's choices are Camera defaults, its default recipe, or one of its whole-editor presets. Icons always show the camera's embedded image.");
}

fn adaptive_id() -> egui::Id {
    egui::Id::unique("Adaptive limits")
}

pub fn open_adaptive(ctx: &egui::Context) {
    set_adaptive_open(ctx, true);
}

pub fn set_adaptive_open(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(adaptive_id(), open));
    ctx.request_repaint();
}

pub fn adaptive(ctx: &egui::Context, preferences: &mut preferences::Preferences) {
    if !ctx.data(|d| d.get_temp::<bool>(adaptive_id()).unwrap_or(false)) {
        return;
    }
    let mut close = false;
    let response = egui::Modal::new(adaptive_id()).show(ctx, |ui| {
        ui.set_width(WINDOW_WIDTH);
        ui.heading("Adaptive limits");
        ui.weak("Shared across photos. Separate caps for each profile.");
        crate::controls::adaptive_limits(ui, &mut preferences.adaptive_tone_tuning);
        if ui.button("Reset tuning limits").clicked() {
            preferences.adaptive_tone_tuning = Default::default();
        }
        ui.weak("HDR amounts, not stops. Photo edits keep only the profile.");

        close |= ui.button("Close").clicked();
    });
    close |= response.should_close();
    if close {
        ctx.data_mut(|d| d.insert_temp(adaptive_id(), false));
    }
}

#[cfg(test)]
#[path = "application_settings_test.rs"]
mod tests;

/// A message inside Settings that the Settings button reflects until the
/// person dismisses it. Dismissals persist, so each notice shows at most
/// until then.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Notice {
    /// Nothing converts colors to the monitor and the host could not say which
    /// profile it has, and the Display profile setting is empty. A monitor
    /// without an assigned profile is sRGB, as every color-managed app treats
    /// it, so it needs no notice.
    DisplayProfile,
}
impl Notice {
    const ALL: [Self; 1] = [Self::DisplayProfile];

    fn applies(
        self,
        preferences: &preferences::Preferences,
        display: &crate::display::Status,
    ) -> bool {
        match self {
            Self::DisplayProfile => {
                display.profile_unknown() && preferences.display_profile.is_none()
            }
        }
    }

    fn pending(
        self,
        preferences: &preferences::Preferences,
        display: &crate::display::Status,
    ) -> bool {
        !preferences.dismissed_notices.contains(&self) && self.applies(preferences, display)
    }

    fn any_pending(
        preferences: &preferences::Preferences,
        display: &crate::display::Status,
    ) -> bool {
        Self::ALL
            .iter()
            .any(|notice| notice.pending(preferences, display))
    }
}

/// The Settings button takes the attention tint while a notice is pending.
pub fn button(
    ui: &mut egui::Ui,
    open: bool,
    preferences: &preferences::Preferences,
    display: &crate::display::Status,
) -> egui::Response {
    if Notice::any_pending(preferences, display) {
        widgets::notice_button(ui, "Settings", Some(widgets::Tint::Attention))
    } else {
        widgets::button(ui, "Settings", open, egui::Vec2::ZERO)
    }
}

/// The callout for a pending notice. Its Got it button dismisses it.
fn notice_callout(
    ui: &mut egui::Ui,
    preferences: &mut preferences::Preferences,
    notice: Notice,
    title: &str,
    paragraphs: &[&str],
) {
    let color = widgets::Tint::Attention.color(ui.visuals());
    let dismissed = egui::Frame::group(ui.style())
        .fill(color.gamma_multiply(widgets::TINT_FILL))
        .stroke(egui::Stroke::new(1., color))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(title).strong().color(color));
            for paragraph in paragraphs {
                ui.label(*paragraph);
            }
            ui.button("Got it").clicked()
        })
        .inner;
    if dismissed {
        preferences.dismissed_notices.insert(notice);
    }
}

/// The Display profile applies only while the host does not convert the window.
fn display_profile(
    ui: &mut egui::Ui,
    preferences: &mut preferences::Preferences,
    display: &crate::display::Status,
) {
    let evaluation = display.evaluation.as_ref();
    if evaluation.is_some_and(|evaluation| evaluation.system_converts == Some(true)) {
        ui.weak("Color is managed by the system.");
        if display.presentation.srgb_fallback() {
            ui.weak("This window uses the sRGB display fallback.");
        }
        return;
    }
    // The callout's text points below, to the setting.
    let notice = Notice::DisplayProfile.pending(preferences, display);
    if notice {
        notice_callout(
            ui,
            preferences,
            Notice::DisplayProfile,
            DISPLAY_PROFILE_NOTICE_TITLE,
            // Only Linux desktops may apply the profile themselves.
            if cfg!(linux) {
                &[DISPLAY_PROFILE_NOTICE, LINUX_DISPLAY_PROFILE_NOTICE]
            } else {
                &[DISPLAY_PROFILE_NOTICE]
            },
        );
    }
    let profile = &mut preferences.display_profile;
    let chose = ui
        .horizontal(|ui| {
            let mut chose = false;
            ui.label("Display profile");
            let name = profile
                .as_deref()
                .and_then(std::path::Path::file_name)
                .map_or("None".into(), |name| name.to_string_lossy());
            ui.label(name).on_hover_text(
                profile
                    .as_deref()
                    .map_or("".into(), |path| path.display().to_string()),
            );
            if ui.button("Choose…").clicked() {
                if let Some(path) = crate::host::pick_file("ICC profile", &["icc", "icm"]) {
                    *profile = Some(path);
                    // A chosen profile answers the notice for good.
                    chose = true;
                }
            }
            if profile.is_some() && ui.button("Clear").clicked() {
                *profile = None;
            }
            chose
        })
        .inner;
    if chose {
        preferences.dismissed_notices.insert(Notice::DisplayProfile);
    }
    // The callout repeats the Linux note, so the note shows only without it.
    if cfg!(linux) && !notice {
        ui.weak(LINUX_PROFILE_NOTE);
    }
    match evaluation.map(|evaluation| (&evaluation.convert_to, &evaluation.error)) {
        Some((_, Some(error))) => {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        Some((Some(converted), None)) => {
            ui.weak(format!("Converting to {}.", converted.description));
        }
        Some((None, None)) => {
            ui.weak(NO_PROFILE_ASSIGNED);
            if cfg!(windows) {
                ui.weak(WINDOWS_ASSIGN_PROFILE);
            }
        }
        None => (),
    }
}

/// What Automatic means depends on whether the build has its own memory ceiling.
fn memory_help(capabilities: &foveonic::platform::Capabilities) -> String {
    let gigabytes = |bytes: u64| bytes as f64 / BYTES_PER_GB;
    match (capabilities.cpu_memory_bytes, capabilities.gpu_memory_bytes) {
        (Some(cpu), Some(gpu)) => format!(
            "Target for retained image and browser caches. Automatic uses {:.1} GB of system memory and {:.1} GB of graphics memory, the most this build allows; a lower setting lowers both. Temporary processing uses additional memory.",
            gigabytes(cpu),
            gigabytes(gpu),
        ),
        _ => "Target for retained image and browser caches. With a separate graphics card it governs system memory and can lower the graphics card's limit. Automatic keeps 4 GB of system memory and uses the graphics card's memory less a margin, or 2 GB in all on shared memory. Temporary processing uses additional memory.".into(),
    }
}
