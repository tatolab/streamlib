// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Preview Surface's `inputs:opacityMode` reaches the drawing: `presence` fades all of a
//! blended surface's light, and a surface that says nothing is `transparent`, which keeps its
//! reflection whole as clear glass does.

use _native::scene_drawing::{OpacityMode, SceneDrawing};
use _native::scene_stage::SceneStage;

/// Three triangles, each bound to a half-opaque material: one says `transparent`, one
/// `presence`, and one nothing.
const THREE_PANES_USDA: &str = r#"#usda 1.0
(
    defaultPrim = "World"
)

def Xform "World"
{
    def Mesh "Glass" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        rel material:binding = </World/Looks/Glass>
    }

    def Mesh "Ghost" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(2, 0, 0), (3, 0, 0), (2, 1, 0)]
        rel material:binding = </World/Looks/Ghost>
    }

    def Mesh "Plain" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(4, 0, 0), (5, 0, 0), (4, 1, 0)]
        rel material:binding = </World/Looks/Plain>
    }

    def Scope "Looks"
    {
        def Material "Glass"
        {
            token outputs:surface.connect = </World/Looks/Glass/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                float inputs:opacity = 0.5
                token inputs:opacityMode = "transparent"
                token outputs:surface
            }
        }

        def Material "Ghost"
        {
            token outputs:surface.connect = </World/Looks/Ghost/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                float inputs:opacity = 0.5
                token inputs:opacityMode = "presence"
                token outputs:surface
            }
        }

        def Material "Plain"
        {
            token outputs:surface.connect = </World/Looks/Plain/Surface.outputs:surface>

            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                float inputs:opacity = 0.5
                token outputs:surface
            }
        }
    }
}
"#;

fn opacity_mode_of(drawing: &SceneDrawing, mesh: &str) -> OpacityMode {
    let mesh = drawing
        .meshes
        .iter()
        .find(|drawn| drawn.path == mesh)
        .unwrap_or_else(|| panic!("no mesh {mesh} in {:?}", drawing.meshes));
    drawing.materials[mesh.material.expect("a bound material")].opacity_mode
}

#[test]
fn each_material_hands_on_the_opacity_mode_it_names_and_transparent_where_it_names_none() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("panes.usda");
    std::fs::write(&source, THREE_PANES_USDA).unwrap();

    let drawing = SceneStage::open(&source, "", &folder.path().join("scratch"))
        .unwrap()
        .drawing()
        .unwrap();

    assert_eq!(
        opacity_mode_of(&drawing, "/World/Glass"),
        OpacityMode::Transparent
    );
    assert_eq!(
        opacity_mode_of(&drawing, "/World/Ghost"),
        OpacityMode::Presence
    );
    assert_eq!(
        opacity_mode_of(&drawing, "/World/Plain"),
        OpacityMode::Transparent,
        "the Preview Surface's fallback"
    );
}
