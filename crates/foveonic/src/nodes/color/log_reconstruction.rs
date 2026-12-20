//! Reconstructs signed RGB from guided log residuals with caller-selected filtering controls.
//!
//! Pixel work uses Float32, including compensated edge statistics where the reference
//! implementation uses Float64. Zero gradient variance uses a finite limiting sigmoid input.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Zeroed, LinearCodeRgb,
            NormalizedCodeRgb, Out, PreparedNode, Run, Scratch,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::log_reconstruction);
}

// Log signal uses a recovered quantized inverse-exponential table. Keep its
// literal scale identical to the shader, rather than recomputing it from ln(2).
const LOG_TABLE_LEN: usize = 245760;
const LOG_CODE_SCALE: f32 = 23637.115;
const SIGNAL_CODE_UNIT: f32 = 4096.;

/// Required output normalization, also used when spatial reconstruction is bypassed.
/// The reference finalizer caps the matrix response before applying digital gain.
pub(crate) fn output_gain(matrix_green_sum: f32, digital_gain: f32) -> f32 {
    matrix_green_sum.min(7.) * digital_gain
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
    extra: [f32; 4],
}
#[derive(Clone)]
pub struct Prepared {
    pub(crate) extent: [u32; 2],
    native_extent: [u32; 2],
    scale: crate::render::Scale,
    /// 0..=2: image-size-relative decay proportions for reference, edge reference,
    /// and edge-guided image filtering. 3: dimensionless edge locality.
    /// 4: sigmoid offset. 5..=6: dimensionless sigmoid slopes for the two guides.
    /// 7: normalized edge-map power. 8: color matrix green-row gain.
    /// 9: digital gain. The last two determine Q12 reconstruction strength.
    pub(crate) controls: [f32; 10],
    tables: Shared<f32>,
    range: u32,
}
impl Prepared {
    pub(crate) fn new(extent: [u32; 2], controls: [f32; 10]) -> Result<Self> {
        if extent.iter().any(|v| *v < 4)
            || controls.iter().any(|v| !v.is_finite())
            || controls[..4].iter().any(|v| *v <= 0.)
            || controls[9] <= 0.
        {
            return Err("invalid log reconstruction controls".into());
        }
        let range = 24000_u32.min(((9000. / controls[9]) * 4.) as u32);
        if range < 2 {
            return Err("log reconstruction range is empty".into());
        }
        let mut tables = Vec::with_capacity(range as usize * 3 + LOG_TABLE_LEN);
        tables.extend((0..range).map(|i| (i as f32 / range as f32).powf(controls[7])));
        tables.extend((0..range).map(|i| (i as f32 / range as f32 + 1e-12).ln()));
        tables.extend((0..LOG_TABLE_LEN).map(|i| {
            let x = (-(i as f32) / LOG_CODE_SCALE).exp() * range as f32;
            (x * 2.) as i32 as f32
        }));
        tables.extend((0..range).map(|i| (i as f32 / range as f32).powf(0.2)));
        Ok(Self {
            extent,
            native_extent: extent,
            scale: crate::render::Scale::NATIVE,
            controls,
            tables: tables.into(),
            range,
        })
    }
    /// Allocation padding supplies context; decay distances remain measured
    /// over the unpadded native sensor in physical pixel units.
    pub(crate) fn on_grid(mut self, grid: crate::render::WorkingGrid) -> Result<Self> {
        if grid.extent.iter().any(|v| *v < 4) {
            return Err("log reconstruction grid is too small".into());
        }
        self.extent = grid.extent;
        self.scale = grid.scale;
        Ok(self)
    }
    fn params(
        &self,
        extent: [u32; 2],
        channels: u32,
        flags: u32,
        decay: f32,
        slope: f32,
    ) -> Params {
        Params {
            shape: [extent[0], extent[1], channels, flags],
            controls: [decay, self.controls[3], self.controls[4], slope],
            extra: [
                self.range as f32,
                (output_gain(self.controls[8], self.controls[9]) * SIGNAL_CODE_UNIT) as i32 as f32,
                0.,
                0.,
            ],
        }
    }
    fn decay(&self, index: usize) -> f32 {
        let native_span =
            (u64::from(self.native_extent[0]) + u64::from(self.native_extent[1])) >> 2;
        1. / (std::f32::consts::LN_2 / (native_span as f32 * self.controls[index])
            * self.scale.divisor() as f32)
            .exp()
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.extent);
        visitor.scalar(&self.native_extent);
        visitor.scalar(&self.scale.divisor());
        visitor.scalar(&self.controls);
        visitor.shared(&self.tables);
    }
}

pub(crate) struct Ports {
    pub original: In<Self, NormalizedCodeRgb>,
    pub filtered: In<Self, CalibratedLayers>,
    pub output: Out<Self, LinearCodeRgb>,
}

fn recursive(
    ctx: &mut Run<Ports>,
    input: &Scratch<f32>,
    guide: &Scratch<f32>,
    params: Params,
    output: &mut Scratch<f32>,
    scratch: &mut Scratch<f32>,
) -> Result<()> {
    let rows = [params.shape[1], 1];
    let params = ctx.uniform(&params)?;
    shader::Forward {
        source: input.read(),
        reference: guide.read(),
        params: &params,
        scratch: scratch.write(),
    }
    .dispatch_over(ctx.gpu, rows);
    shader::Backward {
        source: input.read(),
        reference: guide.read(),
        params: &params,
        destination: output.write(),
        scratch: scratch.read(),
    }
    .dispatch_over(ctx.gpu, rows);
    Ok(())
}

