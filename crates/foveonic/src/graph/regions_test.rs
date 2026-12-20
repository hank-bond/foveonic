//! Checks backward branch union and regional storage selection without executing image work.

use super::*;
use crate::nodes::finish::{adaptive_tone, tone_equalizer};
use crate::{
    graph::contract::FilteredTiles,
    nodes::color::reconstruction::{Column, NoiseBase, NoiseContext, Stitch},
};
use crate::{
    graph::{DataType, Operation},
    nodes::sensor::phase_extraction,
    noise::Parameters,
};
use bytemuck::Zeroable;

/// The rectangle on which an operation stores its image, its own, or the
/// one an adaptive or tonal-ranges operation keeps from its input.
trait Stored {
    fn stored(&self) -> Option<[u32; 4]>;
}
impl Stored for Operation {
    fn stored(&self) -> Option<[u32; 4]> {
        match self {
            Operation::AdaptiveTone(adaptive_tone::Apply { window, .. })
            | Operation::TonalRanges(tone_equalizer::Ranges { window, .. }) => {
                window.output.or(window.input)
            }
            Operation::Banding(p) => p.compact_bounds(),
            Operation::Monochrome(crate::nodes::monochrome::Pass {
                stage: crate::nodes::monochrome::Stage::Histogram(bounds),
                ..
            }) => *bounds,
            _ => None,
        }
    }
}

fn parameters() -> Parameters {
    let mut p = Parameters::zeroed();
    p.source = [512, 384, 4, 4];
    p.tile = [144, 112, 8, 11];
    p.reduction[0] = 1.;
    p.full_frame()
}

fn graph() -> (Graph, usize, usize) {
    let metadata = crate::nodes::sensor::areas::tests::metadata(
        [512, 384],
        &[
            ("ActiveImageArea", [8., 8., 503., 375.]),
            ("KeepImageArea", [0., 0., 511., 383.]),
        ],
    );
    let mut graph = Graph::default();
    let source = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: crate::graph::DataType::CalibratedLayers,
            }
            .into(),
            &[],
        )
        .unwrap();
    let band = crate::nodes::sensor::banding::describe(&metadata, [1.; 3]).unwrap();
    let node = graph
        .connect(band, "", |p| Ok([p.input.from(source)]))
        .unwrap();
    let rows = node.id(&node.ports.image).unwrap().index();
    (graph, source, rows)
}

#[test]
fn demands_union_branches_before_propagating_to_shared_inputs() {
    let (mut graph, source, rows) = graph();
    let p = parameters().for_region([140, 110, 160, 130]).unwrap();
    let q = parameters().for_region([390, 210, 410, 230]).unwrap();
    let a = graph
        .add(Operation::NoiseBase(NoiseBase(p)), &[rows])
        .unwrap();
    let column = graph
        .connect(
            Column {
                params: q,
                enabled: true,
            },
            "",
            |p| Ok([p.input.from(rows)]),
        )
        .unwrap();
    let b = column.id(&column.ports.tiles).unwrap().index();
    let image = column.id(&column.ports.layers).unwrap().index();
    let sizes = graph.extents([512, 384]);
    assert_eq!(sizes[b], [144, 112]);
    assert_eq!(sizes[image], [20, 20]);
    let demands = graph
        .demands(&[(a, Demand::Whole), (b, Demand::Whole)], [512, 384])
        .unwrap();
    let expected = Demand::Region(p.required_sensor_bounds())
        .union(Demand::Region(q.required_sensor_bounds()));
    assert_eq!(demands[rows], expected);
    let Demand::Region(bounds) = expected else {
        panic!("region")
    };
    let Operation::Banding(ref operation) = graph.nodes[graph.outputs[rows].producer].operation
    else {
        panic!("banding")
    };
    // Whole rows within a patch side, inside the layers.
    let side = operation.patch_side();
    assert_eq!(
        demands[source],
        Demand::Region([
            0,
            bounds[1].saturating_sub(side),
            512,
            (bounds[3] + side).min(384)
        ])
    );
    assert_eq!(Demand::Unused.union(expected), expected);
    assert_eq!(Demand::Whole.union(expected), Demand::Whole);
    assert!(graph
        .demands(&[(usize::MAX, Demand::Whole)], [512, 384])
        .is_err());
}

