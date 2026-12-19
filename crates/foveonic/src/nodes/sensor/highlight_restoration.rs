//! Preserves native highlight evidence and reconstructs saturated RGB through directional interpolation.

use crate::gpu::shader::sensor::{
    highlight_evidence as evidence, highlight_restoration as restoration,
};
use crate::graph::{
    contract::{Builder, Clipping, Image, In, Mask, Out, PreparedNode, Returned, Run, Sensor},
    SupportRule::Global,
    Window::Whole,
};
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    profile::Profile,
    recipe::Key,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
// Thresholds are linear sensor-code levels before normalization.
const CLIPPING_CEILING: f32 = 14000.;
const GREEN_MASK_LEVEL: f32 = 13000.;
const MINIMUM_CAMERA_LEVEL: f32 = 5000.;
const DIRECTIONAL_GREEN_DIFFERENCE: f32 = 9000.;
const NEUTRALIZATION_START: f32 = 11000.;
const NEUTRALIZATION_SPAN: f32 = 3500.;
const WORK_FLOATS_PER_PIXEL: u64 = 7;
// These tags are shared by the directional and channel-extension shaders.
const DIRECTIONAL_ONLY: u32 = 0;
const CHANNEL_EXTENSION: u32 = 1;
const CHANNEL_LIMITS_ONLY: u32 = 2;
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Params {
    shape: [u32; 4],
    rectangle: [u32; 4],
    gains: [f32; 4],
    thresholds: [f32; 4],
    neutralization: [f32; 4],
    ceilings: [f32; 4],
    controls: [u32; 4],
}
#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    matrix: Vec<[f32; 2]>,
}

impl Prepared {
    pub(crate) fn new(
        extent: [u32; 2],
        rectangle: [u32; 4],
        normalization: f32,
        gains: [f32; 3],
        matrix: [f64; 9],
    ) -> Result<Self> {
        let [w, h] = extent;
        let [left, top, right, bottom] = rectangle;
        if w < 5
            || h < 5
            || left < 1
            || top < 1
            || right >= w
            || bottom >= h
            || left >= right
            || top >= bottom
            || !normalization.is_finite()
            || normalization <= 0.
            || gains.iter().any(|v| !v.is_finite() || *v <= 0.)
            || matrix.iter().any(|v| !v.is_finite())
        {
            return Err("unsupported directional highlight controls".into());
        }
        let inverse = reference_inverse(matrix)?;
        let coefficients = matrix
            .into_iter()
            .chain(inverse.map(f64::from))
            .map(|v| {
                let high = v as f32;
                [high, (v - f64::from(high)) as f32]
            })
            .collect();
        Ok(Self {
            params: Params {
                shape: [w, h, w * h, DIRECTIONAL_ONLY],
                rectangle,
                gains: [gains[0], gains[1], gains[2], normalization],
                thresholds: [
                    CLIPPING_CEILING / normalization,
                    (GREEN_MASK_LEVEL / normalization) * gains[1],
                    MINIMUM_CAMERA_LEVEL / normalization,
                    DIRECTIONAL_GREEN_DIFFERENCE / normalization,
                ],
                ceilings: [CLIPPING_CEILING / normalization; 4],
                neutralization: [
                    NEUTRALIZATION_START / normalization,
                    NEUTRALIZATION_SPAN / normalization,
                    CLIPPING_CEILING / normalization,
                    0.,
                ],
                controls: [0; 4],
            },
            matrix: coefficients,
        })
    }
    /// Select channel-specific clipping and its optional spatial color inference.
    /// The flag describes numerical behavior rather than a camera family.
    pub(crate) fn with_channel_limits(
        mut self,
        ceilings: [f32; 3],
        green_level: f32,
        extend: bool,
    ) -> Result<Self> {
        if ceilings.iter().any(|v| !v.is_finite() || *v <= 0.)
            || !green_level.is_finite()
            || green_level <= 0.
        {
            return Err("invalid channel highlight limits".into());
        }
        self.params.shape[3] = if extend {
            CHANNEL_EXTENSION
        } else {
            CHANNEL_LIMITS_ONLY
        };
        self.params.ceilings[..3].copy_from_slice(&ceilings);
        self.params.thresholds[1] = green_level * self.params.gains[1];
        Ok(self)
    }
    pub(crate) fn has_recovery_mask(&self) -> bool {
        self.params.shape[3] != DIRECTIONAL_ONLY
    }
    fn extends_channels(&self) -> bool {
        self.params.shape[3] == CHANNEL_EXTENSION
    }
    /// The masks alone would underestimate the work planes, uploads and
    /// color cells needed to restore RGB.
    pub(crate) fn allocation(&self) -> Option<crate::render::allocation::GpuAllocation> {
        use crate::render::allocation::{image_bytes, uploaded_bytes, GpuAllocation};
        let extent = self.extent();
        let masks = 1 + u64::from(self.has_recovery_mask());
        let outputs = image_bytes(extent, 3)?
            .checked_add(masks.checked_mul(super::byte_mask::bytes(extent))?)?;
        let mut temporary = image_bytes(extent, 1)?
            .checked_mul(WORK_FLOATS_PER_PIXEL)?
            .checked_add(uploaded_bytes::<Params>(1)?)?
            .checked_add(uploaded_bytes::<[f32; 2]>(self.matrix.len())?)?;
        if self.has_recovery_mask() {
            temporary = temporary.checked_add(super::dynamic_range::temporary_bytes(
                extent,
                self.extends_channels(),
            ))?;
        }
        GpuAllocation::new(outputs, temporary)
    }
    /// Numerical RGB and original recovery evidence share one padded grid.
    /// Native detection coverage prevents pooled boundaries from widening.
    pub(crate) fn on_grid(mut self, grid: crate::render::WorkingGrid) -> Result<Self> {
        if grid.native != self.extent() {
            return Err("highlight restoration working grid differs from source".into());
        }
        let [w, h] = grid.extent;
        let mut rectangle = grid.bounds(self.params.rectangle);
        rectangle[0] = rectangle[0].max(1).min(w - 2);
        rectangle[1] = rectangle[1].max(1).min(h - 2);
        rectangle[2] = rectangle[2].max(rectangle[0] + 1).min(w - 1);
        rectangle[3] = rectangle[3].max(rectangle[1] + 1).min(h - 1);
        self.params.shape[..3].copy_from_slice(&[w, h, w * h]);
        self.params.rectangle = rectangle;
        self.params.controls[0] = 1;
        Ok(self)
    }
    pub(crate) fn requires_evidence(&self) -> bool {
        self.params.controls[0] != 0
    }

