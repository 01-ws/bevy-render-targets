use super::RaytracingMesh3d;
use alloc::collections::VecDeque;
use bevy_asset::AssetId;
use bevy_ecs::{
    resource::Resource,
    system::{Query, Res, ResMut},
};
use bevy_mesh::{Indices, Mesh};
use bevy_platform::collections::{HashMap, HashSet};
use bevy_render::{
    diagnostic::{DiagnosticsRecorder, RecordDiagnostics},
    mesh::{
        allocator::{MeshAllocator, MeshBufferSlice},
        RenderMesh,
    },
    render_asset::ExtractedAssets,
    render_resource::*,
    renderer::{RenderDevice, RenderQueue},
};

/// After compacting this many vertices worth of meshes per frame, no further BLAS will be compacted.
/// Lower this number to distribute the work across more frames.
const MAX_COMPACTION_VERTICES_PER_FRAME: u32 = 400_000;

/// Under the `wgpu_hal` build path, we need to manage BLAS lifetimes ourselves.
/// Since solari keeps both current and previous frame TLAS's around, only after
/// two TLAS builds since we marked it for deletion is it safe to delete a BLAS.
const TLAS_BUILDS_BEFORE_DELETION_ALLOWED: usize = 2;

#[derive(Resource, Default)]
pub struct BlasManager {
    blas: HashMap<AssetId<Mesh>, Blas>,
    compaction_queue: VecDeque<(AssetId<Mesh>, u32, bool)>,
    changed: Vec<AssetId<Mesh>>,
    // bevy-render-targets patch: the meshes that could be traced, as each was last sent to the
    // GPU. A BLAS is built only once an instance in the raytracing scene uses one of them, which
    // may be long after the mesh was sent (Solari switched on later), so this is kept for all.
    traceable: HashSet<AssetId<Mesh>>,
    /// BLAS that are pending deletion, one batch per TLAS build. The back batch collects
    /// retirements since the last build, and every batch ahead of it has one more build to wait
    /// out.
    pending_deletions: VecDeque<Vec<Blas>>,
}

impl BlasManager {
    pub fn get(&self, mesh: &AssetId<Mesh>) -> Option<&Blas> {
        self.blas.get(mesh)
    }

    pub fn device_address(&self, mesh: &AssetId<Mesh>) -> Option<u64> {
        self.blas.get(mesh)?.handle()
    }

    pub fn changed_meshes(&self) -> &[AssetId<Mesh>] {
        &self.changed
    }

    pub fn note_tlas_build(&mut self) {
        if !self.pending_deletions.is_empty() {
            self.pending_deletions.push_back(Vec::new());
        }
    }

    fn insert(&mut self, mesh: AssetId<Mesh>, blas: Blas) {
        if let Some(old) = self.blas.insert(mesh, blas) {
            self.retire(old);
        }

        self.changed.push(mesh);
    }

    fn remove(&mut self, mesh: AssetId<Mesh>) {
        self.changed.push(mesh);

        if let Some(removed) = self.blas.remove(&mesh) {
            self.retire(removed);
        }
    }

    fn retire(&mut self, blas: Blas) {
        match self.pending_deletions.back_mut() {
            Some(batch) => batch.push(blas),
            None => self.pending_deletions.push_back(vec![blas]),
        }
    }
}

/// bevy-render-targets patch: which BLAS to retire and which to build this frame.
///
/// A mesh has a BLAS while an instance in the raytracing scene uses it and it can be traced.
/// Upstream built one for every mesh that could be traced, whether or not anything traced it,
/// and freed a retired one only after two TLAS builds, which never come while no camera traces:
/// with Solari off every scene's BLAS were built and kept.
fn plan_blas(
    wanted: &HashSet<AssetId<Mesh>>,
    traceable: &HashSet<AssetId<Mesh>>,
    built: impl Iterator<Item = AssetId<Mesh>>,
    has_blas: impl Fn(&AssetId<Mesh>) -> bool,
) -> (Vec<AssetId<Mesh>>, Vec<AssetId<Mesh>>) {
    let retire = built
        .filter(|mesh| !wanted.contains(mesh) || !traceable.contains(mesh))
        .collect();
    let build = wanted
        .iter()
        .filter(|mesh| traceable.contains(*mesh) && !has_blas(mesh))
        .copied()
        .collect();
    (retire, build)
}

