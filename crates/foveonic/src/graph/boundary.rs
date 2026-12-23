//! Declares graph inputs and named views that preserve their input storage.

use super::{
    contract::{Builder, Image, Kind, NodeIdentity, Out, PreparedNode, Rewrite, Run},
    DataType, SupportRule, Window,
};
use crate::{
    color_space::ColorSpace,
    recipe::{Key, RetainedBytes},
    source::{Result, SourceStorage},
};
use foveonic_engine::Geometry::{Fixed, Inherited};

pub struct Source;
pub struct SourcePhaseCells {
    pub extent: [u32; 2],
}
pub struct RenderedInput {
    pub data: DataType,
}

pub(crate) enum Import {
    Original(SourceStorage),
    Rendered(DataType),
}

// These ports transport storage. Only processing nodes interpret the elements.
#[derive(Clone, Copy)]
pub(crate) struct Storage(DataType);
impl Kind for Storage {
    type Element = std::convert::Infallible;
    fn data(self) -> DataType {
        self.0
    }
}

pub(crate) struct InputPorts {
    pub image: Out<Self, Storage>,
}

pub struct LinearCodeBase;
pub struct LinearCodeRgb {
    pub space: ColorSpace,
    pub white: u32,
}
pub struct ImageAlias {
    pub data: DataType,
    pub output: &'static str,
    pub dehaze_basis: Option<crate::nodes::finish::dehaze::Basis>,
}

pub(crate) struct ViewPorts {
    pub image: Rewrite<Self, Storage>,
}

macro_rules! input {
    ($ty:ty, $label:literal, $name:literal, |$p:ident| $data:expr, $grid:expr, $import:expr, $key:expr) => {
        impl NodeIdentity for $ty {
            fn node_key(&self, _: &str) -> Key {
                let $p = self;
                $key
            }
            fn account_node(&self, _: &mut RetainedBytes) -> Option<()> {
                Some(())
            }
        }
        impl PreparedNode for $ty {
            type Ports = InputPorts;
            type Output = Image<Storage>;
            fn node_label(&self) -> &'static str {
                $label
            }
            fn describe_ports(&self, b: &mut Builder<InputPorts>) -> InputPorts {
                let $p = self;
                InputPorts {
                    image: b.output($name, Storage($data), $grid),
                }
            }
            fn execute(
                &self,
                ctx: &mut Run<InputPorts>,
                ports: InputPorts,
            ) -> Result<Self::Output> {
                let $p = self;
                ctx.import(ports.image, $import)
            }
        }
    };
}

input!(
    Source,
    "upload sensor",
    "sensor.layers",
    |_p| DataType::SensorLayers,
    Inherited,
    Import::Original(SourceStorage::InterleavedRgb),
    Key::default()
);
input!(
    SourcePhaseCells,
    "upload sensor phase cells",
    "sensor.phase-cells",
    |_p| DataType::PhaseCells,
    Fixed(_p.extent),
    Import::Original(SourceStorage::PackedRgbBluePhases),
    Key::pod(&_p.extent)
);
input!(
    RenderedInput,
    "import rendered image",
    "import.image",
    |_p| _p.data,
    Inherited,
    Import::Rendered(_p.data),
    Key::default()
);

macro_rules! view {
    ($ty:ty, $label:literal, |$p:ident| $name:expr, $from:expr, $to:expr, $window:expr, $key:expr) => {
        impl NodeIdentity for $ty {
            fn node_key(&self, _: &str) -> Key {
                let $p = self;
                $key
            }
            fn account_node(&self, _: &mut RetainedBytes) -> Option<()> {
                Some(())
            }
        }
        impl PreparedNode for $ty {
            const DECLARES_SCRATCH: bool = true;
            type Ports = ViewPorts;
            type Output = Image<Storage>;
            fn node_label(&self) -> &'static str {
                $label
            }
            fn describe_ports(&self, b: &mut Builder<ViewPorts>) -> ViewPorts {
                let $p = self;
                ViewPorts {
                    image: b.rewrite_as(
                        $name,
                        Storage($from),
                        Storage($to),
                        Inherited,
                        SupportRule::Pointwise,
                        $window,
                    ),
                }
            }
            fn execute(&self, ctx: &mut Run<ViewPorts>, ports: ViewPorts) -> Result<Self::Output> {
                ctx.forward(ports.image)
            }
        }
    };
}

view!(
    LinearCodeBase,
    "retain linear RGB code base",
    |_p| "base.linear-codes",
    DataType::UnsignedCodeRgb,
    DataType::LinearCodeRgb,
    Window::Whole,
    Key::default()
);
view!(
    LinearCodeRgb,
    "declare linear RGB primaries",
    |_p| "linear.codes",
    DataType::LinearCodeRgb,
    DataType::LinearRgb(_p.space),
    Window::Whole,
    Key::default().with(&_p.white)
);
view!(
    ImageAlias,
    "retain image alias",
    |_p| _p.output,
    _p.data,
    _p.data,
    Window::Keeps,
    _p.dehaze_basis.map_or_else(Key::default, |b| b.key())
);
