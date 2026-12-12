//! Keeps complete local selection metadata and thumbnails beside display previews.

use super::{lru, previews, Cache, Identity, Settings, TEMP_SEQUENCE};
use crate::{
    preview::Preview,
    render, sidecar,
    source::{MetadataSummary, Result},
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, sync::atomic::Ordering};

const THUMBNAIL_SIDE: u32 = 256;
const MAX_SELECTION_BYTES: u64 = 4 * 1024 * 1024;
// Bump when the record, a family's extent, how a family names a recorded
// choice or which choices a camera offers changes.
const FORMAT_VERSION: u32 = 9;
const CHECKSUM_BYTES: usize = size_of::<u32>();

/// The recipe is not kept here: its one owner is the sidecar.
#[derive(Serialize, Deserialize)]
pub struct Selection {
    pub record: crate::source::MetadataSummary,
    pub thumbnail: Option<Preview>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    identity: Identity,
    selection: Selection,
}

impl Cache {
    /// The photo's entry, if its original still has the identity the entry was
    /// written under. The original's metadata is checked; its contents are not read.
    pub fn selection(&self, path: &Path) -> Option<Selection> {
        self.entry(&self.check(path)?)
    }

    /// The entry written under this just-checked identity.
    pub(super) fn entry(&self, identity: &Identity) -> Option<Selection> {
        let settings = self.control.lock().unwrap().settings.clone();
        let selection = read(&self.root, identity, &settings).ok()?;
        super::mark_used(&location(&self.root, identity));
        Some(selection)
    }
}

fn location(root: &Path, identity: &Identity) -> std::path::PathBuf {
    root.join(identity.name()).with_extension("metadata")
}

pub(super) fn read(root: &Path, identity: &Identity, settings: &Settings) -> Result<Selection> {
    if !settings.active() {
        return Err("disk cache is off".into());
    }
    let path = location(root, identity);
    let file = fs::File::open(&path)?;
    use std::io::Read;
    if file.metadata()?.len() > MAX_SELECTION_BYTES {
        return Err("cached selection too large".into());
    }
    let source = String::from_utf8_lossy(&identity.location);
    let mut file = crate::diagnostics::io::ObservedReader::new(
        file,
        "cached-metadata",
        Path::new(source.as_ref()),
    );
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_SELECTION_BYTES + 1)
        .read_to_end(&mut bytes)?;
    file.complete();
    if bytes.len() < CHECKSUM_BYTES {
        return Err("truncated cached selection".into());
    }
    let (checksum, json) = bytes.split_at(CHECKSUM_BYTES);
    if crc32fast::hash(json) != u32::from_le_bytes(checksum.try_into()?) {
        return Err("cached selection checksum mismatch".into());
    }
    let record: Record = serde_json::from_slice(json)?;
    if record.version != FORMAT_VERSION || &record.identity != identity {
        return Err("obsolete cached selection".into());
    }
    if let Some(thumb) = &record.selection.thumbnail {
        if thumb.extent.iter().any(|v| *v == 0 || *v > THUMBNAIL_SIDE)
            || thumb.rgb.len() != thumb.extent[0] as usize * thumb.extent[1] as usize * 3
            || thumb.native_extent.contains(&0)
            || ![0, 90, 180, 270].contains(&thumb.rotation)
        {
            return Err("invalid cached thumbnail".into());
        }
    }
    Ok(record.selection)
}

fn resize(preview: Preview, side: u32) -> Result<Preview> {
    preview.resized(side)
}

/// Read a photo's embedded previews and write its record and display preview.
pub(super) fn prepare(
    root: &Path,
    path: &Path,
    identity: &Identity,
    record: &MetadataSummary,
    settings: &Settings,
    current: &impl Fn() -> bool,
) -> Result<()> {
    let prepared = prepare_assets(path, identity, record)?;
    publish(root, path, prepared, settings, current)
}

pub(super) struct PreparedSelection {
    identity: Identity,
    recipe: Option<render::Settings>,
    preview: Option<previews::PreparedPreview>,
    record: PreparedRecord,
}

