//! A scene file's meshes welded as they arrive: each vertex once.
//!
//! A glTF primitive often has a vertex of its own at every corner of every
//! triangle, though most of them are the same vertex as a neighbour's: the
//! same position, normal, tangent and texture coordinates to the bit. Such a
//! mesh holds up to six times the vertices it needs, on the GPU and on the
//! CPU (the meshes keep their CPU copy: Solari reads it). Welding keeps one of
//! each and points the triangles at it, through indices as wide as the file's
//! (32 bits stay 32 bits: what Solari traces). A vertex is merged only with one equal to it in every byte
//! of every attribute, so nothing drawn changes; tangents, which Bevy makes
//! at load where the file has none and which then differ in their last bits
//! between corners that are one vertex, are compared to 1/1024 and by their
//! handedness; and where the file had none they are left out and made again
//! for the welded mesh (`weld_remaking_tangents`).
//!
//! The second set of texture coordinates (`UV_1`) is dropped from a primitive
//! whose material reads none of its textures with it, as the glTF says: an
//! exporter writes it for every mesh that has a lightmap channel in the
//! source. A primitive whose material does read it, or whose file says
//! nothing (a mesh made in code), keeps it.
//!
//! Meshes with morph targets (which address the vertices by position in the
//! list), and meshes made in code (no asset path), are left as they are.
//!
//! The welding runs in the main world once a mesh has arrived, or has been
//! put in again in place (a file loaded again), and before the render world
//! takes it ([`WeldSystems`], after Bevy's asset events in `PostUpdate`), so
//! the GPU only ever gets the welded mesh. It does not mark the mesh changed:
//! the render world would take it again. Many meshes arriving together are
//! welded in parallel.

use std::collections::hash_map::Entry;
use std::collections::HashMap as StdHashMap;
use std::sync::{Arc, RwLock};

use bevy::asset::{AssetEventSystems, AssetPath, LoadContext};
use bevy::gltf::{
    extensions::{ErasedGltfExtensionHandler, GltfExtensionHandler, GltfExtensionHandlers},
    gltf, GltfAssetLabel, GltfLoaderSettings,
};
use bevy::mesh::{Indices, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues};
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use bevy::tasks::ComputeTaskPool;

/// Welds a scene file's meshes as they arrive.
pub struct MeshWeldPlugin;

/// The system that welds, in `PostUpdate` after Bevy's asset events.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WeldSystems;

impl Plugin for MeshWeldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WithoutSecondUv>()
            .add_systems(PostUpdate, weld_arrivals.in_set(WeldSystems).after(AssetEventSystems));
    }

    fn finish(&self, app: &mut App) {
        let without = app.world().resource::<WithoutSecondUv>().clone();
        if let Some(handlers) = app.world().get_resource::<GltfExtensionHandlers>() {
            handlers
                .0
                .write_blocking()
                .push(Box::new(ReadUvUse(without)));
        }
    }
}

/// What the glTF files say of their primitives (by asset path,
/// `file.gltf#Mesh3/Primitive0`): which have a material that reads no
/// texture with the second texture coordinates, and which have no tangents
/// of their own (Bevy makes them at load).
#[derive(Resource, Clone, Default)]
pub struct WithoutSecondUv {
    second_uv_unread: Arc<RwLock<HashSet<AssetPath<'static>>>>,
    tangents_made: Arc<RwLock<HashSet<AssetPath<'static>>>>,
}

impl WithoutSecondUv {
    fn contains(&self, path: &AssetPath<'static>) -> bool {
        let set = self
            .second_uv_unread
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set.contains(path)
    }

    fn tangents_made(&self, path: &AssetPath<'static>) -> bool {
        let set = self
            .tangents_made
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        set.contains(path)
    }
}

/// Reads off each glTF, as it starts loading, which primitives' materials
/// read the second texture coordinates, and which primitives have tangents.
#[derive(Clone)]
struct ReadUvUse(WithoutSecondUv);

