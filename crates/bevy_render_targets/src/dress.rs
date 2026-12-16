//! What a scene pack's manifest says of a scene beyond its files, made into the scene: lamps,
//! decals, what its materials have that a scene file cannot say, and its cameras' effects.
//!
//! A pack ([`bevy_render_packs`]) is data. This is the half that knows Bevy's renderer, and it is
//! here and not in an application so that any game that takes a pack gets the same scene from
//! it:
//!
//! ```no_run
//! # use bevy::prelude::*;
//! # use bevy_render_targets::dress;
//! # fn show(mut commands: Commands, assets: Res<AssetServer>, pack: bevy_render_packs::Pack,
//! #     mut decals: ResMut<Assets<dress::DecalMaterial>>, mut extras: ResMut<dress::MaterialExtras>,
//! #     camera: Entity) {
//! let manifest = &pack.manifest;
//! for light in &manifest.lights {
//!     dress::spawn_light(&mut commands, light);
//! }
//! for decal in &manifest.decals {
//!     dress::spawn_decal(&mut commands, &mut decals, decal, assets.load(pack.asset(&decal.image)));
//! }
//! extras.set(&manifest.materials, &assets, |file| pack.asset(file));
//! if let Some(effects) = &manifest.effects {
//!     commands.entity(camera).insert(dress::camera_effects(effects));
//! }
//! # }
//! ```
//!
//! Everything spawned carries [`Dressed`] with its layer's id, for the application to show,
//! hide and take away with the rest of the scene.

use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::gltf::GltfMaterialName;
use bevy::image::ImageLoaderSettings;
use bevy::light::FogVolume;
use bevy::light::RectLight;
use bevy::pbr::decal::{ForwardDecal, ForwardDecalMaterial, ForwardDecalMaterialExt};
use bevy::prelude::*;
use bevy_render_packs::{Blend, Decal, Effects, Fog, Light, LightKind, Manifest, MaterialExtra};

use crate::{Air, CameraEffects, Focus, Grade, Haze, RenderFeatures, Shutter};

/// The material of a decal.
pub type DecalMaterial = ForwardDecalMaterial<StandardMaterial>;

/// On everything this module spawns: it is a pack's, and of the layer with this id if it has
/// one.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct Dressed(pub Option<String>);

/// How far in front of its surface a decal's square stands, in metres: Bevy lays the image on
/// the surface behind the square, and fades it out where that is farther off than this allows.
const DECAL_STAND_OFF: f32 = 0.03;

/// On a pack's light, effect or fire that is on only at night (`night = true`): the
/// application turns it on and off with its lamps, by the sun's height.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct NightOnly {
    /// A light's full output, in lumens; 0 for an effect or a fire.
    pub lumens: f32,
    /// When it comes on as the light fails, 0 to 1: lamps come on one by one, a fire at once
    /// (0).
    pub order: f32,
}

