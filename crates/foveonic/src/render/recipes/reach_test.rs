//! Checks each operation's declared reach on noise: samples outside what a rectangle's footprints read never change it.

use super::*;
use crate::{
    graph::{DataType, Demand, Footprint, Operation},
    image::{Description, Layout, Space},
    interactive::Cache,
    render::{
        execute::{Input, Value},
        BaseResponse, PhotographicMethod, Rendering, Scale,
    },
};

/// A small rectangle of output, so its footprint is much smaller than the image.
const RECTANGLE: [u32; 2] = [13, 9];
/// How far around each read rectangle the noise is redrawn. An operation
/// whose real reach exceeds its declaration by less than this is caught.
const REDRAWN: u32 = 96;

/// How a check reports an operation that refuses its noise inputs.
const CANNOT_RUN: &str = "cannot run on noise";

/// Quattro blue-plane operations that cannot run alone on noise: the graph
/// gives Quattro's two sensor grids one extent, so their noise inputs have
/// the RGB grid's size. This is the open gap in the view-planning
/// specification's "Rendering a rectangle"; each must still fail to run, so
/// the list shrinks when the gap closes.
const BLUE_PLANE_EXTENT_GAP: &[&str] = &[
    "blue-mismatch.blue",
    "blue-refresh.rgb",
    "hlp.rgb",
    "luma-despeckle.blue",
    "luma-despeckle.dark-pairs",
    "phase-detection.blue",
    "phase-gain.blue",
    "shading.blue",
];

/// SplitMix64, so a failure can be replayed from its seed.
struct Noise(u64);
impl Noise {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1 << 24) as f32
    }
    /// A sample across a range of values and a little past them.
    fn sample(&mut self, (low, high): (f32, f32)) -> f32 {
        low + (high - low) * self.unit()
    }
}

/// How a noise input is laid out: its extent, floats per pixel and their
/// range, and its image description when it has one.
#[derive(Clone, Copy)]
struct NoiseLayout {
    extent: [u32; 2],
    components: usize,
    range: (f32, f32),
    description: Option<Description>,
}

/// The layout of an input of `data` over `extent`, for the data a noise input
/// can stand in for: images of floats and packed Lab codes.
fn layout(data: DataType, extent: [u32; 2]) -> Option<NoiseLayout> {
    if data == DataType::PackedLabCodes {
        return Some(NoiseLayout {
            extent,
            components: 3,
            range: (0., 65535.),
            description: None,
        });
    }
    let description = data.image_description(extent)?;
    let components = match description.layout {
        Layout::Rgb32Float => 3,
        Layout::Scalar32Float => 1,
        Layout::Rgba32FloatTexture | Layout::Rgba16FloatTexture | Layout::PackedRgb16 => {
            return None
        }
    };
    let range = match description.space {
        Space::ToneMappedRgb(_) => (0., 1.25),
        Space::LuminanceRatio => (0., 2.),
        Space::SensorMask => (0., 1.),
        Space::SignedDetail | Space::SignedCodeRgb => (-1000., 1000.),
        _ => (0., 5000.),
    };
    Some(NoiseLayout {
        extent,
        components,
        range,
        description: Some(description),
    })
}

/// One input slot: its layout and noise.
struct Slot {
    layout: NoiseLayout,
    samples: Vec<f32>,
}

fn run(
    engine: &Engine,
    source: &Source,
    graph: &Graph,
    inputs: &[usize],
    slots: &[Slot],
    output: usize,
) -> crate::source::Result<Vec<u8>> {
    let values = inputs
        .iter()
        .zip(slots)
        .map(|(&id, slot)| {
            Ok((
                id,
                Value {
                    working_scale: Scale::NATIVE,
                    view: None,
                    view_baked: false,
                    buffer: engine.gpu.upload("Reach noise", &slot.samples)?,
                    description: slot.layout.description,
                },
            ))
        })
        .collect::<crate::source::Result<Vec<_>>>()?;
    let mut cache = Cache::holding(graph, values);
    let mut execution = Execution {
        cache: Some(&mut cache),
        ..Default::default()
    };
    let value = engine
        .run_graph(
            Input::Source(source),
            graph,
            &[output],
            &mut Profile::default(),
            &mut execution,
        )?
        .remove(0);
    engine.gpu.readback(&value.buffer)
}

