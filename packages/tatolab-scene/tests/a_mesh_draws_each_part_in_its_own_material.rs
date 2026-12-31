// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh whose `GeomSubset`s bind materials to some of its faces draws each part in its own.

use _native::drawing_textures::{DrawingTextures, EarlierLayout};
use _native::scene_drawing::{DrawnMesh, MaterialInput, SceneDrawing};
use _native::scene_stage::SceneStage;

/// A mesh of three triangles side by side, at x 0, 1 and 2, holding `subsets`, with `binding` of
/// its own, over a `Stone`, a `Brick` and a `Glass` material of their own reds.
fn drawn_with(binding: &str, subsets: &str) -> SceneDrawing {
    let material = |name: &str, red: f32, opacity: f32| {
        format!(
            r#"
        def Material "{name}"
        {{
            token outputs:surface.connect = </World/Looks/{name}/Surface.outputs:surface>
            def Shader "Surface"
            {{
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = ({red}, 0, 0)
                float inputs:opacity = {opacity}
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
    def Mesh "Wall"
    {{
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 0), (2, 0, 0), (2, 1, 0), (3, 0, 0)]
        int[] faceVertexCounts = [3, 3, 3]
        int[] faceVertexIndices = [0, 1, 2, 1, 4, 3, 4, 6, 5]
        {binding}
        {subsets}
    }}

    def Scope "Looks"
    {{{}{}{}
    }}
}}
"#,
        material("Stone", 0.25, 1.0),
        material("Brick", 0.5, 1.0),
        material("Glass", 0.75, 0.5),
    );
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("scene.usda");
    std::fs::write(&source, layer).unwrap();
    SceneStage::open(&source, "", &folder.path().join("scratch"))
        .unwrap()
        .drawing()
        .unwrap()
}

fn subset(name: &str, family: &str, faces: &str, material: &str) -> String {
    format!(
        r#"
        def GeomSubset "{name}"
        {{
            uniform token elementType = "face"
            uniform token familyName = "{family}"
            int[] indices = [{faces}]
            rel material:binding = </World/Looks/{material}>
        }}
"#
    )
}

/// The first corner's x of each triangle of `mesh`, and the red it draws in.
fn triangles_and_red(drawing: &SceneDrawing, mesh: &DrawnMesh) -> (Vec<f32>, f32) {
    let MaterialInput::Value([red, ..]) = drawing.materials[mesh.material.unwrap()].base_color
    else {
        panic!("a material's color is a value");
    };
    let firsts = mesh.positions.iter().step_by(3).map(|corner| corner[0]);
    (firsts.collect(), red)
}

const STONE_ALL_OVER: &str = "rel material:binding = </World/Looks/Stone>";

/// Fail-without-fix: the whole wall is stone.
#[test]
fn each_subset_draws_its_faces_in_its_material_and_the_rest_in_the_meshs() {
    let drawing = drawn_with(
        STONE_ALL_OVER,
        &(subset("Bricks", "materialBind", "2", "Brick")
            + &subset("Panes", "materialBind", "0, 2, 9", "Glass")),
    );

    let drawn: Vec<_> = drawing
        .meshes
        .iter()
        .map(|mesh| {
            assert_eq!(mesh.path, "/World/Wall");
            (mesh.part, triangles_and_red(&drawing, mesh))
        })
        .collect();
    assert_eq!(
        drawn,
        [
            (0, (vec![1.0], 0.25)),
            (1, (vec![2.0], 0.5)),
            (2, (vec![0.0], 0.75)),
        ]
    );
}

#[test]
fn a_mesh_its_subsets_hold_every_face_of_reads_no_material_of_its_own() {
    let drawing = drawn_with(
        STONE_ALL_OVER,
        &subset("Bricks", "materialBind", "0, 1, 2", "Brick"),
    );

    assert_eq!(drawing.meshes.len(), 1);
    assert_eq!(drawing.materials.len(), 1);
    assert_eq!(
        triangles_and_red(&drawing, &drawing.meshes[0]),
        (vec![0.0, 1.0, 2.0], 0.5)
    );
}

#[test]
fn a_subset_of_another_family_leaves_the_mesh_whole() {
    let drawing = drawn_with(STONE_ALL_OVER, &subset("Edge", "selection", "1", "Brick"));

    assert_eq!(drawing.meshes.len(), 1);
    assert_eq!(drawing.meshes[0].positions.len(), 9);
}

/// The see-through part is laid out after the others, twice where the mesh is double-sided, and
/// every part is the one prim a pick finds.
#[test]
fn a_see_through_part_is_laid_out_after_the_solid_ones() {
    let drawing = drawn_with(
        STONE_ALL_OVER,
        &(subset("Panes", "materialBind", "0", "Glass")
            + &subset("Bricks", "materialBind", "1", "Brick")),
    );

    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(*textures.mesh_paths, ["/World/Wall"; 3]);
    assert_eq!(textures.see_through.len(), 1);
    assert_eq!(textures.see_through[0].first_corner, 6);
}
