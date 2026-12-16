//! The texture limit each scene is given, from what is free when it loads and
//! what its own textures need.
//!
//! Before a scene's files are asked for, its textures' sizes are read from
//! their headers (`bevy_render_packs::figures`), and the largest limit under
//! which they fit the room is set ([`bevy_textures::TextureLimit`]), so that a
//! small scene keeps its textures as authored on any GPU they fit on and a
//! large one gets the largest size that fits. No GPU is named and no size of
//! memory is a step: the room is the driver's own figures.
//!
//! The room is the budget (the driver's figure for this process, or the
//! device's memory where the backend gives none), less what is in use and
//! stays (what is in use now, less the scene being left: the textures its
//! own plan counted and its meshes' buffers), less the new scene's meshes as
//! its files hold them, less the margin the memory gate keeps
//! ([`super::GpuMemoryGateSettings::margin`]).
//!
//! What a scene's files cannot say is not known until it is up: the meshes
//! made in code (ground, what grows on it), the render targets sized to it.
//! So the first choice gives the textures half the room, and once the scene
//! is up [`refit_scene_textures`] measures: a scene that leaves less than
//! half the margin free has its textures loaded again one size down; one
//! where the next size up fits whole beside the textures it replaces (both
//! are there while they are loaded again) with the margin to spare, one size
//! up, until neither holds. While it loads, the same reading is taken: as
//! soon as less than half the margin is free, the textures still to come are
//! given the next size down at once (a first load can run out before the
//! scene is up: Atompunk Factory on an Iris Xe did, at 2048); those that
//! came in larger stay as they are (loading them again would hold both sizes
//! at once). A scene stepped down is not stepped up again. A texture is
//! loaded again with the settings it was first loaded with (Bevy keeps them
//! with the asset), under the new limit.

use std::time::{Duration, Instant};

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use brt_texels::fit::{Fit, SMALLEST_LIMIT, TextureFigure, bytes_at, fit, neighbours};

use super::{GpuLocalMemory, GpuMemoryBudget, GpuMemoryGateSettings, GpuMemoryUse, TEXTURE_LIMIT_ENV, gate};
use crate::RenderReadiness;

/// The last scene's plan: what its textures were counted at.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct SceneTexturePlan {
    /// The scene it is for.
    pub scene: String,
    /// The limit chosen (`None`: as authored), and what the textures take
    /// under it.
    pub limit: Option<u32>,
    pub texture_bytes: u64,
    /// The room it was chosen in, and whether the textures fit it.
    pub room: u64,
    pub fits: bool,
    /// The textures it counted, and their asset paths (what is loaded again
    /// when the limit changes).
    pub textures: Vec<TextureFigure>,
    pub assets: Vec<String>,
    /// It was stepped down (once it was up, or while it loaded): it is not
    /// stepped up again.
    pub stepped_down: bool,
    /// How many plans were made before it and it: a scene shown again has a
    /// new one.
    pub made: u64,
}

/// What the room is made from, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomFigures {
    /// What this process may use.
    pub budget: u64,
    /// What it uses now.
    pub used: u64,
    /// Of that, what goes with the scene being left.
    pub leaving: u64,
    /// The new scene's meshes, as its files hold them.
    pub meshes: u64,
    /// What is kept free.
    pub margin: u64,
}

impl RoomFigures {
    /// The bytes the new scene's textures may take.
    pub fn room(&self) -> u64 {
        let staying = self.used.saturating_sub(self.leaving);
        self.budget
            .saturating_sub(staying)
            .saturating_sub(self.meshes)
            .saturating_sub(self.margin)
    }
}

/// Chooses and sets a scene's texture limit ([`Self::fit`]).
#[derive(SystemParam)]
pub struct SceneTextureFit<'w> {
    budget: Option<Res<'w, GpuMemoryBudget>>,
    local: Option<Res<'w, GpuLocalMemory>>,
    usage: Option<Res<'w, GpuMemoryUse>>,
    settings: Res<'w, GpuMemoryGateSettings>,
    limit: Option<Res<'w, bevy_textures::TextureLimit>>,
    plan: ResMut<'w, SceneTexturePlan>,
}

