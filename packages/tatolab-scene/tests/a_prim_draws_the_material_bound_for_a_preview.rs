// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A prim bound to one material for a preview and another for every purpose draws the one for a
//! preview, as OpenUSD resolves the bindings.

use _native::scene_drawing::MaterialInput;
use _native::scene_stage::SceneStage;

/// The red of the material a triangle draws with, or `None` for one drawn with no material,
/// where `on_the_world` and `on_the_mesh` are bound on the prim above it and on itself.
fn red_drawn_with(on_the_world: &str, on_the_mesh: &str) -> Option<f32> {
    let material = |name: &str, red: f32| {
        format!(
            r#"
        def Material "{name}"
        {{
            token outputs:surface.connect = </World/Looks/{name}/Surface.outputs:surface>
            def Shader "Surface"
            {{
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = ({red}, 0, 0)
                token outputs:surface
            }}
        }}
"#
        )
    };
    let layer = format!(
        r#"#usda 1.0

def Xform "World"
{{
    {on_the_world}

    def Mesh "Triangle"
    {{
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        {on_the_mesh}
    }}

    def Scope "Looks"
    {{{}{}{}
    }}
}}
"#,
        material("Any", 0.25),
        material("Preview", 0.5),
        material("Full", 0.75),
    );
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("scene.usda");
    std::fs::write(&source, layer).unwrap();
    let drawing = SceneStage::open(&source, "", &folder.path().join("scratch"))
        .unwrap()
        .drawing()
        .unwrap();
    drawing
        .materials
        .first()
        .map(|material| match &material.base_color {
            MaterialInput::Value(color) => color[0],
            MaterialInput::Texture(_) => panic!("the material's color is a value"),
        })
}

const ANY: &str = "rel material:binding = </World/Looks/Any>";
const PREVIEW: &str = "rel material:binding:preview = </World/Looks/Preview>";
const FULL: &str = "rel material:binding:full = </World/Looks/Full>";

/// Fail-without-fix: 1,457 of the 1,458 meshes of ALab, bound for a preview and for a full
/// render, draw with no material.
#[test]
fn a_mesh_bound_for_a_preview_only_draws_that_material() {
    assert_eq!(red_drawn_with("", &format!("{FULL}\n{PREVIEW}")), Some(0.5));
}

#[test]
fn a_binding_for_a_preview_is_read_before_one_for_every_purpose() {
    assert_eq!(red_drawn_with("", &format!("{ANY}\n{PREVIEW}")), Some(0.5));
}

#[test]
fn a_binding_for_a_preview_above_a_mesh_is_read_before_the_meshs_own() {
    assert_eq!(red_drawn_with(PREVIEW, ANY), Some(0.5));
}

#[test]
fn a_mesh_with_no_binding_for_a_preview_draws_the_one_for_every_purpose() {
    assert_eq!(red_drawn_with(FULL, ANY), Some(0.25));
}

/// Fail-without-fix: the mesh draws its own material, 0.25, or 0.5 where both are for a preview.
#[test]
fn a_binding_stronger_than_descendants_is_drawn_over_the_meshs_own() {
    let stronger =
        |binding: &str| format!("{binding} (\n bindMaterialAs = \"strongerThanDescendants\"\n)");
    let full_for_every_purpose = "rel material:binding = </World/Looks/Full>";
    let full_for_a_preview = "rel material:binding:preview = </World/Looks/Full>";

    assert_eq!(
        red_drawn_with(&stronger(full_for_every_purpose), ANY),
        Some(0.75)
    );
    assert_eq!(
        red_drawn_with(&stronger(full_for_a_preview), PREVIEW),
        Some(0.75)
    );
    assert_eq!(red_drawn_with(full_for_a_preview, PREVIEW), Some(0.5));
}
