//! Resamples RGB by one half or two using the reference triangular pyramid kernels.

use crate::{
    graph::contract::{
        Builder, InitialContents::Zeroed, ReadBinding, Run, Scratch, Slot, UniformSlot,
    },
    recipe::Key,
    source::Result,
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Ratio {
    Half,
    Double,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Prepared {
    // Source and destination physical dimensions.
    shape: [u32; 4],
    // Doubling flag, horizontal/vertical pass, reserved.
    controls: [u32; 4],
}

impl Prepared {
    pub(crate) fn new(extent: [u32; 2], ratio: Ratio) -> Result<Self> {
        if extent.contains(&0) || extent.iter().any(|&v| v > i32::MAX as u32 / 2) {
            return Err("invalid RGB pyramid source extent".into());
        }
        let (output, doubling) = match ratio {
            Ratio::Half => (extent.map(|v| v / 2), 0),
            Ratio::Double => return Self::double_to(extent, extent.map(|v| v * 2)),
        };
        if output.contains(&0)
            || u64::from(output[0]) * u64::from(output[1]) > u64::from(u32::MAX) / 3
        {
            return Err("invalid RGB pyramid destination extent".into());
        }
        Ok(Self {
            shape: [extent[0], extent[1], output[0], output[1]],
            controls: [doubling, 0, 0, 0],
        })
    }

    /// Restore a floor-halved odd grid with the existing replicated-edge phases.
    pub(crate) fn double_to(extent: [u32; 2], output: [u32; 2]) -> Result<Self> {
        if extent.contains(&0) || extent.iter().any(|&v| v > i32::MAX as u32 / 2) {
            return Err("invalid RGB pyramid source extent".into());
        }
        let doubled = extent.map(|v| v * 2);
        if output
            .iter()
            .zip(doubled)
            .any(|(&actual, base)| actual != base && actual != base + 1)
            || u64::from(output[0]) * u64::from(output[1]) > u64::from(u32::MAX) / 3
        {
            return Err("invalid RGB pyramid restored extent".into());
        }
        Ok(Self {
            shape: [extent[0], extent[1], output[0], output[1]],
            controls: [1, 0, 0, 0],
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }
    pub(crate) fn output_extent(&self) -> [u32; 2] {
        [self.shape[2], self.shape[3]]
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(self)
    }
}

mod shader {
    use super::Prepared as Params;
    crate::gpu::bindings!(color::pyramid_resample);
}
pub(super) struct Work<P> {
    horizontal: Slot<P, [f32; 3]>,
    horizontal_params: UniformSlot<P, Prepared>,
    vertical_params: UniformSlot<P, Prepared>,
}
impl Prepared {
    pub(super) fn declare<P>(&self, b: &mut Builder<P>) -> Work<P> {
        use foveonic_engine::Geometry::Fixed;
        Work {
            horizontal: b.plane("Horizontal RGB pyramid", Zeroed, Fixed(self.intermediate())),
            horizontal_params: b.uniform(),
            vertical_params: b.uniform(),
        }
    }
    fn intermediate(&self) -> [u32; 2] {
        [self.output_extent()[0], self.extent()[1]]
    }
}
impl<P> Work<P> {
    pub(super) fn resample(
        self,
        ctx: &mut Run<P>,
        source: ReadBinding<f32>,
        prepared: &Prepared,
        output: &mut Scratch<f32>,
    ) -> Result<()> {
        let [width, height] = prepared.extent();
        source.check_size([width, height, 3])?;
        let extent = prepared.output_extent();
        let intermediate = prepared.intermediate();
        let mut horizontal = ctx.acquire(self.horizontal)?.flatten();
        output.read().check_size([extent[0], extent[1], 3])?;
        let mut vertical = *prepared;
        vertical.controls[1] = 1;
        let horizontal_params = ctx.upload_uniform(self.horizontal_params, prepared)?;
        let vertical_params = ctx.upload_uniform(self.vertical_params, &vertical)?;
        shader::PyramidResample {
            source,
            params: &horizontal_params,
            destination: horizontal.write(),
        }
        .dispatch_over(ctx.gpu, intermediate);
        shader::PyramidResample {
            source: horizontal.read(),
            params: &vertical_params,
            destination: output.write(),
        }
        .dispatch_over(ctx.gpu, extent);
        Ok(())
    }
}
#[cfg(test)]
#[path = "pyramid_resample_test.rs"]
mod tests;
