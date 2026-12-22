//! Checks graph port types and selective output dependencies.

use super::*;
use crate::color_space::ColorSpace;
use crate::nodes::sensor::calibration::{Calibration, ColorParams, EncodeParams};
use crate::{
    graph::contract::{EdgeTiles, FilteredTiles},
    nodes::color::reconstruction::{Column, NoiseBase, Ratio, Stitch},
};

#[test]
fn retained_graph_accounts_spare_capacity_and_cached_node_containers() {
    let mut graph = Graph::default();
    let source = graph
        .add_scoped(crate::graph::boundary::Source.into(), &[], "camera")
        .unwrap();
    graph.retain_for_session(source);
    graph.retain_as_sensor_data(source);
    graph.nodes.reserve(11);
    graph.outputs.reserve(13);
    graph.session_outputs.reserve(17);
    graph.sensor_data_outputs.reserve(19);
    graph.nodes[0].inputs.reserve(23);
    graph.nodes[0].outputs.reserve(29);
    graph.outputs[0].cache_scope.reserve(31);

    // Even a fully cached root retains its complete authored graph.
    assert_eq!(graph.required_until(&[source], &[true]).unwrap(), [true]);
    let expected = graph.nodes.capacity() * std::mem::size_of::<Node>()
        + graph.outputs.capacity() * std::mem::size_of::<Output>()
        + (graph.session_outputs.capacity()
            + graph.sensor_data_outputs.capacity()
            + graph.nodes[0].inputs.capacity()
            + graph.nodes[0].outputs.capacity())
            * std::mem::size_of::<usize>()
        + graph.outputs[0].cache_scope.capacity();
    let mut retained = crate::recipe::RetainedBytes::default();
    assert_eq!(graph.account(&mut retained), Some(()));
    assert_eq!(retained.bytes(), expected);
}

#[test]
fn graph_parameters_share_retained_identity_with_preparation_and_keys() {
    use crate::{
        nodes::sensor::{camera_repair, highlight},
        recipe::{RetainedBytes, Shared},
    };
    use std::sync::Arc;

    let repair = Arc::new(camera_repair::Prepared::default());
    let flags: Shared<u32> = vec![1, 2, 3, 4].into();
    let highlights = Arc::new(highlight::Prepared {
        flags: Some(flags.clone()),
        ..Default::default()
    });
    let curve: Shared<f32> = vec![0., 0.5, 1.].into();
    let mut retained = RetainedBytes::default();
    retained.account_owner(&repair, crate::recipe::NodeParameters::visit);
    flags.account(&mut retained);
    curve.key().account(&mut retained);
    let before = retained.bytes();

    assert_eq!(Operation::Repair(repair).account(&mut retained), Some(()));
    for operation in [
        Operation::Highlights(highlights.clone()),
        Operation::HighlightDensity(highlight::Density(highlights)),
    ] {
        assert_eq!(operation.account(&mut retained), Some(()));
    }
    assert_eq!(
        Operation::Tone(crate::nodes::finish::tone::Tone {
            curve,
            exposure: 0.,
            space: ColorSpace::Srgb
        })
        .account(&mut retained),
        Some(())
    );
    assert_eq!(
        retained.bytes(),
        before + std::mem::size_of::<highlight::Prepared>()
    );
}

#[test]
fn cached_blue_pattern_has_complete_graph_accounting() {
    let mut graph = Graph::default();
    let source = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::CorrectedSensorBlue,
            }
            .into(),
            &[],
        )
        .unwrap();
    let blue = crate::nodes::sensor::blue_pattern::Prepared::new([16, 16], 0.5, 100.).unwrap();
    let output = graph.add(Operation::BluePattern(blue), &[source]).unwrap();
    assert_eq!(
        graph.required_until(&[output], &[false, true]).unwrap(),
        [false, true]
    );
    assert_eq!(
        graph.account(&mut crate::recipe::RetainedBytes::default()),
        Some(())
    );
}

#[test]
fn merrill_parameters_count_shared_table_lengths_and_uniforms() {
    use crate::nodes::{
        color::{color_dq, pattern},
        finish::advanced_color,
        sensor::{color_field, despeckle},
    };
    use bytemuck::Zeroable;

    // Shared tables count their values, whatever capacity built them.
    let grid_values: crate::recipe::Shared<f32> = vec![1.; 17].into();
    let mut tables = Vec::with_capacity(23);
    tables.push(2.);
    let mut repairs = Vec::with_capacity(31);
    repairs.push(3);
    let mut geometry: crate::noise::Parameters = Zeroable::zeroed();
    geometry.tile = [1, 1, 0, 0];
    geometry.window = [0, 0, 1, 1];
    let prepared = pattern::Prepared::new(geometry, 0, [0.; 4]).unwrap();
    let lookup = color_dq::prepare(ColorSpace::Srgb, [8.; 3], 1.).unwrap();
    let expected = (grid_values.len() + tables.len()) * std::mem::size_of::<f32>()
        + (repairs.len() + 512) * std::mem::size_of::<u32>()
        + 512 * 3 * std::mem::size_of::<i32>()
        + std::mem::size_of::<advanced_color::Prepared>();
    let operations = [
        Operation::Calibrate(Calibration {
            params: Zeroable::zeroed(),
            grid_values,
        }),
        Operation::Despeckle(despeckle::Prepared {
            params: Zeroable::zeroed(),
            tables: tables.into(),
        }),
        Operation::ColorField(color_field::Prepared {
            params: Zeroable::zeroed(),
            repairs: repairs.into(),
            grid: None,
        }),
        Operation::Pattern(prepared),
        Operation::ColorDq(lookup),
        Operation::AdvancedColor(std::sync::Arc::new(advanced_color::Prepared::new(
            Default::default(),
            ColorSpace::Srgb,
            1.,
            1.,
            0.,
            false,
            None,
        ))),
    ];
    let mut retained = crate::recipe::RetainedBytes::default();
    for operation in operations {
        assert_eq!(operation.account(&mut retained), Some(()));
    }
    assert_eq!(retained.bytes(), expected);
}

#[test]
fn rejected_node_reports_its_inputs_without_mutating_the_graph() {
    let mut graph = Graph::default();
    let error = graph
        .add(crate::graph::boundary::Source.into(), &[99])
        .unwrap_err();
    assert_eq!(error.to_string(), "wrong number of node inputs");
    assert!(graph.nodes.is_empty() && graph.outputs.is_empty());
    let report = &error
        .downcast_ref::<crate::support::ReportedError>()
        .unwrap()
        .report;
    assert_eq!(
        report.operation.phase.as_deref(),
        Some("validate-node-inputs")
    );
    let details = report.operation.settings.as_ref().unwrap();
    assert_eq!(details["inputs"], serde_json::json!([99]));
    assert_eq!(details["input_types"], serde_json::json!([null]));
    assert!(!report.backtrace.is_empty());
    assert_eq!(
        graph
            .add(crate::graph::boundary::Source.into(), &[])
            .unwrap(),
        0
    );
}