impl Prepared {
    fn edge(&self, ctx: &mut Run<Ports>, input: &Scratch<f32>, slope: f32) -> Result<Scratch<f32>> {
        let rows = [ctx.extent[1], 1];
        let mut gradient = ctx.scratch_plane("RGB gradient", Zeroed)?;
        let mut stats = ctx
            .scratch_plane_over::<[f32; 4]>("Compensated gradient row statistics", Zeroed, rows)?
            .flatten();
        let mut guide = ctx.scratch_plane("Sigmoid edge guidance", Zeroed)?;
        let mut deviation = ctx
            .scratch_plane_over::<[f32; 4]>("Gradient standard deviation", Zeroed, [1, 1])?
            .flatten();
        let params = &ctx.uniform(&self.params(ctx.extent, 3, 0, 0., slope))?;
        shader::Gradient {
            source: input.read(),
            params,
            destination: gradient.write(),
        }
        .dispatch(ctx);
        shader::RowStatistics {
            source: gradient.read(),
            params,
            statistics: stats.write(),
        }
        .dispatch_over(ctx.gpu, rows);
        shader::ReduceStatistics {
            params,
            destination: deviation.write(),
            statistics: stats.read(),
        }
        .dispatch_over(ctx.gpu, [1, 1]);
        shader::EdgeGuide {
            source: gradient.read(),
            params,
            destination: guide.write(),
            statistics: deviation.read(),
        }
        .dispatch(ctx);
        Ok(guide)
    }
}

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<LinearCodeRgb>;

    fn node_label(&self) -> &'static str {
        "submit logarithmic guided reconstruction"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent);
        Ports {
            original: b.input(NormalizedCodeRgb, SupportRule::Global, Window::Whole),
            filtered: b.input(CalibratedLayers, SupportRule::Global, Window::Whole),
            output: b.output("reconstruction.codes", LinearCodeRgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        const GUIDED: u32 = 1;
        const SKIP_LAST_ROW: u32 = 2;
        const TRANSPOSE_GUIDE: u32 = 4;

        let [w, h] = ctx.extent;
        let source = ctx.read(ports.original).binding();
        let reference = ctx.read(ports.filtered).binding();
        let tables = ctx.upload_table("Log reconstruction numerical tables", &self.tables)?;
        let tables = tables.binding();
        let params = &ctx.uniform(&self.params(ctx.extent, 3, 0, 0., 0.))?;
        let mut power = ctx
            .scratch_plane::<[f32; 3]>("Power-domain reference RGB", Zeroed)?
            .flatten();
        let mut residual = ctx
            .scratch_plane::<[f32; 3]>("Log RGB residual", Zeroed)?
            .flatten();
        shader::Prepare {
            source,
            reference,
            params,
            tables,
            destination: power.write(),
            guidance: residual.write(),
        }
        .dispatch(ctx);
        let first = self.edge(ctx, &power, self.controls[5])?;
        let mut scratch = ctx
            .scratch_plane::<[f32; 4]>("Recursive forward sums and weights", Zeroed)?
            .flatten();
        let mut rgb = ctx
            .scratch_plane::<[f32; 3]>("Recursive filtered transpose", Zeroed)?
            .flatten();

        // The first transpose leaves zeros in the last column. Writing the second
        // back into power preserves its original samples in that column.
        let decay = self.decay(0);
        recursive(
            ctx,
            &power,
            &first,
            self.params([w, h], 3, SKIP_LAST_ROW, decay, 0.),
            &mut rgb,
            &mut scratch,
        )?;
        recursive(
            ctx,
            &rgb,
            &first,
            self.params([h, w], 3, SKIP_LAST_ROW, decay, 0.),
            &mut power,
            &mut scratch,
        )?;
        let second = self.edge(ctx, &power, self.controls[6])?;
        let mut guide = ctx.scratch_plane("Combined edge guidance", Zeroed)?;
        shader::Combine {
            source: first.read(),
            reference: second.read(),
            params,
            destination: guide.write(),
        }
        .dispatch(ctx);
        drop((power, first, second));

        let decay = self.decay(2);
        recursive(
            ctx,
            &residual,
            &guide,
            self.params([w, h], 3, GUIDED, decay, 0.),
            &mut rgb,
            &mut scratch,
        )?;
        recursive(
            ctx,
            &rgb,
            &guide,
            self.params([h, w], 3, GUIDED | TRANSPOSE_GUIDE, decay, 0.),
            &mut residual,
            &mut scratch,
        )?;
        drop(rgb);

        let decay = self.decay(1);
        let mut transposed = ctx.scratch_plane("Transposed edge guidance", Zeroed)?;
        let mut smooth = ctx.scratch_plane("Smoothed edge guidance", Zeroed)?;
        recursive(
            ctx,
            &guide,
            &guide,
            self.params([w, h], 1, 0, decay, 0.),
            &mut transposed,
            &mut scratch,
        )?;
        recursive(
            ctx,
            &transposed,
            &guide,
            self.params([h, w], 1, 0, decay, 0.),
            &mut smooth,
            &mut scratch,
        )?;
        drop((scratch, guide, transposed));
        let mut output = ctx.zeroed(ports.output, "Log-residual reconstructed signed RGB")?;
        shader::Finalize {
            source,
            reference,
            params,
            tables,
            destination: output.binding(),
            guidance: smooth.read(),
            scratch: residual.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "log_reconstruction_test.rs"]
mod tests;
