// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage measures the box a prim's meshes fill in the prim's own space.

use _native::scene_refusal::SceneRefusal;
use _native::scene_stage::SceneStage;
use openusd::gf::Vec3d;

const A_MOVED_CRATE_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    double3 xformOp:translate = (50, 0, 0)
    uniform token[] xformOpOrder = ["xformOp:translate"]

    def Xform "Crate"
    {
        double3 xformOp:translate = (1, 2, 3)
        float3 xformOp:scale = (10, 10, 10)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:scale"]

        def Cube "Body"
        {
            double size = 2
        }

        def Cube "Lid"
        {
            double size = 1
            double3 xformOp:translate = (0, 1.5, 0)
            uniform token[] xformOpOrder = ["xformOp:translate"]
        }

        def Cube "Hidden"
        {
            double size = 40
            token visibility = "invisible"
        }
    }

    def Cube "CrateBeside"
    {
        double size = 90
    }

    def Xform "Empty"
    {
    }
}
"#;

#[test]
fn a_prims_box_holds_what_it_draws_before_its_own_transform_sizes_and_places_it() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("crate.usda");
    std::fs::write(&source, A_MOVED_CRATE_USDA).unwrap();
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let filled = stage.own_box_of("/World/Crate").unwrap().unwrap();

    let near = |a: Vec3d, b: [f64; 3]| {
        (a.x - b[0]).abs() < 1e-6 && (a.y - b[1]).abs() < 1e-6 && (a.z - b[2]).abs() < 1e-6
    };
    assert!(near(filled.min(), [-1.0, -1.0, -1.0]), "{filled:?}");
    assert!(near(filled.max(), [1.0, 2.0, 1.0]), "{filled:?}");
    assert!(stage.own_box_of("/World/Empty").unwrap().is_none());
    assert!(matches!(
        stage.own_box_of("/World/Gone"),
        Err(SceneRefusal::NoSuchPrim { .. })
    ));
}

const A_TILE_USDA: &str = r#"#usda 1.0
def Xform "Floor"
{
    float3 xformOp:scale = (10, 10, 10)
    uniform token[] xformOpOrder = ["xformOp:scale"]

    def Mesh "Tile"
    {
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1), (0, 1, 0)]
        int[] faceVertexCounts = [4, 3, 3]
        int[] faceVertexIndices = [0, 1, 2, 3, 0, 1, 9, 0, 1, 4]
        double3 xformOp:translate = (0, 2, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"#;

#[test]
fn a_prims_triangles_are_its_polygons_fanned_less_one_naming_a_point_it_has_not() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("tile.usda");
    std::fs::write(&source, A_TILE_USDA).unwrap();
    let stage = SceneStage::open(&source, "", &folder.path().join("scratch")).unwrap();

    let triangles = stage.own_triangles_of("/Floor").unwrap();

    let corners = triangles.iter().flatten().map(|at| [at.x, at.y, at.z]);
    let expected = [
        [0.0, 2.0, 0.0],
        [1.0, 2.0, 0.0],
        [1.0, 2.0, 1.0],
        [0.0, 2.0, 0.0],
        [1.0, 2.0, 1.0],
        [0.0, 2.0, 1.0],
        [0.0, 2.0, 0.0],
        [1.0, 2.0, 0.0],
        [0.0, 3.0, 0.0],
    ];
    assert_eq!(corners.collect::<Vec<_>>(), expected);
}
