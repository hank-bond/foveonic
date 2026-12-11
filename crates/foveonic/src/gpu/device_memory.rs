//! Reads what the device reports about its memory. wgpu does not expose
//! these numbers, so each backend has a small reader through wgpu's backend
//! access, and nothing outside this module knows which backend it is on.
//! The engine's GPU limit is derived here from what the device reports.

/// What the device reports about its memory, `None` where it reports
/// nothing, with the build's fixed limit and how it counts the two totals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct DeviceMemory {
    /// The device's own memory: device-local heaps on Vulkan, dedicated
    /// video memory on DX12. Metal reports none.
    pub size_bytes: Option<u64>,
    /// What this process may use now: the driver's budget on Vulkan and DX12,
    /// which already leaves out other processes and the display, and the
    /// recommended working set on Metal.
    pub budget_bytes: Option<u64>,
    /// What this process uses now.
    pub usage_bytes: Option<u64>,
    /// Whether CPU and GPU memory count as one total or two.
    pub pool: MemoryPool,
    /// The build's GPU limit, used where the device reports no memory.
    pub fixed_limit_bytes: Option<u64>,
}

/// How the engine counts CPU and GPU memory on a device, decided once when
/// the device is made. Memory policy reads only this.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub enum MemoryPool {
    /// CPU and GPU share one memory, counted as one total: everywhere but
    /// beside a discrete GPU, where the build has no CPU ceiling of its own.
    Shared,
    /// CPU and GPU memory count as two totals: beside a discrete GPU, or in
    /// a build whose CPU ceiling stands apart from the GPU's memory.
    #[default]
    Separate,
}

/// Kept clear of the engine's work on the device: the display, the GUI's
/// textures, upload staging and driver memory the engine does not see.
const MARGIN_PERCENT: u64 = 10;
const MIN_MARGIN_BYTES: u64 = 256 << 20;

impl DeviceMemory {
    /// The most the engine lets this process use on the device: the live
    /// budget where the device reports one, otherwise its size, less a
    /// margin. Where it reports neither, the build's fixed limit, if any.
    pub fn limit_bytes(&self) -> Option<u64> {
        let Some(available) = self.budget_bytes.or(self.size_bytes) else {
            return self.fixed_limit_bytes;
        };
        let margin = (available / 100 * MARGIN_PERCENT).max(MIN_MARGIN_BYTES);
        Some(available.saturating_sub(margin))
    }

    /// What other processes and the display take: the device's size less
    /// this process's budget. Metal reports no size, so it is unknown there.
    pub fn others_bytes(&self) -> Option<u64> {
        Some(self.size_bytes?.saturating_sub(self.budget_bytes?))
    }

    /// The usage less the `counted` bytes the engine knows of: what it cannot
    /// see, such as the GUI's textures, wgpu's own resources and driver padding.
    pub(super) fn untracked(&self, counted: u64) -> Option<i64> {
        let usage = i64::try_from(self.usage_bytes?).ok()?;
        usage.checked_sub(i64::try_from(counted).ok()?)
    }
}

pub(super) fn read(device: &wgpu::Device) -> DeviceMemory {
    with_build(
        read_backend(device),
        device.adapter_info().device_type,
        &crate::platform::CAPABILITIES,
    )
}

/// How `device` counts CPU and GPU memory: the same answer for the device's
/// lifetime, since it follows from the adapter and the build alone.
pub(super) fn pool(device: &wgpu::Device) -> MemoryPool {
    pool_of(
        device.adapter_info().device_type,
        &crate::platform::CAPABILITIES,
    )
}

/// A build with its own CPU ceiling, such as a browser's module heap, counts
/// GPU memory apart from it whatever the hardware shares.
fn pool_of(
    device_type: wgpu::DeviceType,
    capabilities: &crate::platform::Capabilities,
) -> MemoryPool {
    if device_type != wgpu::DeviceType::DiscreteGpu && capabilities.cpu_memory_bytes.is_none() {
        MemoryPool::Shared
    } else {
        MemoryPool::Separate
    }
}

