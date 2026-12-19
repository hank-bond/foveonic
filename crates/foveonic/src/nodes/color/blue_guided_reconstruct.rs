//! Reconstructs code RGB from color histories and blue at matching or doubled output resolution.
//!
//! Signed guide values retain the reference signed16 wrap in Float32 storage.
//! GPU chroma-gate exponentiation can differ from native expf by one gain ULP;
//! whole-frame comparisons measure the resulting integer-code error explicitly.
//! The doubled route's physical margins use the nonnegative resized guide and
//! unit residual, independently of native allocation aliases.
use crate::gpu::shader::color::blue_guided_reconstruct as shader;
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In, LuminanceRatio, NodeIdentity, Out,
            PreparedNode, Run, Sensor, UnsignedCodeRgb,
        },
        SupportRule::Global,
        Window::Whole,
    },
    profile::Profile,
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;
use std::sync::Arc;

// Kept in the parameter key so same-size and doubled reconstruction never alias.
// Shader entry points are selected on the host. The flag is not a camera mode.
const SAME_SIZE_OUTPUT: f32 = 1.;
const NATIVE_SIZE_OUTPUT: f32 = 2.;
// Minimum accepted low-resolution side for the 5×5 reconstruction neighborhood.
const MIN_SIDE: u32 = 6;
// Four output pixels per input cell, with three Float32 components per output.
const OUTPUT_COMPONENTS_PER_CELL: u32 = 4 * 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    /// Chroma suppression, adaptive range flag, reserved, same-size-output flag.
    controls: [f32; 4],
    noise: [f32; 4],
    noise_low: [f32; 4],
}

mod layout {
    use super::Params;
    crate::gpu::bindings!(color::blue_guided_reconstruct);
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    spatial: Shared<[f32; 2]>,
    blue_filter: Option<BlueFilter>,
}