#[test]
fn demand_tracks_ports_without_requiring_siblings_or_unrelated_nodes() {
    let mut graph = Graph::default();
    let source = graph
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    let black = graph
        .add(
            Operation::Black(crate::nodes::sensor::calibration::CalibrationParams {
                source: [1, 1, 1, 0],
                dark: [0, 0, 1, 1],
                gains: [1.; 4],
                shading: [0.; 4],
                shading_geometry: [0., 0., 1., 0.],
                grids: [[0, 1, 1, 0]; 3],
            }),
            &[source],
        )
        .unwrap();
    let histogram = graph.named_output(black, "black.histogram").unwrap();
    let extents = graph.extents([4928, 3264]);
    assert_eq!(extents[black], [1, 3]);
    assert_eq!(extents[histogram], [4096, 3]);
    let unrelated = graph
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    let required = graph.required(&[histogram]).unwrap();
    assert!(required[source]);
    assert!(required[histogram]);
    assert!(!required[black]);
    assert!(!required[unrelated]);
    let required = graph.required(&[black, histogram]).unwrap();
    assert!(required[black] && required[histogram]);
    assert!(graph.required(&[999]).is_err());
}

#[test]
fn reference_outputs_have_stage_local_dependencies_and_typed_atlases() {
    let mut graph = Graph::default();
    let mut params = <crate::noise::Parameters as bytemuck::Zeroable>::zeroed();
    params.source = [512, 384, 4, 4];
    params.tile = [144, 112, 8, 11];
    params.reduction[0] = 1.;
    let params = params.full_frame();
    let raw = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::CalibratedLayers,
            }
            .into(),
            &[],
        )
        .unwrap();
    let noise = graph
        .connect(NoiseBase(params), "", |ports| Ok([ports.input.from(raw)]))
        .unwrap();
    let base = noise.id(&noise.ports.tiles).unwrap();
    let seed = noise.id(&noise.ports.seed).unwrap();
    let column = graph
        .connect(
            Column {
                params,
                enabled: true,
            },
            "",
            |ports| Ok([ports.input.from(raw)]),
        )
        .unwrap();
    let conditioned = column.id(&column.ports.tiles).unwrap();
    let layers = column.id(&column.ports.layers).unwrap().index();
    let raw_ratio = graph
        .connect(Ratio(params), "", |ports| {
            Ok([ports.conditioned.bind(conditioned), ports.base.bind(base)])
        })
        .unwrap();
    let ratio = raw_ratio.id(&raw_ratio.ports.tiles).unwrap();
    let raw_output = raw_ratio.id(&raw_ratio.ports.ratio).unwrap().index();
    let conditioned = conditioned.index();
    let base = base.index();
    let extents = graph.extents([512, 384]);
    assert_eq!(extents[conditioned], [144, 112 * 16]);
    assert_eq!(extents[ratio.index()], extents[conditioned]);
    assert_eq!(extents[layers], [512, 384]);
    assert_eq!(extents[raw_output], extents[layers]);
    assert!(graph.output_id(base, contract::ConditionedTiles).is_err());
    let pattern = graph
        .connect(
            crate::nodes::color::pattern::Prepared::new(params, 4, [0.025, 0.025, 0., 0.]).unwrap(),
            "",
            |ports| Ok([ports.original.bind(ratio), ports.seed.bind(seed)]),
        )
        .unwrap();
    let pattern = pattern.id(&pattern.ports.tiles).unwrap().index();
    let ratio = ratio.index();
    let seed = seed.index();
    assert_eq!(graph.extents([512, 384])[pattern], extents[ratio]);
    let detail = graph
        .add(
            Operation::Texture(crate::nodes::color::texture::Restore {
                params,
                prepared: crate::nodes::color::texture::Prepared::new(
                    Default::default(),
                    1.,
                    Default::default(),
                )
                .unwrap(),
            }),
            &[conditioned, base, pattern],
        )
        .unwrap();
    let layers = graph
        .add(
            Operation::StitchLayers(Stitch::new(params, FilteredTiles, "reconstruction.layers")),
            &[detail],
        )
        .unwrap();
    let restored = graph
        .add(
            Operation::Color(crate::nodes::color::matrix::Prepared {
                params: ColorParams {
                    source: [0; 4],
                    matrix: [[0.; 4]; 3],
                },
                rectangle: None,
                space: ColorSpace::Srgb,
            }),
            &[layers],
        )
        .unwrap();
    let signal = graph
        .add(
            Operation::SharpSignal(crate::nodes::finish::sharpen::SharpSignal {
                space: ColorSpace::Srgb,
                scale: 1.,
            }),
            &[restored],
        )
        .unwrap();
    let required = graph.required(&[signal]).unwrap();
    assert!(required[raw] && required[base] && required[layers] && required[pattern]);
    assert!(required[detail] && required[restored]);
    assert_eq!(graph.outputs[signal].data, DataType::SignedDetail);
    let mask = graph.named_output(pattern, "pattern.mask").unwrap();
    let masks = graph.required(&[mask]).unwrap();
    assert!(masks[ratio] && masks[seed]);
    assert!(!masks[pattern] && !masks[detail]);
    let raw_ratio = graph.required(&[raw_output]).unwrap();
    assert!(raw_ratio[base] && raw_ratio[conditioned]);
    assert!(!raw_ratio[pattern] && !raw_ratio[seed] && !raw_ratio[detail]);
    let packed = graph.named_output(base, "noise.edge-tiles").unwrap();
    let edges = graph
        .add(
            Operation::StitchEdges(Stitch::new(params, EdgeTiles, "noise.edges")),
            &[packed],
        )
        .unwrap();
    assert!(graph.required(&[edges]).unwrap()[packed]);
    assert!(graph.outputs[packed]
        .data
        .image_description([10, 10])
        .is_none());
    let required = graph.required(&[edges]).unwrap();
    assert!(required[raw]);
    assert!(!required[base] && !required[detail] && !required[layers]);
    let tone = Operation::Tone(crate::nodes::finish::tone::Tone {
        curve: vec![0., 1.].into(),
        exposure: 1.,
        space: ColorSpace::Srgb,
    });
    assert!(graph.add(tone, &[layers]).is_err()); // stitched layers are not yet RGB
}

