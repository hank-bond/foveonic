//! Describes the Merrill image frame, or a requested rectangle of it, as a buffer with a window.

use crate::{
    image::{Sampling, View},
    nodes::sensor::calibration::EncodeParams,
    source::Result,
};

/// Whether the photograph is shown at another size than it is stored, as at
/// the Medium RAW size. A rectangle of it keeps the whole photograph's sampling.
pub(super) fn resampled(metadata: &crate::source::Metadata) -> bool {
    let extent = &metadata.record.extent;
    let [l, t, r, b] = extent.window;
    let stored = if extent.orientation.is_multiple_of(180) {
        [r - l, b - t]
    } else {
        [b - t, r - l]
    };
    stored != extent.shown()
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
    /// The whole photograph's sampling when the photograph is resampled.
    pub sampling: Option<Sampling>,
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
        let whole = View {
            crop: encode.crop,
            rotation: encode.source[2],
            extent: [encode.output[0], encode.output[1]],
            sampling: None,
        };
        let crop = whole
            .source_rectangle(output)
            .map_err(|_| "invalid Merrill preview region")?;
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
        let [x0, y0, x1, y1] = output;
        encode.output[..2].copy_from_slice(&[x1 - x0, y1 - y0]);
        let size = [right - left, bottom - top];
        let oriented = if whole.rotation.is_multiple_of(180) {
            size
        } else {
            [size[1], size[0]]
        };
        // A whole render's storage is the image frame.
        let sampling = (oriented != whole.extent).then(|| Sampling {
            crop: [
                left - frame[0],
                top - frame[1],
                right - frame[0],
                bottom - frame[1],
            ],
            extent: whole.extent,
            offset: [x0, y0],
            origin: [physical[0] - frame[0], physical[1] - frame[1]],
        });
        Ok(Self {
            sampling,
            ..Self::cut(encode, crop, physical)?
        })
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
            sampling: None,
        })
    }

    /// How the rectangle shows its part of the photograph.
    pub(super) fn view(&self) -> View {
        View {
            crop: self.encode.crop,
            rotation: self.encode.source[2],
            extent: [self.encode.output[0], self.encode.output[1]],
            sampling: self.sampling,
        }
    }

    /// Where the rectangle's first sample lies on the stored sensor.
    pub(super) fn to_native(&self) -> [[f64; 3]; 2] {
        [
            [1., 0., f64::from(self.physical[0])],
            [0., 1., f64::from(self.physical[1])],
        ]
    }
}
