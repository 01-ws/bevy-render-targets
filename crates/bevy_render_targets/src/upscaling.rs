//! Optional `bevy_upscalers` integration: FSR 3.1, FSR 4, DLSS and XeSS.
//!
//! The upscaler is selected per camera by [`RenderFeatures`]. Nothing stands in
//! for a technique that cannot run: the selection is kept, the camera renders
//! at native resolution without an upscaler, and
//! [`UpscalerReasons`](crate::UpscalerReasons) says why.

use bevy::anti_alias::taa::TemporalAntiAliasing;
use bevy::prelude::*;
use bevy::render::view::Msaa;
use bevy_upscalers::prelude::*;

use crate::{RenderFeatures, RendererCapabilities, UpscalerQuality, UpscalerTechnique};

fn map_quality(quality: UpscalerQuality) -> UpscalingQuality {
    match quality {
        UpscalerQuality::NativeAa => UpscalingQuality::NativeAa,
        UpscalerQuality::Quality => UpscalingQuality::Quality,
        UpscalerQuality::Balanced => UpscalingQuality::Balanced,
        UpscalerQuality::Performance => UpscalingQuality::Performance,
        UpscalerQuality::UltraPerformance => UpscalingQuality::UltraPerformance,
    }
}

#[allow(clippy::type_complexity)]
pub(crate) fn sync_upscaler(
    mut commands: Commands,
    capabilities: Res<RendererCapabilities>,
    denoisers: Option<Res<crate::SolariDenoiserReasons>>,
    memory: Option<Res<crate::GpuMemoryGate>>,
    cameras: Query<(
        Entity,
        &RenderFeatures,
        Option<&Upscaling>,
        Option<&FrameGeneration>,
        Has<RayReconstruction>,
    )>,
) {
    for (entity, features, upscaling, frame_generation, has_ray_reconstruction) in &cameras {
        // No stand-ins: an unsupported request runs no upscaler at all, and
        // keeps the selection so menus can show why it does not run. A Solari
        // denoiser that upscales (DLSS Ray Reconstruction) takes the
        // upscaler's place while it runs.
        let (effective, quality, ray_reconstruction) =
            crate::denoiser::effective_upscaler(features, &capabilities, denoisers.as_deref());
        // A quality that renders more pixels than fit in the GPU's memory is
        // not taken: the camera stays at the one it runs at (gpu_memory).
        let quality = memory
            .as_ref()
            .and_then(|memory| memory.held_quality(entity))
            .unwrap_or(quality);
        if ray_reconstruction != has_ray_reconstruction {
            if ray_reconstruction {
                commands.entity(entity).insert(RayReconstruction);
            } else {
                commands.entity(entity).remove::<RayReconstruction>();
            }
        }

        let technique = match effective {
            UpscalerTechnique::Fsr31 => Some(Technique::Fsr),
            UpscalerTechnique::Fsr4 => Some(Technique::Fsr4),
            UpscalerTechnique::Dlss => Some(Technique::Dlss),
            UpscalerTechnique::Xess => Some(Technique::Xess),
            UpscalerTechnique::Fsr1 => Some(Technique::Fsr1),
            UpscalerTechnique::MetalFx => Some(Technique::MetalFx),
            UpscalerTechnique::Off => None,
        };

        let Some(technique) = technique else {
            commands
                .entity(entity)
                .remove::<(Upscaling, FrameGeneration)>();
            continue;
        };

        let desired = Upscaling {
            technique,
            quality: map_quality(quality),
            sharpness: 0.0,
            // A reset asked for (`CameraCut`) stays until the upscaler has seen it.
            reset: upscaling.is_some_and(|current| current.reset),
        };
        if upscaling.map(|current| *current != desired).unwrap_or(true) {
            commands.entity(entity).insert(desired);
        }

        commands
            .entity(entity)
            .remove::<TemporalAntiAliasing>()
            .insert(Msaa::Off);

        let frame_generation_supported = match effective {
            UpscalerTechnique::Fsr31 => capabilities.frame_generation_fsr,
            UpscalerTechnique::Dlss => capabilities.frame_generation_dlss,
            UpscalerTechnique::Fsr4
            | UpscalerTechnique::Xess
            | UpscalerTechnique::Fsr1
            | UpscalerTechnique::MetalFx
            | UpscalerTechnique::Off => false,
        };

        if features.frame_generation && frame_generation_supported {
            let desired = FrameGeneration {
                technique,
                multiplier: 2,
                ..default()
            };
            if frame_generation
                .map(|current| current.technique != desired.technique || current.multiplier != 2)
                .unwrap_or(true)
            {
                commands.entity(entity).insert(desired);
            }
        } else {
            commands.entity(entity).remove::<FrameGeneration>();
        }
    }
}

