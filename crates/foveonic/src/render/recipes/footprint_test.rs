//! Checks that every operation in each camera family's graphs declares a footprint the demand follows.

use super::*;
use crate::graph::{Demand, Footprint};

fn contains(outer: Demand, inner: Demand) -> bool {
    match (outer, inner) {
        (Demand::Whole, _) | (_, Demand::Unused) => true,
        (Demand::Region(a), Demand::Region(b)) => {
            a[0] <= b[0] && a[1] <= b[1] && a[2] >= b[2] && a[3] >= b[3]
        }
        _ => false,
    }
}

/// Every input's demand follows its declared footprint, and Whole arises only
/// from a global or mapped footprint or a Whole request.
fn check(recipe: &BuiltRecipe, context: &str) {
    let (graph, final_id, crop) = (&recipe.graph, recipe.final_id, recipe.params.crop);
    let middle = [(crop[0] + crop[2]) / 2, (crop[1] + crop[3]) / 2];
    let patch = [middle[0], middle[1], middle[0] + 64, middle[1] + 48];
    let demands = graph
        .demands(&[(final_id, Demand::Region(patch))])
        .unwrap_or_else(|error| panic!("{context}: {error}"));
    for node in &graph.nodes {
        for &id in &node.outputs {
            let output = &graph.outputs[id];
            let demand = demands[id];
            if demand == Demand::Unused {
                continue;
            }
            for (slot, _) in node
                .inputs
                .iter()
                .enumerate()
                .filter(|(_, input)| output.dependencies.contains(input))
            {
                let footprint = node.operation.footprint(output.name, slot);
                let required = node
                    .operation
                    .input_demand(output.name, demand, slot)
                    .unwrap_or_else(|error| panic!("{context}: {}: {error}", output.name));
                let label = format!("{context}: {} slot {slot} ({footprint:?})", output.name);
                match footprint {
                    Footprint::Pointwise => assert_eq!(required, demand, "{label}"),
                    Footprint::Halo { .. } => assert!(contains(required, demand), "{label}"),
                    Footprint::Global => assert_eq!(required, Demand::Whole, "{label}"),
                    Footprint::Mapped => assert_ne!(required, Demand::Unused, "{label}"),
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn every_family_graph_declares_footprints_its_demand_follows() {
    use crate::render::{BaseResponse, PhotographicMethod, Rendering};
    let root = std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap());
    let engine = Engine::test_executor();
    let plain = Settings::new("Sunlight", "Standard");
    let mut monochrome = plain.clone();
    monochrome.rendering = Rendering::Monochrome;
    let mut finished = plain.clone();
    finished.tone_enabled = true;
    finished.photographic.tone_method = PhotographicMethod::Universal;
    finished.photographic.base_response = BaseResponse::Natural;
    finished.photographic.local_contrast = 0.2;
    finished.photographic.color_editor.bands[0].lightness = 0.5;
    finished.tonal_ranges.whites = -1.;
    finished.dehaze.amount = 35.;
    finished.neutralize_shadows.strength = 0.8;
    finished.sharpen_amount = Some(0.75);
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
        for (label, settings) in [
            ("plain", &plain),
            ("monochrome", &monochrome),
            ("finished", &finished),
        ] {
            let mut settings = settings.clone();
            crate::render::family_of(&source.metadata)
                .unwrap()
                .normalize(&mut settings);
            let prepared = engine
                .prepare_recipe(
                    RecipeInput::Original(&source),
                    &settings,
                    Recipe::Photographic(&["final"]),
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap_or_else(|error| panic!("{name} {label}: {error}"));
            check(&prepared.built, &format!("{name} {label}"));
        }
    }
}