impl GltfExtensionHandler for ReadUvUse {
    fn dyn_clone(&self) -> Box<dyn ErasedGltfExtensionHandler> {
        Box::new(self.clone())
    }

    fn on_root(
        &mut self,
        load_context: &mut LoadContext<'_>,
        gltf: &gltf::Gltf,
        _settings: &GltfLoaderSettings,
    ) {
        let file = load_context.path().clone();
        let mut unread = self
            .0
            .second_uv_unread
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut made = self
            .0
            .tangents_made
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for mesh in gltf.meshes() {
            for primitive in mesh.primitives() {
                let label = GltfAssetLabel::Primitive {
                    mesh: mesh.index(),
                    primitive: primitive.index(),
                };
                let path = file.clone().with_label(label.to_string());
                if primitive.get(&gltf::Semantic::Tangents).is_none() {
                    made.insert(path.clone());
                }
                if !material_reads_second_uv(&primitive.material()) {
                    unread.insert(path);
                }
            }
        }
    }
}

/// Whether any texture of `material` is read with texture coordinates other
/// than the first: a `texCoord` (or a texture transform's) of 1 or more on
/// any of its textures, its extensions' among them.
fn material_reads_second_uv(material: &gltf::Material<'_>) -> bool {
    let info_uses = |coord: u32, transform: Option<gltf::texture::TextureTransform<'_>>| {
        transform
            .and_then(|transform| transform.tex_coord())
            .unwrap_or(coord)
            > 0
    };
    let pbr = material.pbr_metallic_roughness();
    let typed = [
        pbr.base_color_texture()
            .map(|info| info_uses(info.tex_coord(), info.texture_transform())),
        pbr.metallic_roughness_texture()
            .map(|info| info_uses(info.tex_coord(), info.texture_transform())),
        material
            .emissive_texture()
            .map(|info| info_uses(info.tex_coord(), info.texture_transform())),
        material.normal_texture().map(|normal| normal.tex_coord() > 0),
        material.occlusion_texture().map(|occlusion| occlusion.tex_coord() > 0),
        material
            .transmission()
            .and_then(|transmission| transmission.transmission_texture())
            .map(|info| info_uses(info.tex_coord(), info.texture_transform())),
        material
            .volume()
            .and_then(|volume| volume.thickness_texture())
            .map(|info| info_uses(info.tex_coord(), info.texture_transform())),
        material
            .specular()
            .and_then(|specular| specular.specular_texture())
            .map(|info| info_uses(info.tex_coord(), info.texture_transform())),
        material
            .specular()
            .and_then(|specular| specular.specular_color_texture())
            .map(|info| info_uses(info.tex_coord(), info.texture_transform())),
    ];
    if typed.into_iter().flatten().any(|reads| reads) {
        return true;
    }
    material
        .extensions()
        .is_some_and(|extensions| extensions.values().any(json_reads_second_uv))
}

/// A `"texCoord"` of 1 or more anywhere in an extension's JSON.
fn json_reads_second_uv(value: &gltf::json::Value) -> bool {
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        if let Some(object) = value.as_object() {
            for (key, inner) in object {
                if key == "texCoord" && inner.as_u64().is_some_and(|coord| coord > 0) {
                    return true;
                }
                stack.push(inner);
            }
        } else if let Some(array) = value.as_array() {
            stack.extend(array);
        }
    }
    false
}

