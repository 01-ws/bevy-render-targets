#!/usr/bin/env node
// Prepares the qian-o/GLTF-Assets Bistro conversion for Bevy 0.20.
//
// The source glTF uses KHR_texture_basisu (Bevy's glTF loader does not yet
// understand the extension syntax) and stores the packed Specular map in the
// KHR_materials_specular slot. Bevy wants core texture sources and a
// metallicRoughnessTexture. This script rewrites the glTF in place and keeps a
// one-time .original.gltf backup.

const fs = require("fs");
const path = require("path");

const root = path.resolve(__dirname, "..");
const assetDir = path.join(root, "assets", "bistro");
const names = ["BistroExterior", "BistroInterior_Wine"];

const attribution =
  "Amazon Lumberyard Bistro, Open Research Content Archive (ORCA), " +
  "Amazon Lumberyard, 2017, CC BY 4.0. glTF/KTX2 conversion by qian-o/GLTF-Assets.";

// Flat 1x1 PNGs used for the tiny normal maps. BC7 requires dimensions that are
// multiples of 4, so these two-tone textures cannot stay compressed.
const flatNormalPng = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAAXNSR0IArs4c6QAAAARnQU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAAANSURBVBhXY2ho+P8fAAaCAv+ce/dzAAAAAElFTkSuQmCC",
  "base64",
);
const flatWhitePng = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAAXNSR0IArs4c6QAAAARnQU1BAACxjwv8YQUAAAAJcEhZcwAADsMAAA7DAcdvqGQAAAANSURBVBhXY/j///9/AAn7A/0FQ0XKAAAAAElFTkSuQmCC",
  "base64",
);

for (const name of names) {
  const file = path.join(assetDir, `${name}.gltf`);
  if (!fs.existsSync(file)) {
    console.warn(`skip: ${file} not found`);
    continue;
  }

  const original = `${file}.original`;
  if (!fs.existsSync(original)) {
    fs.copyFileSync(file, original);
  }

  const gltf = JSON.parse(fs.readFileSync(file, "utf8"));

  // 1. Remove the KHR_texture_basisu extension syntax. The textures already
  //    carry a core `source`, and Bevy can load the referenced KTX2 image.
  for (const texture of gltf.textures || []) {
    if (!texture.extensions) continue;
    const basisu = texture.extensions.KHR_texture_basisu;
    if (basisu) {
      if (texture.source === undefined) texture.source = basisu.source;
      delete texture.extensions.KHR_texture_basisu;
    }
    if (Object.keys(texture.extensions).length === 0) delete texture.extensions;
  }

  const removeExtension = (extension) => {
    gltf.extensionsUsed = (gltf.extensionsUsed || []).filter((e) => e !== extension);
    gltf.extensionsRequired = (gltf.extensionsRequired || []).filter(
      (e) => e !== extension,
    );
  };
  removeExtension("KHR_texture_basisu");

  // 1b. Replace sub-4x4 KTX2 images with 1x1 PNGs. wgpu rejects BC7 textures
  //     whose width or height is not a multiple of the 4x4 block size.
  let tinyFixed = 0;
  for (const image of gltf.images || []) {
    if (!image.uri || !image.uri.endsWith(".ktx2")) continue;
    const file = path.join(assetDir, ...image.uri.split("/"));
    if (!fs.existsSync(file)) continue;
    const bytes = fs.readFileSync(file);
    if (bytes.length < 28) continue;
    const width = bytes.readUInt32LE(20);
    const height = bytes.readUInt32LE(24);
    if (width < 4 || height < 4) {
      image.uri = /normal/i.test(image.uri)
        ? "Textures/FlatNormal.png"
        : "Textures/FlatWhite.png";
      tinyFixed += 1;
    }
  }
  fs.writeFileSync(path.join(assetDir, "Textures", "FlatNormal.png"), flatNormalPng);
  fs.writeFileSync(path.join(assetDir, "Textures", "FlatWhite.png"), flatWhitePng);

  // 2. The packed Specular texture is R=occlusion, G=roughness, B=metalness.
  //    Bevy's glTF loader reads that as KHR_materials_specular (wrong slot), so
  //    move it to pbrMetallicRoughness.metallicRoughnessTexture instead.
  let movedSpecular = 0;
  for (const material of gltf.materials || []) {
    const specular = material.extensions?.KHR_materials_specular;
    if (!specular) continue;

    const pbr = (material.pbrMetallicRoughness ??= {});
    if (specular.specularTexture) {
      if (!pbr.metallicRoughnessTexture) {
        pbr.metallicRoughnessTexture = specular.specularTexture;
      }
      pbr.metallicFactor = 1.0;
      pbr.roughnessFactor = 1.0;
      movedSpecular += 1;
    }
    delete specular.specularTexture;
    delete specular.specularColorTexture;
    delete material.extensions.KHR_materials_specular;
    if (
      material.extensions &&
      Object.keys(material.extensions).length === 0
    ) {
      delete material.extensions;
    }
  }
  if (!(gltf.materials || []).some((m) => m.extensions?.KHR_materials_specular)) {
    removeExtension("KHR_materials_specular");
  }

  gltf.asset ??= { version: "2.0" };
  gltf.asset.copyright = attribution;

  // 3. Repair the electrical boxes' normals and tangents (geometry, in the
  //    .bin). In seven of the eight `ElectricBox` meshes the positions were
  //    turned and the normals and tangents were not: most normals lie at about
  //    90 degrees to their surface, some point into the box. The lighting
  //    showed the sky on a rusty box, and screen-space AO took the box for a
  //    hollow (CORTAO drew it nearly black).
  const repaired = repairNormals(gltf, "ElectricBox");

  fs.writeFileSync(file, JSON.stringify(gltf, null, 2) + "\n");
  console.log(
    `${name}: ${gltf.textures?.length ?? 0} textures, ` +
      `${gltf.materials?.length ?? 0} materials, ` +
      `${movedSpecular} specular maps moved to metallicRoughness, ` +
      `${tinyFixed} tiny KTX2 images replaced with PNG, ` +
      `${repaired} ElectricBox meshes given their normals back`,
  );
}

