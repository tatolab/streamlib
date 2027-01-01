// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage hands on what a renderer draws: a glTF file's textured
//! metallic-roughness material, its light and its camera, a .usdz's Preview Surface reading a
//! texture inside the package, and a moved prim followed after the override layer is replaced.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use _native::scene_drawing::{
    DrawnLightKind, DrawnMesh, MaterialInput, SceneDrawing, TextureChannel, TextureWrap, UpAxis,
};
use _native::scene_refusal::SceneRefusal;
use _native::scene_stage::SceneStage;
use base64::Engine as _;
use openusd::gf;

/// Where the origin of a prim's space lands under `world`.
fn origin_under(world: gf::Mat4d) -> [f64; 3] {
    let origin = world.transform(gf::Vec3d::from([0.0; 3]));
    [origin.x, origin.y, origin.z]
}

/// A 2×1 image: a red pixel then a blue one, both opaque.
fn a_red_and_blue_png() -> Vec<u8> {
    let image = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

fn data_uri(mime: &str, bytes: &[u8]) -> String {
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn little_endian(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// A .gltf of one triangle with normals and texture coordinates, under a node moved 2 along X,
/// its material reading the red-and-blue image for its base color and its metallic-roughness,
/// beside a node holding a directional light and a camera.
fn a_lit_textured_triangle_gltf() -> String {
    a_lit_textured_triangle_gltf_with_tangent(None)
}

/// `a_lit_textured_triangle_gltf`, each corner of its triangle with `tangent` where it is given.
fn a_lit_textured_triangle_gltf_with_tangent(tangent: Option<[f32; 4]>) -> String {
    let positions = little_endian(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let normals = little_endian(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let coordinates = little_endian(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let tangents = tangent.map_or_else(Vec::new, |tangent| little_endian(&tangent.repeat(3)));
    let buffer = [positions.as_slice(), &normals, &coordinates, &tangents].concat();
    let (tangent_attribute, tangent_view, tangent_accessor) = if tangent.is_some() {
        (
            r#", "TANGENT": 3"#,
            r#",
    {"buffer": 0, "byteOffset": 96, "byteLength": 48}"#,
            r#",
    {"bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC4"}"#,
        )
    } else {
        ("", "", "")
    };
    format!(
        r#"{{
  "asset": {{"version": "2.0"}},
  "extensionsUsed": ["KHR_lights_punctual"],
  "extensions": {{"KHR_lights_punctual": {{"lights": [
    {{"type": "directional", "color": [1.0, 0.5, 0.25], "intensity": 3.0, "name": "Sun"}}
  ]}}}},
  "scene": 0,
  "scenes": [{{"nodes": [0, 1]}}],
  "nodes": [
    {{"name": "Shard", "mesh": 0, "translation": [2.0, 0.0, 0.0]}},
    {{"name": "Rig", "camera": 0, "extensions": {{"KHR_lights_punctual": {{"light": 0}}}}}}
  ],
  "cameras": [{{"type": "perspective", "perspective": {{"yfov": 0.9, "aspectRatio": 2.0, "znear": 0.1, "zfar": 50.0}}}}],
  "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2{tangent_attribute}}}, "material": 0}}]}}],
  "materials": [{{
    "pbrMetallicRoughness": {{
      "baseColorTexture": {{"index": 0}},
      "metallicRoughnessTexture": {{"index": 0}},
      "metallicFactor": 0.5,
      "roughnessFactor": 0.25
    }}
  }}],
  "textures": [{{"source": 0}}],
  "images": [{{"uri": "{image}"}}],
  "buffers": [{{"byteLength": {length}, "uri": "{buffer}"}}],
  "bufferViews": [
    {{"buffer": 0, "byteOffset": 0, "byteLength": 36}},
    {{"buffer": 0, "byteOffset": 36, "byteLength": 36}},
    {{"buffer": 0, "byteOffset": 72, "byteLength": 24}}{tangent_view}
  ],
  "accessors": [
    {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]}},
    {{"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"}},
    {{"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2"}}{tangent_accessor}
  ]
}}"#,
        image = data_uri("image/png", &a_red_and_blue_png()),
        length = buffer.len(),
        buffer = data_uri("application/octet-project", &buffer),
    )
}

/// A .usda layer of a quad, its texture coordinates in a primvar its material names through an
/// interface input, bound to a Preview Surface reading `0/checker.png` beside it in the package.
const A_TEXTURED_QUAD_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Mesh "Quad" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        texCoord2f[] primvars:uv = [(0, 0), (1, 0), (1, 1), (0, 1)] (
            interpolation = "vertex"
        )
        rel material:binding = </World/Looks/Checker>
    }

    def Scope "Looks"
    {
        def Material "Checker"
        {
            token inputs:frame:stPrimvarName = "uv"
            token outputs:surface.connect = </World/Looks/Checker/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor.connect = </World/Looks/Checker/Image.outputs:rgb>
                float inputs:roughness = 0.75
                token outputs:surface
            }

            def Shader "Reader"
            {
                uniform token info:id = "UsdPrimvarReader_float2"
                token inputs:varname.connect = </World/Looks/Checker.inputs:frame:stPrimvarName>
                float2 outputs:result
            }

            def Shader "Image"
            {
                uniform token info:id = "UsdUVTexture"
                asset inputs:file = @0/checker.png@
                float2 inputs:st.connect = </World/Looks/Checker/Reader.outputs:result>
                float3 outputs:rgb
            }
        }
    }
}
"#;

