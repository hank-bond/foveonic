//! Dispatches monochrome nodes with separate immutable inputs and explicit guarded output storage.

use super::{parameters::Parameters, Prepared, Stage};
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            Builder, Image, In, InitialContents, Kind, Monochrome, NodeIdentity, Out, PreparedNode,
            Run, Slot, TableSlot, UniformSlot,
        },
        DataType,
        SupportRule::{self, Global, Pointwise},
        Window::Whole,
    },
    recipe::{Key, RetainedBytes},
    source::Result,
};
use std::sync::Arc;

mod shader {
    use super::{HistogramBin, Parameters};
    crate::gpu::bindings!(monochrome::mono);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct HistogramBin {
    count: u32,
    sum: f32,
}

pub struct Pass {
    pub(crate) stage: Stage,
    pub(crate) prepared: Arc<Prepared>,
    pub(crate) space: ColorSpace,
}

impl NodeIdentity for Pass {
    fn node_key(&self, _: &str) -> Key {
        self.prepared.key(self.stage)
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.owner(self.prepared.clone(), size_of::<Prepared>());
        Some(())
    }
}

pub(crate) struct Samples(DataType);
impl Kind for Samples {
    type Element = f32;
    fn data(self) -> DataType {
        self.0
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Samples>,
    pub neighbors: Option<In<Self, Monochrome>>,
    pub output: Out<Self, Samples>,
    params: UniformSlot<Self, Parameters>,
    filter: Option<Filter>,
}

struct Filter {
    rows: TableSlot<Ports, [u32; 3]>,
    coefficients: TableSlot<Ports, f32>,
    bins: Option<Slot<Ports, HistogramBin>>,
}

impl PreparedNode for Pass {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Samples>;
    fn node_label(&self) -> &'static str {
        self.stage.label()
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        use DataType::{CalibratedLayers, LinearRgb, Monochrome as Mono, SignedDetail};
        let [w, h, ..] = self.prepared.params.source;
        b.require_extent([w, h]);
        let halo = |radius| SupportRule::Halo {
            radius,
            alignment: 1,
        };
        let (source, read, neighbors, output) = match self.stage {
            Stage::Mix => (CalibratedLayers, Pointwise, None, Mono),
            Stage::Directional => (Mono, halo(self.prepared.directional_support()), None, Mono),
            Stage::Column => (Mono, Global, Some(Global), Mono),
            // The rolling sum depends on the order of all earlier rows in the strip.
            Stage::Histogram(_) => (Mono, Global, Some(Pointwise), Mono),
            Stage::Despeckle => (
                Mono,
                halo(super::DESPECKLE_REACH),
                Some(halo(super::DESPECKLE_REACH)),
                Mono,
            ),
            Stage::Signal => (Mono, halo(super::SIGNAL_REACH), None, SignedDetail),
            Stage::Expand => (Mono, Pointwise, None, LinearRgb(self.space)),
        };
        let geometry = self.stage.geometry();
        let filter = match self.stage {
            Stage::Directional | Stage::Histogram(_) => b.over_grid(|b, extent| {
                let directional = matches!(self.stage, Stage::Directional);
                let (rows, coefficients) = self.prepared.table_lengths(directional);
                Ok(Filter {
                    rows: b.table_slot("Mono range rows", rows),
                    coefficients: b.table_slot("Mono range coefficients", coefficients),
                    bins: (!directional).then(|| {
                        let [columns, _] = geometry.resolve(extent);
                        // Each strip initializes one column of bins per lane.
                        b.plane(
                            "Mono histogram bins",
                            InitialContents::Unspecified,
                            foveonic_engine::Geometry::Fixed([columns, rows as u32]),
                        )
                    }),
                })
            }),
            _ => None,
        };
        Ports {
            params: b.uniform(),
            filter,
            input: b.input(Samples(source), read, Whole),
            neighbors: neighbors.map(|rule| b.input(Monochrome, rule, Whole)),
            output: b.output(self.stage.output_name(), Samples(output), geometry),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let mut p = self.prepared.params;
        let [width, height, _, strips] = p.source;
        if let Stage::Histogram(bounds) = self.stage {
            p.area = bounds.unwrap_or([0, 0, width, height]);
        }
        let params = &ctx.upload_uniform(ports.params, &p)?;
        let input_pixels = ctx.read(ports.input).binding();
        let neighbors = || ports.neighbors.ok_or("missing monochrome neighbor input");
        let mut output = ctx.output(ports.output)?;
        let output_pixels = output.binding();
        match self.stage {
            Stage::Mix => shader::Mixing {
                input_pixels,
                params,
                output_pixels,
            }
            .dispatch(ctx),
            Stage::Signal => shader::Signal {
                input_pixels,
                params,
                output_pixels,
            }
            .dispatch(ctx),
            Stage::Expand => shader::Expand {
                input_pixels,
                params,
                output_pixels,
            }
            .dispatch(ctx),
            Stage::Despeckle => shader::Despeckle {
                input_pixels,
                neighbor_pixels: ctx.read(neighbors()?).binding(),
                params,
                output_pixels,
            }
            .dispatch(ctx),
            Stage::Column => {
                let blocks = strips * ((height / strips - 1) / p.spatial[1]).max(1);
                shader::Column {
                    input_pixels,
                    neighbor_pixels: ctx.read(neighbors()?).binding(),
                    params,
                    output_pixels,
                }
                .dispatch_over(ctx.gpu, [width, blocks]);
            }
            Stage::Directional | Stage::Histogram(_) => {
                let filter = ports.filter.ok_or("missing monochrome filter bindings")?;
                let (indexes, weights) = self.prepared.table(filter.bins.is_none());
                let rows = ctx.upload_declared(filter.rows, &indexes)?;
                let coefficients = ctx.upload_declared(filter.coefficients, &weights)?;
                let indexes = rows.binding().flatten();
                let weights = coefficients.binding();
                if let Some(bins) = filter.bins {
                    let columns = p.area[2] - p.area[0];
                    let mut bins = ctx.acquire(bins)?;
                    shader::Histogram {
                        input_pixels,
                        neighbor_pixels: ctx.read(neighbors()?).binding(),
                        params,
                        output_pixels,
                        indexes,
                        weights,
                        histogram_bins: bins.write(),
                    }
                    .dispatch_over(ctx.gpu, [columns, 1]);
                } else {
                    shader::Directional {
                        input_pixels,
                        params,
                        output_pixels,
                        indexes,
                        weights,
                    }
                    .dispatch(ctx);
                }
            }
        }
        Ok(output)
    }
}
