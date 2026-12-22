//! Describes node-local connections and support rules, and binds them for one invocation.
use crate::{
    color_space::ColorSpace,
    gpu::{Binding, Context, ReadGuard, WriteGuard},
    graph::{
        reach::{Input, RegionRequirements, SupportRule, Window},
        DataType, Graph, Ports,
    },
    profile::ForcedCopy,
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
    /// Until migration is complete, only opt in once every path is covered.
    /// A declared zero is distinct from an operation still using an estimate.
    const DECLARES_SCRATCH: bool = false;

    fn node_label(&self) -> &'static str;

    type Ports;
    type Output: Returned;
    fn describe_ports(&self, builder: &mut Builder<Self::Ports>) -> Self::Ports;

    fn execute(&self, ctx: &mut Run<'_, Self::Ports>, ports: Self::Ports) -> Result<Self::Output>;

    fn declared_scratch_bytes(
        &self,
        extent: [u32; 2],
        required: &[bool],
        outputs: &[crate::gpu::DeclaredOutput],
    ) -> Option<u64> {
        let mut builder = Builder::new(Mode::Size {
            extent,
            required,
            outputs,
        });
        self.describe_ports(&mut builder);
        builder.scratch_bytes
    }

    fn handles(&self) -> Self::Ports {
        self.describe_ports(&mut Builder::new(Mode::Handles))
    }

    /// Validate the complete input set before the executor takes a rewrite buffer.
    fn bind(
        &self,
        extent: [u32; 2],
        required: &dyn Fn(usize) -> bool,
        input: &dyn Fn(usize) -> InputGrid,
    ) -> Result<Bound<Self::Ports>> {
        let mut builder = Builder::new(Mode::Bind {
            extent,
            input,
            required,
        });
        let ports = self.describe_ports(&mut builder);
        if let Some(message) = builder.error {
            return Err(format!("{}: {message}", self.node_label()).into());
        }
        Ok(Bound {
            ports,
            rewrite: builder.rewrite,
            scratch_input: builder.scratch_input,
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

fixed_kind!(BrightnessGuide, BrightnessGuide, f32);
fixed_kind!(AdaptiveToneFit, AdaptiveToneFit, f32);
fixed_kind!(DehazeAnalysis, DehazeAnalysis, [f32; 4]);
fixed_kind!(NormalizedCodeRgb, NormalizedCodeRgb, f32);
fixed_kind!(LinearCodeRgb, LinearCodeRgb, f32);
fixed_kind!(SignedCodeRgb, SignedCodeRgb, f32);
fixed_kind!(UnsignedCodeRgb, UnsignedCodeRgb, f32);
fixed_kind!(Detail, SignedDetail, f32);
fixed_kind!(Monochrome, Monochrome, f32);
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
fixed_kind!(BlackLevels, BlackLevels, f32);
fixed_kind!(Histogram, Histogram, u32);
fixed_kind!(SensorLayers, SensorLayers, f32);
fixed_kind!(CorrectedSensorBlue, CorrectedSensorBlue, f32);
fixed_kind!(Sensor, CorrectedSensorRgb, f32);
fixed_kind!(Mask, HighlightMask, u32);
fixed_kind!(DefectMap, DefectMap, u32);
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

/// An input that the node may change privately without returning it.
pub(crate) struct ScratchInput<P, T>(In<P, T>);

impl<P, T> ScratchInput<P, T> {
    pub(crate) fn bind(&self, source: OutputId<T>) -> Link<P, usize> {
        self.0.bind(source)
    }
}

pub(crate) struct Out<P, T>(usize, PhantomData<fn() -> (P, T)>);

/// A node can transfer one input into a matching output. Only the invocation
/// owns the buffer. Recipes and planning use the same storage-free handles.
pub(crate) struct Rewrite<P, T> {
    input: In<P, T>,
    output: Out<P, T>,
}

impl<P, T> Rewrite<P, T> {
    pub(crate) fn slots(&self) -> RewriteSlots {
        RewriteSlots {
            input: self.input.0,
            output: self.output.0,
        }
    }

    pub(crate) fn input(&self) -> &In<P, T> {
        &self.input
    }

    pub(crate) fn output(&self) -> &Out<P, T> {
        &self.output
    }
}

/// One input and output of the same kind. A prepared pass-through shares the
/// input, while an active operation writes a separate output.
pub(crate) enum Transform<P, T> {
    Pass(Rewrite<P, T>),
    Compute { input: In<P, T>, output: Out<P, T> },
}

impl<P, T> Transform<P, T> {
    pub(crate) fn input(&self) -> &In<P, T> {
        match self {
            Self::Pass(pair) => pair.input(),
            Self::Compute { input, .. } => input,
        }
    }

    pub(crate) fn output(&self) -> &Out<P, T> {
        match self {
            Self::Pass(pair) => pair.output(),
            Self::Compute { output, .. } => output,
        }
    }
}

impl<P> Builder<'_, P> {
    pub(crate) fn transform<T: Kind + Copy>(
        &mut self,
        name: &'static str,
        kind: T,
        geometry: Geometry,
        support_rule: SupportRule,
        window: Window,
        passes_through: bool,
    ) -> Transform<P, T> {
        if passes_through {
            Transform::Pass(self.rewrite(name, kind, geometry, support_rule, window))
        } else {
            Transform::Compute {
                input: self.input(kind, support_rule, window),
                output: self.output(name, kind, geometry),
            }
        }
    }
}

pub(crate) struct Unary<T> {
    pub image: Transform<Self, T>,
}

impl<T> Unary<T> {
    pub(crate) fn input(&self) -> &In<Self, T> {
        self.image.input()
    }

    pub(crate) fn output(&self) -> &Out<Self, T> {
        self.image.output()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RewriteSlots {
    pub input: usize,
    pub output: usize,
}

pub(crate) struct Bound<P> {
    ports: P,
    pub(crate) rewrite: Option<RewriteSlots>,
    pub(crate) scratch_input: Option<usize>,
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
        required: &'a dyn Fn(usize) -> bool,
    },
    Handles,
    Size {
        extent: [u32; 2],
        required: &'a [bool],
        outputs: &'a [crate::gpu::DeclaredOutput],
    },
    Schema,
    Regions,
}

pub(crate) struct Builder<'a, P> {
    mode: Mode<'a>,
    error: Option<String>,
    inputs: usize,
    output_count: usize,
    scratch_bytes: Option<u64>,
    rewrite: Option<RewriteSlots>,
    scratch_input: Option<usize>,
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
            scratch_bytes: Some(0),
            rewrite: None,
            scratch_input: None,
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
            Mode::Bind { extent, input, .. } => {
                if self.error.is_none() {
                    let grid = input(slot);
                    // Fixed tables describe the photo that produced them, even
                    // when a patch on a different grid reads the whole table.
                    let data = t.data();
                    let expected = match (geometry, data.storage()) {
                        (Geometry::Inherited, super::Storage::Fixed(_)) => grid.planned,
                        _ => geometry.resolve(extent),
                    };
                    if grid.planned != expected
                        || grid.stored != expected
                        || data.byte_len(expected) != Some(grid.bytes)
                    {
                        self.error = Some(format!(
                            "input {slot} expected {expected:?}, planned {:?}, received {:?} ({} bytes)",
                            grid.planned, grid.stored, grid.bytes
                        ));
                    }
                }
            }
            Mode::Handles | Mode::Size { .. } => {}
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

    pub(crate) fn scratch_input<T: Kind>(
        &mut self,
        t: T,
        support_rule: SupportRule,
        window: Window,
    ) -> ScratchInput<P, T> {
        let input = self.input(t, support_rule, window);
        assert!(
            self.scratch_input.replace(input.0).is_none(),
            "only one scratch input per node"
        );
        ScratchInput(input)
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
    pub(crate) fn slot(&self) -> usize {
        self.0
    }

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
    /// Recover the expected type after a recipe boundary erased it.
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
        let outputs = self.insert_node(node.into(), &inputs, scope)?;
        Ok(Connected { ports, outputs })
    }
}

pub(crate) struct Read<'a, T> {
    buffer: &'a ReadGuard,
    pub description: Option<&'a crate::image::Description>,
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
    #[cfg(test)]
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

#[derive(Clone, Copy)]
pub(crate) enum InitialContents {
    Zeroed,
    /// Every sample must be written before it is read. Recycled bytes may remain.
    Unspecified,
}

pub(crate) struct Slot<P, T> {
    name: &'static str,
    initial: InitialContents,
    grid: Option<[u32; 2]>,
    marker: PhantomData<fn() -> (P, T)>,
}

pub(crate) struct UniformSlot<P, T> {
    bound: bool,
    marker: PhantomData<fn() -> (P, T)>,
}

pub(crate) struct TableSlot<P, T> {
    label: &'static str,
    len: usize,
    bound: bool,
    kind: PhantomData<fn() -> (P, T)>,
}
impl<P> Builder<'_, P> {
    /// A kernel can require an output as temporary storage even when the
    /// graph has no reader for it. Requested outputs are already counted.
    pub(crate) fn always_written<T>(&mut self, output: &Out<P, T>) {
        if let Mode::Size {
            outputs, required, ..
        } = self.mode
        {
            if !required[output.slot()] {
                self.charge(Some(outputs[output.slot()].bytes));
            }
        }
    }

    pub(crate) fn needed<T>(&self, output: &Out<P, T>) -> bool {
        match self.mode {
            Mode::Size { required, .. } => required[output.slot()],
            Mode::Bind { required, .. } => required(output.slot()),
            _ => false,
        }
    }

    pub(crate) fn charge(&mut self, bytes: Option<u64>) {
        if !matches!(self.mode, Mode::Size { .. }) {
            return;
        }
        self.scratch_bytes = self
            .scratch_bytes
            .and_then(|total| total.checked_add(bytes?));
    }

    pub(crate) fn plane<T: bytemuck::Pod>(
        &mut self,
        name: &'static str,
        initial: InitialContents,
        geometry: Geometry,
    ) -> Slot<P, T> {
        let grid = match self.mode {
            Mode::Size { extent, .. } => {
                self.charge(Scratch::<T>::plane_bytes(geometry.resolve(extent)));
                None
            }
            Mode::Bind { extent, .. } => Some(geometry.resolve(extent)),
            _ => None,
        };
        Slot {
            name,
            initial,
            grid,
            marker: PhantomData,
        }
    }

    pub(crate) fn table_slot<T: bytemuck::Pod>(
        &mut self,
        label: &'static str,
        len: usize,
    ) -> TableSlot<P, T> {
        self.charge(crate::render::allocation::uploaded_bytes::<T>(len));
        TableSlot {
            label,
            len,
            bound: matches!(self.mode, Mode::Bind { .. }),
            kind: PhantomData,
        }
    }
    pub(crate) fn over_grid<T>(
        &mut self,
        f: impl FnOnce(&mut Self, [u32; 2]) -> Result<T>,
    ) -> Option<T> {
        let grid = match self.mode {
            Mode::Size { extent: dims, .. } | Mode::Bind { extent: dims, .. } => dims,
            _ => return None,
        };
        match f(self, grid) {
            Ok(plan) => Some(plan),
            Err(err) => {
                self.error = Some(err.to_string());
                self.scratch_bytes = None;
                None
            }
        }
    }

    pub(crate) fn uniform<T: bytemuck::Pod>(&mut self) -> UniformSlot<P, T> {
        self.charge(crate::render::allocation::uploaded_bytes::<T>(1));
        UniformSlot {
            bound: matches!(self.mode, Mode::Bind { .. }),
            marker: PhantomData,
        }
    }
}

impl<P> Run<'_, P> {
    pub(crate) fn acquire<T: bytemuck::Pod>(&self, slot: Slot<P, T>) -> Result<Scratch<T>> {
        let grid = slot.grid.ok_or("not an invocation slot")?;
        Scratch::plane(self.gpu, slot.name, slot.initial, grid)
    }

    pub(crate) fn upload_uniform<T: bytemuck::Pod>(
        &self,
        slot: UniformSlot<P, T>,
        value: &T,
    ) -> Result<Uniform<T>> {
        if !slot.bound {
            return Err("not an invocation slot".into());
        }
        self.uniform(value)
    }
}

/// A temporary plane can supply shader arguments but has no output slot.
pub(crate) struct Scratch<T>(ReadGuard, PhantomData<T>);

impl Scratch<f32> {
    pub(crate) fn upload_sensor(
        gpu: &Context,
        label: &str,
        samples: &crate::source::SensorSamples,
    ) -> Result<Self> {
        Ok(Self(gpu.upload_sensor(label, samples)?, PhantomData))
    }
}

impl<T, const N: usize> Scratch<[T; N]> {
    pub(crate) fn flatten(self) -> Scratch<T> {
        Scratch(self.0, PhantomData)
    }
}

impl<T: bytemuck::Pod> Scratch<T> {
    pub(crate) fn upload(gpu: &Context, label: &str, values: &[T]) -> Result<Self> {
        Ok(Scratch(gpu.upload(label, values)?, PhantomData))
    }
    fn plane_bytes([w, h]: [u32; 2]) -> Option<u64> {
        (u64::from(w) * u64::from(h)).checked_mul(size_of::<T>() as u64)
    }

    pub(crate) fn plane(
        gpu: &Context,
        label: &str,
        initial: InitialContents,
        [w, h]: [u32; 2],
    ) -> Result<Self> {
        let bytes = Self::plane_bytes([w, h]).ok_or("scratch plane size overflow")?;
        let buffer = match initial {
            InitialContents::Zeroed => gpu.storage(label, bytes)?,
            InitialContents::Unspecified => gpu.output_storage(label, bytes)?,
        };
        Ok(Scratch(buffer, PhantomData))
    }
}

impl<T> Scratch<T> {
    pub(crate) fn into_buffer(self) -> ReadGuard {
        self.0
    }

    pub(crate) fn buffer(&self) -> &ReadGuard {
        &self.0
    }

    pub(crate) fn copy_from(&mut self, gpu: &Context, source: ReadBinding<'_, T>) {
        gpu.copy(source.0, self.0.write(), source.0.size());
    }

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

impl ScalarParams {
    pub(crate) fn new([w, h]: [u32; 2], value: [f32; 4]) -> Self {
        Self {
            source: [w, h, 0, 0],
            value,
        }
    }
}

pub(crate) struct Table<T>(ReadGuard, PhantomData<T>);

impl<T> Table<T> {
    pub(crate) fn binding(&self) -> ReadBinding<'_, T> {
        ReadBinding(&self.0, PhantomData)
    }
}
pub(crate) struct Uniform<T>(ReadGuard, PhantomData<T>);
impl<T: bytemuck::Pod> Uniform<T> {
    pub(crate) fn new(gpu: &Context, value: &T) -> Result<Self> {
        Ok(Uniform(gpu.uniform(value)?, PhantomData))
    }
}

// Only the generated shader call needs to erase the element types.
#[derive(Clone, Copy)]
pub(crate) struct ReadBinding<'a, T>(&'a ReadGuard, PhantomData<T>);
impl<T> ReadBinding<'_, T> {
    // Flattening private planes for a scalar shader loses the channel and tile counts.
    pub(crate) fn check_size<const N: usize>(&self, dimensions: [u32; N]) -> Result<()> {
        let bytes = dimensions
            .into_iter()
            .try_fold(size_of::<T>() as u64, |bytes, length| {
                bytes.checked_mul(u64::from(length))
            });
        if bytes != Some(self.0.size()) {
            return Err(format!(
                "buffer has {} bytes, expected dimensions {dimensions:?} of {}-byte elements",
                self.0.size(),
                size_of::<T>()
            )
            .into());
        }
        Ok(())
    }
}
impl<'a, T, const N: usize> ReadBinding<'a, [T; N]> {
    pub(crate) fn flatten(self) -> ReadBinding<'a, T> {
        ReadBinding(self.0, PhantomData)
    }
}
impl<'a> ReadBinding<'a, f32> {
    pub(crate) fn linear_rgb(image: &'a crate::image::RenderedImage) -> Option<(Self, ColorSpace)> {
        let description = image.description();
        let crate::image::Space::LinearRgb(space) = description.space else {
            return None;
        };
        (description.checked_byte_len() == Some(image.buffer().size()))
            .then_some((Self(image.buffer(), PhantomData), space))
    }
}
#[cfg(test)]
impl<'a, T> ReadBinding<'a, T> {
    pub(crate) fn new(buffer: &'a ReadGuard) -> Self {
        Self(buffer, PhantomData)
    }
}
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

