//! Copies the blue component of immutable RGB codes into a same-size scalar plane.

use crate::gpu::shader::color::extract_blue as shader;
use crate::{
    gpu::{Context, ReadGuard},
    profile::Profile,
    source::Result,
};

pub(crate) fn apply(
    gpu: &Context,
    input: &ReadGuard,
    extent: [u32; 2],
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let [w, h] = extent;
    let bytes = u64::from(w) * u64::from(h) * 4;
    if extent.contains(&0) || input.size() != bytes * 3 {
        return Err("blue-channel extraction input geometry mismatch".into());
    }
    let uniform = gpu.uniform(&[w, h, 0, 0])?;
    let mut blue = gpu.storage("Extracted blue channel", bytes)?;
    gpu.dispatch_unary_image(
        shader::EXTRACT_BLUE,
        input,
        &uniform,
        blue.write(),
        extent,
        profile,
    )?;
    Ok(blue)
}
