//! Compiles optional color-field pipelines on demand using the shader registry.
use super::{
    kernels::{FIELD_MODULES, LABELS, SOURCES},
    Gpu, Kernel,
};
use crate::source::Result;
pub(super) struct FieldKernels {
    pipelines: Vec<wgpu::ComputePipeline>,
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
            return u64::from(kernel.field_access().width);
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
            kernel.field_access().writes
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
    };
    for &(code, entries) in FIELD_MODULES {
        let first = SOURCES.len() + result.pipelines.len();
        let names = &LABELS[first..first + entries.len()];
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

#[test]
fn generated_access_covers_every_lazy_shader() {
    let mut i = 0;
    for &(module, entries) in FIELD_MODULES {
        for &entry in entries {
            let shader = super::reflection::reflect(module, entry, entry);
            let super::kernels::FieldAccess {
                used,
                writes,
                width: size,
            } = super::kernels::FIELD_ACCESS[i];
            assert_eq!(shader.workgroup, [size, 1, 1]);
            assert_eq!(used.count_ones() as usize, shader.bindings.len());
            for arg in shader.bindings {
                let variable = &shader.module.global_variables[arg.variable];
                assert_eq!(variable.binding.as_ref().unwrap().binding, arg.slot);
                assert_ne!(used & (1 << arg.slot), 0);
                assert_eq!(writes & (1 << arg.slot) != 0, arg.writes);
            }
            i += 1;
        }
    }
    assert_eq!(i, super::kernels::FIELD_ACCESS.len());
}
