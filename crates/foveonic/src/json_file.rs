//! Reads whole JSON files within a size limit and replaces them atomically.

use crate::source::Result;
use serde::{de::DeserializeOwned, Serialize};
use std::{io, path::Path};

#[cfg(test)]
#[path = "json_file_test.rs"]
mod tests;

/// The file's bytes, or `None` when there is no file. A file over `limit`
/// is `InvalidData`, so callers can tell it from one that cannot be read.
pub fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    crate::platform::storage::read(path, limit)
}

/// Replace the file so that a failure keeps the old contents. The parent
/// directory must exist.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::platform::storage::replace(path, bytes)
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
