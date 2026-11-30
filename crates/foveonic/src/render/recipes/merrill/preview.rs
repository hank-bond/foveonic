//! Prepares pooled calibrated sensor grids and frames the photograph on its whole cells.

use super::super::BuiltRecipe;
use crate::{
    color_space::ColorSpace,
    graph::{Graph, Operation},
    nodes::sensor::{calibration::EncodeParams, pool},
    render::{Scale, WorkingGrid},
    source::Result,
};

// The global reconstruction can shrink this grid to 3/8. Its four-pixel
// boundary and one-pixel bilateral support need ceil(5 * 8/3) working pixels.
// Aligning that support to the reconstruction lattice gives sixteen pixels.
const FILTER_HALO: u32 = (5_u32 * 8).div_ceil(3).div_ceil(8) * 8;

/// The image frame on a reduced grid: its cells, and its geometry once cut out.
#[derive(Clone, Copy)]
pub(super) struct ImageFrame {
    pub cells: [u32; 4],
    pub encode: EncodeParams,
    pub to_native: [[f64; 3]; 2],
}

pub(super) struct Grid {
    /// The image frame that RGB is cut to, when the recipe hands one over.
    pub image: Option<ImageFrame>,
    reduction: pool::Prepared,
    pub grid: WorkingGrid,
    native: EncodeParams,
    /// The photograph's whole cells on the stored samples. This grid counts
    /// cells from the sensor's first sample, so a photograph that starts or
    /// ends inside a cell gives up that part of a cell.
    window: [u32; 4],
    pub encode: EncodeParams,
}
impl Grid {
    /// Filter triplet layers onto the same covered sensor grid.
    pub fn append(&self, graph: &mut Graph, mut input: usize) -> Result<usize> {
        // Recovery and Compact despeckle share the same pooled sensor codes.
        if let Some(node) = graph.nodes.iter().find(|node| {
            matches!(&node.operation, Operation::ReduceLayers { prepared, .. }
                if prepared.key() == self.reduction.key())
                && node.inputs == [input]
        }) {
            return Ok(node.outputs[0]);
        }
        let scope = graph.outputs[input].cache_name();
        let data = graph.outputs[input].data;
        input = graph.add_scoped(
            Operation::ReduceLayers {
                prepared: self.reduction,
                data,
            },
            &[input],
            &format!("sensor-grid/{scope}/{}", self.grid.scale.divisor()),
        )?;
        graph.retain_as_sensor_data(input);
        Ok(input)
    }

    /// Retain noise controls on a smaller grid, using complete aligned processing tiles.
    pub fn noise(&self, mut params: crate::noise::Parameters) -> Result<crate::noise::Parameters> {
        let extent = self.reduction.output_extent();
        // Small previews fit one processing tile. Keeping the native 4×4 split
        // repeats large halos and can create fractional internal resampling grids.
        params.source[2..].fill(1);
        params.window = [0, 0, 1, 1];
        let divisor = self.grid.scale.divisor();
        params.sampling = [divisor, 32_u32.div_ceil(divisor).max(1), 0, 0];
        // One working-grid step spans d native steps. Keep the recursive mean's
        // flat-field decay distance in native pixels rather than preview pixels.
        params.filter[3] = params.filter[3].powf(divisor as f32);
        // The native-code signal mean is unchanged by pooling. Only coefficients
        // representing its independent sensor noise change: layer models are
        // variances, while the luminance diffusion polynomial is a sigma.
        let noise_std = pool::independent_noise_std(self.grid.scale);
        for coefficient in params.model.iter_mut().flatten() {
            *coefficient *= noise_std * noise_std;
        }
        for coefficient in &mut params.mono[..3] {
            *coefficient *= noise_std;
        }
        // Tile projection still blends five working pixels at its boundary.
        params.tile[2] = (params.tile[2].div_ceil(divisor) + 5).max(8).div_ceil(8) * 8;
        params.tile[3] = (params.tile[3].div_ceil(divisor) | 1).max(3);
        params.geometry[0] = params.geometry[0].div_ceil(divisor).max(1);
        params.geometry[1] = params.geometry[1].div_ceil(divisor).max(1);
        params.geometry[2] = (params.geometry[2].div_ceil(divisor) | 1).max(1);
        params.column[1] = ((params.column[1] as u32).div_ceil(divisor) | 1).max(3) as f32;
        params.column[2] = (params.column[2] as u32).div_ceil(divisor).max(1) as f32;
        params.area = self.grid.filter_bounds(params.area);
        params.column_area = self.grid.filter_bounds(params.column_area);
        for (axis, length) in extent.into_iter().enumerate() {
            let tiles = params.source[axis + 2];
            if tiles == 0 || !length.is_multiple_of(tiles) {
                return Err("reduced noise grid requires complete processing tiles".into());
            }
            params.source[axis] = length;
            params.tile[axis] = length / tiles + 2 * params.tile[2];
        }
        params.region = [0, 0, extent[0], extent[1]];
        params.input_bounds = params.region;
        if let Err(error) = params.reduced_tile_extent() {
            return Err(format!(
                "{error}: preview source {:?}, tile {:?}, scale {:?}",
                params.source, params.tile, params.reduction
            )
            .into());
        }
        Ok(params)
    }

