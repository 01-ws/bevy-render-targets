//! Geometry caches for Bevy.
//!
//! Bevy animates a mesh by moving its bones or blending its morph targets:
//! the mesh stays the mesh it was. A fluid simulation's surface, a baked
//! collapse or a cloth that tears is a different mesh every frame, with a
//! different number of vertices and triangles, and Bevy has nothing that
//! plays one. This crate does: a [`GeometryCache`] asset (a `.geocache`
//! file, made from an Alembic cache by a converter) and a
//! [`GeometryCachePlayer`] that shows its frames in time.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_render_geometry_cache::{GeometryCachePlayer, GeometryCachePlugin};
//!
//! App::new()
//!     .add_plugins((DefaultPlugins, GeometryCachePlugin))
//!     .add_systems(Startup, |mut commands: Commands, assets: Res<AssetServer>,
//!                            mut materials: ResMut<Assets<StandardMaterial>>| {
//!         commands.spawn((
//!             GeometryCachePlayer::new(assets.load("flood.geocache")),
//!             MeshMaterial3d(materials.add(StandardMaterial::default())),
//!         ));
//!     })
//!     .run();
//! ```
//!
//! The player's entity gets a `Mesh3d` whose mesh is replaced as the frames
//! go by, so everything else about it is Bevy's: any material, shadows,
//! transmission, fog. Each frame's vertices carry how fast they were moving
//! as a vertex colour between [`GeometryCachePlayer::slow`] and
//! [`GeometryCachePlayer::fast`], which `StandardMaterial` multiplies into
//! its base colour: fast water is white water. The colour's alpha is the
//! speed as a number, 0 to 1, for a material that makes its own use of it
//! (`bevy_water_features`'s white water does).
//!
//! A frame is decoded on a worker thread while the one before it is shown.
//! Where decoding cannot keep up with the cache's rate, frames are skipped
//! and the motion keeps its speed.
//!
//! The file is small because it is not what the simulation wrote: vertices
//! are merged on a grid, positions are sixteen bits a coordinate within the
//! frame's bounds, normals are not stored (they are worked out from the
//! triangles when a frame is decoded), and each frame is compressed.
//! `format.md` beside this crate describes it.

use std::io::Read;
use std::sync::Arc;

use bevy::{
    asset::{Asset, AssetLoader, LoadContext, RenderAssetUsages, io::Reader},
    camera::primitives::Aabb,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};

/// Adds the [`GeometryCache`] asset, its loader and the player.
pub struct GeometryCachePlugin;

impl Plugin for GeometryCachePlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<GeometryCache>()
            .register_asset_loader(GeometryCacheLoader)
            .add_systems(Update, play.in_set(GeometryCacheSystems));
    }
}

/// The system that moves the players on, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GeometryCacheSystems;

const MAGIC: &[u8; 8] = b"BRTGEOC1";
const HEADER: usize = 8 + 4 + 4 + 24 + 4;
const ENTRY: usize = 8 + 4 + 4 + 4 + 24;

/// One frame of a cache: where its block is and what is in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    offset: usize,
    length: usize,
    pub vertices: u32,
    pub triangles: u32,
    /// The frame's bounds, which its positions are counted across.
    pub min: Vec3,
    pub max: Vec3,
}

/// A mesh that is a different mesh every frame.
#[derive(Asset, TypePath, Clone, Debug)]
pub struct GeometryCache {
    frames: Vec<Frame>,
    /// Frames a second, at the speed the cache was made for.
    pub frames_per_second: f32,
    /// The bounds of all its frames.
    pub min: Vec3,
    pub max: Vec3,
    /// The speed, in metres a second, that counts as fast.
    pub fast: f32,
    data: Arc<[u8]>,
}

/// Why a file is not a geometry cache.
#[derive(Debug)]
pub enum CacheError {
    Io(std::io::Error),
    Format(String),
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Format(what) => write!(f, "not a geometry cache: {what}"),
        }
    }
}

impl std::error::Error for CacheError {}

