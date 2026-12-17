//! Checks graph declarations and regional demand without a photographic pipeline.

use super::*;

#[test]
fn invalid_override_is_rejected_before_looking_up_connections() {
    let ports = Ports::new(vec!["samples"], "image", "samples", Geometry::Inherited).with_output(
        "table",
        "samples",
        Geometry::Inherited,
    );
    let result = validate(
        &[0],
        &ports,
        RegionRequirements {
            inputs: vec![Input {
                support_rule: (),
                window: Window::Whole,
            }],
            overrides: vec![(2, ())],
        },
        |_| panic!("invalid declaration reached input lookup"),
    );
    assert_eq!(
        result.unwrap_err().to_string(),
        "region requirements do not match the node ports"
    );
}

#[test]
fn output_names_and_support_rule_overrides_are_unambiguous() {
    let mut ports = Ports::new(vec![()], "rgb", (), Geometry::Inherited);
    let check = |ports: &Ports<()>, overrides| {
        validate(
            &[0],
            ports,
            RegionRequirements {
                inputs: vec![Input {
                    support_rule: 1,
                    window: Window::Whole,
                }],
                overrides,
            },
            |_| Some(()),
        )
    };
    assert!(check(&ports, vec![(0, 2)]).is_ok());
    assert!(check(&ports, vec![(0, 2), (0, 3)]).is_err());
    ports = ports.with_output("rgb", (), Geometry::Inherited);
    assert!(check(&ports, vec![]).is_err());
    ports.outputs[1].name = "";
    assert!(check(&ports, vec![]).is_err());
    ports.outputs.clear();
    assert!(check(&ports, vec![]).is_err());
}

#[test]
fn any_output_can_override_the_shared_input_support_rules() {
    let requirements = RegionRequirements {
        inputs: vec![
            Input {
                support_rule: 2,
                window: Window::Whole,
            },
            Input {
                support_rule: 4,
                window: Window::Reads,
            },
        ],
        overrides: vec![(0, 3)],
    };
    assert!(requirements.support_rules(0).eq([3, 3]));
    assert!(requirements.support_rules(1).eq([2, 4]));
}

#[test]
fn requests_clip_to_each_grid_before_combining_at_the_shared_input() {
    let nodes = [
        Node {
            operation: false,
            inputs: vec![],
            outputs: vec![0],
        },
        Node {
            operation: true,
            inputs: vec![0],
            outputs: vec![1, 2],
        },
    ];
    let sizes = extents(&nodes, 3, [12, 8], |&split| {
        if split {
            Ports::new(vec![()], "half", (), Geometry::Fixed([6, 4])).with_output(
                "full",
                (),
                Geometry::Inherited,
            )
        } else {
            Ports::new(vec![], "source", (), Geometry::Inherited)
        }
    });
    assert_eq!(sizes, [[12, 8], [6, 4], [12, 8]]);
    let demands = propagate_demands(
        &nodes,
        &[
            (1, Demand::Region([3, 2, 9, 7])),
            (2, Demand::Region([1, 3, 5, 6])),
        ],
        &sizes,
        |&split| {
            if split {
                RegionRequirements {
                    inputs: vec![Input {
                        support_rule: 2,
                        window: Window::Reads,
                    }],
                    overrides: vec![(1, 1)],
                }
            } else {
                RegionRequirements {
                    inputs: vec![],
                    overrides: vec![],
                }
            }
        },
        |scale, demand, _| match demand {
            Demand::Region(bounds) => Ok(Demand::Region(bounds.map(|v| v * scale))),
            _ => panic!("only rectangular requests are expected"),
        },
    )
    .unwrap();
    assert_eq!(
        demands,
        [
            Demand::Region([1, 3, 12, 8]),
            Demand::Region([3, 2, 6, 4]),
            Demand::Region([1, 3, 5, 6]),
        ]
    );
}
