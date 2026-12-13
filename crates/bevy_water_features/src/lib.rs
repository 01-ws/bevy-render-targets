//! Water for Bevy.
//!
//! A [`Water`] component makes a level sheet of water where its entity is:
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_water_features::{Water, WaterPlugin, WaterViewer};
//!
//! App::new()
//!     .add_plugins((DefaultPlugins, WaterPlugin))
//!     .add_systems(Startup, |mut commands: Commands| {
//!         commands.spawn((Camera3d::default(), WaterViewer));
//!         commands.spawn((
//!             Water {
//!                 size: Vec2::new(40.0, 25.0),
//!                 flow: Vec2::new(0.6, 0.0),
//!                 ..default()
//!             },
//!             Transform::from_xyz(0.0, 0.4, 0.0),
//!         ));
//!     })
//!     .run();
//! ```
//!
//! What the surface does:
//!
//! - **Ripples and flow.** Two layers of ripples, carried along by
//!   [`Water::flow`]; with no flow they still drift, as on a pond.
//! - **Depth.** What is under the water is seen through it, bent, and gives
//!   way to the water's own colour with the depth of water in front of it:
//!   clear at the edge, [`Water::color`] (lit like any surface, so a muddy
//!   flood is brown in the sun and not black) where there is more of it in
//!   the way than [`Water::clarity`]. The depth is the real one, from the
//!   camera's depth prepass.
//! - **Foam** where the water meets something, and in streaks on a current.
//! - **Rain**: rings, as many as [`Water::rain`] says.
//! - **A mirror.** With [`Water::reflect`], what is above the water is drawn
//!   a second time from under it ([`mirror`]) and the surface shows that
//!   picture: the arcade over a flooded court, not just the sky.
//!
//! The surface is Bevy's `StandardMaterial` with an extension, so the sun's
//! glint, shadows, fog and the sky's light on it are the renderer's own.
//!
//! Water that is not a level sheet (a simulated flood played from a
//! geometry cache, a fall) has a material of its own, [`white_water`]: clear
//! where it is slow and foam where it is fast.
//!
//! What a camera needs: a `DepthPrepass` for the depth (without one the
//! water is everywhere as deep as [`Water::clarity`]), and screen-space
//! transmission (Bevy's default) for what is under it to show.
//!
//! Distances are metres and the up axis is Y. The water is level.

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    light::NotShadowCaster,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat},
    shader::ShaderRef,
};

pub mod mirror;

pub use mirror::{MirrorCamera, WaterViewer};

/// Adds [`Water`].
pub struct WaterPlugin;

impl Plugin for WaterPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "water.wesl");
        embedded_asset!(app, "white_water.wesl");
        app.add_plugins(MaterialPlugin::<WaterMaterial>::default())
            .add_plugins(MaterialPlugin::<WhiteWaterMaterial>::default())
            .add_systems(Startup, make_ripples)
            .add_systems(
                Update,
                (build, mirror::maintain).chain().in_set(WaterSystems),
            );
    }
}

/// The systems that build and keep the water, in `Update`.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaterSystems;

/// The material of a [`Water`] surface.
pub type WaterMaterial = ExtendedMaterial<StandardMaterial, WaterSurface>;

/// A level sheet of water, centred on its entity and as wide and long as
/// `size`. Change any field and the water follows.
#[derive(Component, Clone, Debug, PartialEq)]
#[require(Transform, Visibility)]
pub struct Water {
    /// Width (X) and length (Z), in metres.
    pub size: Vec2,
    /// Which way and how fast the water runs over the ground (X, Z), in
    /// metres a second.
    pub flow: Vec2,
    /// What deep water looks like.
    pub color: Color,
    /// How far into the water one sees before it is all [`Water::color`],
    /// in metres.
    pub clarity: f32,
    /// How rough the surface is with ripples, 0 (a mirror) to 1.
    pub waves: f32,
    /// The size of the larger ripples, in metres.
    pub wave_length: f32,
    /// How much foam, 0 to 1.
    pub foam: f32,
    /// How hard it rains on it, 0 to 1.
    pub rain: f32,
    /// Mirror the scene in it ([`mirror`]). The scene is drawn a second
    /// time for it; off, the surface shows the sky's light only.
    pub reflect: bool,
}

impl Default for Water {
    fn default() -> Self {
        Self {
            size: Vec2::splat(20.0),
            flow: Vec2::ZERO,
            color: Color::linear_rgb(0.05, 0.16, 0.14),
            clarity: 1.2,
            waves: 0.35,
            wave_length: 1.6,
            foam: 0.5,
            rain: 0.0,
            reflect: true,
        }
    }
}

