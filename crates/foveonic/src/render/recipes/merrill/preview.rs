//! Prepares pooled calibrated sensor grids and frames the photograph on its whole cells.

use crate::{
    graph::{
        contract::{Kind, OutputId, PreparedNode},
        Graph, Operation,
    },
    nodes::sensor::{calibration::EncodeParams, pool},
    render::{Scale, WorkingGrid},
    source::Result,
};

// The global reconstruction can shrink this grid to 3/8. Its four-pixel
// boundary and one-pixel bilateral support need ceil(5 * 8/3) working pixels.
// Aligning that support to the reconstruction lattice gives sixteen pixels.
const FILTER_HALO: u32 = (5_u32 * 8).div_ceil(3).div_ceil(8) * 8;

pub(super) struct Grid {
    /// The image frame's whole cells, which RGB is cut to when the recipe hands one over.
    pub frame_cells: Option<[u32; 4]>,
    reduction: pool::Prepared,
    pub grid: WorkingGrid,
    pub encode: EncodeParams,
}
impl Grid {
    /// Filter triplet layers onto the same covered sensor grid.
    pub fn append<T: Kind>(
        &self,
        graph: &mut Graph,
        input: OutputId<T>,
        kind: T,
    ) -> Result<OutputId<T>> {
        let input = input.index();
        // Recovery and Compact despeckle share the same pooled sensor codes.
        for node in &graph.nodes {
            let Operation::ReduceLayers(pool) = &node.operation else {
                continue;
            };
            if pool.grid().key() == self.reduction.key() && node.inputs == [input] {
                let slot = pool.handles().image.output().slot();
                return graph.output_id(node.outputs[slot], kind);
            }
        }
        let scope = graph.outputs[input].cache_name();
        let data = graph.outputs[input].data;
        let pooled = graph.connect(
            self.reduction.layers(data)?,
            &format!("sensor-grid/{scope}/{}", self.grid.scale.divisor()),
            |p| Ok([p.image.input().from(input)]),
        )?;
        let output = pooled.id(pooled.ports.image.output())?.index();
        graph.retain_as_sensor_data(output);
        graph.output_id(output, kind)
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
        params.filtering[3] = params.filtering[3].powf(divisor as f32);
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

    pub fn new(mut encode: EncodeParams, quality: Scale) -> Result<Self> {
        let native = encode;
        let grid = WorkingGrid::new([encode.source[0], encode.source[1]], quality, 8)?
            .with_halo(FILTER_HALO)?;
        let divisor = quality.divisor();
        if quality.is_native() {
            return Err("sensor reduction requires a reduced working scale".into());
        }
        let reduction = pool::Prepared::new(grid.native, divisor, quality, pool::Signal::Rgb)?
            .with_extent(grid.extent)?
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
        encode.output[..2].copy_from_slice(&shown);
        Ok(Self {
            frame_cells: None,
            reduction,
            grid,
            encode,
        })
    }

    /// Cut later RGB to the whole cells of the native image frame. They
    /// contain the photograph's whole cells, since the frame contains it.
    pub fn with_image_frame(mut self, frame: [u32; 4]) -> Self {
        let divisor = self.grid.scale.divisor();
        let [x, y] = self.grid.origin;
        self.frame_cells = Some([
            frame[0].div_ceil(divisor) + x,
            frame[1].div_ceil(divisor) + y,
            frame[2] / divisor + x,
            frame[3] / divisor + y,
        ]);
        self
    }
}

#[cfg(test)]
#[path = "preview_test.rs"]
mod tests;