impl NightOnly {
    /// How far on it is when the lamps are `level` on (0 by day, 1 at night).
    pub fn on(&self, level: f32) -> f32 {
        let start = self.order * 0.8;
        let t = ((level - start) / 0.2).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

/// A stable 0 to 1 number for a place: the order lamps come on in.
fn order_of(position: Vec3) -> f32 {
    ((position.dot(Vec3::new(12.9898, 78.233, 37.719))).sin() * 43_758.547)
        .fract()
        .abs()
}

/// A lamp of a pack.
pub fn spawn_light(commands: &mut Commands, light: &Light) -> Entity {
    let color = Color::linear_rgb(light.color[0], light.color[1], light.color[2]);
    let position = Vec3::from(light.position);
    let aimed = |up_hint: Vec3| {
        let target = light.look_at.map_or(position - Vec3::Y, Vec3::from);
        // Straight down or up, "up" is any way that is not the way it looks.
        let up = if (target - position).normalize_or_zero().dot(up_hint).abs() > 0.99 {
            Vec3::Z
        } else {
            up_hint
        };
        Transform::from_translation(position).looking_at(target, up)
    };
    // Its shadow maps as its author asked; given within the GPU's share
    // (`gpu_memory::shadows`).
    let mut entity = commands.spawn((
        Dressed(light.layer.clone()),
        Name::new(light.name.clone()),
        crate::gpu_memory::ShadowWish(light.shadows),
    ));
    match light.kind {
        LightKind::Point => entity.insert((
            PointLight {
                color,
                intensity: light.lumens,
                range: light.range,
                shadow_maps_enabled: light.shadows,
                ..default()
            },
            Transform::from_translation(position),
        )),
        LightKind::Spot => entity.insert((
            SpotLight {
                color,
                intensity: light.lumens,
                range: light.range,
                outer_angle: light.cone_deg.to_radians(),
                inner_angle: light.cone_deg.to_radians() * 0.8,
                shadow_maps_enabled: light.shadows,
                ..default()
            },
            aimed(Vec3::Y),
        )),
        LightKind::Area => {
            let [width, height] = light.size.unwrap_or([1.0, 1.0]);
            entity.insert((
                RectLight {
                    color,
                    intensity: light.lumens,
                    range: light.range,
                    width,
                    height,
                },
                aimed(Vec3::Y),
            ))
        }
    };
    if light.night {
        entity.insert(NightOnly {
            lumens: light.lumens,
            order: order_of(position),
        });
    }
    entity.id()
}

/// A decal of a pack, with `image` as what it shows.
pub fn spawn_decal(
    commands: &mut Commands,
    materials: &mut Assets<DecalMaterial>,
    decal: &Decal,
    image: Handle<Image>,
) -> Entity {
    let material = materials.add(ForwardDecalMaterial {
        base: StandardMaterial {
            base_color_texture: Some(image),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.9,
            ..default()
        },
        extension: ForwardDecalMaterialExt {
            depth_fade_factor: DECAL_STAND_OFF * 8.0,
        },
    });
    commands
        .spawn((
            Dressed(decal.layer.clone()),
            Name::new(decal.name.clone()),
            ForwardDecal,
            MeshMaterial3d(material),
            decal_transform(decal),
        ))
        .id()
}

/// Where a decal's square is: Bevy's lies in its own ground, facing up, a metre across.
/// How a manifest's `textured` (of a `[[material]]` or of `[terrain]`) lays
/// textures, in bevy_textures' words: each part left out by a 0.
pub fn laying(laid: &bevy_render_packs::Textured) -> bevy_textures::Textured {
    bevy_textures::Textured {
        cells: (laid.cells > 0.0).then_some(bevy_textures::Cells {
            per_repeat: laid.cells,
            turn: laid.turn_deg.to_radians(),
            contrast: laid.contrast,
        }),
        scales: (laid.scales_from > 0.0).then_some(bevy_textures::Scales {
            near: laid.scales_from,
            step: laid.scales_step,
            relief: laid.relief,
        }),
        wander: (laid.wander > 0.0).then_some(bevy_textures::Wander {
            amount: laid.wander,
            metres: laid.wander_metres,
        }),
    }
}

fn decal_transform(decal: &Decal) -> Transform {
    let normal = Vec3::from(decal.normal).normalize_or(Vec3::Y);
    // The image's top is up the wall, and away from the view on a floor.
    let top = if normal.y.abs() > 0.99 {
        -Vec3::Z
    } else {
        Vec3::Y
    };
    let top = (top - normal * top.dot(normal)).normalize();
    let right = top.cross(normal).normalize();
    let facing = Quat::from_mat3(&Mat3::from_cols(right, normal, -top));
    let turned = Quat::from_axis_angle(normal, decal.turn_deg.to_radians()) * facing;
    Transform {
        translation: Vec3::from(decal.position) + normal * DECAL_STAND_OFF,
        rotation: turned,
        scale: Vec3::new(decal.size[0], 1.0, decal.size[1]),
    }
}

/// A fire of a pack (bevy_render_fire): its base at its position. Its kind is one the manifest
/// check allows; anything else is a campfire.
pub fn spawn_fire(commands: &mut Commands, fire: &bevy_render_packs::FireSpec) -> Entity {
    let kind = bevy_render_fire::FireKind::from_name(&fire.kind).unwrap_or_default();
    let mut entity = commands.spawn_empty();
    if fire.night {
        entity.insert(NightOnly {
            lumens: 0.0,
            order: 0.0,
        });
    }
    entity
        .insert((
            bevy_render_fire::Fire {
                kind,
                scale: fire.scale,
                brightness: fire.brightness,
                light: fire.light,
                smoke: fire.smoke,
                fuel: fire.fuel,
                wind: Vec3::from(fire.wind),
            },
            Transform::from_translation(Vec3::from(fire.position)),
            Name::new(if fire.name.is_empty() {
                format!("Fire ({})", kind.name())
            } else {
                fire.name.clone()
            }),
        ))
        .id()
}

/// An authored effect of a pack (bevy_render_vfx), loaded from its file through `path`.
pub fn spawn_effect(
    commands: &mut Commands,
    assets: &AssetServer,
    effect: &bevy_render_packs::EffectSpec,
    path: impl Fn(&str) -> String,
) -> Entity {
    let mut authored = bevy_render_vfx::AuthoredEffect::new(assets.load(path(&effect.file)));
    authored.brightness = effect.brightness;
    let mut entity = commands.spawn_empty();
    if effect.night {
        entity.insert(NightOnly {
            lumens: 0.0,
            order: 0.0,
        });
    }
    entity
        .insert((
            authored,
            Transform::from_translation(Vec3::from(effect.position)),
            Name::new(if effect.name.is_empty() {
                effect.file.clone()
            } else {
                effect.name.clone()
            }),
        ))
        .id()
}

/// A fog volume of a pack.
pub fn spawn_fog(commands: &mut Commands, fog: &Fog) -> Entity {
    commands
        .spawn((
            Dressed(fog.layer.clone()),
            Name::new(fog.name.clone()),
            FogVolume {
                density_factor: fog.density,
                fog_color: Color::linear_rgb(fog.color[0], fog.color[1], fog.color[2]),
                scattering: crate::effects::AIR_SCATTERS,
                absorption: crate::effects::AIR_ABSORBS,
                ..default()
            },
            Transform::from_translation(Vec3::from(fog.centre)).with_scale(Vec3::from(fog.size)),
        ))
        .id()
}

/// What a scene's cameras do to the picture: the manifest's `[effects]`, and air to see the
/// scene's fog volumes through if it has any and says nothing of the air.
pub fn scene_effects(manifest: &Manifest) -> CameraEffects {
    let mut effects = manifest
        .effects
        .as_ref()
        .map(camera_effects)
        .unwrap_or_default();
    if effects.air.is_none() && !manifest.fogs.is_empty() {
        effects.air = Some(Air {
            density: 0.0,
            ..default()
        });
    }
    effects
}

/// A manifest's effects as a camera's.
pub fn camera_effects(effects: &Effects) -> CameraEffects {
    CameraEffects {
        depth_of_field: effects.focus.map(|focus| Focus {
            distance: focus.distance,
            f_stops: focus.f_stops,
            bokeh: focus.bokeh,
        }),
        motion_blur: effects.shutter.map(|shutter| Shutter {
            angle: shutter.angle,
            samples: shutter.samples,
        }),
        air: effects.air.map(|air| Air {
            density: air.density,
            color: Color::linear_rgb(air.color[0], air.color[1], air.color[2]),
            reach: air.reach,
            shafts: air.shafts,
            ..default()
        }),
        haze: effects.haze.map(|haze| Haze {
            density: haze.density,
            height: haze.height,
            falloff: haze.falloff,
            second: haze
                .second
                .map(|second| Vec3::new(second.density, second.height, second.falloff)),
            color: Color::linear_rgb(haze.color[0], haze.color[1], haze.color[2]),
            brightness: haze.brightness,
        }),
        vignette: effects.vignette,
        chromatic_aberration: effects.chromatic_aberration,
        grade: effects.grade.map_or_else(Grade::default, |grade| Grade {
            temperature: grade.temperature,
            tint: grade.tint,
            saturation: grade.saturation,
            contrast: grade.contrast,
            gamma: grade.gamma,
        }),
    }
}

/// What the materials of the scenes being loaded have beyond their files, by the name a
/// material has in its scene file. It is applied as the scene's meshes arrive.
#[derive(Resource, Default)]
pub struct MaterialExtras(Vec<(MaterialExtra, Option<Handle<Image>>, Option<Handle<Image>>)>);

impl MaterialExtras {
    /// The extras of the scene that is shown from now on; `path` is where a file of its pack
    /// is for the asset server. A depth map is loaded as an image is; a detail normal as
    /// linear data that repeats ([`bevy_textures::DetailNormal::sampler`]).
    pub fn set(
        &mut self,
        extras: &[MaterialExtra],
        assets: &AssetServer,
        path: impl Fn(&str) -> String,
    ) {
        self.0 = extras
            .iter()
            .map(|extra| {
                let depth = extra
                    .depth_map
                    .as_deref()
                    .map(|file| assets.load(path(file)));
                let detail = extra.detail_normal.as_deref().map(|file| {
                    assets
                        .load_builder()
                        .with_settings(|settings: &mut ImageLoaderSettings| {
                            settings.is_srgb = false;
                            settings.sampler = bevy_textures::DetailNormal::sampler();
                        })
                        .load(path(file))
                });
                (extra.clone(), depth, detail)
            })
            .collect();
    }

    /// No scene's.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

pub(crate) struct DressPlugin;

impl Plugin for DressPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy_textures::TexturesPlugin>() {
            app.add_plugins(bevy_textures::TexturesPlugin);
        }
        if !app.is_plugin_added::<bevy_render_fire::FirePlugin>() {
            app.add_plugins(bevy_render_fire::FirePlugin);
        }
        if !app.is_plugin_added::<bevy_render_vfx::VfxPlugin>() {
            app.add_plugins(bevy_render_vfx::VfxPlugin);
        }
        app.init_resource::<MaterialExtras>().add_systems(
            Update,
            (
                apply_material_extras,
                give_scene_textures_mips.before(bevy_textures::TexturesSystems),
                give_scatter_textures_mips.before(bevy_textures::TexturesSystems),
                give_decals_their_depth,
            ),
        );
    }
}

/// A mesh that arrives from a scene file with a material the manifest has more to say of gets
/// what it says.
#[allow(clippy::type_complexity)]
fn apply_material_extras(
    mut commands: Commands,
    extras: Res<MaterialExtras>,
    arrived: Query<
        (Entity, &GltfMaterialName, &MeshMaterial3d<StandardMaterial>),
        Added<GltfMaterialName>,
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut wanted: ResMut<bevy_textures::WantMips>,
) {
    if extras.0.is_empty() {
        return;
    }
    for (entity, name, handle) in &arrived {
        let Some((extra, depth_map, detail)) =
            extras.0.iter().find(|(extra, ..)| extra.name == name.0)
        else {
            continue;
        };
        // How its textures are laid: the entity gets a copy of its material that lays them
        // (bevy_textures), which follows what is done to the material below.
        if let Some(laid) = extra.textured {
            commands.entity(entity).insert(laying(&laid));
        }
        // The fine relief laid from the world (bevy_textures' detail normal), with every mip
        // level, as a PNG does not bring them.
        if let Some(texture) = detail {
            mips_for(texture.id(), &mut images, &mut wanted);
            commands.entity(entity).insert(bevy_textures::DetailNormal {
                texture: texture.clone(),
                metres: extra.detail_metres,
                strength: extra.detail_strength,
                green_down: extra.detail_green_down,
            });
        }
        let Some(mut material) = materials.get_mut(&handle.0) else {
            continue;
        };
        if let Some(depth_map) = depth_map {
            if material.depth_map.as_ref() != Some(depth_map) {
                material.depth_map = Some(depth_map.clone());
                material.parallax_depth_scale = extra.parallax_depth;
                // Enough layers that a slab seen from near its plane has no steps.
                material.max_parallax_layer_count = 32.0;
            }
        }
        let blend = extra.blend.map(|blend| match blend {
            Blend::Multiply => AlphaMode::Multiply,
            Blend::Add => AlphaMode::Add,
        });
        if let Some(blend) = blend {
            if material.alpha_mode != blend {
                material.alpha_mode = blend;
            }
            // What is behind is multiplied by what the material comes to once it is lit. A
            // filter's colour is what it lets through, by day and by night: lit, a tinted
            // pane in the dark is a black one.
            if blend == AlphaMode::Multiply && !material.unlit {
                material.unlit = true;
            }
        }
        if let Some(through) = extra.diffuse_transmission {
            if material.diffuse_transmission != through {
                material.diffuse_transmission = through;
            }
            // Without this Bevy lights the back of a thing light goes through as if nothing
            // stood between it and the lamp: no shadow shows through paper.
            if through > 0.0 {
                commands
                    .entity(entity)
                    .insert(bevy::light::TransmittedShadowReceiver);
            }
        }
    }
}

/// `image` with every mip level: now if it is in and has none, else when it has loaded (an
/// image that cannot have them, or has them, is left as it is: `bevy_textures::with_mips`).
fn mips_for(
    image: AssetId<Image>,
    images: &mut Assets<Image>,
    wanted: &mut bevy_textures::WantMips,
) {
    match images.get_mut(image) {
        Some(mut loaded) => {
            bevy_textures::with_mips(&mut loaded);
        }
        None => wanted.add_id(image),
    }
}

/// The textures of a scene file with no mip levels (a glTF's PNGs and JPEGs: Bevy makes none)
/// are given them as their materials arrive. Without them a texture is read at full size at
/// every distance: far surfaces shimmer and alias, and anisotropic filtering has no levels to
/// filter between. A pack whose textures bring their levels (KTX2) is left as it is.
fn give_scene_textures_mips(
    arrived: Query<&MeshMaterial3d<StandardMaterial>, Added<GltfMaterialName>>,
    materials: Res<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut wanted: ResMut<bevy_textures::WantMips>,
    mut seen: Local<bevy::platform::collections::HashSet<AssetId<Image>>>,
) {
    for handle in &arrived {
        let Some(material) = materials.get(&handle.0) else {
            continue;
        };
        let textures = [
            &material.base_color_texture,
            &material.normal_map_texture,
            &material.metallic_roughness_texture,
            &material.occlusion_texture,
            &material.emissive_texture,
        ];
        for texture in textures.into_iter().flatten() {
            if seen.insert(texture.id()) {
                mips_for(texture.id(), &mut images, &mut wanted);
            }
        }
    }
}

/// The same for a scatter's prototypes (grass, flowers, pebbles, a converted level's trees and
/// props): their copies are entities of the scatter's own, with no `GltfMaterialName`, so
/// `give_scene_textures_mips` never sees them. Without levels a cut-out card is read at full size
/// at every distance: its alpha never blurs into the cutoff, and a leaf card that Unreal draws as
/// a full crown (it multiplies the filtered mask before its clip) stayed a few bare twigs.
fn give_scatter_textures_mips(
    arrived: Query<
        &bevy_render_scatter::ScatterParts<StandardMaterial>,
        Added<bevy_render_scatter::ScatterParts<StandardMaterial>>,
    >,
    materials: Res<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut wanted: ResMut<bevy_textures::WantMips>,
    mut seen: Local<bevy::platform::collections::HashSet<AssetId<Image>>>,
) {
    let handles = arrived
        .iter()
        .flat_map(|parts| parts.0.iter().flatten().flatten())
        .map(|(_, material)| material);
    for handle in handles {
        let Some(material) = materials.get(handle) else {
            continue;
        };
        let textures = [
            &material.base_color_texture,
            &material.normal_map_texture,
            &material.metallic_roughness_texture,
            &material.occlusion_texture,
            &material.emissive_texture,
        ];
        for texture in textures.into_iter().flatten() {
            if seen.insert(texture.id()) {
                mips_for(texture.id(), &mut images, &mut wanted);
            }
        }
    }
}

/// A forward decal finds its surface in the depth prepass, so a camera of this crate has one
/// for as long as there is a decal to draw.
fn give_decals_their_depth(
    mut commands: Commands,
    decals: Query<(), With<ForwardDecal>>,
    cameras: Query<Entity, (With<RenderFeatures>, Without<DepthPrepass>)>,
) {
    if decals.is_empty() {
        return;
    }
    for camera in &cameras {
        commands.entity(camera).insert(DepthPrepass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scatters_textures_get_their_mip_levels() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Mesh>()
            .init_resource::<bevy_textures::WantMips>();
        let world = app.world_mut();
        let image = world.resource_mut::<Assets<Image>>().add(Image::new_fill(
            bevy::render::render_resource::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            &[255, 255, 255, 0],
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            bevy::asset::RenderAssetUsages::default(),
        ));
        let material = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color_texture: Some(image.clone()),
                alpha_mode: AlphaMode::Mask(0.04),
                ..default()
            });
        world.spawn(bevy_render_scatter::ScatterParts::<StandardMaterial>(vec![
            vec![vec![(Handle::<Mesh>::default(), material)]],
        ]));
        world.run_system_once(give_scatter_textures_mips).unwrap();
        let levels = world
            .resource::<Assets<Image>>()
            .get(&image)
            .unwrap()
            .texture_descriptor
            .mip_level_count;
        assert_eq!(levels, 7, "a 64-texel card has 7 levels");
    }