/// What the plugin has built for a [`Water`].
#[derive(Component)]
pub(crate) struct Built {
    size: Vec2,
    was: Water,
}

#[derive(Clone, Copy, Default, Debug, ShaderType)]
pub(crate) struct WaterUniform {
    /// xy: the flow (world X and Z), m/s. z: the larger ripples' size, m.
    /// w: how steep the ripples are.
    flow: Vec4,
    /// x: foam, 0 to 1. y: rain, 0 to 1. z: 1 while there is a mirror
    /// picture. w: how far ripples push the mirror picture about.
    look: Vec4,
    /// rgb: the colour of the water's own body. a: how far one sees into
    /// it, in metres.
    body: Vec4,
}

/// The part of [`WaterMaterial`] that is water.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct WaterSurface {
    #[uniform(100)]
    uniform: WaterUniform,
    /// Ripples: slopes in red and green, height in blue. It tiles.
    #[texture(101)]
    #[sampler(102)]
    ripples: Handle<Image>,
    /// The scene above the water, from under it ([`mirror`]). It has no
    /// sampler of its own and is read with the ripples': a fragment shader
    /// has sixteen samplers on Metal and `StandardMaterial` with its sky,
    /// shadows and transmission uses fifteen, so a seventeenth here was a
    /// pipeline that could not be made and a demo that quit (the A18 Pro's
    /// report). The ripples' sampler repeats, which the shader keeps from
    /// mattering by never reading the picture at its edge.
    #[texture(103)]
    pub(crate) mirror: Option<Handle<Image>>,
}

impl WaterSurface {
    pub(crate) fn set_mirror(&mut self, picture: Option<Handle<Image>>) {
        self.uniform.look.z = if picture.is_some() { 1.0 } else { 0.0 };
        self.mirror = picture;
    }
}

impl MaterialExtension for WaterSurface {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_water_features/water.wesl".into()
    }

    /// Not in the depth prepass: the depth under the water is what the
    /// prepass has to hold for the water to read.
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

/// The material of water that is thrown about, on any mesh: see
/// [`white_water`].
pub type WhiteWaterMaterial = ExtendedMaterial<StandardMaterial, WhiteWater>;

/// The part of [`WhiteWaterMaterial`] that says where the water is clear
/// and where it is foam. It reads how fast each vertex moves from the
/// alpha of the mesh's vertex colour, 0 (still) to 1 (as fast as it gets).
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct WhiteWater {
    #[uniform(100)]
    uniform: WhiteWaterUniform,
}

#[derive(Clone, Copy, Default, Debug, ShaderType)]
struct WhiteWaterUniform {
    /// rgb: the water's own tint where it is clear.
    tint: Vec4,
    /// x, y: the speed shares between which broken water turns to foam.
    /// z: how rough foam is.
    foam: Vec4,
    /// x, y: how tightly the surface bends (1 over the radius, in metres)
    /// where foam begins and where it is full. z: the size of the foam's
    /// own pattern, in metres. w: how much small ripples tilt what is
    /// clear.
    broken: Vec4,
}

impl MaterialExtension for WhiteWater {
    fn fragment_shader() -> ShaderRef {
        "embedded://bevy_water_features/white_water.wesl".into()
    }
}

/// A material for water that is thrown about (a simulated flood, a fall):
/// clear and glossy, with `tint` in it, and white foam where its surface is
/// broken (spray, crests, the edges of sheets) and it is moving fast.
/// `foam_from` and `foam_to` are the speeds, as shares of the fastest (the
/// vertex colour's alpha), between which broken water turns white: below
/// the first it is clear however broken.
///
/// Speed alone does not make foam: in a burst nearly all of the water is
/// fast, and all of it white is milk.
pub fn white_water(tint: Color, foam_from: f32, foam_to: f32) -> WhiteWaterMaterial {
    let tint = tint.to_linear();
    WhiteWaterMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.06,
            metallic: 0.0,
            reflectance: 0.35,
            specular_transmission: 0.97,
            ior: 1.33,
            // A sheet of thrown water is thin.
            thickness: 0.15,
            // A simulated surface has no inside and outside to speak of.
            double_sided: true,
            cull_mode: None,
            ..default()
        },
        extension: WhiteWater {
            uniform: WhiteWaterUniform {
                tint: Vec4::new(tint.red, tint.green, tint.blue, 1.0),
                foam: Vec4::new(foam_from, foam_to.max(foam_from + 1e-3), 0.65, 0.0),
                // Foam from a bend of 12 cm radius, all of it at 3 cm; a
                // pattern 25 cm across; ripples that tilt the surface by a
                // sixth.
                broken: Vec4::new(8.0, 32.0, 0.25, 0.3),
            },
        },
    }
}

