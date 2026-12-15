//! Fire for Bevy, as GPU particles (bevy_hanabi).
//!
//! Put [`Fire`] on an entity with a `Transform` and it burns there: its base
//! at the entity's origin, its flames rising along +Y.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_render_fire::{Fire, FireKind, FirePlugin};
//!
//! fn light_it(mut commands: Commands) {
//!     commands.spawn((Fire::new(FireKind::Campfire), Transform::from_xyz(4.0, 0.0, -2.0)));
//! }
//!
//! App::new().add_plugins((DefaultPlugins, FirePlugin)).add_systems(Startup, light_it).run();
//! ```
//!
//! A fire is made of parts, each a particle effect of its own (or a light),
//! each a child of the fire's entity:
//!
//! - **Flames.** A few quads that turn to face the view, each drawn by a
//!   flame shader ([`flame`]): a body that swells over the fuel and closes
//!   to a point, its edge eaten by rising noise and its upper half torn into
//!   licks, swaying more at the top than at the root; white-yellow in the
//!   core through orange to a deep red at the edge, as a body glows as it
//!   cools. Its light is in nits through the view's exposure, as an emissive
//!   surface's is, so a fire is as bright against a day as against a night
//!   as it is in the world.
//! - **Sparks.** Specks thrown up by the heat, stretched along their path,
//!   carried by the turbulence, cooling from yellow to red as they rise.
//! - **Smoke.** Soft dark puffs, blended over what is behind, that rise,
//!   grow and thin out, and lean with the wind.
//! - **Light.** A warm point light that flickers with the flames (three
//!   waves of their own per fire, so two fires do not flicker together) and
//!   moves a little, so its shadows move as a fire's do.
//!
//! The kinds ([`FireKind`]) go from a candle to a bonfire; [`Fire::scale`]
//! makes any of them larger or smaller, and [`Fire::wind`] leans it.
//!
//! What it does not do: no heat haze (a screen-space distortion), no fire
//! spreading, and particles are not lit by the scene (flames give light;
//! smoke is a flat colour). Particles have no motion vectors, so a temporal
//! upscaler smears them: a case a benchmark can show.

use bevy::{platform::collections::HashMap, prelude::*};
use bevy_hanabi::prelude::*;

pub mod flame;
pub mod sim;
pub mod textures;

/// Adds [`Fire`], and bevy_hanabi if it is not there.
pub struct FirePlugin;

impl Plugin for FirePlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<HanabiPlugin>() {
            app.add_plugins(HanabiPlugin);
        }
        app.add_plugins(flame::FlamePlugin)
            .init_resource::<FireEffects>()
            .add_systems(Startup, make_textures)
            .add_systems(Update, (kindle, flicker).chain());
    }
}

/// How big a fire is, and how it burns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FireKind {
    /// A candle's flame: a few centimetres, no smoke to speak of.
    Candle,
    /// A torch on a wall: a tall narrow flame, a little smoke.
    Torch,
    /// A fire in an iron basket or a hearth: broad, steady.
    Brazier,
    /// Logs on a beach: flames to the knee, sparks, smoke.
    #[default]
    Campfire,
    /// A pile burning: flames taller than a person, a column of smoke.
    Bonfire,
}

impl FireKind {
    /// Every kind, smallest first.
    pub const ALL: [Self; 5] = [
        Self::Candle,
        Self::Torch,
        Self::Brazier,
        Self::Campfire,
        Self::Bonfire,
    ];

