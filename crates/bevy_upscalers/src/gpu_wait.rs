//! Waiting for the GPU, but not forever.
//!
//! Everything an upscaler or a frame generator lets go of has to be done on the GPU first: releasing
//! what it still runs loses the device. A GPU that hangs never gets done, and a wait without an end
//! hangs the renderer with it, with nothing in the log. These waits end after [`LIMIT`], say so, and
//! leave the caller to keep what may still be in use rather than release it.

use std::time::Duration;

use bevy::log::error;

/// Longer than Windows lets a GPU take for anything (two seconds, then it resets it), and than a
/// frame takes anywhere.
pub(crate) const LIMIT: Duration = Duration::from_secs(10);

/// Waits until the GPU is done with everything submitted to `device` so far. `false` if it was not
/// done within [`LIMIT`], which is logged as an error with `what` waited.
pub(crate) fn wait_for_gpu(device: &wgpu::Device, what: &str) -> bool {
    match device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: Some(LIMIT),
    }) {
        Ok(_) => true,
        Err(wgpu::PollError::Timeout) => {
            gave_up(what);
            false
        }
        // Not given an index: cannot happen, and is no reason to keep anything.
        Err(wgpu::PollError::WrongSubmissionIndex(..)) => true,
    }
}

fn gave_up(what: &str) {
    error!(
        "{what}: the GPU was not done after {} s; what it may still use is kept, not released",
        LIMIT.as_secs()
    );
}

/// Waits until `fence` reaches `value`. `false` if it did not within [`LIMIT`], which is logged as
/// an error with `what` waited.
///
/// A device that was removed signals every value: that wait ends at once.
#[cfg(all(windows, any(dlss, feature = "fsr4", feature = "xess")))]
pub(crate) fn wait_for_fence(
    fence: &windows::Win32::Graphics::Direct3D12::ID3D12Fence,
    value: u64,
    what: &str,
) -> bool {
    use std::time::Instant;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::core::PCWSTR;

    // SAFETY: plain Win32 and Direct3D 12 on live objects; the event is only closed once the fence
    // has signalled it.
    unsafe {
        if fence.GetCompletedValue() >= value {
            return true;
        }
        let Ok(event) = CreateEventW(None, false, false, PCWSTR::null()) else {
            // Without an event the call itself waits, for as long as it takes.
            let _ = fence.SetEventOnCompletion(value, HANDLE::default());
            return true;
        };
        let start = Instant::now();
        let done = fence.SetEventOnCompletion(value, event).is_ok()
            && loop {
                if WaitForSingleObject(event, 100) == WAIT_OBJECT_0
                    || fence.GetCompletedValue() >= value
                {
                    break true;
                }
                if start.elapsed() >= LIMIT {
                    break false;
                }
            };
        if done {
            let _ = CloseHandle(event);
        } else {
            // The fence may still signal it: a closed handle may be another object's by then.
            gave_up(what);
        }
        done
    }
}