/// The steepest a ripple gets, as a slope, with [`Water::waves`] at 1.
const STEEPEST: f32 = 0.22;
/// How far a ripple at its steepest pushes the mirror picture, as a share
/// of the picture's width.
const MIRROR_PUSH: f32 = 0.08;

fn uniform(water: &Water, mirrored: bool) -> WaterUniform {
    WaterUniform {
        flow: Vec4::new(
            water.flow.x,
            water.flow.y,
            water.wave_length.max(0.05),
            water.waves.clamp(0.0, 1.0) * STEEPEST,
        ),
        look: Vec4::new(
            water.foam.clamp(0.0, 1.0),
            water.rain.clamp(0.0, 1.0),
            if mirrored { 1.0 } else { 0.0 },
            MIRROR_PUSH,
        ),
        body: {
            let color = water.color.to_linear();
            Vec4::new(color.red, color.green, color.blue, water.clarity.max(0.01))
        },
    }
}

fn surface(water: &Water) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        // The ripples are in the normal; between them water is smooth.
        perceptual_roughness: 0.05,
        metallic: 0.0,
        // Water reflects 2% head on.
        reflectance: 0.35,
        specular_transmission: 1.0,
        ior: 1.33,
        // The shader puts the real depth here where it has one.
        thickness: water.clarity,
        attenuation_color: water.color,
        attenuation_distance: water.clarity.max(0.01),
        ..default()
    }
}

/// The ripple texture, shared by all water.
#[derive(Resource)]
pub(crate) struct Ripples(Handle<Image>);

fn make_ripples(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    commands.insert_resource(Ripples(images.add(ripples::image())));
}

/// Gives a [`Water`] its mesh and material, and keeps them as it changes.
#[allow(clippy::type_complexity)]
fn build(
    mut commands: Commands,
    ripples: Option<Res<Ripples>>,
    mut waters: Query<
        (
            Entity,
            &Water,
            Option<&mut Built>,
            Option<&MeshMaterial3d<WaterMaterial>>,
        ),
        Or<(Changed<Water>, Without<Built>)>,
    >,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    let Some(ripples) = ripples else {
        return;
    };
    for (entity, water, built, material) in &mut waters {
        let sheet = |meshes: &mut Assets<Mesh>| {
            meshes.add(Plane3d::default().mesh().size(water.size.x, water.size.y))
        };
        match (built, material) {
            (Some(mut built), Some(material)) => {
                if built.was == *water {
                    continue;
                }
                if built.size != water.size {
                    commands.entity(entity).insert(Mesh3d(sheet(&mut meshes)));
                    built.size = water.size;
                }
                if let Some(mut material) = materials.get_mut(&material.0) {
                    let mirrored = material.extension.mirror.is_some();
                    material.base = surface(water);
                    material.extension.uniform = uniform(water, mirrored);
                }
                built.was = water.clone();
            }
            _ => {
                let material = materials.add(WaterMaterial {
                    base: surface(water),
                    extension: WaterSurface {
                        uniform: uniform(water, false),
                        ripples: ripples.0.clone(),
                        mirror: None,
                    },
                });
                commands.entity(entity).insert((
                    Mesh3d(sheet(&mut meshes)),
                    MeshMaterial3d(material),
                    NotShadowCaster,
                    Built {
                        size: water.size,
                        was: water.clone(),
                    },
                ));
            }
        }
    }
}

/// The ripple texture: a sum of waves whose lengths divide the tile, so it
/// repeats without a seam.
mod ripples {
    use super::*;

    pub(super) const SIZE: usize = 256;
    const WAVES: usize = 48;

    /// A wave: how many times it crosses the tile each way, how high it is
    /// and where it starts.
    struct Wave {
        across: Vec2,
        height: f32,
        phase: f32,
    }

    fn waves() -> Vec<Wave> {
        // A fixed seed: the water is the same on every run.
        let mut state = 0x2545_f491u32;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        (0..WAVES)
            .map(|index| {
                // From one crossing of the tile to twenty: the long ones
                // carry the shape, the short ones the sparkle.
                let length = 1.0 + 19.0 * (index as f32 / (WAVES - 1) as f32).powf(1.6);
                let angle = random() * core::f32::consts::TAU;
                let across = Vec2::new(
                    (angle.cos() * length).round(),
                    (angle.sin() * length).round(),
                );
                let across = if across == Vec2::ZERO {
                    Vec2::X
                } else {
                    across
                };
                Wave {
                    across,
                    height: across.length().powf(-1.4),
                    phase: random() * core::f32::consts::TAU,
                }
            })
            .collect()
    }