/// Resets the history of whatever temporal technique runs on cameras with a
/// [`CameraCut`](crate::CameraCut), and removes the marker.
#[allow(clippy::type_complexity)]
pub(crate) fn apply_camera_cuts(
    mut commands: Commands,
    mut cameras: Query<
        (
            Entity,
            Option<&mut Upscaling>,
            Option<&mut FrameGeneration>,
            Option<&mut TemporalAntiAliasing>,
        ),
        With<crate::CameraCut>,
    >,
) {
    for (entity, upscaling, frame_generation, taa) in &mut cameras {
        if let Some(mut upscaling) = upscaling {
            upscaling.reset = true;
        }
        if let Some(mut frame_generation) = frame_generation {
            frame_generation.reset = true;
        }
        if let Some(mut taa) = taa {
            taa.reset = true;
        }
        commands.entity(entity).remove::<crate::CameraCut>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        features: RenderFeatures,
        capabilities: RendererCapabilities,
    ) -> (RenderFeatures, Option<Upscaling>, Option<FrameGeneration>) {
        let mut app = App::new();
        app.insert_resource(capabilities);
        app.add_systems(Update, sync_upscaler);

        let entity = app.world_mut().spawn(features).id();
        app.update();

        let entity = app.world().entity(entity);
        (
            entity.get::<RenderFeatures>().unwrap().clone(),
            entity.get::<Upscaling>().copied(),
            entity.get::<FrameGeneration>().copied(),
        )
    }

    fn capabilities(fsr: bool, dlss: bool) -> RendererCapabilities {
        RendererCapabilities {
            upscaler_fsr31: fsr,
            upscaler_fsr4: false,
            upscaler_dlss: dlss,
            upscaler_xess: false,
            frame_generation_fsr: fsr,
            frame_generation_dlss: dlss,
            ..default()
        }
    }

    #[test]
    fn unsupported_dlss_does_not_fall_back() {
        let features = RenderFeatures {
            upscaler: UpscalerTechnique::Dlss,
            ..default()
        };
        let (features, upscaling, _) = run(features, capabilities(true, false));

        // The request is kept and nothing else runs in its place.
        assert_eq!(features.upscaler, UpscalerTechnique::Dlss);
        assert!(upscaling.is_none());
    }

    #[test]
    fn native_vendor_upscalers_select_when_available() {
        let features = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr4,
            ..default()
        };
        let (features, upscaling, _) = run(
            features,
            RendererCapabilities {
                upscaler_fsr4: true,
                ..default()
            },
        );
        assert_eq!(features.upscaler, UpscalerTechnique::Fsr4);
        assert_eq!(upscaling.unwrap().technique, Technique::Fsr4);

        let features = RenderFeatures {
            upscaler: UpscalerTechnique::Xess,
            ..default()
        };
        let (features, upscaling, _) = run(
            features,
            RendererCapabilities {
                upscaler_xess: true,
                ..default()
            },
        );
        assert_eq!(features.upscaler, UpscalerTechnique::Xess);
        assert_eq!(upscaling.unwrap().technique, Technique::Xess);
    }

    #[test]
    fn unsupported_native_upscalers_do_not_fall_back() {
        for upscaler in [UpscalerTechnique::Fsr4, UpscalerTechnique::Xess] {
            let features = RenderFeatures {
                upscaler,
                ..default()
            };
            let (features, upscaling, _) = run(features, capabilities(true, false));
            assert_eq!(features.upscaler, upscaler);
            assert!(
                upscaling.is_none(),
                "{upscaler:?} must not be replaced by FSR 3.1"
            );
        }
    }

    #[test]
    fn blocked_fsr_does_not_switch_to_xess() {
        let features = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr31,
            ..default()
        };
        let (features, upscaling, _) = run(
            features,
            RendererCapabilities {
                upscaler_fsr31: false,
                upscaler_xess: true,
                ..default()
            },
        );

        assert_eq!(features.upscaler, UpscalerTechnique::Fsr31);
        assert!(upscaling.is_none());
    }

    #[test]
    fn dlss_with_frame_generation_stays_dlss() {
        let features = RenderFeatures {
            upscaler: UpscalerTechnique::Dlss,
            frame_generation: true,
            ..default()
        };
        let (features, upscaling, frame_generation) = run(features, capabilities(true, true));

        assert_eq!(features.upscaler, UpscalerTechnique::Dlss);
        assert_eq!(upscaling.unwrap().technique, Technique::Dlss);
        let frame_generation = frame_generation.unwrap();
        assert_eq!(frame_generation.technique, Technique::Dlss);
        assert_eq!(frame_generation.multiplier, 2);
    }

    #[test]
    fn upscaling_disables_taa_and_msaa() {
        let features = RenderFeatures {
            upscaler: UpscalerTechnique::Fsr31,
            ..default()
        };
        let mut app = App::new();
        app.insert_resource(capabilities(true, false));
        app.add_systems(Update, sync_upscaler);

        let entity = app
            .world_mut()
            .spawn((features, TemporalAntiAliasing::default()))
            .id();
        app.update();

        let entity = app.world().entity(entity);
        assert!(entity.get::<TemporalAntiAliasing>().is_none());
        assert_eq!(entity.get::<Msaa>(), Some(&Msaa::Off));
    }
}
