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

  fs.writeFileSync(file, JSON.stringify(gltf, null, 2) + "\n");
  console.log(
    `${name}: ${gltf.textures?.length ?? 0} textures, ` +
      `${gltf.materials?.length ?? 0} materials, ` +
      `${movedSpecular} specular maps moved to metallicRoughness, ` +
      `${tinyFixed} tiny KTX2 images replaced with PNG`,
  );
}
