//! Collects requested graph outputs as owned images or diagnostic tables.

use super::{
    recipes::{BuiltRecipe, RecipeInput},
    Engine, Settings,
};
use crate::{
    graph::{DataType, Graph},
    image::{RenderedImage, View},
    interactive::Execution,
    profile::Profile,
    source::Result,
};

fn table_columns(data: DataType) -> Option<usize> {
    match data {
        DataType::Histogram => Some(crate::nodes::sensor::calibration::HISTOGRAM_BINS as usize),
        DataType::BlackLevels => Some(1),
        DataType::RowTable | DataType::DehazeAnalysis => Some(4),
        _ => None,
    }
}

struct Target {
    name: &'static str,
    output: usize,
}

pub(super) struct ArtifactPlan {
    targets: Vec<Target>,
    pub(super) roots: Vec<usize>,
    estimate: Option<usize>,
}

impl ArtifactPlan {
    pub(super) fn account(&self, retained: &mut crate::recipe::RetainedBytes) {
        retained.add_bytes(self.targets.capacity() * std::mem::size_of::<Target>());
        retained.add_bytes(self.roots.capacity() * std::mem::size_of::<usize>());
    }

    pub(super) fn resolve(
        input_extent: [u32; 2],
        built: &mut BuiltRecipe,
        names: &[&str],
        settings: &Settings,
    ) -> Result<Self> {
        let graph = &mut built.graph;
        let mut targets: Vec<Target> = Vec::with_capacity(names.len());
        for &name in names {
            let output = if name == "final" {
                built.final_id
            } else {
                graph
                    .outputs
                    .iter()
                    .position(|o| o.name == name)
                    .ok_or_else(|| format!("unavailable output {name}"))?
            };
            let data = graph.outputs[output].data;
            if data.image_description(input_extent).is_none() && table_columns(data).is_none() {
                return Err("unsupported diagnostic output".into());
            }
            if targets.iter().any(|t| t.output == output) {
                return Err("duplicate requested output".into());
            }
            targets.push(Target {
                name: graph.outputs[output].name,
                output,
            });
        }
        let mut estimate = if settings.parameters.dehaze_estimate && settings.dehaze_auto() {
            graph
                .outputs
                .iter()
                .position(|o| o.name == "dehaze.analysis")
        } else {
            None
        };
        // Distinct inspection names can resolve to the same physical value.
        graph.resolve_identities(
            input_extent,
            targets
                .iter_mut()
                .map(|t| &mut t.output)
                .chain(&mut estimate),
        );
        // An inspection-only recipe ends at the requested stage. A later
        // photographic result may have disappeared during pruning.
        if let Some(index) = names.iter().position(|&name| name == "final") {
            let target = &mut targets[index];
            built.final_id = target.output;
            target.name = graph.outputs[target.output].name;
        } else {
            built.final_id = targets[0].output;
        }
        let mut roots = Vec::with_capacity(targets.len());
        for id in targets.iter().map(|t| t.output).chain(estimate) {
            if !roots.contains(&id) {
                roots.push(id);
            }
        }
        Ok(Self {
            targets,
            roots,
            estimate,
        })
    }