/// bevy-render-targets patch: before this frame's BLAS are queued, the entries of meshes that no
/// longer have a BLAS (retired, or sent to the GPU again and about to get a new one) leave the
/// compaction queue, so it holds one entry per BLAS. Upstream kept them: a mesh sent again
/// before its first entry was served had two, its new BLAS was prepared for compaction twice,
/// and wgpu's validation quit the app (`Compaction is already being prepared`).
fn drop_stale_compactions(
    queue: &mut VecDeque<(AssetId<Mesh>, u32, bool)>,
    has_blas: impl Fn(&AssetId<Mesh>) -> bool,
) {
    queue.retain(|(mesh, _, _)| has_blas(mesh));
}

pub fn prepare_raytracing_blas(
    mut blas_manager: ResMut<BlasManager>,
    extracted_meshes: Res<ExtractedAssets<RenderMesh>>,
    instances: Query<&RaytracingMesh3d>,
    mesh_allocator: Res<MeshAllocator>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mut diagnostics: Option<ResMut<DiagnosticsRecorder>>,
) {
    let blas_manager = &mut *blas_manager;
    blas_manager.changed.clear();

    // Delete BLAS for deleted or modified meshes
    for asset_id in extracted_meshes
        .removed
        .iter()
        .chain(extracted_meshes.modified.iter())
    {
        blas_manager.remove(*asset_id);
        blas_manager.traceable.remove(asset_id);
    }

    // Note what each mesh sent this frame can be traced as
    for (asset_id, mesh) in &extracted_meshes.extracted {
        if is_mesh_raytracing_compatible(mesh) {
            blas_manager.traceable.insert(*asset_id);
        } else {
            blas_manager.traceable.remove(asset_id);
        }
    }

    // A BLAS for each mesh an instance traces, and none for the others
    let wanted: HashSet<AssetId<Mesh>> = instances.iter().map(|mesh| mesh.id()).collect();
    let (retire, build) = plan_blas(
        &wanted,
        &blas_manager.traceable,
        blas_manager.blas.keys().copied(),
        |mesh| blas_manager.blas.contains_key(mesh),
    );
    for asset_id in retire {
        blas_manager.remove(asset_id);
    }
    let build: Vec<_> = build
        .into_iter()
        .filter_map(|asset_id| {
            Some((
                asset_id,
                mesh_allocator.mesh_vertex_slice(&asset_id)?,
                mesh_allocator.mesh_index_slice(&asset_id)?,
            ))
        })
        .collect();
    let blas = &blas_manager.blas;
    drop_stale_compactions(&mut blas_manager.compaction_queue, |mesh| {
        blas.contains_key(mesh)
    });

    if build.is_empty() {
        return;
    }

    // Create a BLAS for each
    let blas_resources = build
        .into_iter()
        .map(|(asset_id, vertex_slice, index_slice)| {
            let (blas, blas_size) =
                allocate_blas(&vertex_slice, &index_slice, &asset_id, &render_device);

            blas_manager.insert(asset_id, blas);
            blas_manager
                .compaction_queue
                .push_back((asset_id, blas_size.vertex_count, false));

            (asset_id, vertex_slice, index_slice, blas_size)
        })
        .collect::<Vec<_>>();

    // Build geometry into each BLAS
    let build_entries = blas_resources
        .iter()
        .map(|(asset_id, vertex_slice, index_slice, blas_size)| {
            let geometry = BlasTriangleGeometry {
                size: blas_size,
                vertex_buffer: vertex_slice.buffer,
                first_vertex: vertex_slice.range.start,
                vertex_stride: 48,
                index_buffer: Some(index_slice.buffer),
                first_index: Some(index_slice.range.start),
                transform_buffer: None,
                transform_buffer_offset: None,
            };
            BlasBuildEntry {
                blas: &blas_manager.blas[asset_id],
                geometry: BlasGeometries::TriangleGeometries(vec![geometry]),
            }
        })
        .collect::<Vec<_>>();

    let mut command_encoder = render_device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("blas_build_command_encoder"),
    });
    let time_span = diagnostics
        .as_mut()
        .map(|diagnostics| diagnostics.time_span(&mut command_encoder, "blas_build"));
    command_encoder.build_acceleration_structures(&build_entries, &[]);
    if let Some(time_span) = time_span {
        time_span.end(&mut command_encoder);
    }
    render_queue.submit([command_encoder.finish()]);
}

