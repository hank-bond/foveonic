//! Describes node-local connections and read footprints, and binds them for one invocation.
use crate::{
    color_space::ColorSpace,
    gpu::{Binding, Context, GpuTrace, Kernel, ReadGuard, WriteGuard},
    graph::{
        reach::{Footprint, Input, RegionRequirements, Window},
        DataType, Graph, Ports, Storage,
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
    /// Some nodes profile a group of passes separately from the enclosing trace.
    const LOCAL_TRACE_PASSES: Option<u32> = None;

    fn describe_ports(&self, builder: &mut Builder<Self::Ports>) -> Self::Ports;

    fn execute(
        &self,
        ctx: &mut Run<'_, '_, Self::Ports>,
        ports: Self::Ports,
    ) -> Result<Self::Output>;

    fn handles(&self) -> Self::Ports {
        self.describe_ports(&mut Builder::new(Mode::Handles))
    }

    fn regions(&self) -> RegionRequirements {
        let mut b = Builder::new(Mode::Regions);
        self.describe_ports(&mut b);
        let sides = b
            .side_reads
            .into_iter()
            .map(|footprint| {
                b.reads
                    .iter()
                    .enumerate()
                    .map(|(i, r)| (i, footprint.unwrap_or(r.footprint)))
                    .collect()
            })
            .collect();
        RegionRequirements {
            inputs: b.reads,
            sides,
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
    /// The storage element visible to a shader, including any sample packing.
    type Element;

    fn data(self) -> DataType;
}

macro_rules! fixed_kind {
    ($kind:ident, $data:ident, $element:ty) => {
        pub(crate) struct $kind;

        impl Kind for $kind {
            type Element = $element;

            fn data(self) -> DataType {
                DataType::$data
            }
        }
    };
}

fixed_kind!(NormalizedCodeRgb, NormalizedCodeRgb, f32);
fixed_kind!(LinearCodeRgb, LinearCodeRgb, f32);
fixed_kind!(SignedCodeRgb, SignedCodeRgb, f32);
fixed_kind!(Detail, SignedDetail, f32);
fixed_kind!(CalibratedLayers, CalibratedLayers, f32);
fixed_kind!(RowOffsets, RowTable, [f32; 4]);
fixed_kind!(Sensor, CorrectedSensorRgb, f32);
fixed_kind!(Mask, HighlightMask, u32);
fixed_kind!(Clipping, HighlightEvidence, [f32; 4]);

pub(crate) struct Linear(pub ColorSpace);
pub(crate) struct Mapped(pub ColorSpace);

impl Kind for Linear {
    type Element = f32;

    fn data(self) -> DataType {
        DataType::LinearRgb(self.0)
    }
}

impl Kind for Mapped {
    type Element = f32;

    fn data(self) -> DataType {
        DataType::ToneMappedRgb(self.0)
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
    side_reads: Vec<Option<Footprint>>,
    types: Vec<DataType>,
    primary: Option<OutputPort<DataType>>,
    sides: Vec<OutputPort<DataType>>,
    reads: Vec<Input>,
    marker: PhantomData<fn() -> P>,
}

fn typed_output(name: &'static str, data: DataType, geometry: Geometry) -> OutputPort<DataType> {
    assert!(
        !matches!(data.storage(), Storage::LegacyEstimate),
        "output {name} has no exact layout for {data:?}"
    );
    OutputPort {
        name,
        data,
        geometry,
    }
}

impl<P> Builder<P> {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            inputs: 0,
            side_count: 0,
            side_reads: vec![],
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
            self.primary = Some(typed_output(name, t.data(), geometry));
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
        self.add_side(name, t, geometry, None)
    }

    /// This output reads every input with the specified footprint.
    pub(crate) fn side_with_footprint<T: Kind>(
        &mut self,
        name: &'static str,
        t: T,
        geometry: Geometry,
        footprint: Footprint,
    ) -> Out<P, T> {
        self.add_side(name, t, geometry, Some(footprint))
    }

    fn add_side<T: Kind>(
        &mut self,
        name: &'static str,
        t: T,
        geometry: Geometry,
        footprint: Option<Footprint>,
    ) -> Out<P, T> {
        if matches!(self.mode, Mode::Regions) {
            self.side_reads.push(footprint);
        }
        self.side_count += 1;
        if matches!(self.mode, Mode::Schema) {
            self.sides.push(typed_output(name, t.data(), geometry));
        }
        Out(self.side_count, PhantomData)
    }
}

/// An output in the graph that created it. The declaration fixes its kind.
/// Copying the ID lets consumers share it without borrowing the graph.
pub(crate) struct OutputId<T>(usize, PhantomData<fn() -> T>);

impl<T> Copy for OutputId<T> {}

impl<T> Clone for OutputId<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> OutputId<T> {
    pub(crate) fn index(self) -> usize {
        self.0
    }
}

pub(crate) struct Link<P, V>(usize, V, PhantomData<fn() -> P>);

impl<P, T> In<P, T> {
    pub(crate) fn bind(&self, output: OutputId<T>) -> Link<P, usize> {
        self.from(output.index())
    }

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

    pub(crate) fn id<T>(&self, port: &Out<P, T>) -> Result<OutputId<T>> {
        self.outputs
            .get(port.0)
            .map(|&index| OutputId(index, PhantomData))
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

impl<'a, T: Kind> Read<'a, T> {
    pub(crate) fn buffer(&self) -> &'a ReadGuard {
        self.0
    }

    pub(crate) fn binding(self) -> ReadBinding<'a, T::Element> {
        ReadBinding(self.0, PhantomData)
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
    pub(crate) fn buffer(&self) -> &ReadGuard {
        &self.buffer
    }
}

impl<T: Kind> Image<T> {
    pub(crate) fn binding(&mut self) -> WriteBinding<'_, T::Element> {
        WriteBinding(self.write(), PhantomData)
    }
}

/// A temporary plane can supply shader arguments but has no output slot.
pub(crate) struct Scratch<T>(ReadGuard, PhantomData<T>);

impl<T> Scratch<T> {
    pub(crate) fn write(&mut self) -> WriteBinding<'_, T> {
        WriteBinding(self.0.write(), PhantomData)
    }

    pub(crate) fn read(&self) -> ReadBinding<'_, T> {
        ReadBinding(&self.0, PhantomData)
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

impl<T: Returned> Returned for Option<T> {
    fn visit(self, f: impl FnMut(Product)) {
        if let Some(value) = self {
            value.visit(f)
        }
    }
}
impl<A: Returned, B: Returned> Returned for (A, B) {
    fn visit(self, mut f: impl FnMut(Product)) {
        self.0.visit(&mut f);
        self.1.visit(f);
    }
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

pub(crate) struct Table<T>(ReadGuard, PhantomData<T>);
pub(crate) struct Uniform<T>(ReadGuard, PhantomData<T>);

// Only the generated shader call needs to erase the element types.
pub(crate) struct ReadBinding<'a, T>(&'a ReadGuard, PhantomData<T>);
pub(crate) struct WriteBinding<'a, T>(WriteGuard<'a>, PhantomData<T>);

impl<'a, T> From<ReadBinding<'a, T>> for Binding<'a> {
    fn from(arg: ReadBinding<'a, T>) -> Self {
        Self::Read(arg.0)
    }
}

impl<'a, T> From<WriteBinding<'a, T>> for Binding<'a> {
    fn from(arg: WriteBinding<'a, T>) -> Self {
        Self::Write(arg.0)
    }
}

