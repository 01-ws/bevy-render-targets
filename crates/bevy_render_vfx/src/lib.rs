//! Authored effects for Bevy: particle systems described once, engine-neutrally, and played with
//! bevy_hanabi.
//!
//! An effect is a `*.effect.json` file (format 1): a list of emitters, each saying what spawns
//! where and how often, how long it lives, how it moves, how its size, colour and opacity go over
//! its life, the flipbook it plays and how it is blended. Units are metres and seconds, axes are
//! glTF's (+Y up), about the effect's origin, with the authoring tool's rotation and scale already
//! applied. A converter outside this repository makes them from Unreal's Cascade systems; any engine can play
//! the same file with its own particles.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_render_vfx::{AuthoredEffect, VfxPlugin};
//!
//! fn place(mut commands: Commands, assets: Res<AssetServer>) {
//!     commands.spawn((
//!         AuthoredEffect::new(assets.load("fx/P_Fire/P_Fire.effect.json")),
//!         Transform::from_xyz(-17.6, 4.1, 35.4),
//!     ));
//! }
//!
//! App::new().add_plugins((DefaultPlugins, VfxPlugin)).add_systems(Startup, place).run();
//! ```
//!
//! How the file's words become Hanabi:
//!
//! - **Colour.** An emitter's colour is HDR, as authored, and lit through the camera's exposure,
//!   as an emissive surface is: each frame the effect's `exposure` property is set from the
//!   view's EV100, so a fire is as bright against the dusk as it was where it was made. A `lit`
//!   emitter (smoke) is taken at a share of that, as Hanabi's particles are not lit.
//! - **Flipbooks** play over each particle's life from frame `frames[0]` to `frames[1]`, without
//!   blending between frames. The opacity is the texture's red or alpha (`opacity_from`).
//! - **Particle lights** (an emitter whose particles each give light) become one point light at
//!   the effect, flickering as the particles come and go.
//! - **Orbit** becomes a swirl about the effect's axis; **speed stretch** a sprite drawn along its
//!   path, longer the faster it goes; **floor** kills what falls below it.
//! - What an emitter lists as `unsupported` (refraction, GPU depth collision) is not drawn, or is
//!   approximated as above. A distortion emitter is left out.

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    platform::collections::HashMap,
    prelude::*,
};
use bevy_hanabi::prelude::*;
use serde::Deserialize;

/// Adds [`AuthoredEffect`], the `*.effect.json` loader, and bevy_hanabi if it is not there.
pub struct VfxPlugin;

impl Plugin for VfxPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<HanabiPlugin>() {
            app.add_plugins(HanabiPlugin);
        }
        app.init_asset::<EffectDescription>()
            .init_asset_loader::<EffectLoader>()
            .init_resource::<SoftDot>()
            .add_systems(Update, (play, expose, flicker));
    }
}

/// The format of effect files this build reads.
pub const FORMAT: u32 = 1;

/// An effect file: its emitters, and the textures they play (loaded beside it).
#[derive(Asset, TypePath, Debug, Clone, Deserialize)]
pub struct EffectDescription {
    pub format: u32,
    pub name: String,
    #[serde(default)]
    pub source: String,
    pub emitters: Vec<Emitter>,
    /// The emitters' textures, by file name, once loaded.
    #[serde(skip)]
    pub textures: HashMap<String, Handle<Image>>,
}