#[test]
fn rejects_wrong_space_and_forward_dependencies() {
    let mut graph = Graph::default();
    let source = graph
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    let encode = || {
        Operation::Encode(crate::nodes::finish::resize::Encode {
            params: EncodeParams {
                mapping: [[0.; 4]; 2],
                source: [1, 1, 0, 0],
                crop: [0, 0, 1, 1],
                output: [1, 1, 0, 0],
            },
            space: ColorSpace::Srgb,
            destination: crate::render::TiffColorSpace::Srgb,
        })
    };
    assert!(graph.add(encode(), &[source]).is_err());
    assert!(graph.add(encode(), &[10]).is_err());
    let black = crate::nodes::sensor::calibration::CalibrationParams {
        source: [1, 1, 1, 0],
        dark: [0, 0, 1, 1],
        gains: [1.; 4],
        shading: [0.; 4],
        shading_geometry: [0., 0., 1., 0.],
        grids: [[0, 1, 1, 0]; 3],
    };
    let black_id = graph.add(Operation::Black(black), &[source]).unwrap();
    let calibrated = graph
        .add(
            Operation::Calibrate(Calibration {
                params: black,
                grid_values: vec![1.; 3].into(),
            }),
            &[source, black_id],
        )
        .unwrap();
    let linear = graph
        .add(
            Operation::Color(crate::nodes::color::matrix::Prepared {
                params: ColorParams {
                    source: [1, 1, 0, 0],
                    matrix: [[0.; 4]; 3],
                },
                rectangle: None,
                space: ColorSpace::Srgb,
            }),
            &[calibrated],
        )
        .unwrap();
    assert!(graph
        .add(
            Operation::Repair(std::sync::Arc::new(
                crate::nodes::sensor::camera_repair::Prepared::default()
            )),
            &[linear, source]
        )
        .is_err());
    let color_dq = |space| {
        Operation::ColorDq(crate::nodes::color::color_dq::prepare(space, [8.; 3], 1.).unwrap())
    };
    assert!(graph
        .add(color_dq(ColorSpace::Srgb), &[calibrated])
        .is_err());
    assert!(graph
        .add(color_dq(ColorSpace::AdobeRgb), &[linear])
        .is_err());
    assert!(graph.add(color_dq(ColorSpace::Srgb), &[linear]).is_ok());
    let toned = graph
        .add(
            Operation::Tone(crate::nodes::finish::tone::Tone {
                curve: vec![0., 1.].into(),
                exposure: 1.,
                space: ColorSpace::Srgb,
            }),
            &[linear],
        )
        .unwrap();
    assert!(graph.add(color_dq(ColorSpace::Srgb), &[toned]).is_err());
    let sharp = graph
        .add(
            Operation::SharpSignal(crate::nodes::finish::sharpen::SharpSignal {
                space: ColorSpace::Srgb,
                scale: 1.,
            }),
            &[linear],
        )
        .unwrap();
    assert!(graph
        .add(
            Operation::Sharpen(crate::nodes::finish::sharpen::Color {
                amount: 1.,
                space: ColorSpace::AdobeRgb
            }),
            &[toned, toned]
        )
        .is_err());
    assert!(graph
        .add(
            Operation::Sharpen(crate::nodes::finish::sharpen::Color {
                amount: 1.,
                space: ColorSpace::Srgb
            }),
            &[toned]
        )
        .is_err());
    assert!(graph
        .add(
            Operation::Sharpen(crate::nodes::finish::sharpen::Color {
                amount: 1.,
                space: ColorSpace::Srgb
            }),
            &[linear, sharp]
        )
        .is_ok());
}

#[test]
fn named_outputs_are_producer_local_and_keep_port_types() {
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
    let root = || {
        Operation::RootDetail(
            crate::nodes::finish::root_detail::Prepared::new([1, 1], [0, 0, 1, 1], 0.5, 1000, 1.)
                .unwrap(),
        )
    };
    let first = graph.add(root(), &[input]).unwrap();
    let second = graph.add(root(), &[input]).unwrap();
    let detail = graph.named_output(second, "detail.signal").unwrap();
    assert_eq!(
        graph.outputs[detail].producer,
        graph.outputs[second].producer
    );
    assert_ne!(detail, graph.named_output(first, "detail.signal").unwrap());
    assert_eq!(graph.named_output(detail, "root.rgb").unwrap(), second);
    assert_eq!(graph.outputs[detail].data, DataType::SignedDetail);
    assert!(graph.add(root(), &[detail]).is_err());
    assert!(graph.named_output(input, "detail.signal").is_err());
    assert!(graph.named_output(second, "missing").is_err());
    assert!(graph.named_output(usize::MAX, "detail.signal").is_err());
}

#[test]
fn code_scale_requires_finalization_once_before_root_detail() {
    use crate::nodes::{color::code_gain, sensor::fixed_point};
    let mut graph = Graph::default();
    let layers = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::CalibratedLayers,
            }
            .into(),
            &[],
        )
        .unwrap();
    let color = |output_scale| {
        Operation::FixedPointColor(std::sync::Arc::new(fixed_point::Transform {
            output_scale,
            params: fixed_point::TransformParams {
                source: [1, 1, 2, 14],
                matrix: [[0; 4]; 3],
                bounds: [-500, 24000, 0, 0],
            },
            tables: vec![0; 6].into(),
        }))
    };
    let normalized = graph
        .add(color(fixed_point::CodeScale::Normalized), &[layers])
        .unwrap();
    let ready = graph
        .add(color(fixed_point::CodeScale::Ready), &[layers])
        .unwrap();
    assert_eq!(graph.outputs[normalized].data, DataType::NormalizedCodeRgb);
    assert_eq!(graph.outputs[ready].data, DataType::LinearCodeRgb);
    let gain = || code_gain::Prepared::new([1, 1], 1.675).unwrap();
    let root = || {
        crate::nodes::finish::root_detail::Prepared::new([1, 1], [0, 0, 1, 1], 0.5, 1000, 1.)
            .unwrap()
    };
    assert!(graph.add(root().into(), &[normalized]).is_err());
    assert!(graph.add(gain().into(), &[ready]).is_err());
    let log = || crate::nodes::color::log_reconstruction::Prepared::new([4, 4], [1.; 10]).unwrap();
    assert!(graph.add(log().into(), &[ready, layers]).is_err());
    let node = graph
        .connect(log(), "", |p| {
            Ok([p.original.from(normalized), p.filtered.from(layers)])
        })
        .unwrap();
    let reconstructed = node.id(&node.ports.output).unwrap();
    assert!(graph
        .connect(root(), "", |p| Ok([p.input.bind(reconstructed)]))
        .is_ok());
    assert!(graph.add(root().into(), &[ready]).is_ok());

    let node = graph
        .connect(gain(), "", |p| Ok([p.input.from(normalized)]))
        .unwrap();
    let finalized = node.id(&node.ports.output).unwrap();
    assert!(graph.add(gain().into(), &[finalized.index()]).is_err());
    for scope in ["first", "second"] {
        let node = graph
            .connect(root(), scope, |p| Ok([p.input.bind(finalized)]))
            .unwrap();
        let detail = node.id(&node.ports.detail).unwrap();
        assert_eq!(graph.dependencies(detail.index()), [finalized.index()]);
    }
    assert_eq!(
        DataType::from(crate::image::Space::NormalizedCodeRgb),
        DataType::NormalizedCodeRgb
    );
    assert!(
        color(fixed_point::CodeScale::Normalized).key("color.codes")
            != color(fixed_point::CodeScale::Ready).key("color.codes")
    );
}