#[test]
fn whole_table_demand_does_not_become_a_photographic_rectangle() {
    let (mut graph, source, rows) = graph();
    let p = parameters().for_region([140, 110, 160, 130]).unwrap();
    let image = graph
        .add(Operation::NoiseBase(NoiseBase(p)), &[rows])
        .unwrap();
    let table = graph.named_output(rows, "banding.rows").unwrap();
    let extents = graph.extents([512, 384]);
    assert_eq!(extents[table], [1, 384]);
    let data = graph.outputs[table].data;
    assert_eq!(data, DataType::RowTable);
    assert_eq!(data.byte_len(extents[table]), Some(384 * 16));
    graph
        .resolve_regions(
            &[(image, Demand::Whole), (table, Demand::Whole)],
            [512, 384],
            |_, _| false,
        )
        .unwrap();
    assert_eq!(
        graph
            .demands(
                &[(image, Demand::Whole), (table, Demand::Whole)],
                [512, 384]
            )
            .unwrap()[source],
        Demand::Whole
    );
    assert_eq!(
        graph.nodes[graph.outputs[rows].producer].operation.stored(),
        None
    );
}

#[test]
fn storage_choice_preserves_cached_whole_and_prefers_cached_compact() {
    for cached in ["none", "whole", "both"] {
        let (mut graph, source, rows) = graph();
        graph.retain_for_session(rows);
        let p = parameters().for_region([140, 110, 160, 130]).unwrap();
        let bounds = p.required_sensor_bounds();
        let image = graph
            .add(Operation::NoiseBase(NoiseBase(p)), &[rows])
            .unwrap();
        graph
            .resolve_regions(&[(image, Demand::Whole)], [512, 384], |graph, id| {
                assert_eq!(id, rows);
                let compact = graph.nodes[graph.outputs[id].producer]
                    .operation
                    .stored()
                    .is_some();
                cached == "both" || (cached == "whole" && !compact)
            })
            .unwrap();
        let extents = graph.extents([512, 384]);
        let outputs = &graph.nodes[graph.outputs[image].producer].outputs;
        let [l, t, r, b] = bounds;
        let expected = if cached == "whole" {
            [512, 384]
        } else {
            [r - l, b - t]
        };
        assert_eq!(extents[rows], expected);
        for &id in outputs {
            assert_eq!(extents[id], p.atlas_extent());
        }
        let Operation::NoiseBase(resolved) = graph.nodes[graph.outputs[image].producer].operation
        else {
            panic!("base")
        };
        assert_eq!(
            graph.session_outputs,
            [if cached == "whole" { rows } else { source }]
        );
        assert_eq!(
            resolved.0.input_bounds,
            if cached == "whole" {
                [0, 0, 512, 384]
            } else {
                bounds
            }
        );
    }
}

#[test]
fn global_context_and_unconverted_consumers_require_whole_storage() {
    let (mut graph, source, rows) = graph();
    let context = graph
        .add(
            Operation::NoiseContext(NoiseContext::new(parameters()).unwrap()),
            &[rows],
        )
        .unwrap();
    let demands = graph
        .resolve_regions(&[(context, Demand::Whole)], [512, 384], |_, _| false)
        .unwrap();
    assert_eq!(demands[rows], Demand::Whole);
    assert_eq!(demands[source], Demand::Whole);
    assert!(graph.nodes[graph.outputs[rows].producer]
        .operation
        .stored()
        .is_none());
    let unused = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: crate::graph::DataType::CalibratedLayers,
            }
            .into(),
            &[],
        )
        .unwrap();
    assert_eq!(
        graph
            .demands(&[(context, Demand::Whole)], [512, 384])
            .unwrap()[unused],
        Demand::Unused
    );
}

