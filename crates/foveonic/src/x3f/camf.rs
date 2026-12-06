//! Decode camera metadata while preserving matrix encodings and property-list order.
//!
//! Imported from Foveonic's X3F reader.

use super::bytes::{product, Bytes};
use super::huffman::Table;
use crate::source::{Matrix, MatrixEncoding, PropertyList, Result};
use crate::{decode_pool, diagnostics, input_error::damaged, profile::Timing};
use std::collections::BTreeMap;
use web_time::Instant;

pub(super) type Lists = BTreeMap<String, PropertyList>;
type Decoded = (Vec<u8>, BTreeMap<String, Matrix>, Lists);

const PACKED_HUFFMAN_COMPRESSION: u32 = 4;
const BYTE_HUFFMAN_COMPRESSION: u32 = 5;
const COMPRESSED_LENGTH_OFFSET: usize = 56;
const MATRIX_BLOCK_VERSION: u32 = 0x0002_0000;
const LIST_BLOCK_VERSION: u32 = 0x0001_0000;
const BLOCK_HEADER_BYTES: usize = 20;
const MAXIMUM_DECODED_BYTES: usize = 64 * 1024 * 1024;
const BYTE_METADATA_CAPACITY: usize = 0x85bcb8;
// A lens without electronic contacts cannot report its aperture, so the
// camera records this matrix as NaN. It is left out as unrecorded.
const MANUAL_LENS_NAN_MATRIX: &str = "CaptureAperture";

pub(super) fn read(section: &[u8], timings: &mut Vec<Timing>) -> Result<Decoded> {
    let bytes = Bytes(section);
    // Both Huffman types keep the compressed length at the same offset.
    let fragments =
        super::huffman::fragments([bytes.offset(COMPRESSED_LENGTH_OFFSET).unwrap_or(0)])[0];
    let start = Instant::now();
    let camf = {
        let _scope = diagnostics::scope(diagnostics::Category::Cpu, "decode.camf.decompress");
        decompress(section, fragments)?
    };
    timings.push(Timing::elapsed("CAMF decompress", start));
    decode_pool::cpu(|| {
        let start = Instant::now();
        let (matrices, lists) = {
            let _scope = diagnostics::scope(diagnostics::Category::Cpu, "decode.camf.parse");
            parse(&camf)?
        };
        timings.push(Timing::elapsed("CAMF parse", start));
        Ok((camf, matrices, lists))
    })
}

