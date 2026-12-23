//! Describes each prepared operation's typed inputs and named output grids.

use super::{DataType, Operation};

pub(crate) type Ports = foveonic_engine::Ports<DataType>;

pub(crate) trait RenderNode {
    fn ports(&self) -> Ports;
}

impl RenderNode for Operation {
    fn ports(&self) -> Ports {
        crate::graph::on_nodes!(self, |p, _k| p.ports())
    }
}