    /// Its name, as a pack's manifest says it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Candle => "candle",
            Self::Torch => "torch",
            Self::Brazier => "brazier",
            Self::Campfire => "campfire",
            Self::Bonfire => "bonfire",
        }
    }

    /// The kind of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// What this kind is at scale 1.
    pub fn preset(self) -> Preset {
        match self {
            Self::Candle => Preset {
                radius: 0.004,
                height: 0.05,
                layers: 1,
                nits: 9000.0,
                flame_size: 0.022,
                sparks: 0.0,
                smoke: 0.0,
                lumens: 12.0,
                range: 3.0,
                shadows: false,
            },
            Self::Torch => Preset {
                radius: 0.05,
                height: 0.45,
                layers: 2,
                nits: 9000.0,
                flame_size: 0.17,
                sparks: 5.0,
                smoke: 7.0,
                lumens: 700.0,
                range: 10.0,
                shadows: false,
            },
            Self::Brazier => Preset {
                radius: 0.24,
                height: 0.6,
                layers: 3,
                nits: 9000.0,
                flame_size: 0.26,
                sparks: 12.0,
                smoke: 9.0,
                lumens: 1600.0,
                range: 12.0,
                shadows: true,
            },
            Self::Campfire => Preset {
                radius: 0.32,
                height: 0.85,
                layers: 4,
                nits: 9000.0,
                flame_size: 0.34,
                sparks: 22.0,
                smoke: 12.0,
                lumens: 2600.0,
                range: 15.0,
                shadows: true,
            },
            Self::Bonfire => Preset {
                radius: 1.0,
                height: 2.6,
                layers: 6,
                nits: 9000.0,
                flame_size: 0.95,
                sparks: 70.0,
                smoke: 26.0,
                lumens: 9000.0,
                range: 30.0,
                shadows: true,
            },
        }
    }
}

/// A fire's sizes and rates at scale 1. Distances in metres, rates in
/// particles a second, light in lumens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// The radius of what burns: where the flames start.
    pub radius: f32,
    /// How high the flames reach.
    pub height: f32,
    /// How many flame quads lie over each other.
    pub layers: u32,
    /// How bright the flames are at their hottest, in nits.
    pub nits: f32,
    /// The flames' width at their widest.
    pub flame_size: f32,
    pub sparks: f32,
    pub smoke: f32,
    pub lumens: f32,
    /// How far its light reaches.
    pub range: f32,
    /// Whether its light casts shadows.
    pub shadows: bool,
}

/// A fire, burning at the entity's origin, its flames along +Y.
#[derive(Component, Clone, Debug, PartialEq)]
#[require(Transform, Visibility)]
pub struct Fire {
    pub kind: FireKind,
    /// How much larger than the kind's own size: its flames, its sparks,
    /// its smoke and its light's reach. 1 is the kind as it is.
    pub scale: f32,
    /// How much brighter its flames are than the kind's own, for a fire seen
    /// in a scene exposed for daylight (they are added light, drawn as they
    /// are by the exposure).
    pub brightness: f32,
    /// Whether it gives light (a point light that flickers).
    pub light: bool,
    /// Whether it smokes.
    pub smoke: bool,
    /// Whether what burns is drawn: charred logs on a bed of coals, in a
    /// ring of stones (a campfire's and a bonfire's; the others have none).
    pub fuel: bool,
    /// The wind it leans with, metres a second in the world.
    pub wind: Vec3,
}

impl Fire {
    /// A fire of `kind` at its own size, with light and smoke.
    pub fn new(kind: FireKind) -> Self {
        Self {
            kind,
            scale: 1.0,
            brightness: 1.0,
            light: true,
            smoke: true,
            fuel: false,
            wind: Vec3::ZERO,
        }
    }

    /// What tells its effects from another fire's.
    fn key(&self) -> EffectKey {
        EffectKey {
            kind: self.kind,
            scale: self.scale.max(0.01).to_bits(),
            brightness: self.brightness.max(0.0).to_bits(),
            wind: self.wind.to_array().map(f32::to_bits),
        }
    }
}

/// A part of a fire, on the child entity that is it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirePart {
    Flames,
    Sparks,
    Smoke,
    Light,
    /// What burns: logs, coals and stones.
    Fuel,
}

