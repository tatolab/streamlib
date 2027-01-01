// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A material whose `mtlx` render context names a MaterialX document reaches the drawing with
//! that document, the material in it, and each image it reads decoded with the stage's other
//! textures, while its universal surface stays what it is drawn with otherwise.

use std::io::Cursor;
use std::path::Path;

use _native::drawing_textures::{DrawingTextures, EarlierLayout};
use _native::scene_drawing::{MaterialInput, TextureChannel};
use _native::scene_stage::SceneStage;

fn a_png_of(rgba: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_raw(1, 1, rgba.to_vec()).unwrap();
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

const PARQUET_MTLX: &str = r#"<?xml version="1.0"?>
<materialx version="1.39" fileprefix="./">
  <standard_surface name="parquet_surface" type="surfaceshader">
    <input name="base_color" type="color3" nodename="parquet_color" />
  </standard_surface>
  <surfacematerial name="parquet" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="parquet_surface" />
  </surfacematerial>
  <image name="parquet_color" type="color3">
    <input name="file" type="filename" value="parquet_diff.png" colorspace="srgb_texture" />
  </image>
  <image name="missing_detail" type="float">
    <input name="file" type="filename" value="no_such_file.png" />
  </image>
</materialx>
"#;

/// A quad bound to `/World/Looks/Parquet`, whose MaterialX source is `parquet.mtlx`, with
/// `universal` as its universal surface's lines, if any.
fn a_stage_binding_the_document(universal: &str) -> String {
    format!(
        r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{{
    def Mesh "Floor" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {{
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        rel material:binding = </World/Looks/Parquet>
    }}

    def Scope "Looks"
    {{
        def Material "Parquet"
        {{
            token outputs:mtlx:surface.connect = </World/Looks/Parquet/MaterialX.outputs:surface>
{universal}
            def Shader "MaterialX"
            {{
                uniform token info:implementationSource = "sourceAsset"
                uniform asset info:mtlx:sourceAsset = @./parquet.mtlx@
                uniform token info:mtlx:sourceAsset:subIdentifier = "parquet"
                token outputs:surface
            }}
        }}
    }}
}}
"#
    )
}

fn opened_with(folder: &Path, universal: &str) -> SceneStage {
    std::fs::write(folder.join("parquet.mtlx"), PARQUET_MTLX).unwrap();
    std::fs::write(
        folder.join("parquet_diff.png"),
        a_png_of([200, 120, 60, 255]),
    )
    .unwrap();
    let scene = folder.join("floor.usda");
    std::fs::write(&scene, a_stage_binding_the_document(universal)).unwrap();
    SceneStage::open(&scene, "", &folder.join("scratch")).unwrap()
}

#[test]
fn a_material_drawn_through_materialx_names_its_document_material_and_decoded_images() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = opened_with(folder.path(), "").drawing().unwrap();

    let material = &drawing.materials[drawing.meshes[0].material.expect("the floor is bound")];
    let materialx = material
        .materialx()
        .expect("its mtlx render context names a document");
    assert!(
        materialx.document.ends_with("parquet.mtlx"),
        "{materialx:?}"
    );
    assert_eq!(materialx.material.as_deref(), Some("parquet"));
    let [color] = materialx.images.as_slice() else {
        panic!("one image decodes: {materialx:?}");
    };
    assert_eq!(color.file, "./parquet_diff.png");
    assert_eq!(
        drawing.textures[color.texture].texels.as_rgba8(),
        Some(&[200, 120, 60, 255][..])
    );
    assert!(
        drawing
            .unreadable_textures
            .iter()
            .any(|unreadable| unreadable.path.ends_with("no_such_file.png")),
        "the image that does not read is named: {:?}",
        drawing.unreadable_textures
    );
    assert_eq!(
        material.base_color,
        MaterialInput::Value([0.18; 3]),
        "with no universal surface, its fallback is a Preview Surface's defaults"
    );
}

#[test]
fn a_material_with_a_universal_surface_keeps_it_as_what_it_draws_with_otherwise() {
    let folder = tempfile::tempdir().unwrap();
    let universal = r#"            token outputs:surface.connect = </World/Looks/Parquet/Preview.outputs:surface>
            def Shader "Preview"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = (0.5, 0.25, 0.125)
                token outputs:surface
            }"#;
    let drawing = opened_with(folder.path(), universal).drawing().unwrap();

    let material = &drawing.materials[drawing.meshes[0].material.unwrap()];
    assert_eq!(
        material.base_color,
        MaterialInput::Value([0.5, 0.25, 0.125])
    );
    assert!(material.materialx().is_some());
}

