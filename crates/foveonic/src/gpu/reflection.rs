//! Reads the resources used by a single compute entry point for build and test checks.

use naga::{
    valid::{Capabilities, GlobalUse, ValidationFlags, Validator},
    GlobalVariable, Handle, Module,
};
#[cfg(test)]
use wgpu::naga;

pub(super) struct Binding {
    pub slot: u32,
    pub variable: Handle<GlobalVariable>,
    pub writes: bool,
}

pub(super) struct Shader {
    pub module: Module,
    pub bindings: Vec<Binding>,
    pub workgroup: [u32; 3],
}

pub(super) fn reflect(code: &str, entry: &str, label: &str) -> Shader {
    let module = naga::front::wgsl::parse_str(code)
        .unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(code)));
    let info = Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{label}: {}", e.emit_to_string(code)));
    let index = module
        .entry_points
        .iter()
        .position(|e| e.name == entry)
        .unwrap_or_else(|| panic!("missing entry point {label}"));
    let workgroup = module.entry_points[index].workgroup_size;
    let usage = info.get_entry_point(index);
    let mut bindings = Vec::new();
    for (variable, var) in module.global_variables.iter() {
        let Some(binding) = &var.binding else {
            continue;
        };
        // Other entry points in the same module can use different slots.
        if !usage[variable].is_empty() {
            assert_eq!(binding.group, 0, "{label}");
            bindings.push(Binding {
                slot: binding.binding,
                variable,
                writes: usage[variable].intersects(GlobalUse::WRITE | GlobalUse::ATOMIC),
            });
        }
    }
    bindings.sort_unstable_by_key(|b| b.slot);
    Shader {
        module,
        bindings,
        workgroup,
    }
}
