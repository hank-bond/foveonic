//! Describes node-local connections and support rules, and binds them for one invocation.
use crate::{
    color_space::ColorSpace,
    gpu::{Binding, Context, GpuTrace, Kernel, ReadGuard, WriteGuard},
    graph::{
        reach::{Input, RegionRequirements, SupportRule, Window},
        DataType, Graph, Ports,
    },
    profile::Profile,
    recipe::{Key, NodeParameters, RetainedBytes},
    source::Result,
};
use foveonic_engine::{Geometry, OutputPort};
use std::marker::PhantomData;

/// Most nodes use the same parameter visit for cache identity and retained storage.
/// A shared preparation also charges its owner once, even across multiple operations.
pub(crate) trait NodeIdentity {
    fn node_key(&self, output: &str) -> Key;
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()>;
}

impl<N: NodeParameters> NodeIdentity for N {
    fn node_key(&self, _: &str) -> Key {
        self.parameter_key()
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.visit(bytes);
        Some(())
    }
}

impl<N: NodeParameters + Send + Sync + 'static> NodeIdentity for std::sync::Arc<N> {
    fn node_key(&self, _: &str) -> Key {
        self.as_ref().parameter_key()
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, NodeParameters::visit);
        Some(())
    }
}

/// The same declaration supplies handles to recipes and execution, and
/// describes the layout and spatial reads the graph needs before execution.
pub(crate) trait PreparedNode {
    fn node_label(&self) -> &'static str;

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

    /// Validate the complete input set before the executor takes a rewrite buffer.
    fn bind(
        &self,
        extent: [u32; 2],
        input: &dyn Fn(usize) -> InputGrid,
    ) -> Result<Bound<Self::Ports>> {
        let mut builder = Builder::new(Mode::Bind { extent, input });
        let ports = self.describe_ports(&mut builder);
        if let Some(message) = builder.error {
            return Err(format!("{}: {message}", self.node_label()).into());
        }
        Ok(Bound {
            ports,
            rewrite: builder.rewrite,
        })
    }

    fn regions(&self) -> RegionRequirements {
        let mut b = Builder::new(Mode::Regions);
        self.describe_ports(&mut b);
        RegionRequirements {
            inputs: b.reads,
            overrides: b.overrides,
        }
    }
}

