//! Maps render regions to input support regions and selects storage that every consumer can use.

use super::{Graph, Operation, RenderNode, SupportRule, Window};
use crate::source::Result;
pub(crate) use foveonic_engine::Demand;

/// Derive the input support region from the requested render region.
/// Halo and row expansion stop at the edges of the input grid.
pub(crate) fn input_demand(
    support_rule: SupportRule,
    demand: Demand,
    extent: [u32; 2],
) -> Result<Demand> {
    let clamp = |b| Demand::region(b, extent);
    Ok(match (support_rule, demand) {
        (_, Demand::Unused) => Demand::Unused,
        (SupportRule::Pointwise, demand) => demand,
        (SupportRule::Fixed(rectangle), _) => Demand::Region(rectangle),
        (SupportRule::Global, _) | (_, Demand::Whole) => Demand::Whole,
        (SupportRule::Halo { radius, alignment }, Demand::Region(b)) => clamp([
            b[0].saturating_sub(radius) / alignment * alignment,
            b[1].saturating_sub(radius) / alignment * alignment,
            b[2].saturating_add(radius)
                .div_ceil(alignment)
                .saturating_mul(alignment),
            b[3].saturating_add(radius)
                .div_ceil(alignment)
                .saturating_mul(alignment),
        ]),
        (SupportRule::Rows { radius }, Demand::Region(b)) => clamp([
            0,
            b[1].saturating_sub(radius),
            extent[0],
            b[3].saturating_add(radius),
        ]),
        (SupportRule::Resample(params), Demand::Region(b)) => {
            crate::nodes::finish::resize::input_bounds(&params, Some(b))?
                .map_or(Demand::Whole, Demand::Region)
        }
    })
}

/// The least common multiple, the alignment that keeps two grid phases.
pub(crate) fn lcm(a: u32, b: u32) -> u32 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    a / x * b
}

/// Storage chosen by the operation in addition to any inherited window.
pub(crate) struct StoredRegion {
    pub bounds: [u32; 4],
    /// A moved view needs the inputs again, so keep them in the session.
    pub restart_from_inputs: bool,
}

impl Operation {
    fn prepare_region(
        &self,
        slot: usize,
        bounds: [u32; 4],
    ) -> Result<Option<(Self, StoredRegion)>> {
        use crate::nodes::{finish::image_region::Window, monochrome::Stage};

        let candidate = match self {
            Self::Banding(p) if slot == p.image_slot() => {
                let Some((node, region)) = p.prepare_region(bounds)? else {
                    return Ok(None);
                };
                (Self::Banding(node), region)
            }
            Self::Monochrome {
                stage: Stage::Histogram(_),
                prepared,
                space,
            } => {
                let [w, h, ..] = prepared.params.source;
                if bounds == [0, 0, w, h] {
                    return Ok(None);
                }
                let node = Self::Monochrome {
                    stage: Stage::Histogram(Some(bounds)),
                    prepared: prepared.clone(),
                    space: *space,
                };
                (
                    node,
                    StoredRegion {
                        bounds,
                        restart_from_inputs: true,
                    },
                )
            }
            Self::AdaptiveTone {
                params,
                window,
                curve,
                space,
            } => {
                let [w, h] = params.extent();
                let bounds = params.aligned_output(bounds)?;
                if bounds == [0, 0, w, h] {
                    return Ok(None);
                }
                let node = Self::AdaptiveTone {
                    params: *params,
                    window: Window {
                        output: Some(bounds),
                        ..*window
                    },
                    curve: curve.clone(),
                    space: *space,
                };
                (
                    node,
                    StoredRegion {
                        bounds,
                        restart_from_inputs: false,
                    },
                )
            }
            Self::TonalRanges {
                window,
                controls,
                white,
                pivot,
                space,
                sampling,
            } => {
                let node = Self::TonalRanges {
                    window: Window {
                        output: Some(bounds),
                        ..*window
                    },
                    controls: *controls,
                    white: *white,
                    pivot: *pivot,
                    sampling: *sampling,
                    space: *space,
                };
                (
                    node,
                    StoredRegion {
                        bounds,
                        restart_from_inputs: false,
                    },
                )
            }
            _ => return Ok(None),
        };
        Ok(Some(candidate))
    }
}

impl Graph {
    /// Each output's extent, from the graph's source extent forward.
    pub(crate) fn extents(&self, source: [u32; 2]) -> Vec<[u32; 2]> {
        self.outputs
            .iter()
            .map(|output| output.geometry.resolve(source))
            .collect()
    }

    pub(crate) fn demands(
        &self,
        roots: &[(usize, Demand)],
        source: [u32; 2],
    ) -> Result<Vec<Demand>> {
        self.propagate_demands(roots, &self.extents(source))
    }

    /// Each output reads the slots its node's reach declares for it, never
    /// past an input's extent. A request never reaches past its output's.
    fn propagate_demands(
        &self,
        roots: &[(usize, Demand)],
        extents: &[[u32; 2]],
    ) -> Result<Vec<Demand>> {
        foveonic_engine::propagate_demands(
            &self.nodes,
            roots,
            extents,
            Operation::region_requirements,
            input_demand,
        )
    }