#[test]
fn image_signals_round_trip_with_their_canonical_layout_and_extent() {
    use crate::image::{Layout, Space};
    let extent = [17, 9];
    for (space, layout) in [
        (Space::SensorRgb, Layout::Rgb32Float),
        (Space::SensorBlue, Layout::Scalar32Float),
        (Space::CorrectedSensorRgb, Layout::Rgb32Float),
        (Space::CorrectedSensorBlue, Layout::Scalar32Float),
        (Space::SensorLayers, Layout::Rgb32Float),
        (Space::ScalarField, Layout::Scalar32Float),
        (Space::SensorMask, Layout::Scalar32Float),
        (Space::Monochrome, Layout::Scalar32Float),
        (Space::LuminanceRatio, Layout::Scalar32Float),
        (Space::SignedDetail, Layout::Scalar32Float),
        (Space::CalibratedLayers, Layout::Rgb32Float),
        (Space::NormalizedCodeRgb, Layout::Rgb32Float),
        (Space::LinearCodeRgb, Layout::Rgb32Float),
        (Space::SignedCodeRgb, Layout::Rgb32Float),
        (Space::UnsignedCodeRgb, Layout::Rgb32Float),
        (Space::LinearRgb(ColorSpace::Srgb), Layout::Rgb32Float),
        (
            Space::ToneMappedRgb(ColorSpace::ProPhotoRgb),
            Layout::Rgb32Float,
        ),
        (
            Space::EncodedRgb16(crate::render::TiffColorSpace::AdobeRgb),
            Layout::PackedRgb16,
        ),
    ] {
        let description = DataType::from(space).image_description(extent).unwrap();
        assert_eq!(description.space, space);
        assert_eq!(description.layout, layout);
        assert_eq!(description.extent, extent);
    }
    for data in [
        DataType::PhaseCells,
        DataType::BlackLevels,
        DataType::Histogram,
        DataType::RowTable,
        DataType::FilteredTiles,
        DataType::ConditionedTiles,
        DataType::PatternSeedTiles,
        DataType::EdgeTiles,
        DataType::RatioTiles,
    ] {
        assert!(data.image_description(extent).is_none(), "{data:?}");
    }
}

#[test]
fn code_responses_share_the_table_and_preserve_their_input_contracts_and_keys() {
    use crate::{
        nodes::finish::code_response::{LinearResponse, Prepared, UnsignedResponse},
        recipe::{RetainedBytes, Shared},
    };
    use std::sync::Arc;

    let tables: Shared<f32> = vec![0.; 3 * 65536].into();
    let prepared = Arc::new(Prepared::new(tables.clone()).unwrap());
    let space = ColorSpace::AdobeRgb;
    let direct: Operation = UnsignedResponse::new(prepared.clone(), space).into();
    let linear: Operation = LinearResponse::new(prepared, space).into();
    assert_eq!(direct.ports().inputs, [DataType::UnsignedCodeRgb]);
    assert_eq!(linear.ports().inputs, [DataType::LinearRgb(space)]);
    assert_eq!(direct.key("tone.rgb"), tables.key().with(&(space as u32)));
    assert_eq!(linear.key("tone.rgb"), tables.key());

    let mut retained = RetainedBytes::default();
    for operation in [direct, linear] {
        let ports = operation.ports();
        let [output] = ports.outputs.as_slice() else {
            panic!()
        };
        assert_eq!(output.name, "tone.rgb");
        assert_eq!(output.data, DataType::ToneMappedRgb(space));
        assert_eq!(output.geometry.resolve([5, 3]), [5, 3]);
        operation.account(&mut retained).unwrap();
        assert_eq!(
            retained.bytes(),
            size_of::<Prepared>() + std::mem::size_of_val(&tables[..])
        );
    }
}

#[test]
fn linear_code_base_requires_an_explicit_unsigned_code_input() {
    let mut graph = Graph::default();
    let codes = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::UnsignedCodeRgb,
            }
            .into(),
            &[],
        )
        .unwrap();
    let linear = graph
        .add(crate::graph::boundary::LinearCodeBase.into(), &[codes])
        .unwrap();
    assert_eq!(graph.outputs[linear].data, DataType::LinearCodeRgb);
    assert_eq!(graph.required(&[linear]).unwrap(), vec![true, true]);
    let display = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::ToneMappedRgb(ColorSpace::Srgb),
            }
            .into(),
            &[],
        )
        .unwrap();
    assert!(graph
        .add(crate::graph::boundary::LinearCodeBase.into(), &[display])
        .is_err());
}

#[test]
fn companion_branches_share_inputs_but_keep_distinct_edit_identities() {
    use crate::nodes::finish::photographic::tone::Contrast;
    let mut graph = Graph::default();
    let data = DataType::ToneMappedRgb(ColorSpace::Srgb);
    let input = graph
        .add(crate::graph::boundary::RenderedInput { data }.into(), &[])
        .unwrap();
    let main = graph
        .add(Contrast::new(ColorSpace::Srgb, 0.).into(), &[input])
        .unwrap();
    let mut branch = Graph::default();
    let guide_input = branch
        .add(crate::graph::boundary::RenderedInput { data }.into(), &[])
        .unwrap();
    let guide = branch
        .add(Contrast::new(ColorSpace::Srgb, 1.).into(), &[guide_input])
        .unwrap();
    branch.retain_for_session(guide);
    let mapping = graph.append(branch, "guide");
    assert_eq!(mapping[guide_input], input);
    assert_ne!(mapping[guide], main);
    assert_eq!(graph.nodes.len(), 3);
    assert_eq!(graph.outputs[main].cache_name(), "finish.tone");
    assert_eq!(
        graph.outputs[mapping[guide]].cache_name(),
        "guide/finish.tone"
    );
    assert!(graph.session_outputs.contains(&mapping[guide]));
    graph.required(&[main, mapping[guide]]).unwrap();
}

