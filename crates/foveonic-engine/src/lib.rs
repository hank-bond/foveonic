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
pub struct Reach<F, S> {
    pub inputs: Vec<Input<F>>,
    pub sides: SideReads<F>,
    pub storage: S,
}

/// Check ports before appending a node. Return the checked side outputs and
/// their reads so graph construction uses the same declaration.
pub fn validate<D: PartialEq + std::fmt::Debug, F, S, Side>(
    inputs: &[usize],
    expected: &[D],
    declare: impl FnOnce() -> (Reach<F, S>, Vec<Side>),
    lookup: impl Fn(usize) -> Option<D>,
) -> Result<(Vec<Side>, SideReads<F>)> {
    if inputs.len() != expected.len() {
        return Err("wrong number of node inputs".into());
    }

    let (reach, sides) = declare();
    if reach.inputs.len() != expected.len()
        || reach.sides.len() != sides.len()
        || reach
            .sides
            .iter()
            .flatten()
            .any(|(slot, _)| *slot >= expected.len())
    {
        return Err("operation reach does not match its ports".into());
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

    Ok((sides, reach.sides))
}

/// Visit validated nodes in dependency order. Count every output slot.
pub fn extents<O>(
    nodes: &[Node<O>],
    output_count: usize,
    source: [u32; 2],
    extent: impl Fn(&O, usize, [u32; 2]) -> [u32; 2],
) -> Vec<[u32; 2]> {
    let mut extents = vec![source; output_count];
    for node in nodes {
        let inherited = node.inputs.first().map_or(source, |&id| extents[id]);
        for (slot, &id) in node.outputs.iter().enumerate() {
            extents[id] = extent(&node.operation, slot, inherited);
        }
    }
    extents
}

/// Use the same validated nodes and one extent per output from the forward walk.
pub fn propagate_demands<'a, O, F: Copy, S>(
    nodes: &'a [Node<O>],
    roots: &[(usize, Demand)],
    extents: &[[u32; 2]],
    reach: impl Fn(&'a O) -> Reach<F, S>,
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
        let reach = reach(&node.operation);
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
                for (slot, input) in reach.inputs.iter().enumerate() {
                    merge(slot, input.footprint)?;
                }
            } else {
                for &(slot, footprint) in &reach.sides[output - 1] {
                    merge(slot, footprint)?;
                }
            }
        }
    }
    Ok(demands)
}

#[cfg(test)]
mod tests;
