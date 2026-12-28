//! Plans each photo’s files together and publishes completed outputs under the batch conflict policy.

use crate::{output::Format, platform, source::Result};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
};

/// Determines whether a completed file replaces an existing destination or keeps both versions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ConflictPolicy {
    #[default]
    Overwrite,
    Rename,
}

/// Render beside the destination and publish only a complete, synced output.
/// Overwrite replaces atomically and keeps the replaced file's permissions.
/// Rename refuses a collision at publication. In a browser the output is
/// written straight to its download, which arrives whole.
pub(crate) fn write_output(
    destination: &Path,
    conflict: ConflictPolicy,
    write: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let mut phase = "create-temporary-directory";
    let mut temporary_path = None;
    let result = (|| {
        let staged = crate::platform::files::stage(destination)?;
        temporary_path = Some(staged.path().to_owned());
        phase = "encode-output";
        write(staged.path())?;
        phase = "sync-output";
        staged.sync()?;
        phase = "keep-permissions";
        staged.keep_permissions(destination)?;
        phase = "publish-output";
        staged.publish(destination, conflict == ConflictPolicy::Overwrite)?;
        Ok(())
    })();
    result.map_err(|error| {
        crate::support::reported_error(
            "output.publish",
            error,
            crate::support::OperationContext {
                component: Some("output".into()),
                phase: Some(phase.into()),
                destination: Some(destination.to_string_lossy().into_owned()),
                settings: Some(serde_json::json!({"conflict":conflict,"temporary":temporary_path.as_ref().map(|path|path.to_string_lossy()),"cleanup":"temporary-directory drop attempts cleanup"})),
                ..Default::default()
            },
        )
    })
}

/// Source files and successful plans occupy the same namespace. Overwrite
/// can reuse a previous batch's destination, never a name in this one.
pub(crate) struct Reservations {
    taken: HashSet<String>,
    folders: HashMap<PathBuf, PathBuf>,
}

/// An import copies these together before rendering from the local original.
#[non_exhaustive]
pub struct CopyPaths {
    pub original: PathBuf,
    pub sidecar: PathBuf,
}

pub(crate) struct PhotoFiles {
    pub copy: Option<CopyPaths>,
    pub output: Option<(PathBuf, Format)>,
}

impl PhotoFiles {
    fn paths(&self) -> impl Iterator<Item = &Path> {
        self.copy
            .iter()
            .flat_map(|copy| [copy.original.as_path(), copy.sidecar.as_path()])
            .chain(self.output.iter().map(|(path, _)| path.as_path()))
    }
}

/// A planned copy can create directories, including the versioned
/// sidecar folder. Resolve links in the existing part of its path.
fn resolve_folder(folder: &Path) -> io::Result<PathBuf> {
    let mut parent = folder;
    loop {
        let directory = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        match platform::files::canonicalize(directory) {
            Ok(root) => return Ok(root.join(folder.strip_prefix(parent).unwrap())),
            Err(error) if parent.file_name().is_none() || directory.is_symlink() => {
                return Err(error)
            }
            Err(_) => parent = parent.parent().unwrap(),
        }
    }
}

impl Reservations {
    /// Include unpicked sources too. Resolve linked folders once per batch,
    /// off the UI thread, even for a card containing thousands of photos.
    pub fn new(sources: impl IntoIterator<Item = impl AsRef<Path>>) -> Result<Self> {
        let mut batch = Self {
            taken: HashSet::new(),
            folders: HashMap::new(),
        };
        for source in sources {
            let source = source.as_ref();
            crate::priority::checkpoint();
            for path in [source, &crate::sidecar::path(source)] {
                let key = batch.key(path)?;
                batch.taken.insert(key);
                // An input can be a file link. Protect both the link and its target.
                if let Ok(target) = platform::files::canonicalize(path) {
                    batch.taken.insert(target.to_string_lossy().to_lowercase());
                }
            }
        }
        Ok(batch)
    }

    fn key(&mut self, path: &Path) -> Result<String> {
        // Publication replaces a directory entry. Resolve the containing
        // directory even when the destination file does not exist yet.
        let folder = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let directory = if let Some(known) = self.folders.get(folder) {
            known
        } else {
            let resolved = resolve_folder(folder)?;
            self.folders.entry(folder.to_owned()).or_insert(resolved)
        };
        Ok(directory
            .join(path.file_name().ok_or("path has no filename")?)
            .to_string_lossy()
            .to_lowercase())
    }

    /// A caller-specified filename cannot be suffixed. The CLI requires a
    /// single input for this destination.
    pub(crate) fn exact(&mut self, path: &Path) -> Result<()> {
        let key = self.key(path)?;
        if self.taken.contains(&key) {
            return Err(format!("output would replace a source: {}", path.display()).into());
        }
        Ok(())
    }

    /// Choose a common suffix and reserve the checked paths only if
    /// preparation succeeds. No filesystem changes happen during planning.
    pub fn plan<T>(
        &mut self,
        source: &Path,
        directory: &Path,
        format: Option<Format>,
        originals: Option<&Path>,
        conflict: ConflictPolicy,
        prepare: impl FnOnce(PhotoFiles) -> Result<T>,
    ) -> Result<T> {
        let stem = source.file_stem().ok_or("source has no filename")?;
        for suffix in 0..u32::MAX {
            let mut name = stem.to_os_string();
            if suffix != 0 {
                name.push(format!("-{suffix}"));
            }
            if let Some(extension) = source.extension() {
                name.push(".");
                name.push(extension);
            }
            let copy = originals.map(|folder| {
                let original = folder.join(&name);
                CopyPaths {
                    sidecar: crate::sidecar::path(&original),
                    original,
                }
            });
            let output = format.map(|format| {
                (
                    directory.join(&name).with_extension(format.extension()),
                    format,
                )
            });
            let files = PhotoFiles { copy, output };
            let keys = files
                .paths()
                .map(|path| self.key(path))
                .collect::<Result<Vec<_>>>()?;
            if keys.iter().any(|key| self.taken.contains(key))
                || (conflict == ConflictPolicy::Rename && files.paths().any(Path::exists))
            {
                continue;
            }
            let prepared = prepare(files)?;
            self.taken.extend(keys);
            return Ok(prepared);
        }
        Err("no free output filename".into())
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
