//! Checks property-only reads, shared UTF-16 parsing, and bounded malformed-input rejection.

use super::*;
use std::io::{self, Cursor};

struct Tracked {
    bytes: Cursor<Vec<u8>>,
    reads: Vec<std::ops::Range<u64>>,
}
impl Read for Tracked {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let start = self.bytes.position();
        let count = self.bytes.read(buffer)?;
        self.reads.push(start..start + count as u64);
        Ok(count)
    }
}
impl Seek for Tracked {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(position)
    }
}
fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
fn fixture() -> Tracked {
    fixture_with_property("x", "a😀")
}
fn fixture_with_property(name: &str, value: &str) -> Tracked {
    let mut properties = vec![0; 32];
    properties[..4].copy_from_slice(b"SECp");
    put(&mut properties, 4, SECTION_VERSION);
    put(&mut properties, 8, 1);
    put(&mut properties, 28, name.encode_utf16().count() as u32 + 1);
    let strings: Vec<_> = format!("{name}\0{value}\0").encode_utf16().collect();
    put(&mut properties, 20, strings.len() as u32);
    properties.extend(strings.into_iter().flat_map(u16::to_le_bytes));
    // Intentionally invalid sensor/CAMF payloads: the capture reader must never parse them.
    let mut bytes = vec![0xaa; 52 + 65536 + 1024];
    bytes[..52].fill(0);
    bytes[..4].copy_from_slice(b"FOVb");
    put(&mut bytes, 4, 0x20003);
    let prop_start = bytes.len();
    bytes.extend(&properties);
    let directory = bytes.len();
    bytes.extend(b"SECd");
    bytes.extend(SECTION_VERSION.to_le_bytes());
    bytes.extend(3_u32.to_le_bytes());
    for (offset, size, kind) in [
        (52, 65536, *b"IMA2"),
        (52 + 65536, 1024, *b"CAMF"),
        (prop_start, properties.len(), *b"PROP"),
    ] {
        bytes.extend((offset as u32).to_le_bytes());
        bytes.extend((size as u32).to_le_bytes());
        bytes.extend(kind);
    }
    bytes.extend((directory as u32).to_le_bytes());
    Tracked {
        bytes: Cursor::new(bytes),
        reads: vec![],
    }
}
fn directory(reader: &Tracked) -> usize {
    let bytes = reader.bytes.get_ref();
    u32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap()) as usize
}

#[test]
fn reads_only_header_directory_and_properties_and_supports_original_versions() {
    for version in SUPPORTED_FILE_VERSIONS {
        let mut reader = fixture();
        put(reader.bytes.get_mut(), 4, version);
        if version >= 0x40000 {
            put(reader.bytes.get_mut(), 8, 1);
        }
        assert_eq!(read(&mut reader).unwrap()["x"], "a😀");
        assert!(reader
            .reads
            .iter()
            .all(|range| range.end <= 52 || range.start >= 52 + 65536 + 1024));
        assert!(
            reader
                .reads
                .iter()
                .map(|range| range.end - range.start)
                .sum::<u64>()
                < 256
        );
    }
}

#[test]
fn rejects_missing_duplicate_overlapping_and_out_of_bounds_sections() {
    for case in 0..4 {
        let mut reader = fixture();
        let d = directory(&reader);
        let entries = d + 12;
        let bytes = reader.bytes.get_mut();
        match case {
            0 => bytes[entries + 24 + 8..entries + 24 + 12].copy_from_slice(b"NONE"),
            1 => bytes[entries + 8..entries + 12].copy_from_slice(b"PROP"),
            2 => put(bytes, entries + 24, 40),
            _ => put(bytes, entries + 24 + 4, u32::MAX),
        }
        assert!(read(&mut reader).is_err(), "case {case}");
    }
}

