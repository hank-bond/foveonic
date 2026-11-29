//! Plans viewport photos' images, reconciles render work against them and stores delivered images.

pub(crate) mod coordinator;
pub(crate) mod matching;
pub(crate) mod quality;
pub(crate) mod rendered;
pub(crate) mod request;
pub(crate) mod runtime;
pub(crate) mod smart;
mod source_loader;
pub(crate) mod view_images;
pub(crate) mod view_plan;
pub(crate) mod viewport_plan;
pub(crate) mod views;
pub(crate) mod worker;

/// Replies a channel holds before its sender blocks. One tick can finish every
/// photo of a multi-edit, and with fewer slots the render worker stalled until
/// the next UI frame drained them. Queued replies stay in the memory inventory.
pub(crate) const REPLY_SLOTS: usize = 2 * crate::preferences::DEFAULT_MULTI_EDIT_LIMIT;