impl<N: PreparedNode> super::RenderNode for N {
    fn ports(&self) -> Ports {
        let mut b = Builder::new(Mode::Schema);
        self.describe_ports(&mut b);
        Ports {
            inputs: b.types,
            outputs: b.outputs,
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
        #[derive(Clone, Copy)]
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
fixed_kind!(UnsignedCodeRgb, UnsignedCodeRgb, f32);
fixed_kind!(Detail, SignedDetail, f32);
fixed_kind!(ShadowColorGuide, ShadowColorGuide, f32);
fixed_kind!(CalibratedLayers, CalibratedLayers, f32);
fixed_kind!(FilteredTiles, FilteredTiles, f32);
fixed_kind!(ConditionedTiles, ConditionedTiles, f32);
fixed_kind!(RatioTiles, RatioTiles, f32);
fixed_kind!(LuminanceRatio, LuminanceRatio, f32);
fixed_kind!(EdgeTiles, EdgeTiles, f32);
fixed_kind!(PatternSeedTiles, PatternSeedTiles, f32);
fixed_kind!(ScalarField, ScalarField, f32);
fixed_kind!(RowOffsets, RowTable, [f32; 4]);
fixed_kind!(SensorLayers, SensorLayers, f32);
fixed_kind!(CorrectedSensorBlue, CorrectedSensorBlue, f32);
fixed_kind!(Sensor, CorrectedSensorRgb, f32);
fixed_kind!(Mask, HighlightMask, u32);
fixed_kind!(SensorMask, SensorMask, f32);
fixed_kind!(Clipping, HighlightEvidence, [f32; 4]);

#[derive(Clone, Copy)]
pub(crate) struct Linear(pub ColorSpace);
#[derive(Clone, Copy)]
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

/// A node can transfer one input into a matching output. Only the invocation
/// owns the buffer. Recipes and planning use the same storage-free handles.
pub(crate) struct Rewrite<P, T> {
    input: In<P, T>,
    output: Out<P, T>,
}

impl<P, T> Rewrite<P, T> {
    pub(crate) fn input(&self) -> &In<P, T> {
        &self.input
    }

    pub(crate) fn output(&self) -> &Out<P, T> {
        &self.output
    }
}

/// One input and output of the same kind. A prepared pass-through shares the
/// input, while an active operation writes a separate output.
pub(crate) enum Unary<T> {
    Pass(Rewrite<Self, T>),
    Compute {
        input: In<Self, T>,
        output: Out<Self, T>,
    },
}

impl<T> Unary<T> {
    pub(crate) fn input(&self) -> &In<Self, T> {
        match self {
            Self::Pass(pair) => pair.input(),
            Self::Compute { input, .. } => input,
        }
    }

    pub(crate) fn output(&self) -> &Out<Self, T> {
        match self {
            Self::Pass(pair) => pair.output(),
            Self::Compute { output, .. } => output,
        }
    }
}

impl<T: Kind + Copy> Builder<'_, Unary<T>> {
    pub(crate) fn unary(
        &mut self,
        name: &'static str,
        kind: T,
        geometry: Geometry,
        support_rule: SupportRule,
        window: Window,
        passes_through: bool,
    ) -> Unary<T> {
        if passes_through {
            Unary::Pass(self.rewrite(name, kind, geometry, support_rule, window))
        } else {
            Unary::Compute {
                input: self.input(kind, support_rule, window),
                output: self.output(name, kind, geometry),
            }
        }
    }
}

pub(crate) struct RewriteSlots {
    pub input: usize,
    pub output: usize,
}

pub(crate) struct Bound<P> {
    ports: P,
    pub(crate) rewrite: Option<RewriteSlots>,
}

pub(crate) struct InputGrid {
    pub planned: [u32; 2],
    pub stored: [u32; 2],
    pub bytes: u64,
}

// Requesting just the handles during dispatch must not allocate the graph's
// type and support rule vectors again.
enum Mode<'a> {
    Bind {
        extent: [u32; 2],
        input: &'a dyn Fn(usize) -> InputGrid,
    },
    Handles,
    Schema,
    Regions,
}

pub(crate) struct Builder<'a, P> {
    mode: Mode<'a>,
    error: Option<String>,
    inputs: usize,
    output_count: usize,
    rewrite: Option<RewriteSlots>,
    overrides: Vec<(usize, SupportRule)>,
    types: Vec<DataType>,
    outputs: Vec<OutputPort<DataType>>,
    reads: Vec<Input>,
    marker: PhantomData<fn() -> P>,
}

impl<'a, P> Builder<'a, P> {
    fn new(mode: Mode<'a>) -> Self {
        Self {
            mode,
            error: None,
            inputs: 0,
            output_count: 0,
            rewrite: None,
            overrides: vec![],
            types: vec![],
            outputs: vec![],
            reads: vec![],
            marker: PhantomData,
        }
    }

    /// Only kernels prepared for a particular input grid constrain the invocation.
    pub(crate) fn require_extent(&mut self, expected: [u32; 2]) {
        if let Mode::Bind { extent, .. } = self.mode {
            if extent != expected {
                self.error = Some(format!("prepared for {expected:?}, received {extent:?}"));
            }
        }
    }

    pub(crate) fn input<T: Kind>(
        &mut self,
        t: T,
        support_rule: SupportRule,
        window: Window,
    ) -> In<P, T> {
        self.input_grid(t, Geometry::Inherited, support_rule, window)
    }