/// Redraw the noise of every sample within `REDRAWN` of `kept` but outside it.
fn redraw(slot: &mut Slot, kept: [u32; 4], noise: &mut Noise) {
    let [width, height] = slot.layout.extent;
    let components = slot.layout.components;
    for y in kept[1].saturating_sub(REDRAWN)..(kept[3] + REDRAWN).min(height) {
        for x in kept[0].saturating_sub(REDRAWN)..(kept[2] + REDRAWN).min(width) {
            if (kept[0]..kept[2]).contains(&x) && (kept[1]..kept[3]).contains(&y) {
                continue;
            }
            let at = (y as usize * width as usize + x as usize) * components;
            for value in &mut slot.samples[at..at + components] {
                *value = noise.sample(slot.layout.range);
            }
        }
    }
}

/// The rectangles to check: two corners and the interior at several phases
/// of the coarsest alignment its footprints depend on.
fn rectangles(extent: [u32; 2], alignment: u32) -> Vec<[u32; 4]> {
    let size = [RECTANGLE[0].min(extent[0]), RECTANGLE[1].min(extent[1])];
    let mut corners = vec![[0, 0], [extent[0] - size[0], extent[1] - size[1]]];
    for phase in [0, 1, alignment / 2, alignment - 1] {
        corners.push(std::array::from_fn(|axis| {
            (extent[axis] / 2 / alignment * alignment + phase).min(extent[axis] - size[axis])
        }));
    }
    corners.sort_unstable();
    corners.dedup();
    corners
        .into_iter()
        .map(|[x, y]| [x, y, x + size[0], y + size[1]])
        .collect()
}

/// Whether two outputs of `extent` hold the same bytes inside `rectangle`.
fn same_inside(extent: [u32; 2], a: &[u8], b: &[u8], rectangle: [u32; 4]) -> bool {
    let pixel = a.len() / extent[0] as usize / extent[1] as usize;
    let row = extent[0] as usize * pixel;
    (rectangle[1]..rectangle[3]).all(|y| {
        let start = y as usize * row + rectangle[0] as usize * pixel;
        let end = y as usize * row + rectangle[2] as usize * pixel;
        a[start..end] == b[start..end]
    })
}

