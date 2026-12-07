// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The grid Scene Render's vertex stage lays a live face over: each corner a place on the box
//! the face points fill in the video, which the vertex stage moves to the face's depth there.

use crate::scene_drawing::{DrawnCamera, DrawnFace, DrawnMesh, SceneDrawing};

/// How many cells a face's grid has along each side: about as many as the face points are
/// across a face, so a cell is about as wide as the points are apart.
pub(super) const FACE_GRID_CELLS: usize = 24;

/// How many corners a face's grid takes.
pub(super) const CORNERS_PER_FACE: usize = FACE_GRID_CELLS * FACE_GRID_CELLS * 6;

/// The faces `drawing` lays out a grid for: every face, when the stage's camera, which the face
/// points are seen through, is a perspective one, and none otherwise.
pub(super) fn laid_out_faces(drawing: &SceneDrawing) -> &[DrawnFace] {
    match &drawing.camera {
        Some(camera) if !camera.orthographic => &drawing.faces,
        _ => &[],
    }
}

/// `face`'s grid, as the vertex stage reads it: each corner's position its place across and down
/// the box the face points fill, from 0 to 1; its texture coordinates the middle of its cell,
/// which says whether any face point is near enough for the cell to be drawn; and its normal the
/// tangents of half `camera`'s angles of view across and up, then the depth of the head's centre
/// in centimetres, which take the face points to where the camera sees them.
pub(super) fn face_grid(face: &DrawnFace, camera: &DrawnCamera) -> DrawnMesh {
    let cells = FACE_GRID_CELLS as f32;
    let [half_width, half_height] = camera.tan_half_angles();
    let lens = [half_width, half_height, face.head_depth].map(|value| value as f32);
    let mut positions = Vec::with_capacity(CORNERS_PER_FACE);
    let mut texture_coordinates = Vec::with_capacity(CORNERS_PER_FACE);
    for row in 0..FACE_GRID_CELLS {
        for column in 0..FACE_GRID_CELLS {
            let middle = [(column as f32 + 0.5) / cells, (row as f32 + 0.5) / cells];
            for (across, down) in [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)] {
                let place = [
                    (column + across) as f32 / cells,
                    (row + down) as f32 / cells,
                    0.0,
                ];
                positions.push(place);
                texture_coordinates.push(middle);
            }
        }
    }
    DrawnMesh {
        path: face.path.clone(),
        world: face.world,
        normals: vec![lens; positions.len()],
        positions,
        texture_coordinates,
        material: None,
        display_color: [1.0; 3],
        double_sided: true,
        corner_points: Vec::new(),
        blend_shapes: None,
        skin: None,
    }
}
