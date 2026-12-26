// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use openusd::usd;

use super::LeftOutOfInstances;
use crate::scene_drawing::{
    BoundGeometry, DecodedTextures, DrawnMesh, SceneDrawing, drawing_of_the_stage,
};
use crate::scene_stage::SceneStage;

/// A cup of two triangles with its material and a saucer of one, a quad outside any instance,
/// and two instances of the cup, the second moved 5 along x.
const TWO_CUPS: &str = r#"#usda 1.0

class Xform "_cup"
{
    def Mesh "Cup"
    {
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        rel material:binding = </_cup/Looks/Glaze>
    }

    def Mesh "Saucer"
    {
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0)]
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
    }

    def Scope "Looks"
    {
        def Material "Glaze"
        {
            token outputs:surface.connect = </_cup/Looks/Glaze/Surface.outputs:surface>
            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:diffuseColor = (0.25, 0, 0)
                token outputs:surface
            }
        }
    }
}

def Xform "World"
{
    def Xform "First" (
        inherits = </_cup>
        instanceable = true
    )
    {
    }

    def Xform "Second" (
        inherits = </_cup>
        instanceable = true
    )
    {
        double3 xformOp:translate = (5, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }

    def Mesh "Table"
    {
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
    }
}
"#;

/// A wire that moves an instance takes the meshes inside it along, without a new layout.
#[test]
fn moving_an_instance_moves_the_meshes_inside_it() {
    let folder = tempfile::tempdir().unwrap();
    let scene = folder.path().join("cups.usda");
    std::fs::write(&scene, TWO_CUPS).unwrap();
    let stage = SceneStage::open(&scene, "", &folder.path().join("scratch")).unwrap();

    let moved = [("/World/Second".to_owned(), "xformOp:translate".to_owned())];
    let worlds = stage.worlds_of_the_moved_meshes(&moved).unwrap().unwrap();

    let mut paths: Vec<_> = worlds.keys().map(String::as_str).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["/World/Second/Cup", "/World/Second/Saucer"]);
    assert_eq!(worlds["/World/Second/Cup"][(3, 0)], 5.0);
}

/// What is drawn of `TWO_CUPS` with room for `most_triangles`.
fn drawn_with_room_for(most_triangles: usize) -> SceneDrawing {
    drawn_of(TWO_CUPS, most_triangles)
}

/// What is drawn of `layer` with room for `most_triangles`.
fn drawn_of(layer: &str, most_triangles: usize) -> SceneDrawing {
    drawn_keeping(layer, most_triangles, &mut BoundGeometry::default())
}

fn drawn_keeping(layer: &str, most_triangles: usize, bound: &mut BoundGeometry) -> SceneDrawing {
    let folder = tempfile::tempdir().unwrap();
    let scene = folder.path().join("cups.usda");
    std::fs::write(&scene, layer).unwrap();
    let stage = usd::Stage::open(scene.to_str().unwrap()).unwrap();
    drawing_of_the_stage(
        &stage,
        &mut DecodedTextures::default(),
        bound,
        1,
        most_triangles,
    )
    .unwrap()
}

fn paths(drawing: &SceneDrawing) -> Vec<&str> {
    drawing
        .meshes
        .iter()
        .map(|mesh| mesh.path.as_str())
        .collect()
}

/// Fail-without-fix: neither cup nor saucer is drawn, only the table.
#[test]
fn each_mesh_in_an_instance_is_drawn_where_its_instance_stands() {
    let drawing = drawn_with_room_for(100);

    assert_eq!(
        paths(&drawing),
        [
            "/World/Table",
            "/World/First/Cup",
            "/World/First/Saucer",
            "/World/Second/Cup",
            "/World/Second/Saucer",
        ]
    );
    let across = |mesh: &DrawnMesh| mesh.world[(3, 0)];
    assert_eq!(
        drawing.meshes.iter().map(across).collect::<Vec<_>>(),
        [0.0, 0.0, 0.0, 5.0, 5.0]
    );
    assert_eq!(drawing.left_out_of_instances, LeftOutOfInstances::default());
}

#[test]
fn instances_of_one_object_share_its_geometry_and_its_material() {
    let drawing = drawn_with_room_for(100);

    let [_, first, _, second, _] = drawing.meshes.as_slice() else {
        panic!("a table, two cups and two saucers are drawn: {drawing:?}");
    };
    assert!(Arc::ptr_eq(&first.positions, &second.positions));
    assert_eq!(drawing.materials.len(), 1);
    assert_eq!([first.material, second.material], [Some(0), Some(0)]);
}

#[test]
fn a_mesh_in_an_instance_names_the_instance_an_edit_moves() {
    let drawing = drawn_with_room_for(100);

    assert_eq!(drawing.instance_of_mesh.len(), 4);
    assert_eq!(
        drawing.instance_of_mesh["/World/Second/Cup"],
        "/World/Second"
    );
}

/// The table and both saucers are four triangles, which leaves no room for a cup.
#[test]
fn with_too_little_room_the_smallest_are_drawn_and_the_rest_counted() {
    let drawing = drawn_with_room_for(5);

    assert_eq!(
        paths(&drawing),
        [
            "/World/Table",
            "/World/First/Saucer",
            "/World/Second/Saucer"
        ]
    );
    assert_eq!(
        drawing.left_out_of_instances,
        LeftOutOfInstances {
            meshes: 2,
            triangles: 4
        }
    );
}

/// The table and both saucers leave three triangles: enough for a cup of two, and not for one of
/// glass, whose faces turned away are drawn too. Fail-without-fix: the glaze no mesh is drawn
/// with is kept, or the shapes and skin of a cup left out.
#[test]
fn a_mesh_left_out_once_it_is_read_leaves_nothing_of_its_own_behind() {
    let of_glass = TWO_CUPS
        .replace(
            "rel material:binding",
            "uniform bool doubleSided = 1\n        rel material:binding",
        )
        .replace(
            "color3f inputs:diffuseColor",
            "float inputs:opacity = 0.5\n                color3f inputs:diffuseColor",
        );

    let mut bound = BoundGeometry::default();
    drawn_keeping(&of_glass, 100, &mut bound);
    let drawing = drawn_keeping(&of_glass, 7, &mut bound);

    assert_eq!(drawing.left_out_of_instances.meshes, 2);
    assert!(drawing.materials.is_empty(), "{:?}", drawing.materials);
    let mut kept: Vec<&str> = bound.meshes.keys().map(String::as_str).collect();
    kept.sort_unstable();
    let mut drawn = paths(&drawing);
    drawn.sort_unstable();
    assert_eq!(kept, drawn);
    assert_eq!(drawn_of(&of_glass, 100).materials.len(), 1);
}

/// Fail-without-fix: the cups' shapes and skins read while they had room are kept.
#[test]
fn a_mesh_drawn_before_and_left_out_unread_is_let_go_of() {
    let mut bound = BoundGeometry::default();
    drawn_keeping(TWO_CUPS, 100, &mut bound);

    drawn_keeping(TWO_CUPS, 5, &mut bound);

    assert_eq!(bound.meshes.len(), 3, "{:?}", bound.meshes.keys());
}