/// A fire's light and how it flickers.
#[derive(Component, Clone, Copy, Debug)]
struct Flicker {
    lumens: f32,
    seed: f32,
    rest: Vec3,
    sway: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct EffectKey {
    kind: FireKind,
    scale: u32,
    brightness: u32,
    wind: [u32; 3],
}

/// The textures, and the effects made so far: one set for each kind, scale,
/// brightness and wind, shared by every fire that has them.
#[derive(Resource, Default)]
struct FireEffects {
    puff: Handle<Image>,
    spark: Handle<Image>,
    made: HashMap<EffectKey, [Handle<EffectAsset>; 2]>,
    flame_quad: Handle<Mesh>,
    flame_materials: HashMap<(EffectKey, u32), Handle<flame::FlameMaterial>>,
    log: Handle<Mesh>,
    stone: Handle<Mesh>,
    bed: Handle<Mesh>,
    charred: Handle<StandardMaterial>,
    stone_material: Handle<StandardMaterial>,
    coal_material: Handle<StandardMaterial>,
}

fn make_textures(
    mut effects: ResMut<FireEffects>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    effects.flame_quad = meshes.add(flame::flame_quad());
    effects.puff = images.add(textures::puff());
    effects.spark = images.add(textures::spark());
    // A log a metre long and 12 cm thick, a stone, and the bed of coals, all
    // scaled to the fire.
    effects.log = meshes.add(Cylinder::new(0.06, 1.0).mesh().resolution(10));
    effects.stone = meshes.add(Sphere::new(0.5).mesh().ico(1).unwrap());
    effects.bed = meshes.add(Circle::new(1.0).mesh().resolution(24));
    // Wood: bark at the end out of the fire, cracked charcoal at the end in
    // it, and only the cracks in the char glowing (in nits, through the
    // view's exposure): a log, not a poker.
    effects.charred = materials.add(StandardMaterial {
        base_color_texture: Some(images.add(textures::log_colour())),
        perceptual_roughness: 1.0,
        reflectance: 0.12,
        emissive: LinearRgba::rgb(1.0, 1.0, 1.0) * 260.0,
        emissive_texture: Some(images.add(textures::log_glow())),
        ..default()
    });
    effects.stone_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.32, 0.3, 0.28),
        perceptual_roughness: 0.9,
        ..default()
    });
    effects.coal_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.03, 0.02, 0.015),
        perceptual_roughness: 1.0,
        emissive: LinearRgba::rgb(1.0, 0.28, 0.04) * 2000.0,
        ..default()
    });
}

/// What burns under a campfire or a bonfire: logs leaning together over a
/// bed of coals, in a ring of stones.
fn fuel(parent: &mut ChildSpawnerCommands, store: &FireEffects, radius: f32, kind: FireKind) {
    let logs = if kind == FireKind::Bonfire { 9 } else { 5 };
    let length = radius * 1.6;
    for index in 0..logs {
        let turn = index as f32 / logs as f32 * std::f32::consts::TAU + 0.4;
        // Leaning in toward the middle, their feet on the ring.
        let lean = if kind == FireKind::Bonfire { 0.55 } else { 0.8 };
        let foot = Vec3::new(turn.cos(), 0.0, turn.sin()) * radius * 0.95;
        // Its foot out on the ring, its top leaning in over the middle.
        let rotation = Quat::from_rotation_y(-turn) * Quat::from_rotation_z(lean);
        let middle = foot + rotation * Vec3::Y * length * 0.5;
        parent.spawn((
            FirePart::Fuel,
            Mesh3d(store.log.clone()),
            MeshMaterial3d(store.charred.clone()),
            Transform::from_translation(middle)
                .with_rotation(rotation)
                // About 12 cm thick for a campfire's logs.
                .with_scale(Vec3::new(radius * 3.2, length, radius * 3.2)),
            Name::new("Log"),
        ));
    }
    parent.spawn((
        FirePart::Fuel,
        Mesh3d(store.bed.clone()),
        MeshMaterial3d(store.coal_material.clone()),
        Transform::from_xyz(0.0, 0.01, 0.0)
            .with_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::splat(radius * 0.95)),
        Name::new("Coal bed"),
    ));
    let stones = if kind == FireKind::Bonfire { 18 } else { 11 };
    for index in 0..stones {
        let turn = index as f32 / stones as f32 * std::f32::consts::TAU;
        let wobble = ((index * 7919) % 13) as f32 / 13.0;
        let size = radius * (0.32 + 0.14 * wobble);
        parent.spawn((
            FirePart::Fuel,
            Mesh3d(store.stone.clone()),
            MeshMaterial3d(store.stone_material.clone()),
            Transform::from_translation(
                Vec3::new(turn.cos(), 0.0, turn.sin()) * radius * (1.25 + 0.08 * wobble)
                    + Vec3::Y * size * 0.15,
            )
            .with_rotation(Quat::from_rotation_y(wobble * 6.0))
            .with_scale(Vec3::new(size * 1.3, size * 0.7, size)),
            Name::new("Stone"),
        ));
    }
}

