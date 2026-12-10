use bevy_ecs::{entity::EntityHashMap, prelude::*};
use bevy_platform::collections::hash_map::Entry;
use std::sync::{atomic::AtomicU8, Arc};

use bevy_render::{
    render_resource::{Buffer, BufferDescriptor, BufferUsages, StorageBuffer, UniformBuffer},
    renderer::{RenderDevice, RenderQueue},
    sync_world::RenderEntity,
    Extract,
};

use super::{pipeline::AutoExposureUniform, AutoExposure};

#[derive(Resource, Default)]
pub(super) struct AutoExposureBuffers {
    pub(super) buffers: EntityHashMap<AutoExposureBuffer>,
}

pub(super) struct AutoExposureBuffer {
    pub(super) state: StorageBuffer<f32>,
    pub(super) settings: UniformBuffer<AutoExposureUniform>,
    // bevy-render-targets patch: what the shader metered this frame (its `Metered`).
    pub(super) metered: Buffer,
    // bevy-render-targets patch: `state` and `metered` are copied here (`READBACK_SIZE`)
    // and read back for `AutoExposureReadings`; `readback_state` is one of the `READBACK_*`.
    pub(super) readback: Buffer,
    pub(super) readback_state: Arc<AtomicU8>,
    /// The main-world camera.
    pub(super) camera: Entity,
}

/// The read-back buffer is free, holds a copy not yet mapped, or is mapped.
pub(super) const READBACK_IDLE: u8 = 0;
pub(super) const READBACK_COPIED: u8 = 1;
pub(super) const READBACK_MAPPING: u8 = 2;

/// bevy-render-targets patch: the size of the shader's `Metered` (four 4-byte fields).
pub(super) const METERED_SIZE: u64 = 16;
/// bevy-render-targets patch: the read-back holds the state (an `f32`), then `Metered`.
pub(super) const READBACK_SIZE: u64 = 4 + METERED_SIZE;

#[derive(Resource)]
pub(super) struct ExtractedStateBuffers {
    changed: Vec<(Entity, Entity, AutoExposure)>,
    removed: Vec<Entity>,
}

pub(super) fn extract_buffers(
    mut commands: Commands,
    changed: Extract<Query<(RenderEntity, Entity, &AutoExposure), Changed<AutoExposure>>>,
    mut removed: Extract<RemovedComponents<AutoExposure>>,
    render_entities: Extract<Query<&RenderEntity>>,
) {
    commands.insert_resource(ExtractedStateBuffers {
        changed: changed
            .iter()
            .map(|(entity, camera, settings)| (entity, camera, settings.clone()))
            .collect(),
        // bevy-render-targets patch: the buffers are kept by render entity, and
        // `RemovedComponents` gives main-world entities: upstream removed
        // nothing, and auto exposure went on after `AutoExposure` was taken
        // off the camera. A camera that was despawned has no render entity
        // left to look up; its render entity is gone with it.
        removed: removed
            .read()
            .filter_map(|entity| render_entities.get(entity).ok().map(|e| e.id()))
            .collect(),
    });
}

pub(super) fn prepare_buffers(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut extracted: ResMut<ExtractedStateBuffers>,
    mut buffers: ResMut<AutoExposureBuffers>,
) {
    for (entity, camera, settings) in extracted.changed.drain(..) {
        let (min_log_lum, max_log_lum) = settings.range.into_inner();
        let (low_percent, high_percent) = settings.filter.into_inner();
        let initial_state = 0.0f32.clamp(min_log_lum, max_log_lum);

        let settings = AutoExposureUniform {
            min_log_lum,
            inv_log_lum_range: 1.0 / (max_log_lum - min_log_lum),
            log_lum_range: max_log_lum - min_log_lum,
            low_percent,
            high_percent,
            speed_up: settings.speed_brighten,
            speed_down: settings.speed_darken,
            exponential_transition_distance: settings.exponential_transition_distance,
        };

        match buffers.buffers.entry(entity) {
            Entry::Occupied(mut entry) => {
                // Update the settings buffer, but skip updating the state buffer.
                // The state buffer is skipped so that the animation stays continuous.
                let value = entry.get_mut();
                value.settings.set(settings);
                value.settings.write_buffer(&device, &queue);
            }
            Entry::Vacant(entry) => {
                let mut state = StorageBuffer::from(initial_state);
                // bevy-render-targets patch: copied out for the read-back.
                state.add_usages(BufferUsages::COPY_SRC);
                let value = entry.insert(AutoExposureBuffer {
                    state,
                    settings: UniformBuffer::from(settings),
                    // bevy-render-targets patch: written by the shader, copied out.
                    metered: device.create_buffer(&BufferDescriptor {
                        label: Some("auto exposure metered"),
                        size: METERED_SIZE,
                        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
                        mapped_at_creation: false,
                    }),
                    readback: device.create_buffer(&BufferDescriptor {
                        label: Some("auto exposure readback"),
                        size: READBACK_SIZE,
                        usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    readback_state: Arc::new(AtomicU8::new(READBACK_IDLE)),
                    camera,
                });

                value.state.write_buffer(&device, &queue);
                value.settings.write_buffer(&device, &queue);
            }
        }
    }

    for entity in extracted.removed.drain(..) {
        buffers.buffers.remove(&entity);
    }
}

// bevy-render-targets patch: the removal reaches the render entity's buffer.
#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::system::RunSystemOnce;
    use bevy_render::MainWorld;

    #[test]
    fn a_removed_auto_exposure_names_the_render_entity() {
        let mut render_world = World::new();
        let view = render_world.spawn_empty().id();

        let mut main_world = World::new();
        let camera = main_world
            .spawn((AutoExposure::default(), RenderEntity::from(view)))
            .id();
        main_world.entity_mut(camera).remove::<AutoExposure>();
        // Another camera, despawned with its component: nothing to name.
        let gone = main_world.spawn(AutoExposure::default()).id();
        main_world.despawn(gone);

        let mut main = MainWorld::default();
        *main = main_world;
        render_world.insert_resource(main);
        render_world.run_system_once(extract_buffers).unwrap();
        render_world.flush();
        let extracted = render_world.resource::<ExtractedStateBuffers>();
        assert_eq!(extracted.removed, vec![view]);
    }
}