/// Decompress the camera metadata. Huffman streams split into `fragments` and
/// join them from this caller, outside the processing pool. A byte stream that
/// cannot split replays serially in the pool.
fn decompress(section: &[u8], fragments: usize) -> Result<Vec<u8>> {
    let bytes = Bytes(section);
    if bytes.range(0, 4)? != b"SECc" {
        return Err(damaged("invalid camera metadata signature"));
    }
    if bytes.u32(8)? == 2 {
        let input = bytes.range(
            28,
            section
                .len()
                .checked_sub(28)
                .ok_or_else(|| damaged("truncated legacy camera metadata"))?,
        )?;
        if !(BLOCK_HEADER_BYTES..=MAXIMUM_DECODED_BYTES).contains(&input.len()) {
            return Err(damaged("invalid legacy camera metadata size"));
        }
        let mut state = bytes.u32(24)?;
        // Recovered legacy CAMB byte stream. Multiplication wraps before the
        // modulus, while the byte mask uses integer division.
        return Ok(input
            .iter()
            .map(|byte| {
                state = state.wrapping_mul(1597).wrapping_add(51749) % 244944;
                byte ^ ((state * 256) / 244944) as u8
            })
            .collect());
    }
    if bytes.u32(8)? == BYTE_HUFFMAN_COMPRESSION {
        let declared = bytes.offset(12)?;
        if !(BLOCK_HEADER_BYTES..=BYTE_METADATA_CAPACITY).contains(&declared) {
            return Err(damaged("invalid camera metadata size"));
        }
        let words = (0..9)
            .map(|i| bytes.u16(28 + i * 2))
            .collect::<Result<Vec<_>>>()?;
        // Native decoding zeroes a fixed-capacity tail. Only the declared block
        // prefix belongs to the metadata stream, so retain no allocation padding.
        let table = Table::packed(&words)?;
        let input = bytes.range(60, bytes.offset(COMPRESSED_LENGTH_OFFSET)?)?;
        let seed = bytes.u16(16)? as u8;
        if fragments > 1 {
            if let Some(output) = table.decode_byte_fragments(input, declared, seed, fragments)? {
                return Ok(output);
            }
        }
        // Whole streams, and a failed split replayed from the start, keep the
        // scalar damage cause.
        return decode_pool::cpu(|| table.decode_bytes(input, declared, seed));
    }
    if bytes.u32(8)? != PACKED_HUFFMAN_COMPRESSION {
        return Err("unsupported camera metadata compression".into());
    }
    // Type-4 header byte offsets: decoded length 12, predictor seed 16,
    // plane width/height 20/24, thirteen (length, code) pairs 28..54,
    // zero terminator 54, compressed length 56, and bitstream 60.
    let declared = bytes.offset(12)?;
    let seed = bytes.u32(16)?;
    let width = bytes.offset(20)?;
    let height = bytes.offset(24)?;
    if seed > super::huffman::SAMPLE_MAX
        || !(BLOCK_HEADER_BYTES..=MAXIMUM_DECODED_BYTES).contains(&declared)
    {
        return Err(damaged("invalid camera metadata size or seed"));
    }
    let count = product(width, height)?;
    if !count.is_multiple_of(2) || declared > product(count / 2, 3)? {
        return Err(damaged("invalid packed camera metadata geometry"));
    }
    let mut codes = Vec::new();
    for i in 0..13 {
        let pair = bytes.range(28 + i * 2, 2)?;
        codes.push(((pair[1] as u16) << 4, pair[0]));
    }
    if bytes.u16(54)? != 0 {
        return Err(damaged("unterminated camera metadata code table"));
    }
    let input = bytes.range(60, bytes.offset(COMPRESSED_LENGTH_OFFSET)?)?;
    let table = Table::new(&codes)?;
    let plane = super::huffman::Plane {
        input,
        width,
        height,
        seed: seed as u16,
    };
    let scope = |_| diagnostics::scope(diagnostics::Category::Cpu, "decode.camf.plane");
    let [(plane, _)]: [_; 1] = table
        .decode_planes(
            [plane],
            super::huffman::SAMPLE_MAX as u16,
            [fragments],
            scope,
        )?
        .try_into()
        .expect("one plane");
    let mut output = Vec::with_capacity(product(count / 2, 3)?);
    // Two twelve-bit samples occupy three bytes: aaaaaaaa aaaabbbb bbbbbbbb.
    for pair in plane.as_chunks::<2>().0 {
        output.push((pair[0] >> 4) as u8);
        output.push(((pair[0] << 4) | (pair[1] >> 8)) as u8);
        output.push(pair[1] as u8);
    }
    // The declared byte prefix contains the blocks. Remaining packed samples are padding.
    output.truncate(declared);
    Ok(output)
}

pub(crate) fn parse(data: &[u8]) -> Result<(BTreeMap<String, Matrix>, Lists)> {
    let mut matrices = BTreeMap::new();
    let mut lists = BTreeMap::new();
    let mut offset = 0;
    while offset < data.len() {
        let remaining = Bytes(&data[offset..]);
        // Block header offsets: kind 0, version 4, size 8, name 12, payload 16.
        let kind = remaining.range(0, 4)?;
        let size = remaining.offset(8)?;
        if size < BLOCK_HEADER_BYTES {
            return Err(damaged("invalid camera metadata block size"));
        }
        let block = Bytes(remaining.range(0, size)?);
        let name = block.text(block.offset(12)?)?;
        let payload = block.offset(16)?;
        if payload < BLOCK_HEADER_BYTES || payload > size || name.is_empty() {
            return Err(damaged("invalid camera metadata block header"));
        }
        match kind {
            b"CMbM" => {
                if block.u32(4)? != MATRIX_BLOCK_VERSION {
                    return Err("unsupported camera matrix version".into());
                }
                let matrix = matrix(block, payload)?;
                if matrices
                    .keys()
                    .any(|key: &String| key.eq_ignore_ascii_case(&name))
                {
                    return Err(damaged("duplicate camera matrix name"));
                }
                if name == MANUAL_LENS_NAN_MATRIX && matrix.values.iter().all(|v| v.is_nan()) {
                    // Left out as unrecorded.
                } else if !matrix.values.iter().all(|v| v.is_finite()) {
                    return Err(damaged("nonfinite camera matrix"));
                } else {
                    matrices.insert(name, matrix);
                }
            }
            b"CMbP" => {
                if block.u32(4)? != LIST_BLOCK_VERSION {
                    return Err("unsupported camera list version".into());
                }
                // List payload: count, string-base offset, then pairs of relative
                // name/value offsets. Header and each pair occupy eight bytes.
                let count = block.offset(payload)?;
                let strings = block.offset(payload + 4)?;
                block.range(payload + 8, product(count, 8)?)?;
                let mut entries = Vec::with_capacity(count);
                for i in 0..count {
                    let entry = payload + 8 + i * 8;
                    let key = block.text(
                        strings
                            .checked_add(block.offset(entry)?)
                            .ok_or_else(|| damaged("list offset overflow"))?,
                    )?;
                    let value = block.text(
                        strings
                            .checked_add(block.offset(entry + 4)?)
                            .ok_or_else(|| damaged("list offset overflow"))?,
                    )?;
                    entries.push((key, value));
                }
                if lists.insert(name, PropertyList::new(entries)?).is_some() {
                    return Err(damaged("duplicate camera list name"));
                }
            }
            b"CMbT" | b"CMbB" => (),
            _ => return Err("unsupported camera metadata block".into()),
        }
        offset += size;
    }
    Ok((matrices, lists))
}