/// Fail-without-fix: stop gathering a MaterialX material's corners as its meshes are laid out
/// and Scene Render has no meshes to draw through MaterialX's shader.
#[test]
fn the_drawing_textures_hold_the_corners_of_each_mesh_bound_to_a_materialx_material() {
    let folder = tempfile::tempdir().unwrap();
    let drawing = opened_with(folder.path(), "").drawing().unwrap();

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(textures.materialx_corners.len(), 1);
    let drawn = &textures.materialx_corners[0];
    assert_eq!(drawn.path, "/World/Looks/Parquet");
    assert_eq!(drawn.corners.opaque.len(), 1, "one mesh, the floor");
    assert_eq!(drawn.corners.opaque[0], 0..6, "the floor's two triangles");
}

/// `PARQUET_MTLX` with a roughness of its own, read from the parquet's image by its green channel
/// at `coordinates`.
fn parquet_rough_by_its_image(coordinates: &str) -> String {
    PARQUET_MTLX.replace(
        r#"nodename="parquet_color" />"#,
        &format!(
            r#"nodename="parquet_color" />
    <input name="specular_roughness" type="float" nodename="parquet_rough" />
  </standard_surface>
  <extract name="parquet_rough" type="float">
    <input name="in" type="color3" nodename="parquet_packed" />
    <input name="index" type="integer" value="1" />
  </extract>
  <tiledimage name="parquet_packed" type="color3">
    <input name="file" type="filename" value="parquet_diff.png" />
    {coordinates}
  </tiledimage>
  <standard_surface name="unused" type="surfaceshader">"#
        ),
    )
}

#[test]
fn a_document_drawn_material_reflects_the_scene_at_the_documents_roughness() {
    let folder = tempfile::tempdir().unwrap();
    let universal = r#"            token outputs:surface.connect = </World/Looks/Parquet/Preview.outputs:surface>
            def Shader "Preview"
            {
                uniform token info:id = "UsdPreviewSurface"
                float inputs:roughness = 0.9
                token outputs:surface
            }"#;
    let roughness = |document: &str| {
        let stage = opened_with(folder.path(), universal);
        drop(stage);
        std::fs::write(folder.path().join("parquet.mtlx"), document).unwrap();
        let drawing = SceneStage::open(
            &folder.path().join("floor.usda"),
            "",
            &folder.path().join("scratch"),
        )
        .unwrap()
        .drawing()
        .unwrap();
        drawing.materials[drawing.meshes[0].material.unwrap()]
            .roughness
            .clone()
    };

    assert_eq!(
        roughness(PARQUET_MTLX),
        MaterialInput::Value(0.2),
        "a standard surface that names none reflects at its own default, not the preview's 0.9"
    );
    let MaterialInput::Texture(read) = roughness(&parquet_rough_by_its_image("")) else {
        panic!("the image's green channel");
    };
    assert_eq!(read.channel, TextureChannel::G);
    assert_eq!(
        roughness(&parquet_rough_by_its_image(
            r#"<input name="uvtiling" type="vector2" value="3.0, 3.0" />"#
        )),
        MaterialInput::Value(120.0 / 255.0),
        "a tiled image gives its mean"
    );
    let MaterialInput::Value(mean) = roughness(
        &parquet_rough_by_its_image(r#"<input name="uvtiling" type="vector2" value="3.0, 3.0" />"#)
            .replace(
                r#"value="parquet_diff.png" />"#,
                r#"value="parquet_diff.png" colorspace="srgb_texture" />"#,
            ),
    ) else {
        panic!("a tiled image gives its mean");
    };
    assert!(
        (mean - 0.1878).abs() < 1e-3,
        "the mean of an image of sRGB colors is of the colors made linear: {mean}"
    );
    assert_eq!(
        roughness(&PARQUET_MTLX.replace("standard_surface", "surface_unlit")),
        MaterialInput::Value(0.9),
        "a surface the drawing knows no roughness of keeps the preview's"
    );
}

#[test]
fn a_roughness_the_document_gives_still_leaves_the_previews_texture_to_name_the_coordinates() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened_with(
        folder.path(),
        r#"            token outputs:surface.connect = </World/Looks/Parquet/Preview.outputs:surface>
            def Shader "Preview"
            {
                uniform token info:id = "UsdPreviewSurface"
                float inputs:roughness.connect = </World/Looks/Parquet/Rough.outputs:g>
                token outputs:surface
            }
            def Shader "Rough"
            {
                uniform token info:id = "UsdUVTexture"
                asset inputs:file = @parquet_diff.png@
                float2 inputs:st.connect = </World/Looks/Parquet/Coordinates.outputs:result>
                float outputs:g
            }
            def Shader "Coordinates"
            {
                uniform token info:id = "UsdPrimvarReader_float2"
                string inputs:varname = "uv"
                float2 outputs:result
            }"#,
    );
    let drawing = stage.drawing().unwrap();
    let material = &drawing.materials[drawing.meshes[0].material.unwrap()];
    assert_eq!(material.roughness, MaterialInput::Value(0.2));
    assert_eq!(material.texture_coordinates_primvar, "uv");
}

