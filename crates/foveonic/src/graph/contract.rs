//! Describes node-local connections and read footprints, and binds them for one invocation.
use crate::{
    color_space::ColorSpace,
    gpu::{Binding, Context, GpuTrace, Kernel, ReadGuard, WriteGuard},
    graph::{
        reach::{Footprint, Input, RegionRequirements, Storage, Window},
        DataType, Graph, Ports,
    },
    profile::Profile,
    source::Result,
};
use foveonic_engine::{Geometry, OutputPort};
use std::marker::PhantomData;

/// The same declaration supplies handles to recipes and execution, and
/// describes the layout and spatial reads the graph needs before execution.
pub(crate) trait PreparedNode {
    type Ports;
    type Output: Returned;

    fn describe_ports(&self, builder: &mut Builder<Self::Ports>) -> Self::Ports;

    fn execute(
        &self,
        ctx: &mut Run<'_, '_, Self::Ports>,
        ports: Self::Ports,
    ) -> Result<Self::Output>;

    fn handles(&self) -> Self::Ports {
        self.describe_ports(&mut Builder::new(Mode::Handles))
    }

    fn regions(&self) -> RegionRequirements<'static> {
        let mut b = Builder::new(Mode::Regions);
        self.describe_ports(&mut b);
        let sides = (0..b.side_count)
            .map(|_| {
                b.reads
                    .iter()
                    .enumerate()
                    .map(|(i, r)| (i, r.footprint))
                    .collect()
            })
            .collect();
        RegionRequirements {
            inputs: b.reads,
            sides,
            storage: Storage::Whole,
        }
    }
}

impl<N: PreparedNode> super::RenderNode for N {
    fn ports(&self) -> Ports {
        let mut b = Builder::new(Mode::Schema);
        self.describe_ports(&mut b);
        Ports {
            inputs: b.types,
            primary: b.primary.expect("missing primary output"),
            sides: b.sides,
        }
    }
}

pub(crate) trait Kind {
    fn data(self) -> DataType;
}

pub(crate) struct Linear(pub ColorSpace);

pub(crate) struct Mapped(pub ColorSpace);

pub(crate) struct Detail;

pub(crate) struct Sensor;

pub(crate) struct Mask;

pub(crate) struct Clipping;

impl Kind for Linear {
    fn data(self) -> DataType {
        DataType::LinearRgb(self.0)
    }
}

impl Kind for Mapped {
    fn data(self) -> DataType {
        DataType::ToneMappedRgb(self.0)
    }
}

impl Kind for Detail {
    fn data(self) -> DataType {
        DataType::SignedDetail
    }
}

impl Kind for Sensor {
    fn data(self) -> DataType {
        DataType::CorrectedSensorRgb
    }
}

impl Kind for Mask {
    fn data(self) -> DataType {
        DataType::HighlightMask
    }
}

impl Kind for Clipping {
    fn data(self) -> DataType {
        DataType::HighlightEvidence
    }
}

/// P ties a slot to its node's port set. T follows the samples through the
/// buffer borrow or allocation. The shader still sees ordinary GPU bindings.
pub(crate) struct In<P, T>(usize, PhantomData<fn() -> (P, T)>);

pub(crate) struct Out<P, T>(usize, PhantomData<fn() -> (P, T)>);

// Requesting just the handles during dispatch must not allocate the graph's
// type and footprint vectors again.
enum Mode {
    Handles,
    Schema,
    Regions,
}

pub(crate) struct Builder<P> {
    mode: Mode,
    inputs: usize,
    side_count: usize,
    types: Vec<DataType>,
    primary: Option<OutputPort<DataType>>,
    sides: Vec<OutputPort<DataType>>,
    reads: Vec<Input>,
    marker: PhantomData<fn() -> P>,
}

impl<P> Builder<P> {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            inputs: 0,
            side_count: 0,
            types: vec![],
            primary: None,
            sides: vec![],
            reads: vec![],
            marker: PhantomData,
        }
    }

    pub(crate) fn input<T: Kind>(
        &mut self,
        t: T,
        footprint: Footprint,
        window: Window,
    ) -> In<P, T> {
        let slot = self.inputs;
        self.inputs += 1;
        match self.mode {
            Mode::Schema => self.types.push(t.data()),
            Mode::Regions => self.reads.push(Input { footprint, window }),
            Mode::Handles => {}
        }
        In(slot, PhantomData)
    }

    pub(crate) fn primary<T: Kind>(
        &mut self,
        name: &'static str,
        t: T,
        geometry: Geometry,
    ) -> Out<P, T> {
        if matches!(self.mode, Mode::Schema) {
            assert!(self.primary.is_none());
            self.primary = Some(OutputPort {
                name,
                data: t.data(),
                geometry,
            });
        }
        Out(0, PhantomData)
    }
    /// This output depends on all the same inputs and regions as the primary.
    pub(crate) fn side_like_primary<T: Kind>(
        &mut self,
        name: &'static str,
        t: T,
        geometry: Geometry,
    ) -> Out<P, T> {
        self.side_count += 1;
        if matches!(self.mode, Mode::Schema) {
            self.sides.push(OutputPort {
                name,
                data: t.data(),
                geometry,
            });
        }
        Out(self.side_count, PhantomData)
    }
}

pub(crate) struct Link<P, V>(usize, V, PhantomData<fn() -> P>);