pub fn compact_raytracing_blas(
    mut blas_manager: ResMut<BlasManager>,
    render_queue: Res<RenderQueue>,
) {
    let queue_size = blas_manager.compaction_queue.len();
    let mut meshes_processed = 0;
    let mut vertices_compacted = 0;

    while !blas_manager.compaction_queue.is_empty()
        && vertices_compacted < MAX_COMPACTION_VERTICES_PER_FRAME
        && meshes_processed < queue_size
    {
        meshes_processed += 1;

        let (mesh, vertex_count, compaction_started) =
            blas_manager.compaction_queue.pop_front().unwrap();

        let Some(blas) = blas_manager.get(&mesh) else {
            continue;
        };

        if !compaction_started {
            blas.prepare_compaction_async(|_| {});
        }

        if blas.ready_for_compaction() {
            let compacted_blas = render_queue.compact_blas(blas);
            blas_manager.insert(mesh, compacted_blas);

            vertices_compacted += vertex_count;
            continue;
        }

        // BLAS not ready for compaction, put back in queue
        blas_manager
            .compaction_queue
            .push_back((mesh, vertex_count, true));
    }
}

pub fn delete_raytracing_blas(
    mut blas_manager: ResMut<BlasManager>,
    render_queue: Res<RenderQueue>,
) {
    if blas_manager.pending_deletions.len() <= TLAS_BUILDS_BEFORE_DELETION_ALLOWED {
        return;
    }

    if let Some(deletable) = blas_manager
        .pending_deletions
        .pop_front()
        .filter(|b| !b.is_empty())
    {
        render_queue.on_submitted_work_done(move || drop(deletable));
    }
}

fn allocate_blas(
    vertex_slice: &MeshBufferSlice,
    index_slice: &MeshBufferSlice,
    asset_id: &AssetId<Mesh>,
    render_device: &RenderDevice,
) -> (Blas, BlasTriangleGeometrySizeDescriptor) {
    let blas_size = BlasTriangleGeometrySizeDescriptor {
        vertex_format: Mesh::ATTRIBUTE_POSITION.format,
        vertex_count: vertex_slice.range.len() as u32,
        index_format: Some(IndexFormat::Uint32),
        index_count: Some(index_slice.range.len() as u32),
        flags: AccelerationStructureGeometryFlags::OPAQUE,
    };

    // TODO: If we ever introduce BLAS refits, we need to be aware of the TLAS double-buffer
    // to avoid invalidating the previous frame TLAS
    let blas = render_device.wgpu_device().create_blas(
        &CreateBlasDescriptor {
            label: Some(&asset_id.to_string()),
            flags: AccelerationStructureFlags::PREFER_FAST_TRACE
                | AccelerationStructureFlags::ALLOW_COMPACTION,
            update_mode: AccelerationStructureUpdateMode::Build,
        },
        BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![blas_size.clone()],
        },
    );

    (blas, blas_size)
}