impl SceneTextureFit<'_> {
    /// The figures the room is made from now, for a scene whose meshes take
    /// `meshes` bytes in its files; `None` where the device's memory is not
    /// known at all.
    pub fn room_figures(&self, meshes: u64) -> Option<RoomFigures> {
        let budget = match (&self.budget, &self.local) {
            (Some(budget), _) => budget.budget,
            (None, Some(local)) => local.total,
            (None, None) => return None,
        };
        let used = self.budget.as_ref().map_or(0, |budget| budget.used);
        // What the last scene's plan counted, and its meshes' buffers.
        let leaving = self.plan.texture_bytes
            + self.usage.as_ref().map_or(0, |usage| usage.mesh_buffers);
        Some(RoomFigures {
            budget,
            used,
            leaving: leaving.min(used),
            meshes,
            margin: self.settings.margin(budget),
        })
    }

    /// For a scene whose textures are not known (one without a pack): no
    /// plan, nothing streamed, and the limit from the GPU's memory.
    pub fn clear(&mut self) {
        let Some(limit) = self.limit.as_ref() else {
            return;
        };
        limit.clear_each();
        if std::env::var_os(TEXTURE_LIMIT_ENV).is_none() {
            limit.set(self.local.as_deref().copied().and_then(super::texture_limit_for));
        }
        *self.plan = SceneTexturePlan {
            made: self.plan.made + 1,
            ..default()
        };
    }

    /// Sets the texture limit for `scene`, whose textures are `textures` (by
    /// asset path) and whose meshes take `meshes` bytes in its files, before
    /// its files are asked for. [`TEXTURE_LIMIT_ENV`] still decides where it
    /// is set.
    pub fn fit(&mut self, scene: &str, textures: &[(String, TextureFigure)], meshes: u64) -> Option<Fit> {
        let limit = self.limit.as_ref()?;
        if std::env::var_os(TEXTURE_LIMIT_ENV).is_some() {
            return None;
        }
        let Some(figures) = self.room_figures(meshes) else {
            info!("Scene textures for {scene}: the device's memory is not known; as the GPU's memory says");
            self.clear();
            return None;
        };
        // Half of it until the scene is up and measured (see the module).
        let room = figures.room() / 2;
        let (assets, textures): (Vec<String>, Vec<TextureFigure>) = textures.iter().cloned().unzip();
        let textures = &textures[..];
        let chosen = fit(textures, room);
        // Streamed: every texture starts at the smallest size and is given
        // the size its use on screen needs as the scene comes in
        // (`streaming`); the whole-scene limit is the fallback.
        limit.clear_each();
        if super::streaming::streaming_on() {
            limit.set(Some(SMALLEST_LIMIT));
        } else {
            limit.set(chosen.limit);
        }
        let gb = |bytes: u64| gate::gigabytes(bytes, false);
        let side = chosen
            .limit
            .map_or("as authored".to_string(), |side| format!("at most {side}x{side}"));
        if chosen.fits {
            info!(
                "Scene textures for {scene}: {side}, {} for {} textures in {} of room, half the free \
                 until it is measured (budget {}, in use {} of which {} leaves, meshes {}, margin {})",
                gb(chosen.bytes),
                textures.len(),
                gb(room),
                gb(figures.budget),
                gb(figures.used),
                gb(figures.leaving),
                gb(figures.meshes),
                gb(figures.margin),
            );
        } else {
            warn!(
                "Scene textures for {scene}: {side}, {} for {} textures, more than the {} of room \
                 (budget {}, in use {}, meshes {}, margin {})",
                gb(chosen.bytes),
                textures.len(),
                gb(room),
                gb(figures.budget),
                gb(figures.used),
                gb(figures.meshes),
                gb(figures.margin),
            );
        }
        *self.plan = SceneTexturePlan {
            scene: scene.to_string(),
            limit: chosen.limit,
            texture_bytes: chosen.bytes,
            room,
            fits: chosen.fits,
            textures: textures.to_vec(),
            assets,
            stepped_down: false,
            made: self.plan.made + 1,
        };
        Some(chosen)
    }
}

/// A step [`refit_scene_textures`] takes, from what is measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Up(Option<u32>),
    Down(Option<u32>),
}

/// The step for a scene whose textures take what `textures` do under
/// `limit`, with `available` bytes free and `margin` to keep; `None` to stay.
pub fn step(
    textures: &[TextureFigure],
    limit: Option<u32>,
    available: u64,
    margin: u64,
    stepped_down: bool,
) -> Option<Step> {
    let (up, down) = neighbours(textures, limit);
    if available < margin / 2 {
        return down.map(Step::Down);
    }
    if stepped_down {
        return None;
    }
    // While they are loaded again, the textures at the old size are still
    // there until each is replaced: the new size must fit beside them.
    let up = up?;
    (bytes_at(textures, up) + margin <= available).then_some(Step::Up(up))
}

/// What [`refit_scene_textures`] waits for after a step.
#[derive(Default)]
pub struct RefitWait {
    /// When the step was taken, and the images' bytes then.
    since: Option<(Instant, u64)>,
    /// The images' bytes last seen, and since when they have been that.
    images: Option<(u64, Instant)>,
    /// When the limit was last lowered while the scene loaded.
    loading_step: Option<Instant>,
}

/// How long the images' bytes must hold still after a step before the next
/// is weighed, and the longest a step is waited for.
const SETTLED: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(30);

