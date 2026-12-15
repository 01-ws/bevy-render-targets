//! The device's local memory, read from the graphics API under wgpu.
//!
//! wgpu 30 has no safe API for how much memory a device has, how much of it
//! the driver lets this process use, or how much it uses (CHALLENGES W22).
//! wgpu-hal hands out the raw objects, and each API has a query:
//!
//! - Vulkan: `VK_EXT_memory_budget`, chained to
//!   `vkGetPhysicalDeviceMemoryProperties2`. wgpu-hal enables the extension
//!   wherever the driver has it (not on RADV, where it is taken out for a
//!   Mesa bug). Its heap sizes, without the extension, give the total.
//! - DirectX 12: `IDXGIAdapter3::QueryVideoMemoryInfo`, local segment group,
//!   on the adapter (a D3D12 device is no `IDXGIDevice`, so it is not found
//!   from the device). `DXGI_ADAPTER_DESC1::DedicatedVideoMemory` is the
//!   total; with `SharedSystemMemory` for an integrated GPU.
//! - Metal: `MTLDevice.recommendedMaxWorkingSetSize` is the budget and the
//!   total, `currentAllocatedSize` what is in use.
//!
//! Elsewhere (GL, WebGPU) nothing is known and the memory gate does nothing.
//! The figures are the driver's own and move as it reserves memory; they are
//! read a couple of times a second, not per allocation.
//!
//! Based on an earlier patch (`bevy_upscalers/src/memory.rs`): its Vulkan
//! query is this one, restricted to the device's largest
//! local heap; its DirectX 12 query asked the device for an `IDXGIDevice`,
//! which a D3D12 device does not have, so it is read from the adapter here.

/// What the driver reports for the device's local memory, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// What this process has allocated in it.
    pub used: u64,
    /// What the driver lets this process use: the total, less what the
    /// system and other processes hold. It moves.
    pub budget: u64,
}

/// What the device has, read once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalMemory {
    /// The size of the device's local memory, in bytes.
    pub total: u64,
    /// The device shares the system's memory (Apple silicon, an integrated
    /// GPU): `total` is not memory of its own.
    pub unified: bool,
}