/// Add what the build knows to what the backend reports.
fn with_build(
    memory: DeviceMemory,
    device_type: wgpu::DeviceType,
    capabilities: &crate::platform::Capabilities,
) -> DeviceMemory {
    DeviceMemory {
        pool: pool_of(device_type, capabilities),
        fixed_limit_bytes: capabilities.gpu_memory_bytes,
        ..memory
    }
}

fn read_backend(device: &wgpu::Device) -> DeviceMemory {
    #[cfg(macos)]
    if let Some(memory) = metal::read(device) {
        return memory;
    }
    #[cfg(any(windows, linux))]
    if let Some(memory) = vulkan::read(device) {
        return memory;
    }
    #[cfg(windows)]
    if let Some(memory) = dx12::read(device) {
        return memory;
    }
    let _ = device;
    DeviceMemory::default()
}

#[cfg(test)]
#[path = "device_memory_test.rs"]
mod tests;

#[cfg(macos)]
mod metal {
    use objc2_metal::MTLDevice;

    pub(super) fn read(device: &wgpu::Device) -> Option<super::DeviceMemory> {
        // SAFETY: the raw device is only queried, never destroyed.
        let device = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }?;
        let raw = device.raw_device();
        Some(super::DeviceMemory {
            size_bytes: None,
            budget_bytes: Some(raw.recommendedMaxWorkingSetSize()),
            usage_bytes: Some(raw.currentAllocatedSize() as u64),
            ..Default::default()
        })
    }
}

#[cfg(any(windows, linux))]
mod vulkan {
    use ash::vk;

    pub(super) fn read(device: &wgpu::Device) -> Option<super::DeviceMemory> {
        // SAFETY: the raw instance and physical device are only queried.
        let device = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
        let instance = device.shared_instance();
        let physical = device.raw_physical_device();
        // wgpu leaves the extension off where it misreports, as on RADV.
        let budgeted = instance.instance_api_version() >= vk::API_VERSION_1_1
            && device
                .enabled_device_extensions()
                .contains(&ash::ext::memory_budget::NAME);
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let memory = if budgeted {
            let mut properties =
                vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
            // SAFETY: the extension is enabled and the instance is Vulkan 1.1.
            // The extension requires `VK_KHR_get_physical_device_properties2`
            // or a 1.1 device, so the query exists on this physical device.
            unsafe {
                instance
                    .raw_instance()
                    .get_physical_device_memory_properties2(physical, &mut properties)
            };
            properties.memory_properties
        } else {
            // SAFETY: the physical device belongs to this instance.
            unsafe {
                instance
                    .raw_instance()
                    .get_physical_device_memory_properties(physical)
            }
        };
        let local: Vec<usize> = (0..memory.memory_heap_count as usize)
            .filter(|&heap| {
                memory.memory_heaps[heap]
                    .flags
                    .contains(vk::MemoryHeapFlags::DEVICE_LOCAL)
            })
            .collect();
        let sum = |values: &[u64]| local.iter().map(|&heap| values[heap]).sum::<u64>();
        let sizes: Vec<u64> = memory.memory_heaps.iter().map(|heap| heap.size).collect();
        Some(super::DeviceMemory {
            size_bytes: Some(sum(&sizes)),
            budget_bytes: budgeted.then(|| sum(&budget.heap_budget)),
            usage_bytes: budgeted.then(|| sum(&budget.heap_usage)),
            ..Default::default()
        })
    }
}

#[cfg(windows)]
mod dx12 {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory4, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_QUERY_VIDEO_MEMORY_INFO,
    };

    pub(super) fn read(device: &wgpu::Device) -> Option<super::DeviceMemory> {
        // SAFETY: the raw device is only queried, never destroyed.
        let device = unsafe { device.as_hal::<wgpu::hal::api::Dx12>() }?;
        // SAFETY: plain DXGI queries on the device's own adapter.
        unsafe {
            let luid = device.raw_device().GetAdapterLuid();
            let factory: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
            let adapter: IDXGIAdapter3 = factory.EnumAdapterByLuid(luid).ok()?;
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                .ok()?;
            let description = adapter.GetDesc1().ok()?;
            Some(super::DeviceMemory {
                size_bytes: Some(description.DedicatedVideoMemory as u64),
                budget_bytes: Some(info.Budget),
                usage_bytes: Some(info.CurrentUsage),
                ..Default::default()
            })
        }
    }
}