    pub(crate) fn input_grid<T: Kind>(
        &mut self,
        t: T,
        geometry: Geometry,
        support_rule: SupportRule,
        window: Window,
    ) -> In<P, T> {
        let slot = self.inputs;
        self.inputs += 1;
        match self.mode {
            Mode::Schema => self.types.push(t.data()),
            Mode::Regions => self.reads.push(Input {
                support_rule,
                window,
            }),
            Mode::Bind { extent, input } => {
                if self.error.is_none() {
                    let expected = geometry.resolve(extent);
                    let grid = input(slot);
                    if grid.planned != expected
                        || grid.stored != expected
                        || t.data().byte_len(expected) != Some(grid.bytes)
                    {
                        self.error = Some(format!(
                            "input {slot} expected {expected:?}, planned {:?}, received {:?} ({} bytes)",
                            grid.planned, grid.stored, grid.bytes
                        ));
                    }
                }
            }
            Mode::Handles => {}
        }
        In(slot, PhantomData)
    }

    pub(crate) fn output<T: Kind>(
        &mut self,
        name: &'static str,
        t: T,
        geometry: Geometry,
    ) -> Out<P, T> {
        let slot = self.output_count;
        self.output_count += 1;
        if matches!(self.mode, Mode::Schema) {
            self.outputs.push(OutputPort {
                name,
                data: t.data(),
                geometry,
            });
        }
        Out(slot, PhantomData)
    }

    pub(crate) fn rewrite<T: Kind + Copy>(
        &mut self,
        name: &'static str,
        kind: T,
        geometry: Geometry,
        support_rule: SupportRule,
        window: Window,
    ) -> Rewrite<P, T> {
        self.rewrite_as(name, kind, kind, geometry, support_rule, window)
    }

    pub(crate) fn rewrite_as<T: Kind>(
        &mut self,
        name: &'static str,
        source: T,
        destination: T,
        geometry: Geometry,
        support_rule: SupportRule,
        window: Window,
    ) -> Rewrite<P, T> {
        assert!(self.rewrite.is_none(), "only one rewrite per node");
        let input = self.input(source, support_rule, window);
        let output = self.output(name, destination, geometry);
        self.rewrite = Some(RewriteSlots {
            input: input.0,
            output: output.0,
        });
        Rewrite { input, output }
    }

    /// Use one support rule for all inputs when computing this output.
    pub(crate) fn output_with_support_rule<T: Kind>(
        &mut self,
        name: &'static str,
        t: T,
        geometry: Geometry,
        support_rule: SupportRule,
    ) -> Out<P, T> {
        let output = self.output(name, t, geometry);
        if matches!(self.mode, Mode::Regions) {
            self.overrides.push((output.0, support_rule));
        }
        output
    }
}

impl<P, T> Out<P, T> {
    pub(crate) fn slot(&self) -> usize {
        self.0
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
    /// Recover a typed connection where a recipe also accepts a legacy producer.
    pub(crate) fn output_id<T: Kind>(&self, index: usize, kind: T) -> Result<OutputId<T>> {
        if self.outputs.get(index).map(|o| o.data) != Some(kind.data()) {
            return Err("output does not match the requested type".into());
        }
        Ok(OutputId(index, PhantomData))
    }

    pub(crate) fn connect<N: PreparedNode + Into<crate::graph::Operation>, const K: usize>(
        &mut self,
        node: N,
        scope: &str,
        wire: impl FnOnce(&N::Ports) -> Result<[Link<N::Ports, usize>; K]>,
    ) -> Result<Connected<'_, N::Ports>> {
        let ports = node.handles();
        let inputs = ordered_inputs(wire(&ports)?)?;
        let first = self.add_scoped(node.into(), &inputs, scope)?;
        Ok(Connected {
            ports,
            outputs: &self.nodes[self.outputs[first].producer].outputs,
        })
    }
}

pub(crate) struct Read<'a, T> {
    buffer: &'a ReadGuard,
    marker: PhantomData<T>,
}

impl<'a, T: Kind> Read<'a, T> {
    pub(crate) fn buffer(&self) -> &'a ReadGuard {
        self.buffer
    }

    pub(crate) fn binding(&self) -> ReadBinding<'a, T::Element> {
        ReadBinding(self.buffer, PhantomData)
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
    pub(crate) fn read(&self) -> ReadBinding<'_, T::Element> {
        ReadBinding(&self.buffer, PhantomData)
    }

    pub(crate) fn binding(&mut self) -> WriteBinding<'_, T::Element> {
        WriteBinding(self.write(), PhantomData)
    }
}