/// The budget and use of `device`'s local memory, and the API they came
/// from; `None` where the backend does not say.
pub fn budget(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Option<(Reading, &'static str)> {
    #[cfg(not(any(target_arch = "wasm32", target_vendor = "apple")))]
    if let Some(reading) = vulkan::budget(device) {
        return Some((reading, "VK_EXT_memory_budget"));
    }
    #[cfg(windows)]
    if let Some(reading) = dx12::budget(adapter) {
        return Some((reading, "DXGI QueryVideoMemoryInfo"));
    }
    #[cfg(target_vendor = "apple")]
    if let Some(reading) = metal::budget(device) {
        return Some((reading, "MTLDevice working set"));
    }
    let _ = (device, adapter);
    None
}

/// How much local memory the device has; `None` where the backend does not
/// say.
pub fn local_memory(
    device: &wgpu::Device,
    adapter: &wgpu::Adapter,
    integrated: bool,
) -> Option<LocalMemory> {
    #[cfg(not(any(target_arch = "wasm32", target_vendor = "apple")))]
    if let Some(total) = vulkan::total(device) {
        return Some(LocalMemory {
            total,
            unified: integrated,
        });
    }
    #[cfg(windows)]
    if let Some(total) = dx12::total(adapter, integrated) {
        return Some(LocalMemory {
            total,
            unified: integrated,
        });
    }
    #[cfg(target_vendor = "apple")]
    if let Some(reading) = metal::budget(device) {
        return Some(LocalMemory {
            total: reading.budget,
            unified: true,
        });
    }
    let _ = (device, adapter, integrated);
    None
}

#[cfg(not(any(target_arch = "wasm32", target_vendor = "apple")))]
mod vulkan {
    use ash::vk;
    use wgpu::hal::api::Vulkan;

    use super::Reading;

    /// The device-local heap textures and buffers go to: the largest. A
    /// discrete GPU without resizable BAR has a second, small one (the
    /// 256 MB the CPU can write), which is no room for them.
    fn main_heap(properties: &vk::PhysicalDeviceMemoryProperties) -> Option<usize> {
        properties
            .memory_heaps_as_slice()
            .iter()
            .enumerate()
            .filter(|(_, heap)| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .max_by_key(|(_, heap)| heap.size)
            .map(|(index, _)| index)
    }

    pub(super) fn budget(device: &wgpu::Device) -> Option<Reading> {
        // SAFETY: the device is alive; its handles are only read, here, and
        // no other `as_hal` guard is held by this thread.
        let hal = unsafe { device.as_hal::<Vulkan>() }?;
        if !hal
            .enabled_device_extensions()
            .contains(&ash::ext::memory_budget::NAME)
        {
            return None;
        }
        let shared = hal.shared_instance();
        // `vkGetPhysicalDeviceMemoryProperties2` is core in 1.1; wgpu's
        // instances are 1.1 or later wherever the driver is.
        if shared.instance_api_version() < vk::API_VERSION_1_1 {
            return None;
        }
        let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
        let mut properties = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
        // SAFETY: a query on the device's own physical device; `budget` is
        // chained and outlives the call; the extension is enabled.
        unsafe {
            shared
                .raw_instance()
                .get_physical_device_memory_properties2(hal.raw_physical_device(), &mut properties);
        }
        let memory = properties.memory_properties;
        let heap = main_heap(&memory)?;
        let reading = Reading {
            used: budget.heap_usage[heap],
            budget: budget.heap_budget[heap],
        };
        (reading.budget > 0).then_some(reading)
    }

    pub(super) fn total(device: &wgpu::Device) -> Option<u64> {
        // SAFETY: as in `budget`.
        let hal = unsafe { device.as_hal::<Vulkan>() }?;
        // SAFETY: a Vulkan 1.0 query on the device's own physical device.
        let memory = unsafe {
            hal.shared_instance()
                .raw_instance()
                .get_physical_device_memory_properties(hal.raw_physical_device())
        };
        let heap = main_heap(&memory)?;
        Some(memory.memory_heaps[heap].size)
    }
}

#[cfg(windows)]
mod dx12 {
    use wgpu::hal::api::Dx12;
    use windows::Win32::Graphics::Dxgi::{
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
    };

    use super::Reading;

    pub(super) fn budget(adapter: &wgpu::Adapter) -> Option<Reading> {
        // SAFETY: the adapter is alive; it is only read.
        let hal = unsafe { adapter.as_hal::<Dx12>() }?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a read-only query of the adapter's first node into `info`.
        unsafe {
            hal.raw_adapter()
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
        }
        .ok()?;
        let reading = Reading {
            used: info.CurrentUsage,
            budget: info.Budget,
        };
        (reading.budget > 0).then_some(reading)
    }

    /// An integrated GPU's dedicated memory is only what the firmware set
    /// aside (128 MB on an Intel Iris Xe): its textures go to the shared system
    /// memory Windows gives it (half the RAM), which is its total with that.
    pub(super) fn total(adapter: &wgpu::Adapter, integrated: bool) -> Option<u64> {
        // SAFETY: as in `budget`.
        let hal = unsafe { adapter.as_hal::<Dx12>() }?;
        // SAFETY: a read-only description of the adapter.
        let description = unsafe { hal.raw_adapter().GetDesc1() }.ok()?;
        let dedicated = description.DedicatedVideoMemory as u64;
        let total = if integrated {
            dedicated + description.SharedSystemMemory as u64
        } else {
            dedicated
        };
        Some(total).filter(|total| *total > 0)
    }
}

#[cfg(target_vendor = "apple")]
mod metal {
    use objc2_metal::MTLDevice;
    use wgpu::hal::api::Metal;

    use super::Reading;

    pub(super) fn budget(device: &wgpu::Device) -> Option<Reading> {
        // SAFETY: the device is alive; it is only read.
        let hal = unsafe { device.as_hal::<Metal>() }?;
        let raw = hal.raw_device();
        // Both are plain getters of the device.
        #[allow(unused_unsafe)]
        let (budget, used) = unsafe {
            (
                raw.recommendedMaxWorkingSetSize(),
                raw.currentAllocatedSize() as u64,
            )
        };
        (budget > 0).then_some(Reading { used, budget })
    }
}
