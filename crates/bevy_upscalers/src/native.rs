//! Direct3D 12 command lists for vendor upscalers.
//!
//! wgpu does not hand out its command lists, so a native upscaler records into
//! its own list. It is submitted to wgpu's queue after the wgpu command buffers
//! recorded for the view so far, exactly like the DLSS DX12 path in this crate.

use wgpu::hal::api::Dx12;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, ID3D12CommandAllocator,
    ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList,
};
use windows::core::Interface;

use crate::FrameGenError;

pub(crate) struct CommandLists {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    submitted: u64,
    lists: Vec<List>,
}

struct List {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    done: u64,
    kept: Vec<wgpu::Texture>,
}

impl CommandLists {
    fn new(device: &wgpu::Device) -> Result<Self, FrameGenError> {
        // SAFETY: the interfaces are reference counted, and cloned.
        unsafe {
            let hal = device
                .as_hal::<Dx12>()
                .ok_or_else(|| FrameGenError::Native("not a DirectX 12 device".into()))?;
            let device = hal.raw_device().clone();
            let queue = hal.raw_queue().clone();
            let fence = device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .map_err(failed)?;
            Ok(Self {
                device,
                queue,
                fence,
                submitted: 0,
                lists: Vec::new(),
            })
        }
    }

    /// Waits for everything executed so far, and lets go of what it used. `false`, keeping it all,
    /// if the GPU was not done in time (see [`crate::gpu_wait`]).
    pub fn wait(&mut self) -> bool {
        if !crate::gpu_wait::wait_for_fence(&self.fence, self.submitted, "a native upscaler") {
            return false;
        }
        for list in &mut self.lists {
            list.kept.clear();
        }
        true
    }

    fn execute(
        &mut self,
        what: &'static str,
        kept: Vec<wgpu::Texture>,
        f: impl FnOnce(&ID3D12GraphicsCommandList) -> Result<(), FrameGenError>,
    ) -> Result<(), FrameGenError> {
        // SAFETY: plain Direct3D 12: an allocator is only reset once the GPU is
        // done with what was allocated from it, and a list only executed once it
        // is closed.
        unsafe {
            let done = self.fence.GetCompletedValue();
            for list in &mut self.lists {
                if list.done <= done {
                    list.kept.clear();
                }
            }
            let free = self.lists.iter().position(|list| list.done <= done);
            let index = match free {
                Some(index) => {
                    let List {
                        allocator, list, ..
                    } = &self.lists[index];
                    allocator.Reset().map_err(failed)?;
                    list.Reset(allocator, None).map_err(failed)?;
                    index
                }
                None => {
                    let allocator: ID3D12CommandAllocator = self
                        .device
                        .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                        .map_err(failed)?;
                    let list: ID3D12GraphicsCommandList = self
                        .device
                        .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None)
                        .map_err(failed)?;
                    self.lists.push(List {
                        allocator,
                        list,
                        done: 0,
                        kept: Vec::new(),
                    });
                    self.lists.len() - 1
                }
            };
            let slot = &mut self.lists[index];
            let result = f(&slot.list);
            // Closed whatever happened, or it cannot be reset again.
            slot.list.Close().map_err(failed)?;
            result.map_err(|error| FrameGenError::Native(format!("{what}: {error}")))?;
            let raw: ID3D12CommandList = slot.list.cast().map_err(failed)?;
            self.queue.ExecuteCommandLists(&[Some(raw)]);
            self.submitted += 1;
            slot.done = self.submitted;
            slot.kept = kept;
            self.queue
                .Signal(&self.fence, self.submitted)
                .map_err(failed)
        }
    }
}

// Releasing an allocator or a list the GPU still executes removes the device. Whoever owns these
// may also wait first (before destroying a context the lists use), and then this is quick.
impl Drop for CommandLists {
    fn drop(&mut self) {
        if !self.wait() {
            // The GPU may still run them: kept, rather than the device lost.
            std::mem::forget(std::mem::take(&mut self.lists));
        }
    }
}

/// Has `f` record into a command list and executes it on wgpu's queue.
///
/// `kept` are textures the recording uses: they live until the GPU is done.
pub(crate) fn execute(
    lists: &mut Option<CommandLists>,
    device: &wgpu::Device,
    what: &'static str,
    kept: Vec<wgpu::Texture>,
    f: impl FnOnce(&ID3D12GraphicsCommandList) -> Result<(), FrameGenError>,
) -> Result<(), FrameGenError> {
    let lists = match lists {
        Some(lists) => lists,
        None => lists.insert(CommandLists::new(device)?),
    };
    lists.execute(what, kept, f)
}

/// A cloned reference to the raw DX12 resource of a wgpu texture.
///
/// The texture must stay alive until the recording has completed; callers keep
/// it in [`execute`]'s `kept` list. The COM reference keeps the D3D12 resource
/// itself alive independently of the temporary wgpu-hal wrapper.
pub(crate) fn raw_resource(
    texture: &wgpu::Texture,
) -> windows::Win32::Graphics::Direct3D12::ID3D12Resource {
    // SAFETY: the caller established the texture is a DX12 texture, and keeps it
    // alive until the submitted work is done.
    unsafe {
        texture
            .as_hal::<Dx12>()
            .expect("a DirectX 12 texture")
            .raw_resource()
            .clone()
    }
}

fn failed(error: windows::core::Error) -> FrameGenError {
    FrameGenError::Native(format!("DirectX 12: {error}"))
}
