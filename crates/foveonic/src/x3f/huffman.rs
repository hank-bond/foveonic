//! Decode category-coded differences with two-column and two-row sensor predictors.
//!
//! Imported from Foveonic's X3F reader.

use super::bytes::product;
use crate::diagnostics::{self, Category};
use crate::input_error::damaged;
use crate::{decode_pool, profile::Timing, source::Result};
use std::time::{Duration, Instant};

#[path = "huffman_parallel.rs"]
mod parallel;

pub(super) const SAMPLE_MAX: u32 = 4095;
pub(super) const MAXIMUM_PLANE_SAMPLES: usize = 32_000_000;
const CODE_BITS: usize = 12;
const PREFIX_TABLE_ENTRIES: usize = 1 << CODE_BITS;
const PACKED_CATEGORY_COUNT: usize = 18;
const TWELVE_BIT_CATEGORY_COUNT: usize = 13;
const REFILL_BYTES: usize = 6;
/// A plane splits only into fragments at least this long. A shorter stream is
/// one fragment, still decoded in lanes.
const MINIMUM_FRAGMENT_BYTES: usize = 512 * 1024;
const REFILL_BITS: u32 = (REFILL_BYTES * 8) as u32;

#[derive(Clone, Copy)]
struct Symbol {
    length: u8,
    category: u8,
}

#[derive(Clone, Copy, Default)]
struct Difference {
    length: u8,
    value: i16,
}

pub(super) struct Table([Symbol; PREFIX_TABLE_ENTRIES]);

#[derive(Clone, Copy, Default)]
pub(super) struct Plane<'a> {
    pub input: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub seed: u16,
}

impl Plane<'_> {
    /// The sample count, once the geometry and seed are supported.
    fn samples(&self, maximum: u16) -> Result<usize> {
        let count = product(self.width, self.height)?;
        if self.width == 0
            || self.height == 0
            || self.width > u16::MAX as usize
            || self.height > u16::MAX as usize
            || count > MAXIMUM_PLANE_SAMPLES
            || self.seed > maximum
        {
            return Err("unsupported compressed plane geometry or seed".into());
        }
        Ok(count)
    }
}

/// What a plane task returns: joined rows still to sum, or a serially decoded plane.
enum PlaneJoin {
    Rows(parallel::Joined),
    Decoded(Vec<u16>),
}

impl Table {
    /// Codes occupy the high bits of a twelve-bit word, in category order.
    pub(super) fn new(codes: &[(u16, u8)]) -> Result<Self> {
        if codes.is_empty() || codes.len() > TWELVE_BIT_CATEGORY_COUNT {
            return Err("unsupported Huffman category count".into());
        }
        let mut table = [Symbol {
            length: 0,
            category: 0,
        }; PREFIX_TABLE_ENTRIES];
        for (category, &(code, length)) in codes.iter().enumerate() {
            if !(1..=12).contains(&length) {
                return Err(damaged("invalid Huffman code length"));
            }
            let span = 1usize << (12 - length);
            if code as usize >= table.len() || !(code as usize).is_multiple_of(span) {
                return Err(damaged("invalid Huffman code alignment"));
            }
            for entry in &mut table[code as usize..code as usize + span] {
                if entry.length != 0 {
                    return Err(damaged("overlapping Huffman codes"));
                }
                *entry = Symbol {
                    length,
                    category: category as u8,
                };
            }
        }
        Ok(Self(table))
    }

    fn difference(&self, stream: &mut Bits<'_>) -> Result<i16> {
        let symbol = self.0[stream.peek() as usize];
        if symbol.length == 0 {
            return Err(damaged("invalid Huffman prefix"));
        }
        stream.advance(symbol.length)?;
        if symbol.category == 0 {
            return Ok(0);
        }
        let value = stream.read(symbol.category)? as i32;
        Ok((if value >= 1 << (symbol.category - 1) {
            value
        } else {
            value + 1 - (1 << symbol.category)
        }) as i16)
    }

