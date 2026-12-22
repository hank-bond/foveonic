//! Owns color noise preparation, reconstruction, and camera color conditioning.

use crate::graph::contract::{Image, Kind, ReadBinding, Scratch, WriteBinding};

pub(crate) mod sector_color;

pub(crate) mod color_dq;
pub(crate) mod color_mode;
pub(crate) mod matrix;
pub mod noise;
pub(crate) mod pattern;
pub(crate) mod pyramid_resample;
pub(crate) mod raw_color_blend;
pub(crate) mod reconstruction;
pub(crate) mod rgb_prefilter;
pub(crate) mod texture;
pub(crate) mod two_scale_noise;
pub(crate) mod uv_repair;

pub(crate) mod chroma;
pub(crate) mod highlight_stream;

pub(crate) mod directional_banding;
pub(crate) mod log_reconstruction;

pub(crate) mod range_reconstruction;

pub(crate) mod weighted_white_balance;

pub(crate) mod code_gain;

pub(crate) mod blue_guided_reconstruct;

pub(crate) mod packed_lab;

pub(crate) mod residual_finish;

pub(crate) mod spatial_color_gain;

pub(crate) mod cell_gain;

pub(crate) mod histogram_bilateral;
pub(crate) mod purple_fringe;
pub(crate) mod scalar_bilateral;

pub(crate) mod chromatic_ratio;

pub(crate) mod neighborhood_decorrelate;

pub(crate) mod channel_noise;

pub(crate) mod extract_blue;

/// A filter can work directly in an output image or in a private plane.
trait FilterTarget {
    fn read(&self) -> ReadBinding<'_, f32>;
    fn write(&mut self) -> WriteBinding<'_, f32>;
}
impl FilterTarget for Scratch<f32> {
    fn read(&self) -> ReadBinding<'_, f32> {
        self.read()
    }
    fn write(&mut self) -> WriteBinding<'_, f32> {
        self.write()
    }
}
impl<T: Kind<Element = f32>> FilterTarget for Image<T> {
    fn read(&self) -> ReadBinding<'_, f32> {
        self.read()
    }
    fn write(&mut self) -> WriteBinding<'_, f32> {
        self.binding()
    }
}
