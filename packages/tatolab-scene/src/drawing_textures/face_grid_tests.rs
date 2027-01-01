// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each live face is laid out as a grid the vertex stage lays over the face points, right after
//! the head occluders, its record holding the camera's angles of view and the face's depth.

use super::tests::texel;
use super::*;
use crate::scene_drawing::{DrawnCamera, DrawnFace, DrawnMesh};

fn a_camera(orthographic: bool) -> DrawnCamera {
    DrawnCamera {
        path: "/World/Shot".to_owned(),
        world: Mat4d::translation([1.0, 2.0, 0.0]),
        orthographic,
        focal_length: 20.0,
        horizontal_aperture: 32.0,
        vertical_aperture: 18.0,
        clipping_range: [0.1, 100.0],
        f_stop: 0.0,
        focus_distance: 0.0,
    }
}

fn a_face_filter_drawing(camera: Option<DrawnCamera>) -> SceneDrawing {
    let occluder = DrawnMesh {
        path: "/World/Face/Head".to_owned(),
        world: Mat4d::IDENTITY,
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].into(),
        normals: vec![[0.0, 0.0, 1.0]; 3].into(),
        texture_coordinates: vec![[0.0; 2]; 3].into(),
        second_texture_coordinates: None,
        tangents: vec![FLAT_GRID_TANGENT; 3].into(),
        material: None,
        display_color: [1.0; 3],
        double_sided: true,
        part: 0,
        corner_points: Vec::new().into(),
        blend_shapes: None,
        skin: None,
    };
    SceneDrawing {
        meshes: vec![DrawnMesh {
            path: "/World/Face/Glasses".to_owned(),
            ..occluder.clone()
        }],
        occluders: vec![occluder],
        faces: vec![DrawnFace {
            path: "/World/Face/Head".to_owned(),
            world: Mat4d::scale([0.01; 3]) * Mat4d::translation([1.0, 2.0, 0.0]),
            points_depth: 52.5,
            front_plane: [0.0, 0.6, 0.8, -40.0],
        }],
        cameras: camera.into_iter().collect(),
        ..SceneDrawing::default()
    }
}

fn record_texel(textures: &DrawingTextures, record: usize, within: usize) -> [f32; 4] {
    texel(&textures.records, record * TEXELS_PER_MESH + within)
}

fn corner(textures: &DrawingTextures, index: usize) -> &[f32] {
    &textures.vertices.floats[index * FLOATS_PER_CORNER..(index + 1) * FLOATS_PER_CORNER]
}

#[test]
fn a_face_is_laid_out_after_its_occluder_as_a_face_grid_taking_camera_centimeters_into_the_stage() {
    let drawing = a_face_filter_drawing(Some(a_camera(false)));
    let textures = DrawingTextures::of(&drawing, EarlierLayout::default());

    assert_eq!(
        *textures.mesh_paths,
        [
            "/World/Face/Head",
            "/World/Face/Head",
            "/World/Face/Glasses"
        ]
    );
    assert_eq!(record_texel(&textures, 0, 8)[3], GRID_KIND_OCCLUDER as f32);
    assert_eq!(record_texel(&textures, 1, 8)[3], GRID_KIND_FACE as f32);
    assert_eq!(
        record_texel(&textures, 1, 7),
        [-1.0, 1.0, 0.0, -40.0],
        "no material, double-sided, no card, and its front plane's offset"
    );
    assert_eq!(
        record_texel(&textures, 1, 8),
        [0.0, 0.6, 0.8, GRID_KIND_FACE as f32],
        "which way the face looks, then its kind"
    );
    let world = drawing.faces[0].world;
    for row in 0..4 {
        let expected: [f32; 4] = std::array::from_fn(|column| world[(row, column)] as f32);
        assert_eq!(record_texel(&textures, 1, row), expected);
    }
    let projection: Vec<f32> = (4..7)
        .map(|row| record_texel(&textures, 1, row)[3])
        .collect();
    assert_eq!(
        projection,
        [0.8, 0.45, 52.5],
        "after its normal rows: the tangent of half of each angle, then the face's depth"
    );
    assert_eq!(
        record_texel(&textures, 0, 4)[3],
        0.0,
        "an occluder holds no projection"
    );
    assert_eq!(textures.corner_count, 3 + CORNERS_PER_FACE + 3);
    assert!(
        textures.bounds.is_some_and(|bounds| bounds.max().x < 1.5),
        "a face is not framed"
    );
}

#[test]
fn each_corner_of_a_face_grid_holds_its_place_and_its_cells_middle() {
    let textures = DrawingTextures::of(
        &a_face_filter_drawing(Some(a_camera(false))),
        EarlierLayout::default(),
    );
    let cells = FACE_GRID_CELLS as f32;

    // The face grid's corners come after the occluder's triangle; its first cell's third corner
    // is a cell across and down.
    let third = corner(&textures, 3 + 2);
    assert_eq!(third[0..4], [1.0 / cells, 1.0 / cells, 0.0, 1.0]);
    assert_eq!(third[7..9], [0.5 / cells, 0.5 / cells]);
    let last = corner(&textures, 3 + CORNERS_PER_FACE - 1);
    assert_eq!(last[0..2], [(cells - 1.0) / cells, 1.0]);
    assert_eq!(last[7..9], [(cells - 0.5) / cells, (cells - 0.5) / cells]);
}

#[test]
fn a_face_is_laid_out_only_through_a_perspective_camera() {
    for camera in [None, Some(a_camera(true))] {
        let textures =
            DrawingTextures::of(&a_face_filter_drawing(camera), EarlierLayout::default());

        assert_eq!(
            *textures.mesh_paths,
            ["/World/Face/Head", "/World/Face/Glasses"]
        );
        assert_eq!(textures.corner_count, 6);
    }
}