fn a_textured_quad_usdz(folder: &Path) -> PathBuf {
    let path = folder.join("quad.usdz");
    let mut archive = openusd::usdz::ArchiveWriter::create(&path).unwrap();
    archive
        .add_layer("quad.usda", A_TEXTURED_QUAD_USDA.as_bytes())
        .unwrap();
    // `add_layer` stores any file, as a package holds its textures.
    archive
        .add_layer("0/checker.png", &a_red_and_blue_png())
        .unwrap();
    archive.finish().unwrap();
    path
}

fn opened(source: &Path, folder: &Path) -> SceneStage {
    SceneStage::open(source, "", &folder.join("scratch")).unwrap()
}

fn the_only_mesh(drawing: &SceneDrawing) -> &_native::scene_drawing::DrawnMesh {
    assert_eq!(drawing.meshes.len(), 1, "{:?}", drawing.meshes);
    &drawing.meshes[0]
}

#[test]
fn a_gltf_hands_on_its_triangle_its_textured_material_its_light_and_its_camera() {
    let folder = tempfile::tempdir().unwrap();
    let gltf = folder.path().join("shard.gltf");
    std::fs::write(&gltf, a_lit_textured_triangle_gltf()).unwrap();

    let drawing = opened(&gltf, folder.path()).drawing().unwrap();

    let mesh = the_only_mesh(&drawing);
    assert_eq!(mesh.path, "/Scene/Shard/Mesh_0");
    assert_eq!(
        *mesh.positions,
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    );
    assert_eq!(*mesh.normals, vec![[0.0, 0.0, 1.0]; 3]);
    // glTF's coordinates start at the image's top, USD's at its bottom.
    assert_eq!(
        *mesh.texture_coordinates,
        vec![[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]
    );
    assert_eq!(origin_under(mesh.world), [2.0, 0.0, 0.0]);

    let material = &drawing.materials[mesh.material.unwrap()];
    let MaterialInput::Texture(base_color) = &material.base_color else {
        panic!("the base color is not textured: {material:?}");
    };
    assert_eq!(base_color.channel, TextureChannel::Rgb);
    assert!(base_color.srgb);
    let MaterialInput::Texture(metallic) = &material.metallic else {
        panic!("metallic is not textured: {material:?}");
    };
    let MaterialInput::Texture(roughness) = &material.roughness else {
        panic!("roughness is not textured: {material:?}");
    };
    // glTF keeps metalness in blue and roughness in green, each scaled by its factor.
    assert_eq!(
        (metallic.channel, metallic.scale[2]),
        (TextureChannel::B, 0.5)
    );
    assert_eq!(
        (roughness.channel, roughness.scale[1]),
        (TextureChannel::G, 0.25)
    );
    assert!(!metallic.srgb && !roughness.srgb);
    let texture = &drawing.textures[base_color.texture];
    assert_eq!((texture.width, texture.height), (2, 1));
    assert_eq!(
        texture.texels.as_rgba8().expect("eight-bit texels"),
        [255, 0, 0, 255, 0, 0, 255, 255]
    );
    assert_eq!(drawing.textures.len(), 1, "the image is decoded once");

    assert_eq!(drawing.lights.len(), 1, "{:?}", drawing.lights);
    let sun = &drawing.lights[0];
    assert_eq!(sun.path, "/Scene/Rig/Sun");
    assert_eq!(
        sun.kind,
        DrawnLightKind::Distant {
            angle_degrees: 0.53
        }
    );
    assert_eq!((sun.color, sun.intensity), ([1.0, 0.5, 0.25], 3.0));

    let camera = drawing.cameras.first().expect("the camera");
    assert_eq!(camera.path, "/Scene/Rig/Camera_0");
    assert!(!camera.orthographic);
    let vertical_field_of_view =
        2.0 * (camera.vertical_aperture / (2.0 * camera.focal_length)).atan();
    assert!((vertical_field_of_view - 0.9).abs() < 1e-5, "{camera:?}");
    assert!((camera.horizontal_aperture / camera.vertical_aperture - 2.0).abs() < 1e-5);
    assert_eq!(camera.clipping_range, [0.1, 50.0]);
}

#[test]
fn a_usdz_hands_on_its_quad_as_two_triangles_textured_from_inside_the_package() {
    let folder = tempfile::tempdir().unwrap();
    let usdz = a_textured_quad_usdz(folder.path());

    let drawing = opened(&usdz, folder.path()).drawing().unwrap();

    let mesh = the_only_mesh(&drawing);
    assert_eq!(
        *mesh.positions,
        vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]
    );
    assert_eq!(
        *mesh.normals,
        vec![[0.0, 0.0, 1.0]; 6],
        "a mesh without normals takes its triangles'"
    );
    assert_eq!(
        *mesh.texture_coordinates,
        vec![
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, 1.0],
            [0.0, 0.0],
            [1.0, 1.0],
            [0.0, 1.0]
        ],
        "the coordinates come from the primvar the material names"
    );
    assert_eq!(
        *mesh.tangents,
        vec![[1.0, 0.0, 0.0, 1.0]; 6],
        "a mesh authoring no tangents takes MikkTSpace's: s runs along +X, t along +Y"
    );
    let material = &drawing.materials[mesh.material.unwrap()];
    assert_eq!(material.texture_coordinates_primvar, "uv");
    assert_eq!(material.roughness, MaterialInput::Value(0.75));
    let MaterialInput::Texture(base) = &material.base_color else {
        panic!("the base color is not textured: {material:?}");
    };
    assert_eq!(
        base.wrap,
        [TextureWrap::Black; 2],
        "a texture that names no wrap reads black past its edges, as the Preview Surface says"
    );
    let MaterialInput::Texture(base_color) = &material.base_color else {
        panic!("the base color is not textured: {material:?}");
    };
    let texture = &drawing.textures[base_color.texture];
    assert!(
        texture.path.ends_with("quad.usdz[0/checker.png]"),
        "{}",
        texture.path
    );
    assert_eq!(
        texture.texels.as_rgba8().expect("eight-bit texels"),
        [255, 0, 0, 255, 0, 0, 255, 255]
    );
}

