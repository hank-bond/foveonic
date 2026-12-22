//! Checks wavelet padding, regional support and scratch use across lifting levels.
use super::*;
#[test]
fn rejects_nondivisible_padding() {
    assert!(Prepared::new(
        [64, 64],
        [65, 64],
        [0, 0, 64, 64],
        [BandControl {
            gain: 1.,
            limit: 100.,
            slope: 0.5
        }; 6],
        [0.; 9],
        0.35
    )
    .is_err());
}

#[test]
fn regional_wavelet_keeps_padded_work_out_of_the_packed_output() {
    use crate::{
        graph::{DataType, Operation, RenderNode},
        recipe::Key,
    };
    let whole = Prepared::new(
        [167, 139],
        [192, 192],
        [2, 3, 165, 137],
        [BandControl {
            gain: 1.2,
            limit: 100.,
            slope: 0.5,
        }; 6],
        [0., 0., 0., 0., 1., 0., 0., 0., 0.],
        0.35,
    )
    .unwrap();
    assert!(whole.clone().on_region([63, 64, 167, 139]).is_err());
    for (divisor, radius) in [(1, 316), (2, 156), (4, 76), (64, 1)] {
        let scaled = whole.clone().on_sensor_scale(divisor).unwrap();
        let regional = scaled.clone().on_region([64, 64, 167, 139]).unwrap();
        assert_eq!(regional.params.shape, [128, 128, 103, 75]);
        assert_ne!(scaled.parameter_key(), regional.parameter_key());
        let key = Key::pod(&regional.params)
            .slice(&regional.gains)
            .slice(&regional.kernel);
        let op = Operation::from(Arc::new(regional));
        let port = &op.ports().outputs[0];
        assert_eq!(op.key(port.name), key);
        assert_eq!(port.name, "local-contrast.filtered-lab");
        assert_eq!(port.data, DataType::PackedLabCodes);
        assert_eq!(
            port.data.byte_len(port.geometry.resolve([167, 139])),
            Some(103 * 75 * 12)
        );
        let read = &op.region_requirements().inputs[0];
        assert_eq!(
            read.support_rule,
            SupportRule::Halo {
                radius,
                alignment: 64
            }
        );
        assert_eq!(read.window, Window::Whole);
    }
}

#[test]
#[ignore = "gpu"]
fn wavelet_allocations_match_the_active_levels_and_overwrite_recycled_padding() {
    use crate::{gpu::Context, graph::contract::check_allocation};

    let gpu = Context::test();
    let device = gpu.executor();
    let _scope = device.reuse_scope();
    let whole = Prepared::new(
        [567, 561],
        [576, 576],
        [2, 3, 565, 559],
        [BandControl {
            gain: 1.2,
            limit: 100.,
            slope: 0.5,
        }; 6],
        [1.; 9],
        0.35,
    )
    .unwrap();
    let region = whole.on_region([64, 64, 567, 561]).unwrap();
    let extent = region.extent();
    let values: Vec<_> = (0..extent[0] * extent[1] * 3)
        .map(|i| (i * 37 % 8192) as f32)
        .collect();
    let input = gpu.upload("packed Lab", &values).unwrap();
    let dirty = gpu.upload("NaNs", &vec![f32::NAN; 512 * 512]).unwrap();

    for (divisor, levels) in [(1, 6), (4, 4), (64, 0)] {
        let node = Arc::new(region.clone().on_sensor_scale(divisor).unwrap());
        let run = || {
            check_allocation(
                device,
                "WaveletContrast",
                &node,
                extent,
                &[(&input, extent)],
                &[true],
            )
        };
        device.drop_spare();
        let expected = gpu.readback(run().buffer()).unwrap();
        device.drop_spare();
        // Each padded plane is exactly large enough for the recycler.
        let planes = [(); 2].map(|_| {
            let mut plane = gpu.output_storage("recycled plane", dirty.size()).unwrap();
            device.copy(&dirty, plane.write(), dirty.size());
            plane
        });
        drop(planes);
        let before = device.activity();
        let result = run();
        let delta = device.activity().since(before);
        assert_eq!(delta.reused_bytes, 2 * dirty.size());
        assert_eq!(delta.dispatches, 3 + 4 * levels);
        assert_eq!(delta.submissions, delta.dispatches);
        assert!(
            gpu.readback(result.buffer()).unwrap() == expected,
            "divisor {divisor}"
        );
    }
}
