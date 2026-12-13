//! Offscreen mode: the demo renders into an image, not a window.
//!
//! `BISTRO_HEADLESS=1` runs the demo with no operating-system window and no
//! swap chain. The picture is drawn into a texture of the size the window
//! would have had (`--width`, `--height`), and screenshots are read from it.
//! Everything else is as in a window: the same camera, the same menus drawn
//! over it, the same dev API.
//!
//! It is for machines whose display cannot be counted on: a build server, a
//! test machine, a desktop reached over a remote session. A window's frames
//! go through the display's compositor; with the session disconnected or the
//! screen asleep, taking the next swap chain image waits for a second and
//! gives up, and the demo runs at one frame a second, vsync or not. An image
//! waits for nobody.
//!
//! Frames are not paced by a display here, so the frame rate is the
//! renderer's own: `BISTRO_HEADLESS=1` runs as fast as it can, as with vsync
//! off, and `BISTRO_HEADLESS=<fps>` (2 or more) holds it to that rate.
//!
//! One thing a swap chain does for a window has to be done by hand here. A
//! window cannot start a frame until the display has given back one of its
//! few images, so the CPU is never more than a frame or two ahead of the GPU.
//! An image is always free. Where the GPU is the slower of the two, frames
//! would be recorded faster than they are drawn and pile up behind it, each
//! holding its buffers: thousands of them alive at once, and wgpu's per-pass
//! tables, which are as long as the most buffers there have ever been, stay
//! that long for the rest of the run. So the frame rate fell after any heavy
//! stretch and never came back (CHALLENGES.md, W25). [`OffscreenPlugin`]
//! holds each frame until the one [`FRAMES_IN_FLIGHT`] before it is drawn.
//!
//! The demo's `Window` is still in the world, with its size, so what reads it
//! (the menus' layout, the upscalers' output size, the dev API's report) is
//! unchanged; without the window plugin's event loop it never becomes a real
//! window and has no surface.

use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::Duration;

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        renderer::{RenderDevice, RenderQueue},
        view::screenshot::Screenshot,
    },
};

pub(crate) const ENV: &str = "BISTRO_HEADLESS";

/// How many frames the CPU may be ahead of the GPU. A swap chain of three
/// images allows a window two; an RTX 3050 Ti stalled inside `queue.submit`
/// with two here (130 ms, eight times in three hundred frames), now and
/// then with three, and not with four, and an RTX 4090 does not care
/// (CHALLENGES.md, W29). Four is still a queue with an end, which is what
/// W25 needs.
const FRAMES_IN_FLIGHT: usize = 4;

/// `BISTRO_FRAMES_IN_FLIGHT=n` sets another depth, for finding what the wait
/// costs on a GPU; `0` is no wait at all, which is W25 again.
const FRAMES_IN_FLIGHT_ENV: &str = "BISTRO_FRAMES_IN_FLIGHT";

fn frames_in_flight() -> usize {
    static DEPTH: OnceLock<usize> = OnceLock::new();
    *DEPTH.get_or_init(|| {
        std::env::var(FRAMES_IN_FLIGHT_ENV)
            .ok()
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(FRAMES_IN_FLIGHT)
    })
}

/// How long a frame waits for the GPU before it goes on regardless. A frame
/// that takes this long is a lost device, and waiting for it for ever would
/// hang the demo where it should report the loss.
const GPU_WAIT: Duration = Duration::from_secs(5);

/// Offscreen mode's part in the render world: the back pressure a swap chain
/// gives a window (see the module's text). Does nothing in a window.
pub(crate) struct OffscreenPlugin;

impl Plugin for OffscreenPlugin {
    fn build(&self, app: &mut App) {
        if pace().is_none() || frames_in_flight() == 0 {
            return;
        }
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(Render, wait_for_gpu.in_set(RenderSystems::Cleanup));
        }
    }
}

/// Ends the frame by waiting for the GPU to finish the frame
/// [`FRAMES_IN_FLIGHT`] before this one.
fn wait_for_gpu(
    queue: Res<RenderQueue>,
    device: Res<RenderDevice>,
    mut frames: Local<VecDeque<wgpu::SubmissionIndex>>,
) {
    // An empty submission is a mark the GPU reaches when everything this
    // frame submitted before it is done.
    frames.push_back(queue.submit(std::iter::empty()));
    while frames.len() > frames_in_flight() {
        let Some(oldest) = frames.pop_front() else {
            break;
        };
        // A timeout or a lost device is reported by the renderer itself.
        let _ = device.poll(bevy::render::render_resource::PollType::Wait {
            submission_index: Some(oldest),
            timeout: Some(GPU_WAIT),
        });
    }
}

static TARGET: OnceLock<Handle<Image>> = OnceLock::new();

/// Whether the demo runs offscreen, and at what pace: `None` in a window,
/// `Some(ZERO)` as fast as it can, `Some(period)` held to a frame rate.
pub(crate) fn pace() -> Option<Duration> {
    let value = std::env::var(ENV).ok()?;
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => None,
        other => match other.parse::<f64>() {
            Ok(fps) if fps >= 2.0 => Some(Duration::from_secs_f64(1.0 / fps)),
            _ => Some(Duration::ZERO),
        },
    }
}

/// Makes the image the view is drawn into, once.
pub(crate) fn make_target(images: &mut Assets<Image>, width: u32, height: u32) -> Handle<Image> {
    TARGET
        .get_or_init(|| {
            let mut image = Image::new_uninit(
                Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::RENDER_WORLD,
            );
            // Drawn into, read back for screenshots, and sampled by nothing.
            image.texture_descriptor.usage = TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_SRC
                | TextureUsages::TEXTURE_BINDING;
            images.add(image)
        })
        .clone()
}

/// The image the view is drawn into, in offscreen mode.
pub(crate) fn target() -> Option<Handle<Image>> {
    TARGET.get().cloned()
}

/// A screenshot of what the demo shows: the window's next frame, or the
/// offscreen image's.
pub(crate) fn screenshot() -> Screenshot {
    match target() {
        Some(image) => Screenshot::image(image),
        None => Screenshot::primary_window(),
    }
}