const A_CHAIR_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    double3 xformOp:translate = (0, 1, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Xform "Chair"
    {
    }
}
"#;

const THE_CHAIR_MOVED: &str = r#"#usda 1.0
over "World"
{
    over "Chair"
    {
        double3 xformOp:translate = (3, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"#;

#[test]
fn a_replaced_override_layer_moves_a_prim_without_reading_the_scene_again() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("room.usda");
    std::fs::write(&source, A_CHAIR_USDA).unwrap();
    let stage = opened(&source, folder.path());
    let origin_of_the_chair =
        |stage: &SceneStage| origin_under(stage.world_transform_of("/World/Chair").unwrap());
    assert_eq!(origin_of_the_chair(&stage), [0.0, 1.0, 0.0]);

    stage.replace_overrides(THE_CHAIR_MOVED).unwrap();
    assert_eq!(origin_of_the_chair(&stage), [3.0, 1.0, 0.0]);
    assert!(
        stage.overrides_usda().unwrap().contains("(3, 0, 0)"),
        "the override layer holds the move"
    );

    let refused = stage.replace_overrides("#usda 1.0\nover \"World\" {");
    assert!(
        matches!(refused, Err(SceneRefusal::OverridesUnreadable { .. })),
        "{refused:?}"
    );
    assert_eq!(
        origin_of_the_chair(&stage),
        [3.0, 1.0, 0.0],
        "a broken layer leaves the one the stage had"
    );

    stage.replace_overrides("").unwrap();
    assert_eq!(origin_of_the_chair(&stage), [0.0, 1.0, 0.0]);
}

const A_LEFT_HANDED_TRIANGLE_USDA: &str = r#"#usda 1.0
def Mesh "Shard" (
    prepend apiSchemas = ["MaterialBindingAPI"]
)
{
    uniform token orientation = "leftHanded"
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, 0), (0, 1, 0), (1, 0, 0)]
    normal3f[] primvars:normals = [(0, 0, 1), (0, 0, -1)] (
        interpolation = "faceVarying"
    )
    int[] primvars:normals:indices = [0, 1, 0]
    color3f[] primvars:displayColor = [(0.25, 0.5, 1)]
}
"#;