impl From<std::io::Error> for CacheError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl GeometryCache {
    /// Reads a `.geocache` file's bytes.
    pub fn from_bytes(data: Vec<u8>) -> Result<Self, CacheError> {
        let wrong = |what: &str| CacheError::Format(what.into());
        if data.len() < HEADER || &data[..8] != MAGIC {
            return Err(wrong("it does not begin with BRTGEOC1"));
        }
        let u32_at = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let f32_at = |at: usize| f32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let vec3_at = |at: usize| Vec3::new(f32_at(at), f32_at(at + 4), f32_at(at + 8));
        let count = u32_at(8) as usize;
        let frames_per_second = f32_at(12);
        if !(frames_per_second.is_finite() && frames_per_second > 0.0) {
            return Err(wrong("its frame rate is not a rate"));
        }
        let table = count
            .checked_mul(ENTRY)
            .and_then(|table| table.checked_add(HEADER))
            .filter(|end| *end <= data.len())
            .ok_or_else(|| wrong("its table of frames runs past its end"))?;
        let mut frames = Vec::with_capacity(count);
        for index in 0..count {
            let at = HEADER + index * ENTRY;
            let offset = u64::from_le_bytes(data[at..at + 8].try_into().unwrap()) as usize;
            let length = u32_at(at + 8) as usize;
            if offset < table
                || offset
                    .checked_add(length)
                    .is_none_or(|end| end > data.len())
            {
                return Err(CacheError::Format(format!(
                    "frame {index} is not inside the file"
                )));
            }
            frames.push(Frame {
                offset,
                length,
                vertices: u32_at(at + 12),
                triangles: u32_at(at + 16),
                min: vec3_at(at + 20),
                max: vec3_at(at + 32),
            });
        }
        Ok(Self {
            frames,
            frames_per_second,
            min: vec3_at(16),
            max: vec3_at(28),
            fast: f32_at(40),
            data: data.into(),
        })
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// How long it runs at its own speed, in seconds.
    pub fn seconds(&self) -> f32 {
        self.frames.len() as f32 / self.frames_per_second
    }

    /// Frame `index` as a mesh: positions, normals worked out from its
    /// triangles, and each vertex's speed as a colour from `slow` to `fast`.
    pub fn mesh(
        &self,
        index: usize,
        slow: LinearRgba,
        fast: LinearRgba,
    ) -> Result<Mesh, CacheError> {
        let frame = self
            .frames
            .get(index)
            .ok_or_else(|| CacheError::Format(format!("there is no frame {index}")))?;
        let (vertices, triangles) = (frame.vertices as usize, frame.triangles as usize);
        let wanted = vertices * 7 + triangles * 12;
        let mut raw = Vec::with_capacity(wanted);
        flate2::read::ZlibDecoder::new(&self.data[frame.offset..frame.offset + frame.length])
            .read_to_end(&mut raw)?;
        if raw.len() != wanted {
            return Err(CacheError::Format(format!(
                "frame {index} holds {} bytes where its counts say {wanted}",
                raw.len()
            )));
        }
        let (positions_raw, rest) = raw.split_at(vertices * 6);
        let (speeds, indices_raw) = rest.split_at(vertices);

        let span = (frame.max - frame.min) / 65535.0;
        let positions: Vec<[f32; 3]> = positions_raw
            .as_chunks::<6>()
            .0
            .iter()
            .map(|at| {
                let coordinate = |n: usize| u16::from_le_bytes([at[n * 2], at[n * 2 + 1]]) as f32;
                (frame.min + Vec3::new(coordinate(0), coordinate(1), coordinate(2)) * span)
                    .to_array()
            })
            .collect();

        // Each index is stored as the zigzag of its difference from the one
        // before it.
        let mut running = 0i64;
        let mut indices = Vec::with_capacity(triangles * 3);
        for at in indices_raw.as_chunks::<4>().0 {
            let zigzag = u32::from_le_bytes(*at) as i64;
            running += (zigzag >> 1) ^ -(zigzag & 1);
            if running < 0 || running as usize >= vertices {
                return Err(CacheError::Format(format!(
                    "frame {index} names a vertex it does not have"
                )));
            }
            indices.push(running as u32);
        }

        // A vertex's normal: its triangles' normals, each weighted by the
        // triangle's area (the length of the cross product is twice that).
        let mut normals = vec![Vec3::ZERO; vertices];
        for triangle in indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|vertex| vertex as usize);
            let (pa, pb, pc) = (
                Vec3::from(positions[a]),
                Vec3::from(positions[b]),
                Vec3::from(positions[c]),
            );
            let normal = (pb - pa).cross(pc - pa);
            normals[a] += normal;
            normals[b] += normal;
            normals[c] += normal;
        }
        let mut normals: Vec<Vec3> = normals
            .into_iter()
            .map(|normal| normal.try_normalize().unwrap_or(Vec3::Y))
            .collect();
        // The cache's surface is a cut of the simulation's: fewer and
        // larger triangles, which fold where the simulation's curved. A
        // normal taken a little from its neighbours' shades those folds as
        // the curves they stand for. Twice: each time a vertex takes as
        // much from the vertices it shares triangles with as it has itself.
        for _ in 0..SMOOTHED {
            let mut around = vec![Vec3::ZERO; vertices];
            for triangle in indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(|vertex| vertex as usize);
                around[a] += normals[b] + normals[c];
                around[b] += normals[a] + normals[c];
                around[c] += normals[a] + normals[b];
            }
            for (normal, around) in normals.iter_mut().zip(around) {
                let near = around.try_normalize().unwrap_or(*normal);
                *normal = (*normal + near).try_normalize().unwrap_or(*normal);
            }
        }
        let normals: Vec<[f32; 3]> = normals
            .into_iter()
            .map(|normal| normal.to_array())
            .collect();

        // The colour goes from `slow` to `fast` with the speed, and its
        // alpha is the speed itself (0 to 1), for a material that wants the
        // number and not the colour. An opaque material ignores alpha.
        let colors: Vec<[f32; 4]> = speeds
            .iter()
            .map(|speed| {
                let share = *speed as f32 / 255.0;
                // White water comes in early: half speed is most of the way.
                let eased = share * (2.0 - share);
                let color = slow.to_vec4() + (fast.to_vec4() - slow.to_vec4()) * eased;
                [color.x, color.y, color.z, share]
            })
            .collect();

        // Nothing on the CPU wants it once it is drawn.
        Ok(Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices)))
    }
}

