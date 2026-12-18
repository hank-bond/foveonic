//! Applies anchored linear brightness and post-appearance contrast.

use super::{validate_geometry, Params};
use crate::gpu::shader::finish::photographic::tone as shader;
use crate::{
    gpu::{Context, Kernel, ReadGuard},
    profile::Profile,
    source::Result,
};

pub(crate) fn apply(
    gpu: &Context,
    source: &ReadGuard,
    p: Params,
    extent: [u32; 2],
    profile: &mut Profile,
) -> Result<ReadGuard> {
    dispatch(
        gpu,
        source,
        p,
        extent,
        profile,
        shader::PHOTOGRAPHIC_TONE,
        "finish.tone",
    )
}

pub(crate) fn brightness(
    gpu: &Context,
    source: &ReadGuard,
    p: Params,
    extent: [u32; 2],
    profile: &mut Profile,
) -> Result<ReadGuard> {
    dispatch(
        gpu,
        source,
        p,
        extent,
        profile,
        shader::PHOTOGRAPHIC_BRIGHTNESS,
        "linear.brightness",
    )
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    gpu: &Context,
    source: &ReadGuard,
    mut p: Params,
    extent: [u32; 2],
    profile: &mut Profile,
    kernel: Kernel,
    name: &str,
) -> Result<ReadGuard> {
    validate_geometry(source, extent)?;
    p.shape[..2].copy_from_slice(&extent);
    let count = u64::from(extent[0]) * u64::from(extent[1]);
    let mut output = gpu.output_storage(name, count * 12)?;
    let uniform = gpu.uniform(&p)?;
    gpu.dispatch_unary_image(kernel, source, &uniform, output.write(), extent, profile)?;
    Ok(output)
}
