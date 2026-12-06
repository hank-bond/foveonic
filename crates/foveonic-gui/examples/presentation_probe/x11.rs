//! Reads the `_ICC_PROFILE` root-window property that X11 color tools set for the first screen.

use serde_json::{json, Value};
use x11rb::{connection::Connection, protocol::xproto::ConnectionExt as _};

/// Only the first screen's profile is named `_ICC_PROFILE`. Screen N uses `_ICC_PROFILE_N`.
pub fn report() -> Value {
    match profile() {
        Ok(Some(bytes)) => json!({"icc_profile": super::profile::summary(&bytes)}),
        Ok(None) => json!({"icc_profile": null}),
        Err(error) => json!({"error": error.to_string()}),
    }
}

fn profile() -> Result<Option<Vec<u8>>, Box<dyn std::error::Error>> {
    let (connection, screen) = x11rb::connect(None)?;
    let root = connection.setup().roots[screen].root;
    let atom = connection.intern_atom(true, b"_ICC_PROFILE")?.reply()?.atom;
    if atom == x11rb::NONE {
        return Ok(None);
    }
    let property = connection
        .get_property(
            false,
            root,
            atom,
            x11rb::protocol::xproto::AtomEnum::ANY,
            0,
            u32::MAX / 4,
        )?
        .reply()?;
    Ok((!property.value.is_empty()).then_some(property.value))
}
