//! Texture streaming: each of a scene's textures at the size its nearest use
//! on screen needs, within the room the GPU has.
//!
//! A scene's textures first load at the smallest size ([`SMALLEST_LIMIT`]:
//! a few tens of megabytes for a whole scene), so no first load can run the
//! GPU out of memory, whatever the GPU. Then, a couple of times a second:
//!
//! 1. **What each texture is wanted at.** Every mesh with a material is
//!    looked at from the camera: the side, in pixels, its bounds would take on
//!    screen at their nearest point. A texture is wanted at the next power of
//!    two over the largest of its meshes' (a texture laid once over a mesh needs
//!    about a texel per pixel), never over its authored size. A texture no mesh
//!    is seen reading (a material of another kind) is wanted as authored.
//! 2. **What fits.** The room is the budget, less what is in use that is not
//!    these textures, less the margin the memory gate keeps. One cap is found,
//!    the largest under which every texture at the smaller of its wanted size
//!    and the cap fits the room: the nearest keep their size, the far ones
//!    keep theirs, and only where they cannot all fit do the largest give way.
//! 3. **Loading again.** A texture whose size changes is loaded again alone
//!    under a limit of its own ([`bevy_textures::TextureLimit::set_for`]), and
//!    the materials reading it are marked changed once it is in, so they take
//!    the new texture and let the old one go. A texture goes down when room is
//!    short, or when it is wanted at a quarter of its size or less (not on
//!    every turn of the camera); up when it is wanted larger and its new size
//!    fits beside what is free, with the margin kept, nearest-wanted first.
//!    At most [`STEP`] bytes are in flight at once: the uploads never spike.
//!
//! The scene counts as ready once its first view has settled (the readiness
//! condition [`STREAMED`]), so the first picture shown is at the sizes it will
//! keep. `BEVY_RENDER_TARGETS_TEXTURE_STREAMING=off` turns it off (the
//! whole-scene limit of `scene_fit` then applies), as does a fixed limit
//! (`BEVY_RENDER_TARGETS_TEXTURE_LIMIT`).

use std::time::{Duration, Instant};

use bevy::asset::AssetPath;
use bevy::camera::primitives::Aabb;
use bevy::camera::RenderTarget;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy_textures::TexturedFrom;
use brt_texels::fit::{TextureFigure, SMALLEST_LIMIT};

use super::{gate, GpuMemoryBudget, GpuMemoryGateSettings, SceneTexturePlan, TEXTURE_LIMIT_ENV};
use crate::RenderReadiness;

/// Turns streaming off: `off` or `0`.
pub const TEXTURE_STREAMING_ENV: &str = "BEVY_RENDER_TARGETS_TEXTURE_STREAMING";

/// The readiness condition: the first view's textures are at their size.
pub const STREAMED: &str = "textures_streamed";

/// How often the wanted sizes are worked out.
const INTERVAL: Duration = Duration::from_millis(250);

/// The most bytes of textures being loaded again at once.
pub const STEP: u64 = 256 << 20;

/// The longest a texture loaded again is waited for.
const LONGEST: Duration = Duration::from_secs(30);

/// Streaming is on: not turned off, and no fixed limit.
pub fn streaming_on() -> bool {
    !matches!(
        std::env::var(TEXTURE_STREAMING_ENV).as_deref(),
        Ok("off") | Ok("0")
    ) && std::env::var_os(TEXTURE_LIMIT_ENV).is_none()
}

/// A limit's order: as authored (`None`) is the largest.
fn order(limit: Option<u32>) -> u32 {
    limit.unwrap_or(u32::MAX)
}

/// The smaller of two limits.
fn smaller(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    if order(a) <= order(b) {
        a
    } else {
        b
    }
}

/// The limit that gives `figure` a top level of at least `side` texels
/// (`None`: as authored), never under [`SMALLEST_LIMIT`].
pub fn limit_for_side(figure: &TextureFigure, side: u32) -> Option<u32> {
    let largest = figure.width.max(figure.height);
    let side = side.max(SMALLEST_LIMIT);
    if side >= largest {
        return None;
    }
    let limit = side.next_power_of_two();
    (limit < largest).then_some(limit)
}

