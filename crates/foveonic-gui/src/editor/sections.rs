//! Names the editor's sections, which controls each holds for a camera family, and their visual order.

use foveonic::render::controls::{self, Entries};
use foveonic::render::{Noise, Recipe, Restoration, Sharpening};
use foveonic::source::ProcessingFamily;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// An editor section. Preferences save the section order by these names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Section {
    WhiteBalance,
    Mix,
    Tone,
    Saturation,
    ColorEditor,
    Noise,
    Detail,
    Sharpening,
    Dehaze,
    HighlightRecovery,
}

impl Section {
    pub const ALL: [Self; 10] = [
        Self::WhiteBalance,
        Self::Mix,
        Self::Tone,
        Self::Saturation,
        Self::ColorEditor,
        Self::Noise,
        Self::Detail,
        Self::Sharpening,
        Self::Dehaze,
        Self::HighlightRecovery,
    ];

    /// The section holding the control. Rendering, color mode, clipping,
    /// crop and rotation have no section.
    fn of(id: &str) -> Option<Self> {
        let under = |prefix: &str| {
            id.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let section = match () {
            _ if ["/white_balance", "/white_balance_bias"]
                .into_iter()
                .any(under) =>
            {
                Self::WhiteBalance
            }
            _ if under("/monochrome/mix") => Self::Mix,
            _ if [
                "/tone_enabled",
                "/exposure",
                "/exposure_auto",
                "/exposure_auto_compensation",
                "/tone",
                "/tonal_ranges",
                "/photographic/tone_method",
                "/photographic/base_response",
                "/photographic/brightness",
                "/photographic/local_contrast",
            ]
            .into_iter()
            .any(under) =>
            {
                Self::Tone
            }
            _ if [
                "/saturation_enabled",
                "/saturation",
                "/photographic/saturation_method",
                "/photographic/perceptual",
            ]
            .into_iter()
            .any(under) =>
            {
                Self::Saturation
            }
            _ if ["/color_editor_enabled", "/photographic/color_editor"]
                .into_iter()
                .any(under) =>
            {
                Self::ColorEditor
            }
            _ if under(Sharpening::CONTROL_PREFIX) => Self::Sharpening,
            _ if under(Restoration::CONTROL_PREFIX) => Self::Detail,
            _ if under(Noise::CONTROL_PREFIX) => Self::Noise,
            _ if under("/dehaze") => Self::Dehaze,
            _ if [
                "/highlight_restoration",
                "/highlight_amount",
                "/highlight_threshold_ev",
                "/highlight_mode",
                "/color_field",
            ]
            .into_iter()
            .any(under) =>
            {
                Self::HighlightRecovery
            }
            _ => return None,
        };
        Some(section)
    }
}

/// What a preset, a default or a reset covers: the whole editor or one section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    All,
    Tool(Section),
}

impl Scope {
    /// Whole recipes include inactive choices. The mixer edits only its visible participants.
    pub fn applies_to(self, recipe: &Recipe) -> bool {
        self != Self::Tool(Section::Mix) || recipe.is_monochrome()
    }

    /// Whether this scope covers the control `id` for photos of `family`:
    /// one the family offers. The whole editor leaves out crop and rotation,
    /// which belong to the photo and travel only with a copied recipe.
    pub fn holds(self, id: &str, family: ProcessingFamily) -> bool {
        controls::offers_control(family, id)
            && match self {
                Self::All => !["/crop", "/rotation"].contains(&id),
                Self::Tool(section) => Section::of(id) == Some(section),
            }
    }

    /// The entries of `settings` this scope covers, for a photo of `family`.
    pub fn entries(self, settings: &Recipe, family: ProcessingFamily) -> Entries {
        let mut entries = controls::entries(settings, family);
        entries.retain(|id, _| self.holds(id, family));
        entries
    }

    /// The scope whose menu lists a preset with these entries for photos of
    /// `family`: the one section holding every entry the family offers, or
    /// the whole editor. A preset with no entry the family offers is listed
    /// nowhere.
    pub fn of_preset(entries: &Entries, family: ProcessingFamily) -> Option<Self> {
        let offered: Vec<_> = entries
            .keys()
            .filter(|id| controls::offers_control(family, id))
            .collect();
        let (first, rest) = offered.split_first()?;
        let section = Section::of(first);
        Some(match section {
            Some(section) if rest.iter().all(|id| Section::of(id) == Some(section)) => {
                Self::Tool(section)
            }
            _ => Self::All,
        })
    }
}

pub fn normalize(order: &mut Vec<Section>) {
    if !order.contains(&Section::WhiteBalance) {
        order.insert(0, Section::WhiteBalance);
    }
    if !order.contains(&Section::Saturation) {
        if let Some(index) = order.iter().position(|s| *s == Section::Tone) {
            order.insert(index + 1, Section::Saturation);
        }
    }
    let mut seen = BTreeSet::new();
    order.retain(|section| seen.insert(*section));
    for section in Section::ALL {
        if seen.insert(section) {
            order.push(section);
        }
    }
}
pub fn move_section(order: &mut Vec<Section>, source: Section, target: Section, after: bool) {
    if source == target {
        return;
    }
    if !order.contains(&target) {
        return;
    }
    order.retain(|s| *s != source);
    let index = order.iter().position(|s| *s == target).unwrap() + usize::from(after);
    order.insert(index, source);
}

#[cfg(test)]
#[path = "sections_test.rs"]
mod tests;