#[derive(Clone, Debug)]
enum BlueFilter {
    Histogram(super::histogram_bilateral::Prepared),
    Scalar(super::scalar_bilateral::Prepared),
}
impl BlueFilter {
    fn with_extent(self, extent: [u32; 2]) -> Result<Self> {
        Ok(match self {
            Self::Histogram(filter) => Self::Histogram(filter.with_extent(extent)?),
            Self::Scalar(filter) => Self::Scalar(filter.with_extent(extent)?),
        })
    }
    fn apply(&self, gpu: &Context, input: &ReadGuard, profile: &mut Profile) -> Result<ReadGuard> {
        match self {
            Self::Histogram(filter) => {
                super::histogram_bilateral::apply(gpu, input, filter, profile)
            }
            Self::Scalar(filter) => super::scalar_bilateral::apply(gpu, input, filter, profile),
        }
    }
}
impl Prepared {
    pub(crate) fn new(
        extent: [u32; 2],
        suppression: f32,
        noise: [f64; 3],
        blue_filter: Option<super::histogram_bilateral::Prepared>,
    ) -> Result<Self> {
        let [w, h] = extent;
        if w < MIN_SIDE
            || h < MIN_SIDE
            || u64::from(w) * u64::from(h)
                > u64::from(u32::MAX) / u64::from(OUTPUT_COMPONENTS_PER_CELL)
            || !suppression.is_finite()
            || !(0. ..=1.).contains(&suppression)
            || blue_filter
                .as_ref()
                .is_some_and(|filter| filter.extent() != [w * 2, h * 2])
            || noise
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite() || *v < 0.)
        {
            return Err("invalid blue-guided reconstruction controls".into());
        }
        let mut spatial = vec![];
        for (px, py) in [(false, false), (false, true), (true, false), (true, true)] {
            for y in -2..=2 {
                for x in -2..=2 {
                    let dx = x as f64 + if px { -0.25 } else { 0.25 };
                    let dy = y as f64 + if py { -0.25 } else { 0.25 };
                    let distance = dx.hypot(dy) as f32;
                    spatial.push([distance, (-distance).exp()]);
                }
            }
        }
        Ok(Self {
            params: Params {
                shape: [w, h, w * 2, h * 2],
                controls: [suppression, 0., 0., 0.],
                noise: [noise[0] as f32, noise[1] as f32, noise[2] as f32, 0.],
                noise_low: [
                    (noise[0] - f64::from(noise[0] as f32)) as f32,
                    (noise[1] - f64::from(noise[1] as f32)) as f32,
                    (noise[2] - f64::from(noise[2] as f32)) as f32,
                    0.,
                ],
            },
            spatial: spatial.into(),
            blue_filter: blue_filter.map(BlueFilter::Histogram),
        })
    }
    /// Average the doubled blue plane onto the color grid, then derive its
    /// residual against the guide and pack the existing color without upsampling.
    pub(crate) fn same_size(
        extent: [u32; 2],
        noise: [f64; 3],
        filter: Option<super::histogram_bilateral::Prepared>,
    ) -> Result<Self> {
        if filter
            .as_ref()
            .is_some_and(|filter| filter.extent() != extent)
        {
            return Err("same-size reconstruction filter geometry mismatch".into());
        }
        let mut value = Self::new(extent, 0., noise, None)?;
        value.params.controls[3] = SAME_SIZE_OUTPUT;
        value.blue_filter = filter.map(BlueFilter::Histogram);
        Ok(value)
    }
    /// Reconstruct from RGB and blue recorded on the same physical grid.
    pub(crate) fn native_size(
        extent: [u32; 2],
        noise: [f64; 3],
        filter: Option<super::scalar_bilateral::Prepared>,
    ) -> Result<Self> {
        if filter.as_ref().is_some_and(|f| f.extent() != extent) {
            return Err("native reconstruction filter extent mismatch".into());
        }
        let mut value = Self::same_size(extent, noise, None)?;
        value.params.controls[3] = NATIVE_SIZE_OUTPUT;
        value.blue_filter = filter.map(BlueFilter::Scalar);
        Ok(value)
    }
    pub(crate) fn with_adaptive_range(mut self, enabled: bool) -> Self {
        self.params.controls[1] = f32::from(u8::from(enabled));
        self
    }
    pub(crate) fn output_extent(&self) -> [u32; 2] {
        if !self.doubles_output() {
            self.extent()
        } else {
            self.extent().map(|v| v * 2)
        }
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn blue_extent(&self) -> [u32; 2] {
        if self.params.controls[3] == NATIVE_SIZE_OUTPUT {
            self.extent()
        } else {
            self.extent().map(|v| v * 2)
        }
    }
    pub(crate) fn doubles_output(&self) -> bool {
        self.params.controls[3] == 0.
    }
    pub(crate) fn with_extent(mut self, extent: [u32; 2]) -> Result<Self> {
        if extent.iter().any(|&v| v < MIN_SIDE)
            || u64::from(extent[0]) * u64::from(extent[1])
                > u64::from(u32::MAX) / u64::from(OUTPUT_COMPONENTS_PER_CELL)
        {
            return Err("invalid regional reconstruction extent".into());
        }
        self.params.shape = [extent[0], extent[1], extent[0] * 2, extent[1] * 2];
        let output_extent = self.output_extent();
        self.blue_filter = self
            .blue_filter
            .map(|f| f.with_extent(output_extent))
            .transpose()?;
        Ok(self)
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        let key = Key::pod(&self.params).with_shared(&self.spatial);
        match &self.blue_filter {
            Some(BlueFilter::Histogram(filter)) => key.with(&1_u32).join(filter.key()),
            Some(BlueFilter::Scalar(filter)) => key.with(&2_u32).join(filter.key()),
            None => key.with(&0_u32),
        }
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |p, bytes| {
            p.spatial.account(bytes);
            match &p.blue_filter {
                Some(BlueFilter::Histogram(filter)) => filter.account(bytes),
                Some(BlueFilter::Scalar(filter)) => filter.account(bytes),
                None => {}
            }
        });
        Some(())
    }
}

pub(crate) struct Ports {
    pub guide: In<Self, Sensor>,
    pub preprocessed: In<Self, Sensor>,
    pub color: In<Self, Sensor>,
    pub blue: In<Self, CorrectedSensorBlue>,
    pub rgb: Out<Self, UnsignedCodeRgb>,
    pub residual: Out<Self, LuminanceRatio>,
}

impl PreparedNode for Arc<Prepared> {
    type Ports = Ports;
    type Output = (Image<UnsignedCodeRgb>, Image<LuminanceRatio>);