// Rebuilds the normals and tangents of the primitives of `materialName` whose
// normals do not follow their own triangles. A normal is the area-weighted sum
// of the faces around its vertex (the vertex splits the mesh has are kept), a
// tangent comes from the UVs, with the handedness glTF's downward V gives.
// That is how the correct copies are built: the rebuild has to reproduce one
// of them exactly, or nothing is written. Positions, UVs and indices are not
// touched, and data that is already right stays as it is, so this can run
// again. Returns the number of primitives written.
function repairNormals(gltf, materialName) {
  const buffer = gltf.buffers?.[0];
  if (!buffer?.uri) return 0;
  const binFile = path.join(assetDir, buffer.uri);
  if (!fs.existsSync(binFile)) return 0;
  const bin = fs.readFileSync(binFile);

  const layout = (index) => {
    const accessor = gltf.accessors[index];
    const view = gltf.bufferViews[accessor.bufferView];
    const n = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4 }[accessor.type];
    const size = { 5126: 4, 5125: 4, 5123: 2, 5121: 1 }[accessor.componentType];
    return {
      accessor,
      n,
      size,
      offset: (view.byteOffset || 0) + (accessor.byteOffset || 0),
      stride: view.byteStride || n * size,
    };
  };
  const read = (index) => {
    const { accessor, n, size, offset, stride } = layout(index);
    const type = accessor.componentType;
    const rows = [];
    for (let k = 0; k < accessor.count; k++) {
      const row = [];
      for (let c = 0; c < n; c++) {
        const at = offset + k * stride + c * size;
        row.push(
          type === 5126 ? bin.readFloatLE(at)
            : type === 5125 ? bin.readUInt32LE(at)
            : type === 5123 ? bin.readUInt16LE(at)
            : bin.readUInt8(at),
        );
      }
      rows.push(row);
    }
    return rows;
  };
  const writeFloats = (index, rows) => {
    const { accessor, n, size, offset, stride } = layout(index);
    if (accessor.componentType !== 5126) throw new Error(`accessor ${index} is not float`);
    rows.forEach((row, k) =>
      row.slice(0, n).forEach((x, c) => bin.writeFloatLE(x, offset + k * stride + c * size)),
    );
  };

  const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const add = (a, b) => a.map((x, j) => x + b[j]);
  const scale = (a, s) => a.map((x) => x * s);
  const cross = (a, b) => [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ];
  const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  const unit = (a) => {
    const length = Math.hypot(a[0], a[1], a[2]) || 1;
    return a.map((x) => x / length);
  };

  const rebuild = (positions, uvs, indices) => {
    const normals = positions.map(() => [0, 0, 0]);
    const tangents = positions.map(() => [0, 0, 0]);
    const bitangents = positions.map(() => [0, 0, 0]);
    for (let k = 0; k < indices.length; k += 3) {
      const [a, b, c] = [indices[k], indices[k + 1], indices[k + 2]];
      const e1 = sub(positions[b], positions[a]);
      const e2 = sub(positions[c], positions[a]);
      const face = cross(e1, e2); // twice the area: area-weighted
      const du1 = uvs[b][0] - uvs[a][0], dv1 = uvs[b][1] - uvs[a][1];
      const du2 = uvs[c][0] - uvs[a][0], dv2 = uvs[c][1] - uvs[a][1];
      const det = du1 * dv2 - du2 * dv1;
      const r = Math.abs(det) > 1e-12 ? 1 / det : 0;
      const tangent = scale(sub(scale(e1, dv2), scale(e2, dv1)), r);
      const bitangent = scale(sub(scale(e2, du1), scale(e1, du2)), r);
      for (const v of [a, b, c]) {
        normals[v] = add(normals[v], face);
        tangents[v] = add(tangents[v], tangent);
        bitangents[v] = add(bitangents[v], bitangent);
      }
    }
    const n = normals.map(unit);
    const t = tangents.map((tangent, v) => {
      const along = unit(sub(tangent, scale(n[v], dot(n[v], tangent))));
      // glTF's V runs down the image: the UV bitangent is the negative of
      // cross(N, T) * w for a right-handed frame.
      return [...along, dot(cross(n[v], along), bitangents[v]) < 0 ? 1 : -1];
    });
    return { n, t };
  };

  const primitives = [];
  for (const mesh of gltf.meshes || []) {
    for (const primitive of mesh.primitives || []) {
      const attributes = primitive.attributes || {};
      if (
        gltf.materials?.[primitive.material]?.name !== materialName ||
        primitive.indices === undefined ||
        [attributes.POSITION, attributes.NORMAL, attributes.TANGENT, attributes.TEXCOORD_0].includes(
          undefined,
        )
      ) {
        continue;
      }
      const positions = read(attributes.POSITION);
      const authoredNormals = read(attributes.NORMAL);
      const authoredTangents = read(attributes.TANGENT);
      const indices = read(primitive.indices).map((row) => row[0]);
      const { n, t } = rebuild(positions, read(attributes.TEXCOORD_0), indices);
      const normalsKept = n.filter((v, k) => dot(unit(authoredNormals[k]), v) > 0.95).length;
      const tangentsKept = t.filter(
        (v, k) =>
          dot(unit(authoredTangents[k].slice(0, 3)), v.slice(0, 3)) > 0.95 &&
          authoredTangents[k][3] * v[3] > 0,
      ).length;
      primitives.push({
        attributes,
        n,
        t,
        right: normalsKept === n.length && tangentsKept === t.length,
        normalsRight: normalsKept / n.length,
      });
    }
  }
  if (primitives.length === 0) return 0;
  if (!primitives.some((p) => p.right)) {
    console.warn(`${materialName}: no copy is reproduced by the rebuild; its normals are left alone`);
    return 0;
  }

  // Normals and tangents of different primitives are never shared here, but
  // check rather than assume.
  const users = new Map();
  for (const mesh of gltf.meshes || []) {
    for (const primitive of mesh.primitives || []) {
      for (const key of ["NORMAL", "TANGENT"]) {
        const index = primitive.attributes?.[key];
        if (index !== undefined) users.set(index, (users.get(index) || 0) + 1);
      }
    }
  }

  let written = 0;
  for (const p of primitives) {
    // Normal maps and smoothing can move an authored normal a little; a copy
    // most of whose normals follow its faces is taken as correct.
    if (p.right || p.normalsRight > 0.9) continue;
    if (users.get(p.attributes.NORMAL) > 1 || users.get(p.attributes.TANGENT) > 1) {
      console.warn(`${materialName}: normals shared with another mesh; left alone`);
      continue;
    }
    writeFloats(p.attributes.NORMAL, p.n);
    writeFloats(p.attributes.TANGENT, p.t);
    written += 1;
  }
  if (written > 0) fs.writeFileSync(binFile, bin);
  return written;
}