/// Loads `.geocache` files.
#[derive(Default, TypePath)]
pub struct GeometryCacheLoader;

impl AssetLoader for GeometryCacheLoader {
    type Asset = GeometryCache;
    type Settings = ();
    type Error = CacheError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<GeometryCache, CacheError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        GeometryCache::from_bytes(bytes)
    }

    fn extensions(&self) -> &[&str] {
        &["geocache"]
    }
}

/// How many times a decoded frame's normals are taken towards their
/// neighbours' (see where they are worked out).
const SMOOTHED: usize = 2;

/// Plays a [`GeometryCache`]: put it on an entity with a material.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct GeometryCachePlayer {
    pub cache: Handle<GeometryCache>,
    /// Seconds into the cache, at its own speed.
    pub time: f32,
    /// How fast it plays: 1 is the cache's own speed, 0.5 half of it.
    pub speed: f32,
    pub playing: bool,
    /// Starts again when it ends, after [`GeometryCachePlayer::hold`]
    /// seconds on its last frame. Without this it stays on its last frame.
    pub repeat: bool,
    pub hold: f32,
    /// The vertex colour of what is still, and of what moves as fast as the
    /// cache's [`GeometryCache::fast`].
    pub slow: LinearRgba,
    pub fast: LinearRgba,
}