    fn node_label(&self) -> &'static str {
        if self.doubles_output() {
            "reconstruct full-resolution color"
        } else {
            "reconstruct same-resolution color"
        }
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let grid = Fixed(self.output_extent());
        Ports {
            guide: b.input(Sensor, Global, Whole),
            preprocessed: b.input(Sensor, Global, Whole),
            color: b.input(Sensor, Global, Whole),
            blue: b.input(CorrectedSensorBlue, Global, Whole),
            rgb: b.output("reconstruction.rgb", UnsignedCodeRgb, grid),
            residual: b.output("reconstruction.residual", LuminanceRatio, grid),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let guide = ctx.read(ports.guide);
        let preprocessed = ctx.read(ports.preprocessed);
        let color = ctx.read(ports.color);
        let blue = ctx.read(ports.blue);
        if !guide.matches_grid(Sensor, self.extent())
            || !preprocessed.matches_grid(Sensor, self.extent())
            || !color.matches_grid(Sensor, self.extent())
            || !blue.matches_grid(CorrectedSensorBlue, self.blue_extent())
        {
            return Err(
                "blue-guided reconstruction input extents do not match its sampling grid".into(),
            );
        }
        let guide = guide.buffer();
        let color = color.buffer();
        let blue = blue.buffer();
        if !self.doubles_output() {
            return self.same_grid(ctx, guide, color, blue, ports.rgb, ports.residual);
        }
        let [w, h] = self.extent();
        let groups = self.output_extent().map(|n| n.div_ceil(8));
        let gpu = ctx.gpu;
        let uniform = gpu.uniform(&self.params)?;
        let spatial = gpu.upload("Quarter-cell spatial weights", &self.spatial)?;
        // Two words per sample at half width occupy exactly one full RGB plane.
        let mut rgb = ctx.output(ports.rgb)?;
        let mut signed = gpu.output_storage("Signed code guide", rgb.buffer().size())?;
        let mut repaired = gpu.output_storage("Blue outlier correction", blue.size())?;
        let mut trace = gpu.trace(
            ctx.profile.mode.gpu(),
            if self.blue_filter.is_some() { 3 } else { 4 },
        );
        gpu.dispatch(
            shader::BLUE_GUIDE_VERTICAL,
            &mut [
                (0, Read(&uniform)),
                (1, Read(preprocessed.buffer())),
                (5, Write(rgb.write())),
            ],
            [w.div_ceil(8), (h * 2).div_ceil(8)],
            &mut trace,
        );
        gpu.dispatch(
            shader::BLUE_OUTLIERS,
            &mut [
                (0, Read(&uniform)),
                (4, Read(blue)),
                (7, Write(repaired.write())),
            ],
            groups,
            &mut trace,
        );
        gpu.dispatch(
            shader::BLUE_GUIDE_HORIZONTAL,
            &mut [
                (0, Read(&uniform)),
                (4, Read(&repaired)),
                (5, Read(rgb.buffer())),
                (6, Write(signed.write())),
            ],
            groups,
            &mut trace,
        );
        // Filtering affects only the residual. The signed guide always reads repaired blue.
        if let Some(filter) = &self.blue_filter {
            gpu.finish_trace(&trace, ctx.profile)?;
            repaired = filter.apply(gpu, &repaired, ctx.profile)?;
            trace = gpu.trace(ctx.profile.mode.gpu(), 1);
        }
        let mut residual = ctx.output(ports.residual)?;
        gpu.dispatch(
            shader::BLUE_GUIDED_RESTORE,
            &mut [
                (0, Read(&uniform)),
                (1, Read(guide)),
                (2, Read(color)),
                (3, Read(&spatial)),
                (4, Read(&repaired)),
                (6, Read(&signed)),
                (8, Write(rgb.write())),
                (9, Write(residual.write())),
            ],
            groups,
            &mut trace,
        );
        gpu.finish_trace(&trace, ctx.profile)?;
        Ok((rgb, residual))
    }
}

impl Prepared {
    fn same_grid(
        &self,
        ctx: &mut Run<Ports>,
        guide: &ReadGuard,
        color: &ReadGuard,
        blue: &ReadGuard,
        rgb_port: Out<Ports, UnsignedCodeRgb>,
        residual_port: Out<Ports, LuminanceRatio>,
    ) -> Result<(Image<UnsignedCodeRgb>, Image<LuminanceRatio>)> {
        let gpu = ctx.gpu;
        let groups = self.extent().map(|n| n.div_ceil(8));
        let uniform = gpu.uniform(&self.params)?;
        let mut residual = ctx.output(residual_port)?;
        let mut mean = if self.params.controls[3] == NATIVE_SIZE_OUTPUT {
            blue.clone()
        } else {
            let mut mean =
                gpu.output_storage("Averaged calibrated blue", residual.buffer().size())?;
            gpu.dispatch_profiled(
                shader::REDUCED_BLUE,
                &mut [
                    (0, Read(&uniform)),
                    (4, Read(blue)),
                    (7, Write(mean.write())),
                ],
                groups,
                ctx.profile,
            )?;
            mean
        };
        if let Some(filter) = &self.blue_filter {
            mean = filter.apply(gpu, &mean, ctx.profile)?;
        }
        let mut rgb = ctx.output(rgb_port)?;
        gpu.dispatch_profiled(
            shader::REDUCED_RESTORE,
            &mut [
                (0, Read(&uniform)),
                (1, Read(guide)),
                (2, Read(color)),
                (4, Read(&mean)),
                (8, Write(rgb.write())),
                (9, Write(residual.write())),
            ],
            groups,
            ctx.profile,
        )?;
        Ok((rgb, residual))
    }
}

#[cfg(test)]
#[path = "blue_guided_reconstruct_test.rs"]
mod tests;
