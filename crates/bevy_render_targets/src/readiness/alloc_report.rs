//! The GPU allocator's report after each settings change, to find what stays
//! allocated (`BEVY_RENDER_TARGETS_ALLOC_REPORT=1`, logged at debug level).
//!
//! wgpu suballocates buffers and textures from memory blocks it reserves
//! (`gpu-allocator`, on Vulkan and DX12) and names each allocation after its
//! label. Each time the pipeline count settles after a change of a camera's
//! [`RenderFeatures`](crate::RenderFeatures) (the `pipelines: N` line), the
//! render world takes the allocator's report and logs:
//!
//! - the bytes allocated and reserved, with the change since the last report
//!   and since the last report with the same settings;
//! - the allocations whose name is new or holds more bytes than it did then
//!   (since the last report with the same settings, if there was one), the 20
//!   that grew most. Allocations without a name count as `(unnamed)`.
//!
//! Switching a setting on and off and back makes each report with the same
//! settings comparable: an allocation that keeps growing from one to the next
//! is what stays behind. Memory allocated outside wgpu's allocator (a
//! texture made from a raw handle, an SDK's own allocations, the driver's)
//! is not in the report; the process's memory growing while the report stays
//! flat points there.
//!
//! Without the variable nothing is added to the render world.

use std::cmp::Reverse;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::Ordering;

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::renderer::RenderDevice;

use super::{RenderSide, RenderStatus};
use crate::RenderFeatures;

/// Set (to anything but `0` or nothing) to log the allocator's report.
pub const ENV: &str = "BEVY_RENDER_TARGETS_ALLOC_REPORT";

/// Names listed per report.
const TOP: usize = 20;

pub(super) fn enabled() -> bool {
    std::env::var_os(ENV).is_some_and(|value| !value.is_empty() && value != "0")
}

/// One number for the cameras' settings, so that reports with the same
/// settings can be compared.
pub(super) fn settings_key<'a>(
    features: impl Iterator<Item = (&'a Entity, &'a RenderFeatures)>,
) -> u64 {
    let mut cameras: Vec<String> = features
        .map(|(entity, features)| format!("{entity:?} {features:?}"))
        .collect();
    cameras.sort();
    let mut hasher = DefaultHasher::new();
    cameras.hash(&mut hasher);
    hasher.finish()
}

/// Main world: asks the render world for a report.
pub(super) fn request(status: &RenderStatus, settings: u64) {
    status.alloc_settings.store(settings, Ordering::Relaxed);
    status.alloc_requests.fetch_add(1, Ordering::Release);
}

/// The bytes and number of allocations under one name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Usage {
    bytes: u64,
    count: usize,
}

#[derive(Clone, Debug, Default)]
struct Snapshot {
    allocated: u64,
    reserved: u64,
    by_name: HashMap<String, Usage>,
}

impl Snapshot {
    fn new<'a>(
        allocated: u64,
        reserved: u64,
        allocations: impl IntoIterator<Item = (&'a str, u64)>,
    ) -> Self {
        let mut by_name: HashMap<String, Usage> = HashMap::default();
        for (name, size) in allocations {
            let name = if name.is_empty() { "(unnamed)" } else { name };
            let usage = by_name.entry(name.to_owned()).or_default();
            usage.bytes += size;
            usage.count += 1;
        }
        Self {
            allocated,
            reserved,
            by_name,
        }
    }

    fn from_report(report: &wgpu::AllocatorReport) -> Self {
        Self::new(
            report.total_allocated_bytes,
            report.total_reserved_bytes,
            report
                .allocations
                .iter()
                .map(|allocation| (allocation.name.as_str(), allocation.size)),
        )
    }
}

/// What the render world remembers between reports.
#[derive(Default)]
pub(super) struct AllocWatch {
    /// The last request answered.
    served: u64,
    reports: u64,
    last: Option<Snapshot>,
    by_settings: HashMap<u64, Snapshot>,
    unsupported: bool,
}