#[test]
fn high_pass_working_scale_invalidates_its_stage_identity() {
    let full = Operation::SharpSignal(crate::nodes::finish::sharpen::SharpSignal {
        space: ColorSpace::Srgb,
        scale: 1.,
    });
    let thumb = Operation::SharpSignal(crate::nodes::finish::sharpen::SharpSignal {
        space: ColorSpace::Srgb,
        scale: 0.125,
    });
    assert_ne!(full.key("detail.signal"), thumb.key("detail.signal"));
}
#[test]
fn appended_camera_views_remain_owned_by_each_output() {
    let view = crate::image::View {
        sampling: None,
        crop: [2, 4, 30, 36],
        rotation: 90,
        extent: [32, 28],
    };
    let mut main = Graph::default();
    let first = main
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    main.set_view(first, view);
    let mut branch = Graph::default();
    let second = branch
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    let mut different = view;
    different.crop[0] += 1;
    branch.set_view(second, different);
    let mapping = main.append(branch, "other-frame");
    assert_ne!(
        mapping[second], first,
        "different output framing must not merge"
    );
    assert_eq!(main.outputs[first].view, Some(view));
    assert_eq!(main.outputs[mapping[second]].view, Some(different));
}

#[test]
fn brightness_guides_are_distinct_from_expanded_scalar_inspections() {
    use crate::{color_space::ColorSpace, nodes::finish::tone_equalizer};
    let mut graph = Graph::default();
    let space = ColorSpace::Srgb;
    let guide = tone_equalizer::Guide::new([25, 3], 8, space).unwrap();
    let rgb = graph
        .add(
            crate::graph::boundary::RenderedInput {
                data: DataType::LinearRgb(space),
            }
            .into(),
            &[],
        )
        .unwrap();
    let compact = graph
        .add(tone_equalizer::ToneMask { guide, space }.into(), &[rgb])
        .unwrap();
    assert_eq!(graph.outputs[compact].data, DataType::BrightnessGuide);
    let inspection = graph
        .add(
            Operation::ExpandBrightnessGuide(tone_equalizer::Expand {
                guide,
                output: "test.mask",
            }),
            &[compact],
        )
        .unwrap();
    assert_eq!(graph.outputs[inspection].data, DataType::ScalarField);
    assert!(graph
        .add(
            Operation::ExpandBrightnessGuide(tone_equalizer::Expand {
                guide,
                output: "test.invalid"
            }),
            &[inspection]
        )
        .is_err());
}

#[test]
fn each_data_type_plans_its_own_layout() {
    let extent = [17, 3];
    assert_eq!(DataType::SensorRgb.byte_len(extent), Some(17 * 3 * 12));
    assert_eq!(DataType::DefectMap.byte_len(extent), Some(2 * 3 * 4));
    assert_eq!(DataType::HighlightMask.byte_len(extent), Some(5 * 3 * 4));
    assert_eq!(DataType::FilteredTiles.byte_len(extent), Some(17 * 3 * 12));
    for scalar in [
        DataType::EdgeTiles,
        DataType::PatternSeedTiles,
        DataType::RatioTiles,
    ] {
        assert_eq!(scalar.byte_len(extent), Some(17 * 3 * 4));
    }
    assert_eq!(
        DataType::ConditionedTiles.byte_len(extent),
        Some(17 * 3 * 12)
    );
    for data in [
        DataType::FilteredTiles,
        DataType::SensorRgb,
        DataType::PhaseCells,
        DataType::BrightnessGuide,
        DataType::HighlightEvidence,
        DataType::BandEstimates,
    ] {
        assert_eq!(data.byte_len([u32::MAX; 2]), None);
    }
}

#[test]
fn fixed_fits_and_phase_cells_use_their_stored_lengths() {
    for extent in [[2944, 1836], [1472, 918]] {
        assert_eq!(DataType::AdaptiveToneFit.byte_len(extent), Some(60));
        let [width, height] = extent.map(u64::from);
        assert_eq!(
            DataType::PhaseCells.byte_len(extent),
            Some(width * height * 24)
        );
    }
}

#[test]
fn phase_cell_identity_includes_the_declared_grid() {
    let branch = |extent| {
        let mut graph = Graph::default();
        graph
            .add(
                crate::graph::boundary::SourcePhaseCells { extent }.into(),
                &[],
            )
            .unwrap();
        graph
    };
    let mut graph = branch([3, 2]);
    assert_eq!(graph.append(branch([3, 2]), "same"), [0]);
    assert_ne!(graph.append(branch([2, 3]), "transposed"), [0]);
}

mod typed_ports {
    use super::*;
    use crate::nodes::sensor::highlight_restoration::Prepared;
    use crate::render::{Scale, WorkingGrid};

    fn restored() -> Prepared {
        let p = Prepared::new(
            [16, 16],
            [1, 1, 15, 15],
            1.,
            [1.; 3],
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        )
        .unwrap();
        p.with_channel_limits([14000.; 3], 13000., true)
            .unwrap()
            .on_grid(WorkingGrid::new([16, 16], Scale::new(2).unwrap(), 1).unwrap())
            .unwrap()
    }

    #[test]
    fn phase_outputs_follow_their_own_grids() {
        use crate::nodes::sensor::phase_extraction::Params;

        use crate::graph::contract::PreparedNode;
        let cells = Params::new(5, 3).unwrap();
        for (params, blue_grid, blue_bytes) in
            [(cells, [10, 6], 240), (cells.with_triplets(), [5, 3], 60)]
        {
            let ports = params.ports();
            let handles = params.handles();
            for (port, grid, expected) in [
                (&ports.outputs[handles.rgb.slot()], [5, 3], 180),
                (&ports.outputs[handles.blue.slot()], blue_grid, blue_bytes),
            ] {
                let extent = port.geometry.resolve([5, 3]);
                assert_eq!(extent, grid);
                assert_eq!(port.data.byte_len(extent), Some(expected));
            }
        }
    }