/// One emitter of an effect file.
#[derive(Debug, Clone, Deserialize)]
pub struct Emitter {
    pub name: String,
    /// A file beside the effect file; none is a soft round dot.
    pub texture: Option<String>,
    /// `red` or `alpha`: which of the texture's channels is the opacity.
    #[serde(default = "Emitter::red")]
    pub opacity_from: String,
    /// Lit by the scene where it was made (smoke): drawn at a share of its colour.
    #[serde(default)]
    pub lit: bool,
    /// `alpha` or `add`.
    #[serde(default = "Emitter::alpha")]
    pub blend: String,
    /// `camera` (faces the view) or `velocity` (drawn along its path).
    #[serde(default = "Emitter::camera")]
    pub orient: String,
    /// The flipbook's columns and rows.
    #[serde(default = "Emitter::one_by_one")]
    pub grid: [u32; 2],
    /// The flipbook's first and last frame, played over the particle's life.
    pub frames: Option<[f32; 2]>,
    /// Particles a second.
    pub rate: f32,
    /// Seconds, least and most.
    pub lifetime: [f32; 2],
    pub shape: Shape,
    /// Velocity away from the shape's centre, per metre of offset (1/s), least and most.
    #[serde(default)]
    pub outward: [f32; 2],
    pub velocity: Range3,
    #[serde(default)]
    pub acceleration: [f32; 3],
    /// Width and height, metres, least and most.
    pub size: Range2,
    /// [t, width multiplier, height multiplier] over the particle's life.
    #[serde(default)]
    pub size_over_life: Vec<[f32; 3]>,
    /// [t, r, g, b] over the particle's life, HDR.
    #[serde(default)]
    pub color_over_life: Vec<[f32; 4]>,
    /// [t, a] over the particle's life; above 1 is opaque sooner.
    #[serde(default)]
    pub alpha_over_life: Vec<[f32; 2]>,
    /// `random` or `none`.
    #[serde(default)]
    pub rotation: String,
    pub orbit: Option<Orbit>,
    pub speed_stretch: Option<SpeedStretch>,
    /// What falls below this height (about the effect's origin) is gone.
    pub floor: Option<f32>,
    pub light: Option<ParticleLight>,
    #[serde(default)]
    pub unsupported: Vec<String>,
}

impl Emitter {
    fn red() -> String {
        "red".into()
    }
    fn alpha() -> String {
        "alpha".into()
    }
    fn camera() -> String {
        "camera".into()
    }
    fn one_by_one() -> [u32; 2] {
        [1, 1]
    }

