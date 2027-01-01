// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF material's factors, alpha mode and textures come into the stage as glTF defines them:
//! an image a .glb carries in its binary chunk is read back from the scratch folder, a normal
//! map's scale and an occlusion map's strength reach the texture's scale and bias, an opaque
//! material stays opaque whatever its alpha, a blended one takes its opacity from the base
//! color's alpha and fades all of its light by it, a sampler's wrap modes reach each read, an
//! image beside a .gltf is found by its escaped name, and a material's extensions reach the
//! surface: its clearcoat, index of refraction, specular reflection and transmission.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use _native::scene_drawing::{
    DrawnMaterial, MaterialInput, OpacityMode, SceneDrawing, TextureChannel, TextureWrap,
};
use _native::scene_stage::SceneStage;

/// A 1×2 image: a green pixel over a half-transparent white one.
fn a_green_over_white_png() -> Vec<u8> {
    let image = image::RgbaImage::from_raw(1, 2, vec![0, 255, 0, 255, 255, 255, 255, 128]).unwrap();
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

fn little_endian(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// `json` and `binary` as a .glb.
fn glb(json: &str, binary: &[u8]) -> Vec<u8> {
    let mut json = json.as_bytes().to_vec();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut binary = binary.to_vec();
    while !binary.len().is_multiple_of(4) {
        binary.push(0);
    }
    let total = 12 + 8 + json.len() + 8 + binary.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(binary.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&binary);
    glb
}

/// A .glb of two triangles: the first with an opaque material whose base color factor's alpha
/// is a half, a normal map scaled by a half and an occlusion map at a quarter strength; the
/// second with a blended material whose base color is textured. Every texture reads the one
/// image, which lives in the binary chunk.
fn two_materials_glb() -> Vec<u8> {
    let positions = little_endian(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let coordinates = little_endian(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let png = a_green_over_white_png();
    let binary = [positions.as_slice(), &coordinates, &png].concat();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"Pair","mesh":0}}],
"meshes":[{{"primitives":[
  {{"attributes":{{"POSITION":0,"TEXCOORD_0":1}},"material":0}},
  {{"attributes":{{"POSITION":0,"TEXCOORD_0":1}},"material":1}}
]}}],
"materials":[
  {{"pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,0.5]}},
    "normalTexture":{{"index":0,"scale":0.5}},
    "occlusionTexture":{{"index":0,"strength":0.25}}}},
  {{"alphaMode":"BLEND","pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}
],
"samplers":[{{"wrapS":33071,"wrapT":33648}}],
"textures":[{{"source":0,"sampler":0}}],
"images":[{{"bufferView":2,"mimeType":"image/png"}}],
"accessors":[
  {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},
  {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC2"}}
],
"bufferViews":[
  {{"buffer":0,"byteOffset":0,"byteLength":36}},
  {{"buffer":0,"byteOffset":36,"byteLength":24}},
  {{"buffer":0,"byteOffset":60,"byteLength":{png_length}}}
],
"buffers":[{{"byteLength":{length}}}]}}"#,
        png_length = png.len(),
        length = binary.len()
    );
    glb(&json, &binary)
}

fn drawing_of(source: &Path, scratch: &Path) -> SceneDrawing {
    SceneStage::open(source, "", scratch)
        .unwrap()
        .drawing()
        .unwrap()
}

fn material_of<'drawing>(drawing: &'drawing SceneDrawing, mesh: &str) -> &'drawing DrawnMaterial {
    let mesh = drawing
        .meshes
        .iter()
        .find(|drawn| drawn.path == mesh)
        .unwrap_or_else(|| panic!("no mesh {mesh} in {:?}", drawing.meshes));
    &drawing.materials[mesh.material.unwrap()]
}