    #[test]
    fn optional_input_group_is_checked_before_insertion() {
        let mut g = Graph::default();
        let rgb = g
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CorrectedSensorRgb,
                }
                .into(),
                &[],
            )
            .unwrap();
        let ctrl = g
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::HighlightEvidence,
                }
                .into(),
                &[],
            )
            .unwrap();
        let raw = g
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CorrectedSensorRgb,
                }
                .into(),
                &[],
            )
            .unwrap();
        assert!(g
            .connect(restored(), "", |p| Ok([p.input.from(rgb)]))
            .is_err());
        assert!(g
            .connect(restored(), "", |p| Ok([
                p.input.from(rgb),
                p.clipping.as_ref().unwrap().unfiltered.from(raw)
            ]))
            .is_err());
        use crate::graph::contract::{ordered_inputs, PreparedNode};
        let source = restored().handles().input;
        assert!(ordered_inputs([source.from(rgb), source.from(raw)]).is_err());
        assert_eq!(g.nodes.len(), 3);
        let node = g
            .connect(restored(), "test", |p| {
                let c = p.clipping.as_ref().unwrap();
                Ok([
                    c.unfiltered.from(raw),
                    p.input.from(rgb),
                    c.controls.from(ctrl),
                ])
            })
            .unwrap();
        let main = node.id(&node.ports.rgb).unwrap().index();
        let mask = node.id(&node.ports.mask).unwrap().index();
        let flags = node.id(node.ports.flags.as_ref().unwrap()).unwrap().index();
        for id in [main, mask, flags] {
            let mut dependencies = g.dependencies(id).to_vec();
            dependencies.sort_unstable();
            assert_eq!(dependencies, [rgb, ctrl, raw]);
            let d = g.demands(&[(id, Demand::Whole)], [8, 8]).unwrap();
            assert_eq!([d[rgb], d[ctrl], d[raw]], [Demand::Whole; 3]);
            if id != main {
                assert_eq!(d[main], Demand::Unused);
            }
        }
    }

    #[test]
    fn signal_margin_applies_only_to_the_input() {
        use crate::nodes::finish::sharpen::SharpSignal;
        let mut g = Graph::default();
        let rgb = g
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::LinearRgb(ColorSpace::Srgb),
                }
                .into(),
                &[],
            )
            .unwrap();
        for (scale, expected) in [(1., [38, 38, 50, 50]), (0.5, [39, 39, 49, 49])] {
            let node = g
                .connect(
                    SharpSignal {
                        space: ColorSpace::Srgb,
                        scale,
                    },
                    "",
                    |p| Ok([p.input.from(rgb)]),
                )
                .unwrap();
            let signal = node.id(&node.ports.output).unwrap().index();
            let request = Demand::Region([40, 40, 48, 48]);
            let d = g.demands(&[(signal, request)], [128, 128]).unwrap();
            assert_eq!(d[rgb], Demand::Region(expected));
            assert_eq!(d[signal], request);
        }
    }
}

#[test]
fn empty_general_repair_keeps_validation_for_a_transposed_map() {
    use crate::nodes::sensor::ordered_blue_repair::{Directional, General};
    let extent = [32, 48];
    for grid in [extent, [48, 32]] {
        let mut graph = Graph::default();
        let blue = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CorrectedSensorBlue,
                }
                .into(),
                &[],
            )
            .unwrap();
        let direction = Directional::new(grid, vec![], 0, 1.).unwrap();
        let output = graph
            .add(Operation::DirectionalBlueRepair(direction.into()), &[blue])
            .unwrap();
        let map = graph.named_output(output, "luma-repair.defects").unwrap();
        let general = General::new(extent, vec![], 0, 1.).unwrap();
        let mut result = graph
            .add(Operation::GeneralBlueRepair(general.into()), &[blue, map])
            .unwrap();
        graph.resolve_identities(extent, [&mut result].into_iter());
        assert_eq!(result == blue, grid == extent);
    }
}

#[test]
fn empty_repairs_only_forward_the_prepared_grid() {
    use crate::nodes::sensor::{
        luma_cluster::Prepared,
        signed_repair::{Defects, Despeckle},
    };

    let extent = [64, 48];
    for prepared in [extent, [48, 64], [128, 96]] {
        for (data, repair) in [
            (
                DataType::CorrectedSensorBlue,
                Operation::LumaClusters(Prepared::new(prepared, vec![], 8).unwrap().into()),
            ),
            (
                DataType::CalibratedLayers,
                Operation::SignedRepair(Defects::new(prepared, [0; 2], Vec::new()).unwrap()),
            ),
        ] {
            let mut graph = Graph::default();
            let input = graph
                .add(crate::graph::boundary::RenderedInput { data }.into(), &[])
                .unwrap();
            let mut output = graph.add(repair, &[input]).unwrap();
            graph.resolve_identities(extent, [&mut output].into_iter());
            assert_eq!(output == input, prepared == extent);
            assert_eq!(graph.extents(extent)[output], prepared);
        }
    }
    for prepared in [[2, 5], [5, 2], [3, 3]] {
        let mut graph = Graph::default();
        let input = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CalibratedLayers,
                }
                .into(),
                &[],
            )
            .unwrap();
        let mut output = graph
            .add(
                Operation::SignedDespeckle(Despeckle::new(prepared, true)),
                &[input],
            )
            .unwrap();
        graph.resolve_identities([2, 5], [&mut output].into_iter());
        assert_eq!(output == input, prepared == [2, 5]);
    }
}

#[test]
fn shared_chroma_preparation_only_keeps_stages_with_work() {
    use crate::nodes::sensor::{
        chroma_clusters,
        chroma_repair::{Prepared, Stage},
    };
    use std::sync::Arc;

    let extent = [64, 48];
    let identity = [1., 0., 0., 0., 1., 0., 0., 0., 1.];
    for (bits, kept) in [
        (0, "import.image"),
        (255, "chroma-repair.single"),
        (1, "chroma-repair.rgb"),
    ] {
        let mut graph = Graph::default();
        let mut output = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CorrectedSensorRgb,
                }
                .into(),
                &[],
            )
            .unwrap();
        let prepared = Arc::new(
            Prepared::new(
                extent,
                vec![[6, 6, bits]],
                0,
                [1.; 9],
                identity,
                false,
                false,
            )
            .unwrap(),
        );
        for stage in [Stage::Single, Stage::General] {
            output = graph.add(prepared.stage(stage).into(), &[output]).unwrap();
        }
        output = graph
            .add(
                Operation::ChromaClusters(
                    chroma_clusters::Prepared::new(extent, vec![], 0, 8)
                        .unwrap()
                        .into(),
                ),
                &[output],
            )
            .unwrap();
        graph.resolve_identities(extent, [&mut output].into_iter());
        assert_eq!(graph.outputs[output].name, kept);
        assert_eq!(graph.nodes.len(), if bits == 0 { 1 } else { 2 });
        assert_eq!(graph.extents(extent)[output], extent);
    }
}

