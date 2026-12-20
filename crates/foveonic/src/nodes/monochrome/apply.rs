//! Dispatches monochrome nodes with separate immutable inputs and explicit guarded output storage.

use super::{parameters::Parameters, Prepared, Stage};
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            Builder, Image, In, InitialContents, Kind, Monochrome, NodeIdentity, Out, PreparedNode,
            Run,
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
}

impl PreparedNode for Pass {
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
        Ports {
            input: b.input(Samples(source), read, Whole),
            neighbors: neighbors.map(|rule| b.input(Monochrome, rule, Whole)),
            output: b.output(
                self.stage.output_name(),
                Samples(output),
                self.stage.geometry(),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let mut p = self.prepared.params;
        let [width, height, _, strips] = p.source;
        if let Stage::Histogram(bounds) = self.stage {
            p.area = bounds.unwrap_or([0, 0, width, height]);
        }
        let uniform = ctx.uniform(&p)?;
        let params = &uniform;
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
                let directional = matches!(self.stage, Stage::Directional);
                let (indexes, weights) = self.prepared.table(directional);
                let rows = ctx.upload_table("Mono range rows", &indexes)?;
                let coefficients = ctx.upload_table("Mono range coefficients", &weights)?;
                let indexes = rows.binding();
                let weights = coefficients.binding();
                if directional {
                    shader::Directional {
                        input_pixels,
                        params,
                        output_pixels,
                        indexes,
                        weights,
                    }
                    .dispatch(ctx);
                } else {
                    const BINS: u32 = 1024;
                    let columns = p.area[2] - p.area[0];
                    // One column of bins is reused across all strips. Each strip initializes it.
                    let mut bins = ctx.scratch_plane_over::<HistogramBin>(
                        "Mono histogram bins",
                        InitialContents::Unspecified,
                        [columns, BINS],
                    )?;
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
                }
            }
        }
        Ok(output)
    }
}