impl<'a, T> From<&'a Uniform<T>> for Binding<'a> {
    fn from(arg: &'a Uniform<T>) -> Self {
        Self::Read(&arg.0)
    }
}

impl<'a, T> From<&'a Table<T>> for Binding<'a> {
    fn from(arg: &'a Table<T>) -> Self {
        Self::Read(&arg.0)
    }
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
        let mut local =
            N::LOCAL_TRACE_PASSES.map(|passes| self.gpu.trace(profile.mode.gpu(), passes));
        let mut ctx = Run {
            gpu: self.gpu,
            extent: self.extent,
            input: self.input,
            required: self.required,
            profile,
            trace: local.as_mut().unwrap_or(trace),
            marker: PhantomData,
        };
        let result = node.execute(&mut ctx, node.handles())?;
        if let Some(trace) = local {
            self.gpu.finish_trace(&trace, profile)?;
        }
        Ok(result)
    }
}

/// Runs a node with all outputs requested at their declared grids.
#[cfg(test)]
pub(crate) fn run_for_test<N: PreparedNode>(
    gpu: &crate::gpu::Gpu,
    kind: &'static str,
    prepared: &N,
    extent: [u32; 2],
    inputs: &[&ReadGuard],
    profile: &mut Profile,
) -> Result<N::Output> {
    use super::RenderNode;

    let schema = prepared.ports();
    let declared: Vec<_> = std::iter::once(schema.primary)
        .chain(schema.sides)
        .map(|p| crate::gpu::DeclaredOutput {
            name: p.name,
            bytes: p.data.byte_len(p.geometry.resolve(extent)).unwrap().exact(),
        })
        .collect();
    let node = gpu.node_context(
        kind,
        &declared,
        declared.iter().map(|d| d.bytes.unwrap()).sum(),
        extent,
    );
    Invocation {
        gpu: &node,
        extent,
        required: &|_| true,
        input: &|slot| inputs[slot],
    }
    .run(prepared, profile, &mut crate::gpu::GpuTrace::default())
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
    pub(crate) fn read<T: Kind>(&self, p: In<P, T>) -> Read<'a, T> {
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

    pub(crate) fn table<T: bytemuck::Pod + Send + Sync + 'static>(
        &self,
        label: &str,
        values: &crate::recipe::Shared<T>,
    ) -> Result<Table<T>> {
        let buffer = self.gpu.upload_shared(label, values)?;
        Ok(Table(buffer, PhantomData))
    }

    pub(crate) fn scratch_plane<T: bytemuck::Pod>(&self, label: &str) -> Result<Scratch<T>> {
        let [w, h] = self.extent;
        let bytes = (u64::from(w) * u64::from(h))
            .checked_mul(size_of::<T>() as u64)
            .ok_or("scratch plane size overflow")?;
        Ok(Scratch(self.gpu.storage(label, bytes)?, PhantomData))
    }

    pub(crate) fn upload_table<T: bytemuck::Pod>(
        &self,
        label: &str,
        values: &[T],
    ) -> Result<Table<T>> {
        Ok(Table(self.gpu.upload(label, values)?, PhantomData))
    }

    pub(crate) fn uniform<T: bytemuck::Pod>(&self, value: &T) -> Result<Uniform<T>> {
        Ok(Uniform(self.gpu.uniform(value)?, PhantomData))
    }

    pub(crate) fn params(&self, value: [f32; 4]) -> Result<Uniform<ScalarParams>> {
        let [w, h] = self.extent;
        self.uniform(&ScalarParams {
            source: [w, h, 0, 0],
            value,
        })
    }

    pub(crate) fn dispatch(
        &mut self,
        kernel: Kernel,
        buffers: &mut [(u32, Binding<'_>)],
        [x, y]: [u32; 2],
    ) {
        let [w, h] = self.extent;
        self.gpu
            .dispatch(kernel, buffers, [w.div_ceil(x), h.div_ceil(y)], self.trace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "output clipping has no exact layout for HighlightEvidence")]
    fn rejects_estimated_primary() {
        Builder::<()>::new(Mode::Schema).primary("clipping", Clipping, Geometry::Inherited);
    }

    #[test]
    #[should_panic(expected = "output clipping has no exact layout for HighlightEvidence")]
    fn rejects_estimated_side_before_any_request() {
        let mut builder = Builder::<()>::new(Mode::Schema);
        builder.side_with_footprint("clipping", Clipping, Geometry::Inherited, Footprint::Global);
    }
}
