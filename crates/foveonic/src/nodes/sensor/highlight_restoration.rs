//! Preserves native highlight evidence and reconstructs saturated RGB through directional interpolation.

use super::{dynamic_range::Recovery, pool::Prepared as BlockGrid};
use crate::graph::{
    contract::{
        Builder, Clipping, Image, In,
        InitialContents::{Unspecified, Zeroed},
        Mask, Out, PreparedNode, Returned, Run, Sensor, Slot, TableSlot, UniformSlot,
    },
    SupportRule::Global,
    Window::Whole,
};
use crate::{
    recipe::{Key, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod restoration {
    use super::Params;
    crate::gpu::bindings!(sensor::highlight_restoration);
}
mod evidence {
    use super::{BlockGrid, Params};
    crate::gpu::bindings!(sensor::highlight_evidence);
}

// Thresholds are linear sensor-code levels before normalization.
const CLIPPING_CEILING: f32 = 14000.;
const GREEN_MASK_LEVEL: f32 = 13000.;
const MINIMUM_CAMERA_LEVEL: f32 = 5000.;
const DIRECTIONAL_GREEN_DIFFERENCE: f32 = 9000.;
const NEUTRALIZATION_START: f32 = 11000.;
const NEUTRALIZATION_SPAN: f32 = 3500.;
const WORK_FLOATS_PER_PIXEL: usize = 7;
// These tags are shared by the directional and channel-extension shaders.
const DIRECTIONAL_ONLY: u32 = 0;
const CHANNEL_EXTENSION: u32 = 1;
const CHANNEL_LIMITS_ONLY: u32 = 2;
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Params {
    pub(super) shape: [u32; 4],
    pub(super) rectangle: [u32; 4],
    pub(super) gains: [f32; 4],
    pub(super) thresholds: [f32; 4],
    pub(super) neutralization: [f32; 4],
    pub(super) ceilings: [f32; 4],
    pub(super) controls: [u32; 4],
}
#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    matrix: Shared<[f32; 2]>,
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
            .collect::<Vec<_>>()
            .into();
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
    fn has_recovery_mask(&self) -> bool {
        self.params.shape[3] != DIRECTIONAL_ONLY
    }
    fn extends_channels(&self) -> bool {
        self.params.shape[3] == CHANNEL_EXTENSION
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

    pub(crate) fn evidence(&self, grid: BlockGrid) -> Result<Evidence> {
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
        Key::pod(&self.params).with_shared(&self.matrix)
    }
}

/// A compact recovery control, separate from the numerical camera image.
#[derive(Clone, Debug)]
pub struct Evidence {
    params: Params,
    matrix: Shared<[f32; 2]>,
    grid: BlockGrid,
}

pub(crate) const EVIDENCE_BYTES_PER_CELL: u64 = 32;

impl Evidence {
    fn row_grid(&self) -> Option<[u32; 2]> {
        const MAX_CELL_AREA: u64 = 65_536;
        (self.grid.largest_cell_area() > MAX_CELL_AREA)
            .then(|| [self.grid.logical_extent()[0], self.grid.extent()[1]])
    }

    pub(crate) fn grid(&self) -> BlockGrid {
        self.grid
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .with(&self.grid)
            .with_shared(&self.matrix)
    }
}

type EvidenceRow = [[f32; 4]; 3];
pub(crate) struct EvidencePorts {
    pub input: In<Self, Sensor>,
    pub output: Out<Self, Clipping>,
    params: UniformSlot<Self, Params>,
    grid: UniformSlot<Self, BlockGrid>,
    matrix: TableSlot<Self, [f32; 2]>,
    rows: Option<([u32; 2], Slot<Self, EvidenceRow>)>,
}

impl crate::graph::contract::NodeIdentity for Evidence {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }
    fn account_node(&self, bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        self.matrix.account(bytes);
        Some(())
    }
}

impl PreparedNode for Evidence {
    const DECLARES_SCRATCH: bool = true;
    type Ports = EvidencePorts;
    type Output = Image<Clipping>;
    fn node_label(&self) -> &'static str {
        "pool original highlight evidence"
    }
    fn describe_ports(&self, b: &mut Builder<EvidencePorts>) -> EvidencePorts {
        b.require_extent(self.grid.extent());
        EvidencePorts {
            input: b.input(Sensor, Global, Whole),
            output: b.output(
                "highlight-restoration.evidence",
                Clipping,
                Fixed(self.grid.output_extent()),
            ),
            params: b.uniform(),
            grid: b.uniform(),
            matrix: b.table_slot("Highlight evidence camera matrices", self.matrix.len()),
            rows: self.row_grid().map(|extent| {
                let rows = b.plane(
                    "Original highlight evidence rows",
                    Unspecified,
                    Fixed(extent),
                );
                (extent, rows)
            }),
        }
    }
    fn execute(&self, ctx: &mut Run<EvidencePorts>, ports: EvidencePorts) -> Result<Self::Output> {
        let pixels = ctx.read(ports.input).binding();
        let mut output = ctx.output(ports.output)?;
        let params = ctx.upload_uniform(ports.params, &self.params)?;
        let grid = ctx.upload_uniform(ports.grid, &self.grid)?;
        let matrix = ctx.upload_declared(ports.matrix, &self.matrix)?;
        let logical = self.grid.logical_extent();
        // Bound per-invocation work for large cells while retaining the ordered row and column means.
        if let Some((extent, rows)) = ports.rows {
            let mut rows = ctx.acquire(rows)?.flatten();
            evidence::HighlightEvidenceRows {
                pixels,
                p: &params,
                matrix: matrix.binding(),
                output: rows.write(),
                blocks: &grid,
            }
            .dispatch_over(ctx.gpu, extent);
            evidence::HighlightEvidenceColumns {
                p: &params,
                output: output.binding(),
                blocks: &grid,
                row_evidence: rows.read(),
            }
            .dispatch_over(ctx.gpu, logical);
        } else {
            evidence::HighlightEvidence {
                pixels,
                p: &params,
                matrix: matrix.binding(),
                output: output.binding(),
                blocks: &grid,
            }
            .dispatch_over(ctx.gpu, logical);
        }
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
    recovery: Option<Recovery>,
    params: UniformSlot<Self, Params>,
    matrix: TableSlot<Self, [f32; 2]>,
    work: Slot<Self, [f32; WORK_FLOATS_PER_PIXEL]>,
}

impl Ports {
    pub(crate) fn flags(&self) -> Option<&Out<Self, Mask>> {
        self.recovery.as_ref().map(|recovery| &recovery.flags)
    }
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
        self.recovery_mask.visit(f);
    }
}

