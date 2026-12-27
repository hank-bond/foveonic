//! Checks request purpose and working geometry without worker threads, source I/O or a GPU.

use super::*;
use crate::rendering::request::RequestId;
use foveonic::render::ProcessingQuality;

fn metadata() -> Metadata {
    use foveonic::source::{Matrix, MatrixEncoding};
    Metadata::synthetic(
        foveonic::source::ProcessingFamily::Quattro,
        [5888, 3776],
        [("CAMMODEL".into(), "SIGMA sd Quattro".into())].into(),
    )
    .calibrated(foveonic::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        matrices: [("CAMERAID", 40.), ("CaptureISO", 100.)]
            .into_iter()
            .map(|(k, v)| {
                (
                    k.into(),
                    Matrix {
                        encoding: MatrixEncoding::Float32,
                        representation: "test",
                        dimensions: vec![1],
                        values: vec![v],
                    },
                )
            })
            .collect(),
        ..Default::default()
    })
}

fn request() -> PreviewRequest {
    PreviewRequest {
        detail: false,
        framing_preview: false,
        calibration: None,
        rendition: Default::default(),
        id: RequestId(1),
        path: "camera.x3f".into(),
        settings: RenderRequest::new("Sunlight", "Standard"),
        preview_scale: Scale::new(2).unwrap(),
        output: "final".into(),
        comparison: false,
    }
}

#[test]
fn preview_scale_and_processing_policy_resolve_independently() {
    for policy in [ProcessingQuality::Quality, ProcessingQuality::Speed] {
        for divisor in [1, 2, 4, 8] {
            let mut request = request();
            request.preview_scale = Scale::new(divisor).unwrap();
            request.settings.parameters.processing_quality = policy;
            let mut settings = request.settings.clone();
            request.apply_preview(&mut settings, &metadata()).unwrap();
            assert_eq!(settings.parameters.working_scale, request.preview_scale);
            assert!(super::super::matching::same_preview_content(
                &settings,
                &request.settings
            ));
            assert_eq!(request.uses_reduced_photo(), divisor != 1);
        }
    }
}

#[test]
fn native_detail_and_whole_continuation_preserve_selected_policy() {
    for policy in [ProcessingQuality::Quality, ProcessingQuality::Speed] {
        let mut first = request();
        first.settings.parameters.processing_quality = policy;
        first.detail = true;
        first.settings.parameters.preview_region = Some([100, 100, 400, 300]);
        let mut settings = first.settings.clone();
        first.apply_preview(&mut settings, &metadata()).unwrap();
        assert_eq!(settings.parameters.working_scale, Scale::NATIVE);
        assert_eq!(settings.parameters.output_size, None);
        assert!(!first.uses_reduced_photo());
        let mut whole = first.clone();
        whole.detail = false;
        whole.preview_scale = Scale::NATIVE;
        whole.settings.parameters.preview_region = None;
        whole.apply_preview(&mut settings, &metadata()).unwrap();
        assert_eq!(settings.parameters.working_scale, Scale::NATIVE);
    }
}

#[test]
fn inspection_and_comparison_use_native_quality() {
    for comparison in [false, true] {
        let mut request = request();
        request.settings.parameters.processing_quality = ProcessingQuality::Speed;
        request.comparison = comparison;
        if !comparison {
            request.output = "sensor".into();
        }
        let mut settings = request.settings.clone();
        request.apply_preview(&mut settings, &metadata()).unwrap();
        assert_eq!(settings.parameters.working_scale, Scale::NATIVE);
        assert_eq!(settings.parameters.preview_region, None);
        assert!(!request.uses_reduced_photo());
        assert_eq!(
            crate::rendering::quality::for_view(
                ProcessingQuality::Speed,
                request.rendition,
                &request.output,
                request.comparison,
            ),
            ProcessingQuality::Quality
        );
    }
}

#[test]
fn both_policies_accept_completed_finer_sampling() {
    for policy in [ProcessingQuality::Quality, ProcessingQuality::Speed] {
        let mut request = request();
        request.settings.parameters.processing_quality = policy;
        request.preview_scale = Scale::new(4).unwrap();
        assert!(request.accepts_scale(Scale::NATIVE, &metadata()).unwrap());
        assert!(request
            .accepts_scale(Scale::new(4).unwrap(), &metadata())
            .unwrap());
        assert!(!request
            .accepts_scale(Scale::new(8).unwrap(), &metadata())
            .unwrap());
    }
}

#[test]
fn camera_specific_smallest_preview_scale_remains_numeric() {
    let mut metadata = metadata();
    metadata.calibration.processing_version = None;
    metadata.record.family = foveonic::source::ProcessingFamily::Classic;
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA SD14".into());
    assert_eq!(
        camera_preview_scale(Scale::new(8).unwrap(), &metadata)
            .unwrap()
            .divisor(),
        4
    );
    assert_eq!(
        camera_preview_scale(Scale::new(2).unwrap(), &metadata)
            .unwrap()
            .divisor(),
        2
    );
}

#[test]
fn before_renditions_preserve_policy_and_resolved_scale() {
    for rendition in [Rendition::Camera, Rendition::Defaults] {
        let mut request = request();
        request.rendition = rendition;
        request.settings.parameters.processing_quality = ProcessingQuality::Speed;
        request.preview_scale = Scale::new(4).unwrap();
        assert_eq!(request.nominal_working_scale(), Scale::new(4).unwrap());
        assert!(request.uses_reduced_photo());
    }
}

#[test]
fn consumer_purpose_preserves_export_before_inspection_and_detail_precedence() {
    let mut r = request();
    assert_eq!(r.purpose(), Purpose::Current);
    r.detail = true;
    r.settings.parameters.preview_region = Some([100, 100, 400, 300]);
    assert_eq!(
        r.purpose(),
        Purpose::Current,
        "a patch differs by target, not purpose"
    );
    r.comparison = true;
    assert_eq!(r.purpose(), Purpose::Inspection("final".into(), true));
    r.output = "sensor.rgb".into();
    r.comparison = false;
    assert_eq!(r.purpose(), Purpose::Inspection("sensor.rgb".into(), false));
    r.rendition = Rendition::Camera;
    assert_eq!(r.purpose(), Purpose::Camera);
    r.rendition = Rendition::Defaults;
    assert_eq!(r.purpose(), Purpose::Defaults);
}

#[test]
fn output_resize_and_photographic_options_preserve_resolved_preview_grid() {
    let mut request = request();
    request.settings.parameters.output_size = Some([640, 480]);
    request.settings.recipe.rendering = foveonic::render::Rendering::Monochrome;
    request.settings.recipe.dehaze.amount = 35.;
    request.settings.recipe.photographic.tone_method =
        foveonic::render::PhotographicMethod::Universal;
    request.settings.recipe.photographic.base_response = foveonic::render::BaseResponse::Strong;
    for divisor in [2, 4, 8] {
        request.preview_scale = Scale::new(divisor).unwrap();
        assert!(request.uses_reduced_photo());
        assert_eq!(request.nominal_working_scale(), request.preview_scale);
    }
    request.detail = true;
    let mut settings = request.settings.clone();
    request.apply_preview(&mut settings, &metadata()).unwrap();
    assert_eq!(settings.parameters.output_size, None);
    assert_eq!(settings.parameters.working_scale, Scale::NATIVE);
}
