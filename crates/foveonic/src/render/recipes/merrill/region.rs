//! Describes the Merrill image frame, or a requested rectangle of it, as a buffer with a window.

use crate::{nodes::sensor::calibration::EncodeParams, source::Result};

pub(in crate::render) fn available(metadata: &crate::source::Metadata) -> bool {
    crate::nodes::sensor::calibration::encode(metadata, crate::color_space::ColorSpace::Srgb)
        .is_ok_and(|params| {
            let [l, t, r, b] = params.crop;
            let extent = if params.source[2].is_multiple_of(180) {
                [r - l, b - t]
            } else {
                [b - t, r - l]
            };
            params.output[..2] == extent
        })
}

// The ordinary sharpening signal reads one neighboring pixel and suppresses
// two border pixels. Keep four pixels so the requested view never sees that edge.
pub(super) const FINISH_SUPPORT: u32 = 4;

/// A rectangle of the image frame and the window shown from it.
pub(super) struct Prepared {
    pub physical: [u32; 4],
    pub encode: EncodeParams,
    /// The photograph's part of the rectangle, separate from its displayed crop.
    pub rgb_bounds: [u32; 4],
}
impl Prepared {
    /// The whole image frame, showing the photograph.
    pub(super) fn whole(encode: EncodeParams, frame: [u32; 4]) -> Result<Self> {
        Self::cut(encode, encode.crop, frame)
    }

    /// Keep `support` native pixels of filter context around the request,
    /// aligned outward to `alignment` from the frame's corner and never
    /// leaving the frame.
    pub(super) fn new(
        mut encode: EncodeParams,
        frame: [u32; 4],
        output: [u32; 4],
        support: u32,
        alignment: u32,
    ) -> Result<Self> {
        let [left, top, right, bottom] = encode.crop;
        let [x0, y0, x1, y1] = output;
        if x0 >= x1 || y0 >= y1 || x1 > encode.output[0] || y1 > encode.output[1] {
            return Err("invalid Merrill preview region".into());
        }
        let native = [right - left, bottom - top];
        let oriented = if encode.source[2].is_multiple_of(180) {
            native
        } else {
            [native[1], native[0]]
        };
        if encode.output[..2] != oriented {
            return Err("Merrill regional preview requires native output dimensions".into());
        }
        let crop = match encode.source[2] {
            0 => [left + x0, top + y0, left + x1, top + y1],
            90 => [left + y0, bottom - x1, left + y1, bottom - x0],
            180 => [right - x1, bottom - y1, right - x0, bottom - y0],
            270 => [right - y1, top + x0, right - y0, top + x1],
            _ => return Err("invalid Merrill preview rotation".into()),
        };
        if frame[0] > left || frame[1] > top || frame[2] < right || frame[3] < bottom {
            return Err("Merrill image frame does not contain the photograph".into());
        }
        let physical = std::array::from_fn(|edge| {
            let origin = frame[edge % 2];
            if edge < 2 {
                origin
                    + (crop[edge].saturating_sub(support).max(origin) - origin) / alignment
                        * alignment
            } else {
                let reach = crop[edge].saturating_add(support).min(frame[edge]) - origin;
                (origin + reach.div_ceil(alignment).saturating_mul(alignment)).min(frame[edge])
            }
        });
        encode.output[..2].copy_from_slice(&[x1 - x0, y1 - y0]);
        Self::cut(encode, crop, physical)
    }

    /// Describe `physical` as a buffer of its own that shows `crop`.
    fn cut(mut encode: EncodeParams, crop: [u32; 4], physical: [u32; 4]) -> Result<Self> {
        let [left, top, right, bottom] = encode.crop;
        if (0..2).any(|axis| {
            physical[axis] > crop[axis]
                || physical[axis + 2] < crop[axis + 2]
                || physical[axis + 2] > encode.source[axis]
        }) {
            return Err("Merrill rectangle does not contain its window".into());
        }
        encode.source[..2].copy_from_slice(&[physical[2] - physical[0], physical[3] - physical[1]]);
        encode.crop = std::array::from_fn(|i| crop[i] - physical[i % 2]);
        let rgb_bounds = [
            left.max(physical[0]) - physical[0],
            top.max(physical[1]) - physical[1],
            right.min(physical[2]) - physical[0],
            bottom.min(physical[3]) - physical[1],
        ];
        Ok(Self {
            physical,
            encode,
            rgb_bounds,
        })
    }

    /// Where the rectangle's first sample lies on the stored sensor.
    pub(super) fn to_native(&self) -> [[f64; 3]; 2] {
        [
            [1., 0., f64::from(self.physical[0])],
            [0., 1., f64::from(self.physical[1])],
        ]
    }
}
