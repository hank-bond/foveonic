//! Compiles optional color-field kernels lazily and reflects their exact guarded resource access.
use super::{
    kernels::{FIELD_MODULES, LABELS, SOURCES},
    Gpu, Kernel,
};
use crate::source::Result;
use wgpu::naga::{
    front::wgsl,
    valid::{Capabilities, GlobalUse, ValidationFlags, Validator},
};

pub(super) struct FieldKernels {
    pipelines: Vec<wgpu::ComputePipeline>,
    pub(super) bindings: Vec<(u32, u32)>,
    /// Invocations per workgroup of each kernel.
    #[cfg(test)]
    group_sizes: Vec<u64>,
}

/// Failed lazy compilation stays shared without losing its first typed report.
#[derive(Clone, Debug)]
pub(super) struct CompilationFailure(std::sync::Arc<dyn std::error::Error + Send + Sync>);
impl std::fmt::Display for CompilationFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for CompilationFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}
impl Gpu {
    pub(crate) fn prepare_color_field(&self) -> Result<()> {
        let result = self
            .field
            .get_or_init(|| compile(&self.device).map_err(|e| CompilationFailure(e.into())));
        result
            .as_ref()
            .map(|_| ())
            .map_err(|e| Box::new(e.clone()) as _)
    }
    pub(super) fn field_data(&self) -> &FieldKernels {
        self.field
            .get()
            .expect("color-field kernels prepared")
            .as_ref()
            .expect("color-field compilation succeeded")
    }
    pub(super) fn pipeline(&self, kernel: Kernel) -> &wgpu::ComputePipeline {
        let index = kernel.index();
        if index >= SOURCES.len() {
            &self.field_data().pipelines[index - SOURCES.len()]
        } else {
            self.kernel_pipeline(index)
        }
    }
    /// Invocations per workgroup, as the kernel's shader declares.
    #[cfg(test)]
    pub(super) fn group_size(&self, kernel: Kernel) -> u64 {
        let index = kernel.index();
        if index >= SOURCES.len() {
            return self.field_data().group_sizes[index - SOURCES.len()];
        }
        self.shader_checks[index]
            .workgroup
            .into_iter()
            .map(u64::from)
            .product()
    }
    #[cfg(test)]
    pub(super) fn write_mask(&self, kernel: Kernel) -> u32 {
        if kernel.index() >= SOURCES.len() {
            self.field_data().bindings[kernel.index() - SOURCES.len()].1
        } else {
            self.shader_checks[kernel.index()].writes
        }
    }
}

#[cfg(test)]
pub(crate) fn modules() -> impl Iterator<Item = &'static str> {
    FIELD_MODULES.iter().map(|&(code, _)| code)
}

fn compile(device: &wgpu::Device) -> Result<FieldKernels> {
    let _scope = crate::diagnostics::scope(crate::diagnostics::Category::Gpu, "gpu.field.compile");
    let mut result = FieldKernels {
        pipelines: Vec::new(),
        bindings: Vec::new(),
        #[cfg(test)]
        group_sizes: Vec::new(),
    };
    for &(code, entries) in FIELD_MODULES {
        let first = SOURCES.len() + result.pipelines.len();
        let names = &LABELS[first..first + entries.len()];
        let module = wgsl::parse_str(code).map_err(|error| {
            super::failure(
                "parse-color-field",
                Box::new(super::DiagnosticError {
                    message: error.emit_to_string(code),
                    cause: error.into(),
                }),
                serde_json::json!({"entries":names}),
            )
        })?;
        let info = Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .map_err(|error| {
                super::failure(
                    "validate-color-field",
                    Box::new(super::DiagnosticError {
                        message: error.emit_to_string(code),
                        cause: error.into(),
                    }),
                    serde_json::json!({"entries":names}),
                )
            })?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = super::pipelines::shader_module(device, names[0], code);
        for (&entry, &name) in entries.iter().zip(names) {
            let _scope = crate::diagnostics::scope_with(
                crate::diagnostics::Category::Gpu,
                "gpu.shader.compile",
                |fields| {
                    fields
                        .str("name", name)
                        .str("entry", entry)
                        .str("family", "color-field");
                },
            );
            let ep = module
                .entry_points
                .iter()
                .position(|p| p.name == entry)
                .expect("registered color-field entry");
            let function = info.get_entry_point(ep);
            let mut used = 0;
            let mut writes = 0;
            for (handle, variable) in module.global_variables.iter() {
                if let Some(binding) = &variable.binding {
                    if !function[handle].is_empty() {
                        used |= 1 << binding.binding;
                    }
                    if function[handle].intersects(GlobalUse::WRITE | GlobalUse::ATOMIC) {
                        writes |= 1 << binding.binding;
                    }
                }
            }
            result.bindings.push((used, writes));
            #[cfg(test)]
            result.group_sizes.push(
                module.entry_points[ep]
                    .workgroup_size
                    .iter()
                    .map(|&side| u64::from(side))
                    .product(),
            );
            result.pipelines.push(device.create_compute_pipeline(
                &wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: None,
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                },
            ));
        }
        if let Some(error) = crate::platform::block_on(scope.pop()) {
            return Err(super::failure(
                "compile-color-field",
                error.into(),
                serde_json::json!({"entries":names}),
            ));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_compilation_failure_retains_the_original_typed_report() {
        let error = super::super::failure(
            "compile-color-field",
            std::io::Error::from_raw_os_error(5).into(),
            serde_json::Value::Null,
        );
        let original = error
            .downcast_ref::<crate::support::ReportedError>()
            .unwrap()
            .report
            .clone();
        let cached = CompilationFailure(error.into());
        let returned = cached.clone();
        assert_eq!(returned.to_string(), original.message);
        let later = crate::support::report_error("render", &returned, Default::default());
        assert!(std::sync::Arc::ptr_eq(&original, &later));
        assert!(later.causes.iter().any(|cause| cause.os_code == Some(5)));
    }
}
