//! Provides the kernel identities and shader sources assembled by the build.

pub(super) struct KernelSource {
    pub(super) module: &'static str,
    pub(super) entry: &'static str,
}

pub(super) struct FieldAccess {
    pub used: u32,
    pub writes: u32,
    pub width: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Kernel(u16);

impl Kernel {
    const fn field(offset: u16) -> Self {
        Self(SOURCES.len() as u16 + offset)
    }

    pub(super) const fn index(self) -> usize {
        self.0 as usize
    }

    pub(super) fn field_access(self) -> &'static FieldAccess {
        &FIELD_ACCESS[self.index() - SOURCES.len()]
    }

    pub(crate) fn field_groups(self, count: u32) -> u32 {
        count.div_ceil(self.field_access().width)
    }

    pub const fn label(self) -> &'static str {
        LABELS[self.index()]
    }
}

include!(concat!(env!("OUT_DIR"), "/kernels.rs"));

#[cfg(test)]
impl Kernel {
    pub(crate) fn shader(self) -> &'static str {
        SOURCES[self.index()].module
    }
}

#[cfg(test)]
#[path = "kernels_test.rs"]
mod tests;