/// Once a scene is up, steps its textures one size down or up from what the
/// driver says is free (see the module), one step at a time, each waited for.
#[allow(clippy::too_many_arguments)]
pub fn refit_scene_textures(
    readiness: Option<Res<RenderReadiness>>,
    budget: Option<Res<GpuMemoryBudget>>,
    usage: Option<Res<GpuMemoryUse>>,
    settings: Res<GpuMemoryGateSettings>,
    limit: Option<Res<bevy_textures::TextureLimit>>,
    asset_server: Res<AssetServer>,
    mut plan: ResMut<SceneTexturePlan>,
    mut wait: Local<RefitWait>,
) {
    let (Some(readiness), Some(budget), Some(limit)) = (readiness, budget, limit) else {
        return;
    };
    if plan.assets.is_empty() || std::env::var_os(TEXTURE_LIMIT_ENV).is_some() || super::streaming::streaming_on() {
        wait.since = None;
        return;
    }
    let now = Instant::now();
    let margin = settings.margin(budget.budget);
    let gb = |bytes: u64| gate::gigabytes(bytes, false);
    let side = |limit: Option<u32>| limit.map_or("as authored".to_string(), |side| format!("{side}x{side}"));
    if !readiness.ready() {
        wait.since = None;
        // While it loads: as soon as little is free, the textures still to
        // come are given the next size down, without waiting for the scene to
        // be up (a first load can run out before it is measured). Those that
        // came in larger stay as they are: loading them again holds both sizes
        // at once, and the allocator keeps what that took.
        let due = wait.loading_step.is_none_or(|at| now.duration_since(at) >= SETTLED);
        if budget.available < margin / 2 && due {
            let (_, down) = neighbours(&plan.textures, plan.limit);
            if let Some(to) = down {
                info!(
                    "Scene textures for {}: {} free of {} while it loads, with {} kept free; \
                     the textures still to come from {} to {}",
                    plan.scene,
                    gb(budget.available),
                    gb(budget.budget),
                    gb(margin),
                    side(plan.limit),
                    side(to),
                );
                limit.set(to);
                plan.texture_bytes = bytes_at(&plan.textures, to);
                plan.limit = to;
                plan.stepped_down = true;
                wait.loading_step = Some(now);
            }
        }
        return;
    }
    let images = usage.map_or(0, |usage| usage.images);
    match wait.images {
        Some((seen, _)) if seen == images => {}
        _ => wait.images = Some((images, now)),
    }
    if let Some((since, before)) = wait.since {
        let held_since = wait.images.map_or(now, |(_, at)| at);
        let moved = images != before;
        let settled = moved && now.duration_since(held_since) >= SETTLED;
        if !settled && now.duration_since(since) < LONGEST {
            return;
        }
        wait.since = None;
    }
    let Some(next) = step(&plan.textures, plan.limit, budget.available, margin, plan.stepped_down) else {
        return;
    };
    let to = match next {
        Step::Up(to) | Step::Down(to) => to,
    };
    info!(
        "Scene textures for {}: {} free of {} with {} kept free; {} from {} to {} ({} to {})",
        plan.scene,
        gb(budget.available),
        gb(budget.budget),
        gb(margin),
        if matches!(next, Step::Up(_)) { "up" } else { "down" },
        side(plan.limit),
        side(to),
        gb(plan.texture_bytes),
        gb(bytes_at(&plan.textures, to)),
    );
    limit.set(to);
    for asset in &plan.assets {
        asset_server.reload(asset.clone());
    }
    plan.texture_bytes = bytes_at(&plan.textures, to);
    plan.limit = to;
    if matches!(next, Step::Down(_)) {
        plan.stepped_down = true;
    }
    wait.since = Some((now, images));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn the_room_is_the_budget_less_what_stays_the_meshes_and_the_margin() {
        let figures = RoomFigures {
            budget: 4096 * MIB,
            used: 2500 * MIB,
            leaving: 1500 * MIB,
            meshes: 200 * MIB,
            margin: 400 * MIB,
        };
        // 1000 MiB stays: 4096 - 1000 - 200 - 400.
        assert_eq!(figures.room(), 2496 * MIB);
        // Nothing left over is no room, not an underflow.
        let full = RoomFigures {
            used: 4096 * MIB,
            leaving: 0,
            ..figures
        };
        assert_eq!(full.room(), 0);
    }

    fn rgba(side: u32) -> TextureFigure {
        TextureFigure {
            width: side,
            height: side,
            layout: brt_texels::fit::TexelLayout::Rgba8,
        }
    }

    #[test]
    fn a_scene_steps_up_where_the_next_size_fits_and_down_where_little_is_free() {
        let scene = vec![rgba(4096); 4];
        let margin = 400 * MIB;
        // The next size whole beside what is loaded, with the margin: up.
        let next = bytes_at(&scene, Some(2048));
        assert_eq!(
            step(&scene, Some(1024), next + margin, margin, false),
            Some(Step::Up(Some(2048)))
        );
        // Room for only the difference is not enough: it stays.
        let more = next - bytes_at(&scene, Some(1024));
        assert_eq!(step(&scene, Some(1024), more + margin, margin, false), None);
        assert_eq!(step(&scene, Some(1024), next + margin - 1, margin, false), None);
        // Less than half the margin free: down.
        assert_eq!(
            step(&scene, Some(1024), margin / 2 - 1, margin, false),
            Some(Step::Down(Some(512)))
        );
        // Stepped down once: not up again, but down still.
        assert_eq!(step(&scene, Some(512), 64 * 1024 * MIB, margin, true), None);
        // As authored: nothing above it.
        assert_eq!(step(&scene, None, 64 * 1024 * MIB, margin, false), None);
        // The smallest: nothing below it.
        assert_eq!(step(&scene, Some(256), 0, margin, false), None);
    }
}
