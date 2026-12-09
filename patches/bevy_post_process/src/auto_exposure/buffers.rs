use bevy_ecs::{entity::EntityHashMap, prelude::*};
use bevy_platform::collections::hash_map::Entry;
use bevy_render::{
    render_resource::{StorageBuffer, UniformBuffer},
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
}

#[derive(Resource)]
pub(super) struct ExtractedStateBuffers {
    changed: Vec<(Entity, AutoExposure)>,
    removed: Vec<Entity>,
}

pub(super) fn extract_buffers(
    mut commands: Commands,
    changed: Extract<Query<(RenderEntity, &AutoExposure), Changed<AutoExposure>>>,
    mut removed: Extract<RemovedComponents<AutoExposure>>,
    render_entities: Extract<Query<&RenderEntity>>,
) {
    commands.insert_resource(ExtractedStateBuffers {
        changed: changed
            .iter()
            .map(|(entity, settings)| (entity, settings.clone()))
            .collect(),
        // CORTAO patch: the buffers are kept by render entity, and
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
    for (entity, settings) in extracted.changed.drain(..) {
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
                let value = entry.insert(AutoExposureBuffer {
                    state: StorageBuffer::from(initial_state),
                    settings: UniformBuffer::from(settings),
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

// CORTAO patch: the removal reaches the render entity's buffer.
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