fn matrix(block: Bytes<'_>, payload: usize) -> Result<Matrix> {
    // Matrix payload: encoding/rank/data-offset (twelve bytes), followed by
    // twelve-byte dimensions (extent, name offset, storage metadata).
    let encoding = MatrixEncoding::try_from(block.u32(payload)?)?;
    let rank = block.offset(payload + 4)?;
    let offset = block.offset(payload + 8)?;
    if rank == 0 || rank > 8 {
        return Err("unsupported camera matrix rank".into());
    }
    block.range(payload + 12, product(rank, 12)?)?;
    let mut dimensions = Vec::with_capacity(rank);
    let mut count = 1;
    for i in 0..rank {
        let length = block.offset(payload + 12 + i * 12)?;
        count = product(count, length)?;
        dimensions.push(length);
    }
    let (size, representation) = match encoding {
        MatrixEncoding::Int16 => (2, "i32"),
        MatrixEncoding::Int32 => (4, "i32"),
        MatrixEncoding::Uint32 => (4, "u32"),
        MatrixEncoding::Float32 => (4, "f64"),
        MatrixEncoding::Uint8 => (1, "u32"),
        MatrixEncoding::Uint16 => (2, "u32"),
    };
    let raw = block.range(offset, product(count, size)?)?;
    let pairs = raw.as_chunks::<2>().0.iter();
    let quads = raw.as_chunks::<4>().0.iter();
    let values: Vec<f64> = match encoding {
        MatrixEncoding::Int16 => pairs.map(|&b| i16::from_le_bytes(b) as f64).collect(),
        MatrixEncoding::Int32 => quads.map(|&b| i32::from_le_bytes(b) as f64).collect(),
        MatrixEncoding::Uint32 => quads.map(|&b| u32::from_le_bytes(b) as f64).collect(),
        MatrixEncoding::Float32 => quads.map(|&b| f32::from_le_bytes(b) as f64).collect(),
        MatrixEncoding::Uint8 => raw.iter().map(|&b| b as f64).collect(),
        MatrixEncoding::Uint16 => pairs.map(|&b| u16::from_le_bytes(b) as f64).collect(),
    };
    Ok(Matrix {
        encoding,
        representation,
        dimensions,
        values,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(encoding: u32, values: &[u8]) -> Vec<u8> {
        named_block("x", encoding, 2, values)
    }

    fn named_block(name: &str, encoding: u32, extent: u32, values: &[u8]) -> Vec<u8> {
        // Header, terminated name padded to four bytes, then a rank-one payload.
        let payload = 20 + (name.len() + 1).next_multiple_of(4);
        let data = payload + 28;
        let mut block = vec![0; data];
        block[..4].copy_from_slice(b"CMbM");
        for (at, value) in [
            (4, 0x20000),
            (8, (data + values.len()) as u32),
            (12, 20),
            (16, payload as u32),
            (payload, encoding),
            (payload + 4, 1),
            (payload + 8, data as u32),
            (payload + 12, extent),
        ] {
            block[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        block[20..20 + name.len()].copy_from_slice(name.as_bytes());
        block.extend_from_slice(values);
        block
    }

    #[test]
    fn byte_metadata_recurrence_preserves_blocks_and_rejects_truncation() {
        let expected = block(6, &[1, 0, 2, 0]);
        let mut section = vec![0; 60];
        section[..4].copy_from_slice(b"SECc");
        section[8..12].copy_from_slice(&5_u32.to_le_bytes());
        section[12..16].copy_from_slice(&(expected.len() as u32).to_le_bytes());
        section[16..18].copy_from_slice(&255_u16.to_le_bytes());
        for category in 0..9 {
            let word = ((category as u16) << 12) | 4;
            section[28 + category * 2..30 + category * 2].copy_from_slice(&word.to_le_bytes());
        }
        let mut bits = Vec::new();
        let mut previous = 255_u8;
        for &value in &expected {
            let difference = i16::from(value) - i16::from(previous);
            let category = (16 - difference.unsigned_abs().leading_zeros()) as u8;
            for shift in (0..4).rev() {
                bits.push((category >> shift) & 1);
            }
            let payload = if difference < 0 {
                difference + ((1_i16 << category) - 1)
            } else {
                difference
            } as u16;
            for shift in (0..category).rev() {
                bits.push(((payload >> shift) & 1) as u8);
            }
            previous = value;
        }
        let mut compressed = vec![0; bits.len().div_ceil(8)];
        for (index, bit) in bits.into_iter().enumerate() {
            compressed[index / 8] |= bit << (7 - index % 8);
        }
        section[56..60].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
        section.extend_from_slice(&compressed);
        assert_eq!(decompress(&section, 1).unwrap(), expected);
        assert_eq!(
            parse(&decompress(&section, 1).unwrap()).unwrap().0["x"].values,
            [1., 2.]
        );
        section.truncate(section.len() - 2);
        let length = section.len() - 60;
        section[56..60].copy_from_slice(&(length as u32).to_le_bytes());
        let scalar = decompress(&section, 1).unwrap_err();
        let split = decompress(&section, 4).unwrap_err();
        assert_eq!(split.to_string(), scalar.to_string());
    }

    #[test]
    fn packed_planes_decode_the_same_in_fragments_and_report_the_same_damage() {
        // Thirteen four-bit category prefixes; category 1 carries one sign bit.
        let codes: Vec<(u16, u8)> = (0..13).map(|i| (i << 8, 4)).collect();
        let pattern = ["0000", "00011", "0000", "00010", "00011", "00011", "00010"];
        let (width, height) = (64, 8);
        let bits: String = (0..width * height)
            .map(|i| pattern[i % pattern.len()])
            .collect();
        let mut compressed = vec![0; bits.len().div_ceil(8)];
        for (index, bit) in bits.bytes().enumerate() {
            compressed[index / 8] |= (bit - b'0') << (7 - index % 8);
        }
        let declared = width * height / 2 * 3;
        let mut section = vec![0; 60];
        section[..4].copy_from_slice(b"SECc");
        section[8..12].copy_from_slice(&PACKED_HUFFMAN_COMPRESSION.to_le_bytes());
        section[12..16].copy_from_slice(&(declared as u32).to_le_bytes());
        section[16..20].copy_from_slice(&512_u32.to_le_bytes());
        section[20..24].copy_from_slice(&(width as u32).to_le_bytes());
        section[24..28].copy_from_slice(&(height as u32).to_le_bytes());
        for (i, &(code, length)) in codes.iter().enumerate() {
            section[28 + i * 2] = length;
            section[29 + i * 2] = (code >> 4) as u8;
        }
        section[56..60].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
        section.extend_from_slice(&compressed);

        let plane = Table::new(&codes)
            .unwrap()
            .decode(&compressed, width, height, 512, 4095)
            .unwrap();
        let expected: Vec<u8> = plane
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|pair| {
                [
                    (pair[0] >> 4) as u8,
                    ((pair[0] << 4) | (pair[1] >> 8)) as u8,
                    pair[1] as u8,
                ]
            })
            .collect();
        for fragments in [1, 2, 3] {
            assert_eq!(
                decompress(&section, fragments).unwrap(),
                expected,
                "{fragments}"
            );
        }

        section.truncate(section.len() - 8);
        let length = section.len() - 60;
        section[56..60].copy_from_slice(&(length as u32).to_le_bytes());
        let serial = Table::new(&codes)
            .unwrap()
            .decode(&section[60..], width, height, 512, 4095)
            .unwrap_err()
            .to_string();
        for fragments in [1, 3] {
            assert_eq!(
                decompress(&section, fragments).unwrap_err().to_string(),
                serial
            );
        }
    }

    #[test]
    fn byte_fragments_join_with_wrapping_carries_and_ignore_the_trailer() {
        let table = Table::packed(&[1, 0x8002]).unwrap();
        let codes = "1011011000".repeat(65);
        let mut compressed = vec![0; codes.len().div_ceil(8)];
        for (index, bit) in codes.bytes().enumerate() {
            compressed[index / 8] |= (bit - b'0') << (7 - index % 8);
        }
        compressed.push(0xff);
        let expected = table.decode_bytes(&compressed, 260, 255).unwrap();
        assert_eq!(&expected[..8], &[0, 1, 0, 0, 1, 2, 1, 1]);
        for fragments in [2, 4, 8] {
            let actual = table
                .decode_byte_fragments(&compressed, 260, 255, fragments)
                .unwrap();
            assert_eq!(actual.as_deref(), Some(expected.as_slice()));
        }
    }

    #[test]
    fn matrix_encoding_is_distinct_from_widened_values() {
        for (encoding, raw, expected) in [
            (0, vec![255, 255, 0, 128], vec![-1., -32768.]),
            (6, vec![255, 255, 0, 128], vec![65535., 32768.]),
            (
                1,
                vec![255, 255, 255, 255, 0, 0, 0, 128],
                vec![-1., -2147483648.],
            ),
            (
                2,
                vec![255, 255, 255, 255, 0, 0, 0, 128],
                vec![4294967295., 2147483648.],
            ),
            (3, vec![0, 0, 128, 63, 0, 0, 0, 128], vec![1., -0.]),
            (5, vec![1, 255], vec![1., 255.]),
        ] {
            let (m, _) = parse(&block(encoding, &raw)).unwrap();
            assert_eq!(u32::from(m["x"].encoding), encoding);
            assert_eq!(m["x"].dimensions, [2]);
            assert_eq!(
                m["x"]
                    .values
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                expected
                    .iter()
                    .map(|v: &f64| v.to_bits())
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn matrix_names_are_unambiguous_under_native_case_ignored_lookup() {
        let first = block(6, &[1, 0, 2, 0]);
        let mut second = first.clone();
        second[20] = b'X';
        assert!(parse(&[first, second].concat()).is_err());
    }

    #[test]
    fn invalid_sizes_duplicates_and_nonfinite_values_fail() {
        let valid = block(6, &[1, 0, 2, 0]);
        for end in 0..valid.len() {
            assert!(parse(&valid[..end]).is_err() || end == 0);
        }
        let mut duplicate = valid.clone();
        duplicate.extend_from_slice(&valid);
        assert!(parse(&duplicate).is_err());
        assert!(parse(&block(4, &[0; 16])).is_err());
        assert!(parse(&block(3, &[0, 0, 192, 127, 0, 0, 0, 0])).is_err());
        let mut bad = valid;
        bad[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse(&bad).is_err());
    }

    #[test]
    fn aperture_recorded_as_nan_by_a_manual_lens_is_unrecorded() {
        let nan = f32::NAN.to_le_bytes();
        let iso = named_block("CaptureISO", 3, 1, &320_f32.to_le_bytes());
        let aperture = named_block("CaptureAperture", 3, 1, &nan);
        let (matrices, _) = parse(&[aperture, iso].concat()).unwrap();
        assert!(!matrices.contains_key("CaptureAperture"));
        assert_eq!(matrices["CaptureISO"].values, [320.]);
        assert!(parse(&named_block("CaptureISO", 3, 1, &nan)).is_err());
        let infinite = f32::INFINITY.to_le_bytes();
        assert!(parse(&named_block("CaptureAperture", 3, 1, &infinite)).is_err());
        let partly = [nan, 4_f32.to_le_bytes()].concat();
        assert!(parse(&named_block("CaptureAperture", 3, 2, &partly)).is_err());
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires CLASSIC_CAMF_X3F and CLASSIC_CAMF_REFERENCE"]
fn legacy_metadata_matches_reference_bytes() {
    let input = std::fs::read(std::env::var_os("CLASSIC_CAMF_X3F").unwrap()).unwrap();
    let bytes = Bytes(&input);
    let directory = bytes.u32(input.len() - 4).unwrap() as usize;
    let count = bytes.u32(directory + 8).unwrap() as usize;
    let section = (0..count)
        .find_map(|i| {
            let entry = directory + 12 + i * 12;
            if bytes.range(entry + 8, 4).unwrap() != b"CAMF" {
                return None;
            }
            Some(
                bytes
                    .range(
                        bytes.u32(entry).unwrap() as usize,
                        bytes.u32(entry + 4).unwrap() as usize,
                    )
                    .unwrap(),
            )
        })
        .unwrap();
    let decoded = decompress(section, 1).unwrap();
    assert_eq!(
        decoded,
        std::fs::read(std::env::var_os("CLASSIC_CAMF_REFERENCE").unwrap()).unwrap()
    );
    let (matrices, lists) = parse(&decoded).unwrap();
    assert!(!matrices.is_empty());
    assert!(!lists.is_empty());
}