/// Check node `index` of `graph` alone on noise: its main output and each
/// side output, through the footprints each declares. Returns what was
/// found: None when the node has nothing a rectangle can be checked on.
fn check_node(
    engine: &Engine,
    source: &Source,
    graph: &mut Graph,
    extents: &[[u32; 2]],
    index: usize,
    seed: u64,
) -> Option<std::result::Result<Tight, String>> {
    let node = &graph.nodes[index];
    if node.inputs.is_empty() {
        return None;
    }
    // Each output's footprint on every slot. A side output that does not
    // read a slot leaves it as it is.
    let reads: Vec<Vec<Footprint>> = {
        let reach = node.operation.reach();
        let mut reads = vec![reach.inputs.iter().map(|input| input.footprint).collect()];
        for side in &reach.sides {
            let mut footprints = vec![Footprint::Global; node.inputs.len()];
            for &(slot, footprint) in side {
                footprints[slot] = footprint;
            }
            reads.push(footprints);
        }
        reads
    };
    let mut noise = Noise(seed);
    let mut slots = Vec::new();
    for &id in &node.inputs {
        let layout = layout(graph.outputs[id].data, extents[id])?;
        let [width, height] = layout.extent;
        let count = width as usize * height as usize * layout.components;
        let samples = (0..count).map(|_| noise.sample(layout.range)).collect();
        slots.push(Slot { layout, samples });
    }
    let extent = extents[node.outputs[0]];
    // An output laid out other than by pixel, such as a compact guide or a
    // table, cannot be compared rectangle by rectangle.
    let checked: Vec<usize> = (0..node.outputs.len())
        .filter(|&output| {
            reads[output]
                .iter()
                .any(|footprint| *footprint != Footprint::Global)
                && layout(graph.outputs[node.outputs[output]].data, extent).is_some()
        })
        .collect();
    if checked.is_empty() {
        return None;
    }
    let data: Vec<_> = node
        .inputs
        .iter()
        .map(|&id| graph.outputs[id].data)
        .collect();
    let operation = std::mem::replace(&mut graph.nodes[index].operation, Operation::Source);
    let mut alone = Graph::default();
    let inputs: Vec<usize> = data
        .into_iter()
        .enumerate()
        .map(|(slot, data)| {
            alone
                .add_scoped(
                    Operation::RenderedInput { data },
                    &[],
                    &format!("slot {slot}"),
                )
                .unwrap()
        })
        .collect();
    if let Err(error) = alone.add(operation, &inputs) {
        return Some(Err(format!("cannot run alone: {error}")));
    }
    let outputs = alone.nodes.last().unwrap().outputs.clone();
    let mut tight = Tight::Pointwise;
    for output in checked {
        let footprints = &reads[output];
        let name = alone.outputs[outputs[output]].name;
        let output_of = |slots: &[Slot]| {
            run(engine, source, &alone, &inputs, slots, outputs[output])
                .map_err(|error| format!("{name}: {error}"))
        };
        let base = match output_of(&slots) {
            Ok(base) => base,
            Err(error) => return Some(Err(format!("{CANNOT_RUN}: {error}"))),
        };
        match output_of(&slots) {
            Ok(again) if again == base => {}
            Ok(_) => return Some(Err(format!("{name} is not deterministic on noise"))),
            Err(error) => return Some(Err(error)),
        }
        // The output after redrawing every input outside what `rectangle`
        // reads through each slot's footprint, as `adjust` changes it.
        let mut redrawn = |rectangle: [u32; 4], adjust: &dyn Fn(Footprint) -> Footprint| {
            let mut redrawn: Vec<Slot> = slots
                .iter()
                .map(|slot| Slot {
                    samples: slot.samples.clone(),
                    ..*slot
                })
                .collect();
            for (slot, &footprint) in redrawn.iter_mut().zip(footprints) {
                let read = adjust(footprint);
                match crate::graph::input_demand(
                    read,
                    Demand::Region(rectangle),
                    slot.layout.extent,
                ) {
                    Ok(Demand::Region(kept)) => redraw(slot, kept, &mut noise),
                    Ok(_) => {}
                    Err(error) => return Err(format!("{name} {rectangle:?}: {error}")),
                }
            }
            output_of(&redrawn).map_err(|error| format!("{rectangle:?}: {error}"))
        };
        // Every phase the footprints depend on together, as a patch aligns.
        let alignment = footprints
            .iter()
            .fold(1, |alignment, footprint| match footprint {
                Footprint::Halo { alignment: a, .. } => crate::graph::lcm(alignment, *a),
                _ => alignment,
            });
        let rectangles = rectangles(extent, alignment);
        for &rectangle in &rectangles {
            let changed = match redrawn(rectangle, &|footprint| footprint) {
                Ok(changed) => changed,
                Err(error) => return Some(Err(error)),
            };
            if !same_inside(extent, &base, &changed, rectangle) {
                return Some(Err(format!(
                    "{name}: {rectangle:?} of {extent:?} changed when samples outside {footprints:?} did"
                )));
            }
        }
        // Whether a main output's halo one sample narrower would already
        // miss a read, on noise.
        let narrower = |footprint| match footprint {
            Footprint::Halo { radius, alignment } if radius > 0 => Footprint::Halo {
                radius: radius - 1,
                alignment,
            },
            footprint => footprint,
        };
        if output != 0 || footprints.iter().all(|&f| narrower(f) == f) {
            continue;
        }
        let interior = rectangles[rectangles.len() / 2];
        tight = match redrawn(interior, &narrower) {
            Ok(changed) if same_inside(extent, &base, &changed, interior) => Tight::Unread,
            Ok(_) => Tight::Read,
            Err(error) => return Some(Err(error)),
        };
    }
    Some(Ok(tight))
}

/// Whether a halo's outermost ring is read on noise.
enum Tight {
    /// No halo to narrow.
    Pointwise,
    /// A rectangle changes when its halo's outermost ring does.
    Read,
    /// It does not: the radius may be larger than needed, or the outermost
    /// ring matters only for data noise does not produce.
    Unread,
}

