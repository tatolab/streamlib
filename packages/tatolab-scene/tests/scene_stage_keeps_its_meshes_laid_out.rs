// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage reads each mesh's triangles once while its geometry stays the same, and a
//! drawing keeps the vertices of the one before while it draws the same grids of the same
//! geometry: a wire that only moves a mesh lays out its records alone.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use _native::drawing_textures::{DrawingTextures, EarlierLayout};
use _native::scene_stage::SceneStage;

const A_TILE_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    def Mesh "Tile"
    {
        double3 xformOp:translate = (0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
    }
}
"#;

const THE_TILE_STRETCHED: &str = r#"#usda 1.0
over "World"
{
    over "Tile"
    {
        point3f[] points = [(0, 0, 0), (2, 0, 0), (2, 1, 0), (0, 1, 0)]
    }
}
"#;

fn a_tile(folder: &Path) -> PathBuf {
    let path = folder.join("tile.usda");
    std::fs::write(&path, A_TILE_USDA).unwrap();
    path
}

fn a_tile_stage(folder: &Path) -> SceneStage {
    SceneStage::open(&a_tile(folder), "", &folder.join("scratch")).unwrap()
}

/// `stage`'s drawing laid out, keeping what it may of `earlier`.
fn laid_out(stage: &SceneStage, earlier: Option<&DrawingTextures>) -> DrawingTextures {
    let earlier = earlier.map_or_else(EarlierLayout::default, DrawingTextures::earlier_layout);
    DrawingTextures::of(&stage.drawing().unwrap(), earlier)
}

#[test]
fn a_drawing_of_the_same_geometry_shares_each_meshs_triangles() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_stage(folder.path());

    let first = stage.drawing().unwrap();
    stage
        .drive("/World/Tile", "xformOp:translate", 2.0)
        .unwrap();
    let moved = stage.drawing().unwrap();

    let (first, moved) = (&first.meshes[0], &moved.meshes[0]);
    assert!(Arc::ptr_eq(&first.positions, &moved.positions));
    assert!(Arc::ptr_eq(&first.normals, &moved.normals));
    assert!(Arc::ptr_eq(
        &first.texture_coordinates,
        &moved.texture_coordinates
    ));
    assert!(Arc::ptr_eq(&first.corner_points, &moved.corner_points));
    assert_ne!(first.world, moved.world, "the move is read every drawing");
}

#[test]
fn a_moved_mesh_keeps_the_vertices_and_its_bounds_move_with_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_stage(folder.path());

    let first = laid_out(&stage, None);
    stage
        .drive("/World/Tile", "xformOp:translate", 2.0)
        .unwrap();
    let moved = laid_out(&stage, Some(&first));

    assert!(Arc::ptr_eq(&first.vertices, &moved.vertices));
    assert_eq!(moved.corner_count, 6);
    // The mesh record's first four texels are its transform's rows, the last its translation.
    let translation_x = |textures: &DrawingTextures| textures.records.texels[12];
    assert_eq!(translation_x(&first), 0.0);
    assert_eq!(translation_x(&moved), 2.0, "the move lands in the records");
    let (first, moved) = (first.bounds.unwrap(), moved.bounds.unwrap());
    assert_eq!(moved.min(), first.min() + [2.0; 3].into());
    assert_eq!(moved.max(), first.max() + [2.0; 3].into());
}

/// An override layer standing the tile at `x`, which says `also` of it too.
fn the_tile_at(x: f64, also: &str) -> String {
    format!(
        "#usda 1.0\nover \"World\"\n{{\n    over \"Tile\"\n    {{\n        \
         double3 xformOp:translate = ({x}, 0, 0)\n        \
         uniform token[] xformOpOrder = [\"xformOp:translate\"]\n        {also}\n    }}\n}}\n"
    )
}

#[test]
fn an_override_layer_that_hides_or_shows_a_mesh_reads_no_mesh_again() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_stage(folder.path());
    let first = Arc::clone(&stage.drawing().unwrap().meshes[0].positions);

    for also in [
        "token visibility = \"inherited\"",
        "token visibility = \"invisible\"",
    ] {
        stage.replace_overrides(&the_tile_at(2.0, also)).unwrap();
        let drawn = stage.drawing().unwrap().meshes.len();
        assert_eq!(drawn, usize::from(also.contains("inherited")), "{also}");

        stage.replace_overrides(&the_tile_at(2.0, "")).unwrap();
        let shown = stage.drawing().unwrap();
        assert!(
            Arc::ptr_eq(&first, &shown.meshes[0].positions),
            "read again after {also}"
        );
    }
}

