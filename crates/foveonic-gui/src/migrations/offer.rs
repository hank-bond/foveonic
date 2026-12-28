//! Asks once at startup whether to bring earlier settings over, and lists them in Settings until they are removed.

use super::{Earlier, Source};
use crate::preferences::AppSettings;
use crate::widgets;
use eframe::egui;

const DIALOG_WIDTH: f32 = 460.;
/// Space inside the dialog's border.
const DIALOG_MARGIN: i8 = 20;
/// Space between the heading, the list, the explanation and the buttons.
const BLOCK_GAP: f32 = 12.;
const FILES_KEPT: &str =
    "The earlier files stay as they are. Settings lists them until you remove them.";
const WHAT_BRINGING_DOES: &str = "Bringing settings over adds their presets and family defaults to yours. Settings you have chosen in this version stay as they are.";

/// What the person chose about earlier settings.
pub enum Choice {
    BringOver(Vec<Source>),
    StartFresh,
    Remove(Source),
}

/// Earlier settings and whether the startup question is still open.
pub struct Offer {
    earlier: Earlier,
    /// Asked at startup while no settings in the current format exist, so
    /// the question is never asked again once either answer has been saved.
    asking: bool,
    /// Why the last bring-over failed. The startup question then offers
    /// only a fresh start.
    error: Option<String>,
}
impl Offer {
    pub fn new(earlier: Earlier, loaded: bool) -> Self {
        Self {
            asking: !loaded && !earlier.sources().is_empty(),
            earlier,
            error: None,
        }
    }
    /// Carry out `choice`. Settings brought over replace the settings value,
    /// and the next `commit` reports and saves the change like any other.
    /// `storage` is eframe's.
    pub fn apply(
        &mut self,
        choice: Choice,
        settings: &mut AppSettings,
        storage: Option<&mut (dyn eframe::Storage + 'static)>,
    ) {
        let result = match choice {
            Choice::BringOver(sources) => self.bring_over(&sources, settings),
            // Saving the defaults answers the question for later launches.
            Choice::StartFresh => {
                settings.save_soon();
                Ok(())
            }
            Choice::Remove(source) => {
                self.earlier.remove(source, storage);
                Ok(())
            }
        };
        // A failed bring-over keeps the startup question open.
        match result {
            Ok(()) => {
                self.asking = false;
                self.error = None;
            }
            Err(error) => {
                foveonic::support::report_error(
                    "migrations.bring_over",
                    &error,
                    Default::default(),
                );
                self.error = Some(error.to_string());
            }
        }
    }
    fn bring_over(
        &self,
        sources: &[Source],
        settings: &mut AppSettings,
    ) -> Result<(), serde_json::Error> {
        // While the startup question is open, the settings are only defaults,
        // even if something has saved them since, so what is brought replaces them.
        let current = (!self.asking)
            .then(|| serde_json::to_value(&settings.value))
            .transpose()?;
        match self.earlier.bring_over(sources, current) {
            Some(brought) => settings.replace_with(brought),
            None => Ok(()),
        }
    }

    pub fn asking(&self) -> bool {
        self.asking
    }

    /// The startup question, while it is open.
    pub fn dialog(&self, ctx: &egui::Context) -> Option<Choice> {
        if !self.asking {
            return None;
        }
        let sources = self.earlier.sources();
        let mut chosen = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(DIALOG_MARGIN);
        egui::Modal::new(egui::Id::unique("earlier settings"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(DIALOG_WIDTH);
                ui.heading("Settings from an earlier version");
                ui.add_space(BLOCK_GAP);
                ui.label("Foveonic found settings that an earlier version saved:");
                for source in &sources {
                    ui.label(format!("• {}", source.label()));
                }
                ui.add_space(BLOCK_GAP);
                if let Some(error) = &self.error {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("They could not be brought over: {error}"),
                    );
                } else {
                    ui.label("Bring them over to use them in this version.");
                }
                ui.weak(FILES_KEPT);
                ui.add_space(BLOCK_GAP * 1.5);
                // Right to left, so the default answer sits at the far right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let size = widgets::ControlSize::Large;
                    if self.error.is_none()
                        && widgets::button_sized(ui, "Bring over", true, size).clicked()
                    {
                        chosen = Some(Choice::BringOver(sources.clone()));
                    }
                    if widgets::button_sized(ui, "Start fresh", false, size).clicked() {
                        chosen = Some(Choice::StartFresh);
                    }
                });
            });
        chosen
    }

    /// The Settings group, while earlier settings remain.
    pub fn settings_group(&self, ui: &mut egui::Ui) -> Option<Choice> {
        let sources = self.earlier.sources();
        if sources.is_empty() {
            return None;
        }
        let mut chosen = None;
        ui.separator();
        ui.heading("Earlier versions");
        for source in sources {
            ui.label(source.label());
            ui.horizontal(|ui| {
                if ui.button("Bring over").clicked() {
                    chosen = Some(Choice::BringOver(vec![source]));
                }
                if ui
                    .button("Remove")
                    .on_hover_text("Delete the earlier settings. This cannot be undone.")
                    .clicked()
                {
                    chosen = Some(Choice::Remove(source));
                }
            });
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.weak(WHAT_BRINGING_DOES);
        chosen
    }
}