#[test]
fn a_glb_image_is_read_back_from_the_scratch_folder_and_each_factor_maps_as_gltf_defines() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("pair.glb");
    std::fs::write(&source, two_materials_glb()).unwrap();
    let scratch = folder.path().join("scratch");

    let drawing = drawing_of(&source, &scratch);

    assert_eq!(drawing.textures.len(), 1, "{:?}", drawing.textures);
    let texture = &drawing.textures[0];
    // The stage reads its layers from the scratch folder with every link resolved, as macOS's
    // temporary folder under `/var`, a link to `/private/var`, has.
    assert!(
        Path::new(&texture.path).starts_with(scratch.canonicalize().unwrap()),
        "{} is not under the scratch folder",
        texture.path
    );
    assert_eq!((texture.width, texture.height), (1, 2));
    assert_eq!(
        texture.texels.as_rgba8().expect("eight-bit texels"),
        [0, 255, 0, 255, 255, 255, 255, 128]
    );
    assert!(drawing.unreadable_textures.is_empty());

    let opaque = material_of(&drawing, "/Scene/Pair/Mesh_0");
    // glTF ignores an opaque material's alpha.
    assert_eq!(opaque.opacity, MaterialInput::Value(1.0));
    assert_eq!(opaque.opacity_threshold, 0.0);
    // glTF's normal is `(texel * 2 - 1) * (scale, scale, 1)`: a flat texel of a half stays 0.
    let normal = opaque.normal.as_ref().expect("the normal map");
    assert_eq!(normal.channel, TextureChannel::Rgb);
    assert!(!normal.srgb);
    assert_eq!(normal.scale, [1.0, 1.0, 2.0, 1.0]);
    assert_eq!(normal.bias, [-0.5, -0.5, -1.0, 0.0]);
    // The sampler clamps along S (33071) and mirrors along T (33648).
    assert_eq!(normal.wrap, [TextureWrap::Clamp, TextureWrap::Mirror]);
    // glTF's occlusion is `1 + strength * (texel - 1)`: a texel of 0 still lets most light in.
    let occlusion = opaque.occlusion.as_ref().expect("the occlusion map");
    assert_eq!(occlusion.channel, TextureChannel::R);
    assert_eq!(occlusion.scale[0], 0.25);
    assert_eq!(occlusion.bias[0], 0.75);

    let blended = material_of(&drawing, "/Scene/Pair/Mesh_1");
    let MaterialInput::Texture(opacity) = &blended.opacity else {
        panic!("the blended material's opacity is not textured: {blended:?}");
    };
    assert_eq!(opacity.channel, TextureChannel::A);
    assert_eq!(opacity.texture, 0);
    assert_eq!(blended.opacity_mode, OpacityMode::Presence);
    assert_eq!(opaque.opacity_mode, OpacityMode::Transparent);
}

#[test]
fn an_image_beside_a_gltf_is_found_by_its_escaped_name_and_a_missing_one_is_reported() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("base color.png"),
        a_green_over_white_png(),
    )
    .unwrap();
    let buffer = [
        little_endian(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        little_endian(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
    ]
    .concat();
    std::fs::write(folder.path().join("shard.bin"), &buffer).unwrap();
    let source = folder.path().join("shard.gltf");
    std::fs::write(
        &source,
        r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
"nodes":[{"name":"Shard","mesh":0}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"material":0}]}],
"materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}},
  "emissiveTexture":{"index":1},"emissiveFactor":[1,1,1]}],
"textures":[{"source":0},{"source":1}],
"images":[{"uri":"base%20color.png"},{"uri":"missing.png"}],
"accessors":[
  {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
  {"bufferView":1,"componentType":5126,"count":3,"type":"VEC2"}
],
"bufferViews":[
  {"buffer":0,"byteOffset":0,"byteLength":36},
  {"buffer":0,"byteOffset":36,"byteLength":24}
],
"buffers":[{"byteLength":60,"uri":"shard.bin"}]}"#,
    )
    .unwrap();

    let drawing = drawing_of(&source, &folder.path().join("scratch"));

    let material = material_of(&drawing, "/Scene/Shard/Mesh_0");
    let MaterialInput::Texture(base_color) = &material.base_color else {
        panic!("the base color is not textured: {material:?}");
    };
    assert!(
        drawing.textures[base_color.texture]
            .path
            .ends_with("base color.png")
    );
    assert_eq!(drawing.unreadable_textures.len(), 1, "{drawing:?}");
    assert!(drawing.unreadable_textures[0].path.ends_with("missing.png"));
    assert!(
        drawing.unreadable_textures[0]
            .reason
            .contains("its file cannot be read"),
        "{drawing:?}"
    );
    assert_eq!(material.emissive, MaterialInput::Value([0.0; 3]));
}

