//! What one owner's work may do on the GPU. Every resource created through
//! a context is charged to its owner. The executor gives each node run a
//! context of its own, so node code never names an owner and the device
//! learns what each node kind takes without the node's help. Code outside
//! the nodes takes a context with its fixed owner.

use super::{
    attribution::Owner, Binding, Gpu, GpuTrace, Kernel, ReadGuard, WriteGuard, PACKED_SENSOR_LABEL,
    SENSOR_WIDEN_ROW_GROUPS, SENSOR_WIDEN_WORKGROUP, STORAGE_USAGE,
};
use crate::gpu::shader::sensor::sensor_widen as shader;
use crate::{profile::Profile, source::Result};

const UNIFORM_LABEL: &str = "Node parameters";

/// A named output and its exact logical byte length.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DeclaredOutput {
    pub(crate) name: &'static str,
    pub(crate) bytes: u64,
}

enum Held<'a> {
    Borrowed(&'a Gpu),
    /// A test's own executor.
    #[cfg(test)]
    Owned(Box<Gpu>),
}

/// One node run: its owner, declared outputs in order, and sizes.
struct NodeRun<'a> {
    run: super::attribution::Run,
    outputs: &'a [DeclaredOutput],
    /// What the plan sizes the outputs it requires at.
    planned_bytes: u64,
    input_pixels: u64,
    /// Bytes of this run's own storage it returned as outputs.
    returned_bytes: std::cell::Cell<u64>,
    /// Whether it returned storage that was not its own.
    passed_on: std::cell::Cell<bool>,
    copied_input: std::cell::Cell<bool>,
}

/// One query set covers short nodes. Longer runs reserve the next whole batch.
const GROUP_PASSES: u32 = 64;

#[derive(Default)]
struct DispatchTimings {
    headless: bool,
    current: GpuTrace,
    pending: Vec<super::PendingTimings>,
}
impl DispatchTimings {
    fn flush(&mut self, gpu: &Gpu) {
        if let Some(result) = gpu.resolve_trace(std::mem::take(&mut self.current)) {
            self.pending.push(result);
        }
    }
}

pub(crate) struct Context<'a> {
    gpu: Held<'a>,
    owner: Owner,
    /// `None` outside nodes.
    node: Option<NodeRun<'a>>,
    timings: Option<Box<std::cell::RefCell<DispatchTimings>>>,
}

impl Gpu {
    /// A context whose resources are charged to `owner`, for work outside nodes.
    pub(crate) fn context(&self, owner: Owner) -> Context<'_> {
        Context {
            gpu: Held::Borrowed(self),
            owner,
            timings: None,
            node: None,
        }
    }

    /// The context for one run of a node of `kind` with these outputs,
    /// whose required ones the plan sizes at `planned_bytes`, reading an
    /// input of `input_extent`.
    pub(crate) fn node_context<'a>(
        &'a self,
        kind: &'static str,
        outputs: &'a [DeclaredOutput],
        planned_bytes: u64,
        input_extent: [u32; 2],
    ) -> Context<'a> {
        let run = self.attribution.begin_run(kind);
        Context {
            gpu: Held::Borrowed(self),
            owner: run.owner(),
            timings: None,
            node: Some(NodeRun {
                run,
                outputs,
                planned_bytes,
                input_pixels: u64::from(input_extent[0]) * u64::from(input_extent[1]),
                returned_bytes: Default::default(),
                passed_on: Default::default(),
                copied_input: Default::default(),
            }),
        }
    }

    /// A context on this executor charged to the test.
    #[cfg(test)]
    pub(crate) fn test_context(&self) -> Context<'_> {
        self.context(Owner::Test)
    }

    /// A test executor wrapped in a context charged to the test.
    #[cfg(test)]
    pub(crate) fn into_test_context(self) -> Context<'static> {
        Context {
            gpu: Held::Owned(Box::new(self)),
            owner: Owner::Test,
            timings: None,
            node: None,
        }
    }
}

impl Context<'static> {
    /// A context on the shared test device, charged to the test.
    #[cfg(test)]
    pub(crate) fn test() -> Self {
        Gpu::test_executor().into_test_context()
    }
}

