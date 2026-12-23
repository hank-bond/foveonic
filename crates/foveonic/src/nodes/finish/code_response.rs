//! Maps unsigned RGB codes and linear edits through the same photographic response tables.

use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            Builder, Image, In, Kind, Linear, Mapped, NodeIdentity, Out, PreparedNode, Run,
            UnsignedCodeRgb,
        },
        SupportRule, Window,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
use std::{marker::PhantomData, sync::Arc};

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::code_response);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
}

const TABLE_LENGTH: usize = 65536;

#[derive(Clone, Debug, foveonic_derive::NodeParameters)]
pub(crate) struct Prepared {
    tables: Shared<f32>,
}

impl Prepared {
    /// Three channel tables. Entries already express linear output components.
    pub(crate) fn new(tables: Shared<f32>) -> Result<Self> {
        if tables.len() != 3 * TABLE_LENGTH || tables.iter().any(|v| !v.is_finite()) {
            return Err("unsigned code response requires three finite 65536-entry tables".into());
        }
        Ok(Self { tables })
    }

    /// Evaluate the same clamped integral-code lookup used by the GPU. Profile
    /// fitting samples this response between stored image coordinates, but does
    /// not smooth over its recovered integer lookup boundaries.
    pub(crate) fn evaluate_codes(&self, codes: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|channel| {
            let code = codes[channel].clamp(0., (TABLE_LENGTH - 1) as f64) as usize;
            f64::from(self.tables[channel * TABLE_LENGTH + code])
        })
    }

    #[cfg(test)]
    pub(crate) fn evaluate(&self, codes: [u16; 3]) -> [f32; 3] {
        std::array::from_fn(|c| self.tables[c * TABLE_LENGTH + usize::from(codes[c])])
    }
}

pub(crate) struct Ports<T> {
    params: crate::graph::contract::UniformSlot<Self, Params>,
    table: crate::graph::contract::TableSlot<Self, f32>,
    pub input: In<Self, T>,
    pub output: Out<Self, Mapped>,
}

pub(crate) type UnsignedResponse = Response<UnsignedCodeRgb>;
pub(crate) type LinearResponse = Response<Linear>;

pub(crate) struct Response<T> {
    prepared: Arc<Prepared>,
    space: ColorSpace,
    input: PhantomData<T>,
}

impl<T> Response<T> {
    pub(crate) fn new(prepared: Arc<Prepared>, space: ColorSpace) -> Self {
        Self {
            prepared,
            space,
            input: PhantomData,
        }
    }
}

/// Keep the established operation keys and stage labels for the two ways to reach tone.rgb.
trait Codes: Kind<Element = f32> {
    const LABEL: &'static str;

    fn in_space(space: ColorSpace) -> Self;

    fn key(tables: &Shared<f32>, space: ColorSpace) -> Key;
}

impl Codes for UnsignedCodeRgb {
    const LABEL: &'static str = "submit unsigned photographic response";

    fn in_space(_: ColorSpace) -> Self {
        Self
    }

    fn key(tables: &Shared<f32>, space: ColorSpace) -> Key {
        tables.key().with(&(space as u32))
    }
}

impl Codes for Linear {
    const LABEL: &'static str = "linear code photographic response";

    fn in_space(space: ColorSpace) -> Self {
        Self(space)
    }

    fn key(tables: &Shared<f32>, _: ColorSpace) -> Key {
        tables.key()
    }
}

impl<T: Codes> NodeIdentity for Response<T> {
    fn node_key(&self, _: &str) -> Key {
        T::key(&self.prepared.tables, self.space)
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.prepared.account_node(bytes)
    }
}

