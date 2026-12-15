//! Validates graph connections, sizes outputs and propagates regional demand.

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Whether an operation can run on a rectangle of an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    /// The input must cover its whole domain.
    Whole,
    /// The operation reads the rectangle; its output starts its own domain.
    Reads,
    /// The output keeps the input's rectangle. Every kept input of one
    /// operation must share the same rectangle.
    Keeps,
}

#[derive(Clone, Copy, Debug)]
pub struct Input<F> {
    pub footprint: F,
    pub window: Window,
}

/// Inputs refer to earlier output IDs. The main output precedes its side outputs.
pub struct Node<O> {
    pub operation: O,
    pub inputs: Vec<usize>,
    pub outputs: Vec<usize>,
}

impl<O> Node<O> {
    /// Cache hits and skipped reads do not change a connection's grid.
    pub fn input_extent(&self, extents: &[[u32; 2]], source: [u32; 2]) -> [u32; 2] {
        self.inputs.first().map_or(source, |&id| extents[id])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Geometry {
    Inherited,
    Fixed([u32; 2]),
}

impl Geometry {
    pub fn resolve(self, inherited: [u32; 2]) -> [u32; 2] {
        match self {
            Self::Inherited => inherited,
            Self::Fixed(extent) => extent,
        }
    }
}

pub struct OutputPort<D> {
    pub name: &'static str,
    pub data: D,
    pub geometry: Geometry,
}

/// Every operation has a primary result. Side outputs follow in binding order.
pub struct Ports<D> {
    pub inputs: Vec<D>,
    pub primary: OutputPort<D>,
    pub sides: Vec<OutputPort<D>>,
}

impl<D> Ports<D> {
    pub fn new(inputs: Vec<D>, name: &'static str, data: D, geometry: Geometry) -> Self {
        Self {
            inputs,
            primary: OutputPort {
                name,
                data,
                geometry,
            },
            sides: Vec::new(),
        }
    }

    pub fn with_side(mut self, name: &'static str, data: D, geometry: Geometry) -> Self {
        self.sides.push(OutputPort {
            name,
            data,
            geometry,
        });
        self
    }
}

/// Bounds use the coordinate domain of the output they request.
/// A whole table and a whole photograph have different domains.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Demand {
    #[default]
    Unused,
    Region([u32; 4]),
    Whole,
}

impl Demand {
    /// Clip the edges of a requested rectangle to its output grid.
    pub fn region(bounds: [u32; 4], extent: [u32; 2]) -> Self {
        Self::Region(std::array::from_fn(|i| bounds[i].min(extent[i % 2])))
    }

    pub fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Whole, _) | (_, Self::Whole) => Self::Whole,
            (Self::Unused, other) | (other, Self::Unused) => other,
            (Self::Region(a), Self::Region(b)) => Self::Region([
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]),
        }
    }
}

/// Input slots and footprints in the same order as the declared side outputs.
pub type SideReads<F> = Vec<Vec<(usize, F)>>;

/// The main output reads every input. Each side output can read a subset.
pub struct RegionRequirements<F, S> {
    pub inputs: Vec<Input<F>>,
    pub sides: SideReads<F>,
    pub storage: S,
}

/// Check the connections and return the validated reads for each side output.
pub fn validate<D: PartialEq + std::fmt::Debug, F, S>(
    inputs: &[usize],
    ports: &Ports<D>,
    regions: RegionRequirements<F, S>,
    lookup: impl Fn(usize) -> Option<D>,
) -> Result<SideReads<F>> {
    let expected = &ports.inputs;
    if inputs.len() != expected.len() {
        return Err("wrong number of node inputs".into());
    }
    if regions.inputs.len() != expected.len()
        || regions.sides.len() != ports.sides.len()
        || regions
            .sides
            .iter()
            .flatten()
            .any(|(slot, _)| *slot >= expected.len())
    {
        return Err("region requirements do not match the node ports".into());
    }
    for (&input, expected) in inputs.iter().zip(expected) {
        let output = lookup(input).ok_or("node input does not exist")?;
        if &output != expected {
            return Err(format!(
                "incompatible node input: expected {expected:?}, received {:?}",
                output
            )
            .into());
        }
    }

    Ok(regions.sides)
}

/// Visit validated nodes in dependency order. Count every output slot.
pub fn extents<O, D>(
    nodes: &[Node<O>],
    output_count: usize,
    source: [u32; 2],
    ports: impl Fn(&O) -> Ports<D>,
) -> Vec<[u32; 2]> {
    let mut extents = vec![source; output_count];
    for node in nodes {
        let inherited = node.input_extent(&extents, source);
        let ports = ports(&node.operation);
        debug_assert_eq!(node.outputs.len(), 1 + ports.sides.len());
        let outputs = std::iter::once(ports.primary).chain(ports.sides);
        for (&id, output) in node.outputs.iter().zip(outputs) {
            extents[id] = output.geometry.resolve(inherited);
        }
    }
    extents
}

/// Use the same validated nodes and one extent per output from the forward walk.
pub fn propagate_demands<'a, O, F: Copy, S>(
    nodes: &'a [Node<O>],
    roots: &[(usize, Demand)],
    extents: &[[u32; 2]],
    requirements: impl Fn(&'a O) -> RegionRequirements<F, S>,
    input_demand: impl Fn(F, Demand, [u32; 2]) -> Result<Demand>,
) -> Result<Vec<Demand>> {
    let mut demands = vec![Demand::Unused; extents.len()];
    for &(id, demand) in roots {
        let target = demands
            .get_mut(id)
            .ok_or("requested output does not exist")?;
        let demand = match demand {
            Demand::Region(bounds) => Demand::region(bounds, extents[id]),
            demand => demand,
        };
        *target = target.union(demand);
    }

    for node in nodes.iter().rev() {
        let regions = requirements(&node.operation);
        for (output, &id) in node.outputs.iter().enumerate() {
            let demand = demands[id];
            if demand == Demand::Unused {
                continue;
            }
            let mut merge = |slot: usize, footprint| -> Result<()> {
                let input = node.inputs[slot];
                let required = input_demand(footprint, demand, extents[input])?;
                demands[input] = demands[input].union(required);
                Ok(())
            };
            if output == 0 {
                for (slot, input) in regions.inputs.iter().enumerate() {
                    merge(slot, input.footprint)?;
                }
            } else {
                for &(slot, footprint) in &regions.sides[output - 1] {
                    merge(slot, footprint)?;
                }
            }
        }
    }
    Ok(demands)
}

#[cfg(test)]
mod tests;
