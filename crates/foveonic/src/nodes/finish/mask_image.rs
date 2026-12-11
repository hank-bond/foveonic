//! Converts a byte mask into a binary floating image for inspection.

use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, Kernel, ReadGuard,
    },
    profile::Profile,
    recipe::Key,
    source::Result,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Params {
    shape: [u32; 4],
}

impl Params {
    pub(crate) fn new(extent: [u32; 2]) -> Result<Self> {
        if extent.contains(&0) || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX)
        {
            return Err("invalid mask image extent".into());
        }
        Ok(Self {
            shape: [extent[0], extent[1], 0, 0],
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }

    pub(crate) fn key(&self) -> Key {
        Key::pod(self)
    }
}

pub(crate) fn apply(
    gpu: &Context,
    input: &ReadGuard,
    params: &Params,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let [width, height] = params.extent();
    if input.size() != crate::nodes::sensor::byte_mask::bytes([width, height]) {
        return Err("mask image geometry mismatch".into());
    }
    let uniform = gpu.uniform(params)?;
    let mut output = gpu.storage(
        "Binary mask image",
        u64::from(width) * u64::from(height) * size_of::<f32>() as u64,
    )?;
    let mut trace = gpu.trace(profile.mode.gpu(), 1);
    gpu.dispatch(
        Kernel::MaskImage,
        &mut [
            (0, Read(input)),
            (1, Read(&uniform)),
            (2, Write(output.write())),
        ],
        [width.div_ceil(8), height.div_ceil(8)],
        &mut trace,
    );
    gpu.finish_trace(&trace, profile)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::sensor::byte_mask;

    #[test]
    #[ignore = "requires GPU"]
    fn each_pixel_shows_whether_its_own_byte_is_set() {
        let gpu = Context::test();
        // A width that is not a whole number of words.
        let extent = [13, 5];
        let values: Vec<u32> = (0..13 * 5).map(|i| (i % 3) * 7).collect();
        let input = gpu
            .upload("Byte mask", &byte_mask::pack(&values, extent))
            .unwrap();
        let output = apply(
            &gpu,
            &input,
            &Params::new(extent).unwrap(),
            &mut Profile::default(),
        )
        .unwrap();
        let expected: Vec<f32> = values.iter().map(|v| f32::from(*v != 0)).collect();
        assert_eq!(
            gpu.readback(&output).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
    }
}