impl AllocWatch {
    /// The lines to log for a new report.
    fn observe(&mut self, current: Snapshot, settings: u64) -> Vec<String> {
        self.reports += 1;
        let same = self.by_settings.get(&settings);
        let mut header = format!(
            "allocator report {}: {} allocated, {} reserved",
            self.reports,
            mib(current.allocated),
            mib(current.reserved)
        );
        if let Some(last) = &self.last {
            header += &format!(
                "; since the last report {} allocated, {} reserved",
                signed_mib(current.allocated, last.allocated),
                signed_mib(current.reserved, last.reserved)
            );
        }
        if let Some(same) = same {
            header += &format!(
                "; since the last report with these settings {} allocated, {} reserved",
                signed_mib(current.allocated, same.allocated),
                signed_mib(current.reserved, same.reserved)
            );
        }
        let mut lines = vec![header];
        // The first report against nothing: its largest allocations.
        let nothing = Snapshot::default();
        let (baseline, base) = same
            .map(|same| ("the last report with these settings", same))
            .or_else(|| self.last.as_ref().map(|last| ("the last report", last)))
            .unwrap_or(("the start", &nothing));
        lines.extend(changes(&current, base, baseline));
        self.by_settings.insert(settings, current.clone());
        self.last = Some(current);
        lines
    }
}

/// The names that are new or grew since `base`, most growth first, and one
/// line for those that shrank or went.
fn changes(current: &Snapshot, base: &Snapshot, baseline: &str) -> Vec<String> {
    let mut grown: Vec<(&str, Usage, u64, isize)> = current
        .by_name
        .iter()
        .filter_map(|(name, usage)| {
            let before = base.by_name.get(name).copied().unwrap_or_default();
            (usage.bytes > before.bytes || usage.count > before.count).then(|| {
                (
                    name.as_str(),
                    *usage,
                    usage.bytes.saturating_sub(before.bytes),
                    usage.count as isize - before.count as isize,
                )
            })
        })
        .collect();
    grown.sort_by_key(|&(name, usage, growth, _)| (Reverse(growth), Reverse(usage.bytes), name));
    let mut lines = Vec::new();
    if grown.is_empty() {
        lines.push(format!("allocator: no name new or grown since {baseline}"));
    } else {
        lines.push(format!(
            "allocator: {} names new or grown since {baseline} (top {TOP} by growth):",
            grown.len()
        ));
    }
    for (name, usage, growth, count) in grown.iter().take(TOP) {
        let before = base.by_name.get(*name);
        lines.push(format!(
            "allocator:   +{} {name:?}: {} in {} ({count:+}){}",
            mib(*growth),
            mib(usage.bytes),
            usage.count,
            if before.is_none() { ", new" } else { "" }
        ));
    }
    let (shrunk, freed) = base
        .by_name
        .iter()
        .filter_map(|(name, before)| {
            let now = current.by_name.get(name).copied().unwrap_or_default();
            before
                .bytes
                .checked_sub(now.bytes)
                .filter(|&freed| freed > 0)
        })
        .fold((0, 0), |(names, bytes), freed| (names + 1, bytes + freed));
    if shrunk > 0 {
        lines.push(format!(
            "allocator: {shrunk} names shrank or went, -{}",
            mib(freed)
        ));
    }
    lines
}

fn mib(bytes: u64) -> String {
    format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
}

fn signed_mib(now: u64, before: u64) -> String {
    if now >= before {
        format!("+{}", mib(now - before))
    } else {
        format!("-{}", mib(before - now))
    }
}