#[test]
fn an_override_layer_that_only_moves_a_mesh_reads_no_mesh_again() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_stage(folder.path());
    let positions = |drawing: &_native::scene_drawing::SceneDrawing| {
        (
            Arc::clone(&drawing.meshes[0].positions),
            drawing.meshes[0].world,
        )
    };
    let (first, world) = positions(&stage.drawing().unwrap());

    for overrides in [the_tile_at(2.0, ""), the_tile_at(3.0, ""), String::new()] {
        stage.replace_overrides(&overrides).unwrap();
        let (kept, moved) = positions(&stage.drawing().unwrap());
        assert!(Arc::ptr_eq(&first, &kept), "read again for {overrides:?}");
        assert_eq!(moved == world, overrides.is_empty(), "{overrides:?}");
    }
}

#[test]
fn an_override_layer_that_reshapes_or_rebinds_a_mesh_reads_it_again() {
    for also in [
        "point3f[] points = [(0, 0, 0), (2, 0, 0), (2, 1, 0), (0, 1, 0)]",
        "color3f[] primvars:displayColor = [(1, 0, 0)]",
        "rel material:binding = </World/Paint>",
        "int[] faceVertexIndices.timeSamples = { 0: [0, 1, 2, 3] }",
    ] {
        let folder = tempfile::tempdir().unwrap();
        let stage = a_tile_stage(folder.path());
        stage.replace_overrides(&the_tile_at(2.0, "")).unwrap();
        let first = Arc::clone(&stage.drawing().unwrap().meshes[0].positions);

        stage.replace_overrides(&the_tile_at(2.0, also)).unwrap();
        let with = Arc::clone(&stage.drawing().unwrap().meshes[0].positions);
        stage.replace_overrides(&the_tile_at(2.0, "")).unwrap();
        let without = Arc::clone(&stage.drawing().unwrap().meshes[0].positions);

        assert!(!Arc::ptr_eq(&first, &with), "kept with {also}");
        assert!(!Arc::ptr_eq(&with, &without), "kept without {also}");
    }
}

/// An override layer whose material's reader says `varname`, and whose prims `Left` and `Right`
/// stand in the order `prims` names them.
fn a_reader_and_prims(varname: &str, prims: [&str; 2]) -> String {
    format!(
        "#usda 1.0\nover \"World\"\n{{\n    def Shader \"Reader\"\n    {{\n        {varname}\n    \
         }}\n    over \"{}\"\n    {{\n    }}\n    over \"{}\"\n    {{\n    }}\n}}\n",
        prims[0], prims[1]
    )
}

#[test]
fn an_override_layer_that_chooses_other_coordinates_or_reorders_prims_reads_the_meshes_again() {
    let (in_order, reordered) = (["Left", "Right"], ["Right", "Left"]);
    let as_first = a_reader_and_prims("string inputs:varname = \"st\"", in_order);
    for (changed, read_again) in [
        (
            a_reader_and_prims("string inputs:varname = \"st1\"", in_order),
            true,
        ),
        (
            a_reader_and_prims(
                "string inputs:varname.connect = </World.inputs:set>",
                in_order,
            ),
            true,
        ),
        (
            a_reader_and_prims("string inputs:varname = \"st\"", reordered),
            true,
        ),
        (as_first.clone(), false),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let stage = a_tile_stage(folder.path());
        stage.replace_overrides(&as_first).unwrap();
        let first = Arc::clone(&stage.drawing().unwrap().meshes[0].positions);

        stage.replace_overrides(&changed).unwrap();
        let then = Arc::clone(&stage.drawing().unwrap().meshes[0].positions);

        assert_eq!(!Arc::ptr_eq(&first, &then), read_again, "{changed}");
    }
}

#[test]
fn an_edit_that_leaves_the_corners_as_they_were_keeps_the_vertices_number() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_stage(folder.path());

    let first = laid_out(&stage, None);
    // A display color may change the geometry as far as the stage knows, so the vertices are
    // laid out again, and found the same.
    stage
        .drive("/World/Tile", "primvars:displayColor", 0.5)
        .unwrap();
    let recolored = laid_out(&stage, Some(&first));
    let after = laid_out(&stage, Some(&recolored));

    assert_eq!(recolored.vertices.generation, first.vertices.generation);
    assert!(
        Arc::ptr_eq(&recolored.vertices, &after.vertices),
        "laid out once for the new geometry, then kept"
    );
}