#[test]
fn repeated_bindings_union_each_input_slots_requirements() {
    use crate::{color_space::ColorSpace, graph::DataType, nodes::finish::color_editor};
    let space = ColorSpace::Srgb;
    let extent = [512, 384];
    let mut graph = Graph::default();
    let input = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::LinearRgb(space),
            }
            .into(),
            &[],
        )
        .unwrap();
    let params = color_editor::Prepared::new(
        color_editor::Controls::from_lightness([0.2; 8]),
        space,
        4095.,
        4095.,
        1.,
        false,
    );
    let radius = params.guide_radius();
    // The edited image is read pointwise and its guide with a halo; both are
    // the same image here.
    let node = graph
        .connect(params, "", |p| {
            Ok([p.image.input().from(input), p.guide.from(input)])
        })
        .unwrap();
    let output = node.id(node.ports.image.output()).unwrap().index();
    let demands = graph
        .demands(&[(output, Demand::Region([100, 90, 140, 120]))], extent)
        .unwrap();
    assert_eq!(
        demands[input],
        Demand::Region([100 - radius, 90 - radius, 140 + radius, 120 + radius])
    );
}

fn finishing_graph() -> (Graph, usize, usize, usize, usize) {
    use crate::{color_space::ColorSpace, graph::DataType, render::BaseResponse};
    let space = ColorSpace::Srgb;
    let extent = [4096, 3072];
    let mut graph = Graph::default();
    let rgb = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::LinearRgb(space),
            }
            .into(),
            &[],
        )
        .unwrap();
    let mask = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::BrightnessGuide,
            }
            .into(),
            &[],
        )
        .unwrap();
    let fit = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::AdaptiveToneFit,
            }
            .into(),
            &[],
        )
        .unwrap();
    let curve = vec![0., 0.25, 1.];
    let params = adaptive_tone::Params::new(
        extent,
        [0, 0, extent[0], extent[1]],
        4095.,
        space,
        BaseResponse::Natural,
        Default::default(),
        &curve,
    )
    .unwrap();
    let adaptive = graph
        .add(
            Operation::AdaptiveTone(adaptive_tone::Apply {
                window: Default::default(),
                params,
                curve: curve.into(),
                space,
            }),
            &[rgb, mask, fit],
        )
        .unwrap();
    let guide = tone_equalizer::Guide::new(extent, 384, space).unwrap();
    let mask = graph
        .add(
            Operation::ToneMask(tone_equalizer::ToneMask { guide, space }),
            &[adaptive],
        )
        .unwrap();
    let hdr = graph
        .add(
            Operation::TonalRanges(tone_equalizer::Ranges {
                sampling: None,
                window: Default::default(),
                white: 4095.,
                controls: tone_equalizer::Controls {
                    whites: -1.,
                    ..Default::default()
                },
                pivot: -2.,
                space,
            }),
            &[adaptive, mask],
        )
        .unwrap();
    let alias = graph
        .add(
            crate::graph::boundary::ImageAlias {
                dehaze_basis: None,
                data: DataType::LinearRgb(space),
                output: "regional.finishing",
            }
            .into(),
            &[hdr],
        )
        .unwrap();
    let tone = graph
        .add(
            Operation::Tone(crate::nodes::finish::tone::Tone {
                curve: vec![0., 1.].into(),
                exposure: 1.,
                space,
            }),
            &[alias],
        )
        .unwrap();
    (graph, adaptive, mask, hdr, tone)
}

