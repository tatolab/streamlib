// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The grid of triangles each camera card is drawn as, and the box it can reach.

use super::{CARD_GRID_CELLS, flat_grid_tangents, grid_corners};
use crate::scene_drawing::{DrawnCard, DrawnMesh, UpAxis};

/// The widest a card's video is taken to be for its height, as 16:9 is, for the bounds a
/// scene is framed by: the vertex stage widens the card to its video's shape, which the
/// drawing does not know.
pub(super) const CARD_WIDEST_ASPECT: f32 = 16.0 / 9.0;

/// The corners of the box `card` can reach in its own space: as wide as the widest video it
/// is taken to show, as tall as its height, and out along its front as far as its relief
/// pushes it.
pub(super) fn card_reach(card: &DrawnCard, up_axis: UpAxis) -> [[f32; 3]; 8] {
    let half_width = card.height * CARD_WIDEST_ASPECT / 2.0;
    let out = [card.relief.min(0.0), card.relief.max(0.0)];
    std::array::from_fn(|corner| {
        let across = if corner & 1 == 0 {
            -half_width
        } else {
            half_width
        };
        let up = if corner & 2 == 0 { 0.0 } else { card.height };
        let toward_the_front = out[corner >> 2];
        match up_axis {
            UpAxis::Y => [across, up, toward_the_front],
            UpAxis::Z => [across, -toward_the_front, up],
        }
    })
}

/// `card` as a grid of triangles standing on its origin along `up_axis`, `card.height` tall
/// and square, its front facing +Z in a Y-up stage and -Y in a Z-up one. The vertex stage
/// widens it to its video's shape and pushes it into relief by its depth picture.
pub(super) fn card_grid(card: &DrawnCard, up_axis: UpAxis) -> DrawnMesh {
    let cells = CARD_GRID_CELLS as f32;
    let place = |column: usize, row: usize| {
        let (u, v) = (column as f32 / cells, row as f32 / cells);
        let across = (u - 0.5) * card.height;
        let up = v * card.height;
        let position = match up_axis {
            UpAxis::Y => [across, up, 0.0],
            UpAxis::Z => [across, 0.0, up],
        };
        (position, [u, v])
    };
    let normal = match up_axis {
        UpAxis::Y => [0.0, 0.0, 1.0],
        UpAxis::Z => [0.0, -1.0, 0.0],
    };
    // Counter-clockwise seen from the front.
    let (positions, texture_coordinates): (Vec<_>, Vec<_>) = grid_corners(CARD_GRID_CELLS)
        .map(|(_, [column, row])| place(column, row))
        .unzip();
    DrawnMesh {
        path: card.path.clone(),
        world: card.world,
        normals: vec![normal; positions.len()].into(),
        tangents: flat_grid_tangents(positions.len()),
        positions: positions.into(),
        texture_coordinates: texture_coordinates.into(),
        second_texture_coordinates: None,
        material: None,
        // The record's color, which a card's video is multiplied by.
        display_color: card.video_gain,
        double_sided: true,
        part: 0,
        corner_points: Vec::new().into(),
        blend_shapes: None,
        skin: None,
    }
}