#[test]
fn moving_noise_projection_only_changes_the_projected_output_keys() {
    let mut params = <crate::noise::Parameters as bytemuck::Zeroable>::zeroed();
    params.source = [64, 64, 1, 1];
    params.tile = [64, 64, 0, 3];
    params.reduction[0] = 1.;
    params = params.full_frame();
    let whole = params;
    let full = Operation::NoiseBase(NoiseBase(params));
    params.region = [1, 1, 63, 63];
    let region = Operation::NoiseBase(NoiseBase(params));
    let key = |p| {
        Operation::StitchLayers(Stitch::new(p, FilteredTiles, "noise.layers")).key("noise.layers")
    };
    assert_ne!(key(whole), key(params));
    let key =
        |p| Operation::StitchEdges(Stitch::new(p, EdgeTiles, "noise.edges")).key("noise.edges");
    assert_ne!(key(whole), key(params));
    let column = |params| {
        Operation::Column(Column {
            params,
            enabled: true,
        })
    };
    let ratio = |p| Operation::Ratio(Ratio(p));
    assert_eq!(
        column(whole).key("column.tiles"),
        column(params).key("column.tiles")
    );
    assert_ne!(
        column(whole).key("column.layers"),
        column(params).key("column.layers")
    );
    assert_eq!(
        ratio(whole).key("detail.raw-ratio-tiles"),
        ratio(params).key("detail.raw-ratio-tiles")
    );
    assert_ne!(
        ratio(whole).key("detail.raw-ratio"),
        ratio(params).key("detail.raw-ratio")
    );
    assert_eq!(full.key("noise.edge-tiles"), region.key("noise.edge-tiles"));
    for output in ["noise.tiles", "noise.pattern-seed-tiles"] {
        assert_eq!(full.key(output), region.key(output));
    }
}

#[test]
fn nonempty_luma_repair_charges_each_owner_once_and_shares_tables_with_keys() {
    use crate::{
        nodes::sensor::luma_cluster::{Cluster, Prepared},
        recipe::RetainedBytes,
    };
    let make = || {
        let cluster = Cluster {
            origin: [16, 16],
            extent: [1, 1],
            margin: 5,
            points: vec![[0, 0]],
        };
        std::sync::Arc::new(Prepared::new([64, 64], vec![cluster], 8).unwrap())
    };
    let prepared = make();
    let first = Operation::LumaClusters(prepared.clone());
    let second = Operation::LumaClusters(make());
    let mut retained = RetainedBytes::default();
    first.account(&mut retained).unwrap();
    let bytes = retained.bytes();
    // One job, one batch, one point and the donor positions outside the central 3 × 3.
    let candidates = 9 * 9 - 3 * 3;
    let table_words = 4 + 2 + 4 + candidates;
    assert_eq!(
        bytes,
        size_of::<Prepared>() + table_words * size_of::<u32>()
    );
    Operation::LumaClusters(prepared)
        .account(&mut retained)
        .unwrap();
    assert_eq!(retained.bytes(), bytes);
    second.account(&mut retained).unwrap();
    assert_eq!(retained.bytes(), 2 * bytes);

    let key = first.key("luma-clusters.blue");
    assert_eq!(key, second.key("luma-clusters.blue"));
    let mut combined = RetainedBytes::default();
    key.account(&mut combined);
    let before = combined.bytes();
    first.account(&mut combined).unwrap();
    assert_eq!(combined.bytes() - before, size_of::<Prepared>());
}

#[test]
fn signed_response_profiles_share_tables_and_keep_distinct_ports() {
    use crate::{
        nodes::finish::signed_response::{self, Prepared},
        recipe::RetainedBytes,
    };
    let shared = std::sync::Arc::new(
        signed_response::prepare(
            Default::default(),
            [1.; 3],
            Default::default(),
            crate::color_space::TransferFunction::Power(461. / 256.),
        )
        .unwrap(),
    );
    let fused = Operation::from(signed_response::Photographic::new(shared.clone(), 0.).unwrap());
    let split = Operation::from(shared.clone());
    assert_ne!(fused.key("tone.rgb"), split.key("tone.rgb"));
    let mut retained = RetainedBytes::default();
    retained.account_owner(&shared, Prepared::account);
    let bytes = size_of::<Prepared>() + 6 * 65536 * size_of::<i32>();
    assert_eq!(retained.bytes(), bytes);
    assert_eq!(
        fused.ports().inputs,
        [DataType::SignedCodeRgb, DataType::SignedDetail]
    );
    assert_eq!(
        split.ports().inputs,
        [DataType::LinearRgb(ColorSpace::ProPhotoRgb)]
    );
    for operation in [fused, split] {
        let ports = operation.ports();
        let [port] = ports.outputs.as_slice() else {
            panic!()
        };
        assert_eq!(port.name, "tone.rgb");
        assert_eq!(port.data, DataType::ToneMappedRgb(ColorSpace::ProPhotoRgb));
        assert_eq!(port.data.byte_len(port.geometry.resolve([5, 3])), Some(180));
        operation.account(&mut retained).unwrap();
        assert_eq!(retained.bytes(), bytes);
        let key = operation.key("tone.rgb");
        let mut keyed = RetainedBytes::default();
        key.account(&mut keyed);
        let before = keyed.bytes();
        operation.account(&mut keyed).unwrap();
        assert_eq!(keyed.bytes() - before, size_of::<Prepared>());
    }
}

#[test]
fn split_response_follows_upstream_detail_and_fused_response_follows_its_own_strength() {
    use crate::{
        interactive::{Cache, Execution},
        nodes::finish::{root_detail, signed_response},
    };
    let mut cache = Cache::default();
    let mut versions = |upstream, detail, exposure| {
        let mut g = Graph::default();
        let id = g
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::LinearCodeRgb,
                }
                .into(),
                &[],
            )
            .unwrap();
        let root = root_detail::Prepared::new([5, 3], [0, 0, 5, 3], 0.5, 200, 1.).unwrap();
        let pair = g.connect(root, "", |p| Ok([p.input.from(id)])).unwrap();
        let rgb = pair.id(&pair.ports.rgb).unwrap();
        let signal = pair.id(&pair.ports.detail).unwrap();
        let linear = signed_response::prepare_linear_detail(upstream).unwrap();
        let linear = g
            .connect(linear, "", |p| Ok([p.rgb.bind(rgb), p.detail.bind(signal)]))
            .unwrap();
        let input = linear.id(&linear.ports.output).unwrap().index();
        let input = g
            .add(
                crate::graph::boundary::LinearCodeRgb {
                    space: ColorSpace::ProPhotoRgb,
                    white: 4096,
                }
                .into(),
                &[input],
            )
            .unwrap();
        let shared = std::sync::Arc::new(
            signed_response::prepare(
                signed_response::Controls {
                    exposure,
                    ..Default::default()
                },
                [1.; 3],
                Default::default(),
                crate::color_space::TransferFunction::Power(461. / 256.),
            )
            .unwrap(),
        );
        let split = g
            .connect(shared.clone(), "", |p| Ok([p.input.from(input)]))
            .unwrap();
        let split = split.id(&split.ports.output).unwrap().index();
        let fused = g
            .connect(
                signed_response::Photographic::new(shared, detail).unwrap(),
                "fused",
                |p| Ok([p.rgb.bind(rgb), p.detail.bind(signal)]),
            )
            .unwrap();
        let fused = fused.id(&fused.ports.output).unwrap().index();
        Execution {
            cache: Some(&mut cache),
            ..Default::default()
        }
        .plan(&g, &[split, fused])
        .unwrap();
        [input, split, fused].map(|id| {
            cache
                .diagnostic_version(&g.outputs[id].cache_name())
                .unwrap()
        })
    };
    let initial = versions(0., 0., 0.);
    assert_eq!(versions(0., 0., 0.), initial);
    let detail = versions(0., 0.5, 0.);
    let upstream = versions(0.5, 0.5, 0.);
    let both = versions(1., 1., 0.);
    let tone = versions(1., 1., 0.3);
    assert_eq!(initial[0], detail[0]);
    assert_eq!(initial[1], detail[1]);
    assert_ne!(initial[2], detail[2]);
    assert_ne!(detail[0], upstream[0]);
    assert_ne!(detail[1], upstream[1]);
    assert_eq!(detail[2], upstream[2]);
    assert_ne!(upstream[0], both[0]);
    assert_ne!(upstream[1], both[1]);
    assert_ne!(upstream[2], both[2]);
    assert_eq!(tone[0], both[0]);
    assert_ne!(tone[1], both[1]);
    assert_ne!(tone[2], both[2]);
}

