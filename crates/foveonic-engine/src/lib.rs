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
pub struct Input<Rule> {
    pub support_rule: Rule,
    pub window: Window,
}

/// Inputs refer to earlier output IDs. Outputs follow declaration order.
pub struct Node<O> {
    pub operation: O,
    pub inputs: Vec<usize>,
    pub outputs: Vec<usize>,
}

impl<O> Node<O> {
    /// Multiple ports can borrow the same buffer. Its lifetime ends once per reader.
    pub fn distinct_inputs(&self) -> impl Iterator<Item = usize> + '_ {
        self.inputs
            .iter()
            .enumerate()
            .filter_map(|(slot, &input)| (!self.inputs[..slot].contains(&input)).then_some(input))
    }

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

/// Output order assigns slots for binding. Every output can be requested independently.
pub struct Ports<D> {
    pub inputs: Vec<D>,
    pub outputs: Vec<OutputPort<D>>,
}

impl<D> Ports<D> {
    pub fn new(inputs: Vec<D>, name: &'static str, data: D, geometry: Geometry) -> Self {
        Self {
            inputs,
            outputs: vec![OutputPort {
                name,
                data,
                geometry,
            }],
        }
    }

    pub fn with_output(mut self, name: &'static str, data: D, geometry: Geometry) -> Self {
        self.outputs.push(OutputPort {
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

/// Every output reads the node's inputs. An override changes how far one
/// output reads on all of them without changing the accepted input windows.
pub struct RegionRequirements<Rule> {
    pub inputs: Vec<Input<Rule>>,
    pub overrides: Vec<(usize, Rule)>,
}

impl<Rule: Copy> RegionRequirements<Rule> {
    pub fn support_rules(&self, output: usize) -> impl Iterator<Item = Rule> + '_ {
        let override_rule = self.overrides.iter().find(|(slot, _)| *slot == output);
        self.inputs
            .iter()
            .map(move |input| override_rule.map_or(input.support_rule, |&(_, rule)| rule))
    }
}

pub fn validate<D: PartialEq + std::fmt::Debug, Rule>(
    inputs: &[usize],
    ports: &Ports<D>,
    regions: RegionRequirements<Rule>,
    lookup: impl Fn(usize) -> Option<D>,
) -> Result<()> {
    let expected = &ports.inputs;
    if inputs.len() != expected.len() {
        return Err("wrong number of node inputs".into());
    }
    if ports.outputs.is_empty()
        || ports.outputs.iter().enumerate().any(|(i, p)| {
            p.name.is_empty() || ports.outputs[..i].iter().any(|other| other.name == p.name)
        })
    {
        return Err("node outputs need unique nonempty names".into());
    }
    if regions.inputs.len() != expected.len()
        || regions.overrides.iter().enumerate().any(|(i, (slot, _))| {
            *slot >= ports.outputs.len() || regions.overrides[..i].iter().any(|(s, _)| s == slot)
        })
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

    Ok(())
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
        debug_assert_eq!(node.outputs.len(), ports.outputs.len());
        for (&id, output) in node.outputs.iter().zip(ports.outputs) {
            extents[id] = output.geometry.resolve(inherited);
        }
    }
    extents
}

/// Use the same validated nodes and one extent per output from the forward walk.
pub fn propagate_demands<O, Rule: Copy>(
    nodes: &[Node<O>],
    roots: &[(usize, Demand)],
    extents: &[[u32; 2]],
    requirements: impl Fn(&O) -> RegionRequirements<Rule>,
    input_demand: impl Fn(Rule, Demand, [u32; 2]) -> Result<Demand>,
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
            for (&input, support_rule) in node.inputs.iter().zip(regions.support_rules(output)) {
                let required = input_demand(support_rule, demand, extents[input])?;
                demands[input] = demands[input].union(required);
            }
        }
    }
    Ok(demands)
}

#[cfg(test)]
mod tests;
