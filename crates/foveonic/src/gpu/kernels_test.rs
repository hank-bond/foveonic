//! Checks every compiled shader for arithmetic that backends translate differently.

use super::*;
use wgpu::naga::{
    front::wgsl,
    valid::{Capabilities, ValidationFlags, Validator},
    BinaryOperator, Expression, ScalarKind,
};

/// Functions that take `%` of a signed integer. With a negative operand the
/// Vulkan translation is undefined: an RTX 3050 returned the unsigned
/// remainder, so mirrored edge reads fetched the wrong pixels.
fn signed_remainders(code: &str) -> Vec<String> {
    let module = wgsl::parse_str(code).expect("valid shader");
    let info = Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .expect("validated shader");
    let functions = module
        .functions
        .iter()
        .map(|(handle, function)| (function, &info[handle]))
        .chain(
            module
                .entry_points
                .iter()
                .enumerate()
                .map(|(index, entry)| (&entry.function, info.get_entry_point(index))),
        );
    // Name the module by its entry points, since helper names repeat across shaders.
    let entries: Vec<_> = module
        .entry_points
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    let mut found = Vec::new();
    for (function, function_info) in functions {
        for (handle, expression) in function.expressions.iter() {
            if let Expression::Binary {
                op: BinaryOperator::Modulo,
                ..
            } = expression
            {
                let kind = function_info[handle]
                    .ty
                    .inner_with(&module.types)
                    .scalar_kind();
                if kind == Some(ScalarKind::Sint) {
                    found.push(format!(
                        "{} in the module of {entries:?}",
                        function.name.as_deref().unwrap_or_default()
                    ));
                }
            }
        }
    }
    found
}

#[test]
fn no_shader_takes_the_remainder_of_a_signed_integer() {
    let mut modules: Vec<String> = kernel_sources()
        .iter()
        .enumerate()
        .map(|(index, source)| kernel_code(index, &source.module))
        .collect();
    modules.extend(crate::gpu::color_field_modules());
    modules.sort();
    modules.dedup();
    let offenders: Vec<_> = modules
        .iter()
        .flat_map(|code| signed_remainders(code))
        .collect();
    assert!(
        offenders.is_empty(),
        "signed % in {offenders:?}: fold the sign away and take an unsigned remainder"
    );
}

#[test]
fn the_check_finds_a_signed_remainder() {
    let code = "fn mirror(v: i32) -> i32 { return v % 4; }";
    assert_eq!(signed_remainders(code), ["mirror in the module of []"]);
}
