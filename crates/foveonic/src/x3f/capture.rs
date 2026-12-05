//! Seeks directly to X3F capture properties, and to calibration when the whole metadata is wanted, without reading sensor samples.

use super::{
    bytes::Bytes, read_properties, BASE_HEADER_BYTES, DIRECTORY_ENTRY_BYTES,
    DIRECTORY_HEADER_BYTES, MAXIMUM_DIRECTORY_ENTRIES, MAXIMUM_FILE_BYTES, MAXIMUM_PROPERTY_BYTES,
    MINIMUM_FILE_BYTES, SECTION_VERSION, SUPPORTED_FILE_VERSIONS,
};
use crate::input_error::damaged;
use crate::source::{Metadata, Result};
use std::{
    collections::BTreeMap,
    io::{Read, Seek, SeekFrom},
};

pub(crate) fn read(reader: &mut (impl Read + Seek)) -> Result<BTreeMap<String, String>> {
    Ok(read_impl(reader, false)?.properties)
}

/// The properties with those of the embedded preview, as `read_metadata` records them.
#[cfg(test)]
pub(crate) fn read_with_embedded(
    reader: &mut (impl Read + Seek),
) -> Result<BTreeMap<String, String>> {
    Ok(read_impl(reader, true)?.properties)
}

/// A file's metadata, calibration included, without reading its sensor
/// samples. Their format and geometry are left to a full decode to check.
pub(crate) fn read_metadata(reader: &mut (impl Read + Seek)) -> Result<Metadata> {
    let capture = read_impl(reader, true)?;
    let mut stored = None;
    for (start, _) in capture.images {
        reader.seek(SeekFrom::Start(start))?;
        let mut header = [0; 28];
        reader.read_exact(&mut header)?;
        let image = Bytes(&header);
        if image.range(0, 4)? != b"SECi" {
            return Err(damaged("invalid image section signature"));
        }
        if super::SENSOR_IMAGE_TYPES.contains(&image.u32(8)?)
            && stored
                .replace([image.offset(16)?, image.offset(20)?])
                .is_some()
        {
            return Err(damaged("duplicate X3F input section"));
        }
    }
    let [width, height] = stored.ok_or_else(|| damaged("missing X3F sensor image"))?;
    let (start, size) = capture
        .camera
        .ok_or_else(|| damaged("missing X3F camera metadata"))?;
    reader.seek(SeekFrom::Start(start))?;
    let mut section = vec![0; size];
    reader.read_exact(&mut section)?;
    // A summary is small work that browsing waits on. Decoding without the
    // caller's priority keeps an interrupted background pass from failing it.
    let (_, matrices, lists) =
        crate::priority::with_context(None, || super::camf::read(&section, &mut Vec::new()))?;
    Metadata::new(crate::source::MetadataParts {
        stored: [width, height],
        rotation: super::rotation(&capture.header)?,
        declared: super::recorded_extent(&capture.header)?,
        properties: capture.properties,
        calibration: crate::source::Calibration {
            processing_version: super::processing_version(&capture.header)?,
            matrices,
            lists,
        },
    })
}

struct Capture {
    properties: BTreeMap<String, String>,
    header: [u8; 52],
    /// Each image section's start and size.
    images: Vec<(u64, usize)>,
    camera: Option<(u64, usize)>,
}