impl GeometryCachePlayer {
    pub fn new(cache: Handle<GeometryCache>) -> Self {
        Self {
            cache,
            time: 0.0,
            speed: 1.0,
            playing: true,
            repeat: true,
            hold: 2.0,
            slow: LinearRgba::new(0.55, 0.72, 0.74, 1.0),
            fast: LinearRgba::WHITE,
        }
    }

    /// The frame that shows at this time, of `count`.
    fn frame(&self, cache: &GeometryCache) -> usize {
        let count = cache.frames.len().max(1);
        ((self.time * cache.frames_per_second) as usize).min(count - 1)
    }
}

/// What the plugin keeps for a player.
#[derive(Component)]
struct Shown {
    /// The entity's mesh, once a first frame has been decoded. Not before:
    /// a mesh with nothing in it is not one a pipeline can be made for.
    mesh: Option<Handle<Mesh>>,
    /// The frame in the mesh, and the one being decoded.
    frame: Option<usize>,
    decoding: Option<(usize, Task<Result<Mesh, CacheError>>)>,
}

fn play(
    time: Res<Time>,
    caches: Res<Assets<GeometryCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut players: Query<(Entity, &mut GeometryCachePlayer, Option<&mut Shown>)>,
    mut commands: Commands,
) {
    for (entity, mut player, shown) in &mut players {
        let Some(cache) = caches.get(&player.cache) else {
            continue;
        };
        if cache.frames.is_empty() {
            continue;
        }
        let Some(mut shown) = shown else {
            commands.entity(entity).insert(Shown {
                mesh: None,
                frame: None,
                decoding: None,
            });
            continue;
        };

        if player.playing {
            let end = cache.seconds();
            let next = player.time + time.delta_secs() * player.speed;
            let next = if next >= end + player.hold.max(0.0) && player.repeat {
                0.0
            } else {
                next.min(end + player.hold.max(0.0))
            };
            if next != player.time {
                player.time = next;
            }
        }
        let wanted = player.frame(cache);

        // A frame that has been decoded goes into the mesh.
        if let Some((frame, task)) = &mut shown.decoding
            && let Some(result) = check_ready(task)
        {
            let frame = *frame;
            shown.decoding = None;
            match result {
                Ok(mesh) => {
                    match &shown.mesh {
                        Some(handle) => {
                            let _ = meshes.insert(handle.id(), mesh);
                        }
                        None => {
                            // The cache's bounds, for all its frames: it is
                            // not culled by where its first frame was.
                            let handle = meshes.add(mesh);
                            commands.entity(entity).insert((
                                Mesh3d(handle.clone()),
                                Aabb::from_min_max(cache.min, cache.max),
                            ));
                            shown.mesh = Some(handle);
                        }
                    }
                    shown.frame = Some(frame);
                }
                Err(error) => {
                    error!("geometry cache: {error}");
                    player.playing = false;
                }
            }
        }
        // The frame the time asks for is decoded next: if decoding is slower
        // than the cache, the frames in between are never asked for.
        if shown.decoding.is_none() && shown.frame != Some(wanted) {
            let cache = cache.clone();
            let (slow, fast) = (player.slow, player.fast);
            shown.decoding = Some((
                wanted,
                AsyncComputeTaskPool::get().spawn(async move { cache.mesh(wanted, slow, fast) }),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A cache of `frames`, each (positions, speeds, triangles), as the
    /// converter writes it.
    fn file(frames: &[(Vec<[u16; 3]>, Vec<u8>, Vec<[u32; 3]>)], min: Vec3, max: Vec3) -> Vec<u8> {
        let blocks: Vec<Vec<u8>> = frames
            .iter()
            .map(|(positions, speeds, triangles)| {
                let mut raw = Vec::new();
                for position in positions {
                    for coordinate in position {
                        raw.extend(coordinate.to_le_bytes());
                    }
                }
                raw.extend(speeds);
                let mut before = 0i64;
                for index in triangles.iter().flatten() {
                    let delta = *index as i64 - before;
                    before = *index as i64;
                    raw.extend((((delta << 1) ^ (delta >> 63)) as u32).to_le_bytes());
                }
                let mut encoder =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(&raw).unwrap();
                encoder.finish().unwrap()
            })
            .collect();
        let mut data = Vec::new();
        data.extend(MAGIC);
        data.extend((frames.len() as u32).to_le_bytes());
        data.extend(24.0f32.to_le_bytes());
        for value in min.to_array().into_iter().chain(max.to_array()) {
            data.extend(value.to_le_bytes());
        }
        data.extend(12.0f32.to_le_bytes());
        let mut offset = (HEADER + ENTRY * frames.len()) as u64;
        for (block, (positions, _, triangles)) in blocks.iter().zip(frames) {
            data.extend(offset.to_le_bytes());
            data.extend((block.len() as u32).to_le_bytes());
            data.extend((positions.len() as u32).to_le_bytes());
            data.extend((triangles.len() as u32).to_le_bytes());
            for value in min.to_array().into_iter().chain(max.to_array()) {
                data.extend(value.to_le_bytes());
            }
            offset += block.len() as u64;
        }
        for block in blocks {
            data.extend(block);
        }
        data
    }

    fn square() -> (Vec<[u16; 3]>, Vec<u8>, Vec<[u32; 3]>) {
        (
            vec![[0, 0, 0], [65535, 0, 0], [65535, 0, 65535], [0, 0, 65535]],
            vec![0, 255, 0, 255],
            // Wound so that it faces up.
            vec![[0, 2, 1], [0, 3, 2]],
        )
    }

    #[test]
    fn a_frame_comes_back_as_the_mesh_it_was() {
        let (min, max) = (Vec3::new(-1.0, 2.0, -3.0), Vec3::new(1.0, 2.0, 5.0));
        let cache = GeometryCache::from_bytes(file(&[square()], min, max)).unwrap();
        assert_eq!(cache.frames().len(), 1);
        assert_eq!(cache.frames_per_second, 24.0);
        let mesh = cache.mesh(0, LinearRgba::BLACK, LinearRgba::WHITE).unwrap();
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        assert_eq!(positions[0], [-1.0, 2.0, -3.0]);
        assert_eq!(positions[2], [1.0, 2.0, 5.0]);
        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!("no indices");
        };
        assert_eq!(indices, &[0, 2, 1, 0, 3, 2]);
        let normals = mesh
            .attribute(Mesh::ATTRIBUTE_NORMAL)
            .unwrap()
            .as_float3()
            .unwrap();
        assert!(
            normals.iter().all(|normal| *normal == [0.0, 1.0, 0.0]),
            "{normals:?}"
        );
    }

    #[test]
    fn what_is_not_a_cache_is_refused() {
        assert!(GeometryCache::from_bytes(b"glTF....".to_vec()).is_err());
        let (min, max) = (Vec3::ZERO, Vec3::ONE);
        let mut cut = file(&[square()], min, max);
        cut.truncate(cut.len() - 3);
        assert!(GeometryCache::from_bytes(cut).is_err());
        // A triangle that names a vertex the frame does not have.
        let mut wrong = square();
        wrong.2[1] = [0, 3, 9];
        let cache = GeometryCache::from_bytes(file(&[wrong], min, max)).unwrap();
        assert!(cache.mesh(0, LinearRgba::BLACK, LinearRgba::WHITE).is_err());
        assert!(cache.mesh(1, LinearRgba::BLACK, LinearRgba::WHITE).is_err());
    }

    #[test]
    fn the_time_picks_the_frame_and_stops_at_the_last() {
        let (min, max) = (Vec3::ZERO, Vec3::ONE);
        let cache =
            GeometryCache::from_bytes(file(&[square(), square(), square()], min, max)).unwrap();
        let mut player = GeometryCachePlayer::new(Handle::default());
        assert_eq!(player.frame(&cache), 0);
        player.time = 1.5 / 24.0;
        assert_eq!(player.frame(&cache), 1);
        player.time = 10.0;
        assert_eq!(player.frame(&cache), 2);
        assert_eq!(cache.seconds(), 0.125);
    }
}