#[test]
fn phase_gain_graph_and_key_share_the_prepared_map_and_axes() {
    use crate::{
        nodes::sensor::phase_gain,
        recipe::{NodeParameters, RetainedBytes},
    };
    use std::sync::Arc;
    let gain = Arc::new(phase_gain::Prepared::new([12, 8], [4, 4], vec![1.; 16], 2.).unwrap());
    let mut retained = RetainedBytes::default();
    retained.account_owner(&gain, NodeParameters::visit);
    let prepared = retained.bytes();
    let operation = Operation::from(gain);
    operation.account(&mut retained).unwrap();
    assert_eq!(retained.bytes(), prepared);
    let key = operation.key("phase-gain.blue");
    let mut key_only = RetainedBytes::default();
    key.account(&mut key_only);
    key.account(&mut retained);
    // 4 × 4 gains and one pair of indices and weights per half-resolution axis entry.
    let shared = 16 * size_of::<f32>() + (6 + 4) * size_of::<[u32; 4]>();
    assert_eq!(retained.bytes(), prepared + key_only.bytes() - shared);
}

#[test]
fn merrill_input_grids_distinguish_images_from_black_levels_and_transposed_storage() {
    use super::contract::{InputGrid, PreparedNode};
    use crate::nodes::sensor::{
        calibration::CalibrationParams, color_field, despeckle, multiscale, noise_model, row_guard,
        shield_noise,
    };
    use crate::render::{Scale, WorkingGrid};
    use bytemuck::Zeroable;
    use std::sync::Arc;

    fn check(node: &impl PreparedNode, extent: [u32; 2], black: Option<usize>) {
        let slots = node.ports().inputs.len();
        let bind = |transpose: Option<usize>| {
            node.bind(extent, &|_| true, &|i| {
                let planned = if Some(i) == black { [1, 3] } else { extent };
                let stored = if Some(i) == transpose {
                    [planned[1], planned[0]]
                } else {
                    planned
                };
                let bytes = if Some(i) == black {
                    12
                } else {
                    u64::from(extent[0] * extent[1]) * 12
                };
                InputGrid {
                    planned,
                    stored,
                    bytes,
                }
            })
        };
        bind(None).unwrap();
        for slot in 0..slots {
            assert!(
                bind(Some(slot)).is_err(),
                "{} accepted transposed input {slot}",
                node.node_label()
            );
        }
    }
    let extent = [128, 96];
    let area = [2, 2, 122, 90];
    let params = CalibrationParams {
        source: [128, 96, 32, 0],
        ..Zeroable::zeroed()
    };
    let calibration = Arc::new(Calibration {
        params,
        grid_values: vec![1.; 12].into(),
    });
    check(&params, extent, None);
    check(calibration.as_ref(), extent, Some(1));
    let model = noise_model::embedded().unwrap();
    let shield = shield_noise::Prepared::new(
        extent,
        area,
        [2, 90, 122, 94],
        [122, 2, 126, 90],
        [-0.6, 0.9, -0.3],
        false,
        model,
    )
    .unwrap();
    check(&Arc::new(shield), extent, Some(2));
    let rows =
        |working| row_guard::Prepared::new(extent, area, [4.; 9], 100, model, working).unwrap();
    let filter = multiscale::Prepared::new(extent, area, [4.; 9], [1.; 3]).unwrap();
    check(&Arc::new(rows(None)), extent, Some(2));
    check(&Arc::new(filter.clone()), extent, Some(2));
    let grid = WorkingGrid::new(extent, Scale::new(2).unwrap(), 1).unwrap();
    check(
        &Arc::new(rows(Some((grid, calibration.clone())))),
        grid.extent,
        Some(3),
    );
    check(
        &Arc::new(filter.on_grid(grid, calibration)),
        grid.extent,
        None,
    );
    let compact = despeckle::Prepared {
        params: despeckle::Params {
            source: [128, 96, 48, 0],
            area,
            detector: [1, 1, 0, 0],
        },
        tables: Default::default(),
    };
    check(&compact, extent, None);
    let field = color_field::Prepared {
        params: color_field::Params {
            size: [128, 96, 128 * 96, 0],
            ..Zeroable::zeroed()
        },
        repairs: Default::default(),
        grid: None,
    };
    check(&field, extent, Some(2));
}

#[test]
fn mismatched_empty_calibrated_repair_remains_live() {
    use crate::nodes::sensor::{calibrated_defects, defect_set::DefectSet};
    let mut graph = Graph::default();
    let source = graph
        .add(crate::graph::boundary::Source.into(), &[])
        .unwrap();
    let repair = calibrated_defects::Prepared::new(DefectSet::new([16, 8], []).unwrap(), false);
    let mut id = graph.add(repair.into(), &[source]).unwrap();
    graph.resolve_identities([8, 16], std::iter::once(&mut id));
    assert_eq!(graph.nodes.len(), 2);
}

#[test]
fn color_field_shares_repairs_with_the_cache_key() {
    use crate::{
        nodes::sensor::color_field,
        recipe::{Key, RetainedBytes},
    };
    use bytemuck::Zeroable;
    for repairs in [vec![], vec![1, 11, 101]] {
        let params = color_field::Params::zeroed();
        let expected = Key::pod(&params).slice(&repairs).join(Key::default());
        let operation = Operation::ColorField(color_field::Prepared {
            params,
            repairs: repairs.into(),
            grid: None,
        });
        let key = operation.key("highlight.layers");
        assert_eq!(key, expected);
        let mut bytes = RetainedBytes::default();
        key.account(&mut bytes);
        let used = bytes.bytes();
        assert_eq!(operation.account(&mut bytes), Some(()));
        assert_eq!(bytes.bytes(), used);
    }
}