/// The largest cap under which every texture, at the smaller of its wanted
/// limit and the cap, fits `room`; the smallest there is where none does.
pub fn fit_cap(textures: &[(TextureFigure, Option<u32>)], room: u64) -> Option<u32> {
    let bytes = |cap: Option<u32>| -> u64 {
        textures
            .iter()
            .map(|(figure, wanted)| figure.bytes_at(smaller(*wanted, cap)))
            .sum()
    };
    if bytes(None) <= room {
        return None;
    }
    let largest = textures
        .iter()
        .map(|(figure, _)| figure.width.max(figure.height))
        .max()
        .unwrap_or(SMALLEST_LIMIT);
    let mut cap = largest.next_power_of_two() / 2;
    while cap > SMALLEST_LIMIT {
        if bytes(Some(cap)) <= room {
            return Some(cap);
        }
        cap /= 2;
    }
    Some(SMALLEST_LIMIT)
}

/// The side, in pixels, that bounds of `radius` at `distance` from the camera
/// take on a screen `height` pixels high with a vertical field of view whose
/// half has tangent `tan_half`; at the nearest point of the bounds.
pub fn side_on_screen(radius: f32, distance: f32, height: f32, tan_half: f32) -> u32 {
    let nearest = distance - radius;
    if nearest <= radius * 0.05 || nearest <= 0.01 {
        return u32::MAX;
    }
    let side = radius * height / (nearest * tan_half);
    if side.is_finite() {
        side.min(u32::MAX as f32) as u32
    } else {
        u32::MAX
    }
}

/// One streamed texture.
#[derive(Clone, Debug)]
struct Streamed {
    path: AssetPath<'static>,
    figure: TextureFigure,
    image: Option<AssetId<Image>>,
    /// The limit it was last loaded under.
    loaded: Option<u32>,
    /// The limit it is being loaded again under, and since when.
    pending: Option<(Option<u32>, Instant)>,
    /// The materials seen reading it.
    materials: Vec<AssetId<StandardMaterial>>,
}

impl Streamed {
    /// The limit it holds memory for: the larger of the loaded and the coming.
    fn holding(&self) -> Option<u32> {
        match self.pending {
            Some((to, _)) if order(to) > order(self.loaded) => to,
            _ => self.loaded,
        }
    }
}

/// The streamed textures of the scene shown.
#[derive(Resource, Default)]
pub struct TextureStreaming {
    /// The plan they are from ([`SceneTexturePlan::made`]).
    made: u64,
    scene: String,
    textures: Vec<Streamed>,
    by_image: HashMap<AssetId<Image>, usize>,
    by_material: HashMap<AssetId<StandardMaterial>, Vec<usize>>,
    started: Option<Instant>,
    last: Option<Instant>,
    /// Nothing is being loaded again and nothing is to be.
    settled: bool,
    told: bool,
    /// The cap of the last fit (`None`: none), for a benchmark line.
    pub cap: Option<u32>,
    /// What the textures hold now, in bytes.
    pub bytes: u64,
}

impl TextureStreaming {
    /// Streaming has textures, and they are where they are wanted.
    pub fn settled(&self) -> bool {
        self.settled
    }

    /// The largest side a texture holds now; `None` where nothing is streamed.
    pub fn largest_side(&self) -> Option<u32> {
        self.textures
            .iter()
            .filter(|texture| texture.image.is_some())
            .map(|texture| texture.figure.side_at(texture.loaded))
            .max()
    }

    fn start(&mut self, plan: &SceneTexturePlan, now: Instant) {
        self.made = plan.made;
        self.scene = plan.scene.clone();
        self.textures = plan
            .assets
            .iter()
            .zip(&plan.textures)
            .map(|(path, figure)| Streamed {
                path: AssetPath::parse(path).into_owned(),
                figure: *figure,
                image: None,
                loaded: limit_for_side(figure, SMALLEST_LIMIT),
                pending: None,
                materials: Vec::new(),
            })
            .collect();
        self.by_image.clear();
        self.by_material.clear();
        self.started = Some(now);
        self.last = None;
        self.settled = false;
        self.told = false;
        self.cap = None;
        self.bytes = 0;
    }
}

