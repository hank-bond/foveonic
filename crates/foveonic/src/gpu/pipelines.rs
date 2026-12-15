//! Builds device pipelines from the registered kernel sources and entry points.

use super::{
    kernels::{kernel_code, kernel_sources, Kernel, KernelSource},
    Gpu,
};
use crate::source::Result;

impl Gpu {
    /// Pipelines are built on first use. `from_device_progress` builds them all now.
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue, adapter_name: String) -> Self {
        let sources = kernel_sources();
        #[cfg(test)]
        let shader_checks = sources
            .iter()
            .enumerate()
            .map(|(index, source)| shader_checks(&kernel_code(index, &source.module), source.entry))
            .collect();
        let gate = std::sync::Arc::new(crate::priority::Gate::default());
        let ledger = std::sync::Arc::new(super::ledger::Ledger::new(
            device.clone(),
            queue.clone(),
            gate.clone(),
        ));
        let attribution = std::sync::Arc::new(super::attribution::Attribution::new(
            ledger.clone(),
            device.clone(),
        ));
        let pool = super::device_memory::pool(&device);
        Self {
            recycler: std::sync::Arc::new(super::storage::Recycler::new(pool)),
            pool,
            device,
            queue,
            pipelines: (0..sources.len()).map(|_| Default::default()).collect(),
            sources: sources.into(),
            field: Default::default(),
            #[cfg(test)]
            shader_checks,
            adapter_name,
            activity: Default::default(),
            ledger,
            last: Default::default(),
            tier: std::sync::Arc::new(crate::platform::sync::Mutex::new(
                crate::priority::Priority::Viewport,
            )),
            diagnostics: Default::default(),
            uploads: Default::default(),
            attribution,
            gate,
            #[cfg(test)]
            observed: Default::default(),
            #[cfg(test)]
            failing_allocations: Default::default(),
            #[cfg(test)]
            reported_memory: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            capacity: Default::default(),
            #[cfg(test)]
            stalling_submission: Default::default(),
        }
    }

    /// Build every pipeline now, as the app does behind its startup screen,
    /// so no later render waits for one.
    pub(crate) fn from_device_progress(
        device: wgpu::Device,
        queue: wgpu::Queue,
        adapter_name: String,
        profile: &mut crate::profile::Profile,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Self> {
        let gpu = Self::from_device(device, queue, adapter_name);
        let began = profile.mode.enabled().then(web_time::Instant::now);
        let _scope =
            crate::diagnostics::scope(crate::diagnostics::Category::Gpu, "gpu.pipelines.create");
        let count = gpu.pipelines.len();
        progress(0, count);
        gpu.build_all_kernels(&mut |built| progress(built, count))?;
        if let Some(began) = began {
            profile.record("gpu pipelines and validation", began);
        }
        Ok(gpu)
    }

    pub(super) fn kernel_pipeline(&self, index: usize) -> &wgpu::ComputePipeline {
        self.pipelines[index].get_or_init(|| {
            self.build_kernel(index).unwrap_or_else(|error| {
                panic!(
                    "kernel {} failed to build: {error}",
                    self.sources[index].entry
                )
            })
        })
    }

    /// Builds every pipeline across the CPU's threads, reporting each one built.
    /// The caller builds too and reports between its own builds, so progress
    /// advances where spawned work runs inline, as in a browser.
    fn build_all_kernels(&self, progress: &mut dyn FnMut(usize)) -> Result<()> {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let build_next = || {
            let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let pipeline = self.pipelines.get(index)?;
            Some(self.build_kernel(index).map(|built| {
                let _ = pipeline.set(built);
            }))
        };
        let helpers = crate::platform::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(self.pipelines.len())
            .saturating_sub(1);
        let (built, finished) = crate::platform::sync::mpsc::channel();
        crate::platform::thread::scope(|scope| {
            for _ in 0..helpers {
                let built = built.clone();
                let build_next = &build_next;
                scope.spawn(move || {
                    while let Some(result) = build_next() {
                        let _ = built.send(result);
                    }
                });
            }
            let mut count = 0;
            let mut report = |result: Result<()>| -> Result<()> {
                result?;
                count += 1;
                progress(count);
                Ok(())
            };
            while let Some(result) = build_next() {
                let _ = built.send(result);
                finished.try_iter().try_for_each(&mut report)?;
            }
            drop(built);
            finished.iter().try_for_each(report)
        })
    }

    fn build_kernel(&self, index: usize) -> Result<wgpu::ComputePipeline> {
        let errors = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let KernelSource { module, entry } = &self.sources[index];
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.shader.compile",
            |fields| {
                fields.str("entry", entry).u64("kernel", index as u64);
            },
        );
        let shader = shader_module(&self.device, entry, &kernel_code(index, module));
        let same_grid_constants = [("SAME_GRID_APPLICATION", 1.)];
        let compilation_options = if index == Kernel::AdaptiveToneGainSameGrid as usize {
            wgpu::PipelineCompilationOptions {
                constants: &same_grid_constants,
                ..Default::default()
            }
        } else {
            Default::default()
        };
        let pipeline = self
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &shader,
                entry_point: Some(entry),
                compilation_options,
                cache: None,
            });
        match crate::platform::block_on(errors.pop()) {
            None => Ok(pipeline),
            Some(error) => Err(super::failure(
                "compile-pipelines",
                error.into(),
                serde_json::json!({"adapter":self.adapter_name,"kernel":index,"entry":entry}),
            )),
        }
    }
}

/// Compiles WGSL without the countdown wgpu adds to every loop so that none can
/// run forever. The countdown cost 2–13% of render time. Bounds checks stay on.
pub(super) fn shader_module(device: &wgpu::Device, label: &str, code: &str) -> wgpu::ShaderModule {
    let checks = wgpu::ShaderRuntimeChecks {
        bounds_checks: true,
        force_loop_bounding: false,
        ..wgpu::ShaderRuntimeChecks::checked()
    };
    // SAFETY: wgpu requires that no loop in the module can run forever. Every
    // `loop` and `while` moves a counter toward a fixed limit or follows a chain
    // the shader keeps decreasing, and every `for` bound is a constant, a clamped
    // setting or an image dimension the decoder limits. New shader loops must
    // keep that property for any buffer contents.
    unsafe {
        device.create_shader_module_trusted(
            wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(code.into()),
            },
            checks,
        )
    }
}

/// Check the actual entry point, including accesses in called functions.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) struct ShaderChecks {
    pub writes: u32,
    pub workgroup: [u32; 3],
    pub unary_image: bool,
}

#[cfg(test)]
fn shader_checks(code: &str, entry: &str) -> ShaderChecks {
    use wgpu::naga::AddressSpace::{Storage, Uniform};
    let shader = super::reflection::reflect(code, entry);
    let mut writes = 0;
    for binding in &shader.bindings {
        if binding.writes {
            writes |= 1 << binding.slot;
        }
    }
    let unary_image = shader.bindings.len() == 3
        && shader.bindings.iter().all(|b| {
            matches!(
                (
                    b.slot,
                    shader.module.global_variables[b.variable].space,
                    b.writes
                ),
                (0, Storage { .. }, false) | (1, Uniform, false) | (2, Storage { .. }, true)
            )
        });
    ShaderChecks {
        writes,
        workgroup: shader.workgroup,
        unary_image,
    }
}
