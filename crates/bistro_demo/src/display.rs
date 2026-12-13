//! How frames reach the display, and the debug view's switches: what the
//! Display and Debug menus change (`settings.rs` draws the menus).
//!
//! - Vsync and the FPS limit ([`Presentation`]). A benchmark presents without
//!   vsync and without a limit (see `bench.rs`) and puts them back after.
//! - The debug view ([`DebugView`]): the performance overlay, the position
//!   readout, and passes switched off to see what each adds. They are not
//!   settings: the scene is meant to be seen with every pass on.

use std::time::{Duration, Instant};

use bevy::{
    pbr::ScreenSpaceTransmission, post_process::bloom::Bloom, prelude::*, window::PresentMode,
};

use crate::{MainView, PlaceText, StatsRoot, bench::Bench, env_parse};

/// The FPS limits the Display menu steps through; `None` is no limit.
pub(crate) const FPS_LIMITS: [Option<u32>; 8] = [
    None,
    Some(30),
    Some(60),
    Some(90),
    Some(120),
    Some(144),
    Some(165),
    Some(240),
];

/// Vsync and the FPS limit.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Presentation {
    /// Frames wait for the display's refresh.
    pub vsync: bool,
    /// The kind of vsync. `BISTRO_PRESENT=vsync` (the default) is strict: a
    /// frame that misses a refresh waits for the next one. `relaxed` shows a
    /// late frame at once, and on Vulkan that tears whenever a frame takes
    /// longer than a refresh (above 8.3 ms on a 120 Hz panel). `mailbox`
    /// replaces a waiting frame with a newer one. `immediate` starts with
    /// vsync off.
    synced: PresentMode,
    /// The most frames a second, or none (`BISTRO_FPS_LIMIT=n`).
    pub fps_limit: Option<u32>,
}

impl Presentation {
    pub(crate) fn from_env() -> Self {
        let (vsync, synced) = std::env::var("BISTRO_PRESENT")
            .ok()
            .and_then(|name| present_from_name(&name))
            .unwrap_or((true, PresentMode::Fifo));
        Self {
            vsync,
            synced,
            fps_limit: env_parse::<u32>("BISTRO_FPS_LIMIT").filter(|fps| *fps > 0),
        }
    }

    /// Presents as `BISTRO_PRESENT=name` would have started it (the VSync row
    /// then shows the result); `false` for a name it does not know.
    pub(crate) fn set_present(&mut self, name: &str) -> bool {
        let Some((vsync, synced)) = present_from_name(name) else {
            return false;
        };
        self.vsync = vsync;
        self.synced = synced;
        true
    }

    /// The window's present mode.
    pub(crate) fn mode(&self) -> PresentMode {
        if self.vsync {
            self.synced
        } else {
            PresentMode::AutoNoVsync
        }
    }
}

/// Vsync and its kind for a `BISTRO_PRESENT` name: `vsync` (strict),
/// `relaxed`, `mailbox` or `immediate` (vsync off).
pub(crate) fn present_from_name(name: &str) -> Option<(bool, PresentMode)> {
    Some(match name {
        "vsync" | "fifo" => (true, PresentMode::Fifo),
        "immediate" => (false, PresentMode::Fifo),
        "mailbox" => (true, PresentMode::Mailbox),
        "relaxed" => (true, PresentMode::FifoRelaxed),
        _ => return None,
    })
}

impl Default for Presentation {
    fn default() -> Self {
        Self::from_env()
    }
}

/// The Debug menu's switches.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct DebugView {
    /// The performance overlay, top left: FPS, frame time and its graph (`F1`).
    pub stats: bool,
    /// The camera's place and the sun's angles, in the overlay.
    pub place: bool,
    /// Bloom (`BISTRO_NO_BLOOM` starts without it).
    pub bloom: bool,
    /// Screen-space transmission: what glass shows of the room behind it.
    /// Without it a pane is black.
    pub transmission: bool,
    /// The street's reflection cubemap (`street_probe.rs`). Without it the
    /// street has the sky's light only.
    pub street_reflections: bool,
}

impl Default for DebugView {
    fn default() -> Self {
        Self {
            stats: true,
            // The camera's place and the sun's angles are for whoever sets
            // a scene up: off until asked for (Debug menu).
            place: false,
            bloom: std::env::var_os("BISTRO_NO_BLOOM").is_none(),
            transmission: true,
            street_reflections: true,
        }
    }
}