    /// Fold short category payloads into the existing twelve-bit lookahead.
    /// Longer payloads retain the checked category decoder.
    fn differences(&self) -> [Difference; PREFIX_TABLE_ENTRIES] {
        std::array::from_fn(|prefix| {
            let symbol = self.0[prefix];
            let length = symbol.length + symbol.category;
            if symbol.length == 0 || length > CODE_BITS as u8 {
                return Difference::default();
            }
            let value = if symbol.category == 0 {
                0
            } else {
                let value = ((prefix >> (CODE_BITS - usize::from(length)))
                    & ((1 << symbol.category) - 1)) as i32;
                if value >= 1 << (symbol.category - 1) {
                    value
                } else {
                    value + 1 - (1 << symbol.category)
                }
            };
            Difference {
                length,
                value: value as i16,
            }
        })
    }

    // Sharing the lookup otherwise introduced a call for every decoded difference.
    #[inline(always)]
    fn looked_up_difference(
        &self,
        lookup: &[Difference; PREFIX_TABLE_ENTRIES],
        stream: &mut Bits<'_>,
    ) -> Result<i16> {
        let entry = lookup[stream.peek() as usize];
        if entry.length == 0 {
            return self.difference(stream);
        }
        // Lookahead is padded. Only advance authorizes consuming real bits.
        stream.advance(entry.length)?;
        Ok(entry.value)
    }

    /// Packed words keep the category prefix in the high twelve bits.
    pub(super) fn packed(words: &[u16]) -> Result<Self> {
        let codes: Vec<_> = words
            .iter()
            .map(|&word| (word >> 4, (word & 15) as u8))
            .collect();
        // Unused categories have zero length and no prefix.
        let mut table = [Symbol {
            length: 0,
            category: 0,
        }; PREFIX_TABLE_ENTRIES];
        if words.is_empty() || words.len() > PACKED_CATEGORY_COUNT {
            return Err("unsupported Huffman category count".into());
        }
        for (category, &(code, length)) in codes.iter().enumerate() {
            if length == 0 {
                continue;
            }
            let single = Self::new(&[(code, length)])?;
            for (destination, source) in table.iter_mut().zip(single.0) {
                if source.length != 0 {
                    if destination.length != 0 {
                        return Err(damaged("overlapping Huffman codes"));
                    }
                    *destination = Symbol {
                        length,
                        category: category as u8,
                    };
                }
            }
        }
        Ok(Self(table))
    }

    pub(super) fn decode_byte_fragments(
        &self,
        input: &[u8],
        length: usize,
        seed: u8,
        fragments: usize,
    ) -> Result<Option<Vec<u8>>> {
        parallel::decode_bytes(self, input, length, seed, fragments)
    }

    pub(super) fn decode_bytes(&self, input: &[u8], length: usize, seed: u8) -> Result<Vec<u8>> {
        let lookup = self.differences();
        let mut bits = Bits::new(input);
        let mut value = seed;
        (0..length)
            .map(|_| {
                value = value.wrapping_add(self.looked_up_difference(&lookup, &mut bits)? as u8);
                Ok(value)
            })
            .collect()
    }

    /// Serial decoding, the reference the split path must match.
    #[cfg(test)]
    pub(super) fn decode(
        &self,
        input: &[u8],
        width: usize,
        height: usize,
        seed: u16,
        maximum: u16,
    ) -> Result<Vec<u16>> {
        self.decode_plane(
            Plane {
                input,
                width,
                height,
                seed,
            },
            maximum,
            &self.differences(),
        )
    }

