//! Reads the `_ICC_PROFILE` root-window property that X11 color tools set for the first screen.

use super::monitor::HostAnswer;
use x11rb::{connection::Connection, protocol::xproto::ConnectionExt as _};

pub(crate) const PROPERTY: &[u8] = b"_ICC_PROFILE";

/// X11 never converts. Only the first screen's profile is named
/// `_ICC_PROFILE`, and the agreed design reads only that one.
pub fn query() -> HostAnswer {
    HostAnswer::Unconverted(root_profile())
}

fn root_profile() -> Result<Option<(String, Vec<u8>)>, String> {
    let (connection, screen) = x11rb::connect(None).map_err(|error| format!("X11: {error}"))?;
    let root = connection.setup().roots[screen].root;
    read_property(&connection, root)
        .map_err(|error| format!("{}: {error}", PROPERTY.escape_ascii()))
}

fn read_property(
    connection: &impl Connection,
    root: u32,
) -> Result<Option<(String, Vec<u8>)>, Box<dyn std::error::Error>> {
    let atom = connection.intern_atom(true, PROPERTY)?.reply()?.atom;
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
    Ok((!property.value.is_empty()).then(|| {
        (
            String::from_utf8_lossy(PROPERTY).into_owned(),
            property.value,
        )
    }))
}