type InputValue<'a> = (&'a ReadGuard, Option<&'a crate::image::Description>);

pub(crate) struct Transfer {
    pub buffer: ReadGuard,
    pub copy: Option<ForcedCopy>,
}

impl Transfer {
    fn writable(
        self,
        gpu: &Context,
        label: &str,
        copies: &mut Vec<ForcedCopy>,
    ) -> Result<ReadGuard> {
        let (buffer, copied) = gpu.own_or_copy(self.buffer, label)?;
        if let Some(event) = self.copy.filter(|_| copied) {
            copies.push(event)
        }
        Ok(buffer)
    }
}

type Importer<'a> = &'a dyn Fn(super::boundary::Import) -> Result<ReadGuard>;

type ClippingProvider<'a> =
    &'a dyn Fn(Option<crate::render::WorkingGrid>) -> Result<crate::recipe::Shared<u32>>;

pub(crate) struct Invocation<'a> {
    pub(crate) import: Importer<'a>,
    pub(crate) gpu: &'a Context<'a>,
    pub(crate) clipping: ClippingProvider<'a>,
    pub(crate) check: &'a dyn Fn() -> Result<()>,
    pub(crate) extent: [u32; 2],
    pub(crate) input: &'a dyn Fn(usize) -> InputValue<'a>,
    pub(crate) rewrite: Option<Transfer>,
    pub(crate) scratch_input: Option<Transfer>,
    pub(crate) copies: &'a mut Vec<ForcedCopy>,
    pub(crate) required: &'a dyn Fn(usize) -> bool,
}

