//! Keeps bounded editing recipes in a visible source-folder subdirectory with atomic replacement.

mod unique;
mod v1;
mod v2;
use unique::UniqueValue;

use crate::{
    platform::storage,
    render::Recipe,
    source::{MetadataSummary, Result},
};
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
use std::path::{Path, PathBuf};
pub use v1::convert_entries as convert_v1_entries;
pub use v2::convert_entries as convert_v2_entries;

#[cfg(test)]
#[path = "sidecar_test.rs"]
mod tests;

const FORMAT: &str = "foveonic-editing";
pub const VERSION: u32 = 3;
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Serialize, Deserialize)]
struct Sidecar {
    format: String,
    version: u32,
    recipe: Recipe,
}

#[derive(Debug)]
struct SidecarError {
    path: PathBuf,
    source: Box<dyn std::error::Error + Send + Sync>,
}
impl std::fmt::Display for SidecarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.source)
    }
}
impl std::error::Error for SidecarError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// Keep the complete filename and its non-UTF-8 bytes inside a visible folder.
pub fn path(input: &Path) -> PathBuf {
    versioned_path(input, VERSION)
}

fn versioned_path(input: &Path, version: u32) -> PathBuf {
    let mut name = input.file_name().unwrap_or_default().to_os_string();
    name.push(".json");
    input
        .parent()
        .unwrap_or(Path::new(""))
        .join("foveonic")
        .join(format!("v{version}"))
        .join(name)
}

/// Validate unresolved camera choices too: empty WB/mode means recorded X3F defaults.
pub fn encode(recipe: &Recipe) -> Result<Vec<u8>> {
    recipe.validate_values()?;
    let mut bytes = serde_json::to_vec_pretty(&Sidecar {
        format: FORMAT.into(),
        version: VERSION,
        recipe: recipe.clone(),
    })?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_BYTES {
        return Err("editing sidecar exceeds 64 KiB".into());
    }
    Ok(bytes)
}

pub fn decode(bytes: &[u8]) -> Result<Recipe> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("editing sidecar exceeds 64 KiB".into());
    }
    // A newer version may store settings differently. Do not interpret it
    // using today's schema and then overwrite edits we cannot understand.
    let header: serde_json::Value = serde_json::from_slice(bytes)?;
    if header.get("format").and_then(|v| v.as_str()) != Some(FORMAT) {
        return Err("not a Foveonic editing recipe".into());
    }
    if header.get("version").and_then(|v| v.as_u64()) != Some(u64::from(VERSION)) {
        return Err("unsupported editing sidecar version".into());
    }
    // Parsing through Value loses duplicate fields. Read the original bytes
    // again so duplicated settings cannot slip through validation.
    let sidecar: Sidecar = serde_json::from_slice(bytes)?;
    sidecar.recipe.validate_values()?;
    if crate::diagnostics::enabled() {
        schema_diagnostics(&header, &sidecar);
    }
    Ok(sidecar.recipe)
}

/// Field differences are diagnostic metadata only. Ordinary loads need no model
/// projection or field inventory, and the shared Serde models supply all defaults.
/// The projection reports fields not retained on save, including empty optional labels.
fn schema_diagnostics(input: &serde_json::Value, sidecar: &Sidecar) {
    let Ok(model) = serde_json::to_value(sidecar) else {
        return;
    };
    let mut defaulted = Vec::new();
    let mut ignored = Vec::new();
    schema_fields(input, &model, "", &mut defaulted, &mut ignored);
    if !defaulted.is_empty() || !ignored.is_empty() {
        crate::diagnostics::event(
            crate::diagnostics::Category::Cpu,
            "sidecar.schema",
            |fields| {
                fields
                    .str("defaulted", &serde_json::json!(defaulted).to_string())
                    .str("not_retained", &serde_json::json!(ignored).to_string());
            },
        );
    }
}

fn schema_fields(
    input: &serde_json::Value,
    model: &serde_json::Value,
    path: &str,
    defaulted: &mut Vec<String>,
    ignored: &mut Vec<String>,
) {
    match (input, model) {
        (serde_json::Value::Object(input), serde_json::Value::Object(model)) => {
            let field_path =
                |name: &str| format!("{path}/{}", name.replace('~', "~0").replace('/', "~1"));
            for (name, value) in model {
                if let Some(supplied) = input.get(name) {
                    schema_fields(supplied, value, &field_path(name), defaulted, ignored);
                } else {
                    defaulted.push(field_path(name));
                }
            }
            for name in input.keys().filter(|name| !model.contains_key(*name)) {
                ignored.push(field_path(name));
            }
        }
        (serde_json::Value::Array(input), serde_json::Value::Array(model)) => {
            for (index, (supplied, value)) in input.iter().zip(model).enumerate() {
                schema_fields(
                    supplied,
                    value,
                    &format!("{path}/{index}"),
                    defaulted,
                    ignored,
                );
            }
        }
        _ => {}
    }
}