    fn decal(normal: [f32; 3], turn_deg: f32) -> Decal {
        Decal {
            name: "d".into(),
            layer: None,
            image: "d.png".into(),
            position: [1.0, 2.0, 3.0],
            normal,
            size: [0.8, 0.4],
            turn_deg,
        }
    }

    #[test]
    fn a_decal_faces_the_way_its_surface_does_with_its_top_up() {
        // On a wall that faces +Z: the square's own up (+Y) is the wall's normal, its width
        // runs along +X and the image's top (the square's -Z) is up.
        let on_wall = decal_transform(&decal([0.0, 0.0, 1.0], 0.0));
        assert!((on_wall.rotation * Vec3::Y).distance(Vec3::Z) < 1e-5);
        assert!((on_wall.rotation * Vec3::X).distance(Vec3::X) < 1e-5);
        assert!((on_wall.rotation * -Vec3::Z).distance(Vec3::Y) < 1e-5);
        assert_eq!(on_wall.scale, Vec3::new(0.8, 1.0, 0.4));
        assert!(
            on_wall
                .translation
                .distance(Vec3::new(1.0, 2.0, 3.0 + DECAL_STAND_OFF))
                < 1e-5
        );

        // On a floor it lies as Bevy's square does.
        let on_floor = decal_transform(&decal([0.0, 1.0, 0.0], 0.0));
        assert!((on_floor.rotation * Vec3::Y).distance(Vec3::Y) < 1e-5);
        assert!((on_floor.rotation * Vec3::X).distance(Vec3::X) < 1e-5);

        // Turned a quarter about the normal, its width runs up the wall.
        let turned = decal_transform(&decal([0.0, 0.0, 1.0], 90.0));
        assert!((turned.rotation * Vec3::X).distance(Vec3::Y) < 1e-5);
    }