    /// The rectangle of the patch inputs that a patch showing `view` of
    /// `root` needs, for a graph built with the whole frame as its patch.
    /// Support rules determine the bounds. Its corner aligns to every phase the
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
        let extents = self.extents(source);
        let demands = self.propagate_demands(&[(root, Demand::Region(view))], &extents)?;
        let mut after = vec![false; self.outputs.len()];
        let mut alignment = 1;
        for &id in &self.patch_inputs {
            after[id] = true;
        }
        for node in &self.nodes {
            if node.inputs.iter().any(|&id| after[id]) {
                let requirements = node.operation.region_requirements();
                for (slot, &id) in node.outputs.iter().enumerate() {
                    after[id] = true;
                    if demands[id] == Demand::Unused {
                        continue;
                    }
                    for support_rule in requirements.support_rules(slot) {
                        if let SupportRule::Halo { alignment: a, .. } = support_rule {
                            alignment = lcm(alignment, a);
                        }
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

    fn resolve_geometry(&mut self, index: usize) {
        let node = &self.nodes[index];
        let inherited = self.input_geometry(&node.inputs);
        let ports = node.operation.ports();
        for (&id, port) in node.outputs.iter().zip(ports.outputs) {
            self.outputs[id].geometry = port.geometry.relative_to(inherited);
        }
    }

    /// Views participate in cache identity. Resolve each candidate from the
    /// authored views before probing it, even when reverting to whole storage.
    fn resolve_output_views(
        &mut self,
        index: usize,
        selected: Option<(usize, [u32; 4])>,
        inherited: Option<[u32; 4]>,
        views: &[Option<crate::image::View>],
        storage: &mut [Option<[u32; 4]>],
    ) {
        let node = &self.nodes[index];
        for (&id, &view) in node.outputs.iter().zip(views) {
            let bounds = selected
                .filter(|&(target, _)| target == id)
                .map(|(_, bounds)| bounds)
                .or(inherited);
            storage[id] = bounds;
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
            for (input, declared) in node
                .inputs
                .iter()
                .zip(node.operation.region_requirements().inputs)
            {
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
        // After the first compact result even a reader that drops the window
        // can inherit a smaller grid. Follow port geometry from there on.
        let mut resized = false;
        for index in 0..self.nodes.len() {
            let node = &self.nodes[index];
            let mut requested = node
                .outputs
                .iter()
                .enumerate()
                .filter(|&(_, &id)| demands[id] != Demand::Unused);
            let Some((slot, &target)) = requested.next() else {
                if resized {
                    self.resolve_geometry(index);
                }
                continue;
            };
            // A compact render can serve only one requested output.
            let rectangle_allowed =
                requested.next().is_none() && node.outputs.iter().all(|&id| compact[id]);
            let views: Vec<_> = node
                .outputs
                .iter()
                .map(|&id| self.outputs[id].view)
                .collect();
            let storage: Vec<_> = node.inputs.iter().map(|&id| output_storage[id]).collect();
            let inherited = self.nodes[index].operation.take_input_windows(&storage)?;
            let candidate = match demands[target] {
                Demand::Region(bounds) if rectangle_allowed => {
                    self.nodes[index].operation.prepare_region(slot, bounds)?
                }
                _ => None,
            };
            let update_geometry = resized || candidate.is_some();
            let mut resolve = |graph: &mut Self, bounds: Option<[u32; 4]>| {
                if update_geometry {
                    graph.resolve_geometry(index);
                }
                graph.resolve_output_views(
                    index,
                    bounds.map(|b| (target, b)),
                    inherited,
                    &views,
                    &mut output_storage,
                )
            };
            let Some((candidate, region)) = candidate else {
                resolve(self, None);
                continue;
            };
            // Prefer a cached region, then a cached whole result. On a miss compute the region.
            let whole = std::mem::replace(&mut self.nodes[index].operation, candidate);
            resolve(self, Some(region.bounds));
            if !reusable(self, target) {
                let candidate = std::mem::replace(&mut self.nodes[index].operation, whole);
                resolve(self, None);
                if reusable(self, target) {
                    continue;
                }
                self.nodes[index].operation = candidate;
                resolve(self, Some(region.bounds));
            }
            resized = true;
            if region.restart_from_inputs && !self.sensor_data_outputs.contains(&target) {
                if let Some(mut priority) = self.session_outputs.iter().position(|&id| id == target)
                {
                    self.session_outputs.remove(priority);
                    for &input in &self.nodes[index].inputs {
                        match self.session_outputs.iter().position(|&id| id == input) {
                            Some(existing) if existing < priority => {
                                self.session_outputs.remove(existing);
                                self.session_outputs.insert(priority - 1, input);
                            }
                            Some(_) => {}
                            None => {
                                self.session_outputs.insert(priority, input);
                                priority += 1;
                            }
                        }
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
