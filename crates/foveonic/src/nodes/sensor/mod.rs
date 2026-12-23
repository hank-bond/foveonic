//! Prepares and corrects original camera layers before rendering-specific reconstruction.

pub(crate) mod blue_mismatch;

pub(crate) mod areas;
pub(crate) mod banding;
pub(crate) mod blue_despeckle;
pub(crate) mod blue_refresh;
pub(crate) mod byte_mask;
pub(crate) mod calibrated_defects;
pub(crate) mod calibration;
pub(crate) mod camera_repair;
pub(crate) mod chroma_clusters;
pub(crate) mod chroma_repair;
pub(crate) mod clipping_layout;
pub(crate) mod color_field;
pub(crate) mod defect_set;
pub(crate) mod defringe;
pub(crate) mod despeckle;
pub(crate) mod estimated_iso;
pub(crate) mod fixed_point;
pub(crate) mod highlight;
pub(crate) mod highlight_restoration;
pub(crate) mod hlp_calibration;
pub(crate) mod layer_alignment;
pub(crate) mod layer_differences;
pub(crate) mod layer_offsets;
pub(crate) mod luma_cluster;
pub(crate) mod merrill_areas;
pub(crate) mod multiscale;
pub(crate) mod noise_model;
pub(crate) mod ordered_blue_repair;
pub(crate) mod phase_extraction;
pub(crate) mod phase_gain;
pub(crate) mod row_guard;
pub(crate) mod shield_noise;
pub(crate) mod signed_repair;
pub(crate) mod sparse_repair;
pub(crate) mod spatial_tables;

pub(crate) mod red_detail;
pub(crate) mod rgb_despeckle;

pub(crate) mod fppd;

pub(crate) mod blue_pattern;

pub(crate) mod column_gain;

pub(crate) mod dynamic_range;

pub(crate) mod pool;

pub(crate) struct Cells {
    triplets: bool,
}

impl crate::graph::contract::Kind for Cells {
    type Element = f32;
    fn data(self) -> crate::graph::DataType {
        if self.triplets {
            crate::graph::DataType::SensorLayers
        } else {
            crate::graph::DataType::PhaseCells
        }
    }
}