/// A photo's saved recipe as read from disk.
#[derive(Debug)]
pub enum Saved {
    Missing,
    Recipe(Box<Recipe>),
    /// Malformed or from a newer version. The photo opens with defaults and
    /// the next save replaces it (owner, before 1.0).
    Malformed(Box<dyn std::error::Error + Send + Sync>),
}
impl Saved {
    /// The saved recipe. `None` means the photo starts from defaults.
    pub fn recipe(self) -> Option<Recipe> {
        match self {
            Self::Recipe(recipe) => Some(*recipe),
            Self::Missing | Self::Malformed(_) => None,
        }
    }
}

/// Read a photo's recipe. Failing to read the file is an error, and `save`
/// will not replace a recipe it could not read.
pub fn load(input: &Path) -> Result<Saved> {
    load_with_summary(input, || crate::render::read_summary(input))
}

/// Ask for the camera only when an earlier edit actually needs conversion.
/// Callers may supply a borrowed summary or load one through the disk cache.
pub fn load_with_summary<R: Borrow<MetadataSummary>>(
    input: &Path,
    summary: impl FnOnce() -> Result<R>,
) -> Result<Saved> {
    match load_at(&path(input), decode)? {
        Saved::Missing => earlier(input, summary),
        current => Ok(current),
    }
}

enum Earlier {
    V1,
    V2,
}

impl Earlier {
    fn find(input: &Path) -> Result<Option<(Self, PathBuf)>> {
        let previous = versioned_path(input, 2);
        if storage::exists(&previous)? {
            return Ok(Some((Self::V2, previous)));
        }
        let original = v1::path(input);
        Ok(storage::exists(&original)?.then_some((Self::V1, original)))
    }

    fn convert(&self, bytes: &[u8], record: Option<&MetadataSummary>) -> Result<Recipe> {
        let old = match self {
            Self::V1 => v1::convert(bytes, record)?,
            Self::V2 => v2::read(bytes)?,
        };
        // A scan only validates the saved fields. Opening resolves the camera.
        let family = record.map(|r| r.family);
        let recipe: Recipe = serde_json::from_value(v2::convert(old, family)?)?;
        recipe.validate_values()?;
        Ok(recipe)
    }
}

fn earlier<R: Borrow<MetadataSummary>>(
    input: &Path,
    summary: impl FnOnce() -> Result<R>,
) -> Result<Saved> {
    let Some((version, path)) = Earlier::find(input)? else {
        return Ok(Saved::Missing);
    };
    // A source read failure is not a malformed recipe.
    let record = summary()?;
    load_at(&path, |bytes| version.convert(bytes, Some(record.borrow())))
}

fn load_at(destination: &Path, read: impl FnOnce(&[u8]) -> Result<Recipe>) -> Result<Saved> {
    let unreadable = |error: std::io::Error| -> Box<dyn std::error::Error + Send + Sync> {
        Box::new(SidecarError {
            path: destination.into(),
            source: Box::new(error),
        })
    };
    let malformed = |source| {
        Saved::Malformed(Box::new(SidecarError {
            path: destination.into(),
            source,
        }))
    };
    Ok(match crate::json_file::read(destination, MAX_BYTES) {
        Ok(None) => Saved::Missing,
        Ok(Some(bytes)) => match read(&bytes) {
            Ok(recipe) => Saved::Recipe(Box::new(recipe)),
            Err(error) => malformed(error),
        },
        // An oversized recipe is malformed, so `save` may replace it.
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => malformed(error.into()),
        Err(error) => return Err(unreadable(error)),
    })
}

/// Replace the photo's recipe, including a malformed one. A recipe file that
/// cannot be read is kept. Replacement is atomic and keeps the old recipe on
/// failure. The original X3F is never opened for writing.
pub fn save(input: &Path, recipe: &Recipe) -> Result<()> {
    let bytes = encode(recipe)?;
    let destination = path(input);
    // A new file would also hide an unreadable earlier recipe.
    load(input)?;
    create_folders(&destination)?;
    Ok(storage::replace(&destination, &bytes)?)
}

/// Offer only readable earlier files, without opening any photographs during a folder scan.
pub fn has_earlier(input: &Path) -> bool {
    if !matches!(storage::exists(&path(input)), Ok(false)) {
        return false;
    }
    let Ok(Some((version, path))) = Earlier::find(input) else {
        return false;
    };
    matches!(storage::read(&path, MAX_BYTES), Ok(Some(bytes)) if version.convert(&bytes,None).is_ok())
}

/// Save an earlier edit only if the current file is still absent. Returns
/// false when there is nothing to upgrade or another writer got there first.
pub fn upgrade(input: &Path) -> Result<bool> {
    let destination = path(input);
    if storage::exists(&destination)? {
        return Ok(false);
    }
    let recipe = match earlier(input, || crate::render::read_summary(input))? {
        Saved::Missing => return Ok(false),
        Saved::Malformed(error) => return Err(error),
        Saved::Recipe(recipe) => recipe,
    };
    let bytes = encode(&recipe)?;
    create_folders(&destination)?;
    match storage::create(&destination, &bytes) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn create_folders(destination: &Path) -> Result<()> {
    let version = destination.parent().unwrap();
    // Create only the two directories we own. A missing source folder remains an error.
    for folder in [version.parent().unwrap(), version] {
        match crate::platform::files::create_dir(folder) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
