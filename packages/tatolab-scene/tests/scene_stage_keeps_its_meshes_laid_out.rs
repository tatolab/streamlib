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

#[test]
fn an_edit_that_leaves_the_corners_as_they_were_keeps_the_vertices_number() {
    let folder = tempfile::tempdir().unwrap();
    let stage = a_tile_stage(folder.path());

    let first = laid_out(&stage, None);
    // A display colour may change the geometry as far as the stage knows, so the vertices are
    // laid out again, and found the same.
    stage
        .drive("/World/Tile", "primvars:displayColor", 0.5)
        .unwrap();
    let recoloured = laid_out(&stage, Some(&first));
    let after = laid_out(&stage, Some(&recoloured));

    assert_eq!(recoloured.vertices.generation, first.vertices.generation);
    assert!(
        Arc::ptr_eq(&recoloured.vertices, &after.vertices),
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
