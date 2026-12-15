//! The mirror in the water: a planar reflection.
//!
//! A level sheet of water is a mirror, and what a mirror shows is the scene
//! seen from the eye's own place put through the mirror. So for a [`Water`]
//! that reflects, a second camera stands under the water where the
//! [`WaterViewer`]'s reflection would be, looks up along the reflected line
//! of sight and draws the scene into a picture. The water's shader looks its
//! own pixel up in that picture.
//!
//! Two things make that picture right:
//!
//! - **It is drawn left for right.** A true mirror image needs a camera that
//!   flips the handedness of the world, and with it the winding of every
//!   triangle. This one is an ordinary camera, turned to look where the
//!   reflection looks; its picture is the mirror image flipped side to side,
//!   and the shader reads it flipped back. Nothing about culling changes.
//! - **Nothing under the water is in it.** From under the water the camera
//!   would see the bed, and the feet of whatever stands in it, in front of
//!   what it is meant to show. Its near plane is the water's surface (an
//!   oblique clip plane), so the picture begins there.
//!
//! The picture is half the viewer's size each way, in the scene's own light
//! (no tone mapping, the viewer's exposure, its fog and its sky light). Where
//! the viewer has Bevy's atmosphere, so does the mirror, and the sky is in
//! the picture: a pond under an open sky is that sky's blue, not the paler
//! average of the sky light. Where the picture has nothing (a scene with no
//! sky drawn), the surface shows the sky's light as any glossy surface does.
//!
//! The mirror does not see the water itself. From under the surface it
//! would see the surface's underside, and that would cover everything it is
//! there to show (at a glance across a pond, all of it). The water is drawn
//! on its own layer ([`WaterLayer`]); the viewer is given that layer, and the
//! mirror sees every layer the viewer sees but that one.
//!
//! What it costs: the scene is drawn again, with a second set of the sun's
//! shadow cascades. [`Water::reflect`] is the switch.

use bevy::{
    camera::{Exposure, Hdr, RenderTarget, visibility::RenderLayers},
    core_pipeline::{
        prepass::DepthPrepass,
        tonemapping::{DebandDither, Tonemapping},
    },
    pbr::{AtmosphereSettings, DistanceFog},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
};

use crate::{Water, WaterLayer, WaterMaterial};

/// The camera whose view the water mirrors: the player's. One at a time.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct WaterViewer;

/// The camera under a [`Water`] that draws its mirror picture. Leave it out
/// of anything that looks for "the camera": it is not the player's.
#[derive(Component, Clone, Copy, Debug)]
pub struct MirrorCamera {
    /// The water it draws for.
    pub water: Entity,
}

/// The picture's size against the viewer's, each way.
const SCALE: f32 = 0.5;
/// How far under the surface the picture begins, in metres: a ripple's
/// worth, so that what stands in the water has no gap at its foot.
const UNDER: f32 = 0.03;