impl<'a> Invocation<'a> {
    pub(crate) fn run<N: PreparedNode>(
        self,
        node: &N,
        bound: Bound<N::Ports>,
    ) -> Result<N::Output> {
        let mut ctx = Run {
            import: self.import,
            gpu: self.gpu,
            clipping: self.clipping,
            check: self.check,
            extent: self.extent,
            input: self.input,
            rewrite: self.rewrite,
            scratch_input: self.scratch_input,
            copies: self.copies,
            required: self.required,
            marker: PhantomData,
        };
        node.execute(&mut ctx, bound.ports)
    }
}

/// Bind scratch declarations for a kernel run outside a graph, such as calibration training.
impl Builder<'_, ()> {
    pub(crate) fn kernel(extent: [u32; 2]) -> Self {
        Self::new(Mode::Bind {
            extent,
            required: &|_| unreachable!(),
            input: &|_| unreachable!(),
        })
    }
}

/// Check total requests in a run with fresh outputs and no cached uploads.
/// Early releases can make the simultaneous peak smaller.
#[cfg(test)]
pub(crate) fn check_allocation<N: PreparedNode>(
    gpu: &crate::gpu::Gpu,
    kind: &'static str,
    node: &N,
    extent: [u32; 2],
    inputs: &[(&ReadGuard, [u32; 2])],
    required: &[bool],
) -> N::Output {
    check_allocation_with_clipping(gpu, kind, node, extent, inputs, required, &|_| {
        Err("missing clipping evidence".into())
    })
}