impl Context<'_> {
    fn gpu(&self) -> &Gpu {
        match &self.gpu {
            Held::Borrowed(gpu) => gpu,
            #[cfg(test)]
            Held::Owned(gpu) => gpu,
        }
    }

    /// The executor, for tests that check its scheduling.
    #[cfg(test)]
    pub(crate) fn executor(&self) -> &Gpu {
        self.gpu()
    }

    pub(crate) fn prepare_color_field(&self) -> Result<()> {
        self.gpu().prepare_color_field()
    }

    pub(crate) fn limits(&self) -> wgpu::Limits {
        self.gpu().device.limits()
    }

    /// The output in `slot` at its declared size. It is the run's until
    /// the node returns it. Its contents are undefined: the node writes all
    /// of it before any read.
    pub(crate) fn output(&self, slot: usize) -> Result<ReadGuard> {
        let DeclaredOutput { name, bytes } = self.declared_output(slot);
        self.output_storage(name, bytes)
    }

    /// Packed masks and histograms accumulate into recycled words and need a clear first.
    pub(crate) fn zeroed_output(&self, slot: usize, label: &str) -> Result<ReadGuard> {
        self.storage(label, self.declared_output(slot).bytes)
    }

    pub(crate) fn declared_output(&self, slot: usize) -> DeclaredOutput {
        self.node
            .as_ref()
            .expect("only nodes declare outputs")
            .outputs[slot]
    }

    /// The node returned `buffer` as its output in `slot`. Storage this run
    /// holds moves to that output; an input it passed on keeps its owner.
    pub(crate) fn returned(&self, slot: usize, buffer: &ReadGuard) {
        if let Some(node) = &self.node {
            if buffer.owner() == self.owner {
                node.returned_bytes
                    .set(node.returned_bytes.get() + buffer.capacity());
                buffer.transfer(Owner::Output {
                    node: node.run.kind(),
                    output: node.outputs[slot].name,
                });
            } else {
                node.passed_on.set(true);
            }
        }
    }

    /// Learn what this node run took, after it has returned its outputs.
    /// Only a run that finished is learned: one that failed part way would
    /// teach too little. Nor is one that passed an input on as an output:
    /// a later run of its kind that writes that output would need more.
    pub(crate) fn learn(&self) -> Option<super::RunBytes> {
        let node = self.node.as_ref().filter(|node| !node.passed_on.get())?;
        Some(node.run.learn(
            node.planned_bytes,
            node.input_pixels,
            node.returned_bytes.get(),
        ))
    }

    pub(crate) fn upload<T: bytemuck::Pod>(&self, label: &str, values: &[T]) -> Result<ReadGuard> {
        let gpu = self.gpu();
        gpu.gate.before_gpu_step(gpu.tier());
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.upload",
            |fields| {
                fields
                    .str("label", label)
                    .u64("bytes", std::mem::size_of_val(values) as u64);
            },
        );
        crate::priority::checkpoint();
        gpu.check_size(std::mem::size_of_val(values) as u64)?;
        {
            let mut activity = gpu.activity.lock().expect("GPU activity counter");
            activity.upload_bytes += std::mem::size_of_val(values) as u64;
            activity.allocations += 1;
        }
        let contents: &[u8] = bytemuck::cast_slice(values);
        // Copies need the copy alignment. `create_buffer_init` would map the
        // buffer, and panics when GPU memory is full.
        let size = (contents.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
        // Staging can run out of memory too, after the buffer counts as held.
        let (buffer, charge) = gpu.recycler.hold_new(size, || -> Result<_> {
            let (buffer, charge) = gpu.allocate(self.owner, label, size, |device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    // The same usage as `storage`, so a later request can recycle it.
                    usage: STORAGE_USAGE,
                    mapped_at_creation: false,
                })
            })?;
            if let Some(mut staged) = gpu.stage(label, &buffer)? {
                staged.slice(..contents.len()).copy_from_slice(contents);
                staged.slice(contents.len()..).fill(0);
            }
            Ok((buffer, charge))
        })?;
        Ok(ReadGuard::recyclable(
            buffer,
            size,
            &gpu.recycler,
            charge,
            label,
        ))
    }

    /// Upload an immutable shared table once and reuse its GPU buffer while the
    /// CPU owner stays alive (bounded LRU, freed when memory is trimmed).
    pub(crate) fn upload_shared<T: bytemuck::Pod + Send + Sync + 'static>(
        &self,
        label: &str,
        values: &crate::recipe::Shared<T>,
    ) -> Result<ReadGuard> {
        let key = super::storage::UploadKey::Shared(values.weak_owner());
        if let Some(cached) = self.gpu().uploads.get(&key) {
            return Ok(cached);
        }
        let guard = self.upload(label, values)?;
        self.gpu().uploads.insert(key, guard.clone());
        Ok(guard)
    }

    /// Reuse a small immutable GPU table keyed by `(label, key)`, skipping both
    /// CPU construction and upload on a hit. Freed when memory is trimmed.
    pub(crate) fn cached_upload<T: bytemuck::Pod>(
        &self,
        key: [u64; 2],
        label: &'static str,
        build: impl FnOnce() -> Result<Vec<T>>,
    ) -> Result<ReadGuard> {
        let cache_key = super::storage::UploadKey::Keyed(label, key);
        if let Some(cached) = self.gpu().uploads.get(&cache_key) {
            return Ok(cached);
        }
        let values = build()?;
        let guard = self.upload(label, &values)?;
        self.gpu().uploads.insert(cache_key, guard.clone());
        Ok(guard)
    }

    pub(crate) fn upload_sensor(
        &self,
        label: &str,
        values: &crate::source::SensorSamples,
    ) -> Result<ReadGuard> {
        use crate::source::SensorSamples;
        if let SensorSamples::Float(values) = values {
            return self.upload(label, values);
        }
        let gpu = self.gpu();
        // Upload the 16-bit codes and widen them on the GPU. Converting on the
        // host wrote twice the bytes from one thread on every fresh render.
        let count = values.len();
        let (planes, pixels): (&[&[u16]], usize) = match values {
            SensorSamples::Unsigned(values) => (&[values.as_slice()], count),
            SensorSamples::UnsignedPlanes(planes) => {
                (&planes.each_ref().map(Vec::as_slice), planes[0].len())
            }
            SensorSamples::Float(_) => unreachable!(),
        };
        let packed_bytes =
            super::sensor_upload_bytes(values).ok_or("sensor upload size overflow")?;
        let bytes = count
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or("sensor upload size overflow")? as u64;
        gpu.gate.before_gpu_step(gpu.tier());
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.upload",
            |fields| {
                fields.str("label", label).u64("bytes", packed_bytes);
            },
        );
        crate::priority::checkpoint_or_cancel()?;
        // Fail before copying codes for an output `storage` would refuse.
        gpu.check_size(bytes)?;
        {
            let mut activity = gpu.activity.lock().expect("GPU activity counter");
            activity.upload_bytes += packed_bytes;
            activity.allocations += 1;
        }
        let (codes, charge) =
            gpu.allocate(self.owner, PACKED_SENSOR_LABEL, packed_bytes, |device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(PACKED_SENSOR_LABEL),
                    size: packed_bytes,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })?;
        let mut staged = gpu
            .stage(PACKED_SENSOR_LABEL, &codes)?
            .ok_or("an empty sensor upload")?;
        let mut offset = 0;
        for plane in planes {
            for input in
                bytemuck::cast_slice::<u16, u8>(plane).chunks(crate::priority::IO_CHUNK_BYTES)
            {
                crate::priority::checkpoint_or_cancel()?;
                staged
                    .slice(offset..offset + input.len())
                    .copy_from_slice(input);
                offset += input.len();
            }
        }
        staged.slice(offset..).fill(0);
        // Dropping the staging queues its copy, which must precede the widening.
        drop(staged);
        let codes = ReadGuard::new(codes, charge, PACKED_SENSOR_LABEL);
        let mut output = self.storage(label, bytes)?;
        let count = u32::try_from(count).map_err(|_| "sensor upload size overflow")?;
        let groups_x = count
            .div_ceil(SENSOR_WIDEN_WORKGROUP)
            .min(SENSOR_WIDEN_ROW_GROUPS);
        let row = groups_x * SENSOR_WIDEN_WORKGROUP;
        let params = self.uniform(&[
            count,
            u32::try_from(pixels).map_err(|_| "sensor upload size overflow")?,
            u32::from(planes.len() > 1),
            row,
        ])?;
        self.dispatch(
            shader::SENSOR_WIDEN,
            &mut [
                (0, Binding::Read(&codes)),
                (1, Binding::Read(&params)),
                (2, Binding::Write(output.write())),
            ],
            [groups_x, count.div_ceil(row)],
        );
        Ok(output)
    }

    pub(crate) fn uniform<T: bytemuck::Pod>(&self, value: &T) -> Result<ReadGuard> {
        let gpu = self.gpu();
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.uniform",
            |fields| {
                fields.u64("bytes", std::mem::size_of::<T>() as u64);
            },
        );
        {
            let mut activity = gpu.activity.lock().expect("GPU activity counter");
            activity.uniform_bytes += std::mem::size_of::<T>() as u64;
            activity.allocations += 1;
        }
        let contents = bytemuck::bytes_of(value);
        // The size `create_buffer_init` would give it.
        let size = (contents.len() as u64)
            .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
            .max(wgpu::COPY_BUFFER_ALIGNMENT);
        let (buffer, charge) = gpu.allocate(self.owner, UNIFORM_LABEL, size, |device| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(UNIFORM_LABEL),
                size,
                usage: wgpu::BufferUsages::UNIFORM,
                mapped_at_creation: true,
            })
        })?;
        // Written only once the buffer exists: a buffer that failed to
        // allocate has no mapping, which is why `create_buffer_init` panics.
        buffer
            .get_mapped_range_mut(..)
            .expect("a buffer created mapped")
            .slice(..contents.len())
            .copy_from_slice(contents);
        buffer.unmap();
        Ok(ReadGuard::new(buffer, charge, UNIFORM_LABEL))
    }

    /// Zero-initialized storage buffer. Recycled buffers are cleared before returning.
    pub(crate) fn storage(&self, label: &str, size: u64) -> Result<ReadGuard> {
        self.allocate_storage(self.owner, label, size, true)
    }

    /// Storage buffer whose entire `0..size` byte range will be unconditionally
    /// overwritten before any read. Skips clearing recycled buffers.
    pub(crate) fn output_storage(&self, label: &str, size: u64) -> Result<ReadGuard> {
        self.allocate_storage(self.owner, label, size, false)
    }

    fn allocate_storage(
        &self,
        owner: Owner,
        label: &str,
        size: u64,
        clear_reused: bool,
    ) -> Result<ReadGuard> {
        let gpu = self.gpu();
        gpu.check_size(size)?;
        let spare = gpu.recycler.take(size);
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.storage",
            |fields| {
                fields
                    .str("label", label)
                    .u64("bytes", size)
                    .bool("reused", spare.is_some());
            },
        );
        {
            let mut activity = gpu.activity.lock().expect("GPU activity counter");
            activity.storage_bytes += size;
            activity.allocations += 1;
            if spare.is_some() {
                activity.reused_bytes += size;
            }
        }
        let (buffer, charge) = match spare {
            Some((buffer, charge)) => {
                trace_buffers!(
                    "REUSE {size} {} clear={clear_reused} {label}",
                    buffer.size()
                );
                charge.transfer(owner);
                if clear_reused {
                    // Callers using `storage` rely on zeroed contents, as a fresh buffer provides.
                    let mut encoder =
                        gpu.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("Clear recycled storage"),
                            });
                    encoder.clear_buffer(&buffer, 0, Some(size));
                    gpu.submit(
                        encoder,
                        super::Work::transfer("clear recycled storage", size),
                    );
                }
                (buffer, charge)
            }
            None => gpu.recycler.hold_new(size, || {
                gpu.allocate(owner, label, size, |device| {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(label),
                        size,
                        usage: STORAGE_USAGE,
                        mapped_at_creation: false,
                    })
                })
            })?,
        };
        Ok(ReadGuard::recyclable(
            buffer,
            size,
            &gpu.recycler,
            charge,
            label,
        ))
    }

    /// Takes `input` as this node's own storage when the node is its only
    /// owner, so the node may rewrite it in place. Returns whether it did.
    pub(crate) fn take_for_rewrite(&self, input: &ReadGuard) -> bool {
        let exclusive = input.exclusive();
        if exclusive {
            input.transfer(self.owner);
        }
        exclusive
    }

    /// Storage a node may rewrite: the input itself when the node is its only
    /// owner, otherwise a copy, so retained and still-needed images stay unchanged.
    pub(crate) fn own_or_copy(&self, input: ReadGuard, label: &str) -> Result<ReadGuard> {
        if self.take_for_rewrite(&input) {
            return Ok(input);
        }
        let mut copy = self.output_storage(label, input.size())?;
        self.copy(&input, copy.write(), input.size());
        if let Some(node) = &self.node {
            node.copied_input.set(true);
        }
        Ok(copy)
    }

    pub(crate) fn copied_input(&self) -> bool {
        self.node
            .as_ref()
            .is_some_and(|node| node.copied_input.get())
    }

    pub(crate) fn copy(&self, source: &ReadGuard, target: WriteGuard<'_>, size: u64) {
        self.gpu().copy(source, target, size);
    }

    pub(crate) fn copy_ranges(
        &self,
        source: &ReadGuard,
        target: WriteGuard<'_>,
        ranges: impl IntoIterator<Item = [u64; 3]>,
    ) {
        self.gpu().copy_ranges(source, target, ranges);
    }

    pub(crate) fn timed(mut self, mode: crate::profile::Mode) -> Self {
        if mode.gpu() || crate::diagnostics::active_mode().gpu() {
            self.timings = Some(Box::new(std::cell::RefCell::new(DispatchTimings {
                headless: mode.gpu(),
                ..Default::default()
            })));
        }
        self
    }

    pub(crate) fn finish_timings(&mut self) -> Vec<super::PendingTimings> {
        let Some(timings) = self.timings.take() else {
            return Vec::new();
        };
        let mut timings = timings.into_inner();
        timings.flush(self.gpu());
        timings.pending
    }

    /// Standalone work has no graph to collect its measurements.
    pub(crate) fn profiled<T>(
        &self,
        profile: &mut Profile,
        run: impl FnOnce(&Context) -> Result<T>,
    ) -> Result<T> {
        let mut scope = self.gpu().context(self.owner).timed(profile.mode);
        let result = run(&scope)?;
        for pending in scope.finish_timings() {
            pending.collect(self.gpu(), profile)?;
        }
        Ok(result)
    }

    fn with_trace(&self, passes: u32, encode: impl FnOnce(&mut GpuTrace)) {
        let gpu = self.gpu();
        let Some(timings) = &self.timings else {
            // A pick or other standalone operation may have only the native recorder.
            let mut trace = gpu.trace(false, passes);
            encode(&mut trace);
            if trace.query.is_some() {
                gpu.resolve_trace(trace);
            }
            return;
        };
        let mut timings = timings.borrow_mut();
        if !timings.current.fits(passes) {
            timings.flush(gpu);
            timings.current = gpu.trace(timings.headless, GROUP_PASSES.max(passes));
        }
        encode(&mut timings.current);
    }

    /// For kernels with one input, one uniform and one output in slots 0–2.
    /// The logical dispatch grid can be smaller than the padded output.
    pub(crate) fn dispatch_unary_image(
        &self,
        kernel: Kernel,
        input: &ReadGuard,
        uniform: &ReadGuard,
        output: WriteGuard<'_>,
        extent: [u32; 2],
    ) {
        const WORKGROUP_SIDE: u32 = 8;
        #[cfg(test)]
        {
            let checks = &self.gpu().shader_checks[kernel.index()];
            assert!(
                checks.unary_image,
                "unexpected bindings for {}",
                kernel.label()
            );
            assert_eq!(
                checks.workgroup,
                [WORKGROUP_SIDE, WORKGROUP_SIDE, 1],
                "{}",
                kernel.label()
            );
        }
        self.dispatch(
            kernel,
            &mut [
                (0, Binding::Read(input)),
                (1, Binding::Read(uniform)),
                (2, Binding::Write(output)),
            ],
            extent.map(|length| length.div_ceil(WORKGROUP_SIDE)),
        )
    }

    pub(crate) fn dispatch(
        &self,
        kernel: Kernel,
        buffers: &mut [(u32, Binding<'_>)],
        groups: [u32; 2],
    ) {
        self.with_trace(1, |trace| {
            self.gpu().dispatch(kernel, buffers, groups, trace)
        });
    }

    pub(crate) fn field_dispatch(
        &self,
        kernel: Kernel,
        resources: &mut [(u32, ReadGuard)],
        groups: u32,
    ) {
        self.with_trace(1, |trace| {
            self.gpu().field_dispatch(kernel, resources, groups, trace)
        });
    }

    pub(crate) fn field_batch(&self, tasks: &[(Kernel, u32)], resources: &mut [(u32, ReadGuard)]) {
        self.field_batch_as(tasks, resources, Kernel::label);
    }

    pub(crate) fn field_batch_as(
        &self,
        tasks: &[(Kernel, u32)],
        resources: &mut [(u32, ReadGuard)],
        stage: impl Fn(Kernel) -> &'static str,
    ) {
        self.with_trace(tasks.len() as u32, |trace| {
            self.gpu().field_batch(tasks, resources, trace, stage)
        });
    }

    pub(crate) fn view(
        &self,
        input: &ReadGuard,
        params: &crate::nodes::sensor::calibration::EncodeParams,
        sampling: &crate::image::SamplingUniform,
        texture: &wgpu::TextureView,
        kernel: Kernel,
    ) -> Result<()> {
        let uniform = self.uniform(params)?;
        let sampling = self.uniform(sampling)?;
        self.with_trace(1, |trace| {
            self.gpu().dispatch_entries(
                kernel,
                &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: input.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: uniform.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(texture),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: sampling.binding(),
                    },
                ],
                [params.output[0].div_ceil(8), params.output[1].div_ceil(8)],
                trace,
            )
        });
        Ok(())
    }

    pub(crate) fn readback(&self, source: &ReadGuard) -> Result<Vec<u8>> {
        self.gpu().readback(source)
    }
}
