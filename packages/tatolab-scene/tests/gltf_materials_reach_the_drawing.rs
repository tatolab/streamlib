// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF material's factors, alpha mode and textures come into the stage as glTF defines them:
//! an image a .glb carries in its binary chunk is read back from the scratch folder, a normal
//! map's scale and an occlusion map's strength reach the texture's scale and bias, an opaque
//! material stays opaque whatever its alpha, a blended one takes its opacity from the base
//! color's alpha and fades all of its light by it, a sampler's wrap modes reach each read, an
//! image beside a .gltf is found by its escaped name, and a material's extensions reach the
//! surface: its clearcoat, index of refraction, specular reflection and transmission. A volume's
//! thickness is read from its texture, and each texture, the extensions' too, at the set of
//! coordinates it names, placed as `KHR_texture_transform` says.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use _native::scene_drawing::{
    DrawnMaterial, MaterialInput, OpacityMode, SceneDrawing, TextureChannel, TextureRead,
    TextureWrap,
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

/// A .gltf in `folder` of one triangle with three sets of texture coordinates, a third of it apart
/// from one another, drawn with `material`, whose texture 0 is an image beside the file.
fn gltf_of_three_sets(folder: &Path, material: &str) -> PathBuf {
    std::fs::write(folder.join("image.png"), a_green_over_white_png()).unwrap();
    let buffer = little_endian(&[
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, // where its corners are
        0.0, 0.0, 1.0, 0.0, 0.0, 1.0, // set 0
        0.25, 0.25, 0.5, 0.25, 0.25, 0.5, // set 1
        0.75, 0.0, 1.0, 0.0, 0.75, 1.0, // set 2
    ]);
    std::fs::write(folder.join("shard.bin"), &buffer).unwrap();
    let source = folder.join("shard.gltf");
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
"extensionsUsed":["KHR_texture_transform"],"extensionsRequired":["KHR_texture_transform"],
"nodes":[{"name":"Shard","mesh":0}],
"meshes":[{"primitives":[
  {"attributes":{"POSITION":0,"TEXCOORD_0":1,"TEXCOORD_1":2,"TEXCOORD_2":3},"material":0}]}],
"materials":[THE_MATERIAL],
"textures":[{"source":0}],
"images":[{"uri":"image.png"}],
"accessors":[
  {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
  {"bufferView":0,"byteOffset":36,"componentType":5126,"count":3,"type":"VEC2"},
  {"bufferView":0,"byteOffset":60,"componentType":5126,"count":3,"type":"VEC2"},
  {"bufferView":0,"byteOffset":84,"componentType":5126,"count":3,"type":"VEC2"}],
"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":108}],
"buffers":[{"byteLength":108,"uri":"shard.bin"}]}"#;
    std::fs::write(&source, json.replace("THE_MATERIAL", material)).unwrap();
    source
}

fn drawing_of_three_sets(material: &str) -> SceneDrawing {
    let folder = tempfile::tempdir().unwrap();
    let source = gltf_of_three_sets(folder.path(), material);
    drawing_of(&source, &folder.path().join("scratch"))
}

fn texture_of<Value: std::fmt::Debug>(input: &MaterialInput<Value>) -> &TextureRead {
    let MaterialInput::Texture(read) = input else {
        panic!("not textured: {input:?}");
    };
    read
}

/// Where the corner of `drawing`'s one mesh at `corner` reads `read`, in glTF's own coordinates.
fn read_in_gltf(drawing: &SceneDrawing, read: &TextureRead, corner: usize) -> [f32; 2] {
    let mesh = &drawing.meshes[0];
    let set = if read.coordinates.of_the_second_set {
        mesh.second_texture_coordinates.as_ref().unwrap()
    } else {
        &mesh.texture_coordinates
    };
    let [s, t] = read
        .coordinates
        .placement
        .unwrap_or_default()
        .of(set[corner]);
    [s, 1.0 - t]
}

fn assert_near(read: [f32; 2], expected: [f32; 2]) {
    assert!(
        (0..2).all(|axis| (read[axis] - expected[axis]).abs() < 1e-6),
        "{read:?} is not {expected:?}"
    );
}

#[test]
fn a_volumes_thickness_is_read_from_its_textures_green_times_its_factor() {
    let drawing = drawing_of_material(
        r#"{"extensions":{"KHR_materials_transmission":{"transmissionFactor":1},
"KHR_materials_volume":{"thicknessFactor":0.5,"thicknessTexture":{"index":0}}}}"#,
    );

    let gltf = drawing.materials[0].gltf_pbr().unwrap();
    let transmitting = gltf.transmitting.as_ref().expect("it transmits light");
    let thickness = texture_of(&transmitting.thickness);
    assert_eq!(thickness.channel, TextureChannel::G);
    assert_eq!((thickness.scale[1], thickness.bias[1]), (0.5, 0.0));
    assert!(!thickness.srgb);
}

