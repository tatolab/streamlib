// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Preview Surface the stage authors is translated to MaterialX, with its specular workflow,
//! clearcoat and index of refraction: one that says nothing of them takes the specification's
//! fallbacks, one whose `mtlx` render context names a document draws through that document, and
//! one a glTF file is read into keeps the color pass's shading.

use _native::drawing_textures::{DrawingTextures, EarlierLayout, TEXELS_PER_MATERIAL};
use _native::scene_drawing::{DrawnMaterial, MaterialInput, SceneDrawing, SpecularInputs};
use _native::scene_stage::SceneStage;

const SURFACES_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Mesh "Coated" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        rel material:binding = </World/Looks/Coated>
    }

    def Mesh "Plain" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(2, 0, 0), (3, 0, 0), (2, 1, 0)]
        rel material:binding = </World/Looks/Plain>
    }

    def Mesh "Documented" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(4, 0, 0), (5, 0, 0), (4, 1, 0)]
        rel material:binding = </World/Looks/Documented>
    }

    def Scope "Looks"
    {
        def Material "Coated"
        {
            token outputs:surface.connect = </World/Looks/Coated/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                int inputs:useSpecularWorkflow = 1
                color3f inputs:specularColor = (0.9, 0.6, 0.2)
                float inputs:clearcoat = 0.8
                float inputs:clearcoatRoughness = 0.1
                float inputs:ior = 1.33
                token outputs:surface
            }
        }

        def Material "Plain"
        {
            token outputs:surface.connect = </World/Looks/Plain/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                token outputs:surface
            }
        }

        def Material "Documented"
        {
            token outputs:surface.connect = </World/Looks/Documented/Surface.outputs:surface>
            token outputs:mtlx:surface.connect = </World/Looks/Documented/MaterialX.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                token outputs:surface
            }

            def Shader "MaterialX"
            {
                uniform asset info:mtlx:sourceAsset = @./documented.mtlx@
                token outputs:surface
            }
        }
    }
}
"#;

/// A glTF file of one triangle, its material glTF's default.
const ONE_TRIANGLE_GLTF: &str = r#"{
    "asset": {"version": "2.0"},
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [{"mesh": 0}],
    "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "material": 0}]}],
    "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [1, 0, 0, 1]}}],
    "buffers": [{"byteLength": 36, "uri": "data:application/octet-project;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}],
    "bufferViews": [{"buffer": 0, "byteLength": 36}],
    "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]}]
}"#;

fn drawing_of(file_name: &str, text: &str) -> SceneDrawing {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join(file_name);
    std::fs::write(&source, text).unwrap();
    std::fs::write(
        folder.path().join("documented.mtlx"),
        r#"<?xml version="1.0"?><materialx version="1.39"></materialx>"#,
    )
    .unwrap();
    SceneStage::open(&source, "", &folder.path().join("scratch"))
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
    &drawing.materials[mesh.material.expect("a bound material")]
}

#[test]
fn a_preview_surface_hands_on_its_specular_workflow_clearcoat_and_index_of_refraction() {
    let drawing = drawing_of("surfaces.usda", SURFACES_USDA);

    let coated = material_of(&drawing, "/World/Coated");
    assert!(coated.translated_to_materialx());
    assert_eq!(
        coated.specular,
        SpecularInputs {
            use_specular_workflow: true,
            specular_color: MaterialInput::Value([0.9, 0.6, 0.2]),
            clearcoat: MaterialInput::Value(0.8),
            clearcoat_roughness: MaterialInput::Value(0.1),
            ior: MaterialInput::Value(1.33),
        }
    );
    let plain = material_of(&drawing, "/World/Plain");
    assert!(plain.translated_to_materialx());
    assert_eq!(
        plain.specular,
        SpecularInputs::default(),
        "the specification's fallbacks"
    );
    assert!(
        !material_of(&drawing, "/World/Documented").translated_to_materialx(),
        "a material whose MaterialX document draws it is not translated"
    );
}

#[test]
fn each_translated_surface_s_meshes_are_gathered_and_its_record_says_so() {
    let drawing = drawing_of("surfaces.usda", SURFACES_USDA);

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    let gathered: Vec<(&str, usize)> = textures
        .preview_surface_corners
        .iter()
        .map(|corners| (corners.drawn.path.as_str(), corners.opaque.len()))
        .collect();
    assert_eq!(
        gathered,
        vec![("/World/Looks/Coated", 1), ("/World/Looks/Plain", 1)]
    );
    let translated_of = |path: &str| {
        let index = drawing
            .materials
            .iter()
            .position(|material| material.path == path)
            .unwrap();
        textures.records.texels
            [(textures.first_material_texel + index * TEXELS_PER_MATERIAL) * 4 + 2]
    };
    assert_eq!(translated_of("/World/Looks/Coated"), 1.0);
    assert_eq!(translated_of("/World/Looks/Documented"), 0.0);
}

#[test]
fn a_gltf_file_s_material_is_translated_to_the_gltf_surface() {
    let drawing = drawing_of("triangle.gltf", ONE_TRIANGLE_GLTF);

    assert_eq!(drawing.materials.len(), 1);
    assert!(drawing.materials[0].translated_to_materialx());
    let gltf = drawing.materials[0].gltf_pbr().expect("a glTF surface");
    assert!(gltf.transmitting.is_none());
}
