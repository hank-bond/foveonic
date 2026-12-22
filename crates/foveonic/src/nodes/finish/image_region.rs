//! Copies a rectangular numerical signal on the GPU while preserving every component bit.

use crate::{
    gpu::{Context, ReadGuard},
    graph::{
        contract::{Builder, Image, In, Kind, NodeIdentity, Out, PreparedNode, Run},
        DataType, SupportRule, Window as InputWindow,
    },
    recipe::Key,
    source::Result,
};

#[derive(Clone, Copy, Debug)]
pub struct Prepared {
    source: [u32; 2],
    rect: [u32; 4],
    layout: Layout,
}

/// How the source stores a pixel.
#[derive(Clone, Copy, Debug)]
enum Layout {
    /// This many 32-bit floats.
    Floats(u32),
    /// One byte of a byte mask (`byte_mask.rs`).
    ByteMask,
}

impl Prepared {
    pub(super) fn rgb(source: [u32; 2], rect: [u32; 4]) -> Result<Self> {
        Self::new(source, rect, Layout::Floats(3))
    }

    fn new(source: [u32; 2], rect: [u32; 4], layout: Layout) -> Result<Self> {
        let components = match layout {
            Layout::Floats(components) => components,
            Layout::ByteMask => {
                if !rect[0].is_multiple_of(crate::nodes::sensor::byte_mask::PIXELS_PER_WORD) {
                    return Err("byte mask region must start on a word".into());
                }
                1
            }
        };
        if rect[0] >= rect[2]
            || rect[1] >= rect[3]
            || rect[2] > source[0]
            || rect[3] > source[1]
            || u64::from(source[0]) * u64::from(source[1])
                > u64::from(u32::MAX) / u64::from(components)
        {
            return Err("invalid numerical region geometry".into());
        }
        Ok(Self {
            source,
            rect,
            layout,
        })
    }

    pub(crate) fn input_bounds(&self) -> [u32; 4] {
        self.rect
    }