#[test]
fn a_left_handed_mesh_is_wound_counter_clockwise_and_keeps_its_indexed_normals() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("shard.usda");
    std::fs::write(&source, A_LEFT_HANDED_TRIANGLE_USDA).unwrap();

    let drawing = opened(&source, folder.path()).drawing().unwrap();

    let mesh = the_only_mesh(&drawing);
    assert_eq!(
        *mesh.positions,
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        "its second and third corners swap"
    );
    assert_eq!(
        *mesh.normals,
        vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]],
        "each corner keeps the normal its index picks"
    );
    assert_eq!(mesh.material, None);
    assert_eq!(mesh.display_color, [0.25, 0.5, 1.0]);
}

#[test]
fn a_stage_says_which_axis_is_up() {
    let folder = tempfile::tempdir().unwrap();
    let z_up = folder.path().join("z_up.usda");
    std::fs::write(&z_up, "#usda 1.0\n(\n    upAxis = \"Z\"\n)\n").unwrap();
    let y_up = folder.path().join("y_up.usda");
    std::fs::write(&y_up, "#usda 1.0\n").unwrap();

    let z_scratch = folder.path().join("z");
    let y_scratch = folder.path().join("y");
    assert_eq!(
        opened(&z_up, &z_scratch).drawing().unwrap().up_axis,
        UpAxis::Z
    );
    assert_eq!(
        opened(&y_up, &y_scratch).drawing().unwrap().up_axis,
        UpAxis::Y,
        "Y is up when the stage does not say"
    );
}

#[test]
fn a_texture_is_decoded_once_however_often_the_stage_is_drawn() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened(&a_textured_quad_usdz(folder.path()), folder.path());

    let first = stage.drawing().unwrap();
    let again = stage.drawing().unwrap();

    let (
        _native::scene_drawing::TextureTexels::Rgba8(first),
        _native::scene_drawing::TextureTexels::Rgba8(again),
    ) = (&first.textures[0].texels, &again.textures[0].texels)
    else {
        panic!("a PNG decodes to eight-bit texels");
    };
    assert!(std::sync::Arc::ptr_eq(first, again));
}