/// Gives every new or changed fire its parts.
#[allow(clippy::type_complexity)]
fn kindle(
    mut commands: Commands,
    fires: Query<(Entity, &Fire, Option<&Children>), Changed<Fire>>,
    parts: Query<(), With<FirePart>>,
    mut store: ResMut<FireEffects>,
    mut assets: ResMut<Assets<EffectAsset>>,
    mut flame_materials: ResMut<Assets<flame::FlameMaterial>>,
    book: Res<flame::FlameBook>,
) {
    for (entity, fire, children) in &fires {
        // A changed fire is made again.
        for child in children.into_iter().flatten() {
            if parts.contains(*child) {
                commands.entity(*child).despawn();
            }
        }
        let preset = fire.kind.preset();
        let scale = fire.scale.max(0.01);
        let [sparks, smoke] = store
            .made
            .entry(fire.key())
            .or_insert_with(|| {
                [
                    assets.add(sparks_effect(fire, &preset, scale)),
                    assets.add(smoke_effect(fire, &preset, scale)),
                ]
            })
            .clone();
        // The flame cards: a large slow one in the middle and smaller quicker
        // ones about it, each starting on a frame of its own and some
        // mirrored, so the body has depth from any side and no two fires
        // burn alike. The simulation's flames fill about the lower half of
        // its frames, so a card is twice the flames' height, half as wide.
        let mut layers = Vec::new();
        for layer in 0..preset.layers {
            let core = layer == 0;
            let material = store
                .flame_materials
                .entry((fire.key(), layer))
                .or_insert_with(|| {
                    let own = ((layer as f32 + 1.0) * 0.618_034).fract();
                    // About 20 frames a second for a campfire; small flames
                    // move faster than large ones (puffing goes as 1/sqrt of
                    // the size).
                    let fps = (14.0 / (preset.height * scale).max(0.02).sqrt()).clamp(10.0, 40.0)
                        * if core { 0.8 } else { 1.25 };
                    flame_materials.add(flame::FlameMaterial::new(
                        &book,
                        preset.nits * fire.brightness.max(0.0) * if core { 1.0 } else { 0.75 },
                        own,
                        fps,
                        layer % 2 == 1,
                        own * 10.0,
                    ))
                })
                .clone();
            let (place, size) = if core {
                (Vec3::ZERO, 1.0)
            } else {
                let turn = layer as f32 * 2.399;
                let out = preset.radius * scale * 0.5;
                (
                    Vec3::new(turn.cos() * out, 0.0, turn.sin() * out),
                    0.55 + 0.12 * (layer % 3) as f32,
                )
            };
            layers.push((material, place, Vec2::splat(size)));
        }
        let flame_height = preset.height * scale * 1.9;
        let flame_width = flame_height * 0.5;
        let quad = store.flame_quad.clone();
        let textured = |image: &Handle<Image>| EffectMaterial {
            images: vec![image.clone()],
        };
        commands.entity(entity).with_children(|parent| {
            if fire.fuel && matches!(fire.kind, FireKind::Campfire | FireKind::Bonfire) {
                fuel(parent, &store, preset.radius * scale, fire.kind);
            }
            for (material, place, size) in &layers {
                parent.spawn((
                    FirePart::Flames,
                    Mesh3d(quad.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_translation(*place).with_scale(Vec3::new(
                        flame_width * size.x,
                        flame_height * size.y,
                        1.0,
                    )),
                    bevy::light::NotShadowCaster,
                    // The quad turns to the view in its shader: no culling by
                    // its unturned bounds.
                    bevy::camera::visibility::NoFrustumCulling,
                    Name::new("Flame"),
                ));
            }
            if preset.sparks > 0.0 {
                parent.spawn((
                    FirePart::Sparks,
                    ParticleEffect::new(sparks),
                    textured(&store.spark),
                    Transform::default(),
                    Name::new("Sparks"),
                ));
            }
            if fire.smoke && preset.smoke > 0.0 {
                parent.spawn((
                    FirePart::Smoke,
                    ParticleEffect::new(smoke),
                    textured(&store.puff),
                    Transform::from_xyz(0.0, preset.height * scale * 0.7, 0.0),
                    Name::new("Smoke"),
                ));
            }
            if fire.light {
                // Within the flames, above the fuel: a light inside the logs
                // would light them from a few centimetres, white.
                let rest = Vec3::new(0.0, preset.height * scale * 0.65, 0.0);
                parent.spawn((
                    FirePart::Light,
                    PointLight {
                        // About 1500 K: the colour of a wood fire's light.
                        color: Color::srgb(1.0, 0.52, 0.2),
                        intensity: preset.lumens * scale * scale,
                        range: preset.range * scale,
                        radius: preset.radius * scale * 0.8,
                        shadow_maps_enabled: preset.shadows,
                        ..default()
                    },
                    Flicker {
                        lumens: preset.lumens * scale * scale,
                        seed: (entity.index().index() as f32 * 1.618).fract() * 100.0,
                        rest,
                        sway: preset.height * scale * 0.04,
                    },
                    Transform::from_translation(rest),
                    Name::new("Fire light"),
                ));
            }
        });
    }
}

/// The lights flicker with their flames and sway a little.
fn flicker(time: Res<Time>, mut lights: Query<(&Flicker, &mut PointLight, &mut Transform)>) {
    let t = time.elapsed_secs();
    for (flicker, mut light, mut transform) in &mut lights {
        let s = flicker.seed;
        let wave = 0.1 * (t * 9.7 + s).sin()
            + 0.07 * (t * 17.3 + s * 2.1).sin()
            + 0.05 * (t * 31.1 + s * 3.7).sin()
            + 0.04 * (t * 4.3 + s * 0.7).sin();
        light.intensity = flicker.lumens * (0.86 + wave);
        transform.translation = flicker.rest
            + Vec3::new(
                (t * 7.1 + s).sin() * flicker.sway,
                (t * 11.3 + s * 1.3).sin() * flicker.sway * 0.5,
                (t * 8.3 + s * 2.3).cos() * flicker.sway,
            );
    }
}

/// The air pushing a particle about: a swirl that changes with height and
/// time, `strength` metres a second squared, plus the heat's lift and the
/// wind's push.
fn air(writer: &ExprWriter, lift: f32, strength: f32, wind: Vec3, wind_share: f32) -> WriterExpr {
    let position = writer.attr(Attribute::POSITION);
    let time = writer.time();
    let across = (position.clone().y() * writer.lit(6.1)
        + time.clone() * writer.lit(7.3)
        + position.clone().x() * writer.lit(2.9))
    .sin();
    let along = (position.clone().y() * writer.lit(5.3)
        + time * writer.lit(6.7)
        + position.z() * writer.lit(3.1))
    .cos();
    let swirl = across.vec3(writer.lit(0.0), along) * writer.lit(strength);
    swirl + writer.lit(Vec3::Y * lift + wind * wind_share)
}

fn sparks_effect(fire: &Fire, preset: &Preset, scale: f32) -> EffectAsset {
    let writer = ExprWriter::new();
    let radius = preset.radius * scale;
    let height = preset.height * scale;
    let init_position = SetPositionCircleModifier {
        center: writer.lit(Vec3::Y * height * 0.2).expr(),
        axis: writer.lit(Vec3::Y).expr(),
        radius: writer.lit(radius * 0.7).expr(),
        dimension: ShapeDimension::Volume,
    };
    let lateral = (writer.rand(VectorType::VEC3F) - writer.lit(Vec3::splat(0.5)))
        * writer.lit(Vec3::new(1.6, 0.0, 1.6) * scale.sqrt());
    let up = writer.lit(Vec3::Y)
        * writer
            .lit(1.2 * scale.sqrt())
            .uniform(writer.lit(3.2 * scale.sqrt()));
    let init_velocity = SetAttributeModifier::new(Attribute::VELOCITY, (lateral + up).expr());
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.0).expr());
    let init_life = SetAttributeModifier::new(
        Attribute::LIFETIME,
        writer.lit(1.0).uniform(writer.lit(2.6)).expr(),
    );
    let accel = AccelModifier::new(air(&writer, 0.6, 4.5 * scale.sqrt(), fire.wind, 0.8).expr());
    let drag = LinearDragModifier::new(writer.lit(0.7).expr());
    let b = fire.brightness.max(0.0);
    let mut colour = bevy_hanabi::Gradient::new();
    colour.add_key(0.0, Vec4::new(9.0, 6.0, 2.5, 1.0) * b);
    colour.add_key(0.3, Vec4::new(7.0, 2.6, 0.5, 1.0) * b);
    colour.add_key(0.8, Vec4::new(2.5, 0.4, 0.04, 1.0) * b);
    colour.add_key(1.0, Vec4::new(0.0, 0.0, 0.0, 1.0));
    // Long along the path, thin across it.
    let mut sizes = bevy_hanabi::Gradient::new();
    sizes.add_key(0.0, Vec3::new(0.012, 0.05, 1.0) * scale.sqrt());
    sizes.add_key(1.0, Vec3::new(0.005, 0.02, 1.0) * scale.sqrt());
    let mut module = writer.finish();
    module.add_texture_slot("spark", SlotDimension::D2);
    let rate = preset.sparks * scale.sqrt();
    EffectAsset::new((rate * 3.0).ceil() as u32 + 8, SpawnerSettings::rate(rate.into()), module)
        .with_name(format!("{} sparks", fire.kind.name()))
        .with_alpha_mode(bevy_hanabi::AlphaMode::Add)
        .with_simulation_space(SimulationSpace::Global)
        .init(init_position)
        .init(init_velocity)
        .init(init_age)
        .init(init_life)
        .update(accel)
        .update(drag)
        .render(ParticleTextureModifier {
            texture_slot: 0,
            sample_mapping: ImageSampleMapping::Modulate,
        })
        .render(ColorOverLifetimeModifier::new(colour))
        .render(SizeOverLifetimeModifier {
            gradient: sizes,
            screen_space_size: false,
        })
        .render(OrientModifier {
            mode: OrientMode::AlongVelocity,
            rotation: None,
        })
}