/// A .gltf in `folder` of one triangle of `material`, whose texture 0 is an image beside the file.
fn gltf_of_material(folder: &Path, material: &str) -> PathBuf {
    std::fs::write(folder.join("image.png"), a_green_over_white_png()).unwrap();
    let buffer = little_endian(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    std::fs::write(folder.join("shard.bin"), &buffer).unwrap();
    let source = folder.join("shard.gltf");
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
"nodes":[{"name":"Shard","mesh":0}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0},"material":0}]}],
"materials":[THE_MATERIAL],
"textures":[{"source":0}],
"images":[{"uri":"image.png"}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36}],
"buffers":[{"byteLength":36,"uri":"shard.bin"}]}"#;
    std::fs::write(&source, json.replace("THE_MATERIAL", material)).unwrap();
    source
}

fn drawing_of_material(material: &str) -> SceneDrawing {
    let folder = tempfile::tempdir().unwrap();
    let source = gltf_of_material(folder.path(), material);
    drawing_of(&source, &folder.path().join("scratch"))
}

#[test]
fn a_clearcoat_an_index_of_refraction_and_an_emissive_strength_reach_the_surface() {
    let drawing = drawing_of_material(
        r#"{"emissiveFactor":[1,0.5,0],"extensions":{
"KHR_materials_clearcoat":{"clearcoatFactor":0.5,"clearcoatTexture":{"index":0},"clearcoatRoughnessFactor":0.25},
"KHR_materials_ior":{"ior":2.0},
"KHR_materials_specular":{"specularColorFactor":[1,0.5,0.25]},
"KHR_materials_emissive_strength":{"emissiveStrength":3}}}"#,
    );

    let material = &drawing.materials[0];
    let MaterialInput::Texture(clearcoat) = &material.specular.clearcoat else {
        panic!("the clearcoat is not textured: {material:?}");
    };
    assert_eq!(clearcoat.channel, TextureChannel::R);
    assert_eq!(clearcoat.scale[0], 0.5);
    assert_eq!(
        material.specular.clearcoat_roughness,
        MaterialInput::Value(0.25)
    );
    assert_eq!(material.specular.ior, MaterialInput::Value(2.0));
    assert_eq!(material.emissive, MaterialInput::Value([3.0, 1.5, 0.0]));
    let gltf = material.gltf_pbr().expect("a glTF surface");
    assert_eq!(gltf.specular, MaterialInput::Value(1.0));
    assert_eq!(gltf.specular_color, MaterialInput::Value([1.0, 0.5, 0.25]));
    assert!(gltf.transmitting.is_none());
}

#[test]
fn a_surface_that_transmits_light_is_opaque_by_the_share_that_does_not_pass_and_keeps_its_alpha() {
    let drawing = drawing_of_material(
        r#"{"alphaMode":"BLEND","pbrMetallicRoughness":{"baseColorFactor":[1,1,1,0.5]},"extensions":{
"KHR_materials_transmission":{"transmissionFactor":0.75},
"KHR_materials_volume":{"thicknessFactor":0.125}}}"#,
    );

    let material = &drawing.materials[0];
    assert_eq!(material.opacity, MaterialInput::Value(0.25));
    assert_eq!(material.opacity_mode, OpacityMode::Transparent);
    let transmitting = material.gltf_pbr().unwrap().transmitting.as_ref().unwrap();
    assert_eq!(transmitting.alpha, MaterialInput::Value(0.5));
    assert_eq!(transmitting.alpha_cutoff, 0.0);
    assert_eq!(transmitting.thickness, MaterialInput::Value(0.125));
}

#[test]
fn a_clearcoat_naming_a_texture_the_file_lacks_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let source = gltf_of_material(
        folder.path(),
        r#"{"extensions":{"KHR_materials_clearcoat":{"clearcoatFactor":1,"clearcoatTexture":{"index":4}}}}"#,
    );

    let refused = SceneStage::open(&source, "", &folder.path().join("scratch"))
        .err()
        .expect("the file is refused");

    assert!(
        refused.to_string().contains("clearcoatTexture"),
        "{refused}"
    );
}