/// The values a material gives its document, each by the name of its input.
type GivenValues = Vec<(String, Vec<f64>)>;

/// The roughness `stage`'s floor reflects by, and the values its material gives its document.
fn reflects_and_is_given(stage: &SceneStage) -> (Option<MaterialInput<f32>>, GivenValues) {
    let drawing = stage.drawing().unwrap();
    let materialx = drawing.materials[drawing.meshes[0].material.unwrap()]
        .materialx()
        .unwrap();
    (
        materialx.reflected_roughness.clone(),
        materialx
            .given
            .iter()
            .map(|given| (given.input.clone(), given.numbers.clone()))
            .collect(),
    )
}

/// Fail-without-fix: read the document's roughness alone and a surface edited to a mirror
/// reflects as the document's rough one.
#[test]
fn a_value_the_stage_gives_an_input_reaches_the_drawing_and_what_it_reflects_by() {
    const PARQUET: &str = "/World/Looks/Parquet";
    const ROUGHNESS: &str = "parquet_surface:specular_roughness";
    let folder = tempfile::tempdir().unwrap();
    let stage = opened_with(folder.path(), "");

    stage
        .give_a_materialx_value(PARQUET, ROUGHNESS, &[0.75])
        .unwrap();
    assert_eq!(
        reflects_and_is_given(&stage),
        (
            Some(MaterialInput::Value(0.75)),
            vec![(ROUGHNESS.to_owned(), vec![0.75])]
        )
    );

    let attribute = format!("inputs:{ROUGHNESS}");
    stage.drive(PARQUET, &attribute, 0.25).unwrap();
    assert_eq!(
        reflects_and_is_given(&stage).0,
        Some(MaterialInput::Value(0.25)),
        "a wire drives it over the edit"
    );
    stage.stop_driving(PARQUET, &attribute).unwrap();
    stage.replace_overrides("").unwrap();
    assert_eq!(
        reflects_and_is_given(&stage),
        (Some(MaterialInput::Value(0.2)), vec![]),
        "and without either, the document's own"
    );
}

#[test]
fn a_prim_that_draws_through_no_document_is_given_no_value() {
    let folder = tempfile::tempdir().unwrap();
    let stage = opened_with(folder.path(), "");

    let refused = stage
        .give_a_materialx_value("/World/Floor", "parquet_surface:metalness", &[1.0])
        .unwrap_err();

    assert!(
        refused.to_string().contains("no MaterialX document"),
        "{refused}"
    );
    assert_eq!(
        stage.bound_material_of("/World/Floor").unwrap().as_deref(),
        Some("/World/Looks/Parquet")
    );
    assert_eq!(
        stage.bound_material_of("/World").unwrap(),
        None,
        "a prim bound to nothing"
    );
}

#[test]
fn an_image_a_document_reaches_by_a_step_back_is_the_one_the_preview_surface_reads() {
    let folder = tempfile::tempdir().unwrap();
    for inside in ["materials", "textures"] {
        std::fs::create_dir(folder.path().join(inside)).unwrap();
    }
    std::fs::write(
        folder.path().join("textures/parquet_diff.png"),
        a_png_of([200, 120, 60, 255]),
    )
    .unwrap();
    std::fs::write(
        folder.path().join("materials/parquet.mtlx"),
        PARQUET_MTLX.replace("fileprefix=\"./\"", "fileprefix=\"../textures/\""),
    )
    .unwrap();
    let universal = r#"            token outputs:surface.connect = </World/Looks/Parquet/Preview.outputs:surface>
            def Shader "Preview"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor.connect = </World/Looks/Parquet/Color.outputs:rgb>
                token outputs:surface
            }
            def Shader "Color"
            {
                uniform token info:id = "UsdUVTexture"
                asset inputs:file = @./textures/parquet_diff.png@
                float3 outputs:rgb
            }"#;
    let scene = folder.path().join("floor.usda");
    let stage = a_stage_binding_the_document(universal);
    std::fs::write(
        &scene,
        stage.replace("@./parquet.mtlx@", "@./materials/parquet.mtlx@"),
    )
    .unwrap();

    let drawing = SceneStage::open(&scene, "", &folder.path().join("scratch"))
        .unwrap()
        .drawing()
        .unwrap();

    assert_eq!(drawing.textures.len(), 1, "one file is one texture");
}
