//! Repairs signed RGB code values with ordered packed records or a vertically ordered despeckle sweep.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, NodeIdentity, Out, PreparedNode, Read, Run,
            TableSlot, Transform, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{Key, NodeParameters, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::signed_repair);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
    origin: [i32; 4],
}

pub(crate) struct Defects {
    params: Params,
    records: Shared<u32>,
}

impl Defects {
    pub(crate) fn new(
        [width, height]: [u32; 2],
        [x, y]: [i32; 2],
        records: Vec<u32>,
    ) -> Result<Self> {
        Ok(Self {
            params: Params {
                source: [width, height, u32::try_from(records.len())?, 0],
                origin: [x, y, 0, 0],
            },
            records: records.into(),
        })
    }

    pub(crate) fn is_identity(&self) -> bool {
        self.records.is_empty()
    }
}

impl NodeIdentity for Defects {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.params).with_shared(&self.records)
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.records.account(bytes);
        Some(())
    }
}

pub(crate) struct Ports<W> {
    image: Transform<Self, CalibratedLayers>,
    work: Option<W>,
}

impl<W> Ports<W> {
    pub(crate) fn input(&self) -> &In<Self, CalibratedLayers> {
        self.image.input()
    }

    pub(crate) fn output(&self) -> &Out<Self, CalibratedLayers> {
        self.image.output()
    }
}

impl Params {
    fn ports<W>(
        &self,
        b: &mut Builder<Ports<W>>,
        name: &'static str,
        identity: bool,
        declare: impl FnOnce(&mut Builder<Ports<W>>) -> W,
    ) -> Ports<W> {
        let extent = [self.source[0], self.source[1]];
        b.require_extent(extent);
        Ports {
            image: b.transform(
                name,
                CalibratedLayers,
                Fixed(extent),
                SupportRule::Global,
                Window::Whole,
                identity,
            ),
            work: if identity {
                None
            } else {
                b.over_grid(|b, _| Ok(declare(b)))
            },
        }
    }
}

fn copy_input<'a, P>(
    ctx: &Run<'a, P>,
    source: In<P, CalibratedLayers>,
    destination: Out<P, CalibratedLayers>,
) -> Result<(Read<'a, CalibratedLayers>, Image<CalibratedLayers>)> {
    let input = ctx.read(source);
    let mut output = ctx.zeroed(destination, "Ordered signed RGB repair")?;
    ctx.gpu
        .copy(input.buffer(), output.write(), input.buffer().size());
    Ok((input, output))
}

pub(crate) struct Repair {
    params: UniformSlot<Ports<Self>, Params>,
    records: TableSlot<Ports<Self>, u32>,
}

impl PreparedNode for Defects {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports<Repair>;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "submit ordered signed defect repair"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        self.params
            .ports(b, "repair.layers", self.is_identity(), |b| Repair {
                params: b.uniform(),
                records: b.table_slot("Packed signed repair records", self.records.len()),
            })
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let (input, mut output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => copy_input(ctx, input, output)?,
        };
        let repair = ports.work.ok_or("missing signed repair work")?;
        let records = ctx.upload_declared(repair.records, &self.records)?;
        shader::Repair {
            original: input.binding(),
            p: &ctx.upload_uniform(repair.params, &self.params)?,
            image: output.binding(),
            records: records.binding(),
        }
        .dispatch_over(ctx.gpu, [1, 1]);
        Ok(output)
    }
}

pub(crate) struct Despeckle {
    params: Params,
}

impl Despeckle {
    pub(crate) fn new(extent: [u32; 2], clamp_bounds: bool) -> Self {
        Self {
            params: Params {
                source: [extent[0], extent[1], 0, u32::from(clamp_bounds)],
                origin: [0; 4],
            },
        }
    }

    pub(crate) fn is_identity(&self) -> bool {
        self.params.source[0] < 3 || self.params.source[1] < 3
    }
}

impl NodeParameters for Despeckle {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.params);
    }
}

