//! Repairs ordered RGB defect records with directional and masked-neighborhood passes.

use crate::{
    graph::{
        contract::{
            Builder, Image, NodeIdentity, PreparedNode, Rewrite, Run, Sensor, TableSlot,
            UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{Key, NodeParameters, RetainedBytes, Shared},
    source::Result,
};
use std::sync::Arc;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::chroma_repair);
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Stage {
    Single,
    General,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [u32; 4],
}
pub(crate) struct Repair {
    prepared: Arc<Prepared>,
    stage: Stage,
}

#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    params: Params,
    records: Shared<[u32; 4]>,
    batches: [Shared<[u32; 2]>; 2],
    noise: [f32; 12],
    transforms: Shared<[f32; 2]>,
}
impl Prepared {
    /// Records contain row, column and packed neighbor/channel/severity bits.
    /// Both passes preserve dependencies between earlier writes.
    pub(crate) fn new(
        extent: [u32; 2],
        records: Vec<[u32; 3]>,
        threshold: u32,
        noise: [f32; 9],
        matrix: [f64; 9],
        force_blue_and_joint: bool,
        single_uses_threshold: bool,
    ) -> Result<Self> {
        if extent.iter().any(|&v| v < 4)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || noise.iter().any(|v| !v.is_finite())
            || matrix.iter().any(|v| !v.is_finite())
            || records.iter().any(|r| r[2] > 65535)
            || records.len() > u32::MAX as usize
        {
            return Err("invalid ordered chroma repair parameters".into());
        }
        let transforms = projection(matrix)?;
        let mut coefficients = [0.; 12];
        coefficients[..9].copy_from_slice(&noise);
        let mut jobs = Vec::new();
        let mut batches = [Vec::new(), Vec::new()];
        for stage in [Stage::Single, Stage::General] {
            let stage_batches = &mut batches[stage as usize];
            let selected = records.iter().filter(|&&[y, x, flags]| {
                if y <= 1 || y >= extent[1] - 1 || x <= 1 || x >= extent[0] - 1 {
                    return false;
                }
                let bits = flags & 255;
                let severity = (flags >> 8) & 15;
                match stage {
                    Stage::Single => {
                        bits == 255 && (!single_uses_threshold || threshold <= severity)
                    }
                    Stage::General => bits != 0 && bits != 255 && threshold <= severity,
                }
            });
            for level in schedule(extent, selected.map(|r| [r[0], r[1], r[2], 0])) {
                stage_batches.push([u32::try_from(jobs.len())?, u32::try_from(level.len())?]);
                jobs.extend(level);
            }
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], 0, threshold],
                controls: [
                    u32::from(force_blue_and_joint),
                    u32::from(single_uses_threshold),
                    0,
                    0,
                ],
            },
            records: jobs.into(),
            batches: batches.map(Into::into),
            noise: coefficients,
            transforms: transforms.to_vec().into(),
        })
    }
    pub(crate) fn stage(self: &Arc<Self>, stage: Stage) -> Repair {
        Repair {
            prepared: self.clone(),
            stage,
        }
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.params);
        visitor.shared(&self.records);
        for batches in &self.batches {
            visitor.shared(batches);
        }
        visitor.scalar(&self.noise);
        visitor.shared(&self.transforms);
    }
}

impl NodeIdentity for Repair {
    fn node_key(&self, _: &str) -> Key {
        self.prepared
            .parameter_key()
            .join(Key::pod(&(self.stage as u32)))
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.prepared.account_node(bytes)
    }
}

impl Repair {
    fn batches(&self) -> &[[u32; 2]] {
        &self.prepared.batches[self.stage as usize]
    }

    pub(crate) fn is_identity(&self) -> bool {
        self.batches().is_empty()
    }
}

// Bound temporary dense scheduling storage to 64 MiB. Larger sparse inputs
// retain coordinate hashing instead of allocating a full image-sized table.
const MAX_DENSE_DEPENDENCY_CELLS: u64 = 16 * 1024 * 1024;
enum Dependencies {
    Dense { width: u32, levels: Vec<u32> },
    Sparse(std::collections::HashMap<(u32, u32), u32>),
}
impl Dependencies {
    fn new([width, height]: [u32; 2]) -> Self {
        let cells = u64::from(width) * u64::from(height);
        if cells <= MAX_DENSE_DEPENDENCY_CELLS {
            Self::Dense {
                width,
                levels: vec![0; cells as usize],
            }
        } else {
            Self::Sparse(std::collections::HashMap::new())
        }
    }
    fn get(&self, y: u32, x: u32) -> u32 {
        match self {
            Self::Dense { width, levels } => levels[(y * width + x) as usize],
            Self::Sparse(levels) => levels.get(&(y, x)).copied().unwrap_or(0),
        }
    }
    fn set(&mut self, y: u32, x: u32, level: u32) {
        match self {
            Self::Dense { width, levels } => levels[(y * *width + x) as usize] = level,
            Self::Sparse(levels) => {
                levels.insert((y, x), level);
            }
        }
    }
}
/// Independent records can run together. A record reads its eight neighbors
/// and writes its center, so every earlier center within one pixel must finish.
fn schedule(extent: [u32; 2], records: impl IntoIterator<Item = [u32; 4]>) -> Vec<Vec<[u32; 4]>> {
    let mut previous = Dependencies::new(extent);
    let mut levels: Vec<Vec<[u32; 4]>> = Vec::new();
    for record in records {
        let [y, x, _, _] = record;
        let mut level = 0;
        for py in y - 1..=y + 1 {
            for px in x - 1..=x + 1 {
                level = level.max(previous.get(py, px));
            }
        }
        previous.set(y, x, level + 1);
        let level = level as usize;
        if levels.len() <= level {
            levels.resize_with(level + 1, Vec::new);
        }
        levels[level].push(record);
    }
    levels
}

