//! Checks graph declarations and regional demand without a photographic pipeline.

use super::*;

#[test]
fn invalid_read_is_rejected_before_looking_up_connections() {
    let ports = Ports::new(vec!["samples"], "main", "samples", Geometry::Inherited).with_side(
        "side",
        "samples",
        Geometry::Inherited,
    );
    let result = validate(
        &[0],
        &ports,
        RegionRequirements {
            inputs: vec![Input {
                footprint: (),
                window: Window::Whole,
            }],
            sides: vec![vec![(1, ())]],
            storage: (),
        },
        |_| panic!("invalid declaration reached input lookup"),
    );
    assert_eq!(
        result.unwrap_err().to_string(),
        "region requirements do not match the node ports"
    );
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
            Ports::new(vec![()], "half", (), Geometry::Fixed([6, 4])).with_side(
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
                        footprint: 2,
                        window: Window::Reads,
                    }],
                    sides: vec![vec![(0, 1)]],
                    storage: (),
                }
            } else {
                RegionRequirements {
                    inputs: vec![],
                    sides: vec![],
                    storage: (),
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
