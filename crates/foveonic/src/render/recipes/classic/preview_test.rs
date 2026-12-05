//! Checks signed sensor pooling, fractional camera framing and reduced Classic session consistency.

use super::super::super::BuiltRecipe;
use super::*;
use crate::color_space::ColorSpace;

fn native(rotation: u32) -> EncodeParams {
    EncodeParams {
        mapping: [[0.; 4]; 2],
        source: [256, 192, rotation, 0],
        crop: [7, 5, 249, 187],
        output: if matches!(rotation, 90 | 270) {
            [182, 242, 0, 0]
        } else {
            [242, 182, 0, 0]
        },
    }
}

#[test]
fn a_reduced_grid_holds_the_photographs_whole_cells_and_nothing_else() {
    for rotation in [0, 90, 180, 270] {
        for power in 1..32 {
            let scale = Scale::new(1 << power).unwrap();
            let d = scale.divisor();
            let native = native(rotation);
            // The photograph is 242 by 182 from (7, 5). Samples past its last
            // whole cell are left out, and a scale too coarse for one cell is refused.
            let cells = [242 / d, 182 / d];
            if cells.contains(&0) {
                assert!(Grid::new(native, scale, None, 8).is_err());
                continue;
            }
            let grid = Grid::new(native, scale, None, 8).unwrap();
            assert_eq!(grid.grid.logical, cells);
            assert_eq!(grid.window, [7, 5, 7 + cells[0] * d, 5 + cells[1] * d]);
            assert_eq!(
                grid.encode.crop,
                [8, 8, 8 + cells[0], 8 + cells[1]],
                "the filter halo surrounds the cells"
            );
            let mut graph = Graph::default();
            let layers = graph
                .add(
                    Operation::RenderedInput {
                        data: crate::graph::DataType::CalibratedLayers,
                    },
                    &[],
                )
                .unwrap();
            let pooled = grid.append(&mut graph, layers).unwrap();
            let Operation::ReduceLayers { prepared, .. } =
                &graph.nodes[graph.outputs[pooled].producer].operation
            else {
                panic!("missing pooling")
            };
            assert_eq!(prepared.logical_extent(), cells);
            let rgb = graph
                .add(
                    Operation::RenderedInput {
                        data: crate::graph::DataType::LinearRgb(ColorSpace::ProPhotoRgb),
                    },
                    &[],
                )
                .unwrap();
            let mut recipe = BuiltRecipe {
                sampling: None,
                graph,
                final_id: rgb,
                params: grid.encode,
                rgb_to_native: grid.to_native(),
                rgb_extent: grid.extent(),
                rgb_bounds: grid.encode.crop,
            };
            recipe.cut(grid.encode.crop).unwrap();
            assert_eq!(recipe.rgb_extent, cells);
            assert_eq!(recipe.params.crop, [0, 0, cells[0], cells[1]]);
            assert_eq!(recipe.rgb_bounds, recipe.params.crop);
            // The first cell's center lies half a cell inside the photograph.
            let center = (f64::from(d) - 1.) / 2.;
            assert_eq!(
                recipe.rgb_to_native,
                [
                    [f64::from(d), 0., 7. + center],
                    [0., f64::from(d), 5. + center]
                ]
            );
            // The cells are the reduced image: nothing resamples them.
            let nodes = recipe.graph.nodes.len();
            let resize = grid.resize();
            recipe
                .resize(resize.output, resize.window, ColorSpace::ProPhotoRgb)
                .unwrap();
            assert_eq!(recipe.graph.nodes.len(), nodes);
            assert_eq!(recipe.params.source[2], rotation);
            let shown = if matches!(rotation, 90 | 270) {
                [cells[1], cells[0]]
            } else {
                cells
            };
            assert_eq!(recipe.params.output[..2], shown);
        }
    }
}

#[test]
fn a_named_output_size_resizes_the_whole_cells() {
    let grid = Grid::new(native(0), Scale::new(8).unwrap(), Some([19, 13]), 8).unwrap();
    assert_eq!(grid.grid.logical, [30, 22]);
    assert_eq!(grid.encode.output[..2], [19, 13]);
    let mut graph = Graph::default();
    let rgb = graph
        .add(
            Operation::RenderedInput {
                data: crate::graph::DataType::LinearRgb(ColorSpace::ProPhotoRgb),
            },
            &[],
        )
        .unwrap();
    let mut recipe = BuiltRecipe {
        sampling: None,
        graph,
        final_id: rgb,
        params: grid.encode,
        rgb_to_native: grid.to_native(),
        rgb_extent: grid.extent(),
        rgb_bounds: grid.encode.crop,
    };
    recipe.cut(grid.encode.crop).unwrap();
    let resize = grid.resize();
    recipe
        .resize(resize.output, resize.window, ColorSpace::ProPhotoRgb)
        .unwrap();
    let Operation::ResampleRgb { params, .. } =
        &recipe.graph.nodes[recipe.graph.outputs[recipe.final_id].producer].operation
    else {
        panic!("missing resize")
    };
    assert_eq!(params.mapping, [[30., 0., -0.5, 1.], [0., 22., -0.5, 1.]]);
    assert_eq!(recipe.rgb_extent, [19, 13]);
}