#[cfg(test)]
pub(crate) fn check_allocation_with_clipping<N: PreparedNode>(
    gpu: &crate::gpu::Gpu,
    kind: &'static str,
    node: &N,
    extent: [u32; 2],
    inputs: &[(&ReadGuard, [u32; 2])],
    required: &[bool],
    clipping: ClippingProvider<'_>,
) -> N::Output {
    assert!(N::DECLARES_SCRATCH);
    let outputs = test_outputs(node, extent);
    assert_eq!(outputs.len(), required.len());
    let scratch = node
        .declared_scratch_bytes(extent, required, &outputs)
        .unwrap();
    let output_bytes: u64 = outputs
        .iter()
        .zip(required)
        .filter(|(_, needed)| **needed)
        .map(|(port, _)| port.bytes)
        .sum();
    let before = gpu.activity();
    let result = run_test(
        gpu,
        kind,
        node,
        extent,
        inputs,
        &mut Default::default(),
        &|slot| required[slot],
        clipping,
    )
    .unwrap();
    let work = gpu.activity().since(before);
    assert_eq!(
        work.storage_bytes + work.uniform_bytes + work.upload_bytes,
        output_bytes + scratch,
        "{kind} {extent:?} outputs {required:?}"
    );
    result
}

/// Runs a node with all outputs requested at their declared grids.
#[cfg(test)]
pub(crate) fn run_for_test<N: PreparedNode>(
    gpu: &crate::gpu::Gpu,
    kind: &'static str,
    prepared: &N,
    extent: [u32; 2],
    inputs: &[&ReadGuard],
    profile: &mut crate::profile::Profile,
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
    profile: &mut crate::profile::Profile,
) -> Result<N::Output> {
    run_for_test_outputs(gpu, kind, prepared, extent, inputs, &|_| true, profile)
}