fn picture(size: UVec2) -> Image {
    let mut image = Image::new_uninit(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage =
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
    image
}

/// Where the mirror camera stands and how it sees, for a viewer at `eye`
/// looking along `forward` with `up`, and water through `level` with the
/// normal `normal`: its transform, and its near plane in its own space.
/// `None` when the viewer is under the water.
pub fn mirror_view(
    eye: Vec3,
    forward: Vec3,
    up: Vec3,
    level: Vec3,
    normal: Vec3,
) -> Option<(Transform, Vec4)> {
    let height = (eye - level).dot(normal);
    if height <= 0.0 {
        return None;
    }
    let through = |direction: Vec3| direction - 2.0 * direction.dot(normal) * normal;
    let transform = Transform::from_translation(eye - 2.0 * height * normal)
        .looking_to(through(forward), through(up));
    // The water's plane in the camera's space: what is above it is kept.
    let plane = (transform.rotation.inverse() * normal).extend(-height + UNDER);
    Some((transform, plane))
}

/// Keeps a mirror camera for each [`Water`] that reflects, and its picture
/// in the water's material.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn maintain(
    mut commands: Commands,
    viewers: Query<
        (
            &GlobalTransform,
            &Projection,
            &Camera,
            Option<&Exposure>,
            Option<&EnvironmentMapLight>,
            Option<Ref<DistanceFog>>,
            Option<Ref<AtmosphereSettings>>,
        ),
        (With<WaterViewer>, Without<MirrorCamera>),
    >,
    viewer_layers: Query<
        (Entity, Option<&RenderLayers>),
        (With<WaterViewer>, Without<MirrorCamera>),
    >,
    waters: Query<(
        Entity,
        &Water,
        &GlobalTransform,
        &MeshMaterial3d<WaterMaterial>,
        Has<crate::Fills>,
    )>,
    mut mirrors: Query<
        (
            Entity,
            &MirrorCamera,
            &mut Transform,
            &mut Projection,
            &mut Camera,
            &mut Exposure,
            &mut RenderTarget,
            Option<&EnvironmentMapLight>,
            Has<DistanceFog>,
            Has<AtmosphereSettings>,
            Option<&RenderLayers>,
        ),
        Without<WaterViewer>,
    >,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
    layer: Res<WaterLayer>,
) {
    let viewer = viewers.single().ok();

    // The viewer sees the water's layer; a mirror sees what the viewer sees
    // but that.
    let seen = match viewer_layers.single() {
        Ok((entity, layers)) => {
            let layers = layers.cloned().unwrap_or_default();
            if !layers.intersects(&RenderLayers::layer(layer.0)) {
                commands.entity(entity).insert(layers.clone().with(layer.0));
            }
            layers.without(layer.0)
        }
        Err(_) => RenderLayers::default().without(layer.0),
    };

    // A mirror whose water is gone, or no longer reflects, goes too.
    for (mirror, of, ..) in &mirrors {
        let wanted = viewer.is_some()
            && waters
                .get(of.water)
                .is_ok_and(|(_, water, _, _, fills)| water.reflect && !fills);
        if !wanted {
            commands.entity(mirror).despawn();
        }
    }

    for (entity, water, place, material, fills) in &waters {
        let mirror = mirrors.iter_mut().find(|(_, of, ..)| of.water == entity);
        // Water that fills a space has no one level to mirror the scene in.
        let Some((eye, projection, camera, exposure, sky, fog, atmosphere)) =
            viewer.as_ref().filter(|_| water.reflect && !fills)
        else {
            if materials
                .get(&material.0)
                .is_some_and(|material| material.extension.mirror.is_some())
                && let Some(mut material) = materials.get_mut(&material.0)
            {
                material.extension.set_mirror(None, false);
            }
            continue;
        };
        let Projection::Perspective(perspective) = projection else {
            continue;
        };
        let Some(viewed) = camera.physical_target_size() else {
            continue;
        };
        let size = (viewed.as_vec2() * SCALE).as_uvec2().max(UVec2::splat(16));
        let view = mirror_view(
            eye.translation(),
            eye.forward().as_vec3(),
            eye.up().as_vec3(),
            place.translation(),
            place.up().as_vec3(),
        );

        let Some((
            mirror,
            _,
            mut transform,
            mut lens,
            mut mirror_camera,
            mut mirror_exposure,
            mut target,
            mirror_sky,
            mirror_fog,
            mirror_atmosphere,
            mirror_layers,
        )) = mirror
        else {
            // No mirror yet: one from the next frame on.
            let picture = images.add(picture(size));
            commands.spawn((
                MirrorCamera { water: entity },
                Camera3d::default(),
                Camera {
                    // Before the viewer, which then has this frame's picture.
                    order: -5,
                    clear_color: ClearColorConfig::Custom(Color::NONE),
                    is_active: view.is_some(),
                    ..default()
                },
                RenderTarget::from(picture),
                Hdr,
                Msaa::Off,
                // Forward decals read the depth prepass in every view that draws them;
                // without one here a scene with both water and decals fails to build the
                // decal pipeline for the mirror ("no declaration `prepass_depth`").
                DepthPrepass,
                // The scene's light as it is: the water's shader adds it to
                // its own.
                Tonemapping::None,
                DebandDither::Disabled,
                exposure.copied().unwrap_or_default(),
                Projection::Perspective(perspective.clone()),
                view.map_or(Transform::IDENTITY, |(transform, _)| transform),
                seen.clone(),
            ));
            continue;
        };
        if mirror_layers != Some(&seen) {
            commands.entity(mirror).insert(seen.clone());
        }
        // The viewer went under the water: nothing to mirror.
        let Some((wanted, plane)) = view else {
            if mirror_camera.is_active {
                mirror_camera.is_active = false;
            }
            if let Some(mut material) = materials.get_mut(&material.0)
                && material.extension.mirror.is_some()
            {
                material.extension.set_mirror(None, false);
            }
            continue;
        };
        if !mirror_camera.is_active {
            mirror_camera.is_active = true;
        }
        *transform = wanted;
        let mut wanted_lens = perspective.clone();
        wanted_lens.near_clip_plane = plane;
        *lens = Projection::Perspective(wanted_lens);
        let wanted_exposure = exposure.copied().unwrap_or_default();
        if mirror_exposure.ev100 != wanted_exposure.ev100 {
            *mirror_exposure = wanted_exposure;
        }

        // The picture follows the viewer's size.
        let current = match &*target {
            RenderTarget::Image(image) => Some(image.handle.clone()),
            _ => None,
        };
        let fits = current
            .as_ref()
            .and_then(|handle| images.get(handle))
            .is_some_and(|image| image.size() == size);
        let picture = match (current, fits) {
            (Some(handle), true) => handle,
            _ => {
                let handle = images.add(picture(size));
                *target = RenderTarget::from(handle.clone());
                handle
            }
        };
        let sky_drawn = atmosphere.is_some() && mirror_atmosphere;
        if materials
            .get(&material.0)
            .is_some_and(|material| material.extension.mirror_of() != (Some(&picture), sky_drawn))
            && let Some(mut material) = materials.get_mut(&material.0)
        {
            material.extension.set_mirror(Some(picture), sky_drawn);
        }

        // The mirror sees by the viewer's sky light and through its fog:
        // what it shows is the same scene.
        match (sky, mirror_sky) {
            (Some(sky), own)
                if own.is_none_or(|own| {
                    own.diffuse_map != sky.diffuse_map
                        || own.specular_map != sky.specular_map
                        || own.intensity != sky.intensity
                }) =>
            {
                commands
                    .entity(mirror)
                    .insert(EnvironmentMapLight::clone(sky));
            }
            (None, Some(_)) => {
                commands.entity(mirror).remove::<EnvironmentMapLight>();
            }
            _ => {}
        }
        match fog {
            Some(fog) if fog.is_changed() || !mirror_fog => {
                commands.entity(mirror).insert((**fog).clone());
            }
            None if mirror_fog => {
                commands.entity(mirror).remove::<DistanceFog>();
            }
            _ => {}
        }
        // And under the viewer's sky.
        match atmosphere {
            Some(atmosphere) if atmosphere.is_changed() || !mirror_atmosphere => {
                commands
                    .entity(mirror)
                    .insert(AtmosphereSettings::clone(atmosphere));
            }
            None if mirror_atmosphere => {
                commands.entity(mirror).remove::<AtmosphereSettings>();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mirror_stands_as_far_under_the_water_as_the_eye_is_over_it() {
        let eye = Vec3::new(3.0, 2.0, -1.0);
        let forward = Vec3::new(0.0, -0.6, -0.8);
        let (transform, plane) =
            mirror_view(eye, forward, Vec3::Y, Vec3::new(0.0, 0.5, 0.0), Vec3::Y).unwrap();
        assert!((transform.translation - Vec3::new(3.0, -1.0, -1.0)).length() < 1e-5);
        // It looks up where the eye looks down.
        let looks = transform.forward().as_vec3();
        assert!(
            (looks - Vec3::new(0.0, 0.6, -0.8)).length() < 1e-5,
            "{looks}"
        );
        // A point on the water is just kept; one well under it is cut.
        let in_view = |point: Vec3| {
            let local = transform.rotation.inverse() * (point - transform.translation);
            plane.truncate().dot(local) + plane.w
        };
        assert!(in_view(Vec3::new(1.0, 0.5, -4.0)) > 0.0);
        assert!(in_view(Vec3::new(1.0, 3.0, -4.0)) > 0.0);
        assert!(in_view(Vec3::new(1.0, 0.3, -4.0)) < 0.0);
    }

    #[test]
    fn under_the_water_there_is_no_mirror() {
        assert!(mirror_view(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, Vec3::Y, Vec3::Y).is_none());
    }
}
