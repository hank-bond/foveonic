//! Stands in for the Perfetto backend on browser builds, where trace recording is unavailable.

use super::{Category, Kind};
use crate::source::Result;

pub(super) fn category_enabled(_: Category) -> bool {
    false
}

pub(super) fn now() -> Option<(u32, u64)> {
    None
}

/// No category is ever enabled, so no event is ever built.
pub(super) enum Event {}
impl Event {
    pub fn u64(&mut self, _: &str, _: u64) {
        match *self {}
    }
    pub fn i64(&mut self, _: &str, _: i64) {
        match *self {}
    }
    pub fn f64(&mut self, _: &str, _: f64) {
        match *self {}
    }
    pub fn bool(&mut self, _: &str, _: bool) {
        match *self {}
    }
    pub fn str(&mut self, _: &str, _: &str) {
        match *self {}
    }
    pub fn flow(&mut self, _: u64, _: bool) {
        match *self {}
    }
    pub fn counter(&mut self, _: &str, _: f64) {
        match *self {}
    }
}

pub(super) fn emit(_: Category, _: Kind, _: &str, _: impl FnOnce(&mut Event)) {}

/// No session can start, so none exists to stop or read.
pub(super) enum Session {}
impl Session {
    pub fn start(_buffer_kib: u32) -> Result<Self> {
        Err("trace capture is unavailable in this build".into())
    }
    pub fn stop(&mut self) {
        match *self {}
    }
    pub fn read(&mut self, _: impl Fn(&[u8]) + Send + Sync + 'static) {
        match *self {}
    }
}