fn is_mesh_raytracing_compatible(mesh: &Mesh) -> bool {
    let triangle_list = mesh.primitive_topology() == PrimitiveTopology::TriangleList;
    let vertex_attributes = mesh
        .attributes()
        .map(|(attribute, _)| (attribute.id, attribute.format))
        .eq([
            (Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_POSITION.format),
            (Mesh::ATTRIBUTE_NORMAL.id, Mesh::ATTRIBUTE_NORMAL.format),
            (Mesh::ATTRIBUTE_UV_0.id, Mesh::ATTRIBUTE_UV_0.format),
            (Mesh::ATTRIBUTE_TANGENT.id, Mesh::ATTRIBUTE_TANGENT.format),
        ]);
    let indexed_32 = matches!(mesh.indices(), Some(Indices::U32(..)));
    mesh.enable_raytracing && triangle_list && vertex_attributes && indexed_32
}

// bevy-render-targets patch: tests of which BLAS are kept, built and queued.
#[cfg(test)]
mod tests {
    use super::*;
    use bevy_asset::uuid::Uuid;

    fn mesh(n: u128) -> AssetId<Mesh> {
        AssetId::Uuid {
            uuid: Uuid::from_u128(n),
        }
    }

    fn set(meshes: &[u128]) -> HashSet<AssetId<Mesh>> {
        meshes.iter().map(|n| mesh(*n)).collect()
    }

    #[test]
    fn nothing_is_built_while_nothing_traces() {
        let built: [AssetId<Mesh>; 0] = [];
        let (retire, build) = plan_blas(&set(&[]), &set(&[1, 2, 3]), built.into_iter(), |_| false);
        assert!(retire.is_empty());
        assert!(build.is_empty());
    }

    #[test]
    fn a_traced_mesh_gets_a_blas_once() {
        let built: [AssetId<Mesh>; 0] = [];
        let (_, build) = plan_blas(&set(&[1, 2]), &set(&[1, 2, 3]), built.into_iter(), |_| false);
        assert_eq!(build.iter().copied().collect::<HashSet<_>>(), set(&[1, 2]));
        let has = set(&[1, 2]);
        let (retire, build) =
            plan_blas(&set(&[1, 2]), &set(&[1, 2, 3]), has.iter().copied(), |m| has.contains(m));
        assert!(retire.is_empty());
        assert!(build.is_empty());
    }

    #[test]
    fn a_blas_goes_when_nothing_traces_its_mesh_or_it_cannot_be_traced() {
        let has = set(&[1, 2, 3]);
        let (retire, build) =
            plan_blas(&set(&[1, 3]), &set(&[1, 2]), has.iter().copied(), |m| has.contains(m));
        // 2 is traced by nothing; 3 is traced but can no longer be.
        assert_eq!(retire.into_iter().collect::<HashSet<_>>(), set(&[2, 3]));
        assert!(build.is_empty());
    }

    #[test]
    fn a_mesh_that_cannot_be_traced_gets_no_blas() {
        let built: [AssetId<Mesh>; 0] = [];
        let (_, build) = plan_blas(&set(&[1, 2]), &set(&[1]), built.into_iter(), |_| false);
        assert_eq!(build, vec![mesh(1)]);
    }

    #[test]
    fn the_queue_keeps_only_the_meshes_that_still_have_their_blas() {
        // 1 was queued and then sent again (its BLAS retired, a new one coming); 2 was retired;
        // 3 is waiting for its compaction to finish.
        let mut queue = VecDeque::from([
            (mesh(1), 10, true),
            (mesh(2), 20, false),
            (mesh(3), 30, true),
        ]);
        let has = set(&[3]);
        drop_stale_compactions(&mut queue, |m| has.contains(m));
        assert_eq!(queue, VecDeque::from([(mesh(3), 30, true)]));
        // The new BLAS of 1 is then queued once.
        queue.push_back((mesh(1), 10, false));
        assert_eq!(queue.iter().filter(|(m, ..)| *m == mesh(1)).count(), 1);
    }
}
