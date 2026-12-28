//! Copies originals and stores destination import and hidden decisions.

use crate::{files::ConflictPolicy, source::Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, FileTimes},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const HISTORY_VERSION: u32 = 1;
// Bound accidental or malformed history reads without limiting ordinary card imports.
const MAX_HISTORY_BYTES: u64 = 32 * 1024 * 1024;
const COPY_CHUNK_BYTES: usize = 1024 * 1024;

/// A deliberate inexpensive heuristic. Camera clocks can repeat. No source hash is read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    filename: Vec<u8>,
    modified_seconds: u64,
    modified_nanos: u32,
    length: u64,
}
impl Identity {
    pub fn read(path: &Path) -> Result<Self> {
        let metadata = crate::platform::files::metadata(path)?;
        if !metadata.is_file {
            return Err("import source is not a regular file".into());
        }
        let modified = metadata
            .modified
            .ok_or(crate::source::NO_MODIFICATION_TIME)?;
        Ok(Self {
            filename: path
                .file_name()
                .ok_or("source has no filename")?
                .as_encoded_bytes()
                .to_vec(),
            modified_seconds: modified.as_secs(),
            modified_nanos: modified.subsec_nanos(),
            length: metadata.length,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Disposition {
    Hidden,
    Imported { original: PathBuf },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub identity: Identity,
    pub source: String,
    pub disposition: Disposition,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    version: u32,
    records: Vec<Record>,
}
impl Default for History {
    fn default() -> Self {
        Self {
            version: HISTORY_VERSION,
            records: Vec::new(),
        }
    }
}
impl History {
    pub fn path(destination: &Path) -> PathBuf {
        destination.join("foveonic").join("import-history.json")
    }
    pub fn load(destination: &Path) -> Result<Self> {
        let Some(history) =
            crate::json_file::load::<Self>(&Self::path(destination), MAX_HISTORY_BYTES)?
        else {
            return Ok(Self::default());
        };
        if history.version != HISTORY_VERSION {
            return Err("unsupported import history version".into());
        }
        Ok(history)
    }
    /// Only one current decision is retained per identity. This is not an audit log.
    pub fn set(&mut self, record: Record) {
        // Replacing an original retires the previous source's claim to that path.
        self.records.retain(|old| {
            old.identity != record.identity
                && !matches!((&old.disposition, &record.disposition),
                    (Disposition::Imported { original: old }, Disposition::Imported { original: new }) if old == new)
        });
        self.records.push(record);
    }
    pub fn forget(&mut self, identity: &Identity) {
        self.records.retain(|record| &record.identity != identity);
    }
    pub fn disposition(&self, destination: &Path, identity: &Identity) -> Option<&Disposition> {
        self.records
            .iter()
            .find(|record| &record.identity == identity)
            .and_then(|record| match &record.disposition {
                Disposition::Hidden => Some(&record.disposition),
                Disposition::Imported { original }
                    if original.is_relative()
                        && original
                            .components()
                            .all(|part| matches!(part, std::path::Component::Normal(_)))
                        && destination.join(original).is_file() =>
                {
                    Some(&record.disposition)
                }
                _ => None,
            })
    }
    pub fn save(&self, destination: &Path) -> Result<()> {
        let path = Self::path(destination);
        let mut phase = "create-history-directory";
        let result = (|| {
            fs::create_dir_all(path.parent().unwrap())?;
            phase = "write-history";
            crate::json_file::save(&path, self, MAX_HISTORY_BYTES)
        })();
        result.map_err(|error| {
            crate::support::reported_error(
                "import.history",
                error,
                crate::support::OperationContext {
                    component: Some("import".into()),
                    phase: Some(phase.into()),
                    destination: Some(path.to_string_lossy().into_owned()),
                    ..Default::default()
                },
            )
        })
    }
}

/// A rendered import keeps the originals under the destination's x3f folder.
pub fn originals_folder(destination: &Path, render: bool) -> PathBuf {
    if render {
        destination.join("x3f")
    } else {
        destination.to_owned()
    }
}

impl crate::files::CopyPaths {
    /// Publish the frozen edits beside the completed local copy.
    #[allow(clippy::disallowed_methods)] // Import copies are native only.
    pub fn write_sidecar(
        &self,
        recipe: &crate::render::Recipe,
        conflict: ConflictPolicy,
    ) -> Result<()> {
        let bytes = crate::sidecar::encode(recipe)?;
        fs::create_dir_all(self.sidecar.parent().ok_or("sidecar has no parent")?)?;
        crate::files::write_output(&self.sidecar, conflict, |temporary| {
            fs::write(temporary, bytes)?;
            Ok(())
        })
    }
}

/// Copy with the selected conflict policy, publishing only a completed file.
/// The original's modification time is preserved. Creation time is platform-specific.
/// A replaced copy keeps its permissions.
// Import copies are unavailable in the browser build.
#[allow(clippy::disallowed_methods)]
pub fn copy_original(
    source: &Path,
    destination: &Path,
    expected: &Identity,
    conflict: ConflictPolicy,
) -> Result<()> {
    let mut phase = "check-source";
    let mut temporary_path = None;
    let result = (|| {
        if &Identity::read(source)? != expected {
            return Err("source changed since import was submitted".into());
        }
        phase = "open-source";
        let mut input = File::open(source)?;
        let metadata = input.metadata()?;
        phase = "create-temporary-file";
        let mut temporary = crate::file_permissions::temporary_beside(destination)?;
        temporary_path = Some(temporary.path().to_owned());
        phase = "copy-original";
        let mut chunk = vec![0; COPY_CHUNK_BYTES];
        let mut length = 0;
        loop {
            crate::priority::checkpoint();
            let read = input.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            temporary.write_all(&chunk[..read])?;
            length += read as u64;
        }
        phase = "verify-source-unchanged";
        if length != expected.length
            || &Identity::read(source)? != expected
            || fs::metadata(source)?.modified()? != metadata.modified()?
        {
            return Err("source changed while importing".into());
        }
        phase = "preserve-modification-time";
        temporary
            .as_file()
            .set_times(FileTimes::new().set_modified(metadata.modified()?))?;
        phase = "sync-original";
        temporary.as_file().sync_all()?;
        phase = "keep-permissions";
        crate::file_permissions::keep_permissions(temporary.path(), destination)?;
        phase = "publish-original";
        match conflict {
            ConflictPolicy::Overwrite => temporary.persist(destination)?,
            ConflictPolicy::Rename => temporary.persist_noclobber(destination)?,
        };
        Ok(())
    })();
    result.map_err(|error| {
        crate::support::reported_error(
            "import.copy_original",
            error,
            crate::support::OperationContext {
                component: Some("import".into()),
                phase: Some(phase.into()),
                source: Some(source.to_string_lossy().into_owned()),
                destination: Some(destination.to_string_lossy().into_owned()),
                settings: Some(serde_json::json!({"conflict":conflict,"expected_identity":expected,"temporary":temporary_path.as_ref().map(|path|path.to_string_lossy()),"cleanup":"temporary-file drop attempts cleanup"})),
                ..Default::default()
            },
        )
    })
}

#[cfg(test)]
#[path = "importing_test.rs"]
mod tests;
