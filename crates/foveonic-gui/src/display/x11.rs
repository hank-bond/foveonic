//! Reads the `_ICC_PROFILE` root-window property that X11 color tools set for the first screen.

use super::monitor::HostAnswer;
use x11rb::{
    connection::Connection, protocol::xproto::ConnectionExt as _, rust_connection::RustConnection,
};

pub const PROPERTY: &[u8] = b"_ICC_PROFILE";

pub struct RootProfile {
    connection: RustConnection,
    root: u32,
}

impl RootProfile {
    pub fn connect() -> Result<Self, String> {
        let (connection, screen) = x11rb::connect(None).map_err(|error| error.to_string())?;
        let root = connection.setup().roots[screen].root;
        Ok(Self { connection, root })
    }

    /// X11 never converts. Only the first screen's profile is named
    /// `_ICC_PROFILE`, and the agreed design reads only that one.
    pub fn query(&self) -> HostAnswer {
        HostAnswer {
            system_converts: false,
            sdr_white: 1.,
            profile: self
                .profile()
                .map_err(|error| format!("{}: {error}", PROPERTY.escape_ascii())),
        }
    }

    fn profile(&self) -> Result<Option<(String, Vec<u8>)>, Box<dyn std::error::Error>> {
        let atom = self.connection.intern_atom(true, PROPERTY)?.reply()?.atom;
        if atom == x11rb::NONE {
            return Ok(None);
        }
        let property = self
            .connection
            .get_property(
                false,
                self.root,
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
}
