//! Gives files published by renaming a temporary file the permissions an ordinary write would give.

use std::{io, path::Path};

/// Requested for a new file so the process umask decides its permissions, as for any ordinary write.
#[cfg(any(macos, linux))]
const ORDINARY_FILE_MODE: u32 = 0o666;

/// A temporary file beside `destination` with the permissions of an ordinary new file.
pub fn temporary_beside(destination: &Path) -> io::Result<tempfile::NamedTempFile> {
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("destination has no parent directory"))?;
    #[cfg(any(macos, linux))]
    return tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(
            ORDINARY_FILE_MODE,
        ))
        .tempfile_in(parent);
    #[cfg(not(any(macos, linux)))]
    tempfile::NamedTempFile::new_in(parent)
}

/// Give `temporary` the permissions of the file it is about to replace, as editors do.
#[cfg(any(macos, linux))]
pub fn keep_permissions(temporary: &Path, destination: &Path) -> io::Result<()> {
    match std::fs::metadata(destination) {
        Ok(existing) => std::fs::set_permissions(temporary, existing.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Windows has no mode bits to keep.
#[cfg(not(any(macos, linux)))]
pub fn keep_permissions(_temporary: &Path, _destination: &Path) -> io::Result<()> {
    Ok(())
}