/// Welds the meshes that arrived this frame from a file.
fn weld_arrivals(
    mut events: MessageReader<AssetEvent<Mesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
    assets: Res<AssetServer>,
    without: Res<WithoutSecondUv>,
) {
    // A mesh that arrived, and one that was put in again in place (a file
    // loaded again replaces its meshes): the render world takes either as it
    // is this frame. Welding writes back without marking a change, so its own
    // writes are not seen here again.
    let mut seen = HashSet::new();
    let mut replaced = 0;
    let arrived: Vec<AssetId<Mesh>> = events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Added { id } => Some(*id),
            AssetEvent::Modified { id } => {
                replaced += 1;
                Some(*id)
            }
            _ => None,
        })
        .filter(|id| seen.insert(*id))
        .collect();
    if arrived.is_empty() {
        return;
    }
    let count = arrived.len();
    // Taken out of the assets to be welded in parallel, then put back.
    let mut taken: Vec<(AssetId<Mesh>, Mesh, bool, bool)> = Vec::new();
    let (mut made_in_code, mut not_in_assets) = (0, 0);
    for id in arrived {
        let Some(path) = assets.get_path(id) else {
            made_in_code += 1;
            continue;
        };
        let Some(mesh) = meshes.get_mut_untracked(id) else {
            not_in_assets += 1;
            continue;
        };
        let path = path.into_owned();
        let drop_uv1 = without.contains(&path);
        let remake_tangents = without.tangents_made(&path);
        let placeholder = Mesh::new(mesh.primitive_topology(), mesh.asset_usage);
        taken.push((id, std::mem::replace(mesh, placeholder), drop_uv1, remake_tangents));
    }
    if taken.is_empty() {
        return;
    }
    let before: usize = taken.iter().map(|(_, mesh, ..)| mesh.count_vertices()).sum();
    let dropped_uv1 = taken
        .iter()
        .filter(|(_, mesh, drop, _)| *drop && mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1))
        .count();
    let welded = std::sync::atomic::AtomicUsize::new(0);
    ComputeTaskPool::get().scope(|scope| {
        for (_, mesh, drop_uv1, remake_tangents) in taken.iter_mut() {
            let welded = &welded;
            scope.spawn(async move {
                if *drop_uv1 {
                    mesh.remove_attribute(Mesh::ATTRIBUTE_UV_1);
                }
                let done = if *remake_tangents {
                    weld_remaking_tangents(mesh)
                } else {
                    weld(mesh)
                };
                if done {
                    welded.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
    });
    let after: usize = taken.iter().map(|(_, mesh, ..)| mesh.count_vertices()).sum();
    // One line a batch, so a run's log says what the welding did.
    info!(
        "Meshes arrived: {count} ({replaced} of them put in again; {} from files, {made_in_code} made \
         in code, {not_in_assets} not in the assets); {} welded, {dropped_uv1} without their second \
         UV; vertices {before} -> {after}",
        taken.len(),
        welded.load(std::sync::atomic::Ordering::Relaxed),
    );
    // Put back unmarked. Bevy sends this frame's asset events before the
    // welding (`AssetEventSystems`) and the render world takes the meshes they
    // name after it, so it takes the welded mesh. Marked as a change, the mesh
    // was sent to the GPU a second time the next frame, and Solari built and
    // prepared its acceleration structure twice (a validation error that
    // quits).
    for (id, mesh, ..) in taken {
        if let Some(slot) = meshes.get_mut_untracked(id) {
            *slot = mesh;
        }
    }
}

/// Welds `mesh`: each vertex once, its triangles through indices (16 bits
/// where the file's were and the vertices fit, else 32). Says whether it changed it. A mesh that is not a
/// triangle list, has morph targets or has no vertex to merge is left as it
/// is.
pub fn weld(mesh: &mut Mesh) -> bool {
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList || mesh.has_morph_targets() {
        return false;
    }
    let count = mesh.count_vertices();
    if count == 0 {
        return false;
    }
    let attributes: Vec<MeshVertexAttribute> =
        mesh.attributes().map(|(attribute, _)| attribute.clone()).collect();
    // Every attribute's bytes of a vertex, side by side: the vertex's key.
    // Tangents are the one exception: Bevy makes them at load where a glTF
    // has none (mikktspace, over the mesh as it is, a vertex for every
    // corner), and two corners that are one vertex then get tangents that
    // can differ in their last bits. A tangent is compared to 1/1024 in each
    // direction and by its handedness (the sign of w), so those come
    // together and the first one's is kept; tangents that really differ (the
    // two sides of a mirrored seam) stay apart.
    let mut stride = 0;
    let mut sizes = Vec::with_capacity(attributes.len());
    for attribute in &attributes {
        let Some(values) = mesh.attribute(attribute.id) else {
            return false;
        };
        if values.len() != count {
            return false;
        }
        let size = match values {
            VertexAttributeValues::Float32x4(_) if attribute.id == Mesh::ATTRIBUTE_TANGENT.id => 8,
            _ => values.get_bytes().len() / count,
        };
        sizes.push(size);
        stride += size;
    }
    let mut keys = vec![0u8; count * stride];
    let mut offset = 0;
    for (attribute, size) in attributes.iter().zip(&sizes) {
        match mesh.attribute(attribute.id) {
            Some(VertexAttributeValues::Float32x4(tangents))
                if attribute.id == Mesh::ATTRIBUTE_TANGENT.id =>
            {
                for (vertex, tangent) in tangents.iter().enumerate() {
                    let to = vertex * stride + offset;
                    keys[to..to + 8].copy_from_slice(&tangent_key(*tangent));
                }
            }
            values => {
                let bytes = values.map(|values| values.get_bytes()).unwrap_or(&[]);
                for vertex in 0..count {
                    let to = vertex * stride + offset;
                    keys[to..to + size].copy_from_slice(&bytes[vertex * size..(vertex + 1) * size]);
                }
            }
        }
        offset += size;
    }
    let mut first: StdHashMap<&[u8], u32> = StdHashMap::with_capacity(count);
    let mut remap = Vec::with_capacity(count);
    let mut kept: Vec<usize> = Vec::new();
    for vertex in 0..count {
        let key = &keys[vertex * stride..(vertex + 1) * stride];
        match first.entry(key) {
            Entry::Occupied(entry) => remap.push(*entry.get()),
            Entry::Vacant(entry) => {
                let index = kept.len() as u32;
                entry.insert(index);
                kept.push(vertex);
                remap.push(index);
            }
        }
    }
    if kept.len() == count {
        return false;
    }
    drop(first);
    drop(keys);

    // Every attribute gathered before anything changes: a kind of attribute
    // this does not know leaves the mesh as it was.
    let mut rebuilt = Vec::with_capacity(attributes.len());
    for attribute in attributes {
        let Some(values) = mesh.attribute(attribute.id).and_then(|values| gathered(values, &kept))
        else {
            return false;
        };
        rebuilt.push((attribute, values));
    }
    // The index width stays what the file had: 32-bit indices are what Solari
    // traces (bevy_solari's `is_mesh_raytracing_compatible`), and a mesh
    // narrowed here would be widened again for it (`solari::make_ready`) and
    // sent to the GPU a second time.
    let was_16_bit = matches!(mesh.indices(), Some(Indices::U16(_)));
    let indices: Vec<u32> = match mesh.indices() {
        Some(indices) => indices.iter().map(|index| remap[index]).collect(),
        None => remap,
    };
    for (attribute, values) in rebuilt {
        mesh.insert_attribute(attribute, values);
    }
    mesh.insert_indices(if was_16_bit && kept.len() <= u16::MAX as usize + 1 {
        Indices::U16(indices.into_iter().map(|index| index as u16).collect())
    } else {
        Indices::U32(indices)
    });
    true
}

/// Welds `mesh` as [`weld`] does, but for a mesh whose file had no tangents
/// (Bevy made them at load, with mikktspace over the mesh as it arrived, a
/// vertex for every corner): its tangents are left out of the comparison
/// and made again for the welded mesh, as mikktspace makes them for a mesh
/// whose corners share their vertices. Made over corners of their own they
/// differed enough between corners that are one vertex to keep most of them
/// apart. A mesh that cannot have them made (no normals or no texture
/// coordinates) is welded with its tangents compared, as [`weld`] does.
pub fn weld_remaking_tangents(mesh: &mut Mesh) -> bool {
    let can_make = mesh.contains_attribute(Mesh::ATTRIBUTE_NORMAL)
        && mesh.contains_attribute(Mesh::ATTRIBUTE_UV_0)
        && mesh.primitive_topology() == PrimitiveTopology::TriangleList;
    if !can_make {
        return weld(mesh);
    }
    let Some(tangents) = mesh.remove_attribute(Mesh::ATTRIBUTE_TANGENT) else {
        return weld(mesh);
    };
    if !weld(mesh) {
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        return false;
    }
    if let Err(error) = mesh.generate_tangents() {
        warn!("a welded mesh's tangents could not be made again ({error}); it has none");
    }
    true
}

/// A tangent as compared when welding: each direction to 1/1024, and its
/// handedness.
fn tangent_key(tangent: [f32; 4]) -> [u8; 8] {
    let step = |value: f32| ((value * 1024.0).round() as i16).to_le_bytes();
    let [x, y, z] = [step(tangent[0]), step(tangent[1]), step(tangent[2])];
    let hand: i16 = if tangent[3] < 0.0 { -1 } else { 1 };
    let w = hand.to_le_bytes();
    [x[0], x[1], y[0], y[1], z[0], z[1], w[0], w[1]]
}

/// `values` of the vertices `kept`, in that order.
fn gathered(values: &VertexAttributeValues, kept: &[usize]) -> Option<VertexAttributeValues> {
    macro_rules! gather {
        ($($variant:ident),* $(,)?) => {
            match values {
                $(VertexAttributeValues::$variant(list) => {
                    VertexAttributeValues::$variant(kept.iter().map(|&at| list[at]).collect())
                })*
                #[allow(unreachable_patterns)]
                _ => return None,
            }
        };
    }
    Some(gather!(
        Uint8, Uint8x2, Uint8x4, Sint8, Sint8x2, Sint8x4, Unorm8, Unorm8x2, Unorm8x4, Snorm8,
        Snorm8x2, Snorm8x4, Uint16, Uint16x2, Uint16x4, Sint16, Sint16x2, Sint16x4, Unorm16,
        Unorm16x2, Unorm16x4, Snorm16, Snorm16x2, Snorm16x4, Float16, Float16x2, Float16x4,
        Float32, Float32x2, Float32x3, Float32x4, Uint32, Uint32x2, Uint32x3, Uint32x4, Sint32,
        Sint32x2, Sint32x3, Sint32x4, Float64,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;

    /// A quad as two triangles with a vertex of their own at each corner.
    fn split_quad() -> Mesh {
        let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let order = [0, 1, 2, 0, 2, 3];
        let positions: Vec<[f32; 3]> = order.iter().map(|&at| corners[at]).collect();
        let uvs: Vec<[f32; 2]> = order
            .iter()
            .map(|&at| [corners[at][0], corners[at][1]])
            .collect();
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 6])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    }

    fn triangles(mesh: &Mesh) -> Vec<[[f32; 3]; 3]> {
        let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("no positions");
        };
        let order: Vec<usize> = match mesh.indices() {
            Some(indices) => indices.iter().collect(),
            None => (0..positions.len()).collect(),
        };
        order
            .chunks(3)
            .map(|tri| [positions[tri[0]], positions[tri[1]], positions[tri[2]]])
            .collect()
    }

    #[test]
    fn a_split_quad_keeps_four_vertices_and_draws_the_same() {
        let mut mesh = split_quad();
        let before = triangles(&mesh);
        assert!(weld(&mut mesh));
        assert_eq!(mesh.count_vertices(), 4);
        assert_eq!(triangles(&mesh), before);
    }

    /// The index width is the file's: 32-bit indices stay 32-bit (what
    /// Solari traces), 16-bit ones stay 16-bit.
    #[test]
    fn the_index_width_is_the_files() {
        let mut wide = split_quad();
        wide.insert_indices(Indices::U32((0..6).collect()));
        assert!(weld(&mut wide));
        assert!(matches!(wide.indices(), Some(Indices::U32(_))));
        let mut narrow = split_quad();
        narrow.insert_indices(Indices::U16((0..6).collect()));
        assert!(weld(&mut narrow));
        assert!(matches!(narrow.indices(), Some(Indices::U16(_))));
    }

    #[test]
    fn vertices_that_differ_in_any_attribute_stay_apart() {
        // A hard edge: the same corner with two normals.
        let mut mesh = split_quad();
        let mut normals = vec![[0.0f32, 0.0, 1.0]; 6];
        normals[3] = [0.0, 1.0, 0.0];
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        assert!(weld(&mut mesh));
        assert_eq!(mesh.count_vertices(), 5);
    }

    #[test]
    fn an_indexed_mesh_keeps_its_triangles() {
        let mut mesh = split_quad();
        mesh.insert_indices(Indices::U32(vec![5, 4, 3, 2, 1, 0]));
        let before = triangles(&mesh);
        assert!(weld(&mut mesh));
        assert_eq!(triangles(&mesh), before);
    }

    #[test]
    fn a_welded_mesh_is_left_as_it_is() {
        let mut mesh = split_quad();
        weld(&mut mesh);
        assert!(!weld(&mut mesh));
    }

    #[test]
    fn only_a_material_that_reads_the_second_uv_keeps_it() {
        let json = r#"{
            "asset": {"version": "2.0"},
            "images": [{"uri": "a.png"}],
            "textures": [{"source": 0}],
            "materials": [
                {"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}},
                {"occlusionTexture": {"index": 0, "texCoord": 1}},
                {"extensions": {"KHR_materials_clearcoat": {"clearcoatTexture": {"index": 0, "texCoord": 1}}}}
            ]
        }"#;
        let gltf = gltf::Gltf::from_slice(json.as_bytes()).unwrap();
        let reads: Vec<bool> = gltf.materials().map(|m| material_reads_second_uv(&m)).collect();
        assert_eq!(reads, vec![false, true, true]);
    }

    #[test]
    fn tangents_that_differ_in_their_last_bits_come_together() {
        // As Bevy's mikktspace leaves an unwelded mesh: one corner, two
        // tangents a rounding apart.
        let mut mesh = split_quad();
        let mut tangents = vec![[1.0f32, 0.0, 0.0, 1.0]; 6];
        tangents[3] = [1.0 - 1e-6, 1e-7, 0.0, 1.0];
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        assert!(weld(&mut mesh));
        assert_eq!(mesh.count_vertices(), 4);
    }

    #[test]
    fn tangents_of_another_handedness_stay_apart() {
        // A mirrored seam: the same corner, its tangent frame flipped.
        let mut mesh = split_quad();
        let mut tangents = vec![[1.0f32, 0.0, 0.0, 1.0]; 6];
        tangents[3] = [1.0, 0.0, 0.0, -1.0];
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        assert!(weld(&mut mesh));
        assert_eq!(mesh.count_vertices(), 5);
    }

    #[test]
    fn tangents_made_at_load_are_made_again_for_the_welded_mesh() {
        // Tangents far apart between corners that are one vertex, as made over
        // corners of their own: left out, the corners come together, and the
        // welded mesh has tangents again, one a vertex.
        let mut mesh = split_quad();
        let tangents: Vec<[f32; 4]> = (0..6)
            .map(|corner| [1.0, corner as f32 * 0.1, 0.0, 1.0])
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        assert!(weld_remaking_tangents(&mut mesh));
        assert_eq!(mesh.count_vertices(), 4);
        let Some(VertexAttributeValues::Float32x4(made)) = mesh.attribute(Mesh::ATTRIBUTE_TANGENT)
        else {
            panic!("no tangents");
        };
        assert_eq!(made.len(), 4);
        // Along the quad's U, which is world X.
        assert!(made.iter().all(|tangent| tangent[0] > 0.99));
    }
}