impl<T: Codes> PreparedNode for Response<T> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports<T>;
    type Output = Image<Mapped>;

    fn node_label(&self) -> &'static str {
        T::LABEL
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports {
            params: b.uniform(),
            table: b.table_slot("linear code response tables", self.prepared.tables.len()),
            input: b.input(
                T::in_space(self.space),
                SupportRule::Pointwise,
                Window::Whole,
            ),
            output: b.output("tone.rgb", Mapped(self.space), Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let [w, h] = ctx.extent;
        if ctx.extent.contains(&0) {
            return Err("code response input does not match its extent".into());
        }
        let tables = ctx.bind_shared(ports.table, &self.prepared.tables)?;
        let params = ctx.upload_uniform(
            ports.params,
            &Params {
                shape: [w, h, 0, 0],
            },
        )?;
        let mut output = ctx.output(ports.output)?;
        shader::CodeResponse {
            source: input.binding(),
            tables: tables.binding(),
            params: &params,
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gpu::Context, graph::contract::run_for_test, profile::Profile};

    #[test]
    fn requires_complete_finite_channels() {
        assert!(Prepared::new(vec![0.; TABLE_LENGTH].into()).is_err());
        let mut tables = vec![0.; 3 * TABLE_LENGTH];
        tables[TABLE_LENGTH] = f32::NAN;
        assert!(Prepared::new(tables.into()).is_err());
    }

    #[test]
    #[ignore = "gpu"]
    fn all_codes_select_their_channel_table_without_mutating_input() {
        let gpu = Context::test();
        let tables: Vec<f32> = (0..3 * TABLE_LENGTH).map(|v| v as f32 / 65536.).collect();
        let prepared = Arc::new(Prepared::new(tables.into()).unwrap());
        let values: Vec<f32> = (0..TABLE_LENGTH).flat_map(|v| [v as f32; 3]).collect();
        let input = gpu.upload("unsigned RGB test", &values).unwrap();
        let output = run_for_test(
            gpu.executor(),
            "CodeResponse",
            &UnsignedResponse::new(prepared.clone(), ColorSpace::Srgb),
            [256, 256],
            &[&input],
            &mut Profile::default(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        for code in 0..TABLE_LENGTH {
            assert_eq!(
                &actual[code * 3..code * 3 + 3],
                &prepared.evaluate([code as u16; 3])
            );
        }
        assert!(gpu.readback(&input).unwrap() == bytemuck::cast_slice::<f32, u8>(&values));
    }

    #[test]
    #[ignore = "gpu"]
    fn linear_edits_clamp_and_truncate_codes_before_lookup() {
        let gpu = Context::test();
        let tables: Vec<f32> = (0..3 * TABLE_LENGTH).map(|v| v as f32).collect();
        let prepared = Arc::new(Prepared::new(tables.into()).unwrap());
        let node = LinearResponse::new(prepared.clone(), ColorSpace::Srgb);
        let values = [-2.5_f32, 2.75, 65536., 12.5, 42., 0.];
        let input = gpu.upload("linear RGB test", &values).unwrap();
        let output = run_for_test(
            gpu.executor(),
            "LinearCodeResponse",
            &node,
            [2, 1],
            &[&input],
            &mut Profile::default(),
        )
        .unwrap();
        let bytes = gpu.readback(output.buffer()).unwrap();
        assert_eq!(
            bytemuck::cast_slice::<_, [f32; 3]>(&bytes),
            [
                prepared.evaluate([0, 2, 65535]),
                prepared.evaluate([12, 42, 0])
            ]
        );
    }

    #[test]
    #[ignore = "gpu"]
    fn rejects_transposed_and_short_inputs() {
        use crate::graph::contract::run_for_test_with_grids;
        let gpu = Context::test();
        let prepared = Arc::new(Prepared::new(vec![0.; 3 * TABLE_LENGTH].into()).unwrap());
        let node = UnsignedResponse::new(prepared, ColorSpace::Srgb);
        for (grid, elements) in [([3, 2], 18), ([2, 3], 15)] {
            let input = gpu.upload("RGB test", &vec![0_f32; elements]).unwrap();
            let result = run_for_test_with_grids(
                gpu.executor(),
                "CodeResponse",
                &node,
                [2, 3],
                &[(&input, grid)],
                &mut Profile::default(),
            );
            assert!(result.is_err());
        }
    }
}
