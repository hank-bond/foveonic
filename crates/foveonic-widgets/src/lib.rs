//! Lays out editing controls and reports gestures without access to photographs or recipes.

mod number;
mod track;
pub use number::*;
pub use track::{AUTOMATIC_MARK_WIDTH, HANDLE_RADIUS};

#[derive(Clone, Copy)]
pub enum Control {
    ToneMethod,
    Exposure,
    Contrast,
    CameraTone,
    BaseResponse,
    DynamicRange,
    Brightness,
    Clarity,
}

/// The layout can request a control, without choosing its field or supplying a painter.
///
/// ```compile_fail
/// use foveonic_widgets::Context;
/// fn arbitrary_field(ui: &mut egui::Ui, ctx: &mut impl Context) {
///     ctx.control(ui, "/exposure");
/// }
/// ```
pub trait Context {
    fn control(&mut self, ui: &mut egui::Ui, control: Control) -> bool;
}

#[derive(Clone, Copy, PartialEq)]
pub enum Methods {
    Camera,
    Universal,
    Both,
}

/// Preserve the single-method order while grouping shared rows in a mixed selection.
pub fn tone(ui: &mut egui::Ui, ctx: &mut impl Context, methods: Methods) -> bool {
    use Control::*;
    let mut changed = ctx.control(ui, ToneMethod);
    if methods != Methods::Universal {
        changed |= ctx.control(ui, Exposure);
        changed |= ctx.control(ui, Contrast);
        changed |= ctx.control(ui, CameraTone);
    }
    if methods != Methods::Camera {
        changed |= ctx.control(ui, BaseResponse);
        if methods == Methods::Universal {
            changed |= ctx.control(ui, Exposure);
        }
        changed |= ctx.control(ui, DynamicRange);
        changed |= ctx.control(ui, Brightness);
        if methods == Methods::Universal {
            changed |= ctx.control(ui, Contrast);
        }
        changed |= ctx.control(ui, Clarity);
    }
    changed
}
