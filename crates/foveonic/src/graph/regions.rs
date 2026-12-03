//! Resolves output demands backward through declared footprints, then selects regional storage that every consumer can take.

use super::{Footprint, Graph, Operation, Storage, Window};
use crate::source::Result;

/// Bounds use the coordinate domain of the output they request.
/// A whole table and a whole photograph have different domains.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Demand {
    #[default]
    Unused,
    Region([u32; 4]),
    Whole,
}

impl Demand {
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

/// The rectangle of an input that a demand on an output needs, by the
/// output's footprint on that input. A neighbourhood never reaches past the
/// input's `extent`.
pub(crate) fn input_demand(
    footprint: Footprint,
    demand: Demand,
    extent: [u32; 2],
) -> Result<Demand> {
    let clamp = |b: [u32; 4]| {
        Demand::Region([
            b[0].min(extent[0]),
            b[1].min(extent[1]),
            b[2].min(extent[0]),
            b[3].min(extent[1]),
        ])
    };
    Ok(match (footprint, demand) {
        (_, Demand::Unused) => Demand::Unused,
        (Footprint::Pointwise, demand) => demand,
        (Footprint::Fixed(rectangle), _) => Demand::Region(rectangle),
        (Footprint::Global, _) | (_, Demand::Whole) => Demand::Whole,
        (Footprint::Halo { radius, alignment }, Demand::Region(b)) => clamp([
            b[0].saturating_sub(radius) / alignment * alignment,
            b[1].saturating_sub(radius) / alignment * alignment,
            b[2].saturating_add(radius)
                .div_ceil(alignment)
                .saturating_mul(alignment),
            b[3].saturating_add(radius)
                .div_ceil(alignment)
                .saturating_mul(alignment),
        ]),
        (Footprint::Rows { radius }, Demand::Region(b)) => clamp([
            0,
            b[1].saturating_sub(radius),
            extent[0],
            b[3].saturating_add(radius),
        ]),
        (Footprint::Resample(params), Demand::Region(b)) => {
            crate::nodes::finish::resize::input_bounds(&params, Some(b))?
                .map_or(Demand::Whole, Demand::Region)
        }
    })
}

fn lcm(a: u32, b: u32) -> u32 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    a / x * b
}

impl Graph {
    /// Each output's extent, from the graph's source extent forward.
    pub(crate) fn extents(&self, source: [u32; 2]) -> Vec<[u32; 2]> {
        let mut extents = vec![source; self.outputs.len()];
        for node in &self.nodes {
            let inherited = node.inputs.first().map_or(source, |&id| extents[id]);
            let extent = node.operation.extent(inherited);
            for &id in &node.outputs {
                extents[id] = extent;
            }
        }
        extents
    }

    pub(crate) fn demands(
        &self,
        roots: &[(usize, Demand)],
        source: [u32; 2],
    ) -> Result<Vec<Demand>> {
        let extents = self.extents(source);
        // A request never reaches past its output's extent.
        let roots: Vec<_> = roots
            .iter()
            .map(|&(id, demand)| match (demand, extents.get(id)) {
                (Demand::Region(_), Some(&extent)) => {
                    let clamped = input_demand(
                        Footprint::Halo {
                            radius: 0,
                            alignment: 1,
                        },
                        demand,
                        extent,
                    );
                    clamped.map(|demand| (id, demand))
                }
                _ => Ok((id, demand)),
            })
            .collect::<Result<_>>()?;
        let roots = &roots;
        self.propagate_demands(roots, |input, _, footprint, demand| {
            input_demand(footprint, demand, extents[input])
        })
    }