#[cfg(test)]
pub(crate) fn run_for_test_outputs<N: PreparedNode>(
    gpu: &crate::gpu::Gpu,
    kind: &'static str,
    prepared: &N,
    extent: [u32; 2],
    inputs: &[(&ReadGuard, [u32; 2])],
    required: &dyn Fn(usize) -> bool,
    profile: &mut crate::profile::Profile,
) -> Result<N::Output> {
    run_test(
        gpu,
        kind,
        prepared,
        extent,
        inputs,
        profile,
        required,
        &|_| Err("missing clipping evidence".into()),
    )
}

#[cfg(test)]
pub(crate) fn test_outputs(
    node: &impl super::RenderNode,
    extent: [u32; 2],
) -> Vec<crate::gpu::DeclaredOutput> {
    node.ports()
        .outputs
        .into_iter()
        .map(|port| crate::gpu::DeclaredOutput {
            name: port.name,
            bytes: port.data.byte_len(port.geometry.resolve(extent)).unwrap(),
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn run_test<N: PreparedNode>(
    gpu: &crate::gpu::Gpu,
    kind: &'static str,
    prepared: &N,
    extent: [u32; 2],
    inputs: &[(&ReadGuard, [u32; 2])],
    profile: &mut crate::profile::Profile,
    required: &dyn Fn(usize) -> bool,
    clipping: ClippingProvider<'_>,
) -> Result<N::Output> {
    let declared = test_outputs(prepared, extent);
    let mut node = gpu.node_context(kind, &declared).timed(profile.mode);
    let bound = prepared.bind(extent, required, &|slot| {
        let (buffer, grid) = inputs[slot];
        InputGrid {
            planned: grid,
            stored: grid,
            bytes: buffer.size(),
        }
    })?;
    let value = Invocation {
        import: &|_| Err("test has no external input".into()),
        gpu: &node,
        clipping,
        check: &|| Ok(()),
        rewrite: bound.rewrite.as_ref().map(|pair| Transfer {
            buffer: inputs[pair.input].0.clone(),
            copy: None,
        }),
        scratch_input: bound.scratch_input.map(|slot| Transfer {
            buffer: inputs[slot].0.clone(),
            copy: None,
        }),
        copies: &mut profile.copies,
        extent,
        required,
        input: &|slot| (inputs[slot].0, None),
    }
    .run(prepared, bound)?;
    for pending in node.finish_timings() {
        pending.collect(gpu, profile)?;
    }
    Ok(value)
}

pub(crate) struct Run<'a, P> {
    import: Importer<'a>,
    pub(crate) gpu: &'a Context<'a>,
    pub(crate) clipping: ClippingProvider<'a>,
    pub(crate) check: &'a dyn Fn() -> Result<()>,
    pub(crate) extent: [u32; 2],
    input: &'a dyn Fn(usize) -> InputValue<'a>,
    rewrite: Option<Transfer>,
    scratch_input: Option<Transfer>,
    copies: &'a mut Vec<ForcedCopy>,
    required: &'a dyn Fn(usize) -> bool,
    marker: PhantomData<fn() -> P>,
}

impl<'a> Run<'a, ()> {
    pub(crate) fn kernel(
        gpu: &'a Context<'a>,
        extent: [u32; 2],
        copies: &'a mut Vec<ForcedCopy>,
    ) -> Self {
        Self {
            import: &|_| unreachable!(),
            gpu,
            clipping: &|_| unreachable!(),
            check: &|| Ok(()),
            extent,
            input: &|_| unreachable!(),
            rewrite: None,
            scratch_input: None,
            copies,
            required: &|_| unreachable!(),
            marker: PhantomData,
        }
    }
}

impl Run<'_, super::boundary::InputPorts> {
    pub(super) fn import(
        &self,
        port: Out<super::boundary::InputPorts, super::boundary::Storage>,
        kind: super::boundary::Import,
    ) -> Result<Image<super::boundary::Storage>> {
        self.publish(port, (self.import)(kind)?)
    }
}

impl<'a, P> Run<'a, P> {
    pub(crate) fn read<T: Kind>(&self, p: In<P, T>) -> Read<'a, T> {
        let (buffer, description) = (self.input)(p.0);
        Read {
            buffer,
            description,
            marker: PhantomData,
        }
    }

    pub(crate) fn needed<T>(&self, p: &Out<P, T>) -> bool {
        (self.required)(p.0)
    }

    pub(crate) fn publish<T>(&self, p: Out<P, T>, buffer: ReadGuard) -> Result<Image<T>> {
        if buffer.size() != self.gpu.declared_output(p.0).bytes {
            return Err("output size differs from declaration".into());
        }
        Ok(Image {
            slot: p.0,
            buffer,
            marker: PhantomData,
        })
    }

    pub(crate) fn output<T>(&self, p: Out<P, T>) -> Result<Image<T>> {
        Ok(Image {
            slot: p.0,
            buffer: self.gpu.output(p.0)?,
            marker: PhantomData,
        })
    }

    fn take_rewrite<T>(&mut self, port: Rewrite<P, T>, write: bool) -> Result<Image<T>> {
        let slot = port.output.slot();
        let transfer = self.rewrite.take().expect("declared rewrite input");
        let crate::gpu::DeclaredOutput { name, bytes } = self.gpu.declared_output(slot);
        if transfer.buffer.size() != bytes {
            return Err("rewrite input length differs from the declared output".into());
        }
        let buffer = if write {
            transfer.writable(self.gpu, name, self.copies)?
        } else {
            transfer.buffer
        };
        Ok(Image {
            slot,
            buffer,
            marker: PhantomData,
        })
    }

    pub(crate) fn forward<T>(&mut self, port: Rewrite<P, T>) -> Result<Image<T>> {
        self.take_rewrite(port, false)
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
        self.take_rewrite(port, true)
    }

    pub(crate) fn scratch_from<T: Kind>(
        &mut self,
        _port: ScratchInput<P, T>,
        label: &str,
    ) -> Result<Scratch<T::Element>> {
        let transfer = self.scratch_input.take().expect("declared scratch input");
        Ok(Scratch(
            transfer.writable(self.gpu, label, self.copies)?,
            PhantomData,
        ))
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
        extent: [u32; 2],
    ) -> Result<Scratch<T>> {
        Scratch::plane(self.gpu, label, initial, extent)
    }

    pub(crate) fn upload_scratch<T: bytemuck::Pod>(
        &self,
        label: &str,
        values: &[T],
    ) -> Result<Scratch<T>> {
        Scratch::upload(self.gpu, label, values)
    }

    pub(crate) fn upload_table<T: bytemuck::Pod>(
        &self,
        label: &str,
        values: &[T],
    ) -> Result<Table<T>> {
        Ok(Table(self.gpu.upload(label, values)?, PhantomData))
    }

    pub(crate) fn uniform<T: bytemuck::Pod>(&self, value: &T) -> Result<Uniform<T>> {
        Uniform::new(self.gpu, value)
    }
}