/// Every operation that reads less than its whole input, run alone on noise:
/// redrawing the samples outside what its footprints say a rectangle reads,
/// at corners, in the interior and at every alignment phase, leaves that
/// rectangle byte-identical. This covers operations before a patch's cut,
/// which no patch compares.
#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn every_operation_reads_no_further_than_its_footprints() {
    let root = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let engine = Engine::test_executor();
    let plain = || {
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.sharpen_amount = Some(0.75);
        settings
    };
    let mut edited = plain();
    edited.reconstruction = Some(Default::default());
    edited.tone_enabled = true;
    edited.photographic.tone_method = PhotographicMethod::Universal;
    edited.photographic.base_response = BaseResponse::Natural;
    edited.photographic.local_contrast = 0.4;
    edited.color_editor_enabled = true;
    edited.photographic.color_editor.bands[0].lightness = 0.5;
    edited.neutralize_shadows.strength = 0.8;
    edited.tonal_ranges.whites = -1.;
    edited.dehaze.amount = 35.;
    let mut universal = plain();
    universal.sharpening_enabled = true;
    universal.photographic.sharpening.method = PhotographicMethod::Universal;
    universal.photographic.sharpening.amount = 1.;
    let mut multiscale = plain();
    multiscale.reconstruction = Some(Default::default());
    multiscale.merrill_noise_method = crate::render::MerrillNoiseMethod::MultiscaleRows;
    let mut monochrome = plain();
    monochrome.rendering = Rendering::Monochrome;
    monochrome.monochrome.texture.fine = 1.5;
    let mut checked: Vec<(&'static str, crate::recipe::Key)> = Vec::new();
    let mut refused = Vec::new();
    let (mut passed, mut failed, mut skipped, mut unread, mut unbuilt) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for name in [
        "blue-parking-sign.x3f",
        "dp3-merrill-medium.x3f",
        "dp3-merrill-low.x3f",
        "dp2-quattro.x3f",
        "dp3-quattro-iso800.x3f",
        "sd-quattro-h.x3f",
        "sd14.x3f",
        "dp1.x3f",
    ] {
        let source = Source::open(root.join(name)).unwrap();
        for settings in [&plain(), &edited, &universal, &multiscale, &monochrome] {
            let mut settings = settings.clone();
            crate::render::family_of(&source.metadata)
                .unwrap()
                .normalize(&mut settings);
            let prepared = engine.prepare_recipe(
                RecipeInput::Original(&source),
                &settings,
                Recipe::Photographic(&["final"]),
                &mut Profile::default(),
                &mut Execution::default(),
            );
            let mut graph = match prepared {
                Ok(prepared) => prepared.built.graph,
                Err(error) => {
                    unbuilt.push(format!("{name}: {error}"));
                    continue;
                }
            };
            let extents = graph.extents(RecipeInput::Original(&source).context().extent());
            for index in 0..graph.nodes.len() {
                let main = graph.nodes[index].outputs[0];
                let output = graph.outputs[main].name;
                let key = graph.nodes[index].operation.key(output);
                if checked
                    .iter()
                    .any(|(name, seen)| *name == output && *seen == key)
                {
                    continue;
                }
                checked.push((output, key));
                let label = format!("{name}: {output}");
                match check_node(
                    &engine,
                    &source,
                    &mut graph,
                    &extents,
                    index,
                    checked.len() as u64,
                ) {
                    Some(Ok(tight)) => {
                        if let Tight::Unread = tight {
                            unread.push(label.clone());
                        }
                        passed.push(label);
                    }
                    Some(Err(error))
                        if error.starts_with(CANNOT_RUN)
                            && BLUE_PLANE_EXTENT_GAP.contains(&output) =>
                    {
                        refused.push(output)
                    }
                    Some(Err(error)) => failed.push(format!("{label}: {error}")),
                    None => skipped.push(label),
                }
            }
        }
    }
    eprintln!("checked alone on noise: {}", passed.join(", "));
    eprintln!("not checkable on noise: {}", skipped.join(", "));
    // An overstated radius costs work, not correctness, and noise cannot
    // prove a radius is too large, so this is reported rather than asserted.
    eprintln!("outermost halo ring unread on noise: {}", unread.join(", "));
    assert!(
        unbuilt.is_empty(),
        "recipes that do not build: {}",
        unbuilt.join("; ")
    );
    assert!(!passed.is_empty(), "no operation was checked");
    for known in BLUE_PLANE_EXTENT_GAP {
        assert!(
            refused.contains(known) && !passed.iter().any(|label| label.ends_with(known)),
            "{known} runs on noise; remove it from BLUE_PLANE_EXTENT_GAP"
        );
    }
    assert!(
        failed.is_empty(),
        "{} of {}:\n{}",
        failed.len(),
        failed.len() + passed.len(),
        failed.join("\n")
    );
}
