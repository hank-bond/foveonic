//! Assigns the window's monitor a profile through the host, as a person would in the system's color settings, and puts the host's state back afterwards, also after a run that was killed.

use std::path::PathBuf;

pub(super) use host::METHOD;

/// What the host had before a check changed it, kept from before the first
/// change until the host is put back, so the next run puts back what a killed
/// run left.
fn record_path() -> PathBuf {
    super::display_profile::record_file("display-check-monitor-profile.json")
}

/// A profile the host reports for the window's monitor until it is removed or
/// dropped. Dropping it also restores the host when a step fails or a failed
/// check unwinds.
pub(super) struct Assignment {
    host: host::Host,
    removed: bool,
}

impl Assignment {
    /// `None` where the host takes no monitor profile from the check: macOS,
    /// the browser and Wayland.
    pub(super) fn assign(window: &eframe::Frame, profile: &[u8]) -> Option<Result<Self, String>> {
        Some(host::Host::prepare(window)?.and_then(|host| {
            let record = serde_json::to_vec(&host.record()).map_err(|error| error.to_string())?;
            super::display_profile::write_file(&record_path(), &record)?;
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
        restore(&self.host)
    }
}

impl Drop for Assignment {
    fn drop(&mut self) {
        if !self.removed {
            let _ = restore(&self.host);
        }
    }
}

/// Puts the host back and forgets the record. A failed restore keeps the
/// record for the next run.
fn restore(host: &host::Host) -> Result<(), String> {
    host.restore()?;
    let _ = std::fs::remove_file(record_path());
    Ok(())
}

/// Puts back what a run that was killed during its check left, as the record
/// it kept says. Whether there was anything to put back.
#[allow(clippy::disallowed_methods)]
pub(super) fn recover() -> Result<bool, String> {
    let Ok(record) = std::fs::read(record_path()) else {
        return Ok(false);
    };
    let record = serde_json::from_slice(&record)
        .map_err(|error| format!("{}: {error}", record_path().display()))?;
    restore(&host::Host::from_record(record)?)?;
    Ok(true)
}

/// Whether a record of an unrestored change remains.
pub(super) fn pending() -> bool {
    record_path().exists()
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

    /// How the host is told, for the check's report.
    pub const METHOD: &str = "WCS per-user default";

    /// Unique to the display check, so it never replaces a person's profile.
    const FILE_NAME: &str = "foveonic-display-check-adobe-rgb.icc";

    #[derive(serde::Serialize, serde::Deserialize)]
    pub struct Record {
        key: Vec<u16>,
        per_user: bool,
    }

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
                let device =
                    win32::gdi_device(monitor).ok_or("the window's monitor is unavailable")?;
                let key = win32::device_key(&device)?;
                Self::new(key, win32::uses_per_user_profiles(&key)?)
            })())
        }

        fn new(key: [u16; 128], per_user: bool) -> Result<Self, String> {
            Ok(Self {
                key,
                file: win32::color_directory()?.join(FILE_NAME),
                per_user,
            })
        }

        pub fn record(&self) -> Record {
            Record {
                key: self.key.to_vec(),
                per_user: self.per_user,
            }
        }

        pub fn from_record(record: Record) -> Result<Self, String> {
            let key = record
                .key
                .try_into()
                .map_err(|_| "the record's monitor key is malformed".to_string())?;
            Self::new(key, record.per_user)
        }

        #[allow(clippy::disallowed_methods)]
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

/// The `_ICC_PROFILE` root-window property, which X11 color tools set. Wayland
/// windows get none: the compositor converts them to its output's profile.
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

    /// The property's type and bytes before the check, if it was set.
    #[derive(serde::Serialize, serde::Deserialize)]
    pub struct Record {
        previous: Option<(u32, Vec<u8>)>,
    }

    pub struct Host {
        connection: RustConnection,
        root: u32,
        atom: u32,
        previous: Option<(u32, Vec<u8>)>,
    }

    type Error = Box<dyn std::error::Error>;

    impl Host {
        /// Reads what the check changes. Nothing changes yet.
        pub fn prepare(window: &eframe::Frame) -> Option<Result<Self, String>> {
            match crate::display::is_x11(window) {
                Ok(true) => Some(Self::connect(None).and_then(Self::keeping_current)),
                Ok(false) => None,
                Err(error) => Some(Err(error.to_string())),
            }
        }

        fn connect(previous: Option<(u32, Vec<u8>)>) -> Result<Self, String> {
            let connected: Result<Self, Error> = (|| {
                let (connection, screen) = x11rb::connect(None)?;
                let root = connection.setup().roots[screen].root;
                let atom = connection.intern_atom(false, PROPERTY)?.reply()?.atom;
                Ok(Self {
                    connection,
                    root,
                    atom,
                    previous,
                })
            })();
            connected.map_err(|error| format!("{METHOD}: {error}"))
        }

        /// Keeps the property's current value as the one to put back.
        fn keeping_current(mut self) -> Result<Self, String> {
            let found: Result<_, Error> = (|| {
                Ok(self
                    .connection
                    .get_property(false, self.root, self.atom, AtomEnum::ANY, 0, u32::MAX / 4)?
                    .reply()?)
            })();
            let found = found.map_err(|error| format!("{METHOD}: {error}"))?;
            self.previous = (found.type_ != x11rb::NONE).then_some((found.type_, found.value));
            Ok(self)
        }

        pub fn record(&self) -> Record {
            Record {
                previous: self.previous.clone(),
            }
        }

        pub fn from_record(record: Record) -> Result<Self, String> {
            Self::connect(record.previous)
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
            let Self {
                connection,
                root,
                atom,
                ..
            } = self;
            let written: Result<(), Error> = (|| {
                match value {
                    Some((kind, bytes)) => {
                        connection.change_property8(PropMode::REPLACE, *root, *atom, kind, bytes)?
                    }
                    None => connection.delete_property(*root, *atom)?,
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
    #[derive(serde::Serialize, serde::Deserialize)]
    pub struct Record;

    pub const METHOD: &str = "";

    pub struct Host;

    impl Host {
        pub fn prepare(_: &eframe::Frame) -> Option<Result<Self, String>> {
            None
        }

        pub fn record(&self) -> Record {
            Record
        }

        pub fn from_record(_: Record) -> Result<Self, String> {
            Ok(Self)
        }

        pub fn apply(&self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }

        pub fn restore(&self) -> Result<(), String> {
            Ok(())
        }
    }
}