#[test]
fn changed_corners_are_laid_out_again_with_a_new_number() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_stage(folder.path());

    let first = laid_out(&stage, None);
    stage.replace_overrides(THE_TILE_STRETCHED).unwrap();
    let stretched = laid_out(&stage, Some(&first));

    assert_ne!(stretched.vertices.generation, first.vertices.generation);
    assert_ne!(stretched.vertices.floats, first.vertices.floats);
    assert_eq!(stretched.bounds.unwrap().max().x, 2.0);
}

const A_TILE_ON_A_STAND_BESIDE_A_LAMP_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    def Xform "Stand"
    {
        double3 xformOp:translate = (0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Mesh "Tile"
        {
            point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
            int[] faceVertexCounts = [4]
            int[] faceVertexIndices = [0, 1, 2, 3]
        }
    }

    def Xform "Lamp"
    {
        double3 xformOp:translate = (0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def SphereLight "Bulb"
        {
        }
    }
}
"#;

fn a_tile_on_a_stand_beside_a_lamp(folder: &Path) -> SceneStage {
    let path = folder.join("stand.usda");
    std::fs::write(&path, A_TILE_ON_A_STAND_BESIDE_A_LAMP_USDA).unwrap();
    SceneStage::open(&path, "", &folder.join("scratch")).unwrap()
}

#[test]
fn a_moved_prims_meshes_are_placed_from_the_last_drawing_as_a_drawing_of_the_stage_places_them() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_on_a_stand_beside_a_lamp(folder.path());

    let first = laid_out(&stage, None);
    stage
        .drive("/World/Stand", "xformOp:translate", 2.0)
        .unwrap();
    let prims = stage
        .prims_moved(&[("/World/Stand".to_owned(), "xformOp:translate".to_owned())])
        .unwrap()
        .expect("the stand holds a mesh alone");

    assert_eq!(
        prims.worlds.keys().collect::<Vec<_>>(),
        ["/World/Stand/Tile"],
        "each mesh under the moved prim"
    );
    assert_eq!(
        prims.worlds["/World/Stand/Tile"],
        stage.world_transform_of("/World/Stand/Tile").unwrap()
    );
    assert_eq!(
        first.with_prims_moved(&prims),
        Some(laid_out(&stage, Some(&first)))
    );
}

/// Mental-revert: without the lights' own way, a lamp that moves has the whole stage drawn again
/// for each picture it moves in.
#[test]
fn a_moved_light_is_placed_from_the_last_drawing_as_a_drawing_of_the_stage_places_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_on_a_stand_beside_a_lamp(folder.path());
    let moved = [("/World/Lamp".to_owned(), "xformOp:translate".to_owned())];

    let first = laid_out(&stage, None);
    stage
        .drive("/World/Lamp", "xformOp:translate", 2.0)
        .unwrap();
    let prims = stage.prims_moved(&moved).unwrap().unwrap();
    let placed = first.with_prims_moved(&prims);

    assert_eq!(placed, Some(laid_out(&stage, Some(&first))));
    assert_ne!(placed.unwrap().records, first.records);
    assert!(
        stage
            .prims_moved(&[("/World/Missing".to_owned(), "xformOp:translate".to_owned())])
            .is_err(),
        "a prim the stage does not define is refused"
    );
}

/// Mental-revert: a prim that moves under another would be placed by its own transform and its
/// parent's before the move, or read once for each of the two.
#[test]
fn a_prim_that_moves_under_another_that_moves_is_placed_by_both() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("arm.usda");
    std::fs::write(
        &path,
        A_TILE_ON_A_STAND_BESIDE_A_LAMP_USDA.replace(
            "def Mesh \"Tile\"\n        {",
            "def Mesh \"Tile\"\n        {\n            double3 xformOp:translate = (0, 0, 0)\n            uniform token[] xformOpOrder = [\"xformOp:translate\"]",
        ),
    )
    .unwrap();
    let stage = SceneStage::open(&path, "", &folder.path().join("scratch")).unwrap();
    let first = laid_out(&stage, None);
    let moved = ["/World/Stand", "/World/Stand/Tile"]
        .map(|prim| (prim.to_owned(), "xformOp:translate".to_owned()));
    for (prim, attribute) in &moved {
        stage.drive(prim, attribute, 2.0).unwrap();
    }

    let prims = stage.prims_moved(&moved).unwrap().unwrap();

    assert_eq!(prims.worlds.len(), 1);
    assert_eq!(
        prims.worlds["/World/Stand/Tile"].transform([0.0; 3].into()),
        [4.0; 3].into()
    );
    assert_eq!(
        first.with_prims_moved(&prims),
        Some(laid_out(&stage, Some(&first)))
    );
}

