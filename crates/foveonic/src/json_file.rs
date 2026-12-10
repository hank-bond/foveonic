//! Reads whole JSON files within a size limit and replaces them atomically.

use crate::source::Result;
use serde::{de::DeserializeOwned, Serialize};
use std::path::Path;

#[cfg(test)]
#[path = "json_file_test.rs"]
mod tests;

/// Files reach native storage or the page's storage through `platform`.
pub use crate::platform::storage::{read, remove, replace};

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