impl<P, T> In<P, T> {
    pub(crate) fn from<V>(&self, value: V) -> Link<P, V> {
        Link(self.0, value, PhantomData)
    }
}

pub(crate) struct Connected<'a, P> {
    pub ports: P,
    outputs: &'a [usize],
}

impl<P> Connected<'_, P> {
    pub(crate) fn primary(&self) -> usize {
        self.outputs[0]
    }

    pub(crate) fn id<T>(&self, port: &Out<P, T>) -> Result<usize> {
        self.outputs
            .get(port.0)
            .copied()
            .ok_or_else(|| "output missing from this node".into())
    }
}

/// Recipes can supply named inputs in any order. The graph also checks
/// the total count and the sample type at each slot before insertion.
pub(crate) fn ordered_inputs<P, V, const K: usize>(mut links: [Link<P, V>; K]) -> Result<[V; K]> {
    links.sort_unstable_by_key(|link| link.0);
    if links.iter().enumerate().any(|(slot, link)| slot != link.0) {
        return Err("missing or duplicate input connection".into());
    }
    Ok(links.map(|link| link.1))
}

impl Graph {
    pub(crate) fn connect<N: PreparedNode + Into<crate::graph::Operation>, const K: usize>(
        &mut self,
        node: N,
        scope: &str,
        wire: impl FnOnce(&N::Ports) -> Result<[Link<N::Ports, usize>; K]>,
    ) -> Result<Connected<'_, N::Ports>> {
        let ports = node.handles();
        let inputs = ordered_inputs(wire(&ports)?)?;
        let primary = self.add_scoped(node.into(), &inputs, scope)?;
        Ok(Connected {
            ports,
            outputs: &self.nodes[self.outputs[primary].producer].outputs,
        })
    }
}

pub(crate) struct Read<'a, T>(&'a ReadGuard, PhantomData<T>);

impl<'a, T> Read<'a, T> {
    pub(crate) fn buffer(self) -> &'a ReadGuard {
        self.0
    }
}

pub(crate) struct Image<T> {
    slot: usize,
    buffer: ReadGuard,
    marker: PhantomData<T>,
}

impl<T> Image<T> {
    pub(crate) fn write(&mut self) -> WriteGuard<'_> {
        self.buffer.write()
    }
    #[cfg(test)]
    pub(crate) fn buffer(&self) -> &ReadGuard {
        &self.buffer
    }
}

pub(crate) struct Product(usize, ReadGuard);

impl Product {
    pub(crate) fn parts(self) -> (usize, ReadGuard) {
        (self.0, self.1)
    }
}

pub(crate) trait Returned {
    fn visit(self, f: impl FnMut(Product));
}

impl<T> Returned for Image<T> {
    fn visit(self, mut f: impl FnMut(Product)) {
        f(Product(self.slot, self.buffer))
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ScalarParams {
    pub(crate) source: [u32; 4],
    pub(crate) value: [f32; 4],
}

pub(crate) struct Invocation<'a> {
    pub(crate) gpu: &'a Context<'a>,
    pub(crate) extent: [u32; 2],
    pub(crate) input: &'a dyn Fn(usize) -> &'a ReadGuard,
    pub(crate) required: &'a dyn Fn(usize) -> bool,
}

impl<'a> Invocation<'a> {
    pub(crate) fn run<N: PreparedNode>(
        &self,
        node: &N,
        profile: &mut Profile,
        trace: &mut GpuTrace,
    ) -> Result<N::Output> {
        let mut ctx = Run {
            gpu: self.gpu,
            extent: self.extent,
            input: self.input,
            required: self.required,
            profile,
            trace,
            marker: PhantomData,
        };
        node.execute(&mut ctx, node.handles())
    }
}

pub(crate) struct Run<'a, 'r, P> {
    pub(crate) gpu: &'a Context<'a>,
    pub(crate) extent: [u32; 2],
    input: &'a dyn Fn(usize) -> &'a ReadGuard,
    required: &'a dyn Fn(usize) -> bool,
    pub(crate) profile: &'r mut Profile,
    trace: &'r mut GpuTrace,
    marker: PhantomData<fn() -> P>,
}

impl<'a, 'r, P> Run<'a, 'r, P> {
    pub(crate) fn read<T>(&self, p: In<P, T>) -> Read<'a, T> {
        Read((self.input)(p.0), PhantomData)
    }

    pub(crate) fn needed<T>(&self, p: &Out<P, T>) -> bool {
        (self.required)(p.0)
    }

    pub(crate) fn output<T>(&self, p: Out<P, T>) -> Result<Image<T>> {
        Ok(Image {
            slot: p.0,
            buffer: self.gpu.output(p.0)?,
            marker: PhantomData,
        })
    }

    pub(crate) fn zeroed<T>(&self, p: Out<P, T>, label: &str) -> Result<Image<T>> {
        Ok(Image {
            slot: p.0,
            buffer: self.gpu.zeroed_output(p.0, label)?,
            marker: PhantomData,
        })
    }

    pub(crate) fn params(&self, value: [f32; 4]) -> Result<ReadGuard> {
        let [w, h] = self.extent;
        self.gpu.uniform(&ScalarParams {
            source: [w, h, 0, 0],
            value,
        })
    }

    pub(crate) fn dispatch(&mut self, k: Kernel, buffers: &mut [(u32, Binding<'_>)]) {
        let groups = self.extent.map(|v| v.div_ceil(8));
        self.gpu.dispatch(k, buffers, groups, self.trace)
    }
}
