//! Pools the photograph's corrected signed sensor codes into whole cells for reduced Classic renders.

use super::super::BuiltRecipe;
use crate::{
    color_space::ColorSpace,
    graph::{Graph, Operation},
    nodes::sensor::{calibration::EncodeParams, pool},
    render::{Scale, WorkingGrid},
    source::Result,
};

pub(super) struct Grid {
    native: EncodeParams,
    /// The photograph's whole cells on the stored samples, counted from its
    /// first sample. Samples past the last whole cell are left out.
    window: [u32; 4],
    pub encode: EncodeParams,
    pub grid: WorkingGrid,
    pub divisor: u32,
}
impl Grid {
    pub fn new(
        mut encode: EncodeParams,
        scale: Scale,
        output_size: Option<[u32; 2]>,
        halo: u32,
    ) -> Result<Self> {
        let native = encode;
        let divisor = scale.divisor();
        let [left, top, right, bottom] = native.crop;
        let cells = [(right - left) / divisor, (bottom - top) / divisor];
        if cells.contains(&0) {
            return Err("working scale leaves no whole cell of the photograph".into());
        }
        let size = cells.map(|count| count * divisor);
        let grid = WorkingGrid::new(size, scale, 8)?.with_halo(halo)?;
        encode.source[..2].copy_from_slice(&grid.extent);
        encode.crop = grid.bounds([0, 0, size[0], size[1]]);
        let shown = if matches!(native.source[2], 90 | 270) {
            [cells[1], cells[0]]
        } else {
            cells
        };
        encode.output[..2].copy_from_slice(&output_size.unwrap_or(shown));
        Ok(Self {
            native,
            window: [left, top, left + size[0], top + size[1]],
            encode,
            grid,
            divisor,
        })
    }

    pub fn extent(&self) -> [u32; 2] {
        [self.encode.source[0], self.encode.source[1]]
    }

    /// Working sample indices to stored sample indices.
    pub fn to_native(&self) -> [[f64; 3]; 2] {
        let mut mapping = self.grid.native_mapping();
        mapping[0][2] += f64::from(self.window[0]);
        mapping[1][2] += f64::from(self.window[1]);
        mapping
    }

    pub fn append(&self, graph: &mut Graph, mut input: usize) -> Result<usize> {
        let scope = graph.outputs[input].cache_name();
        let prepared = pool::Prepared::window(
            [self.native.source[0], self.native.source[1]],
            self.window,
            self.divisor,
            pool::Signal::Rgb,
        )?
        .with_signed_codes()
        .with_extent(self.grid.extent)?
        .with_origin(self.grid.origin)
        .with_working_scale(self.grid.scale);
        input = graph.add_scoped(
            Operation::ReduceLayers {
                prepared,
                data: crate::graph::DataType::CalibratedLayers,
            },
            &[input],
            &format!("sensor-grid/{scope}/{}", self.divisor),
        )?;
        graph.retain_as_sensor_data(input);
        Ok(input)
    }

    /// Resize the photograph's cells when the request names a size of its
    /// own. Otherwise the cells are the reduced image.
    pub fn frame(&self, recipe: &mut BuiltRecipe) -> Result<()> {
        let mut output = [self.encode.output[0], self.encode.output[1]];
        if matches!(self.native.source[2], 90 | 270) {
            output.swap(0, 1);
        }
        recipe.resize(output, self.window, ColorSpace::ProPhotoRgb)
    }
}

#[cfg(test)]
#[path = "preview_test.rs"]
mod tests;