#[test]
fn finishing_windows_shrink_after_adaptive_and_hdr_without_replanning_camera_support() {
    let (mut graph, adaptive, mask, hdr, tone) = finishing_graph();
    let requested = [1800, 1200, 2280, 1680];
    graph.set_view(
        tone,
        crate::image::View {
            sampling: None,
            crop: requested,
            rotation: 0,
            extent: [480, 480],
        },
    );
    let demands = graph
        .resolve_regions(
            &[(tone, Demand::Region(requested))],
            [4096, 3072],
            |_, _| false,
        )
        .unwrap();
    // The HDR guide's existing 976-pixel support plus interpolation belongs on
    // its Adaptive input. Adaptive reads its own regional support around that.
    let adaptive_bounds = [816, 216, 3264, 2664];
    assert_eq!(demands[adaptive], Demand::Region(adaptive_bounds));
    assert_eq!(demands[0], Demand::Region([812, 212, 3268, 2668]));
    let operation = |id: usize| &graph.nodes[graph.outputs[id].producer].operation;
    assert_eq!(operation(adaptive).stored(), Some(adaptive_bounds));
    assert_eq!(graph.extents([4096, 3072])[adaptive], [2448, 2448]);
    let Operation::ToneMask(tone_equalizer::ToneMask { guide, .. }) = operation(mask) else {
        panic!("guide")
    };
    assert_eq!(guide.extent(), [2448, 2448]);
    let Operation::TonalRanges(tone_equalizer::Ranges { window, .. }) = operation(hdr) else {
        panic!("HDR")
    };
    assert_eq!(window.input, Some(adaptive_bounds));
    assert_eq!(window.output, Some(requested));
    let copy = window.crop([2448, 2448]).unwrap().unwrap();
    assert_eq!(copy.extent(), [480, 480]);
    assert_eq!(copy.input_bounds(), [984, 984, 1464, 1464]);
    assert_eq!(graph.outputs[tone].view.unwrap().crop, [0, 0, 480, 480]);
}

#[test]
fn whole_finishing_inspection_keeps_the_original_storage_and_keys() {
    let (mut graph, adaptive, mask, hdr, tone) = finishing_graph();
    let keys: Vec<_> = graph
        .nodes
        .iter()
        .map(|node| node.operation.key(graph.outputs[node.outputs[0]].name))
        .collect();
    graph
        .resolve_regions(&[(tone, Demand::Whole)], [4096, 3072], |_, _| false)
        .unwrap();
    for (node, key) in graph.nodes.iter().zip(keys) {
        assert!(node.operation.key(graph.outputs[node.outputs[0]].name) == key);
    }
    assert!(graph.nodes[graph.outputs[adaptive].producer]
        .operation
        .stored()
        .is_none());
    assert!(graph.nodes[graph.outputs[hdr].producer]
        .operation
        .stored()
        .is_none());
    let Operation::ToneMask(tone_equalizer::ToneMask { guide, .. }) =
        graph.nodes[graph.outputs[mask].producer].operation
    else {
        panic!("guide")
    };
    assert_eq!(guide.extent(), [4096, 3072]);
}

#[test]
fn retained_broad_adaptive_storage_remains_usable_by_a_compact_hdr_output() {
    let (mut graph, adaptive, mask, hdr, tone) = finishing_graph();
    let requested = [1800, 1200, 2280, 1680];
    graph
        .resolve_regions(
            &[(tone, Demand::Region(requested))],
            [4096, 3072],
            |graph, id| {
                if id != adaptive {
                    return false;
                }
                let stored = graph.nodes[graph.outputs[id].producer].operation.stored();
                let extent = stored.map_or([4096, 3072], |[l, t, r, b]| [r - l, b - t]);
                assert_eq!(graph.extents([4096, 3072])[id], extent);
                stored.is_none()
            },
        )
        .unwrap();
    let operation = |id: usize| &graph.nodes[graph.outputs[id].producer].operation;
    assert!(operation(adaptive).stored().is_none());
    let Operation::ToneMask(tone_equalizer::ToneMask { guide, .. }) = operation(mask) else {
        panic!("guide")
    };
    assert_eq!(guide.extent(), [4096, 3072]);
    let Operation::TonalRanges(tone_equalizer::Ranges { window, .. }) = operation(hdr) else {
        panic!("HDR")
    };
    assert!(window.input.is_none());
    assert_eq!(window.output, Some(requested));
    assert_eq!(
        window.crop([4096, 3072]).unwrap().unwrap().input_bounds(),
        requested
    );
}