    fn with_input_bounds(self, bounds: [u32; 4]) -> Result<Self> {
        if bounds[0] > self.rect[0]
            || bounds[1] > self.rect[1]
            || bounds[2] < self.rect[2]
            || bounds[3] < self.rect[3]
        {
            return Err("numerical extraction exceeds its available input".into());
        }
        let source = [bounds[2] - bounds[0], bounds[3] - bounds[1]];
        let rect = std::array::from_fn(|i| self.rect[i] - bounds[i % 2]);
        Self::new(source, rect, self.layout)
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.rect[2] - self.rect[0], self.rect[3] - self.rect[1]]
    }

    fn key(&self) -> Key {
        let key = Key::pod(&self.source).with(&self.rect);
        match self.layout {
            Layout::Floats(components) => key.with(&components),
            Layout::ByteMask => key,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Samples(DataType);

impl Kind for Samples {
    // The copy engine moves words without interpreting the samples.
    type Element = u32;

    fn data(self) -> DataType {
        self.0
    }
}

#[derive(Clone, Copy)]
pub struct Region {
    crop: Prepared,
    samples: Samples,
    output: &'static str,
}

impl Region {
    pub(crate) fn new(
        data: DataType,
        source: [u32; 2],
        rect: [u32; 4],
        output: &'static str,
    ) -> Result<Self> {
        use crate::image::Layout::{Rgb32Float, Scalar32Float};
        let layout = match data.image_description(source).map(|d| d.layout) {
            Some(Rgb32Float) => Layout::Floats(3),
            Some(Scalar32Float) => Layout::Floats(1),
            None if data == DataType::HighlightMask => Layout::ByteMask,
            _ => return Err("a numerical region requires a float image or packed mask".into()),
        };
        Ok(Self {
            samples: Samples(data),
            crop: Prepared::new(source, rect, layout)?,
            output,
        })
    }

    pub(crate) fn rebase(&mut self, bounds: [u32; 4]) -> Result<()> {
        self.crop = self.crop.with_input_bounds(bounds)?;
        Ok(())
    }
}

impl NodeIdentity for Region {
    fn node_key(&self, _: &str) -> Key {
        self.crop
            .key()
            .slice(format!("{:?}", self.samples.0).as_bytes())
            .slice(self.output.as_bytes())
    }

    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Samples>,
    pub output: Out<Self, Samples>,
}

impl PreparedNode for Region {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Samples>;

    fn node_label(&self) -> &'static str {
        "copy numerical viewport region"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.crop.source);
        Ports {
            input: b.input(
                self.samples,
                SupportRule::Fixed(self.crop.rect),
                InputWindow::Reads,
            ),
            output: b.output(
                self.output,
                self.samples,
                foveonic_engine::Geometry::Fixed(self.crop.extent()),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut output = ctx.output(ports.output)?;
        self.crop.copy(ctx.gpu, input.buffer(), output.write());
        Ok(output)
    }
}

/// A compact RGB result keeps its bounds in the unchanged input image domain.
/// Input and output bounds are separate so a retained broad input remains usable.
#[derive(Clone, Copy, Debug, Default)]
pub struct Window {
    pub(crate) input: Option<[u32; 4]>,
    pub(crate) output: Option<[u32; 4]>,
}
impl Window {
    pub(crate) fn key(self, key: Key) -> Key {
        match self.output {
            Some(bounds) => key.with(&bounds),
            None => key,
        }
    }

    pub(crate) fn geometry(self) -> foveonic_engine::Geometry {
        use foveonic_engine::Geometry::{Fixed, Inherited};
        self.output
            .map_or(Inherited, |[l, t, r, b]| Fixed([r - l, b - t]))
    }

    pub(crate) fn map_view(
        self,
        extent: [u32; 2],
        view: Option<crate::image::View>,
    ) -> Result<Option<crate::image::View>> {
        Ok(match self.crop(extent)? {
            Some(crop) => view.map(|view| map_view(view, crop.input_bounds())),
            None => view,
        })
    }

    pub(crate) fn crop(self, extent: [u32; 2]) -> Result<Option<Prepared>> {
        let Some(output) = self.output else {
            return Ok(None);
        };
        let input = self.input.unwrap_or([0, 0, extent[0], extent[1]]);
        if input[2] - input[0] != extent[0]
            || input[3] - input[1] != extent[1]
            || output[0] < input[0]
            || output[1] < input[1]
            || output[2] > input[2]
            || output[3] > input[3]
        {
            return Err("regional RGB output exceeds its available input".into());
        }
        if output == input {
            return Ok(None);
        }
        Prepared::rgb(extent, std::array::from_fn(|i| output[i] - input[i % 2])).map(Some)
    }
}

/// Keep framing inside the newly available storage. A useful crop retains its
/// oriented output dimensions when removing only its surrounding support.
pub(crate) fn map_view(mut view: crate::image::View, bounds: [u32; 4]) -> crate::image::View {
    let original = view.crop;
    if let Some(sampling) = &mut view.sampling {
        sampling.origin = [
            sampling.origin[0] + bounds[0],
            sampling.origin[1] + bounds[1],
        ];
    }
    view.crop = [
        original[0].max(bounds[0]).min(bounds[2]) - bounds[0],
        original[1].max(bounds[1]).min(bounds[3]) - bounds[1],
        original[2].max(bounds[0]).min(bounds[2]) - bounds[0],
        original[3].max(bounds[1]).min(bounds[3]) - bounds[1],
    ];
    if original[0] < bounds[0]
        || original[1] < bounds[1]
        || original[2] > bounds[2]
        || original[3] > bounds[3]
    {
        let extent = [view.crop[2] - view.crop[0], view.crop[3] - view.crop[1]];
        view.extent = if view.rotation.is_multiple_of(180) {
            extent
        } else {
            [extent[1], extent[0]]
        };
    }
    view
}

#[cfg(test)]
pub(crate) fn apply(gpu: &Context, input: &ReadGuard, prepared: &Prepared) -> Result<ReadGuard> {
    if input.size() != prepared.bytes(prepared.source) {
        return Err("numerical region input geometry mismatch".into());
    }
    let mut output = gpu.output_storage(
        "Regional numerical signal",
        prepared.bytes(prepared.extent()),
    )?;
    prepared.copy(gpu, input, output.write());
    Ok(output)
}

impl Prepared {
    fn row_bytes(&self, width: u32) -> u64 {
        match self.layout {
            Layout::Floats(components) => {
                u64::from(width) * u64::from(components) * size_of::<f32>() as u64
            }
            Layout::ByteMask => crate::nodes::sensor::byte_mask::row_bytes(width),
        }
    }

    #[cfg(test)]
    fn bytes(&self, [width, height]: [u32; 2]) -> u64 {
        self.row_bytes(width) * u64::from(height)
    }

    pub(super) fn copy(
        &self,
        gpu: &Context,
        input: &ReadGuard,
        output: crate::gpu::WriteGuard<'_>,
    ) {
        let [width, height] = self.extent();
        let source_row = self.row_bytes(self.source[0]);
        let row_bytes = self.row_bytes(width);
        // Packed masks always start on a word, including after rebasing.
        let left = self.row_bytes(self.rect[0]);
        gpu.copy_ranges(
            input,
            output,
            (0..height).map(|y| {
                [
                    u64::from(y + self.rect[1]) * source_row + left,
                    u64::from(y) * row_bytes,
                    row_bytes,
                ]
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_output_uses_available_storage_coordinates() {
        let window = Window {
            input: Some([96, 64, 192, 144]),
            output: Some([103, 69, 182, 141]),
        };
        let crop = window.crop([96, 80]).unwrap().unwrap();
        assert_eq!(crop.extent(), [79, 72]);
        assert_eq!(crop.input_bounds(), [7, 5, 86, 77]);
        assert!(window.crop([100, 80]).is_err());
        assert!(Window {
            output: Some([90, 69, 182, 141]),
            ..window
        }
        .crop([96, 80])
        .is_err());
    }

    #[test]
    fn extraction_rebases_against_a_broader_backing() {
        let full = Prepared::rgb([300, 200], [100, 80, 180, 140]).unwrap();
        assert_eq!(full.input_bounds(), [100, 80, 180, 140]);
        let compact = full.with_input_bounds([96, 64, 192, 144]).unwrap();
        assert_eq!(compact.input_bounds(), [4, 16, 84, 76]);
        assert!(full.with_input_bounds([101, 64, 192, 144]).is_err());
    }

    #[test]
    fn a_byte_mask_region_stays_a_byte_mask_when_rebased() {
        let region = Prepared::new([64, 20], [8, 2, 40, 10], Layout::ByteMask).unwrap();
        let floats = Prepared::new([64, 20], [8, 2, 40, 10], Layout::Floats(1)).unwrap();
        assert_ne!(region.key(), floats.key());
        let rebased = region.with_input_bounds([4, 0, 48, 12]).unwrap();
        assert_eq!(
            rebased.key(),
            Prepared::new([44, 12], [4, 2, 36, 10], Layout::ByteMask)
                .unwrap()
                .key()
        );
        assert!(region.with_input_bounds([2, 0, 48, 12]).is_err());
    }

    #[test]
    #[ignore = "gpu"]
    fn offset_regions_preserve_rgb_and_scalar_sample_bits() {
        let gpu = Context::test();
        let source = [7, 5];
        for (data, channels) in [(DataType::CorrectedSensorRgb, 3), (DataType::Monochrome, 1)] {
            let words: Vec<u32> = (0..35 * channels).map(|i| 0x7fc0_0000 | i as u32).collect();
            let input = gpu.upload("Distinct sample bits", &words).unwrap();
            let region = Region::new(data, source, [2, 1, 6, 4], "test.region").unwrap();
            let output = crate::graph::contract::run_for_test(
                gpu.executor(),
                "ImageRegion",
                &region,
                source,
                &[&input],
                &mut Default::default(),
            )
            .unwrap();
            let expected: Vec<u32> = words
                .chunks_exact(7 * channels)
                .skip(1)
                .take(3)
                .flat_map(|row| &row[2 * channels..6 * channels])
                .copied()
                .collect();
            assert_eq!(
                output.buffer().size(),
                (4 * 3 * channels * size_of::<u32>()) as u64
            );
            assert_eq!(
                gpu.readback(output.buffer()).unwrap(),
                bytemuck::cast_slice::<_, u8>(&expected)
            );
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn a_byte_mask_region_keeps_each_pixels_value() {
        use crate::nodes::sensor::byte_mask;
        let gpu = Context::test();
        let source = [13, 5];
        let values: Vec<u32> = (0..13 * 5).map(|i| i * 37 % 256).collect();
        let input = gpu
            .upload("Byte mask", &byte_mask::pack(&values, source))
            .unwrap();
        let region =
            Region::new(DataType::HighlightMask, source, [4, 1, 13, 4], "test.mask").unwrap();
        let output = crate::graph::contract::run_for_test(
            gpu.executor(),
            "ImageRegion",
            &region,
            source,
            &[&input],
            &mut Default::default(),
        )
        .unwrap();
        let expected: Vec<u32> = (1..4)
            .flat_map(|y| (4..13).map(move |x| y * 13 + x))
            .map(|i| values[i as usize])
            .collect();
        assert_eq!(
            byte_mask::unpack(&gpu.readback(output.buffer()).unwrap(), [9, 3]),
            expected
        );
        assert!(Region::new(DataType::HighlightMask, source, [2, 1, 13, 4], "test.mask").is_err());
    }

    #[test]
    fn removing_support_preserves_the_useful_oriented_view() {
        for rotation in [0, 90, 180, 270] {
            let extent = if rotation % 180 == 0 {
                [79, 72]
            } else {
                [72, 79]
            };
            let view = crate::image::View {
                sampling: None,
                crop: [103, 69, 182, 141],
                rotation,
                extent,
            };
            let mapped = map_view(view, [96, 64, 192, 144]);
            assert_eq!(mapped.crop, [7, 5, 86, 77]);
            assert_eq!(mapped.extent, extent);
            assert_eq!(mapped.rotation, rotation);
        }
    }
}