/// The embedded images are read by seeking to them, never the whole original.
pub(super) fn prepare_assets(
    path: &Path,
    identity: &Identity,
    record: &MetadataSummary,
) -> Result<PreparedSelection> {
    let recipe = recorded_recipe(path)?;
    let small = crate::preview::read(path).ok();
    crate::priority::checkpoint_or_cancel()?;
    let large = crate::preview::read_full(path)
        .ok()
        .filter(crate::preview::Preview::matches_raw_framing)
        .or_else(|| small.clone());
    crate::priority::checkpoint_or_cancel()?;
    let thumbnail = small
        .or_else(|| large.clone())
        .map(|p| resize(p, THUMBNAIL_SIDE))
        .transpose()?;
    let preview = if let Some(large) = large {
        Some(previews::prepare_embedded(
            path,
            identity.clone(),
            recipe.as_ref(),
            record.family,
            resize(large, previews::MAX_SIDE)?,
        )?)
    } else {
        None
    };
    crate::priority::checkpoint_or_cancel()?;
    let selection = Selection {
        record: record.clone(),
        thumbnail,
    };
    Ok(PreparedSelection {
        identity: identity.clone(),
        recipe,
        preview,
        record: prepare_record(identity, selection)?,
    })
}

pub(super) fn publish(
    root: &Path,
    path: &Path,
    prepared: PreparedSelection,
    settings: &Settings,
    current: &impl Fn() -> bool,
) -> Result<()> {
    let PreparedSelection {
        identity,
        recipe,
        preview,
        record,
    } = prepared;
    if !current() {
        return Ok(());
    }
    let snapshot_current = || {
        current()
            && Identity::read(path).is_ok_and(|now| now == identity)
            && recorded_recipe(path).is_ok_and(|now| now == recipe)
    };
    if !snapshot_current() {
        return Err("source or saved recipe changed during cache preparation".into());
    }
    if let Some(preview) = preview {
        previews::publish(root, preview, settings, current)?;
    }
    publish_record(root, &identity, record, settings, &snapshot_current)
}

/// The recipe an embedded preview is keyed by. A malformed recipe leaves the
/// photo uncached, so readers of the sidecar report it.
pub(super) fn recorded_recipe(path: &Path) -> Result<Option<render::Settings>> {
    match sidecar::load(path)? {
        sidecar::Saved::Malformed(error) => Err(error),
        saved => Ok(saved.settings()),
    }
}

struct PreparedRecord {
    json: Vec<u8>,
    checksum: u32,
}

fn prepare_record(identity: &Identity, selection: Selection) -> Result<PreparedRecord> {
    let record = Record {
        version: FORMAT_VERSION,
        identity: identity.clone(),
        selection,
    };
    let json = serde_json::to_vec(&record)?;
    Ok(PreparedRecord {
        checksum: crc32fast::hash(&json),
        json,
    })
}

fn publish_record(
    root: &Path,
    identity: &Identity,
    record: PreparedRecord,
    settings: &Settings,
    current: &impl Fn() -> bool,
) -> Result<()> {
    let PreparedRecord { json, checksum } = record;
    let bytes = json.len() as u64 + CHECKSUM_BYTES as u64;
    if bytes > MAX_SELECTION_BYTES || !current() {
        return Err("cached selection exceeds limit or was superseded".into());
    }
    let destination = location(root, identity);
    if !lru::reserve(root, &destination, bytes, settings.max_bytes)? {
        return Err("cached selection admission skipped".into());
    }
    fs::create_dir_all(root)?;
    let temporary = root.join(format!(
        "{}.{}.writing",
        std::process::id(),
        TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&checksum.to_le_bytes())?;
        file.write_all(&json)?;
        drop(file);
        crate::priority::checkpoint_or_cancel()?;
        if !current() {
            return Err("cached selection was superseded during publication".into());
        }
        fs::rename(&temporary, destination)?;
        Ok(())
    })();
    let _ = fs::remove_file(temporary);
    result
}