impl<P, T: bytemuck::Pod> TableSlot<P, T> {
    fn check(self, values: &[T]) -> Result<&'static str> {
        if !self.bound || self.len != values.len() {
            return Err("upload differs from declaration".into());
        }
        Ok(self.label)
    }
}
impl<P> Run<'_, P> {
    pub(crate) fn upload_declared<T: bytemuck::Pod>(
        &self,
        slot: TableSlot<P, T>,
        values: &[T],
    ) -> Result<Table<T>> {
        self.upload_table(slot.check(values)?, values)
    }

    pub(crate) fn cached_table<T: bytemuck::Pod>(
        &self,
        slot: TableSlot<P, T>,
        key: [u64; 2],
        build: impl FnOnce() -> Result<Vec<T>>,
    ) -> Result<Table<T>> {
        let buffer = self.gpu.cached_upload(key, slot.label, || {
            let values = build()?;
            slot.check(&values)?;
            Ok(values)
        })?;
        Ok(Table(buffer, PhantomData))
    }

    pub(crate) fn bind_shared<T: bytemuck::Pod + Send + Sync + 'static>(
        &self,
        slot: TableSlot<P, T>,
        values: &crate::recipe::Shared<T>,
    ) -> Result<Table<T>> {
        self.table(slot.check(values)?, values)
    }
}
