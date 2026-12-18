//! Checks kernel identities, dispatch dimensions and arithmetic across GPU backends.

use super::*;
use wgpu::naga::{
    front::wgsl,
    valid::{Capabilities, ValidationFlags, Validator},
    BinaryOperator, Expression, ScalarKind,
};

#[test]
fn scoped_names_follow_the_compiled_pipeline_order() {
    let entries = SOURCES.iter().map(|s| s.entry).chain(
        FIELD_MODULES
            .iter()
            .flat_map(|(_, entries)| entries.iter().copied()),
    );
    let mut names = std::collections::HashSet::new();
    for (index, entry) in entries.enumerate() {
        let label = LABELS[index];
        assert!(names.insert(label), "duplicate {label}");
        assert_eq!(label.rsplit("::").next(), Some(entry));
    }
    assert_eq!(names.len(), LABELS.len());
    assert_eq!(
        shader::color::code_gain::MAIN.label(),
        "color::code_gain::main"
    );
    assert_eq!(shader::finish::tone::MAIN.label(), "finish::tone::main");
    assert_eq!(
        shader::sensor::color_field_solver::INITIALIZE.label(),
        "sensor::color_field_solver::initialize"
    );
    assert!(shader::display::view::MAIN
        .shader()
        .contains("texture_storage_2d<rgba32float"));
    assert!(shader::display::view_half::MAIN
        .shader()
        .contains("texture_storage_2d<rgba16float"));
}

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
    let mut modules: Vec<_> = SOURCES.iter().map(|source| source.module).collect();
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

/// A node that takes storage without clearing it sizes its dispatch from its
/// shader's workgroup. A size that disagreed would leave pixels unwritten.
/// The list is kept by hand: a new kernel is checked only once it is added
/// here. A wrong size in an unlisted kernel shows as stale pixels in the
/// reused-storage render tests.
#[test]
fn nodes_size_dispatches_by_the_workgroup_their_shaders_declare() {
    use crate::nodes::{
        color::{rgb_prefilter, uv_repair},
        finish::resize,
    };
    let uv = [uv_repair::WORKGROUP_WIDTH, uv_repair::WORKGROUP_HEIGHT];
    for (kernel, expected) in [
        (
            crate::gpu::shader::finish::resize::MAIN,
            [resize::WORKGROUP_WIDTH, resize::WORKGROUP_HEIGHT],
        ),
        (
            crate::gpu::shader::color::rgb_prefilter_range::RGB_PREFILTER_RANGE,
            [
                rgb_prefilter::RANGE_WORKGROUP_WIDTH,
                rgb_prefilter::RANGE_WORKGROUP_HEIGHT,
            ],
        ),
        (
            crate::gpu::shader::sensor::sensor_widen::SENSOR_WIDEN,
            [super::super::SENSOR_WIDEN_WORKGROUP, 1],
        ),
        (crate::gpu::shader::color::uv_repair_convert::UV_CONVERT, uv),
        (
            crate::gpu::shader::color::uv_repair_classify::UV_CLASSIFY,
            uv,
        ),
        (
            crate::gpu::shader::color::raw_color_blend_chroma::RAW_COLOR_CHROMA,
            uv,
        ),
        (
            crate::gpu::shader::sensor::sparse_repair::SPARSE_REPAIR,
            [crate::nodes::sensor::sparse_repair::WORKGROUP; 2],
        ),
    ] {
        let source = &SOURCES[kernel.index()];
        let module = wgsl::parse_str(source.module).unwrap();
        let entry = module
            .entry_points
            .iter()
            .find(|entry| entry.name == source.entry)
            .unwrap();
        assert_eq!(
            entry.workgroup_size,
            [expected[0], expected[1], 1],
            "{}",
            kernel.label()
        );
    }
}