/// Render world, in `Cleanup`: answers the main world's request.
pub(super) fn report_allocations(
    device: Res<RenderDevice>,
    side: Res<RenderSide>,
    mut watch: Local<AllocWatch>,
) {
    let status = &side.0;
    let requests = status.alloc_requests.load(Ordering::Acquire);
    if requests == watch.served {
        return;
    }
    watch.served = requests;
    let settings = status.alloc_settings.load(Ordering::Relaxed);
    let Some(report) = device.wgpu_device().generate_allocator_report() else {
        if !watch.unsupported {
            watch.unsupported = true;
            debug!("allocator: this backend has no allocator report");
        }
        return;
    };
    for line in watch.observe(Snapshot::from_report(&report), settings) {
        debug!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn snapshot(allocations: &[(&str, u64)]) -> Snapshot {
        let allocated = allocations.iter().map(|(_, size)| size).sum();
        Snapshot::new(allocated, 256 * MIB, allocations.iter().copied())
    }

    #[test]
    fn allocations_are_grouped_by_name_and_unnamed_ones_together() {
        let snapshot = snapshot(&[("depth", 8 * MIB), ("", MIB), ("depth", 8 * MIB), ("", MIB)]);
        assert_eq!(
            snapshot.by_name["depth"],
            Usage {
                bytes: 16 * MIB,
                count: 2
            }
        );
        assert_eq!(
            snapshot.by_name["(unnamed)"],
            Usage {
                bytes: 2 * MIB,
                count: 2
            }
        );
    }

    #[test]
    fn a_report_compares_with_the_last_one_with_the_same_settings() {
        let mut watch = AllocWatch::default();
        let (off, on) = (1, 2);
        let base = [("depth", 8 * MIB), ("main", 16 * MIB)];
        // The first report: its largest allocations.
        assert_eq!(
            watch.observe(snapshot(&base), off),
            [
                "allocator report 1: 24.00 MiB allocated, 256.00 MiB reserved",
                "allocator: 2 names new or grown since the start (top 20 by growth):",
                "allocator:   +16.00 MiB \"main\": 16.00 MiB in 1 (+1), new",
                "allocator:   +8.00 MiB \"depth\": 8.00 MiB in 1 (+1), new",
            ]
        );
        // Upscaler on: smaller main textures and one of its own.
        let upscaled = [("depth", 4 * MIB), ("main", 8 * MIB), ("fsr", 2 * MIB)];
        assert_eq!(
            watch.observe(snapshot(&upscaled), on),
            [
                "allocator report 2: 14.00 MiB allocated, 256.00 MiB reserved; since the last \
                 report -10.00 MiB allocated, +0.00 MiB reserved",
                "allocator: 1 names new or grown since the last report (top 20 by growth):",
                "allocator:   +2.00 MiB \"fsr\": 2.00 MiB in 1 (+1), new",
                "allocator: 2 names shrank or went, -12.00 MiB",
            ]
        );
        // Off again, with one depth texture left behind: named against the
        // first report, not against the upscaled one.
        let leaked = [("depth", 8 * MIB), ("depth", 8 * MIB), ("main", 16 * MIB)];
        assert_eq!(
            watch.observe(snapshot(&leaked), off),
            [
                "allocator report 3: 32.00 MiB allocated, 256.00 MiB reserved; since the last \
                 report +18.00 MiB allocated, +0.00 MiB reserved; since the last report with \
                 these settings +8.00 MiB allocated, +0.00 MiB reserved",
                "allocator: 1 names new or grown since the last report with these settings \
                 (top 20 by growth):",
                "allocator:   +8.00 MiB \"depth\": 16.00 MiB in 2 (+1)",
            ]
        );
        // Nothing more left behind.
        assert_eq!(
            watch.observe(snapshot(&leaked), off)[1],
            "allocator: no name new or grown since the last report with these settings"
        );
    }

    #[test]
    fn the_settings_key_ignores_camera_order() {
        let a = (Entity::from_raw_u32(1).unwrap(), RenderFeatures::default());
        let b = (
            Entity::from_raw_u32(2).unwrap(),
            RenderFeatures {
                frame_generation: true,
                ..default()
            },
        );
        let forward = settings_key([(&a.0, &a.1), (&b.0, &b.1)].into_iter());
        let backward = settings_key([(&b.0, &b.1), (&a.0, &a.1)].into_iter());
        assert_eq!(forward, backward);
        assert_ne!(forward, settings_key([(&a.0, &a.1)].into_iter()));
    }
}