    /// Each output reads the slots its node's reach declares for it.
    fn propagate_demands(
        &self,
        roots: &[(usize, Demand)],
        input_demand: impl Fn(usize, usize, Footprint, Demand) -> Result<Demand>,
    ) -> Result<Vec<Demand>> {
        let mut demands = vec![Demand::Unused; self.outputs.len()];
        for &(id, demand) in roots {
            let target = demands
                .get_mut(id)
                .ok_or("requested output does not exist")?;
            *target = target.union(demand);
        }
        for node in self.nodes.iter().rev() {
            let reach = node.operation.reach();
            for (index, &id) in node.outputs.iter().enumerate() {
                if demands[id] == Demand::Unused {
                    continue;
                }
                let reads: Vec<(usize, Footprint)> = match index {
                    0 => reach
                        .inputs
                        .iter()
                        .enumerate()
                        .map(|(slot, input)| (slot, input.footprint))
                        .collect(),
                    side => reach.sides[side - 1].clone(),
                };
                for (slot, footprint) in reads {
                    let input = node.inputs[slot];
                    let required = input_demand(input, slot, footprint, demands[id])?;
                    demands[input] = demands[input].union(required);
                }
            }
        }
        Ok(demands)
    }

    /// The rectangle of the patch inputs that a patch showing `view` of
    /// `root` needs, for a graph built with the whole frame as its patch.
    /// Footprints decide its reach. Its corner aligns to every phase the
    /// operations after the patch inputs depend on, so a patch built on it
    /// computes what the whole frame computes there.
    pub(crate) fn patch_storage(
        &self,
        root: usize,
        view: [u32; 4],
        source: [u32; 2],
    ) -> Result<Option<[u32; 4]>> {
        if self.patch_inputs.is_empty() {
            return Ok(None);
        }
        let demands = self.demands(&[(root, Demand::Region(view))], source)?;
        let extents = self.extents(source);
        let mut after = vec![false; self.outputs.len()];
        let mut alignment = 1;
        for &id in &self.patch_inputs {
            after[id] = true;
        }
        for node in &self.nodes {
            if node.inputs.iter().any(|&id| after[id]) {
                for &id in &node.outputs {
                    after[id] = true;
                }
                for input in node.operation.reach().inputs {
                    if let Footprint::Halo { alignment: a, .. } = input.footprint {
                        alignment = lcm(alignment, a);
                    }
                }
            }
        }
        let mut storage = Demand::Unused;
        for &id in &self.patch_inputs {
            storage = storage.union(demands[id]);
        }
        let extent = extents[self.patch_inputs[0]];
        Ok(Some(match storage {
            Demand::Region(b) => [
                b[0] / alignment * alignment,
                b[1] / alignment * alignment,
                b[2].div_ceil(alignment)
                    .saturating_mul(alignment)
                    .min(extent[0]),
                b[3].div_ceil(alignment)
                    .saturating_mul(alignment)
                    .min(extent[1]),
            ],
            Demand::Whole | Demand::Unused => [0, 0, extent[0], extent[1]],
        }))
    }

    /// The rectangle each output of `operation` is stored on: the main
    /// output's own rectangle, if it stores one, otherwise the rectangle it
    /// keeps from its inputs. Side outputs keep their inputs' rectangle.
    fn stored(
        operation: &Operation,
        storage: &[Option<[u32; 4]>],
        output: usize,
    ) -> Option<[u32; 4]> {
        let reach = operation.reach();
        let own = match reach.storage {
            Storage::Rectangle { stored, .. } if output == 0 => stored,
            _ => None,
        };
        own.or_else(|| {
            reach
                .inputs
                .iter()
                .zip(storage)
                .find(|(input, _)| input.window == Window::Keeps)
                .and_then(|(_, bounds)| *bounds)
        })
    }

    /// Views participate in cache identity, so each storage candidate must be
    /// probed with its own concrete framing rather than the authored crop.
    fn resolve_output_views(
        &mut self,
        index: usize,
        storage: &[Option<[u32; 4]>],
        views: &[Option<crate::image::View>],
    ) {
        let node = &self.nodes[index];
        for (output, (&id, &view)) in node.outputs.iter().zip(views).enumerate() {
            let bounds = Self::stored(&node.operation, storage, output);
            self.outputs[id].view = match (view, bounds) {
                (Some(view), Some(bounds)) => {
                    Some(crate::nodes::finish::image_region::map_view(view, bounds))
                }
                _ => view,
            };
        }
    }

