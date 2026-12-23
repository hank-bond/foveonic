//! Checks that changing samples outside each input’s support region leaves the render region unchanged.

use super::*;
use crate::{
    graph::{DataType, Demand, SupportRule},
    image::{Description, Layout, Space},
    interactive::Cache,
    render::{
        execute::{Input, Value},
        BaseResponse, PhotographicMethod, Rendering, Scale,
    },
};

/// A small rectangle of output, so its support region is much smaller than the image.
const RECTANGLE: [u32; 2] = [13, 9];
/// How far around each read rectangle the noise is redrawn. An operation
/// whose real reach exceeds its declaration by less than this is caught.
const REDRAWN: u32 = 96;

/// How a check reports an operation that refuses its noise inputs.
const CANNOT_RUN: &str = "cannot run on noise";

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
/// can stand in for, including non-displayable per-pixel buffers.
fn layout(data: DataType, extent: [u32; 2]) -> Option<NoiseLayout> {
    let packed = match data {
        DataType::PackedLabCodes => Some((3, (0., 65535.))),
        DataType::ShadowColorGuide => Some((4, (-0.125, 0.125))),
        _ => None,
    };
    if let Some((components, range)) = packed {
        return Some(NoiseLayout {
            extent,
            components,
            range,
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

#[test]
fn shadow_guide_noise_fits_the_declared_grid() {
    let extent = [5, 3];
    let data = DataType::ShadowColorGuide;
    let guide = layout(data, extent).unwrap();
    let mut slot = Slot {
        layout: guide,
        samples: vec![0.; 15 * guide.components],
    };
    redraw(&mut slot, [1, 1, 4, 2], &mut Noise(1));
    assert_eq!(
        data.byte_len(extent),
        Some(std::mem::size_of_val(slot.samples.as_slice()) as u64)
    );
    assert!(slot.samples[0] != 0.);
    assert_eq!(&slot.samples[24..36], &[0.; 12]);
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
                    buffer: engine
                        .gpu
                        .test_context()
                        .upload("Reach noise", &slot.samples)?,
                    description: slot.layout.description,
                },
            ))
        })
        .collect::<crate::source::Result<Vec<_>>>()?;
    // Seed the real connections so every input keeps its own grid. A stand-alone
    // RenderedInput would inherit the camera's storage dimensions instead.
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

/// Check two corners and several interior positions across the alignment
/// phases required by the support rules.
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