/// Mental-revert: the prims under a moved one are read once for all its pictures, so without
/// reading them again after another edit, a tile set down elsewhere on its moving stand jumps back.
#[test]
fn what_a_moved_prim_holds_is_read_again_once_something_else_places_it() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_on_a_stand_beside_a_lamp(folder.path());
    let moved = [("/World/Stand".to_owned(), "xformOp:translate".to_owned())];
    let the_tile_stands_where_a_drawing_puts_it = |stand: f64| {
        stage
            .drive("/World/Stand", "xformOp:translate", stand)
            .unwrap();
        let prims = stage.prims_moved(&moved).unwrap().unwrap();
        let placed = stage.world_transform_of("/World/Stand/Tile").unwrap();
        assert_eq!(prims.worlds["/World/Stand/Tile"], placed);
        placed.transform([0.0; 3].into()).x
    };

    assert_eq!(the_tile_stands_where_a_drawing_puts_it(1.0), 1.0);
    assert_eq!(the_tile_stands_where_a_drawing_puts_it(2.0), 2.0);
    stage
        .replace_overrides(
            "#usda 1.0\nover \"World\"\n{\n    over \"Stand\"\n    {\n        over \"Tile\"\n        {\n            double3 xformOp:translate = (5, 0, 0)\n            uniform token[] xformOpOrder = [\"xformOp:translate\"]\n        }\n    }\n}\n",
        )
        .unwrap();
    assert_eq!(the_tile_stands_where_a_drawing_puts_it(3.0), 8.0);
    stage
        .drive("/World/Stand/Tile", "xformOp:translate", 7.0)
        .unwrap();
    assert_eq!(the_tile_stands_where_a_drawing_puts_it(3.0), 10.0);
    stage
        .stop_driving("/World/Stand/Tile", "xformOp:translate")
        .unwrap();
    assert_eq!(the_tile_stands_where_a_drawing_puts_it(3.0), 8.0);
}

const A_CHARACTER_A_CARD_AND_AN_OCCLUDER_USDA: &str = r#"#usda 1.0
def Xform "World"
{
    def SkelRoot "Character"
    {
        def Skeleton "Skeleton"
        {
            double3 xformOp:translate = (0, 0, 0)
            uniform token[] xformOpOrder = ["xformOp:translate"]
        }
    }

    def Xform "Easel"
    {
        double3 xformOp:translate = (0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def CameraCard "Card"
        {
        }
    }

    def Xform "Head"
    {
        double3 xformOp:translate = (0, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def HeadOccluder "Occluder"
        {
        }
    }
}
"#;

/// Mental-revert: without the refusal of each prim type, its move would be placed as a move of
/// no mesh at all, and what it draws would stay put.
#[test]
fn a_moved_card_or_occluder_and_a_driven_value_other_than_a_transform_are_placed_only_by_a_drawing()
{
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("character.usda");
    std::fs::write(&path, A_CHARACTER_A_CARD_AND_AN_OCCLUDER_USDA).unwrap();
    let stage = SceneStage::open(&path, "", &folder.path().join("scratch")).unwrap();
    let moved = |prim: &str, attribute: &str| {
        stage
            .prims_moved(&[(prim.to_owned(), attribute.to_owned())])
            .unwrap()
    };

    for prim in ["/World/Easel", "/World/Head"] {
        assert_eq!(moved(prim, "xformOp:translate"), None, "{prim}");
    }
    assert_eq!(moved("/World/Easel", "primvars:displayOpacity"), None);
    assert!(moved("/World/Character", "xformOp:translate").is_some());
    // What poses a skeleton is an attribute of a skeleton.
    assert!(moved("/World/Character/Skeleton", "joint:Hip").is_some());
    assert_eq!(moved("/World/Character", "joint:Hip"), None);
    assert_eq!(moved("/World/Character", "translations"), None);
}