    pub(crate) fn evidence(&self, grid: crate::nodes::sensor::pool::Prepared) -> Result<Evidence> {
        if self.extent() != grid.extent() || !grid.valid_output_geometry() {
            return Err("highlight evidence grid differs from native source".into());
        }
        Ok(Evidence {
            params: self.params,
            matrix: self.matrix.clone(),
            grid,
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params).slice(&self.matrix)
    }
}

/// A compact recovery control, separate from the numerical camera image.
#[derive(Clone, Debug)]
pub struct Evidence {
    params: Params,
    matrix: Vec<[f32; 2]>,
    grid: crate::nodes::sensor::pool::Prepared,
}

pub(crate) const EVIDENCE_BYTES_PER_CELL: u64 = 32;

impl Evidence {
    fn row_bytes(&self) -> u64 {
        if self.grid.largest_cell_area() <= 65_536 {
            return 0;
        }
        u64::from(self.grid.logical_extent()[0]) * u64::from(self.grid.extent()[1]) * 48
    }

    pub(crate) fn scratch_bytes(&self) -> u64 {
        self.row_bytes()
            + (size_of::<Params>() + size_of_val(&self.grid) + size_of_val(self.matrix.as_slice()))
                as u64
    }

    pub(crate) fn grid(&self) -> crate::nodes::sensor::pool::Prepared {
        self.grid
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params).with(&self.grid).slice(&self.matrix)
    }
    pub(crate) fn apply(
        &self,
        gpu: &Context,
        input: &ReadGuard,
        profile: &mut Profile,
    ) -> Result<ReadGuard> {
        let native = self.grid.extent();
        if input.size() != u64::from(native[0]) * u64::from(native[1]) * 12 {
            return Err("highlight evidence source geometry mismatch".into());
        }
        let [w, h] = self.grid.output_extent();
        let mut output = gpu.storage(
            "Pooled original highlight evidence",
            u64::from(w) * u64::from(h) * EVIDENCE_BYTES_PER_CELL,
        )?;
        let params = gpu.uniform(&self.params)?;
        let grid = gpu.uniform(&self.grid)?;
        let matrix = gpu.upload("Highlight evidence camera matrices", &self.matrix)?;
        let [logical_width, logical_height] = self.grid.logical_extent();
        // Large native cells need bounded per-invocation work. Ordinary cells
        // keep the single pass. Large cells retain ordered row and column means.
        let rows_bytes = self.row_bytes();
        let mut trace = gpu.trace(profile.mode.gpu(), if rows_bytes != 0 { 2 } else { 1 });
        if rows_bytes != 0 {
            let mut rows = gpu.storage("Original highlight evidence rows", rows_bytes)?;
            gpu.dispatch(
                evidence::HIGHLIGHT_EVIDENCE_ROWS,
                &mut [
                    (0, Read(input)),
                    (1, Read(&params)),
                    (2, Read(&matrix)),
                    (4, Write(rows.write())),
                    (9, Read(&grid)),
                ],
                [logical_width.div_ceil(8), native[1].div_ceil(8)],
                &mut trace,
            );
            gpu.dispatch(
                evidence::HIGHLIGHT_EVIDENCE_COLUMNS,
                &mut [
                    (1, Read(&params)),
                    (4, Write(output.write())),
                    (9, Read(&grid)),
                    (11, Read(&rows)),
                ],
                [logical_width.div_ceil(8), logical_height.div_ceil(8)],
                &mut trace,
            );
        } else {
            gpu.dispatch(
                evidence::HIGHLIGHT_EVIDENCE,
                &mut [
                    (0, Read(input)),
                    (1, Read(&params)),
                    (2, Read(&matrix)),
                    (4, Write(output.write())),
                    (9, Read(&grid)),
                ],
                [logical_width.div_ceil(8), logical_height.div_ceil(8)],
                &mut trace,
            );
        }
        gpu.finish_trace(&trace, profile)?;
        Ok(output)
    }
}
fn reference_inverse(matrix: [f64; 9]) -> Result<[f32; 9]> {
    // This helper deliberately narrows first and eliminates without row pivoting.
    let mut rows: [[f32; 6]; 3] = std::array::from_fn(|y| {
        std::array::from_fn(|x| {
            if x < 3 {
                matrix[y * 3 + x] as f32
            } else {
                u32::from(x - 3 == y) as f32
            }
        })
    });
    for pivot in 0..3 {
        let denominator = rows[pivot][pivot];
        for v in &mut rows[pivot] {
            *v /= denominator;
        }
        for y in 0..3 {
            if y == pivot {
                continue;
            }
            let factor = rows[y][pivot] / rows[pivot][pivot];
            let pivot_row = rows[pivot];
            for (x, value) in rows[y].iter_mut().enumerate() {
                *value = (-factor).mul_add(pivot_row[x], *value);
            }
        }
    }
    let result = std::array::from_fn(|i| rows[i / 3][i % 3 + 3]);
    if result.iter().any(|v| !v.is_finite()) {
        return Err("invalid source highlight neutralization inverse".into());
    }
    Ok(result)
}

