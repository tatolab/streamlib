// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The grid Scene Render's vertex stage lays a live face over: each corner a place on the box
//! the face points fill in the video, which the vertex stage moves to the face's depth there.

use super::{corners_per_grid, grid_corners};
use crate::scene_drawing::{DrawnCamera, DrawnFace, DrawnMesh, SceneDrawing};

/// How many cells a face's grid has along each side: about as many as the face points are
/// across a face, so a cell is about as wide as the points are apart.
pub const FACE_GRID_CELLS: usize = 24;

/// How many corners a face's grid takes.
pub(super) const CORNERS_PER_FACE: usize = corners_per_grid(FACE_GRID_CELLS);

/// What the vertex stage takes a face's points to where the camera sees them with, which its
/// mesh record holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FaceProjection {
    /// The tangents of half the camera's angles of view across and up, then the depth of the
    /// middle of the face's points in centimeters.
    pub lens_and_depth: [f32; 3],
    /// The plane the face hides nothing in front of, as `DrawnFace::front_plane` says.
    pub front_plane: [f32; 4],
}

/// The camera the face points of `drawing` are seen through, which its face grids are laid out
/// for: the stage's first camera, when it is a perspective one.
fn seen_through(drawing: &SceneDrawing) -> Option<&DrawnCamera> {
    drawing
        .cameras
        .first()
        .filter(|camera| !camera.orthographic)
}

/// How many face grids `drawing` lays out: one for each face, and none without a perspective
/// camera to see the face points through.
pub(super) fn face_grid_count(drawing: &SceneDrawing) -> usize {
    seen_through(drawing).map_or(0, |_| drawing.faces.len())
}

/// The grid of each face of `drawing`, as `face_grid_count` counts them, with its projection.
pub(super) fn face_grids(drawing: &SceneDrawing) -> Vec<(DrawnMesh, FaceProjection)> {
    let Some(camera) = seen_through(drawing) else {
        return Vec::new();
    };
    let [half_width, half_height] = camera.tan_half_angles();
    drawing
        .faces
        .iter()
        .map(|face| {
            let projection = FaceProjection {
                lens_and_depth: [half_width, half_height, face.points_depth]
                    .map(|value| value as f32),
                front_plane: face.front_plane.map(|value| value as f32),
            };
            (face_grid(face), projection)
        })
        .collect()
}

/// `face`'s grid, as the vertex stage reads it: each corner's position its place across and down
/// the box the face points fill, from 0 to 1, and its texture coordinates the middle of its cell,
/// which says whether any face point is near enough for the cell to be drawn.
fn face_grid(face: &DrawnFace) -> DrawnMesh {
    let cells = FACE_GRID_CELLS as f32;
    let (positions, texture_coordinates): (Vec<_>, Vec<_>) = grid_corners(FACE_GRID_CELLS)
        .map(|([cell_column, cell_row], [column, row])| {
            let place = [column as f32 / cells, row as f32 / cells, 0.0];
            let middle = [
                (cell_column as f32 + 0.5) / cells,
                (cell_row as f32 + 0.5) / cells,
            ];
            (place, middle)
        })
        .unzip();
    DrawnMesh {
        path: face.path.clone(),
        world: face.world,
        normals: vec![[0.0, 0.0, 1.0]; positions.len()].into(),
        tangents: super::flat_grid_tangents(positions.len()),
        positions: positions.into(),
        texture_coordinates: texture_coordinates.into(),
        second_texture_coordinates: None,
        material: None,
        display_color: [1.0; 3],
        double_sided: true,
        part: 0,
        corner_points: Vec::new().into(),
        blend_shapes: None,
        skin: None,
    }
}
