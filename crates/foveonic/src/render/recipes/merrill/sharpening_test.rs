use super::applied_sharpen_amount;
use crate::{
    render::{RenderRequest, Scale},
    source::Metadata,
};

fn metadata(resolution: Option<&str>) -> Metadata {
    let mut properties: std::collections::BTreeMap<String, String> =
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into();
    if let Some(resolution) = resolution {
        properties.insert("RESOLUTION".into(), resolution.into());
    }
    Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [4928, 3264],
        properties,
    )
}

#[test]
fn reduced_raw_resolutions_and_working_sizes_sharpen_less() {
    let mut settings = RenderRequest::new("Sunlight", "Standard");
    settings.recipe.detail.sharpening.camera_amount = Some(1.);
    let applied = |settings: &RenderRequest, resolution| {
        applied_sharpen_amount(settings, &metadata(resolution)).unwrap()
    };
    assert_eq!(applied(&settings, None), 1.);
    assert_eq!(applied(&settings, Some("HI")), 1.);
    assert!((applied(&settings, Some("MED")) - 2_f32.powf(-0.25)).abs() < 1e-6);
    assert!((applied(&settings, Some("LOW")) - 2_f32.powf(-0.5)).abs() < 1e-6);
    settings.parameters.working_scale = Scale::new(4).unwrap();
    assert_eq!(
        applied(&settings, None),
        0.5,
        "a quarter-size render sharpens by half"
    );
    settings.parameters.working_scale = Scale::NATIVE;
    settings.parameters.output_size = Some([100, 66]);
    assert_eq!(
        applied(&settings, None),
        1.,
        "export size is not a working size"
    );
}