pub(crate) struct ClippingInputs {
    pub controls: In<Ports, Clipping>,
    pub unfiltered: In<Ports, Sensor>,
}

pub(crate) struct Ports {
    pub input: In<Self, Sensor>,
    pub clipping: Option<ClippingInputs>,
    pub rgb: Out<Self, Sensor>,
    pub mask: Out<Self, Mask>,
    pub flags: Option<Out<Self, Mask>>,
}

pub(crate) struct Output {
    rgb: Image<Sensor>,
    mask: Image<Mask>,
    recovery_mask: Option<Image<Mask>>,
}

impl Returned for Output {
    fn visit(self, mut f: impl FnMut(crate::graph::contract::Product)) {
        self.rgb.visit(&mut f);
        self.mask.visit(&mut f);
        if let Some(flags) = self.recovery_mask {
            flags.visit(f);
        }
    }
}

impl crate::graph::contract::NodeIdentity for Prepared {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.key()
    }
    fn account_node(&self, _bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        None
    }
}

impl PreparedNode for Prepared {
    fn node_label(&self) -> &'static str {
        "restore directional highlights"
    }
    type Ports = Ports;
    type Output = Output;

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        Ports {
            rgb: builder.output("highlight-restoration.rgb", Sensor, Inherited),
            mask: builder.output("highlight-restoration.mask", Mask, Inherited),
            flags: self
                .has_recovery_mask()
                .then(|| builder.output("highlight-restoration.recovery-flags", Mask, Inherited)),
            input: builder.input(Sensor, Global, Whole),
            clipping: self.requires_evidence().then(|| ClippingInputs {
                controls: builder.input(Clipping, Global, Whole),
                unfiltered: builder.input(Sensor, Global, Whole),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Output> {
        if ctx.extent != self.extent() {
            return Err("highlight restoration extent does not match its input".into());
        }
        let [w, h] = self.extent();
        let cells = u64::from(w) * u64::from(h);
        let source = ctx.read(ports.input);
        if !source.matches_grid(Sensor, ctx.extent) {
            return Err("highlight RGB geometry mismatch".into());
        }
        let input = source.buffer();
        let (evidence, unfiltered) = if let Some(c) = ports.clipping {
            let evidence = ctx.read(c.controls);
            let original = ctx.read(c.unfiltered);
            if !evidence.matches_grid(Clipping, ctx.extent)
                || !original.matches_grid(Sensor, ctx.extent)
            {
                return Err("highlight clipping evidence geometry mismatch".into());
            }
            (evidence.buffer(), original.buffer())
        } else {
            (input, input)
        };
        let gpu = ctx.gpu;
        let params = gpu.uniform(&self.params)?;
        let matrix = gpu.upload("Highlight camera matrices", &self.matrix)?;
        // One RGB work plane and four scalar classifications share one allocation.
        let mut work = gpu.storage(
            "Directional highlight work",
            cells * WORK_FLOATS_PER_PIXEL * size_of::<f32>() as u64,
        )?;
        let mut rgb = ctx.zeroed(ports.rgb, "Restored RGB")?;
        // Coverage and flags use atomic OR on packed bytes.
        let mut mask = ctx.zeroed(ports.mask, "Highlight green mask")?;
        let mut trace = gpu.trace(ctx.profile.mode.gpu(), 3);
        let recovery_mask = if let Some(flags) = ports.flags {
            Some(super::dynamic_range::prepare(
                ctx,
                input,
                evidence,
                unfiltered,
                &params,
                &matrix,
                &mut work,
                &mut mask,
                flags,
                self.extends_channels(),
            )?)
        } else {
            gpu.dispatch(
                restoration::HIGHLIGHT_PREPARE,
                &mut [
                    (0, Read(input)),
                    (1, Read(&params)),
                    (2, Read(&matrix)),
                    (3, Write(work.write())),
                    (5, Write(mask.write())),
                    (8, Read(evidence)),
                    (10, Read(unfiltered)),
                ],
                [w.div_ceil(8), h.div_ceil(8)],
                &mut trace,
            );
            None
        };
        gpu.dispatch(
            restoration::HIGHLIGHT_CLASSIFY,
            &mut [
                (0, Read(input)),
                (1, Read(&params)),
                (3, Write(work.write())),
                (8, Read(evidence)),
                (10, Read(unfiltered)),
            ],
            [w.div_ceil(8), h.div_ceil(8)],
            &mut trace,
        );
        gpu.dispatch(
            restoration::HIGHLIGHT_FINISH,
            &mut [
                (0, Read(input)),
                (1, Read(&params)),
                (2, Read(&matrix)),
                (3, Read(&work)),
                (4, Write(rgb.write())),
                (8, Read(evidence)),
                (10, Read(unfiltered)),
            ],
            [w.div_ceil(8), h.div_ceil(8)],
            &mut trace,
        );
        gpu.finish_trace(&trace, ctx.profile)?;
        Ok(Output {
            rgb,
            mask,
            recovery_mask,
        })
    }
}

#[cfg(test)]
#[path = "highlight_restoration_test.rs"]
mod tests;