/// Works out and applies each texture's size (see the module).
#[allow(clippy::too_many_arguments)]
pub fn stream_textures(
    mut streaming: ResMut<TextureStreaming>,
    plan: Res<SceneTexturePlan>,
    limit: Option<Res<bevy_textures::TextureLimit>>,
    budget: Option<Res<GpuMemoryBudget>>,
    settings: Res<GpuMemoryGateSettings>,
    asset_server: Res<AssetServer>,
    mut image_events: MessageReader<AssetEvent<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    cameras: Query<
        (
            &Camera,
            &GlobalTransform,
            &Projection,
            Option<&RenderTarget>,
        ),
        With<Camera3d>,
    >,
    meshes: Query<(
        &GlobalTransform,
        &Aabb,
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&TexturedFrom>,
    )>,
    readiness: Option<ResMut<RenderReadiness>>,
) {
    let now = Instant::now();
    let streaming = &mut *streaming;
    let mut readiness = readiness;
    let report = |readiness: &mut Option<ResMut<RenderReadiness>>, met: bool, detail: String| {
        if let Some(readiness) = readiness.as_mut() {
            readiness.set(STREAMED, met, detail);
        }
    };
    let (Some(limit), true) = (limit, streaming_on()) else {
        image_events.clear();
        report(&mut readiness, true, "not streamed".into());
        return;
    };
    if plan.assets.is_empty() {
        if streaming.made != plan.made {
            *streaming = TextureStreaming {
                made: plan.made,
                ..default()
            };
        }
        image_events.clear();
        report(&mut readiness, true, "nothing to stream".into());
        return;
    }
    if streaming.made != plan.made {
        streaming.start(&plan, now);
    }

    // The textures loaded again: their materials take them now.
    let mut touch: Vec<AssetId<StandardMaterial>> = Vec::new();
    for event in image_events.read() {
        let (AssetEvent::Modified { id } | AssetEvent::LoadedWithDependencies { id }) = event
        else {
            continue;
        };
        let Some(&index) = streaming.by_image.get(id) else {
            continue;
        };
        let texture = &mut streaming.textures[index];
        if let Some((to, _)) = texture.pending.take() {
            texture.loaded = to;
            touch.extend(texture.materials.iter().copied());
        }
    }
    for id in touch {
        if let Some(mut material) = materials.get_mut(id) {
            let _: &mut StandardMaterial = &mut material;
        }
    }

    // The scene's files first: until they are in, every texture stays at the
    // smallest size it loaded at.
    let files_in = readiness.as_ref().is_none_or(|readiness| {
        readiness
            .condition(crate::readiness::ASSETS)
            .is_none_or(|c| c.met)
    });
    if !files_in {
        streaming.settled = false;
        report(
            &mut readiness,
            false,
            "the scene's files are loading".into(),
        );
        return;
    }
    if streaming
        .last
        .is_some_and(|last| now.duration_since(last) < INTERVAL)
    {
        let settled = streaming.settled;
        report(&mut readiness, settled, String::new());
        return;
    }
    streaming.last = Some(now);

    // Each texture's image, once the asset server has it.
    for index in 0..streaming.textures.len() {
        if streaming.textures[index].image.is_none() {
            if let Some(handle) =
                asset_server.get_handle::<Image>(streaming.textures[index].path.clone())
            {
                streaming.textures[index].image = Some(handle.id());
                streaming.by_image.insert(handle.id(), index);
            }
        }
        let stale = streaming.textures[index]
            .pending
            .is_some_and(|(_, since)| now.duration_since(since) > LONGEST);
        if stale {
            streaming.textures[index].pending = None;
        }
    }

    // 1. What each texture is wanted at.
    // The camera that draws to a window (not one that draws a probe or a
    // picture into a texture), the last drawn of them.
    let camera = cameras
        .iter()
        .filter(|(camera, _, _, target)| {
            camera.is_active
                && target.is_none_or(|target| matches!(target, RenderTarget::Window(_)))
        })
        .max_by_key(|(camera, ..)| camera.order);
    let Some((camera, eye, projection, _)) = camera else {
        report(&mut readiness, false, "no camera".into());
        return;
    };
    let height = camera
        .physical_viewport_size()
        .map_or(1080.0, |size| size.y as f32);
    let tan_half = match projection {
        Projection::Perspective(perspective) => (perspective.fov / 2.0).tan(),
        _ => 1.0,
    };
    let eye = eye.translation();
    let mut wanted: Vec<Option<u32>> = vec![None; streaming.textures.len()];
    let mut seen = vec![false; streaming.textures.len()];
    let mut side = vec![0u32; streaming.textures.len()];
    for (transform, aabb, standard, textured) in &meshes {
        let Some(material) = standard
            .map(|m| m.id())
            .or_else(|| textured.map(|t| t.0.id()))
        else {
            continue;
        };
        let users = match streaming.by_material.get(&material) {
            Some(users) => users.clone(),
            None => {
                let Some(asset) = materials.get(material) else {
                    continue;
                };
                let users: Vec<usize> = [
                    &asset.base_color_texture,
                    &asset.emissive_texture,
                    &asset.metallic_roughness_texture,
                    &asset.normal_map_texture,
                    &asset.occlusion_texture,
                ]
                .into_iter()
                .flatten()
                .filter_map(|handle| streaming.by_image.get(&handle.id()).copied())
                .collect();
                for &index in &users {
                    streaming.textures[index].materials.push(material);
                }
                streaming.by_material.insert(material, users.clone());
                users
            }
        };
        if users.is_empty() {
            continue;
        }
        let affine = transform.affine();
        let scale = affine
            .matrix3
            .x_axis
            .length()
            .max(affine.matrix3.y_axis.length())
            .max(affine.matrix3.z_axis.length());
        let centre = transform.transform_point(Vec3::from(aabb.center));
        let radius = Vec3::from(aabb.half_extents).length() * scale;
        let on_screen = side_on_screen(radius, centre.distance(eye), height, tan_half);
        for index in users {
            seen[index] = true;
            side[index] = side[index].max(on_screen);
        }
    }
    // No mesh of the scene seen yet (it is being spawned): nothing to go by.
    if !seen.iter().any(|seen| *seen) {
        streaming.settled = false;
        report(&mut readiness, false, "the scene is being placed".into());
        return;
    }
    // A texture the scene did not load (another file of its pack) is left
    // out; one it loaded that no mesh is seen reading is wanted as authored.
    let loaded: Vec<bool> = streaming
        .textures
        .iter()
        .map(|texture| texture.image.is_some())
        .collect();
    for (index, texture) in streaming.textures.iter().enumerate() {
        wanted[index] = if seen[index] {
            limit_for_side(&texture.figure, side[index])
        } else {
            None
        };
    }

    // 2. What fits.
    let Some(budget) = budget else {
        return;
    };
    let margin = settings.margin(budget.budget);
    let holding: u64 = streaming
        .textures
        .iter()
        .filter(|texture| texture.image.is_some())
        .map(|texture| texture.figure.bytes_at(texture.holding()))
        .sum();
    let others = budget.used.saturating_sub(holding);
    let room = budget.budget.saturating_sub(others).saturating_sub(margin);
    let pairs: Vec<(TextureFigure, Option<u32>)> = streaming
        .textures
        .iter()
        .zip(&wanted)
        .filter(|(texture, _)| texture.image.is_some())
        .map(|(texture, wanted)| (texture.figure, *wanted))
        .collect();
    let cap = fit_cap(&pairs, room);
    streaming.cap = cap;
    let short = holding > room;

    // 3. Loading again: down first, then up, nearest-wanted first.
    let mut in_flight: u64 = streaming
        .textures
        .iter()
        .filter_map(|texture| texture.pending.map(|(to, _)| texture.figure.bytes_at(to)))
        .sum();
    let mut free = budget.available.saturating_sub(margin);
    let mut changes = 0usize;
    let mut ups: Vec<(f32, usize, Option<u32>)> = Vec::new();
    for (index, texture) in streaming.textures.iter_mut().enumerate() {
        let target = smaller(wanted[index], cap);
        if !loaded[index] || texture.pending.is_some() || target == texture.loaded {
            continue;
        }
        if order(target) < order(texture.loaded) {
            let far = order(target).saturating_mul(4) <= texture.figure.side_at(texture.loaded);
            if short || far {
                limit.set_for(texture.path.clone(), target);
                asset_server.reload(texture.path.clone());
                texture.pending = Some((target, now));
                changes += 1;
            }
        } else {
            let gain = side[index].min(texture.figure.side_at(target)) as f32
                / texture.figure.side_at(texture.loaded).max(1) as f32;
            ups.push((gain, index, target));
        }
    }
    ups.sort_by(|a, b| b.0.total_cmp(&a.0));
    let waiting_up = ups.len();
    for (_, index, target) in ups {
        let texture = &mut streaming.textures[index];
        let bytes = texture.figure.bytes_at(target);
        if in_flight + bytes > STEP.max(bytes) || bytes > free {
            break;
        }
        limit.set_for(texture.path.clone(), target);
        asset_server.reload(texture.path.clone());
        texture.pending = Some((target, now));
        in_flight += bytes;
        free -= bytes;
        changes += 1;
    }

    let pending = streaming
        .textures
        .iter()
        .filter(|texture| texture.pending.is_some())
        .count();
    // Settled: every texture known, none coming, none waiting for room it
    // could have (one that does not fit beside what is free waits for good).
    let settled = pending == 0 && changes == 0;
    streaming.bytes = streaming
        .textures
        .iter()
        .filter(|texture| texture.image.is_some())
        .map(|texture| texture.figure.bytes_at(texture.loaded))
        .sum();
    streaming.settled = settled;
    let detail = format!("{pending} loading, {waiting_up} to come");
    report(&mut readiness, settled, detail);

    if settled && !streaming.told {
        streaming.told = true;
        let gb = |bytes: u64| gate::gigabytes(bytes, false);
        let mut sides: Vec<(u32, usize)> = Vec::new();
        for texture in streaming
            .textures
            .iter()
            .filter(|texture| texture.image.is_some())
        {
            let side = texture.figure.side_at(texture.loaded);
            match sides.iter_mut().find(|(s, _)| *s == side) {
                Some((_, count)) => *count += 1,
                None => sides.push((side, 1)),
            }
        }
        sides.sort_by(|a, b| b.0.cmp(&a.0));
        let sides: Vec<String> = sides
            .iter()
            .map(|(side, count)| format!("{count} at {side}"))
            .collect();
        info!(
            "Texture streaming for {}: settled in {:.1} s, {} for {} textures ({}) in {} of room, cap {} \
             (budget {}, in use {}, margin {})",
            streaming.scene,
            streaming.started.map_or(0.0, |at| now.duration_since(at).as_secs_f32()),
            gb(streaming.bytes),
            streaming.textures.iter().filter(|texture| texture.image.is_some()).count(),
            sides.join(", "),
            gb(room),
            cap.map_or("none".to_string(), |cap| cap.to_string()),
            gb(budget.budget),
            gb(budget.used),
            gb(margin),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brt_texels::fit::TexelLayout;

    fn rgba(side: u32) -> TextureFigure {
        TextureFigure {
            width: side,
            height: side,
            layout: TexelLayout::Rgba8,
        }
    }

    #[test]
    fn a_texture_is_wanted_at_the_power_of_two_over_its_side_on_screen() {
        let texture = rgba(4096);
        assert_eq!(limit_for_side(&texture, 10), Some(256));
        assert_eq!(limit_for_side(&texture, 300), Some(512));
        assert_eq!(limit_for_side(&texture, 1024), Some(1024));
        assert_eq!(limit_for_side(&texture, 3000), None);
        assert_eq!(limit_for_side(&texture, u32::MAX), None);
        // A texture smaller than the floor is as authored.
        assert_eq!(limit_for_side(&rgba(128), 10), None);
    }

    #[test]
    fn the_cap_gives_way_only_where_the_wanted_sizes_do_not_fit() {
        let near = (rgba(4096), None);
        let far = (rgba(4096), Some(256));
        let all = rgba(4096).bytes_at(None) + rgba(4096).bytes_at(Some(256));
        assert_eq!(fit_cap(&[near, far], all), None);
        // Less room: the near one gives way, the far one keeps its size.
        let at_2048 = rgba(4096).bytes_at(Some(2048)) + rgba(4096).bytes_at(Some(256));
        assert_eq!(fit_cap(&[near, far], at_2048), Some(2048));
        assert_eq!(fit_cap(&[near, far], 0), Some(256));
    }

    #[test]
    fn a_mesh_close_up_wants_all_and_one_far_away_little() {
        let tan_half = (45f32.to_radians() / 2.0).tan();
        // The camera inside the bounds: all of it.
        assert_eq!(side_on_screen(10.0, 5.0, 1080.0, tan_half), u32::MAX);
        // A metre-wide thing 100 m away: a few pixels.
        assert!(side_on_screen(0.5, 100.0, 1080.0, tan_half) < 16);
        // The same at 2 m: hundreds.
        assert!(side_on_screen(0.5, 2.0, 1080.0, tan_half) > 300);
    }
}