const A_SET_WITH_CAMERA_CARDS_USDA: &str = r#"#usda 1.0
def Xform "Set"
{
    double3 xformOp:translate = (0, 0, -2)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def CameraCard "Presenter"
    {
        float height = 1.8
        float relief = 0.3
        bool castShadow = 0
        float shadowStrength = 0.6
        double3 xformOp:translate = (1, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def CameraCard "Guest"
    {
    }
}
"#;

#[test]
fn a_camera_card_prim_hands_on_where_it_stands_and_its_height_relief_and_shadow() {
    let folder = tempfile::tempdir().unwrap();
    let set = folder.path().join("set.usda");
    std::fs::write(&set, A_SET_WITH_CAMERA_CARDS_USDA).unwrap();

    let drawing = opened(&set, folder.path()).drawing().unwrap();

    assert!(drawing.meshes.is_empty(), "a card is no mesh");
    let [presenter, guest] = drawing.cards.as_slice() else {
        panic!("two cards: {:?}", drawing.cards);
    };
    assert_eq!(presenter.path, "/Set/Presenter");
    assert_eq!(origin_under(presenter.world), [1.0, 0.0, -2.0]);
    assert_eq!(
        (presenter.height, presenter.relief, presenter.cast_shadow),
        (1.8, 0.3, false)
    );
    assert_eq!(presenter.shadow_strength, 0.6);
    assert_eq!(guest.path, "/Set/Guest");
    assert_eq!(origin_under(guest.world), [0.0, 0.0, -2.0]);
    assert_eq!(
        (
            guest.height,
            guest.relief,
            guest.cast_shadow,
            guest.shadow_strength
        ),
        (1.7, 0.15, true, 1.0),
        "a card that authors nothing stands a person's height, in a little relief, casting a whole \
         shadow"
    );
}

#[test]
fn a_wire_turns_off_the_shadow_of_a_card_that_authors_no_cast_shadow() {
    let folder = tempfile::tempdir().unwrap();
    let set = folder.path().join("set.usda");
    std::fs::write(&set, A_SET_WITH_CAMERA_CARDS_USDA).unwrap();
    let stage = opened(&set, folder.path());

    stage.drive("/Set/Guest", "castShadow", 0.0).unwrap();
    let wired_off = stage.drawing().unwrap().cards[1].cast_shadow;
    stage.drive("/Set/Guest", "castShadow", 1.0).unwrap();
    let wired_on = stage.drawing().unwrap().cards[1].cast_shadow;

    assert!(!wired_off);
    assert!(wired_on);
}

/// A .usda triangle authoring its own tangents, which run along +Y, `t` the other way.
const A_TRIANGLE_AUTHORING_TANGENTS_USDA: &str = r#"#usda 1.0
def Mesh "Shard"
{
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (0, 1)] (
        interpolation = "vertex"
    )
    float4[] primvars:tangents = [(0, 1, 0, -1)] (
        interpolation = "constant"
    )
}
"#;

#[test]
fn a_mesh_authoring_its_tangents_keeps_them() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("shard.usda");
    std::fs::write(&source, A_TRIANGLE_AUTHORING_TANGENTS_USDA).unwrap();

    let drawing = opened(&source, folder.path()).drawing().unwrap();

    assert_eq!(
        *the_only_mesh(&drawing).tangents,
        vec![[0.0, 1.0, 0.0, -1.0]; 3]
    );
}

#[test]
fn a_mesh_authoring_a_tangent_of_no_length_takes_the_ones_its_texture_coordinates_say() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("shard.usda");
    let one_of_no_length = A_TRIANGLE_AUTHORING_TANGENTS_USDA
        .replace(
            "[(0, 1, 0, -1)]",
            "[(0, 1, 0, -1), (0, 1, 0, -1), (0, 0, 0, 1)]",
        )
        .replace("\"constant\"", "\"vertex\"");
    std::fs::write(&source, one_of_no_length).unwrap();

    let drawing = opened(&source, folder.path()).drawing().unwrap();

    assert_eq!(
        *the_only_mesh(&drawing).tangents,
        vec![[1.0, 0.0, 0.0, 1.0]; 3]
    );
}

