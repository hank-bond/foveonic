//! Owns editing-tool identities and the menus and actions for scoped recipes and presets, separately from rendered images.

mod actions;
pub mod advanced_color;
mod before;
pub mod dehaze;
pub mod direct_color;
mod menus;
mod sections;
pub mod white_balance;

pub use before::{Before, Rendition};
pub use foveonic::render::{EditScope as Scope, RecipeDefaults as Defaults};
pub use foveonic::shared_settings::Library;
pub use menus::{Action, Menus, State, ONE_PHOTO_ONLY};
pub use sections::{move_section, normalize as normalize_sections, Section};