fn read_impl(reader: &mut (impl Read + Seek), include_embedded: bool) -> Result<Capture> {
    let length = reader.seek(SeekFrom::End(0))?;
    if length < MINIMUM_FILE_BYTES {
        return Err(damaged("truncated X3F header"));
    }
    if length > MAXIMUM_FILE_BYTES {
        return Err("unsupported X3F file size".into());
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut header = [0; 52];
    reader.read_exact(&mut header[..BASE_HEADER_BYTES])?;
    let bytes = Bytes(&header);
    if bytes.range(0, 4)? != b"FOVb" {
        return Err(damaged("invalid X3F signature"));
    }
    if !SUPPORTED_FILE_VERSIONS.contains(&bytes.u32(4)?) {
        return Err("unsupported X3F header".into());
    }
    let file_version = bytes.u32(4)?;
    if file_version >= 0x40000 {
        reader.read_exact(&mut header[BASE_HEADER_BYTES..])?;
    }
    let image_header = header;
    super::processing_version(&header)?;
    reader.seek(SeekFrom::End(-4))?;
    let mut pointer = [0; 4];
    reader.read_exact(&mut pointer)?;
    let directory = u64::from(Bytes(&pointer).u32(0)?);
    if directory < BASE_HEADER_BYTES as u64
        || directory + DIRECTORY_HEADER_BYTES as u64 > length - 4
    {
        return Err(damaged("X3F directory outside file"));
    }
    reader.seek(SeekFrom::Start(directory))?;
    let mut header = [0; DIRECTORY_HEADER_BYTES];
    reader.read_exact(&mut header)?;
    let index = Bytes(&header);
    if index.range(0, 4)? != b"SECd" {
        return Err(damaged("invalid X3F directory signature"));
    }
    if index.u32(4)? != SECTION_VERSION {
        return Err("unsupported X3F directory".into());
    }
    let count = index.offset(8)?;
    if count == 0
        || count > MAXIMUM_DIRECTORY_ENTRIES
        || directory + (DIRECTORY_HEADER_BYTES + count * DIRECTORY_ENTRY_BYTES) as u64 > length - 4
    {
        return Err(damaged("invalid X3F directory count"));
    }
    let mut entries = vec![0; count * DIRECTORY_ENTRY_BYTES];
    reader.read_exact(&mut entries)?;
    let index = Bytes(&entries);
    let mut properties = None;
    let mut camera = None;
    let mut images = Vec::new();
    let mut ranges = Vec::with_capacity(count);
    for i in 0..count {
        let entry = i * DIRECTORY_ENTRY_BYTES;
        let start = u64::from(index.u32(entry)?);
        let size = index.offset(entry + 4)?;
        let stop = start + size as u64;
        if start < BASE_HEADER_BYTES as u64 || size < 8 || stop > directory {
            return Err(damaged("X3F section outside data area"));
        }
        ranges.push((start, stop));
        if matches!(index.range(entry + 8, 4)?, b"IMAG" | b"IMA2") && size >= 28 {
            images.push((start, size));
        }
        if index.range(entry + 8, 4)? == b"CAMF" && camera.replace((start, size)).is_some() {
            return Err(damaged("duplicate X3F input section"));
        }
        if index.range(entry + 8, 4)? == b"PROP" {
            if size > MAXIMUM_PROPERTY_BYTES {
                return Err(damaged("X3F capture properties too large"));
            }
            if properties.replace((start, size)).is_some() {
                return Err(damaged("duplicate X3F input section"));
            }
        }
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(damaged("overlapping X3F sections"));
    }
    if properties.is_none() && file_version < 0x40000 {
        return Err(damaged("missing X3F properties"));
    }
    let mut properties = if let Some((start, size)) = properties {
        reader.seek(SeekFrom::Start(start))?;
        let mut section = vec![0; size];
        reader.read_exact(&mut section)?;
        read_properties(&section)?
    } else {
        BTreeMap::new()
    };
    let checks_previews = include_embedded
        || properties.is_empty()
        || properties.get("CAMMODEL").is_some_and(|m| {
            m.trim().to_ascii_uppercase().starts_with("SIGMA ") && !m.contains("Merrill")
        });
    let preview = if checks_previews {
        let mut preview_properties = BTreeMap::new();
        let mut preview_area = 0_u64;
        for &(start, size) in &images {
            reader.seek(SeekFrom::Start(start))?;
            let mut header = [0; 28];
            reader.read_exact(&mut header)?;
            let image = Bytes(&header);
            if image.range(0, 4)? != b"SECi" || image.u32(8)? != 2 || image.u32(12)? != 18 {
                continue;
            }
            let area = u64::from(image.u32(16)?) * u64::from(image.u32(20)?);
            if area <= preview_area {
                continue;
            }
            let values = super::exif::properties_at(reader, start + 28, size - 28)?;
            if !values.is_empty() {
                preview_properties = values;
                preview_area = area;
            }
        }
        Some(preview_properties)
    } else {
        None
    };
    let adjustments = if file_version >= 0x40000 && ranges[0].0 >= 56 {
        let header_bytes = (ranges[0].0 as usize).min(super::adjustments::MAXIMUM_HEADER_BYTES);
        reader.seek(SeekFrom::Start(0))?;
        let mut header = vec![0; header_bytes];
        reader.read_exact(&mut header)?;
        // Browsing can retain capture information even if saved adjustments
        // are malformed. Full RAW decoding reports that header error.
        super::adjustments::read(&header).unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    super::complete_properties(&mut properties, preview, adjustments, &image_header)?;
    Ok(Capture {
        properties,
        header: image_header,
        images,
        camera,
    })
}

#[cfg(test)]
#[path = "capture_test.rs"]
mod tests;
