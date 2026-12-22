//! Measures Fine bands and residual Coarse offsets on explicit power-of-two working grids.

mod shader {
    use super::{BandParams, Parameters as NoiseParams};
    crate::gpu::bindings!(color::directional_banding);
}

use crate::{
    gpu::ReadGuard,
    graph::contract::{InitialContents::Unspecified, ReadBinding, Slot, TableSlot, UniformSlot},
    noise::Parameters,
    recipe::Key,
    render::{allocation::uploaded_bytes, BandingAxisControls, MerrillBandingControls},
    source::Result,
};

const BLOCK_SIZE: u32 = 40;
const SEAM_SUPPORT: u32 = 5;
const COMPONENT_BYTES: u64 = 12;
const REFERENCE_FINE_WIDTH: u32 = 27;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    Columns,
    Rows,
}

impl Axis {
    fn index(self) -> usize {
        match self {
            Self::Columns => 0,
            Self::Rows => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Band {
    Fine,
    Coarse,
}

impl Band {
    fn index(self) -> usize {
        match self {
            Self::Fine => 0,
            Self::Coarse => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Tiles,
    Window,
    Measure(Band, Axis),
    Correct(Band, Axis),
}

impl Stage {
    pub(crate) fn output(self) -> &'static str {
        match self {
            Self::Tiles => "banding.source-tiles",
            Self::Window => "banding.region-tiles",
            Self::Measure(Band::Fine, Axis::Columns) => "banding.fine-column-estimates",
            Self::Measure(Band::Fine, Axis::Rows) => "banding.fine-row-estimates",
            Self::Measure(Band::Coarse, Axis::Columns) => "banding.coarse-column-estimates",
            Self::Measure(Band::Coarse, Axis::Rows) => "banding.coarse-row-estimates",
            Self::Correct(Band::Fine, Axis::Columns) => "banding.fine-column-tiles",
            Self::Correct(Band::Fine, Axis::Rows) => "banding.fine-tiles",
            Self::Correct(Band::Coarse, Axis::Columns) => "banding.coarse-column-tiles",
            Self::Correct(Band::Coarse, Axis::Rows) => "column.tiles",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Tiles => "prepare directional band tiles",
            Self::Window => "select band tiles",
            Self::Measure(Band::Fine, Axis::Columns) => "measure fine column bands",
            Self::Measure(Band::Fine, Axis::Rows) => "measure fine row bands",
            Self::Measure(Band::Coarse, Axis::Columns) => "measure coarse column bands",
            Self::Measure(Band::Coarse, Axis::Rows) => "measure coarse row bands",
            Self::Correct(Band::Fine, Axis::Columns) => "correct fine column bands",
            Self::Correct(Band::Fine, Axis::Rows) => "correct fine row bands",
            Self::Correct(Band::Coarse, Axis::Columns) => "correct coarse column bands",
            Self::Correct(Band::Coarse, Axis::Rows) => "correct coarse row bands",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BandParams {
    active_area: [u32; 4],
    width: u32,
    axis: u32,
    kind: u32,
    reflect_samples: u32,
    strength: f32,
    block_size: u32,
    pool_radius: u32,
    scale: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    params: Parameters,
    active: [u32; 4],
    controls: MerrillBandingControls,
    scale: crate::render::Scale,
}

impl Prepared {
    pub(crate) fn new(
        params: Parameters,
        active: [u32; 4],
        controls: MerrillBandingControls,
    ) -> Result<Self> {
        Self::on_scale(params, active, controls, crate::render::Scale::NATIVE)
    }

    pub(crate) fn on_scale(
        params: Parameters,
        active: [u32; 4],
        controls: MerrillBandingControls,
        scale: crate::render::Scale,
    ) -> Result<Self> {
        controls.validate()?;
        if params.source[..2].contains(&0)
            || params.source[2..].contains(&0)
            || params.window[2..].contains(&0)
            || !params.column[0].is_finite()
            || params.column[0] <= 0.
            || params.model.iter().flatten().any(|v| !v.is_finite())
            || (0..2).any(|axis| {
                !params.source[axis].is_multiple_of(params.source[axis + 2])
                    || params.tile[axis]
                        != params.source[axis] / params.source[axis + 2] + 2 * params.tile[2]
                    || params.tile[axis] < BLOCK_SIZE.div_ceil(scale.divisor())
                    || active[axis] + 1 >= active[axis + 2]
                    || active[axis + 2] > params.source[axis]
                    || params.column_area[axis] >= params.column_area[axis + 2]
                    || params.column_area[axis + 2] > params.source[axis]
                    || params.column_area[axis] >= params.tile[axis]
                    || params.source[axis] - params.column_area[axis + 2] >= params.tile[axis]
                    || params.window[axis] + params.window[axis + 2] > params.source[axis + 2]
            })
        {
            return Err("invalid directional banding geometry or noise model".into());
        }
        let prepared = Self {
            params,
            active,
            controls,
            scale,
        };
        for axis in [prepared.working_controls(0), prepared.working_controls(1)] {
            if axis
                .bands
                .iter()
                .any(|band| band.size / 2 + SEAM_SUPPORT > params.tile[2])
            {
                return Err("directional banding width exceeds processing tile context".into());
            }
        }
        Ok(prepared)
    }

    fn working_controls(&self, direction: usize) -> BandingAxisControls {
        let mut controls = if direction == 0 {
            self.controls.columns
        } else {
            self.controls.rows
        };
        // Stored support is in native pixels. A reduced preview covers the
        // radius with complete working pixels. Equal working widths are valid.
        for band in &mut controls.bands {
            let divisor = self.scale.divisor();
            let radius = (band.size / 2).div_ceil(divisor).max(1);
            band.size = radius * 2 + 1;
        }
        controls
    }

    fn uses_reference_fine_boundary(&self, direction: usize) -> bool {
        self.scale.is_native()
            && self.working_controls(direction).bands[0].size == REFERENCE_FINE_WIDTH
    }

    pub(crate) fn params(&self) -> Parameters {
        self.params
    }

    pub(crate) fn key(&self, stage: Stage) -> Key {
        let mut key = Key::pod(&self.params)
            .with(&self.active)
            .with(&self.scale.divisor())
            .slice(stage.output().as_bytes());
        let (kind, axis) = match stage {
            Stage::Measure(kind, axis) | Stage::Correct(kind, axis) => (kind, axis),
            _ => return key,
        };
        let band = self.working_controls(axis.index()).bands[kind.index()];
        key = key.with(&band.size).with(&u32::from(self.controls.enabled));
        if matches!(stage, Stage::Measure(..)) {
            key.with(&u32::from(self.controls.enabled && band.strength != 0.))
        } else {
            key.with(&band.strength)
        }
    }
    pub(crate) fn estimate_extent(&self, kind: Band, axis: Axis) -> [u32; 2] {
        let direction = axis.index();
        let band = self.uniform(direction, kind);
        band.estimate_extent(self.params, kind)
    }

    fn uniform(&self, axis: usize, kind: Band) -> BandParams {
        let selected = self.working_controls(axis).bands[kind.index()];
        BandParams {
            active_area: self.active,
            width: selected.size,
            axis: axis as u32,
            kind: kind.index() as u32,
            reflect_samples: u32::from(
                kind == Band::Coarse || !self.uses_reference_fine_boundary(axis),
            ),
            strength: if self.controls.enabled {
                selected.strength
            } else {
                0.
            },
            block_size: BLOCK_SIZE.div_ceil(self.scale.divisor()).max(1),
            pool_radius: 640_u32.div_ceil(self.scale.divisor()).max(1),
            scale: self.scale.divisor(),
        }
    }
}

impl BandParams {
    fn estimate_extent(self, p: Parameters, kind: Band) -> [u32; 2] {
        if self.strength == 0. {
            return [1, 1];
        }
        let direction = self.axis as usize;
        let length = p.tile[1 - direction];
        let blocks = match kind {
            Band::Fine => length / self.block_size,
            Band::Coarse => length.div_ceil(self.block_size) + 1,
        };
        [p.tile[direction], blocks * p.tile_count()]
    }
}

struct Measurement {
    band: BandParams,
    extent: [u32; 2],
    params: UniformSlot<Ports, Parameters>,
    settings: UniformSlot<Ports, BandParams>,
    smooth: Slot<Ports, [f32; 3]>,
    raw: Option<Slot<Ports, [f32; 3]>>,
    lookup: TableSlot<Ports, f32>,
}

fn measure_axis(
    ctx: &mut Run<Ports>,
    port: Out<Ports, Plane>,
    input: ReadBinding<'_, f32>,
    p: Parameters,
    work: Measurement,
) -> Result<Image<Plane>> {
    if work.raw.is_some() && p.window != p.full_frame().window {
        return Err("Coarse band measurement requires full working context".into());
    }
    let mut smooth = ctx.acquire(work.smooth)?.flatten();
    let params = &ctx.upload_uniform(work.params, &p)?;
    let band = &ctx.upload_uniform(work.settings, &work.band)?;
    let lookup = ctx.upload_declared(work.lookup, &super::reconstruction::tables(p))?;
    shader::Neighborhoods {
        input_pixels: input,
        params,
        smoothed: smooth.write(),
        table: lookup.binding(),
        band,
    }
    .dispatch(ctx);
    drop(lookup);
    let measure = |estimates| shader::BlockDeltas {
        input_pixels: input,
        params,
        smoothed: smooth.read(),
        estimates,
        band,
    };
    if let Some(raw) = work.raw {
        let mut raw = ctx.acquire(raw)?.flatten();
        measure(raw.write()).dispatch_over(ctx.gpu, work.extent);
        drop(smooth);
        let mut output = ctx.output(port)?;
        shader::FitOffsets {
            params,
            estimates: raw.read(),
            output_values: output.binding(),
            band,
        }
        .dispatch_over(ctx.gpu, work.extent);
        Ok(output)
    } else {
        let mut output = ctx.output(port)?;
        measure(output.binding()).dispatch_over(ctx.gpu, work.extent);
        Ok(output)
    }
}

// Preserve every native tile's halo and phase when packing a regional atlas.
// Re-projecting and re-tiling here would blend the overlap twice.
fn select_window(
    ctx: &Run<Ports>,
    port: Out<Ports, Plane>,
    input: &ReadGuard,
    p: Parameters,
) -> Result<Image<Plane>> {
    let gpu = ctx.gpu;
    let tile_bytes = u64::from(p.tile[0]) * u64::from(p.tile[1]) * COMPONENT_BYTES;
    let mut output = ctx.output(port)?;
    let ranges = (0..p.tile_count()).map(|tile| {
        let x = p.window[0] + tile % p.window[2];
        let y = p.window[1] + tile / p.window[2];
        [
            u64::from(y * p.source[2] + x) * tile_bytes,
            u64::from(tile) * tile_bytes,
            tile_bytes,
        ]
    });
    gpu.copy_ranges(input, output.write(), ranges);
    Ok(output)
}

use crate::graph::{
    contract::{Builder, CalibratedLayers, Image, In, Kind, NodeIdentity, Out, PreparedNode, Run},
    DataType,
    SupportRule::{Global, Pointwise},
    Window::Whole,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

pub struct Pass {
    pub(crate) stage: Stage,
    pub(crate) prepared: std::sync::Arc<Prepared>,
}

const PROJECTED: &str = "column.layers";

impl Pass {
    pub(crate) fn returns_input_tiles(&self) -> bool {
        match self.stage {
            Stage::Window => {
                self.prepared.params.window == self.prepared.params.full_frame().window
            }
            Stage::Correct(kind, axis) => self.prepared.uniform(axis.index(), kind).strength == 0.,
            _ => false,
        }
    }
}

impl NodeIdentity for Pass {
    fn node_key(&self, output: &str) -> Key {
        let key = self.prepared.key(self.stage);
        if output == PROJECTED {
            key.with(&self.prepared.params.region)
        } else {
            key
        }
    }
    fn account_node(&self, bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        bytes.owner(self.prepared.clone(), size_of::<Prepared>());
        Some(())
    }
}

pub(crate) struct Plane(DataType);
impl Kind for Plane {
    type Element = f32;
    fn data(self) -> DataType {
        self.0
    }
}
pub(crate) struct Ports {
    pub input: In<Self, Plane>,
    pub estimates: Option<In<Self, Plane>>,
    pub result: Out<Self, Plane>,
    pub projection: Option<Out<Self, CalibratedLayers>>,
    work: Work,
}

enum Work {
    Forward,
    Tiles,
    Window,
    Inactive,
    Measure(Measurement),
    Correct {
        band: BandParams,
        params: UniformSlot<Ports, Parameters>,
        settings: UniformSlot<Ports, BandParams>,
    },
}

impl PreparedNode for Pass {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = (Image<Plane>, Option<Image<CalibratedLayers>>);
    fn node_label(&self) -> &'static str {
        self.stage.label()
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        use DataType::{BandEstimates, ConditionedTiles};
        let p = self.prepared.params();
        let tiles = p.atlas_extent();
        let (source, extent, rule) = match self.stage {
            Stage::Tiles => (DataType::CalibratedLayers, p.input_extent(), Global),
            Stage::Window => (ConditionedTiles, p.full_frame().atlas_extent(), Global),
            Stage::Measure(..) => (ConditionedTiles, tiles, Global),
            Stage::Correct(..) => (ConditionedTiles, tiles, Pointwise),
        };
        b.require_extent(extent);
        let input = b.input(Plane(source), rule, Whole);
        let estimates = if let Stage::Correct(band, axis) = self.stage {
            Some(b.input_grid(
                Plane(BandEstimates),
                Fixed(self.prepared.estimate_extent(band, axis)),
                Global,
                Whole,
            ))
        } else {
            None
        };
        let (dest, size) = match self.stage {
            Stage::Measure(band, axis) => {
                (BandEstimates, self.prepared.estimate_extent(band, axis))
            }
            _ => (ConditionedTiles, tiles),
        };
        let result = b.output(self.stage.output(), Plane(dest), Fixed(size));
        let projection = (self.stage == Stage::Correct(Band::Coarse, Axis::Rows)).then(|| {
            b.output_with_support_rule(
                PROJECTED,
                CalibratedLayers,
                Fixed(p.output_extent()),
                Global,
            )
        });
        if projection.as_ref().is_some_and(|port| b.needed(port)) {
            b.charge(uploaded_bytes::<Parameters>(1));
        }
        let work = match self.stage {
            _ if self.returns_input_tiles() => Work::Forward,
            Stage::Tiles => {
                b.charge(uploaded_bytes::<Parameters>(1));
                Work::Tiles
            }
            Stage::Window => Work::Window,
            Stage::Measure(kind, axis) => {
                let band = self.prepared.uniform(axis.index(), kind);
                if band.strength == 0. {
                    Work::Inactive
                } else {
                    Work::Measure(Measurement {
                        band,
                        extent: size,
                        params: b.uniform(),
                        settings: b.uniform(),
                        smooth: b.plane("Directional neighborhoods", Unspecified, Inherited),
                        raw: (kind == Band::Coarse)
                            .then(|| b.plane("Measured band offsets", Unspecified, Fixed(size))),
                        lookup: b.table_slot(
                            "Directional range weights",
                            super::reconstruction::TABLE_ENTRIES,
                        ),
                    })
                }
            }
            Stage::Correct(kind, axis) => {
                b.always_written(&result);
                Work::Correct {
                    band: self.prepared.uniform(axis.index(), kind),
                    params: b.uniform(),
                    settings: b.uniform(),
                }
            }
        };
        Ports {
            work,
            input,
            estimates,
            result,
            projection,
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let p = self.prepared.params;
        let input = ctx.read(ports.input);
        let result = match ports.work {
            Work::Forward => ctx.publish(ports.result, input.buffer().clone())?,
            Work::Tiles => {
                p.with_input_bounds(p.input_bounds)?;
                if p.input_extent() != [p.source[0], p.source[1]] {
                    return Err("Banding input does not match sensor extent".into());
                }
                let mut output = ctx.output(ports.result)?;
                super::reconstruction::pack_tiles(ctx, input.binding(), p, output.binding())?;
                output
            }
            Work::Window => select_window(ctx, ports.result, input.buffer(), p)?,
            Work::Inactive => ctx.zeroed(ports.result, "Inactive directional band estimates")?,
            Work::Measure(work) => measure_axis(ctx, ports.result, input.binding(), p, work)?,
            Work::Correct {
                band,
                params,
                settings,
            } => {
                let mut output = ctx.output(ports.result)?;
                shader::Correct {
                    input_pixels: input.binding(),
                    params: &ctx.upload_uniform(params, &p)?,
                    estimates: ctx
                        .read(ports.estimates.ok_or("missing band estimates")?)
                        .binding(),
                    output_values: output.binding(),
                    band: &ctx.upload_uniform(settings, &band)?,
                }
                .dispatch(ctx);
                output
            }
        };
        let projection = if let Some(port) = ports.projection.filter(|p| ctx.needed(p)) {
            let mut output = ctx.output(port)?;
            super::reconstruction::project_into(
                ctx,
                result.read(),
                self.prepared.params,
                3,
                output.binding(),
            )?;
            Some(output)
        } else {
            None
        };
        Ok((result, projection))
    }
}

#[cfg(test)]
use crate::gpu::Context;
#[cfg(test)]
fn apply_stage(
    gpu: &Context,
    input: &ReadGuard,
    estimates: Option<&ReadGuard>,
    prepared: &Prepared,
    stage: Stage,
) -> Result<ReadGuard> {
    let node = Pass {
        stage,
        prepared: std::sync::Arc::new(prepared.clone()),
    };
    let p = prepared.params;
    let extent = match stage {
        Stage::Tiles => p.input_extent(),
        Stage::Window => p.full_frame().atlas_extent(),
        _ => p.atlas_extent(),
    };
    let mut inputs = vec![(input, extent)];
    if let Stage::Correct(kind, axis) = stage {
        inputs.push((
            estimates.ok_or("missing band estimates")?,
            prepared.estimate_extent(kind, axis),
        ));
    }
    let (result, _) = crate::graph::contract::run_for_test_outputs(
        gpu.executor(),
        "DirectionalBanding",
        &node,
        extent,
        &inputs,
        &|slot| slot == 0,
        &mut Default::default(),
    )?;
    Ok(result.buffer().clone())
}
#[cfg(test)]
#[path = "directional_banding_test.rs"]
mod tests;