#[test]
fn local_contrast_keeps_its_preceding_adaptive_and_hdr_work_whole() {
    use crate::{color_space::ColorSpace, nodes::finish::photographic};
    let (mut graph, adaptive, _, hdr, _) = finishing_graph();
    let filter = graph
        .add(
            photographic::local_contrast::Prepared::new(ColorSpace::Srgb, 1., 1., 1.).into(),
            &[hdr],
        )
        .unwrap();
    graph
        .resolve_regions(
            &[(filter, Demand::Region([1800, 1200, 2280, 1680]))],
            [4096, 3072],
            |_, _| false,
        )
        .unwrap();
    for id in [adaptive, hdr] {
        let node = &graph.nodes[graph.outputs[id].producer];
        assert!(node.operation.stored().is_none());
    }
}

#[test]
fn compact_finishing_cache_probe_uses_its_rebased_explicit_view() {
    let (mut graph, adaptive, _, _, tone) = finishing_graph();
    let requested = [1800, 1200, 2280, 1680];
    graph.set_view(
        adaptive,
        crate::image::View {
            sampling: None,
            crop: requested,
            rotation: 0,
            extent: [480, 480],
        },
    );
    let probes = std::cell::Cell::new(0);
    graph
        .resolve_regions(
            &[(tone, Demand::Region(requested))],
            [4096, 3072],
            |graph, id| {
                if id != adaptive {
                    return false;
                }
                let bounds = graph.nodes[graph.outputs[id].producer].operation.stored();
                assert_eq!(bounds, Some([816, 216, 3264, 2664]));
                assert_eq!(graph.outputs[id].view.unwrap().crop, [984, 984, 1464, 1464]);
                probes.set(probes.get() + 1);
                true
            },
        )
        .unwrap();
    assert_eq!(probes.get(), 1);
}

#[test]
fn extraction_requests_its_complete_authored_rect_until_it_can_materialize_a_subregion() {
    use crate::{color_space::ColorSpace, graph::DataType, nodes::finish::image_region};
    let (mut graph, adaptive, _, _, _) = finishing_graph();
    let extract = graph
        .add(
            image_region::Region::new(
                DataType::LinearRgb(ColorSpace::Srgb),
                [4096, 3072],
                [1200, 800, 2600, 2200],
                "regional.extraction",
            )
            .unwrap()
            .into(),
            &[adaptive],
        )
        .unwrap();
    let demands = graph
        .resolve_regions(
            &[(extract, Demand::Region([20, 30, 100, 110]))],
            [4096, 3072],
            |_, _| false,
        )
        .unwrap();
    assert_eq!(demands[adaptive], Demand::Region([1200, 800, 2600, 2200]));
    let op = &graph.nodes[graph.outputs[extract].producer].operation;
    assert_eq!(graph.extents([4096, 3072])[extract], [1400, 1400]);
    assert_eq!(
        op.region_requirements().inputs[0].support_rule,
        SupportRule::Fixed([0, 0, 1400, 1400])
    );
}