    pub(super) fn plan_regions(
        &mut self,
        settings: &Settings,
        source: RecipeInput<'_>,
        built: &mut BuiltRecipe,
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<()> {
        execution.check()?;
        let graph = &mut built.graph;
        let final_id = built.final_id;
        let roots = &mut self.roots;
        profile.measure("resolve graph regions", || {
            let demands: Vec<_> = roots
                .iter()
                .map(|&id| {
                    let demand = if id == final_id && settings.parameters.preview_region.is_some() {
                        graph.outputs[id]
                            .view
                            .map_or(crate::graph::Demand::Whole, |view| {
                                crate::graph::Demand::Region(view.reads())
                            })
                    } else {
                        crate::graph::Demand::Whole
                    };
                    (id, demand)
                })
                .collect();
            graph.resolve_regions(&demands, source.context().extent(), |graph, id| {
                execution.can_reuse(graph, id)
            })
        })?;
        profile.measure("plan interactive checkpoints", || {
            execution.plan(graph, roots)
        })?;
        for &id in &execution.checkpoints {
            if !roots.contains(&id) {
                roots.push(id);
            }
        }
        Ok(())
    }
}

impl Engine {
    pub(super) fn package_artifacts(
        &self,
        source: RecipeInput<'_>,
        settings: &Settings,
        graph: &Graph,
        plan: ArtifactPlan,
        values: Vec<super::execute::Value>,
    ) -> Result<Vec<crate::inspection::Artifact>> {
        use crate::inspection::{Artifact, Content};
        let ArtifactPlan {
            targets,
            roots,
            estimate,
        } = plan;
        let value_for = |id| &values[roots.iter().position(|root| *root == id).unwrap()];
        let dehaze_estimate = if let Some(id) = estimate {
            let value = value_for(id);
            let bytes = self.gpu.readback(&value.buffer)?;
            let table: &[f32] = bytemuck::cast_slice(&bytes);
            (table.len() == 8 && table[3] > 0.).then(|| [table[0], table[1], table[2]])
        } else {
            None
        };
        targets
            .into_iter()
            .map(|target| {
                let value = value_for(target.output);
                let output = &graph.outputs[target.output];
                let mut actual = settings.clone();
                actual.parameters.working_scale = value.working_scale;
                let settings = &actual;
                let content = if let Some(description) = value.description {
                    let image = RenderedImage {
                        buffer: value.buffer.clone(),
                        description,
                        // A baked image shows all of its storage, unless its
                        // recipe states a view, as a patch does.
                        view: if description.view_baked {
                            output.view.unwrap_or(View {
                                sampling: None,
                                crop: [0, 0, description.extent[0], description.extent[1]],
                                rotation: 0,
                                extent: description.extent,
                            })
                        } else if description.space.uses_full_sensor_view() {
                            let extent = description.extent;
                            let rotation = value
                                .view
                                .map_or(source.metadata().record.extent.orientation, |view| {
                                    view.rotation
                                });
                            View {
                                sampling: None,
                                crop: [0, 0, extent[0], extent[1]],
                                rotation,
                                extent: if matches!(rotation, 90 | 270) {
                                    [extent[1], extent[0]]
                                } else {
                                    extent
                                },
                            }
                        } else {
                            value
                                .view
                                .ok_or("camera image output is missing framing provenance")?
                        },
                        metadata: source.metadata().clone(),
                        settings: settings.clone(),
                        dehaze_basis: match &graph.nodes[output.producer].operation {
                            crate::graph::Operation::ImageAlias(
                                crate::graph::boundary::ImageAlias { dehaze_basis, .. },
                            ) => *dehaze_basis,
                            _ => None,
                        },
                        owner: self.owner.clone(),
                        regional: None,
                    };
                    // A patch keeps the whole view's sampling. It is drawn,
                    // never exported.
                    if image.view.sampling.is_some() {
                        Content::Patch(Box::new(crate::image::Patch(image)))
                    } else {
                        Content::Image(Box::new(image))
                    }
                } else {
                    let columns =
                        table_columns(output.data).ok_or("unsupported diagnostic output")?;
                    let bytes = self.gpu.readback(&value.buffer)?;
                    let values = if matches!(output.data, DataType::Histogram) {
                        bytemuck::cast_slice::<u8, u32>(&bytes)
                            .iter()
                            .map(|v| *v as f32)
                            .collect()
                    } else {
                        bytemuck::cast_slice::<u8, f32>(&bytes).to_vec()
                    };
                    Content::Table { columns, values }
                };
                Ok(Artifact {
                    name: target.name,
                    dehaze_estimate,
                    metadata: source.metadata().clone(),
                    settings: settings.clone(),
                    content,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtifactPlan, BuiltRecipe, DataType, Graph, Settings, Target};
    use crate::{color_space::ColorSpace, graph::Operation, nodes::finish::sharpen::SharpSignal};

    fn neutral_sharpen() -> BuiltRecipe {
        let mut graph = Graph::default();
        let space = ColorSpace::Srgb;
        let input = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::LinearRgb(space),
                }
                .into(),
                &[],
            )
            .unwrap();
        let detail = graph
            .add(
                Operation::SharpSignal(SharpSignal { space, scale: 1. }),
                &[input],
            )
            .unwrap();
        let final_id = graph
            .add(
                Operation::Sharpen(crate::nodes::finish::sharpen::Color { space, amount: 0. }),
                &[input, detail],
            )
            .unwrap();
        BuiltRecipe {
            graph,
            final_id,
            params: bytemuck::Zeroable::zeroed(),
            rgb_to_native: Default::default(),
            rgb_extent: [8, 8],
            rgb_bounds: [0, 0, 8, 8],
            sampling: None,
        }
    }

    #[test]
    fn final_uses_the_name_of_the_resolved_output() {
        let mut built = neutral_sharpen();
        let plan = ArtifactPlan::resolve(
            [8, 8],
            &mut built,
            &["final"],
            &Settings::new("Sunlight", "Standard"),
        )
        .unwrap();
        assert_eq!(plan.targets[0].name, "import.image");
    }

    #[test]
    fn inspection_only_prunes_an_unrequested_final_branch() {
        let mut built = neutral_sharpen();
        built.final_id = built
            .graph
            .add(
                Operation::Sharpen(crate::nodes::finish::sharpen::Color {
                    space: ColorSpace::Srgb,
                    amount: 1.,
                }),
                &[built.final_id, 1],
            )
            .unwrap();
        let plan = ArtifactPlan::resolve(
            [8, 8],
            &mut built,
            &["import.image"],
            &Settings::new("Sunlight", "Standard"),
        )
        .unwrap();
        assert_eq!(plan.roots, [0]);
        assert_eq!(built.graph.nodes.len(), 1);
    }

    #[test]
    fn forwarded_names_share_one_root_and_preserve_request_order() {
        let settings = Settings::new("Sunlight", "Standard");
        let mut built = neutral_sharpen();
        assert!(
            ArtifactPlan::resolve([8, 8], &mut built, &["final", "sharpen.rgb"], &settings)
                .is_err()
        );
        let plan = ArtifactPlan::resolve(
            [8, 8],
            &mut built,
            &["sharpen.rgb", "import.image"],
            &settings,
        )
        .unwrap();
        assert_eq!(
            plan.targets
                .iter()
                .map(|t| (t.name, t.output))
                .collect::<Vec<_>>(),
            [("sharpen.rgb", 0), ("import.image", 0)]
        );
        assert_eq!(plan.roots, [0]);
        assert_eq!(built.final_id, 0);
        assert_eq!(built.graph.nodes.len(), 1);
        assert_eq!(built.graph.outputs.len(), 1);
    }

    #[test]
    fn live_reader_and_retention_hints_follow_a_chain_of_identities() {
        let mut built = neutral_sharpen();
        let graph = &mut built.graph;
        let space = ColorSpace::Srgb;
        let mono = graph
            .add(
                Operation::MonoSharpen(crate::nodes::finish::sharpen::Monochrome {
                    space,
                    amount: 0.,
                }),
                &[built.final_id, 1],
            )
            .unwrap();
        let mut active = graph
            .add(
                Operation::Sharpen(crate::nodes::finish::sharpen::Color { space, amount: 1. }),
                &[mono, 1],
            )
            .unwrap();
        for id in [0, active, mono] {
            graph.retain_for_session(id);
            graph.mark_patch_input(id);
            graph.retain_as_sensor_data(id);
        }
        graph.resolve_identities([8, 8], [&mut built.final_id, &mut active].into_iter());
        assert_eq!(built.final_id, 0);
        assert_eq!(active, 2);
        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(graph.nodes[2].inputs, [0, 1]);
        assert_eq!(graph.outputs[2].producer, 2);
        assert_eq!(graph.dependencies(2), [0, 1]);
        assert_eq!(graph.session_outputs, [0, 2]);
        assert_eq!(graph.sensor_data_outputs, [0, 2]);
        assert_eq!(graph.patch_inputs, [0, 2]);
    }

    #[test]
    fn neutral_sharpen_preserves_an_assigned_frame_without_requiring_detail() {
        let mut built = neutral_sharpen();
        let view = crate::image::View {
            crop: [1, 1, 7, 7],
            rotation: 0,
            extent: [6, 6],
            sampling: None,
        };
        built.graph.set_view(built.final_id, view);
        let settings = Settings::new("Sunlight", "Standard");
        let plan = ArtifactPlan::resolve([8, 8], &mut built, &["final"], &settings).unwrap();
        assert_eq!(plan.roots, [1]);
        assert_eq!(built.graph.outputs[1].view, Some(view));
        assert_eq!(built.graph.dependencies(1), [0]);
        assert_eq!(built.graph.nodes.len(), 2);
        assert!(matches!(
            built.graph.nodes[1].operation,
            Operation::ImageAlias(_)
        ));
    }

    #[test]
    fn retained_plan_counts_target_and_root_capacity_separately() {
        let mut plan = ArtifactPlan {
            targets: Vec::with_capacity(13),
            roots: Vec::with_capacity(17),
            estimate: Some(0),
        };
        plan.targets.push(Target {
            name: "image",
            output: 0,
        });
        plan.roots.push(0);
        let mut retained = crate::recipe::RetainedBytes::default();
        plan.account(&mut retained);
        assert_eq!(
            retained.bytes(),
            plan.targets.capacity() * std::mem::size_of::<Target>()
                + plan.roots.capacity() * std::mem::size_of::<usize>()
        );
    }
}