#[test]
fn rejects_oversized_properties_before_reading_the_payload() {
    let mut bytes = vec![0; 40 + MAXIMUM_PROPERTY_BYTES + 1];
    bytes[..52].fill(0);
    bytes[..4].copy_from_slice(b"FOVb");
    put(&mut bytes, 4, 0x20003);
    let directory = bytes.len();
    bytes.extend(b"SECd");
    bytes.extend(SECTION_VERSION.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(40_u32.to_le_bytes());
    bytes.extend((MAXIMUM_PROPERTY_BYTES as u32 + 1).to_le_bytes());
    bytes.extend(b"PROP");
    bytes.extend((directory as u32).to_le_bytes());
    let mut reader = Tracked {
        bytes: Cursor::new(bytes),
        reads: vec![],
    };
    assert!(read(&mut reader)
        .unwrap_err()
        .to_string()
        .contains("too large"));
    assert!(reader
        .reads
        .iter()
        .all(|range| range.end <= 52 || range.start >= directory as u64));
}

#[test]
fn rejects_truncated_headers_invalid_directories_and_bad_properties() {
    for size in 0..44 {
        assert!(read(&mut Cursor::new(vec![0; size])).is_err());
    }
    for case in 0..5 {
        let mut reader = fixture();
        let d = directory(&reader);
        let bytes = reader.bytes.get_mut();
        match case {
            0 => bytes[0] = 0,
            1 => {
                let end = bytes.len() - 4;
                put(bytes, end, u32::MAX);
            }
            2 => put(bytes, d + 8, u32::MAX),
            3 => put(bytes, 52 + 65536 + 1024 + 28, u32::MAX),
            _ => put(bytes, d + 4, 0),
        }
        assert!(read(&mut reader).is_err(), "case {case}");
    }
}

#[test]
fn capture_reads_marks_from_version_specific_header_position() {
    for (version, offset) in [(0x20003, 24), (0x40001, 36)] {
        for marks in [0, 2, 3] {
            let mut reader = fixture();
            put(reader.bytes.get_mut(), 4, version);
            if version >= 0x40000 {
                put(reader.bytes.get_mut(), 8, 1);
            }
            put(reader.bytes.get_mut(), offset, marks);
            assert_eq!(
                read(&mut reader).unwrap()["X3F_MARK_BITS"],
                marks.to_string()
            );
        }
    }
}

/// The fixture with a sensor image header and legacy-coded camera metadata
/// that holds one rectangle.
fn fixture_with_calibration() -> Tracked {
    // Metadata is built for a camera family, which reads the photograph's window.
    let mut reader = fixture_with_property("CAMMODEL", "SIGMA dp2 Quattro");
    let bytes = reader.bytes.get_mut();
    let image = 52;
    bytes[image..image + 4].copy_from_slice(b"SECi");
    put(bytes, image + 8, 1);
    put(bytes, image + 16, 8);
    put(bytes, image + 20, 6);
    let name = b"ActiveImageArea\0";
    let payload = 20 + name.len();
    let data = payload + 24;
    let mut blocks = vec![0_u8; data + 16];
    blocks[..4].copy_from_slice(b"CMbM");
    blocks[20..payload].copy_from_slice(name);
    for (at, value) in [
        (4, 0x20000),
        (8, data + 16),
        (12, 20),
        (16, payload),
        (payload, crate::source::MatrixEncoding::Uint32 as usize),
        (payload + 4, 1),
        (payload + 8, data),
        (payload + 12, 4),
    ] {
        put(&mut blocks, at, value as u32);
    }
    for (i, corner) in [0, 0, 7, 5].into_iter().enumerate() {
        put(&mut blocks, data + i * 4, corner);
    }
    // An ignored block fills the rest of the section.
    let filler = blocks.len();
    blocks.resize(1024 - 28, 0);
    blocks[filler..filler + 4].copy_from_slice(b"CMbT");
    put(&mut blocks, filler + 8, (1024 - 28 - filler) as u32);
    put(&mut blocks, filler + 12, 20);
    put(&mut blocks, filler + 16, 24);
    blocks[filler + 20] = b'x';
    let camera = 52 + 65536;
    bytes[camera..camera + 28].fill(0);
    bytes[camera..camera + 4].copy_from_slice(b"SECc");
    put(bytes, camera + 8, 2);
    let mut state = 0_u32;
    for (slot, byte) in bytes[camera + 28..camera + 1024].iter_mut().zip(blocks) {
        state = state.wrapping_mul(1597).wrapping_add(51749) % 244944;
        *slot = byte ^ ((state * 256) / 244944) as u8;
    }
    reader
}

#[test]
fn metadata_is_read_with_calibration_and_without_sensor_samples() {
    let mut reader = fixture_with_calibration();
    put(reader.bytes.get_mut(), 28, 4704);
    put(reader.bytes.get_mut(), 32, 3136);
    put(reader.bytes.get_mut(), 36, 90);
    let metadata = read_metadata(&mut reader).unwrap();
    assert_eq!([metadata.width(), metadata.height()], [8, 6]);
    assert_eq!(metadata.record.extent.orientation, 90);
    assert_eq!(metadata.record.extent.size, [4704, 3136]);
    assert_eq!(metadata.record.extent.window, [0, 0, 8, 6]);
    assert_eq!(metadata.record.properties["CAMMODEL"], "SIGMA dp2 Quattro");
    assert_eq!(
        metadata.fixed::<4>("ActiveImageArea").unwrap(),
        [0., 0., 7., 5.]
    );
    let sensor = 52 + 28..52 + 65536;
    assert!(reader
        .reads
        .iter()
        .all(|range| range.end <= sensor.start as u64 || range.start >= sensor.end as u64));
}

#[test]
fn metadata_needs_one_sensor_image_and_camera_metadata() {
    let entry = |reader: &Tracked, index: usize| directory(reader) + 12 + index * 12 + 8;
    let mut reader = fixture_with_calibration();
    let kind = entry(&reader, 1);
    reader.bytes.get_mut()[kind..kind + 4].copy_from_slice(b"SPAM");
    assert!(read_metadata(&mut reader).is_err(), "no camera metadata");
    let mut reader = fixture_with_calibration();
    put(reader.bytes.get_mut(), 52 + 8, 2);
    assert!(read_metadata(&mut reader).is_err(), "no sensor image");
    let mut reader = fixture_with_calibration();
    reader.bytes.get_mut()[52] = 0;
    assert!(read_metadata(&mut reader).is_err(), "bad image signature");
}
