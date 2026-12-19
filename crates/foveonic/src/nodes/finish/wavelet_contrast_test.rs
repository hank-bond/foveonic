//! Checks wavelet local-contrast padding validation.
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
            port.data
                .byte_len(port.geometry.resolve([167, 139]))
                .unwrap()
                .exact(),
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