    pub fn new(
        mut encode: EncodeParams,
        output_size: Option<[u32; 2]>,
        quality: Scale,
    ) -> Result<Self> {
        let native = encode;
        let grid = WorkingGrid::new([encode.source[0], encode.source[1]], quality, 8)?
            .with_halo(FILTER_HALO)?;
        let divisor = quality.divisor();
        if quality.is_native() {
            return Err("sensor reduction requires a reduced working scale".into());
        }
        let reduction = pool::Prepared::new(grid.native, divisor, pool::Signal::Rgb)?
            .with_extent(grid.extent)?
            .with_working_scale(quality)
            .with_origin(grid.origin);
        let extent = reduction.output_extent();
        encode.source[..2].copy_from_slice(&extent);
        let window = quality.snap(native.crop);
        if window[0] >= window[2] || window[1] >= window[3] {
            return Err("working scale leaves no whole cell of the photograph".into());
        }
        encode.crop = grid.bounds(window);
        let cells = [
            encode.crop[2] - encode.crop[0],
            encode.crop[3] - encode.crop[1],
        ];
        let shown = if matches!(native.source[2], 90 | 270) {
            [cells[1], cells[0]]
        } else {
            cells
        };
        encode.output[..2].copy_from_slice(&output_size.unwrap_or(shown));
        Ok(Self {
            image: None,
            reduction,
            grid,
            native,
            window,
            encode,
        })
    }

    /// Cut later RGB to the whole cells of the native image frame. They
    /// contain the photograph's whole cells, since the frame contains it.
    pub fn with_image_frame(mut self, frame: [u32; 4]) -> Self {
        let divisor = self.grid.scale.divisor();
        let [x, y] = self.grid.origin;
        let photograph = self.encode.crop;
        let cells = [
            frame[0].div_ceil(divisor) + x,
            frame[1].div_ceil(divisor) + y,
            frame[2] / divisor + x,
            frame[3] / divisor + y,
        ];
        let mut encode = self.encode;
        encode.source[..2].copy_from_slice(&[cells[2] - cells[0], cells[3] - cells[1]]);
        encode.crop = std::array::from_fn(|edge| photograph[edge] - cells[edge % 2]);
        let mut to_native = self.grid.native_mapping();
        to_native[0][2] += to_native[0][0] * f64::from(cells[0]);
        to_native[1][2] += to_native[1][1] * f64::from(cells[1]);
        self.image = Some(ImageFrame {
            cells,
            encode,
            to_native,
        });
        self
    }

    /// Resize the photograph's cells when the request names a size of its
    /// own. Otherwise the cells are the reduced image.
    pub fn frame(&self, recipe: &mut BuiltRecipe, space: ColorSpace) -> Result<()> {
        let mut output = [self.encode.output[0], self.encode.output[1]];
        if matches!(self.native.source[2], 90 | 270) {
            output.swap(0, 1);
        }
        recipe.resize(output, self.window, space)
    }
}

#[cfg(test)]
#[path = "preview_test.rs"]
mod tests;
