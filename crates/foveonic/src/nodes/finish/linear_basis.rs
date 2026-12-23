//! Maps declared linear RGB codes into another linear sample basis without tone or clipping.

use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{Builder, Image, In, Kind, Linear, Out, PreparedNode, Read, Run, UniformSlot},
        DataType, SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::linear_basis);
}

type Rows = [[f32; 4]; 3];

pub(crate) fn rows(matrix: [f64; 9]) -> Rows {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| if c < 3 { matrix[r * 3 + c] as f32 } else { 0. })
    })
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    rows: Rows,
    scale: [f32; 4],
}

#[derive(Clone, Copy)]
pub(crate) struct DngSamples(DataType);

impl DngSamples {
    pub(crate) fn new(data: DataType) -> Result<Self> {
        match data {
            DataType::LinearRgb(_) | DataType::LinearCodeRgb => Ok(Self(data)),
            _ => Err("linear edit baking requires a linear sample base".into()),
        }
    }
}

impl Kind for DngSamples {
    type Element = f32;

    fn data(self) -> DataType {
        self.0
    }
}

pub(crate) struct Basis {
    pub rows: Rows,
    pub space: ColorSpace,
    pub samples: DngSamples,
}

pub(crate) struct Ports<T> {
    pub input: In<Self, Linear>,
    pub output: Out<Self, T>,
    params: UniformSlot<Self, Params>,
}

impl NodeParameters for Basis {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.rows);
    }
}

impl PreparedNode for Basis {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports<DngSamples>;
    type Output = Image<DngSamples>;

    fn node_label(&self) -> &'static str {
        "bake linear color edits"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports {
            params: b.uniform(),
            input: b.input(Linear(self.space), SupportRule::Pointwise, Window::Whole),
            output: b.output("dng.linear-color-edits", self.samples, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let source = ctx.read(ports.input);
        let white = source
            .description
            .ok_or("missing linear RGB description")?
            .linear_white;
        apply(ctx, source, ports.output, ports.params, self.rows, white)
    }
}

pub(crate) struct WhiteBalance {
    pub rows: Rows,
    pub space: ColorSpace,
}

impl NodeParameters for WhiteBalance {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.rows);
    }
}

impl PreparedNode for WhiteBalance {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports<Linear>;
    type Output = Image<Linear>;

    fn node_label(&self) -> &'static str {
        "white balance bias"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports {
            params: b.uniform(),
            input: b.input(Linear(self.space), SupportRule::Pointwise, Window::Keeps),
            output: b.output("white-balance.rgb", Linear(self.space), Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let source = ctx.read(ports.input);
        apply(ctx, source, ports.output, ports.params, self.rows, 1)
    }
}

fn apply<T: Kind<Element = f32>>(
    ctx: &mut Run<Ports<T>>,
    input: Read<Linear>,
    output: Out<Ports<T>, T>,
    slot: UniformSlot<Ports<T>, Params>,
    rows: Rows,
    white: u32,
) -> Result<Image<T>> {
    if white == 0 || rows.iter().flatten().any(|v| !v.is_finite()) {
        return Err("linear basis mapping needs finite coefficients and nonzero white".into());
    }
    let [w, h] = ctx.extent;
    let params = ctx.upload_uniform(
        slot,
        &Params {
            shape: [w, h, 0, 0],
            rows,
            scale: [1. / white as f32, 0., 0., 0.],
        },
    )?;
    let mut output = ctx.output(output)?;
    shader::LinearBasis {
        src: input.binding(),
        p: &params,
        dst: output.binding(),
    }
    .dispatch(ctx);
    Ok(output)
}