/// A full overwrite can read the original directly when another reader keeps it.
pub(crate) struct RewriteTarget<T> {
    pub output: Image<T>,
    source: Option<ReadGuard>,
}

impl<T: Kind> RewriteTarget<T> {
    pub(crate) fn bindings(
        &mut self,
    ) -> (
        Option<ReadBinding<'_, T::Element>>,
        WriteBinding<'_, T::Element>,
    ) {
        let source = self
            .source
            .as_ref()
            .map(|buffer| ReadBinding(buffer, PhantomData));
        (source, self.output.binding())
    }
}

pub(crate) enum InitialContents {
    Zeroed,
    /// Every sample must be written before it is read. Recycled bytes may remain.
    Unspecified,
}

/// A temporary plane can supply shader arguments but has no output slot.
pub(crate) struct Scratch<T>(ReadGuard, PhantomData<T>);

impl<T, const N: usize> Scratch<[T; N]> {
    pub(crate) fn flatten(self) -> Scratch<T> {
        Scratch(self.0, PhantomData)
    }
}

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

impl<T> Table<T> {
    pub(crate) fn binding(&self) -> ReadBinding<'_, T> {
        ReadBinding(&self.0, PhantomData)
    }
}
pub(crate) struct Uniform<T>(ReadGuard, PhantomData<T>);

// Only the generated shader call needs to erase the element types.
#[derive(Clone, Copy)]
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
    pub(crate) rewrite: Option<ReadGuard>,
    pub(crate) required: &'a dyn Fn(usize) -> bool,
}

impl<'a> Invocation<'a> {
    pub(crate) fn run<N: PreparedNode>(
        self,
        node: &N,
        bound: Bound<N::Ports>,
        profile: &mut Profile,
        trace: &mut GpuTrace,
    ) -> Result<N::Output> {
        let mut ctx = Run {
            gpu: self.gpu,
            extent: self.extent,
            input: self.input,
            rewrite: self.rewrite,
            required: self.required,
            pending_local_passes: N::LOCAL_TRACE_PASSES,
            local: None,
            profile,
            trace,
            marker: PhantomData,
        };
        let result = node.execute(&mut ctx, bound.ports)?;
        ctx.finish_local_trace()?;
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
    let inputs = inputs.iter().map(|&i| (i, extent)).collect::<Vec<_>>();
    run_for_test_with_grids(gpu, kind, prepared, extent, &inputs, profile)
}

#[cfg(test)]
pub(crate) fn run_for_test_with_grids<N: PreparedNode>(
    gpu: &crate::gpu::Gpu,
    kind: &'static str,
    prepared: &N,
    extent: [u32; 2],
    inputs: &[(&ReadGuard, [u32; 2])],
    profile: &mut Profile,
) -> Result<N::Output> {
    use super::RenderNode;

    let schema = prepared.ports();
    let declared: Vec<_> = schema
        .outputs
        .into_iter()
        .map(|p| crate::gpu::DeclaredOutput {
            name: p.name,
            bytes: p.data.byte_len(p.geometry.resolve(extent)).unwrap(),
        })
        .collect();
    let node = gpu.node_context(
        kind,
        &declared,
        declared.iter().map(|d| d.bytes).sum(),
        extent,
    );
    let bound = prepared.bind(extent, &|slot| {
        let (buffer, grid) = inputs[slot];
        InputGrid {
            planned: grid,
            stored: grid,
            bytes: buffer.size(),
        }
    })?;
    Invocation {
        gpu: &node,
        rewrite: bound
            .rewrite
            .as_ref()
            .map(|pair| inputs[pair.input].0.clone()),
        extent,
        required: &|_| true,
        input: &|slot| inputs[slot].0,
    }
    .run(
        prepared,
        bound,
        profile,
        &mut crate::gpu::GpuTrace::default(),
    )
}

pub(crate) struct Run<'a, 'r, P> {
    pub(crate) gpu: &'a Context<'a>,
    pub(crate) extent: [u32; 2],
    input: &'a dyn Fn(usize) -> &'a ReadGuard,
    rewrite: Option<ReadGuard>,
    required: &'a dyn Fn(usize) -> bool,
    pub(crate) profile: &'r mut Profile,
    trace: &'r mut GpuTrace,
    pending_local_passes: Option<u32>,
    local: Option<GpuTrace>,
    marker: PhantomData<fn() -> P>,
}

impl<'a, 'r, P> Run<'a, 'r, P> {
    pub(crate) fn read<T: Kind>(&self, p: In<P, T>) -> Read<'a, T> {
        Read {
            buffer: (self.input)(p.0),
            marker: PhantomData,
        }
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