#[test]
fn mapped_hdr_keeps_its_guide_whole_and_requests_only_local_rgb() {
    use crate::{color_space::ColorSpace, graph::DataType};
    let space = ColorSpace::Srgb;
    let mut graph = Graph::default();
    let rgb = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::LinearRgb(space),
            }
            .into(),
            &[],
        )
        .unwrap();
    let mask = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::BrightnessGuide,
            }
            .into(),
            &[],
        )
        .unwrap();
    let hdr = graph
        .add(
            Operation::TonalRanges(tone_equalizer::Ranges {
                sampling: Some(
                    tone_equalizer::GuideSampling::new(
                        [1024, 768],
                        [0, 0, 1024, 768],
                        [[0.5, 0., 0., 0.], [0., 0.5, 0., 0.]],
                        2,
                        2,
                    )
                    .unwrap(),
                ),
                window: Default::default(),
                white: 4095.,
                pivot: -2.,
                space,
                controls: tone_equalizer::Controls {
                    shadows: 0.5,
                    ..Default::default()
                },
            }),
            &[rgb, mask],
        )
        .unwrap();
    let requested = [101, 203, 301, 403];
    let demands = graph
        .resolve_regions(&[(hdr, Demand::Region(requested))], [4096, 3072], |_, _| {
            false
        })
        .unwrap();
    assert_eq!(demands[rgb], Demand::Region([98, 200, 304, 406]));
    assert_eq!(demands[mask], Demand::Whole);
    let Operation::TonalRanges(tone_equalizer::Ranges { window, .. }) =
        &graph.nodes[graph.outputs[hdr].producer].operation
    else {
        panic!("HDR")
    };
    // RenderedInput already owns Whole storage. A compact producer can supply
    // just the requested RGB without changing the independent guide's storage.
    assert_eq!(window.input, None);
    let compact = &mut graph.nodes[graph.outputs[hdr].producer].operation;
    compact
        .take_input_windows(&[Some([98, 200, 304, 406]), None])
        .unwrap();
    let Operation::TonalRanges(tone_equalizer::Ranges { window, .. }) = compact else {
        panic!("HDR")
    };
    assert_eq!(window.input, Some([98, 200, 304, 406]));
    assert_eq!(window.output, Some(requested));
}

#[test]
fn a_consumer_without_a_window_keeps_its_producers_whole() {
    use crate::color_space::ColorSpace;
    let (mut graph, adaptive, _, hdr, _) = finishing_graph();
    let alias = graph
        .outputs
        .iter()
        .position(|o| o.name == "regional.finishing")
        .unwrap();
    let space = ColorSpace::Srgb;
    // Sharpening reads one sample around each output but processes a whole buffer.
    let signal = graph
        .add(
            Operation::SharpSignal(crate::nodes::finish::sharpen::SharpSignal { space, scale: 1. }),
            &[alias],
        )
        .unwrap();
    let requested = [1800, 1200, 2280, 1680];
    let demands = graph
        .resolve_regions(
            &[(signal, Demand::Region(requested))],
            [4096, 3072],
            |_, _| false,
        )
        .unwrap();
    // Its high-pass is zero within two samples of an edge, so a rectangle
    // needs two samples of context to match the whole image.
    assert_eq!(demands[alias], Demand::Region([1798, 1198, 2282, 1682]));
    let operation = |id: usize| &graph.nodes[graph.outputs[id].producer].operation;
    assert_eq!(operation(hdr).stored(), None);
    assert_eq!(operation(adaptive).stored(), None);
}

#[test]
fn only_the_detail_output_expands_the_root_read() {
    use crate::nodes::finish::root_detail;
    let extent = [91, 73];
    let mut graph = Graph::default();
    let input = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::LinearCodeRgb,
            }
            .into(),
            &[],
        )
        .unwrap();
    graph.mark_patch_input(input);
    let root = root_detail::Prepared::new(extent, [0, 0, 91, 73], 0.001, 200, 1.).unwrap();
    let pair = graph
        .connect(root, "", |p| Ok([p.input.from(input)]))
        .unwrap();
    let rgb = pair.id(&pair.ports.rgb).unwrap().index();
    let detail = pair.id(&pair.ports.detail).unwrap().index();
    for (rect, halo) in [
        ([8, 9, 25, 30], [6, 7, 27, 32]),
        ([0, 0, 15, 12], [0, 0, 17, 14]),
        ([90, 72, 91, 73], [88, 70, 91, 73]),
    ] {
        for (output, expected) in [(rgb, rect), (detail, halo)] {
            let demand = graph
                .demands(&[(output, Demand::Region(rect))], extent)
                .unwrap();
            assert_eq!(demand[input], Demand::Region(expected));
            assert_eq!(
                graph.patch_storage(output, rect, extent).unwrap(),
                Some(expected)
            );
        }
    }
    let both = [
        (rgb, Demand::Region([3, 3, 10, 11])),
        (detail, Demand::Region([23, 17, 44, 36])),
    ];
    assert_eq!(
        graph.demands(&both, extent).unwrap()[input],
        Demand::Region([3, 3, 46, 38])
    );
}