    /// Whether it is drawn: a distortion (refraction) emitter is not.
    pub fn drawn(&self) -> bool {
        !self.unsupported.iter().any(|what| what.starts_with("distortion"))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Shape {
    Point,
    Sphere {
        #[serde(default)]
        centre: [f32; 3],
        radius: f32,
        #[serde(default)]
        surface: bool,
    },
    Box {
        min: [f32; 3],
        max: [f32; 3],
    },
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Range3 {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Range2 {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Orbit {
    pub radius: f32,
    pub turns_per_second: f32,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct SpeedStretch {
    /// How much longer a particle is drawn for each metre a second it moves.
    pub per_metre_per_second: f32,
    /// At most this many times its length.
    pub max: f32,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ParticleLight {
    /// The authoring tool's brightness for each particle.
    pub brightness: f32,
    pub color_scale: [f32; 3],
    #[serde(default)]
    pub radius_scale: f32,
}

#[derive(Default, TypePath)]
struct EffectLoader;

impl AssetLoader for EffectLoader {
    type Asset = EffectDescription;
    type Settings = ();
    type Error = std::io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        context: &mut LoadContext<'_>,
    ) -> Result<EffectDescription, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let mut effect: EffectDescription = serde_json::from_slice(&bytes)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if effect.format != FORMAT {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("an effect of format {}, this build reads {FORMAT}", effect.format),
            ));
        }
        // The textures are files beside the effect's: its path with its own name replaced.
        let own = context.path().to_string();
        let folder = own.rsplit_once('/').map_or(String::new(), |(folder, _)| format!("{folder}/"));
        for emitter in &effect.emitters {
            if let Some(file) = &emitter.texture
                && !effect.textures.contains_key(file)
            {
                let handle = context.load(format!("{folder}{file}"));
                effect.textures.insert(file.clone(), handle);
            }
        }
        Ok(effect)
    }

    fn extensions(&self) -> &[&str] {
        &["effect.json"]
    }
}

/// On an entity with a `Transform`: the effect plays there.
#[derive(Component, Clone, Debug)]
#[require(Transform, Visibility)]
pub struct AuthoredEffect {
    pub description: Handle<EffectDescription>,
    /// How much brighter than authored its colours and its light are.
    pub brightness: f32,
    /// How far it is going, 0 to 1: under a half it makes no new particles (those it has
    /// live out their lives, as a fire dies down) and its light fades with it. A scene's
    /// night-only effect follows the lamps; 1 otherwise.
    pub lit: f32,
}

impl AuthoredEffect {
    pub fn new(description: Handle<EffectDescription>) -> Self {
        Self {
            description,
            brightness: 1.0,
            lit: 1.0,
        }
    }
}

/// An effect's emitters have been made.
#[derive(Component)]
struct Playing;

/// A Hanabi effect of an authored emitter: its colours follow the view's exposure through the
/// effect's `glow` property, so the effect is never made again (which would start its
/// particles over).
#[derive(Component)]
struct ExposedEmitter {
    /// The colour's share: the effect's brightness, and less for a lit emitter.
    scale: f32,
    /// The `glow` last given to the effect.
    glow: f32,
}

/// The effect property every emitter's colours are multiplied by.
const GLOW: &str = "glow";

/// The view's EV100: the main camera's, or a dim evening's.
fn view_ev100(cameras: &Query<&bevy::camera::Exposure, With<Camera3d>>) -> f32 {
    cameras
        .iter()
        .map(|exposure| exposure.ev100)
        .fold(None, |most: Option<f32>, ev| Some(most.map_or(ev, |most| most.max(ev))))
        .unwrap_or(9.7)
}

/// What an authored colour of 1 comes to on screen at `ev100`, times `scale`.
fn colour_scale(scale: f32, ev100: f32) -> f32 {
    // Bevy's exposure: a luminance of 1.2 * 2^EV100 nits is white.
    // `BRT_VFX_NITS` replaces the calibration, for matching a new effect by eye.
    let nits = std::env::var("BRT_VFX_NITS")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .unwrap_or(NITS_PER_UNIT);
    scale * nits / (1.2 * 2f32.powf(ev100))
}

/// An emitter's particle lights, as one light.
#[derive(Component)]
struct EmitterLight {
    lumens: f32,
    seed: f32,
}

/// The texture of an emitter that names none: a soft round dot.
#[derive(Resource)]
struct SoftDot(Handle<Image>);

impl FromWorld for SoftDot {
    fn from_world(world: &mut World) -> Self {
        let side = 32u32;
        let mut data = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let u = (x as f32 + 0.5) / side as f32 * 2.0 - 1.0;
                let v = (y as f32 + 0.5) / side as f32 * 2.0 - 1.0;
                // Unreal's RadialGradientExponential to the fourth power, as its particle
                // materials have it.
                let r = (1.0 - (u * u + v * v).sqrt()).clamp(0.0, 1.0).powi(4);
                let value = (r * 255.0).round() as u8;
                data.extend_from_slice(&[255, 255, 255, value.max((r * 255.0) as u8)]);
                let len = data.len();
                data[len - 4] = value;
            }
        }
        let image = Image::new(
            bevy::render::render_resource::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            data,
            bevy::render::render_resource::TextureFormat::Rgba8Unorm,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        Self(world.resource_mut::<Assets<Image>>().add(image))
    }
}

/// How bright an authored colour of 1 is, in nits: what turns an authoring tool's particle
/// colours into light for the view's exposure. Matched by eye to Unreal's Beach House fire
/// beside the same view of it (EV100 12).
pub const NITS_PER_UNIT: f32 = 250.0;
/// The lumens of a particle light of brightness 1: matched by eye to Unreal's Beach House fire,
/// whose flames' particle lights turn the sand orange around the pit.
const PARTICLE_LIGHT_LUMENS: f32 = 100.0;
/// The share of its colour a lit emitter (smoke) is drawn at: near a fire it is lit by the
/// fire's own particle lights, and glows as brightly as its colour.
const LIT_SHARE: f32 = 1.2;

/// Makes the emitters of every effect whose description has loaded.
#[allow(clippy::type_complexity)]
fn play(
    mut commands: Commands,
    effects: Query<(Entity, &AuthoredEffect), Without<Playing>>,
    descriptions: Res<Assets<EffectDescription>>,
    mut assets: ResMut<Assets<EffectAsset>>,
    dot: Res<SoftDot>,
    cameras: Query<&bevy::camera::Exposure, With<Camera3d>>,
) {
    let ev100 = view_ev100(&cameras);
    for (entity, authored) in &effects {
        let Some(description) = descriptions.get(&authored.description) else {
            continue;
        };
        commands.entity(entity).insert(Playing);
        let mut lumens = 0.0;
        commands.entity(entity).with_children(|parent| {
            for (index, emitter) in description.emitters.iter().enumerate() {
                if !emitter.drawn() {
                    continue;
                }
                let texture = emitter
                    .texture
                    .as_ref()
                    .and_then(|file| description.textures.get(file).cloned())
                    .unwrap_or_else(|| dot.0.clone());
                let name = format!("{} {} {index}", description.name, emitter.name);
                let scale = authored.brightness * if emitter.lit { LIT_SHARE } else { 1.0 };
                let asset = assets.add(build(emitter, &name));
                let glow = colour_scale(scale, ev100);
                let mut properties = EffectProperties::default();
                properties.set(GLOW, glow.into());
                parent.spawn((
                    ParticleEffect::new(asset),
                    properties,
                    EffectMaterial {
                        images: vec![texture],
                    },
                    ExposedEmitter { scale, glow },
                    Transform::default(),
                    Name::new(format!("{} ({index})", emitter.name)),
                ));
                if let Some(light) = emitter.light {
                    // As many particles give light as live at once, each about its brightness
                    // in the authoring tool's units: about a candela, a twelfth of a lumen a
                    // steradian.
                    let alive = emitter.rate * (emitter.lifetime[0] + emitter.lifetime[1]) * 0.5;
                    lumens += light.brightness * alive * PARTICLE_LIGHT_LUMENS;
                }
            }
            if lumens > 0.0 {
                let colour = description
                    .emitters
                    .iter()
                    .find_map(|emitter| {
                        let light = emitter.light?;
                        let first = emitter.color_over_life.first()?;
                        Some(Vec3::new(first[1], first[2], first[3]) * Vec3::from(light.color_scale))
                    })
                    .unwrap_or(Vec3::new(1.0, 0.5, 0.2));
                let colour = colour / colour.max_element().max(1e-3);
                parent.spawn((
                    PointLight {
                        color: Color::linear_rgb(colour.x, colour.y, colour.z),
                        intensity: lumens * authored.brightness,
                        range: 10.0,
                        radius: 0.15,
                        shadow_maps_enabled: false,
                        ..default()
                    },
                    EmitterLight {
                        lumens: lumens * authored.brightness,
                        seed: (entity.index().index() as f32 * 1.618).fract() * 100.0,
                    },
                    Transform::from_xyz(0.0, 0.3, 0.0),
                    Name::new("Effect light"),
                ));
            }
        });
    }
}

/// Every emitter's colours follow the view's exposure, every frame, through its `glow`; an
/// effect that is out makes no new particles.
#[allow(clippy::type_complexity)]
fn expose(
    cameras: Query<&bevy::camera::Exposure, With<Camera3d>>,
    effects: Query<&AuthoredEffect>,
    mut emitters: Query<(
        &ChildOf,
        &mut ExposedEmitter,
        &mut EffectProperties,
        Option<&mut EffectSpawner>,
    )>,
) {
    let ev100 = view_ev100(&cameras);
    for (parent, mut exposed, mut properties, spawner) in &mut emitters {
        let glow = colour_scale(exposed.scale, ev100);
        // A hundredth of a stop is not worth sending to the GPU.
        if (glow / exposed.glow.max(1e-12) - 1.0).abs() > 0.007 {
            exposed.glow = glow;
            properties.set(GLOW, glow.into());
        }
        let burning = effects.get(parent.parent()).is_ok_and(|effect| effect.lit >= 0.5);
        if let Some(mut spawner) = spawner
            && spawner.active != burning
        {
            spawner.active = burning;
        }
    }
}

/// Particle lights flicker as particles come and go, and fade with the effect's `lit`.
fn flicker(
    time: Res<Time>,
    effects: Query<&AuthoredEffect>,
    mut lights: Query<(&ChildOf, &EmitterLight, &mut PointLight)>,
) {
    let t = time.elapsed_secs();
    for (parent, light, mut point) in &mut lights {
        let lit = effects.get(parent.parent()).map_or(1.0, |effect| effect.lit.clamp(0.0, 1.0));
        let s = light.seed;
        let wave = 0.12 * (t * 8.3 + s).sin() + 0.08 * (t * 13.7 + s * 2.1).sin() + 0.05 * (t * 23.9 + s * 3.3).sin();
        point.intensity = light.lumens * lit * (0.9 + wave);
    }
}

/// A gradient of the emitter's colour and opacity over life, merged on their keys.
fn colour_gradient(emitter: &Emitter, scale: f32) -> bevy_hanabi::Gradient<Vec4> {
    let colour_at = |t: f32| -> Vec3 {
        sample(&emitter.color_over_life.iter().map(|k| (k[0], Vec3::new(k[1], k[2], k[3]))).collect::<Vec<_>>(), t)
            .unwrap_or(Vec3::ONE)
    };
    let alpha_at = |t: f32| -> f32 {
        sample(&emitter.alpha_over_life.iter().map(|k| (k[0], k[1])).collect::<Vec<_>>(), t).unwrap_or(1.0)
    };
    let mut times: Vec<f32> = emitter
        .color_over_life
        .iter()
        .map(|k| k[0])
        .chain(emitter.alpha_over_life.iter().map(|k| k[0]))
        .chain([0.0, 1.0])
        .map(|t| t.clamp(0.0, 1.0))
        .collect();
    times.sort_by(f32::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let mut gradient = bevy_hanabi::Gradient::new();
    for t in times {
        // Opacity is clamped to 1, as the authoring tool clamps it after multiplying it up.
        gradient.add_key(t, (colour_at(t) * scale).extend(alpha_at(t).clamp(0.0, 1.0)));
    }
    gradient
}

/// Linear interpolation through keys `(t, value)`, held at the ends.
fn sample<T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>>(keys: &[(f32, T)], t: f32) -> Option<T> {
    let first = keys.first()?;
    if t <= first.0 {
        return Some(first.1);
    }
    for pair in keys.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.0 {
            let share = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 1.0 };
            return Some(a.1 * (1.0 - share) + b.1 * share);
        }
    }
    keys.last().map(|last| last.1)
}

/// One emitter as a Hanabi effect.
fn build(emitter: &Emitter, name: &str) -> EffectAsset {
    let writer = ExprWriter::new();
    // What the colours are multiplied by: the view's exposure and the effect's brightness,
    // changed as the effect plays (`expose`).
    let glow = writer.add_property(GLOW, 1.0f32.into());
    let glow = writer.prop(glow);
    let base_colour = SetAttributeModifier::new(
        Attribute::HDR_COLOR,
        (writer.lit(Vec4::new(1.0, 1.0, 1.0, 0.0)) * glow + writer.lit(Vec4::W)).expr(),
    );

    // Where particles are born, and how fast they leave the centre.
    let (centre, init_position): (Vec3, Box<dyn Fn(&ExprWriter) -> SetAttributeModifier>) = match emitter.shape {
        Shape::Point => (Vec3::ZERO, Box::new(|w: &ExprWriter| {
            SetAttributeModifier::new(Attribute::POSITION, w.lit(Vec3::ZERO).expr())
        })),
        Shape::Sphere { centre, radius, surface } => {
            let centre = Vec3::from(centre);
            (centre, Box::new(move |w: &ExprWriter| {
                // A point in the ball (or on it): a random direction, at a random distance.
                let direction = (w.rand(VectorType::VEC3F) * w.lit(2.0) - w.lit(Vec3::ONE)).normalized();
                let distance = if surface {
                    w.lit(radius)
                } else {
                    // The largest of three uniform numbers is distributed as r^3: points
                    // that fill the ball evenly.
                    w.rand(ScalarType::Float)
                        .max(w.rand(ScalarType::Float))
                        .max(w.rand(ScalarType::Float))
                        * w.lit(radius)
                };
                SetAttributeModifier::new(Attribute::POSITION, (w.lit(centre) + direction * distance).expr())
            }))
        }
        Shape::Box { min, max } => {
            let (min, max) = (Vec3::from(min), Vec3::from(max));
            ((min + max) * 0.5, Box::new(move |w: &ExprWriter| {
                SetAttributeModifier::new(
                    Attribute::POSITION,
                    (w.lit(min) + w.rand(VectorType::VEC3F) * w.lit(max - min)).expr(),
                )
            }))
        }
    };
    let init_position = init_position(&writer);
    let position = writer.attr(Attribute::POSITION);
    let outward = (position.clone() - writer.lit(centre))
        * writer.lit(emitter.outward[0]).uniform(writer.lit(emitter.outward[1].max(emitter.outward[0])));
    let start = writer.lit(Vec3::from(emitter.velocity.min))
        + writer.rand(VectorType::VEC3F)
            * writer.lit(Vec3::from(emitter.velocity.max) - Vec3::from(emitter.velocity.min));
    let init_velocity = SetAttributeModifier::new(Attribute::VELOCITY, (start + outward).expr());
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.0).expr());
    let init_life = SetAttributeModifier::new(
        Attribute::LIFETIME,
        writer.lit(emitter.lifetime[0]).uniform(writer.lit(emitter.lifetime[1].max(emitter.lifetime[0]))).expr(),
    );
    let init_turn = SetAttributeModifier::new(
        Attribute::F32_0,
        if emitter.rotation == "random" {
            (writer.rand(ScalarType::Float) * writer.lit(std::f32::consts::TAU)).expr()
        } else {
            writer.lit(0.0).expr()
        },
    );
    // The particle's own size at birth, a share between least and most.
    let init_size_share = SetAttributeModifier::new(Attribute::F32_1, writer.rand(ScalarType::Float).expr());

    // Moving: the acceleration, and a swirl about the axis for an orbit.
    let mut acceleration = writer.lit(Vec3::from(emitter.acceleration));
    if let Some(orbit) = emitter.orbit {
        let p = writer.attr(Attribute::POSITION);
        let around = writer.lit(Vec3::Y).cross(p.clone() - writer.lit(centre));
        let pull = (writer.lit(centre) - p) * writer.lit(Vec3::new(1.0, 0.0, 1.0));
        let turn = std::f32::consts::TAU * orbit.turns_per_second;
        acceleration = acceleration + around * writer.lit(turn * turn) + pull * writer.lit(turn * turn * 0.5);
    }
    let accel = AccelModifier::new(acceleration.expr());

    // Size: between least and most, times the multiplier over life (applied after).
    // A sprite drawn along its path is as long as its height in the authoring tool (Unreal's
    // velocity-aligned sprites run their Y along the path); Hanabi runs its X along it.
    let along_path = emitter.orient == "velocity";
    let swap = |v: Vec2| if along_path { Vec2::new(v.y, v.x) } else { v };
    let min = swap(Vec2::from(emitter.size.min));
    let max = swap(Vec2::from(emitter.size.max));
    let share = writer.attr(Attribute::F32_1);
    let mut along = writer.lit(1.0);
    if let Some(stretch) = emitter.speed_stretch {
        along = (writer.attr(Attribute::VELOCITY).length() * writer.lit(stretch.per_metre_per_second))
            .max(writer.lit(1.0))
            .min(writer.lit(stretch.max.max(1.0)));
    }
    let base_size = (writer.lit(min.extend(1.0)) + share * writer.lit((max - min).extend(0.0)))
        * (writer.lit(1.0).vec3(along, writer.lit(1.0)));
    // A sprite stretched by its speed is sized as it moves; the others by their size over
    // life, a multiple of the authored size (Hanabi's size over life is a size, not a
    // multiplier).
    let stretched = emitter.speed_stretch.is_some();
    let size = SetAttributeModifier::new(Attribute::SIZE3, base_size.expr());
    let middle = (min + max) * 0.5;

    let frames = emitter.frames;
    let grid = UVec2::new(emitter.grid[0].max(1), emitter.grid[1].max(1));
    let frame = frames.map(|[first, last]| {
        let progress = writer.attr(Attribute::AGE) / writer.attr(Attribute::LIFETIME);
        SetAttributeModifier::new(
            Attribute::SPRITE_INDEX,
            (writer.lit(first) + progress.min(writer.lit(0.999)) * writer.lit(last - first + 1.0))
                .min(writer.lit(last))
                .cast(ScalarType::Int)
                .expr(),
        )
    });
    let floor = emitter.floor.map(|floor| KillAabbModifier {
        center: writer.lit(Vec3::new(0.0, floor + 50.0, 0.0)).expr(),
        half_size: writer.lit(Vec3::splat(50.0)).expr(),
        kill_inside: false,
    });
    let turn = writer.attr(Attribute::F32_0).expr();

    let mut sizes = bevy_hanabi::Gradient::new();
    let mut size_keys: Vec<[f32; 3]> = emitter.size_over_life.clone();
    if size_keys.is_empty() {
        size_keys.push([0.0, 1.0, 1.0]);
    }
    for key in &size_keys {
        sizes.add_key(
            key[0].clamp(0.0, 1.0),
            {
                let multiplier = swap(Vec2::new(key[1], key[2]));
                Vec3::new(multiplier.x * middle.x, multiplier.y * middle.y, 1.0)
            },
        );
    }

    let mut module = writer.finish();
    // A slot named for the emitter: effects whose slots are alike can be drawn with one
    // another's texture (seen with a flipbook drawn on the smoke's sprites).
    module.add_texture_slot(format!("texture_{}", slot_name(name)), SlotDimension::D2);
    let capacity = (emitter.rate * emitter.lifetime[1].max(0.05) * 2.0).ceil() as u32 + 16;
    let mut effect = EffectAsset::new(capacity, SpawnerSettings::rate(emitter.rate.into()), module)
        .with_name(name)
        .with_alpha_mode(if emitter.blend == "add" {
            bevy_hanabi::AlphaMode::Add
        } else {
            bevy_hanabi::AlphaMode::Blend
        })
        // In the effect's own space: an orbit, a floor and a spawn shape are about the effect's
        // origin. Authored effects stand still, so where the authoring tool simulates in the world
        // this is the same.
        .with_simulation_space(SimulationSpace::Local)
        .init(init_position)
        .init(init_velocity)
        .init(init_age)
        .init(init_life)
        .init(init_turn)
        .init(init_size_share)
        .update(accel)
        .update(base_colour);
    if stretched {
        effect = effect.update(size);
    }
    if let Some(frame) = frame {
        effect = effect.update(frame);
    }
    if let Some(floor) = floor {
        effect = effect.update(floor);
    }
    effect = effect.render(ParticleTextureModifier {
        texture_slot: 0,
        sample_mapping: if emitter.opacity_from == "alpha" {
            ImageSampleMapping::Modulate
        } else {
            ImageSampleMapping::ModulateOpacityFromR
        },
    });
    if frames.is_some() {
        effect = effect.render(FlipbookModifier { sprite_grid_size: grid });
    }
    effect = effect.render(ColorOverLifetimeModifier {
        gradient: colour_gradient(emitter, 1.0),
        blend: ColorBlendMode::Modulate,
        mask: ColorBlendMask::RGBA,
    });
    if !stretched {
        effect = effect.render(SizeOverLifetimeModifier {
            gradient: sizes,
            screen_space_size: false,
        });
    }
    effect
        .render(OrientModifier {
            mode: if emitter.orient == "velocity" {
                OrientMode::AlongVelocity
            } else {
                OrientMode::FaceCameraPosition
            },
            rotation: if emitter.orient == "velocity" { None } else { Some(turn) },
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRE: &str = r#"{
        "format": 1, "name": "P_Fire",
        "emitters": [{
            "name": "Flames", "texture": "T_Fire_SubUV.png", "opacity_from": "red", "lit": false,
            "blend": "alpha", "orient": "camera", "grid": [6, 6], "frames": [0, 35],
            "rate": 5, "lifetime": [0.7, 1.0],
            "shape": {"kind": "sphere", "centre": [0, 0, 0], "radius": 0.15, "surface": false},
            "outward": [0.5, 0.5], "velocity": {"min": [0, 0.17, 0], "max": [0, 0.3, 0]},
            "acceleration": [0.12, 0.6, 0], "size": {"min": [0.25, 0.25], "max": [0.3, 0.3]},
            "size_over_life": [[0, 0.5, 0.5], [1, 1, 1]],
            "color_over_life": [[0, 20, 5, 1], [1, 7, 0.1, 0]], "alpha_over_life": [[0, 0], [0.2, 4], [1, 0]],
            "rotation": "random", "orbit": null, "speed_stretch": null, "floor": null,
            "light": {"brightness": 10, "color_scale": [1, 1, 0.5], "radius_scale": 1000},
            "unsupported": []
        }, {
            "name": "Distortion", "texture": null, "rate": 4, "lifetime": [1, 1.5],
            "shape": {"kind": "point"}, "velocity": {"min": [0, 0, 0], "max": [0, 0, 0]},
            "size": {"min": [0.3, 0.3], "max": [0.3, 0.3]},
            "unsupported": ["distortion (refraction of what is behind)"]
        }]
    }"#;

    #[test]
    fn an_effect_file_reads_and_its_emitters_build() {
        let effect: EffectDescription = serde_json::from_str(FIRE).unwrap();
        assert_eq!(effect.emitters.len(), 2);
        assert!(effect.emitters[0].drawn());
        assert!(!effect.emitters[1].drawn());
        let gradient = colour_gradient(&effect.emitters[0], 1.0);
        // Merged on the colour's and the opacity's keys: 0, 0.2, 1.
        assert_eq!(gradient.keys().len(), 3);
        let at_peak = gradient.keys()[1].value;
        assert!((at_peak.w - 1.0).abs() < 1e-4);
        assert!((at_peak.x - (20.0 * 0.8 + 7.0 * 0.2)).abs() < 1e-3);
        let _ = build(&effect.emitters[0], "fire flames");
        let _ = build(&effect.emitters[1], "fire distortion");
    }

    #[test]
    fn keys_interpolate_and_hold_at_the_ends() {
        let keys = [(0.0, 0.0f32), (0.5, 1.0), (1.0, 0.0)];
        assert_eq!(sample(&keys, -1.0), Some(0.0));
        assert_eq!(sample(&keys, 0.25), Some(0.5));
        assert_eq!(sample(&keys, 2.0), Some(0.0));
        assert_eq!(sample::<f32>(&[], 0.5), None);
    }
}

/// A texture slot's name from an emitter's: letters and digits only.
fn slot_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect()
}