    /// Decode the three sensor planes on the shared processing pool, split into
    /// fragments so one photo fills the pool.
    pub(super) fn decode_sensor_planes(
        &self,
        planes: [Plane<'_>; 3],
        maximum: u16,
        format: u32,
    ) -> Result<Vec<(Vec<u16>, Timing)>> {
        const STAGES: [&str; 3] = [
            "sensor plane bottom",
            "sensor plane middle",
            "sensor plane top",
        ];
        let lengths = planes.map(|plane| plane.input.len());
        let scope = |layer: usize| {
            let plane = planes[layer];
            super::sensor_plane_scope(layer, plane.width, plane.height, plane.input.len(), format)
        };
        let planes = self.decode_planes(planes, maximum, fragments(lengths), scope)?;
        Ok(planes
            .into_iter()
            .enumerate()
            .map(|(layer, (samples, elapsed))| {
                let stage = STAGES[layer];
                (
                    samples,
                    Timing {
                        stage,
                        milliseconds: elapsed.as_secs_f64() * 1000.,
                    },
                )
            })
            .collect())
    }

    /// Every plane decodes through fragments and their lanes, and reports when
    /// it finished. A plane that cannot be split, or whose fragments do not
    /// join, replays serially so damage reports the first technical cause.
    /// Call from the file's thread, outside the processing pool.
    pub(super) fn decode_planes<const N: usize>(
        &self,
        planes: [Plane<'_>; N],
        maximum: u16,
        fragments: [usize; N],
        scope: impl Fn(usize) -> diagnostics::Scope + Sync,
    ) -> Result<Vec<(Vec<u16>, Duration)>> {
        crate::priority::checkpoint_or_cancel()?;
        for plane in &planes {
            plane.samples(maximum)?;
        }
        let start = Instant::now();
        let lookup = {
            let _scope = diagnostics::scope(Category::Cpu, "decode.plane.lookup");
            self.differences()
        };
        let splits: [_; N] = std::array::from_fn(|layer| {
            parallel::Split::new(self, planes[layer], fragments[layer])
        });
        let jobs: Vec<(usize, &parallel::Split, usize)> = splits
            .iter()
            .enumerate()
            .filter_map(|(layer, split)| split.as_ref().map(|split| (layer, split)))
            .flat_map(|(layer, split)| (0..split.len()).map(move |part| (layer, split, part)))
            .collect();
        let mut decoded =
            decode_pool::plane_parts(jobs.iter().copied(), |(layer, split, part)| {
                split.unpack(self, &lookup, planes[layer].input, layer, part)
            })?
            .into_iter();
        let per_layer: Vec<Vec<_>> = splits
            .iter()
            .map(|split| {
                decoded
                    .by_ref()
                    .take(split.as_ref().map_or(0, parallel::Split::len))
                    .collect()
            })
            .collect();
        let joined =
            decode_pool::plane_parts(per_layer.into_iter().enumerate(), |(layer, parts)| {
                let _scope = scope(layer);
                let joined = match &splits[layer] {
                    Some(_) => parallel::join_rows(parts, planes[layer])?,
                    None => None,
                };
                Ok(match joined {
                    Some(joined) => PlaneJoin::Rows(joined),
                    None => {
                        PlaneJoin::Decoded(self.decode_plane(planes[layer], maximum, &lookup)?)
                    }
                })
            })?;
        // Row sums run as their own phase from this thread: a pool worker that
        // waited for them could take a paused lower-tier job and never resume.
        joined
            .into_iter()
            .enumerate()
            .map(|(layer, joined)| {
                let samples = match joined {
                    PlaneJoin::Decoded(samples) => samples,
                    PlaneJoin::Rows(joined) => {
                        let _scope = scope(layer);
                        match parallel::sum_rows(joined, planes[layer].width, maximum)? {
                            Some(samples) => samples,
                            None => self.decode_plane(planes[layer], maximum, &lookup)?,
                        }
                    }
                };
                Ok((samples, start.elapsed()))
            })
            .collect()
    }

    fn decode_plane(
        &self,
        plane: Plane<'_>,
        maximum: u16,
        lookup: &[Difference; PREFIX_TABLE_ENTRIES],
    ) -> Result<Vec<u16>> {
        let count = plane.samples(maximum)?;
        let Plane {
            input,
            width,
            height,
            seed,
        } = plane;
        let mut output = {
            let _scope = diagnostics::scope(Category::Cpu, "decode.plane.allocate");
            Vec::with_capacity(count)
        };
        let mut bits = Bits::new(input);
        let mut vertical = [[seed; 2]; 2];
        let mut horizontal = [seed; 2];
        let _scope = diagnostics::scope(Category::Cpu, "decode.plane.samples");
        for y in 0..height {
            crate::priority::checkpoint_or_cancel()?;
            for x in 0..width {
                let predictor = if x < 2 {
                    if y < 2 {
                        seed
                    } else {
                        vertical[y & 1][x & 1]
                    }
                } else {
                    horizontal[x & 1]
                };
                let value =
                    (predictor as i16).wrapping_add(self.looked_up_difference(lookup, &mut bits)?);
                if value as u16 > maximum {
                    return Err(damaged("decoded sample outside declared range"));
                }
                let value = value as u16;
                horizontal[x & 1] = value;
                if x < 2 {
                    vertical[y & 1][x & 1] = value;
                }
                output.push(value);
            }
        }
        Ok(output)
    }
}

/// Fragments per compressed stream decoded together, so one photo fills the
/// processing pool. Decoding work follows compressed length, so a longer stream
/// gets more fragments. Photos prefetched for the cache already fill the pool
/// together, so each of their streams is one fragment.
pub(super) fn fragments<const N: usize>(lengths: [usize; N]) -> [usize; N] {
    if crate::priority::decoder_context().is_some() {
        return [1; N];
    }
    let workers = decode_pool::available_workers();
    let total = lengths.iter().sum::<usize>().max(1);
    lengths.map(|length| {
        // The nearest whole share of the workers, and no fragment shorter than the minimum.
        ((2 * workers * length + total) / (2 * total))
            .min(length / MINIMUM_FRAGMENT_BYTES)
            .max(1)
    })
}

struct Bits<'a> {
    data: &'a [u8],
    buffer: u64,
    buffered_bits: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            buffer: 0,
            buffered_bits: 0,
        }
    }

    // Keep the next prefix at the top of the buffer to avoid a variable lookahead shift.
    fn peek(&mut self) -> u16 {
        if self.buffered_bits < CODE_BITS as u32 {
            // Six bytes fit even when eleven bits are still buffered.
            let (word, bits) = if let Some(word) = self.data.first_chunk::<8>() {
                self.data = &self.data[REFILL_BYTES..];
                (
                    u64::from_be_bytes(*word) & (u64::MAX << (u64::BITS - REFILL_BITS)),
                    REFILL_BITS,
                )
            } else {
                let count = self.data.len().min(REFILL_BYTES);
                let mut padded = [0; 8];
                padded[..count].copy_from_slice(&self.data[..count]);
                self.data = &self.data[count..];
                (u64::from_be_bytes(padded), (count * 8) as u32)
            };
            self.buffer |= word >> self.buffered_bits;
            self.buffered_bits += bits;
        }
        (self.buffer >> (u64::BITS - CODE_BITS as u32)) as u16
    }
    fn advance(&mut self, count: u8) -> Result<()> {
        // Callers peek first and consume at most CODE_BITS. A short buffer then means EOF.
        self.buffered_bits = self
            .buffered_bits
            .checked_sub(u32::from(count))
            .ok_or_else(|| damaged("truncated Huffman stream"))?;
        self.buffer <<= count;
        Ok(())
    }
    fn read(&mut self, count: u8) -> Result<u16> {
        if count > 12 {
            let high = self.read(count - 12)?;
            return Ok((high << 12) | self.read(12)?);
        }
        let value = self.peek() >> (12 - count);
        self.advance(count)?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookahead_matches_scalar_bits_across_words_and_tails() {
        let data: Vec<u8> = (0..97).map(|i| (i * 73 + 19) as u8).collect();
        for length in 0..=data.len() {
            let data = &data[..length];
            let mut bits = Bits::new(data);
            let mut position = 0;
            loop {
                let expected = (0..12).fold(0_u16, |v, i| {
                    let bit = position + i;
                    (v << 1)
                        | data
                            .get(bit / 8)
                            .map_or(0, |b| u16::from((b >> (7 - bit % 8)) & 1))
                });
                assert_eq!(bits.peek(), expected);
                let remaining = data.len() * 8 - position;
                if remaining == 0 {
                    assert!(bits.advance(1).is_err());
                    break;
                }
                assert_eq!(bits.read(1).unwrap(), expected >> 11);
                position += 1;
            }
        }
    }

    #[test]
    fn fourteen_bit_payloads_and_wrapping_byte_recurrence() {
        let mut words = vec![0; 15];
        words[0] = 1; // zero difference = 0
        words[14] = 0x8001; // fourteen-bit difference = 1 + payload
        let table = Table::packed(&words).unwrap();
        // Prefix one and payload 10_0000_0000_0000: +8192.
        assert_eq!(table.decode(&[0xc0, 0], 1, 1, 0, 16383).unwrap(), [8192]);
        assert!(table
            .decode(&[0xc0, 0], 1, 1, 0, SAMPLE_MAX as u16)
            .is_err());
        assert!(table.decode(&[0xc0], 1, 1, 0, 16383).is_err());
        let table = Table::packed(&[1, 0x8001]).unwrap();
        // +1 then +1 wraps the byte predictor, while independent image seeds do not.
        assert_eq!(table.decode_bytes(&[0xf0], 2, 255).unwrap(), [0, 1]);
        assert!(table.decode_bytes(&[], 1, 0).is_err());
    }

    #[test]
    fn rejects_overlapping_unaligned_and_unbounded_codes() {
        assert!(Table::new(&[(0, 1), (0, 2)]).is_err());
        assert!(Table::new(&[(1, 1)]).is_err());
        assert!(Table::new(&[(4096, 1)]).is_err());
        assert!(Table::new(&[(0, 13)]).is_err());
        assert!(Table::new(&[]).is_err());
    }

    #[test]
    fn signed_differences_and_predictors_preserve_row_parity() {
        // Zero = 0, category one = 10, category two = 11.
        let table = Table::new(&[(0, 1), (2048, 2), (3072, 2)]).unwrap();
        // +1, -1, +3, -2, zero, zero, zero, zero, zero.
        let bits = "1011001111110100000";
        let mut input = vec![0; bits.len().div_ceil(8)];
        for (i, b) in bits.bytes().enumerate() {
            input[i / 8] |= (b - b'0') << (7 - i % 8);
        }
        assert_eq!(
            table.decode(&input, 3, 3, 512, SAMPLE_MAX as u16).unwrap(),
            [513, 511, 516, 510, 512, 510, 513, 511, 513]
        );
    }

    #[test]
    fn lookahead_never_accepts_missing_consumed_bits() {
        let table = Table::new(&[(0, 1)]).unwrap();
        assert_eq!(
            table.decode(&[0], 4, 2, 512, SAMPLE_MAX as u16).unwrap(),
            vec![512; 8]
        );
        assert!(table.decode(&[0], 3, 3, 512, SAMPLE_MAX as u16).is_err());
        assert!(table.decode(&[], 1, 1, 512, SAMPLE_MAX as u16).is_err());
        assert!(table.decode(&[0x80], 1, 1, 512, SAMPLE_MAX as u16).is_err());
        let table = Table::new(&[(0, 1), (2048, 1)]).unwrap();
        assert!(table.decode(&[0x80], 1, 1, 0, SAMPLE_MAX as u16).is_err());
    }
}

#[cfg(test)]
#[path = "huffman_lookup_test.rs"]
mod lookup_tests;