pub(crate) struct DisplayPlugin;

impl Plugin for DisplayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Presentation>()
            .init_resource::<DebugView>()
            .add_systems(
                Update,
                (show_overlay, switch_bloom, switch_transmission)
                    .run_if(resource_changed::<DebugView>),
            )
            .add_systems(Last, limit_frame_rate);
    }
}

/// Shows or hides the performance overlay and its position line.
fn show_overlay(
    debug: Res<DebugView>,
    mut stats: Query<&mut Visibility, With<StatsRoot>>,
    mut place: Query<&mut Node, With<PlaceText>>,
) {
    for mut visibility in &mut stats {
        visibility.set_if_neq(if debug.stats {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    for mut node in &mut place {
        let display = if debug.place {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
}

/// Takes bloom off the camera and puts it back as it was (the Graphics
/// menu's intensity included).
fn switch_bloom(
    mut commands: Commands,
    debug: Res<DebugView>,
    cameras: Query<(Entity, Option<&Bloom>), MainView>,
    mut kept: Local<Option<Bloom>>,
) {
    let Ok((camera, bloom)) = cameras.single() else {
        return;
    };
    match (debug.bloom, bloom) {
        (false, Some(bloom)) => {
            *kept = Some(bloom.clone());
            commands.entity(camera).remove::<Bloom>();
        }
        (true, None) => {
            commands
                .entity(camera)
                .insert(kept.take().unwrap_or_default());
        }
        _ => {}
    }
}

/// Screen-space transmission with no steps: no copy of the picture is made
/// for the glass, and the panes are black.
fn switch_transmission(
    debug: Res<DebugView>,
    mut cameras: Query<&mut ScreenSpaceTransmission, MainView>,
    mut kept: Local<Option<usize>>,
) {
    for mut transmission in &mut cameras {
        match (debug.transmission, transmission.steps) {
            (false, steps) if steps > 0 => {
                *kept = Some(steps);
                transmission.steps = 0;
            }
            (true, 0) => transmission.steps = kept.take().unwrap_or(1),
            _ => {}
        }
    }
}

/// Holds each frame to the FPS limit: the main loop waits out what is left of
/// the frame's share of a second. It sleeps, then spins the last 1.5 ms,
/// since a sleep alone can wake up a millisecond late.
fn limit_frame_rate(
    presentation: Res<Presentation>,
    bench: Option<Res<Bench>>,
    mut next: Local<Option<Instant>>,
) {
    let limit = presentation
        .fps_limit
        .filter(|_| !bench.is_some_and(|bench| bench.running()));
    let Some(fps) = limit else {
        *next = None;
        return;
    };
    let period = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
    let now = Instant::now();
    // More than a frame behind (a slow frame, a pause): start again from now
    // instead of running frames back to back to catch up.
    let target = match *next {
        Some(target) if target + period >= now => target,
        _ => now,
    };
    wait_until(target);
    *next = Some(target + period);
}

fn wait_until(target: Instant) {
    const SPIN: Duration = Duration::from_micros(1500);
    loop {
        let now = Instant::now();
        if now >= target {
            return;
        }
        let left = target - now;
        if left > SPIN {
            std::thread::sleep(left - SPIN);
        } else {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vsync_off_presents_at_once_and_on_keeps_its_kind() {
        let mut presentation = Presentation {
            vsync: true,
            synced: PresentMode::FifoRelaxed,
            fps_limit: None,
        };
        assert_eq!(presentation.mode(), PresentMode::FifoRelaxed);
        presentation.vsync = false;
        assert_eq!(presentation.mode(), PresentMode::AutoNoVsync);
    }

    /// The wait is never short. How close it lands is measured in the running
    /// demo (PresentMon: a 60 limit presents 16.3 to 17.1 ms apart); under
    /// the test runner's other threads only a loose upper bound holds.
    #[test]
    fn the_limiter_waits_out_the_frame() {
        let start = Instant::now();
        wait_until(start + Duration::from_millis(4));
        let waited = start.elapsed();
        assert!(waited >= Duration::from_millis(4), "{waited:?}");
        assert!(waited < Duration::from_millis(50), "{waited:?}");
    }
}