    /// The height and its slopes at `at` (0 to 1 across the tile).
    fn sample(waves: &[Wave], at: Vec2) -> (f32, Vec2) {
        let mut height = 0.0;
        let mut slope = Vec2::ZERO;
        for wave in waves {
            let angle = core::f32::consts::TAU * wave.across.dot(at) + wave.phase;
            height += wave.height * angle.sin();
            slope += wave.across * (wave.height * angle.cos());
        }
        (height, slope)
    }

    /// Slopes in red and green (0.5 is level), height in blue, with every
    /// mip down to one texel.
    pub(super) fn image() -> Image {
        let waves = waves();
        let texels: Vec<(f32, Vec2)> = (0..SIZE * SIZE)
            .map(|index| {
                let at = Vec2::new((index % SIZE) as f32, (index / SIZE) as f32) / SIZE as f32;
                sample(&waves, at)
            })
            .collect();
        let steepest = texels
            .iter()
            .map(|(_, slope)| slope.abs().max_element())
            .fold(1e-6, f32::max);
        let (low, high) = texels
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), texel| {
                (low.min(texel.0), high.max(texel.0))
            });
        let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let mut level: Vec<[u8; 4]> = texels
            .iter()
            .map(|(height, slope)| {
                [
                    byte(0.5 + 0.5 * slope.x / steepest),
                    byte(0.5 + 0.5 * slope.y / steepest),
                    byte((height - low) / (high - low)),
                    255,
                ]
            })
            .collect();

        let mut data = Vec::with_capacity(SIZE * SIZE * 4 * 4 / 3 + 4);
        let mut side = SIZE;
        let mut levels = 0;
        loop {
            data.extend(level.iter().flatten());
            levels += 1;
            if side == 1 {
                break;
            }
            let half = side / 2;
            level = (0..half * half)
                .map(|index| {
                    let (x, y) = (index % half * 2, index / half * 2);
                    let mut sum = [0u32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let texel = level[(y + dy) * side + x + dx];
                        for channel in 0..4 {
                            sum[channel] += texel[channel] as u32;
                        }
                    }
                    sum.map(|channel| ((channel + 2) / 4) as u8)
                })
                .collect();
            side = half;
        }

        // `Image::new` takes one level of texels; this has them all.
        let mut image = Image::new_uninit(
            Extent3d {
                width: SIZE as u32,
                height: SIZE as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.data = Some(data);
        image.texture_descriptor.mip_level_count = levels;
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            mipmap_filter: ImageFilterMode::Linear,
            ..ImageSamplerDescriptor::linear()
        });
        image
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_ripples_tile() {
            let waves = waves();
            for at in [Vec2::new(0.13, 0.71), Vec2::new(0.5, 0.02)] {
                let (height, slope) = sample(&waves, at);
                for step in [Vec2::X, Vec2::Y, Vec2::ONE] {
                    let (again, slope_again) = sample(&waves, at + step);
                    assert!((height - again).abs() < 1e-3, "{height} {again}");
                    assert!((slope - slope_again).length() < 1e-2);
                }
            }
        }

        #[test]
        fn the_texture_has_every_mip_and_uses_its_range() {
            let image = image();
            assert_eq!(image.texture_descriptor.mip_level_count, 9);
            let data = image.data.as_ref().unwrap();
            // 256^2 + 128^2 + ... + 1 texels of four bytes.
            assert_eq!(data.len(), 87381 * 4);
            let top = &data[..SIZE * SIZE * 4];
            for channel in 0..3 {
                let values = top.iter().skip(channel).step_by(4);
                let (low, high) = values.fold((255u8, 0u8), |(low, high), value| {
                    (low.min(*value), high.max(*value))
                });
                assert!(low < 40 && high > 215, "channel {channel}: {low} to {high}");
            }
            // The last mip is the level surface.
            let last = &data[data.len() - 4..];
            assert!((last[0] as i32 - 128).abs() <= 2 && (last[1] as i32 - 128).abs() <= 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_surface_is_water() {
        let water = Water::default();
        let material = surface(&water);
        assert_eq!(material.ior, 1.33);
        assert_eq!(material.specular_transmission, 1.0);
        assert_eq!(material.attenuation_distance, water.clarity);
        let still = uniform(
            &Water {
                waves: 0.0,
                ..default()
            },
            false,
        );
        assert_eq!(still.flow.w, 0.0);
        assert_eq!(uniform(&water, true).look.z, 1.0);
    }
}