#[test]
#[ignore = "requires FOVEONIC_FIXTURE_DIR originals and a GPU"]
fn classic_small_preview_originals_keep_controls_and_match_fresh_sessions() {
    use crate::render::recipes::FamilyRecipe as _;
    use crate::{
        inspection::Content,
        profile::Profile,
        render::{Engine, NativePhoto, Rendering},
        source::{ProcessingFamily, Source},
    };
    let directory = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let engine = Engine::test_executor();
    let mut supported = 0;
    for file in std::fs::read_dir(directory).unwrap() {
        let path = file.unwrap().path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("x3f"))
        {
            continue;
        }
        let source = std::sync::Arc::new(Source::open(&path).unwrap());
        if source.metadata.record.family != ProcessingFamily::Classic {
            continue;
        }
        let family = crate::render::family_of(&source.metadata).unwrap();
        let mut settings = family
            .editing_defaults(&source.metadata.record, Rendering::Color)
            .unwrap();
        settings.white_balance = family.default_white_balance(&source.metadata).unwrap();
        settings.color_mode = family.default_color_mode(&source.metadata).unwrap();
        settings.reconstruction = Some(Default::default());
        let requested = settings.reconstruction;
        let mut session = NativePhoto::new(source.clone());
        for divisor in [2, 4, 8, 16] {
            let scale = Scale::new(divisor).unwrap();
            settings.parameters.working_scale = scale;
            supported += 1;
            eprintln!("Classic {scale:?} original: {}", path.display());
            let full = super::super::prepare::geometry(&source.metadata).unwrap();
            let recipe = super::super::Classic
                .build(
                    &engine,
                    crate::render::recipes::RecipeInput::Original(&source),
                    &settings,
                    &["final"],
                    &mut Profile::default(),
                    &mut crate::interactive::Execution::default(),
                )
                .unwrap();
            let first_pool = recipe
                .graph
                .nodes
                .iter()
                .position(|node| matches!(node.operation, Operation::ReduceLayers { .. }))
                .unwrap();
            let calibration = recipe
                .graph
                .nodes
                .iter()
                .position(|node| matches!(node.operation, Operation::FixedPointCalibration(_)))
                .unwrap();
            let color = recipe.graph.nodes.iter().position(|node| {
                matches!(
                    node.operation,
                    Operation::FixedPointColor(_) | Operation::RangeReconstruct(_)
                )
            });
            assert!(calibration < first_pool);
            if let Some(color) = color {
                assert!(first_pool < color);
            }
            for (position, node) in recipe.graph.nodes.iter().enumerate() {
                if matches!(
                    node.operation,
                    Operation::SignedRepair(_)
                        | Operation::SignedDespeckle(_)
                        | Operation::RedDetail(_)
                        | Operation::HighlightStream(_)
                ) {
                    assert!(
                        position < first_pool,
                        "native correction moved after pooling"
                    );
                }
                if let Operation::RootDetail(root) = &node.operation {
                    // The grid holds the photograph's whole cells and its filter halo.
                    let photograph = source
                        .metadata
                        .record
                        .extent
                        .shown()
                        .map(|side| side / scale.divisor());
                    assert!(root.params.shape[..2]
                        .iter()
                        .zip(photograph)
                        .all(|(actual, cells)| *actual >= cells));
                }
            }

            for edit in 0..4 {
                settings.exposure = if edit == 1 { 0.25 } else { 0. };
                settings.reconstruction = if edit == 2 { None } else { requested };
                let cached = engine
                    .render_native_photo(
                        &mut session,
                        &settings,
                        &["final"],
                        || false,
                        &mut Profile::default(),
                    )
                    .unwrap()
                    .unwrap();
                let fresh = engine
                    .render_artifacts(&source, &settings, &["final"], &mut Profile::default())
                    .unwrap();
                let (Content::Image(cached), Content::Image(fresh)) =
                    (&cached[0].content, &fresh[0].content)
                else {
                    panic!("missing photograph")
                };
                assert_eq!(
                    cached.settings.parameters.working_scale,
                    scale,
                    "{}",
                    path.display()
                );
                assert_eq!(cached.settings.reconstruction, settings.reconstruction);
                assert_eq!(
                    cached.view().extent,
                    [
                        full.output[0] / scale.divisor(),
                        full.output[1] / scale.divisor()
                    ]
                );
                let bytes = engine.readback_image(cached).unwrap();
                assert_eq!(
                    bytes,
                    engine.readback_image(fresh).unwrap(),
                    "{} {scale:?} edit {edit}",
                    path.display()
                );
                assert!(bytemuck::cast_slice::<u8, f32>(&bytes)
                    .iter()
                    .all(|v| v.is_finite()));
            }
        }
    }
    assert!(
        supported >= 2,
        "expected Classic originals at reduced scales"
    );
}
