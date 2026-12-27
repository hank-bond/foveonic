//! Shares complete render requests and optional output-grid checks between timing and resource probes.

use foveonic::{
    image::Shown,
    profile::RenderSettingsSnapshot,
    render::{ProcessingQuality, RenderRequest, Scale},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Deserialize, Serialize)]
pub struct Request {
    pub source: PathBuf,
    pub output: String,
    #[serde(rename = "settings_snapshot", with = "snapshot")]
    pub settings: RenderRequest,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_grid: Option<Grid>,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct Grid {
    scale: Scale,
    quality: ProcessingQuality,
    region: Option<[u32; 4]>,
    storage_extent: [u32; 2],
    view_extent: [u32; 2],
}

impl From<&dyn Shown> for Grid {
    fn from(image: &dyn Shown) -> Self {
        Self {
            scale: image.settings().parameters.working_scale,
            quality: image.settings().parameters.processing_quality,
            region: image.settings().parameters.preview_region,
            storage_extent: image.description().extent,
            view_extent: image.view().extent,
        }
    }
}

mod snapshot {
    use super::*;

    pub fn serialize<S: serde::Serializer>(
        settings: &RenderRequest,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        RenderSettingsSnapshot::from(settings).serialize(serializer)
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<RenderRequest, D::Error> {
        Ok(RenderSettingsSnapshot::deserialize(deserializer)?.into_settings())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use foveonic::render::RenderParameters;

    #[test]
    fn replay_preserves_transient_settings_and_rejects_a_legacy_recipe() {
        let settings = RenderRequest {
            parameters: RenderParameters {
                working_scale: Scale::new(4).unwrap(),
                processing_quality: ProcessingQuality::Speed,
                ..Default::default()
            },
            ..Default::default()
        };
        let input = serde_json::json!({"source":"leaves.x3f","output":"final",
            "settings_snapshot":RenderSettingsSnapshot::from(&settings)});
        let request: Request = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(request.settings, settings);
        assert_eq!(serde_json::to_value(&request).unwrap(), input);

        let legacy =
            serde_json::json!({"label":"quarter","source":"leaves.x3f","settings":settings.recipe});
        assert!(serde_json::from_value::<Request>(legacy).is_err());
    }
}
