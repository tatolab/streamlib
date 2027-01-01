// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use openusd::usd;

use super::TexturePlacement;
use crate::scene_drawing::{
    BoundGeometry, DecodedTextures, SceneDrawing, drawing_of_the_stage, prims_drawn,
};

/// A triangle whose normal map is turned by `DEGREES`, with no tangents of its own.
const UNDER_A_TURNED_NORMAL_MAP: &str = r#"#usda 1.0

def Mesh "Triangle"
{
    point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0)]
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    normal3f[] normals = [(0, 0, 1), (0, 0, 1), (0, 0, 1)]
    texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1)] (interpolation = "vertex")
    rel material:binding = </Looks/Bumped>
}

def Scope "Looks"
{
    def Material "Bumped"
    {
        token outputs:surface.connect = </Looks/Bumped/Surface.outputs:surface>

        def Shader "Surface"
        {
            uniform token info:id = "UsdPreviewSurface"
            normal3f inputs:normal.connect = </Looks/Bumped/Map.outputs:rgb>
            token outputs:surface
        }

        def Shader "Map"
        {
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @map.png@
            float2 inputs:st.connect = </Looks/Bumped/Turned.outputs:result>
            float3 outputs:rgb
        }

        def Shader "Turned"
        {
            uniform token info:id = "UsdTransform2d"
            float2 inputs:in.connect = </Looks/Bumped/Reader.outputs:result>
            float inputs:rotation = DEGREES
            float2 outputs:result
        }

        def Shader "Reader"
        {
            uniform token info:id = "UsdPrimvarReader_float2"
            string inputs:varname = "st"
            float2 outputs:result
        }
    }
}
"#;

/// What is drawn with the normal map turned by `degrees`, of geometry that stays the same.
fn drawn_turned_by(degrees: i32, bound: &mut BoundGeometry) -> SceneDrawing {
    drawn_of(
        &UNDER_A_TURNED_NORMAL_MAP.replace("DEGREES", &degrees.to_string()),
        bound,
    )
}

/// What is drawn of `layer`.
fn drawn_of(layer: &str, bound: &mut BoundGeometry) -> SceneDrawing {
    let folder = tempfile::tempdir().unwrap();
    let scene = folder.path().join("turned.usda");
    std::fs::write(&scene, layer).unwrap();
    image::RgbImage::from_pixel(1, 1, image::Rgb([128, 128, 255]))
        .save(folder.path().join("map.png"))
        .unwrap();
    let stage = usd::Stage::open(scene.to_str().unwrap()).unwrap();
    let prims = prims_drawn(&stage).unwrap();
    drawing_of_the_stage(
        &stage,
        &prims,
        &mut DecodedTextures::default(),
        bound,
        1,
        100,
    )
    .unwrap()
}

/// Fail-without-fix: each turn's triangles are held until the geometry changes, a mesh more a
/// frame.
#[test]
fn a_normal_map_turned_from_one_drawing_to_the_next_leaves_no_triangles_behind() {
    let mut bound = BoundGeometry::default();

    for degrees in [30, 60, 90] {
        let drawing = drawn_turned_by(degrees, &mut bound);

        let (sine, cosine) = f64::from(degrees).to_radians().sin_cos();
        let [x, y, ..] = drawing.meshes[0].tangents[0].map(f64::from);
        let off = (x - cosine).abs() + (y + sine).abs();
        assert!(off < 1e-5, "the tangent runs along the map: {x}, {y}");
        assert_eq!(bound.triangles.len(), 1, "turned by {degrees}");
    }
}

/// Fail-without-fix: the texture is read as if it were not turned.
#[test]
fn a_transform_takes_what_an_input_of_its_material_it_is_connected_to_holds() {
    let layer = UNDER_A_TURNED_NORMAL_MAP
        .replace(
            "float inputs:rotation = DEGREES",
            "float inputs:rotation.connect = </Looks/Bumped.inputs:turned>
            float2 inputs:scale.connect = </Looks/Bumped.inputs:scaled>
            float2 inputs:translation.connect = </Looks/Bumped.inputs:moved>",
        )
        .replace(
            "token outputs:surface.connect",
            "float inputs:turned = 90
        float2 inputs:scaled = (2, 3)
        float2 inputs:moved = (0.5, 0.25)
        token outputs:surface.connect",
        );

    let drawing = drawn_of(&layer, &mut BoundGeometry::default());

    let normal = drawing.materials[0].normal.as_ref().unwrap();
    assert_eq!(
        normal.coordinates.placement,
        Some(TexturePlacement::of_a_transform(
            90.0,
            [2.0, 3.0],
            [0.5, 0.25]
        ))
    );
}

/// Fail-without-fix: the tangent runs along the height map's coordinates, which are the first, and
/// the normal map's bumps face elsewhere.
#[test]
fn the_tangents_a_mesh_leaves_out_run_along_its_normal_map_at_the_second_set() {
    let layer = UNDER_A_TURNED_NORMAL_MAP
        .replace("DEGREES", "0")
        .replace("inputs:varname = \"st\"", "inputs:varname = \"uv\"")
        .replace(
            "    rel material:binding",
            "    texCoord2f[] primvars:uv = [(0, 0), (0, -1), (1, -1)] (interpolation = \"vertex\")
    rel material:binding",
        )
        .replace(
            "normal3f inputs:normal.connect",
            "float inputs:displacement.connect = </Looks/Bumped/Heights.outputs:r>
            normal3f inputs:normal.connect",
        )
        .replace(
            "        def Shader \"Map\"",
            "        def Shader \"Heights\"
        {
            uniform token info:id = \"UsdUVTexture\"
            asset inputs:file = @map.png@
            float2 inputs:st.connect = </Looks/Bumped/HeightsReader.outputs:result>
            float outputs:r
        }

        def Shader \"HeightsReader\"
        {
            uniform token info:id = \"UsdPrimvarReader_float2\"
            string inputs:varname = \"st\"
            float2 outputs:result
        }

        def Shader \"Map\"",
        );

    let drawing = drawn_of(&layer, &mut BoundGeometry::default());

    let normal = drawing.materials[0].normal.as_ref().unwrap();
    assert!(normal.coordinates.of_the_second_set);
    // `uv`'s first runs up the triangle, along +Y.
    let [x, y, ..] = drawing.meshes[0].tangents[0];
    assert!(x.abs() < 1e-5 && (y - 1.0).abs() < 1e-5, "{x}, {y}");
}

fn assert_near(read: [f32; 2], expected: [f32; 2]) {
    assert!(
        (0..2).all(|axis| (read[axis] - expected[axis]).abs() < 1e-6),
        "{read:?} is not {expected:?}"
    );
}

#[test]
fn a_transform_scales_then_turns_then_moves() {
    let placement = TexturePlacement::of_a_transform(90.0, [2.0, 3.0], [0.5, 0.25]);

    assert_near(placement.of([1.0, 0.0]), [0.5, 2.25]);
    assert_near(placement.of([0.0, 1.0]), [-2.5, 0.25]);
}

#[test]
fn a_transform_of_a_transform_is_made_after_it() {
    let first = TexturePlacement::of_a_transform(0.0, [2.0, 1.0], [1.0, 0.0]);
    let then = TexturePlacement::of_a_transform(90.0, [1.0, 1.0], [0.0, 0.5]);

    let both = then.after(&first);

    let st = [0.25, 0.75];
    assert_near(both.of(st), then.of(first.of(st)));
}