    fn take_rewrite<T>(&mut self, port: Rewrite<P, T>) -> Result<(Image<T>, &'static str)> {
        let slot = port.output.slot();
        let buffer = self.rewrite.take().expect("declared rewrite input");
        let crate::gpu::DeclaredOutput { name, bytes } = self.gpu.declared_output(slot);
        if buffer.size() != bytes {
            return Err("rewrite input length differs from the declared output".into());
        }
        Ok((
            Image {
                slot,
                buffer,
                marker: PhantomData,
            },
            name,
        ))
    }

    pub(crate) fn forward<T>(&mut self, port: Rewrite<P, T>) -> Result<Image<T>> {
        self.take_rewrite(port).map(|(image, _)| image)
    }

    /// Use when a kernel can write every output sample from a separate source.
    pub(crate) fn rewrite_or_output<T>(&mut self, port: Rewrite<P, T>) -> Result<RewriteTarget<T>> {
        let mut output = self.forward(port)?;
        let source = if self.gpu.take_for_rewrite(&output.buffer) {
            None
        } else {
            let fresh = self.gpu.output(output.slot)?;
            Some(std::mem::replace(&mut output.buffer, fresh))
        };
        Ok(RewriteTarget { output, source })
    }

    pub(crate) fn rewrite<T>(&mut self, port: Rewrite<P, T>) -> Result<Image<T>> {
        let (mut image, name) = self.take_rewrite(port)?;
        image.buffer = self.gpu.own_or_copy(image.buffer, name)?;
        Ok(image)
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

    pub(crate) fn scratch_plane<T: bytemuck::Pod>(
        &self,
        label: &str,
        initial: InitialContents,
    ) -> Result<Scratch<T>> {
        self.scratch_plane_over(label, initial, self.extent)
    }

    pub(crate) fn scratch_plane_over<T: bytemuck::Pod>(
        &self,
        label: &str,
        initial: InitialContents,
        [w, h]: [u32; 2],
    ) -> Result<Scratch<T>> {
        let bytes = (u64::from(w) * u64::from(h))
            .checked_mul(size_of::<T>() as u64)
            .ok_or("scratch plane size overflow")?;
        let buffer = match initial {
            InitialContents::Zeroed => self.gpu.storage(label, bytes)?,
            InitialContents::Unspecified => self.gpu.output_storage(label, bytes)?,
        };
        Ok(Scratch(buffer, PhantomData))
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

    /// Reserve a local trace when the pass count depends on the input grid.
    pub(crate) fn start_local_trace(&mut self, passes: u32) {
        self.pending_local_passes = Some(passes);
    }

    /// Finish a group of generated calls before a separately profiled pass.
    pub(crate) fn finish_local_trace(&mut self) -> Result<()> {
        if let Some(trace) = self.local.take() {
            self.gpu.finish_trace(&trace, self.profile)?;
        }
        Ok(())
    }

    pub(crate) fn dispatch(
        &mut self,
        kernel: Kernel,
        buffers: &mut [(u32, Binding<'_>)],
        [x, y]: [u32; 2],
        [w, h]: [u32; 2],
    ) {
        // A node that forwards its input needs no timestamp queries.
        if let Some(passes) = self.pending_local_passes.take() {
            self.local = Some(self.gpu.trace(self.profile.mode.gpu(), passes));
        }
        self.gpu.dispatch(
            kernel,
            buffers,
            [w.div_ceil(x), h.div_ceil(y)],
            self.local.as_mut().unwrap_or(self.trace),
        )
    }
}