/// Double camera-to-luma/chroma projection shared by ordinary defect filters.
pub(crate) fn projection(matrix: [f64; 9]) -> Result<[[f32; 2]; 18]> {
    let inverse = inverse(matrix)?;
    let forward = matmul(
        [
            0.299, 0.587, 0.114, -0.14713, -0.28886, 0.436, 0.615, -0.51499, -0.10001,
        ],
        matrix,
    );
    let backward = matmul(
        inverse,
        [1., 0., 1.13983, 1., -0.39465, -0.5806, 1., 2.03211, 0.],
    );
    let mut coefficients = [0.; 18];
    coefficients[..9].copy_from_slice(&forward);
    coefficients[9..].copy_from_slice(&backward);
    Ok(coefficients.map(|v| {
        let high = v as f32;
        [high, (v - f64::from(high)) as f32]
    }))
}
fn matmul(a: [f64; 9], b: [f64; 9]) -> [f64; 9] {
    std::array::from_fn(|i| {
        let r = i / 3;
        let c = i % 3;
        a[r * 3 + 2].mul_add(b[6 + c], a[r * 3 + 1].mul_add(b[3 + c], a[r * 3] * b[c]))
    })
}
fn inverse(a: [f64; 9]) -> Result<[f64; 9]> {
    let [a, b, c, d, e, f, g, h, i] = a;
    let co = [
        e * i - f * h,
        c * h - b * i,
        b * f - c * e,
        f * g - d * i,
        a * i - c * g,
        c * d - a * f,
        d * h - e * g,
        b * g - a * h,
        a * e - b * d,
    ];
    let determinant = a * co[0] + b * co[3] + c * co[6];
    if !determinant.is_finite() || determinant == 0. {
        return Err("singular chroma repair color projection".into());
    }
    let inverse = co.map(|v| v / determinant);
    if inverse.iter().any(|v| !v.is_finite()) {
        return Err("invalid chroma repair color projection".into());
    }
    Ok(inverse)
}

pub(crate) struct Ports {
    pub rgb: Rewrite<Self, Sensor>,
    work: Option<Work>,
}

struct Work {
    records: TableSlot<Ports, [u32; 4]>,
    noise: TableSlot<Ports, f32>,
    matrix: Option<TableSlot<Ports, [f32; 2]>>,
    batches: Vec<UniformSlot<Ports, Params>>,
}

impl PreparedNode for Repair {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Sensor>;

    fn node_label(&self) -> &'static str {
        "repair ordered RGB defects"
    }

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        let [width, height, ..] = self.prepared.params.shape;
        let extent = [width, height];
        builder.require_extent(extent);
        let name = match self.stage {
            Stage::Single => "chroma-repair.single",
            Stage::General => "chroma-repair.rgb",
        };
        Ports {
            rgb: builder.rewrite(
                name,
                Sensor,
                foveonic_engine::Geometry::Fixed(extent),
                SupportRule::Global,
                Window::Whole,
            ),
            work: (!self.is_identity()).then(|| Work {
                records: builder.table_slot("Chroma defect records", self.prepared.records.len()),
                noise: builder.table_slot("Chroma noise model", self.prepared.noise.len()),
                matrix: matches!(self.stage, Stage::Single).then(|| {
                    builder.table_slot("Chroma color projection", self.prepared.transforms.len())
                }),
                batches: builder.uniforms(self.batches().len()),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let Some(work) = ports.work else {
            return ctx.forward(ports.rgb);
        };
        let mut output = ctx.rewrite(ports.rgb)?;
        let prepared = &self.prepared;
        let records = ctx.upload_declared(work.records, &prepared.records)?;
        let noise = ctx.upload_declared(work.noise, &prepared.noise)?;
        let matrix = work
            .matrix
            .map(|slot| ctx.upload_declared(slot, &prepared.transforms))
            .transpose()?;
        let maximum = ctx.gpu.limits().max_compute_workgroups_per_dimension;
        let lanes = match self.stage {
            Stage::Single => shader::ChromaSingle::WORKGROUP[0],
            Stage::General => shader::ChromaGeneral::WORKGROUP[0],
        };
        for (&[start, count], slot) in self.batches().iter().zip(work.batches) {
            let groups = count.div_ceil(lanes);
            let width = groups.min(maximum) * lanes;
            let grid = [width, count.div_ceil(width)];
            let mut params = prepared.params;
            params.shape[2] = width;
            params.controls[2] = start;
            params.controls[3] = count;
            let p = &ctx.upload_uniform(slot, &params)?;
            match &matrix {
                Some(matrix) => shader::ChromaSingle {
                    pixels: output.binding(),
                    p,
                    records: records.binding(),
                    noise: noise.binding(),
                    matrix: matrix.binding(),
                }
                .dispatch_over(ctx.gpu, grid),
                None => shader::ChromaGeneral {
                    pixels: output.binding(),
                    p,
                    records: records.binding(),
                    noise: noise.binding(),
                }
                .dispatch_over(ctx.gpu, grid),
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
#[path = "chroma_repair_test.rs"]
mod tests;
