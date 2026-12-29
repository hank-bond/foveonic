//! Owns editing sections, which controls each holds, and the menus and actions for presets and defaults, separately from rendered images.

mod actions;
pub mod advanced_color;
mod before;
pub mod dehaze;
pub mod direct_color;
mod menus;
mod sections;
pub mod white_balance;

pub use actions::Action;
pub(crate) use actions::{reset_baselines, reset_recipe, set_default};
pub use before::{Before, Rendition};
pub use foveonic::shared_settings::Library;
pub use menus::{header, listed, State, ONE_PHOTO_ONLY};
pub use sections::{move_section, normalize as normalize_sections, Scope, Section};
