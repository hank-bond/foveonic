//! Checks shadow-specific color reduction, brightness preservation and neutral bypass.

use super::*;
use crate::{
    gpu::Context,
    graph::{
        contract::{check_allocation, run_for_test, run_for_test_with_grids},
        RenderNode,
    },
};

#[test]
fn neutral_default_and_shadow_controls_are_validated() {
    assert!(Controls::default().prepare(ColorSpace::Srgb, 1.).is_none());
    assert!(Controls::default().validate().is_ok());
    assert!(Controls {
        strength: f32::NAN,
        ..Controls::default()
    }
    .validate()
    .is_err());
    assert!(Controls {
        color_tolerance: 0.,
        ..Controls::default()
    }
    .validate()
    .is_err());
    assert!(Controls {
        shadow_ev: 0.,
        ..Controls::default()
    }
    .validate()
    .is_err());
}

#[test]
fn regional_guide_identity_tracks_signal_basis_and_support_only() {
    let controls = Controls {
        strength: 0.5,
        ..Controls::default()
    };
    let base = controls.prepare(ColorSpace::Srgb, 1.).unwrap();
    let edited = Controls {
        strength: 1.,
        shadow_ev: -8.,
        color_tolerance: 0.7,
        hue_width: 60.,
    }
    .prepare(ColorSpace::Srgb, 1.)
    .unwrap();
    let guide = base.guide().parameter_key();
    assert_eq!(guide, edited.guide().parameter_key());
    assert_ne!(base.parameter_key(), edited.parameter_key());
    assert_ne!(
        guide,
        controls
            .prepare(ColorSpace::Srgb, 0.5)
            .unwrap()
            .guide()
            .parameter_key()
    );
    assert_ne!(
        guide,
        controls
            .prepare(ColorSpace::AdobeRgb, 1.)
            .unwrap()
            .guide()
            .parameter_key()
    );
}

#[test]
fn shadow_outputs_inherit_the_linear_grid() {
    let apply = Controls {
        strength: 1.,
        ..Controls::default()
    }
    .prepare(ColorSpace::Srgb, 0.5)
    .unwrap();
    let guide = apply.guide();
    assert_eq!(
        guide.regions().inputs[0].support_rule,
        SupportRule::Halo {
            radius: 4,
            alignment: 1
        }
    );
    assert!(apply
        .regions()
        .support_rules(0)
        .eq([SupportRule::Pointwise; 2]));
    for (schema, expected) in [(guide.ports(), 240), (apply.ports(), 180)] {
        let port = &schema.outputs[0];
        let extent = port.geometry.resolve([5, 3]);
        assert_eq!(extent, [5, 3]);
        assert_eq!(port.data.byte_len(extent), Some(expected));
    }
}

#[test]
#[ignore = "gpu"]
fn shadow_neutralization_preserves_brightness_and_protects_lights_and_strong_color() {
    let gpu = Context::test();
    let extent = [128, 64];
    let colors = [
        [100., 95., 100.],
        [95., 100., 95.],
        [2000., 1900., 2000.],
        [0., 200., 0.],
    ];
    let values: Vec<f32> = (0..extent[0] * extent[1])
        .flat_map(|i| {
            let mut v = colors[((i % extent[0]) / 32) as usize];
            let grain = (i % 7) as f32 * 0.1;
            for c in &mut v {
                *c += grain;
            }
            v
        })
        .collect();
    let input = gpu.upload("Shadow color fixture", &values).unwrap();
    let p = Controls {
        strength: 1.,
        color_tolerance: 0.1,
        ..Controls::default()
    }
    .prepare(ColorSpace::Srgb, 1.)
    .unwrap();
    let guide = run_for_test(
        gpu.executor(),
        "ShadowNeutralGuide",
        &p.guide(),
        extent,
        &[&input],
        &mut Default::default(),
    )
    .unwrap();
    let inputs = |grid| [(&input, extent), (guide.buffer(), grid)];
    assert!(run_for_test_with_grids(
        gpu.executor(),
        "ShadowNeutralize",
        &p,
        extent,
        &inputs([64, 128]),
        &mut Default::default(),
    )
    .is_err());
    let image = check_allocation(
        gpu.executor(),
        "ShadowNeutralize",
        &p,
        extent,
        &inputs(extent),
        &[true],
    );
    let bytes = gpu.readback(image.buffer()).unwrap();
    let result: &[f32] = bytemuck::cast_slice(&bytes);
    for (old, new) in values
        .as_chunks::<3>()
        .0
        .iter()
        .zip(result.as_chunks::<3>().0)
    {
        let luma = |v: &[f32; 3]| v[0] * 0.2126 + v[1] * 0.7152 + v[2] * 0.0722;
        assert!(
            (luma(old) - luma(new)).abs() < 0.002,
            "brightness changed: {old:?} -> {new:?}"
        );
    }
    let sample = |x: usize| &result[(32 * 128 + x) * 3..(32 * 128 + x) * 3 + 3];
    let purple = sample(16);
    assert!(
        (0. ..4.).contains(&(purple[0] - purple[1])),
        "near-neutral purple should move toward gray: {purple:?}"
    );
    let green = sample(48);
    assert!(
        (0. ..4.).contains(&(green[1] - green[0])),
        "near-neutral green should move toward gray: {green:?}"
    );
    assert_eq!(
        sample(80),
        &values[(32 * 128 + 80) * 3..(32 * 128 + 80) * 3 + 3]
    );
    assert!((sample(112)[1] - values[(32 * 128 + 112) * 3 + 1]).abs() < 2.);
    assert_eq!(
        gpu.readback(&input).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&values)
    );
}