/// How far out of the surface the tangent of each of `mesh`'s corners leans, at most: 1 straight
/// out of it.
fn farthest_out_of_the_surface(mesh: &DrawnMesh) -> f32 {
    mesh.tangents
        .iter()
        .zip(mesh.normals.iter())
        .map(|([x, y, z, _], [nx, ny, nz])| {
            let long = (x * x + y * y + z * z).sqrt() * (nx * nx + ny * ny + nz * nz).sqrt();
            (x * nx + y * ny + z * nz).abs() / long
        })
        // A tangent of no length, or none at all, says no way along the surface.
        .map(|out| if out.is_finite() { out } else { 1.0 })
        .fold(0.0, f32::max)
}

/// A box without texture coordinates, one of whose sides faces +X, with `more` authored on it.
fn a_box_usda(more: &str) -> String {
    format!(
        r#"#usda 1.0
def Mesh "Box"
{{
    int[] faceVertexCounts = [4, 4, 4, 4, 4, 4]
    int[] faceVertexIndices = [0, 1, 3, 2, 2, 3, 5, 4, 4, 5, 7, 6, 6, 7, 1, 0, 1, 7, 5, 3, 6, 0, 2, 4]
    point3f[] points = [(-1, 0, 1), (1, 0, 1), (-1, 2, 1), (1, 2, 1), (-1, 2, -1), (1, 2, -1), (-1, 0, -1), (1, 0, -1)]
    uniform token subdivisionScheme = "none"
    double3 xformOp:rotateXYZ = (0, 35, 0)
    uniform token[] xformOpOrder = ["xformOp:rotateXYZ"]
    {more}
}}
"#
    )
}

#[test]
fn no_side_of_a_box_without_texture_coordinates_has_a_tangent_straight_out_of_it() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("box.usda");
    std::fs::write(&source, a_box_usda("")).unwrap();

    let drawing = opened(&source, folder.path()).drawing().unwrap();

    let mesh = the_only_mesh(&drawing);
    assert_eq!(mesh.tangents.len(), 36);
    assert!(
        farthest_out_of_the_surface(mesh) < 1e-5,
        "{:?}",
        mesh.tangents
    );
}

#[test]
fn a_tangent_a_file_authors_straight_out_of_the_surface_or_of_no_length_is_not_taken() {
    let folder = tempfile::tempdir().unwrap();
    for authored in ["(1, 0, 0, 1)", "(0, 0, 0, 1)", "(nan, 0, 0, 1)"] {
        let source = folder.path().join("box.usda");
        let tangents =
            format!("float4[] primvars:tangents = [{authored}] (interpolation = \"constant\")");
        std::fs::write(&source, a_box_usda(&tangents)).unwrap();

        let drawing = opened(&source, folder.path()).drawing().unwrap();

        let mesh = the_only_mesh(&drawing);
        assert!(
            farthest_out_of_the_surface(mesh) < 1e-5,
            "{authored}: {:?}",
            mesh.tangents
        );
    }
}

#[test]
fn a_gltf_primitives_tangents_reach_the_drawing_as_the_ones_it_would_be_generated() {
    let folder = tempfile::tempdir().unwrap();
    let drawn = |tangent: Option<[f32; 4]>, file: &str| {
        let gltf = folder.path().join(file);
        std::fs::write(&gltf, a_lit_textured_triangle_gltf_with_tangent(tangent)).unwrap();
        the_only_mesh(&opened(&gltf, folder.path()).drawing().unwrap())
            .tangents
            .to_vec()
    };

    let generated = drawn(None, "generated.gltf");
    // What Blender exports for the triangle: MikkTSpace's, with `v` running up.
    let authored = drawn(Some([1.0, 0.0, 0.0, -1.0]), "authored.gltf");

    assert_eq!(
        generated,
        vec![[1.0, 0.0, 0.0, -1.0]; 3],
        "the triangle's t runs along -Y"
    );
    assert_eq!(
        authored, generated,
        "a file's own tangents mean what generated ones do"
    );
    assert_eq!(
        drawn(Some([0.0, 1.0, 0.0, 1.0]), "own.gltf"),
        vec![[0.0, 1.0, 0.0, 1.0]; 3],
        "and are taken as they are"
    );
}