/// Check each output on noise using its declared support rules.
fn check_node(
    engine: &Engine,
    source: &Source,
    graph: &Graph,
    extents: &[[u32; 2]],
    index: usize,
    seed: u64,
) -> Option<std::result::Result<Tight, String>> {
    let node = &graph.nodes[index];
    if node.inputs.is_empty() {
        return None;
    }
    let reach = node.operation.region_requirements();
    let mut noise = Noise(seed);
    let mut slots = Vec::new();
    for &id in &node.inputs {
        let layout = layout(graph.outputs[id].data, extents[id])?;
        let [width, height] = layout.extent;
        let count = width as usize * height as usize * layout.components;
        let samples = (0..count).map(|_| noise.sample(layout.range)).collect();
        slots.push(Slot { layout, samples });
    }
    // An output laid out other than by pixel, such as a compact guide or a
    // table, cannot be compared rectangle by rectangle.
    let mut tight = None;
    for (slot, &id) in node.outputs.iter().enumerate() {
        let extent = extents[id];
        let output = &graph.outputs[id];
        let support_rules: Vec<_> = reach.support_rules(slot).collect();
        if support_rules.iter().all(|&f| f == SupportRule::Global)
            || layout(output.data, extent).is_none()
        {
            continue;
        }
        tight.get_or_insert(Tight::Pointwise);
        let name = output.name;
        let output_of = |slots: &[Slot]| {
            run(engine, source, graph, &node.inputs, slots, id)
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
        // reads through each input’s support rule, as `adjust` changes it.
        let mut redrawn = |rectangle: [u32; 4], adjust: &dyn Fn(SupportRule) -> SupportRule| {
            let mut redrawn: Vec<Slot> = slots
                .iter()
                .map(|slot| Slot {
                    samples: slot.samples.clone(),
                    ..*slot
                })
                .collect();
            for (slot, &support_rule) in redrawn.iter_mut().zip(&support_rules) {
                let read = adjust(support_rule);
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
        // Align the patch to every grid phase required by the support rules.
        let alignment =
            support_rules
                .iter()
                .fold(1, |alignment, support_rule| match support_rule {
                    SupportRule::Halo { alignment: a, .. } => crate::graph::lcm(alignment, *a),
                    _ => alignment,
                });
        let rectangles = rectangles(extent, alignment);
        for &rectangle in &rectangles {
            let changed = match redrawn(rectangle, &|support_rule| support_rule) {
                Ok(changed) => changed,
                Err(error) => return Some(Err(error)),
            };
            if !same_inside(extent, &base, &changed, rectangle) {
                return Some(Err(format!(
                    "{name}: {rectangle:?} of {extent:?} changed after redrawing outside the support regions for {support_rules:?}"
                )));
            }
        }
        // Would narrowing this halo by one sample miss a read on noise?
        let narrower = |support_rule| match support_rule {
            SupportRule::Halo { radius, alignment } if radius > 0 => SupportRule::Halo {
                radius: radius - 1,
                alignment,
            },
            support_rule => support_rule,
        };
        if matches!(tight, Some(Tight::Unread)) || support_rules.iter().all(|&f| narrower(f) == f) {
            continue;
        }
        let interior = rectangles[rectangles.len() / 2];
        tight = Some(match redrawn(interior, &narrower) {
            Ok(changed) if same_inside(extent, &base, &changed, interior) => Tight::Unread,
            Ok(_) => Tight::Read,
            Err(error) => return Some(Err(error)),
        });
    }
    tight.map(Ok)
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

/// Redraw noise outside each input’s support region and check that the
/// render region stays byte-identical. Test the corners, the interior and
/// selected alignment phases, including operations before the patch’s cut.
#[test]
#[ignore = "gpu originals"]
fn every_operation_reads_only_within_its_support_regions() {
    let root = crate::test_originals();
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
    let mut aligned = plain();
    aligned.merrill_align_layers = true;
    aligned.merrill_defringe = true;
    let mut monochrome = plain();
    monochrome.rendering = Rendering::Monochrome;
    monochrome.monochrome.texture.fine = 1.5;
    let mut checked: Vec<(&'static str, crate::recipe::Key)> = Vec::new();
    let (mut passed, mut failed, mut skipped, mut unread, mut unbuilt) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for name in [
        "blue-parking-sign.x3f",
        "dp3-merrill-medium.x3f",
        "dp3-merrill-low.x3f",
        "dp2-quattro.x3f",
        "sd-quattro-h.x3f",
        "sd14.x3f",
        "dp1.x3f",
    ] {
        let source = Source::open(root.join(name)).unwrap();
        for settings in [
            &plain(),
            &edited,
            &universal,
            &multiscale,
            &aligned,
            &monochrome,
        ] {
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
            let graph = match prepared {
                Ok((prepared, _)) => prepared.built.graph,
                Err(error) => {
                    unbuilt.push(format!("{name}: {error}"));
                    continue;
                }
            };
            let extents = graph.extents(RecipeInput::Original(&source).context().extent());
            for index in 0..graph.nodes.len() {
                let output = graph.nodes[index]
                    .outputs
                    .iter()
                    .map(|&id| graph.outputs[id].name)
                    .min()
                    .unwrap();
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
                    &graph,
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
    assert!(
        failed.is_empty(),
        "{} of {}:\n{}",
        failed.len(),
        failed.len() + passed.len(),
        failed.join("\n")
    );
}