// Each batch starts from the completed preceding row. Every tile
// recomputes one column of history on each side per row.
const BATCH_ROWS: u32 = 32;

pub(crate) struct Sweep {
    batches: Vec<(u32, UniformSlot<Ports<Self>, Params>)>,
}

impl PreparedNode for Despeckle {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports<Sweep>;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "submit ordered signed despeckle"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        self.params
            .ports(b, "despeckle.layers", self.is_identity(), |b| {
                let height = self.params.source[1];
                Sweep {
                    batches: (1..height - 1)
                        .step_by(BATCH_ROWS as usize)
                        .map(|row| (row, b.uniform()))
                        .collect(),
                }
            })
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let (input, mut output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => copy_input(ctx, input, output)?,
        };
        let sweep = ports.work.ok_or("missing signed despeckle work")?;
        let [width, _] = ctx.extent;
        const LANES: u32 = shader::Despeckle::WORKGROUP[0];
        const COLUMNS: u32 = LANES - 2 * BATCH_ROWS;
        let invocations = (width - 2).div_ceil(COLUMNS) * LANES;
        for (row, slot) in sweep.batches {
            let mut params = self.params;
            params.source[2] = row;
            shader::Despeckle {
                original: input.binding(),
                p: &ctx.upload_uniform(slot, &params)?,
                image: output.binding(),
            }
            .dispatch_over(ctx.gpu, [invocations, 1]);
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gpu::{Context, Gpu, ReadGuard},
        graph::contract::{check_allocation, run_for_test, test_outputs},
        profile::{Mode, Profile},
    };

    fn forward(
        gpu: &Gpu,
        node: &impl PreparedNode<Output = Image<CalibratedLayers>>,
        extent: [u32; 2],
        input: &ReadGuard,
    ) -> Result<Image<CalibratedLayers>> {
        assert_eq!(
            node.declared_scratch_bytes(extent, &[true], &test_outputs(node, extent)),
            Some(0)
        );
        run_for_test(
            gpu,
            node.node_label(),
            node,
            extent,
            &[input],
            &mut Profile::default(),
        )
    }