fn smoke_effect(fire: &Fire, preset: &Preset, scale: f32) -> EffectAsset {
    let writer = ExprWriter::new();
    let radius = preset.radius * scale;
    let init_position = SetPositionCircleModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        axis: writer.lit(Vec3::Y).expr(),
        radius: writer.lit(radius * 0.6).expr(),
        dimension: ShapeDimension::Volume,
    };
    let init_velocity = SetAttributeModifier::new(
        Attribute::VELOCITY,
        (writer.lit(Vec3::Y) * writer.lit(0.5 * scale.sqrt()).uniform(writer.lit(1.0 * scale.sqrt())))
            .expr(),
    );
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.0).expr());
    let init_life = SetAttributeModifier::new(
        Attribute::LIFETIME,
        writer.lit(4.0).uniform(writer.lit(7.0)).expr(),
    );
    let init_turn = SetAttributeModifier::new(
        Attribute::F32_0,
        (writer.rand(ScalarType::Float) * writer.lit(std::f32::consts::TAU)).expr(),
    );
    let accel = AccelModifier::new(air(&writer, 0.15, 0.35 * scale.sqrt(), fire.wind, 0.35).expr());
    let drag = LinearDragModifier::new(writer.lit(0.4).expr());
    let turn = writer.attr(Attribute::F32_0).expr();
    let mut colour = bevy_hanabi::Gradient::new();
    colour.add_key(0.0, Vec4::new(0.012, 0.011, 0.01, 0.0));
    colour.add_key(0.15, Vec4::new(0.015, 0.014, 0.013, 0.16));
    colour.add_key(0.6, Vec4::new(0.02, 0.02, 0.02, 0.07));
    colour.add_key(1.0, Vec4::new(0.025, 0.025, 0.025, 0.0));
    let start = (radius * 1.0).max(0.04);
    let mut sizes = bevy_hanabi::Gradient::new();
    sizes.add_key(0.0, Vec3::splat(start));
    sizes.add_key(1.0, Vec3::splat(start * 3.5 + 0.5 * scale));
    let mut module = writer.finish();
    module.add_texture_slot("puff", SlotDimension::D2);
    let rate = preset.smoke * scale.sqrt();
    EffectAsset::new((rate * 8.0).ceil() as u32 + 8, SpawnerSettings::rate(rate.into()), module)
        .with_name(format!("{} smoke", fire.kind.name()))
        .with_alpha_mode(bevy_hanabi::AlphaMode::Blend)
        .with_simulation_space(SimulationSpace::Global)
        .init(init_position)
        .init(init_velocity)
        .init(init_age)
        .init(init_life)
        .init(init_turn)
        .update(accel)
        .update(drag)
        .render(ParticleTextureModifier {
            texture_slot: 0,
            sample_mapping: ImageSampleMapping::Modulate,
        })
        .render(ColorOverLifetimeModifier::new(colour))
        .render(SizeOverLifetimeModifier {
            gradient: sizes,
            screen_space_size: false,
        })
        .render(OrientModifier {
            mode: OrientMode::FaceCameraPosition,
            rotation: Some(turn),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_name_and_grows_from_candle_to_bonfire() {
        for kind in FireKind::ALL {
            assert_eq!(FireKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(FireKind::from_name("lava"), None);
        let heights: Vec<f32> = FireKind::ALL.iter().map(|kind| kind.preset().height).collect();
        assert!(heights.windows(2).all(|pair| pair[0] <= pair[1]), "{heights:?}");
        let lumens: Vec<f32> = FireKind::ALL.iter().map(|kind| kind.preset().lumens).collect();
        assert!(lumens.windows(2).all(|pair| pair[0] <= pair[1]), "{lumens:?}");
    }

    #[test]
    fn fires_that_differ_have_effects_of_their_own() {
        let campfire = Fire::new(FireKind::Campfire);
        let larger = Fire {
            scale: 2.0,
            ..campfire.clone()
        };
        let no_smoke = Fire {
            smoke: false,
            ..campfire.clone()
        };
        assert_ne!(campfire.key(), larger.key());
        // Smoke and light are parts left out, not other effects.
        assert_eq!(campfire.key(), no_smoke.key());
    }
}
