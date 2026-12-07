//! Assigns the window's monitor a profile through the host, as a person would in the system's color settings, and puts the host's state back afterwards.

/// How the host is told, for the check's report.
pub(super) use host::METHOD;

/// A profile the host reports for the window's monitor until it is removed or
/// dropped. It owns the host's state from the first change, so dropping it
/// also restores the host when a step fails or a failed check unwinds.
pub(super) struct Assignment {
    host: host::Host,
    removed: bool,
}

impl Assignment {
    /// `None` where the host reports no monitor profile to the app: macOS and
    /// the browser convert themselves, and Wayland offers none.
    pub(super) fn assign(window: &eframe::Frame, profile: &[u8]) -> Option<Result<Self, String>> {
        Some(host::Host::prepare(window)?.and_then(|host| {
            let assignment = Self {
                host,
                removed: false,
            };
            assignment.host.apply(profile)?;
            Ok(assignment)
        }))
    }

    pub(super) fn remove(mut self) -> Result<(), String> {
        self.removed = true;
        self.host.restore()
    }
}

impl Drop for Assignment {
    fn drop(&mut self) {
        if !self.removed {
            let _ = self.host.restore();
        }
    }
}

/// The per-user WCS default, which needs no administrator: the user scope and
/// a profile file in the color directory, which users may add and delete.
#[cfg(windows)]
mod host {
    use crate::display::win32;
    use windows::{
        core::{HSTRING, PCWSTR},
        Win32::UI::ColorSystem::*,
    };

    pub const METHOD: &str = "WCS per-user default";
    /// Unique to the display check, so it never replaces a person's profile.
    const FILE_NAME: &str = "foveonic-display-check-adobe-rgb.icc";

    pub struct Host {
        key: [u16; 128],
        file: std::path::PathBuf,
        /// Whether the monitor used per-user profiles before the check.
        per_user: bool,
    }

    fn checked(done: windows::core::BOOL, what: &str) -> Result<(), String> {
        done.ok().map_err(|error| format!("{what}: {error}"))
    }

    impl Host {
        /// Reads what the check changes. Nothing changes yet.
        pub fn prepare(window: &eframe::Frame) -> Option<Result<Self, String>> {
            Some((|| {
                let monitor =
                    crate::display::window_monitor(window).map_err(|error| error.to_string())?;
                let key = win32::monitor_key(monitor)?;
                Ok(Self {
                    per_user: win32::uses_per_user_profiles(&key)?,
                    file: win32::color_directory()?.join(FILE_NAME),
                    key,
                })
            })())
        }

        pub fn apply(&self, profile: &[u8]) -> Result<(), String> {
            std::fs::write(&self.file, profile)
                .map_err(|error| format!("cannot write {}: {error}", self.file.display()))?;
            let key = PCWSTR(self.key.as_ptr());
            // SAFETY: the key and name are NUL-terminated.
            unsafe {
                checked(
                    WcsSetUsePerUserProfiles(key, win32::CLASS_MONITOR, true),
                    "WcsSetUsePerUserProfiles",
                )?;
                checked(
                    WcsAssociateColorProfileWithDevice(
                        WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                        &HSTRING::from(FILE_NAME),
                        key,
                    ),
                    "WcsAssociateColorProfileWithDevice",
                )
            }
        }

        /// Undoes every change, also after a partial `apply`.
        pub fn restore(&self) -> Result<(), String> {
            let key = PCWSTR(self.key.as_ptr());
            // Windows 11 reports ERROR_PROFILE_NOT_ASSOCIATED_WITH_DEVICE even
            // when this removes the association, so the default is read back.
            // SAFETY: the key and name are NUL-terminated.
            let _ = unsafe {
                WcsDisassociateColorProfileFromDevice(
                    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
                    &HSTRING::from(FILE_NAME),
                    key,
                )
            };
            let still_default = win32::default_profile(&self.key, true)
                .is_ok_and(|name| name.as_deref() == Some(FILE_NAME));
            // SAFETY: the key is NUL-terminated.
            let flag = checked(
                unsafe { WcsSetUsePerUserProfiles(key, win32::CLASS_MONITOR, self.per_user) },
                "WcsSetUsePerUserProfiles",
            );
            let file = match std::fs::remove_file(&self.file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("cannot delete {}: {error}", self.file.display()))
                }
                _ => Ok(()),
            };
            if still_default {
                return Err(format!("{FILE_NAME} is still the monitor's default"));
            }
            flag.and(file)
        }
    }
}

/// The `_ICC_PROFILE` root-window property, which X11 color tools set.
#[cfg(linux)]
mod host {
    use crate::display::x11::PROPERTY;
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode},
        rust_connection::RustConnection,
        wrapper::ConnectionExt as _,
    };

    pub const METHOD: &str = "X11 _ICC_PROFILE";

    pub struct Host {
        connection: RustConnection,
        root: u32,
        atom: u32,
        /// The property's type and bytes before the check, if it was set.
        previous: Option<(u32, Vec<u8>)>,
    }

    type Error = Box<dyn std::error::Error>;

    impl Host {
        /// Reads what the check changes, on X11 windows only.
        pub fn prepare(window: &eframe::Frame) -> Option<Result<Self, String>> {
            match crate::display::is_x11(window) {
                Ok(false) => None,
                Ok(true) => Some(Self::connect().map_err(|error| format!("{METHOD}: {error}"))),
                Err(error) => Some(Err(error.to_string())),
            }
        }

        fn connect() -> Result<Self, Error> {
            let (connection, screen) = x11rb::connect(None)?;
            let root = connection.setup().roots[screen].root;
            let atom = connection.intern_atom(false, PROPERTY)?.reply()?.atom;
            let previous = connection
                .get_property(false, root, atom, AtomEnum::ANY, 0, u32::MAX / 4)?
                .reply()?;
            Ok(Self {
                previous: (previous.type_ != x11rb::NONE)
                    .then_some((previous.type_, previous.value)),
                connection,
                root,
                atom,
            })
        }

        pub fn apply(&self, profile: &[u8]) -> Result<(), String> {
            self.write(Some((AtomEnum::CARDINAL.into(), profile)))
        }

        pub fn restore(&self) -> Result<(), String> {
            self.write(
                self.previous
                    .as_ref()
                    .map(|(kind, bytes)| (*kind, bytes.as_slice())),
            )
        }

        fn write(&self, value: Option<(u32, &[u8])>) -> Result<(), String> {
            let written: Result<(), Error> = (|| {
                match value {
                    Some((kind, bytes)) => self.connection.change_property8(
                        PropMode::REPLACE,
                        self.root,
                        self.atom,
                        kind,
                        bytes,
                    )?,
                    None => self.connection.delete_property(self.root, self.atom)?,
                }
                .check()?;
                Ok(())
            })();
            written.map_err(|error| format!("{METHOD}: {error}"))
        }
    }
}

#[cfg(not(any(windows, linux)))]
mod host {
    /// Never reported: no check is assigned here.
    pub const METHOD: &str = "";
    pub struct Host;

    impl Host {
        pub fn prepare(_: &eframe::Frame) -> Option<Result<Self, String>> {
            None
        }

        pub fn apply(&self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }

        pub fn restore(&self) -> Result<(), String> {
            Ok(())
        }
    }
}