    #[test]
    #[ignore = "gpu"]
    fn signed_despeckle_preserves_history_across_tile_and_batch_boundaries() {
        let (width, height) = (401usize, 71usize);
        let input: Vec<f32> = (0..width * height * 3)
            .map(|i| (((i * 7919 + i * i * 31) % 65536) as i32 - 32768) as f32)
            .collect();
        let mut expected = input.clone();
        // The ordered reference uses corrected upper neighbors and untouched
        // horizontal/lower neighbors. This image crosses both tile boundaries.
        for y in 1..height - 1 {
            for x in 1..width - 1 {
                for c in 0..3 {
                    let mut lo = f32::INFINITY;
                    let mut hi = f32::NEG_INFINITY;
                    for (dx, dy) in [
                        (-1, -1),
                        (0, -1),
                        (1, -1),
                        (-1, 0),
                        (1, 0),
                        (-1, 1),
                        (0, 1),
                        (1, 1),
                    ] {
                        let index =
                            (((y as isize + dy) as usize * width) + (x as isize + dx) as usize) * 3
                                + c;
                        let value = if dy < 0 {
                            expected[index]
                        } else {
                            input[index]
                        };
                        lo = lo.min(value);
                        hi = hi.max(value);
                    }
                    let index = (y * width + x) * 3 + c;
                    expected[index] = input[index].clamp(lo, hi);
                }
            }
        }
        let gpu = Gpu::new().unwrap().into_test_context();
        let source = gpu.upload("Tiled signed repair fixture", &input).unwrap();
        let extent = [width as u32, height as u32];
        let before = gpu.executor().activity();
        let timestamps = gpu
            .executor()
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY);
        let mut profile = Profile::new(if timestamps { Mode::Gpu } else { Mode::Wall });
        let sweep = Despeckle::new(extent, true);
        let output = run_for_test(
            gpu.executor(),
            "SignedDespeckle",
            &sweep,
            extent,
            &[&source],
            &mut profile,
        )
        .unwrap();
        let activity = gpu.executor().activity().since(before);
        assert_eq!(activity.dispatches, 3);
        assert_eq!(
            sweep.declared_scratch_bytes(extent, &[true], &test_outputs(&sweep, extent)),
            Some(activity.uniform_bytes)
        );
        assert_eq!(
            gpu.executor().observed().largest_submission().invocations,
            3 * 256
        );
        if timestamps {
            assert_eq!(profile.gpu.len(), 3);
        }
        let bytes = gpu.readback(output.buffer()).unwrap();
        assert_eq!(bytemuck::cast_slice::<u8, f32>(&bytes), expected);
    }

    #[test]
    #[ignore = "gpu"]
    fn empty_repairs_and_small_sweeps_forward_the_input() {
        let gpu = Context::test();
        let extent = [2, 5];
        let pixels: Vec<_> = (0..30).map(|i| i as f32 - 15.).collect();
        let input = gpu.upload("Small signed layers", &pixels).unwrap();
        let before = gpu.executor().activity();
        let repair = Defects::new(extent, [0; 2], Vec::new()).unwrap();
        let sweep = Despeckle::new(extent, true);
        let repaired = forward(gpu.executor(), &repair, extent, &input).unwrap();
        let swept = forward(gpu.executor(), &sweep, extent, &input).unwrap();
        let activity = gpu.executor().activity().since(before);
        assert_eq!(activity.dispatches, 0);
        assert_eq!(activity.allocations, 0);
        assert_eq!(activity.device_copy_bytes, 0);
        for output in [repaired, swept] {
            assert!(output.buffer().shares_storage(&input));
            assert_eq!(
                gpu.readback(output.buffer()).unwrap(),
                bytemuck::cast_slice::<_, u8>(&pixels)
            );
        }
        assert!(forward(gpu.executor(), &repair, [5, 2], &input).is_err());
        assert!(forward(gpu.executor(), &sweep, [5, 2], &input).is_err());
    }

    #[test]
    #[ignore = "gpu"]
    fn ordered_signed_repairs_keep_complete_images() {
        use crate::test_fixtures::{self, fixture};
        let fixture = fixture!("signed-repair.json");
        let gpu = Context::test();
        let mut outputs = Vec::new();
        for case in fixture["cases"].as_array().unwrap() {
            let width = case["width"].as_u64().unwrap() as u32;
            let height = case["height"].as_u64().unwrap() as u32;
            let mode = case["mode"].as_u64().unwrap();
            let input: Vec<f32> = case["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as f32)
                .collect();
            let records: Vec<u32> = case["records"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u32)
                .collect();
            let input = gpu.upload("Signed repair fixture", &input).unwrap();
            let extent = [width, height];
            let inputs = [(&input, extent)];
            let output = if mode == 0 {
                let repair = Defects::new(extent, [0; 2], records).unwrap();
                check_allocation(
                    gpu.executor(),
                    "SignedRepair",
                    &repair,
                    extent,
                    &inputs,
                    &[true],
                )
            } else {
                let sweep = Despeckle::new(extent, mode == 2);
                check_allocation(
                    gpu.executor(),
                    "SignedDespeckle",
                    &sweep,
                    extent,
                    &inputs,
                    &[true],
                )
            };
            outputs.push(
                bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec(),
            );
        }
        if test_fixtures::updating() {
            return test_fixtures::update("signed-repair.json", |f| {
                for (case, output) in f["cases"].as_array_mut().unwrap().iter_mut().zip(&outputs) {
                    case["output"] = serde_json::json!(output);
                }
            });
        }
        for (case, output) in fixture["cases"].as_array().unwrap().iter().zip(&outputs) {
            let label = format!("mode {} {}x{}", case["mode"], case["width"], case["height"]);
            test_fixtures::assert_near(&label, output, &case["output"], 0.);
        }
    }
}
