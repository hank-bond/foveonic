//! Groups photographic operations by sensor correction, color or monochrome reconstruction, and finishing.

// The node gate enables the raw GPU method rules only inside production nodes.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

pub(crate) mod color;
pub(crate) mod finish;
pub(crate) mod monochrome;
pub(crate) mod sensor;