#[test]
fn each_texture_is_read_at_the_set_of_coordinates_it_names() {
    let drawing = drawing_of_three_sets(
        r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},
"metallicRoughnessTexture":{"index":0,"texCoord":1}},
"extensions":{"KHR_materials_clearcoat":{"clearcoatFactor":1,"clearcoatTexture":{"index":0,"texCoord":1}}}}"#,
    );

    let material = &drawing.materials[0];
    assert!(drawing.unreadable_textures.is_empty());
    assert_eq!(material.texture_coordinates_primvar, "st");
    assert_eq!(
        material.second_texture_coordinates_primvar.as_deref(),
        Some("st1")
    );
    let base_color = texture_of(&material.base_color);
    assert_near(read_in_gltf(&drawing, base_color, 1), [1.0, 0.0]);
    for read in [&material.roughness, &material.specular.clearcoat].map(texture_of) {
        assert_near(read_in_gltf(&drawing, read, 1), [0.5, 0.25]);
        assert_near(read_in_gltf(&drawing, read, 2), [0.25, 0.5]);
    }
}

#[test]
fn each_texture_is_scaled_turned_and_moved_as_its_own_transform_says() {
    // A core texture, the two whose infos the crate reads apart, and an extension's.
    let drawing = drawing_of_three_sets(
        r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0,
"extensions":{"KHR_texture_transform":{"offset":[0.25,0.125],"scale":[2,4]}}}},
"normalTexture":{"index":0,"extensions":{"KHR_texture_transform":{"rotation":1.5707964}}},
"occlusionTexture":{"index":0,"extensions":{"KHR_texture_transform":{"scale":[0.5,0.5]}}},
"extensions":{"KHR_materials_transmission":{"transmissionFactor":1,
"transmissionTexture":{"index":0,"texCoord":0,
"extensions":{"KHR_texture_transform":{"texCoord":1,"offset":[0.5,0]}}}}}}"#,
    );

    let material = &drawing.materials[0];
    assert_near(
        read_in_gltf(&drawing, texture_of(&material.base_color), 2),
        [0.25, 4.125],
    );
    // A turn of a quarter takes u to down the image, as the extension's own matrix does.
    let normal = material.normal.as_ref().unwrap();
    assert_near(read_in_gltf(&drawing, normal, 1), [0.0, -1.0]);
    assert_near(read_in_gltf(&drawing, normal, 2), [1.0, 0.0]);
    let occlusion = material.occlusion.as_ref().unwrap();
    assert_near(read_in_gltf(&drawing, occlusion, 2), [0.0, 0.5]);
    // The transform's own set takes the place of the texture's.
    assert_near(
        read_in_gltf(&drawing, texture_of(&material.opacity), 1),
        [1.0, 0.25],
    );
}

#[test]
fn the_tangents_a_file_leaves_out_run_along_its_normal_map_as_it_is_turned() {
    let drawing = drawing_of_three_sets(
        r#"{"normalTexture":{"index":0,"extensions":{"KHR_texture_transform":{"rotation":1.5707964}}}}"#,
    );

    // Turned so, the image's u runs up the surface's own v, which runs along +Y.
    let [x, y, z, _] = drawing.meshes[0].tangents[0];
    assert!(
        x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6 && z == 0.0,
        "{x} {y} {z}"
    );
}

#[test]
fn a_texture_at_a_third_set_of_coordinates_is_named_and_its_input_keeps_its_value() {
    let drawing = drawing_of_three_sets(
        r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},
"metallicFactor":0.5,"roughnessFactor":0.25,
"metallicRoughnessTexture":{"index":0,"texCoord":2}},"extensions":{"KHR_materials_specular":{
"specularTexture":{"index":0,"texCoord":1}}},"emissiveFactor":[1,1,1],
"emissiveTexture":{"index":0,"texCoord":2}}"#,
    );

    let material = &drawing.materials[0];
    assert_eq!(material.metallic, MaterialInput::Value(0.5));
    assert_eq!(material.roughness, MaterialInput::Value(0.25));
    assert_eq!(
        material.emissive,
        MaterialInput::Value([0.0; 3]),
        "a light whose image is not read does not shine from the whole surface"
    );
    let [unreadable] = drawing.unreadable_textures.as_slice() else {
        panic!("{:?}", drawing.unreadable_textures);
    };
    assert!(
        unreadable.reason.contains("sets of texture coordinates"),
        "{unreadable:?}"
    );
}
