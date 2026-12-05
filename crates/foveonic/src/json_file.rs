//! Reads whole JSON files within a size limit and replaces them atomically.

use crate::source::Result;
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

#[cfg(test)]
#[path = "json_file_test.rs"]
mod tests;

/// The file's bytes, or `None` when there is no file. A file over `limit`
/// is `InvalidData`, so callers can tell it from one that cannot be read.
pub fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} exceeds {limit} bytes", path.display()),
        ));
    }
    Ok(Some(bytes))
}

/// Replace the file through a synced temporary file beside it, so a failure
/// keeps the old contents. The parent directory must exist. A new file gets
/// the permissions of an ordinary write and a replaced file keeps its own.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = crate::file_permissions::temporary_beside(path)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    crate::file_permissions::keep_permissions(temporary.path(), path)?;
    temporary.persist(path)?;
    Ok(())
}

/// The file's value, or `None` when there is no file.
pub fn load<T: DeserializeOwned>(path: &Path, limit: u64) -> Result<Option<T>> {
    Ok(match read(path, limit)? {
        Some(bytes) => Some(serde_json::from_slice(&bytes)?),
        None => None,
    })
}

/// Replace the file with `value`, refusing one that `load` would reject.
pub fn save(path: &Path, value: &impl Serialize, limit: u64) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} would exceed {limit} bytes", path.display()).into());
    }
    Ok(replace(path, &bytes)?)
}