impl crate::graph::contract::NodeIdentity for Prepared {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.key()
    }
    fn account_node(&self, bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        self.matrix.account(bytes);
        Some(())
    }
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "restore directional highlights"
    }
    type Ports = Ports;
    type Output = Output;

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        let extent = self.extent();
        builder.require_extent(extent);
        let rgb = builder.output("highlight-restoration.rgb", Sensor, Inherited);
        let mask = builder.output("highlight-restoration.mask", Mask, Inherited);
        builder.always_written(&rgb);
        builder.always_written(&mask);
        Ports {
            rgb,
            mask,
            recovery: self.has_recovery_mask().then(|| {
                let flags = builder.output("highlight-restoration.recovery-flags", Mask, Inherited);
                builder.always_written(&flags);
                Recovery::declare(builder, flags, extent, self.extends_channels())
            }),
            params: builder.uniform(),
            matrix: builder.table_slot("Highlight camera matrices", self.matrix.len()),
            // One RGB work plane and four scalar classifications share one allocation.
            work: builder.plane("Directional highlight work", Zeroed, Inherited),
            input: builder.input(Sensor, Global, Whole),
            clipping: self.requires_evidence().then(|| ClippingInputs {
                controls: builder.input(Clipping, Global, Whole),
                unfiltered: builder.input(Sensor, Global, Whole),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Output> {
        let pixels = ctx.read(ports.input).binding();
        let (evidence, unfiltered) = if let Some(c) = ports.clipping {
            (
                ctx.read(c.controls).binding().flatten(),
                ctx.read(c.unfiltered).binding(),
            )
        } else {
            // The shader skips evidence reads when clipping inputs are absent.
            (pixels, pixels)
        };
        let p = &ctx.upload_uniform(ports.params, &self.params)?;
        let table = ctx.upload_declared(ports.matrix, &self.matrix)?;
        let matrix = table.binding();
        let mut work = ctx.acquire(ports.work)?.flatten();
        let mut rgb = ctx.zeroed(ports.rgb, "Restored RGB")?;
        // Coverage and flags use atomic OR on packed bytes.
        let mut mask = ctx.zeroed(ports.mask, "Highlight green mask")?;
        let recovery_mask = if let Some(recovery) = ports.recovery {
            Some(recovery.prepare(
                ctx, pixels, evidence, unfiltered, p, matrix, &mut work, &mut mask,
            )?)
        } else {
            restoration::HighlightPrepare {
                pixels,
                p,
                matrix,
                work: work.write(),
                green_mask: mask.binding(),
                evidence,
                unfiltered,
            }
            .dispatch(ctx);
            None
        };
        restoration::HighlightClassify {
            pixels,
            p,
            work: work.write(),
            evidence,
            unfiltered,
        }
        .dispatch(ctx);
        restoration::HighlightFinish {
            pixels,
            p,
            matrix,
            work: work.read(),
            output: rgb.binding(),
            evidence,
            unfiltered,
        }
        .dispatch(ctx);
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
