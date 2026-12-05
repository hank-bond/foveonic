//! Reads whole JSON files within a size limit and replaces them atomically.

use crate::source::Result;
use serde::{de::DeserializeOwned, Serialize};
use std::{
    io::{self, Read},
    path::Path,
};

#[cfg(test)]
#[path = "json_file_test.rs"]
mod tests;

/// The file's bytes, or `None` when there is no file. A file over `limit`
/// is `InvalidData`, so callers can tell it from one that cannot be read.
pub fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    // A browser keeps these records in page storage under the same path.
    #[cfg(target_arch = "wasm32")]
    let file = match crate::platform::storage::get(&path.to_string_lossy()) {
        Some(bytes) => io::Cursor::new(bytes),
        None => return Ok(None),
    };
    #[cfg(not(target_arch = "wasm32"))]
    let file = match std::fs::File::open(path) {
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
/// keeps the old contents. The parent directory must exist. On Unix only the
/// user can read the file, which is how the temporary file is created.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    return crate::platform::storage::put(&path.to_string_lossy(), bytes);
    #[cfg(not(target_arch = "wasm32"))]
    replace_file(path, bytes)
}

#[cfg(not(target_arch = "wasm32"))]
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("a JSON file needs a parent directory"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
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