#[test]
fn outputs_keep_their_declared_extents() {
    // Quattro's blue plane has twice the colour grid's width and height, and
    // what reads it keeps that extent.
    let mut quattro = Graph::default();
    let cells = quattro
        .add(
            crate::graph::boundary::SourcePhaseCells { extent: [6, 4] }.into(),
            &[],
        )
        .unwrap();
    let params = phase_extraction::Params::new(6, 4).unwrap();
    let pair = quattro
        .connect(params, "", |p| Ok([p.input.from(cells)]))
        .unwrap();
    let rgb = pair.id(&pair.ports.rgb).unwrap().index();
    let blue = pair.id(&pair.ports.blue).unwrap().index();
    let alias = quattro
        .add(
            crate::graph::boundary::ImageAlias {
                dehaze_basis: None,
                data: DataType::SensorBlue,
                output: "blue.alias",
            }
            .into(),
            &[blue],
        )
        .unwrap();
    let extents = quattro.extents([6, 4]);
    assert_eq!(
        [extents[rgb], extents[blue], extents[alias]],
        [[6, 4], [12, 8], [12, 8]]
    );

    // A regional noise estimate projects its other outputs onto its region.
    let (mut graph, _, rows) = graph();
    let p = parameters().for_region([140, 110, 160, 130]).unwrap();
    let tiles = graph
        .add(Operation::NoiseBase(NoiseBase(p)), &[rows])
        .unwrap();
    let layers = graph
        .add(
            Operation::StitchLayers(Stitch::new(p, FilteredTiles, "noise.layers")),
            &[tiles],
        )
        .unwrap();
    assert_eq!(graph.extents([512, 384])[tiles], p.atlas_extent());
    assert_eq!(graph.extents([512, 384])[layers], p.output_extent());
}

#[test]
fn a_narrowed_histogram_keeps_both_inputs_in_its_place() {
    use crate::{color_space::ColorSpace, nodes::monochrome};
    let prepared = std::sync::Arc::new(monochrome::tests::prepared(64, 48));
    for guide_kept_first in [false, true] {
        let mut graph = Graph::default();
        let input = |graph: &mut Graph| {
            graph
                .add(
                    crate::graph::boundary::RenderedInput {
                        data: DataType::Monochrome,
                    }
                    .into(),
                    &[],
                )
                .unwrap()
        };
        let (column, guide) = (input(&mut graph), input(&mut graph));
        let filtered = graph
            .add(
                Operation::Monochrome(crate::nodes::monochrome::Pass {
                    stage: monochrome::Stage::Histogram(None),
                    prepared: prepared.clone(),
                    space: ColorSpace::Srgb,
                }),
                &[column, guide],
            )
            .unwrap();
        if guide_kept_first {
            graph.retain_for_session(guide);
        }
        graph.retain_for_session(filtered);
        graph
            .resolve_regions(
                &[(filtered, Demand::Region([10, 12, 30, 20]))],
                [64, 48],
                |_, _| false,
            )
            .unwrap();
        assert_eq!(
            graph.nodes[graph.outputs[filtered].producer]
                .operation
                .stored(),
            Some([10, 12, 30, 20])
        );
        // The inputs take the histogram's place, in slot order.
        assert_eq!(graph.session_outputs, [column, guide]);
    }
}