    /// Whether each output may be stored as a rectangle of its domain. Every
    /// consumer must read a rectangle, and a consumer that keeps the rectangle
    /// must itself be allowed one. Demand alone does not decide this: an
    /// operation can need only part of its input yet process a whole buffer.
    fn compact_storage(&self, demands: &[Demand]) -> Vec<bool> {
        let mut allowed = vec![true; self.outputs.len()];
        for node in self.nodes.iter().rev() {
            if node.outputs.iter().all(|&id| demands[id] == Demand::Unused) {
                continue;
            }
            let kept = node.outputs.iter().all(|&id| allowed[id]);
            for (input, declared) in node.inputs.iter().zip(node.operation.reach().inputs) {
                allowed[*input] &= match declared.window {
                    Window::Whole => false,
                    Window::Reads => true,
                    Window::Keeps => kept,
                };
            }
        }
        allowed
    }

    /// Demand is independent of storage: a retained broader result can satisfy it.
    /// Resolve a freshly assembled graph once, before normal cache identity and
    /// frontier planning. The resulting concrete graph is consumed by execution.
    pub(crate) fn resolve_regions(
        &mut self,
        roots: &[(usize, Demand)],
        source: [u32; 2],
        reusable: impl Fn(&Self, usize) -> bool,
    ) -> Result<Vec<Demand>> {
        let demands = self.demands(roots, source)?;
        let compact = self.compact_storage(&demands);
        let mut output_storage = vec![None; self.outputs.len()];
        for index in 0..self.nodes.len() {
            let node = &self.nodes[index];
            if node.outputs.iter().all(|&id| demands[id] == Demand::Unused) {
                continue;
            }
            let views: Vec<_> = node
                .outputs
                .iter()
                .map(|&id| self.outputs[id].view)
                .collect();
            let storage: Vec<_> = node.inputs.iter().map(|&id| output_storage[id]).collect();
            self.nodes[index].operation.take_input_windows(&storage)?;
            let output_demands: Vec<_> = self.nodes[index]
                .outputs
                .iter()
                .map(|&id| (self.outputs[id].name, demands[id]))
                .collect();
            let rectangle = matches!(
                self.nodes[index].operation.reach().storage,
                Storage::Rectangle { .. }
            );
            let candidate = if rectangle && self.nodes[index].outputs.iter().all(|&id| compact[id])
            {
                self.nodes[index]
                    .operation
                    .regional_output(&output_demands)?
            } else {
                None
            };
            if let Some(candidate) = candidate {
                let original = std::mem::replace(&mut self.nodes[index].operation, candidate);
                let main = self.nodes[index].outputs[0];
                self.resolve_output_views(index, &storage, &views);
                if !reusable(self, main) {
                    let candidate = std::mem::replace(&mut self.nodes[index].operation, original);
                    self.resolve_output_views(index, &storage, &views);
                    if !reusable(self, main) {
                        self.nodes[index].operation = candidate;
                    }
                }
            }
            self.resolve_output_views(index, &storage, &views);
            let operation = &self.nodes[index].operation;
            for (output, &id) in self.nodes[index].outputs.iter().enumerate() {
                output_storage[id] = Self::stored(operation, &storage, output);
            }
            let restart = match operation.reach().storage {
                Storage::Rectangle {
                    stored: Some(_),
                    restart,
                } => restart,
                _ => None,
            };
            let main = self.nodes[index].outputs[0];
            if !self.sensor_data_outputs.contains(&main) {
                if let (Some(priority), Some(slot)) = (
                    self.session_outputs.iter().position(|&id| id == main),
                    restart,
                ) {
                    let input = self.nodes[index].inputs[slot];
                    self.session_outputs.remove(priority);
                    match self.session_outputs.iter().position(|&id| id == input) {
                        Some(existing) if existing < priority => {
                            self.session_outputs.remove(existing);
                            self.session_outputs.insert(priority - 1, input);
                        }
                        Some(_) => {}
                        None => self.session_outputs.insert(priority, input),
                    }
                }
            }
        }
        Ok(demands)
    }
}

#[cfg(test)]
#[path = "regions_test.rs"]
mod tests;