    #[test]
    fn an_area_light_looks_at_what_it_is_told_to() {
        let mut world = World::new();
        let light = Light {
            name: "over".into(),
            kind: LightKind::Area,
            layer: Some("lamps".into()),
            position: [0.0, 3.0, 0.0],
            look_at: Some([0.0, 0.0, 0.0]),
            size: Some([1.2, 0.6]),
            color: [1.0, 0.9, 0.8],
            lumens: 12_000.0,
            range: 12.0,
            cone_deg: 35.0,
            shadows: false,
            night: true,
        };
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let entity = spawn_light(&mut Commands::new(&mut queue, &world), &light);
        queue.apply(&mut world);
        let rect = world.get::<RectLight>(entity).unwrap();
        assert_eq!(
            (rect.width, rect.height, rect.intensity),
            (1.2, 0.6, 12_000.0)
        );
        // Bevy's rectangle shines along its own -Z: straight down here.
        let facing = world.get::<Transform>(entity).unwrap().rotation * -Vec3::Z;
        assert!(facing.distance(-Vec3::Y) < 1e-5);
        assert_eq!(
            world.get::<Dressed>(entity).unwrap().0.as_deref(),
            Some("lamps")
        );
        // On only at night: it keeps its full output to come back to, and is off until the
        // lamps are on.
        let night = world.get::<NightOnly>(entity).unwrap();
        assert_eq!(night.lumens, 12_000.0);
        assert_eq!(night.on(0.0), 0.0);
        assert_eq!(night.on(1.0), 1.0);
    }

    #[test]
    fn a_manifests_effects_are_a_cameras() {
        let effects = bevy_render_packs::parse(
            "format = 1
id = \"a\"
name = \"A\"
version = \"1\"
license = \"x\"
[effects]
vignette = 0.3
[effects.focus]
distance = 4.0
[effects.grade]
temperature = 0.1
[[file]]
path = \"a.glb\"",
        )
        .unwrap()
        .effects
        .unwrap();
        let camera = camera_effects(&effects);
        assert_eq!(camera.depth_of_field, Some(Focus::at(4.0)));
        assert_eq!(camera.motion_blur, None);
        assert_eq!(camera.vignette, 0.3);
        assert_eq!(camera.grade.temperature, 0.1);
        assert_eq!(camera.grade.saturation, 1.0);
    }
}
