// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Corners that hold the same are drawn as one vertex, and no triangle is drawn otherwise for it.

use std::ops::Range;

use super::tests::a_triangle;
use super::{DrawingTextures, EarlierLayout, FACES_OFFSET, FLOATS_PER_CORNER};
use crate::scene_drawing::{DrawnMesh, SceneDrawing};

/// Two triangles of a square that is folded along the edge they share, whose normals are smooth
/// across it, so its two corners hold the same but for the front of their triangles.
fn a_folded_square(path: &str, double_sided: bool) -> DrawnMesh {
    let corners = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
    ];
    DrawnMesh {
        positions: corners.into(),
        normals: [[0.0, 0.0, 1.0]; 6].into(),
        texture_coordinates: corners.map(|[x, y, _]| [x, y]).into(),
        tangents: [[1.0, 0.0, 0.0, 1.0]; 6].into(),
        corner_points: [0, 1, 2, 3, 2, 1].into(),
        double_sided,
        ..a_triangle(path, None)
    }
}

/// The front of the triangle `corner` is of, and all else its floats hold.
fn corner(textures: &DrawingTextures, corner: u32) -> (Vec<f32>, Vec<f32>) {
    const FRONT: Range<usize> = FACES_OFFSET - 3..FACES_OFFSET;
    let floats =
        &textures.vertices.floats[corner as usize * FLOATS_PER_CORNER..][..FLOATS_PER_CORNER];
    (
        floats[FRONT].to_vec(),
        [&floats[..FRONT.start], &floats[FRONT.end..]].concat(),
    )
}

fn of(meshes: Vec<DrawnMesh>) -> DrawingTextures {
    let drawing = SceneDrawing {
        meshes,
        ..SceneDrawing::default()
    };
    DrawingTextures::of(&drawing, EarlierLayout::default())
}

#[test]
fn a_mesh_that_shows_either_side_shares_every_corner_its_triangles_meet_at() {
    let textures = of(vec![a_folded_square("/Cloth", true)]);

    assert_eq!(textures.vertices.vertex_of_each_corner, [0, 1, 2, 3, 2, 1]);
}

#[test]
fn a_single_sided_triangle_keeps_its_own_front_in_its_first_corner() {
    let mut again = a_folded_square("/Box", false);
    // The second triangle starts at a corner the first one holds too, with another front.
    again.positions = [0, 1, 2, 5, 3, 4].map(|at| again.positions[at]).into();
    again.texture_coordinates = [0, 1, 2, 5, 3, 4]
        .map(|at| again.texture_coordinates[at])
        .into();
    again.corner_points = [0, 1, 2, 1, 3, 2].into();
    let textures = of(vec![again]);

    let vertices = &textures.vertices.vertex_of_each_corner;
    assert_eq!(vertices, &[0, 3, 2, 3, 4, 2]);
    for (index, &vertex) in (0..).zip(vertices) {
        let (own, drawn) = (corner(&textures, index), corner(&textures, vertex));
        assert_eq!(own.1, drawn.1, "corner {index} is drawn as it was laid out");
        if index % 3 == 0 {
            assert_eq!(
                own.0, drawn.0,
                "corner {index} says which way its triangle faces"
            );
        }
    }
}

#[test]
fn no_corner_is_drawn_as_one_of_another_mesh() {
    let textures = of(vec![
        a_folded_square("/One", true),
        a_folded_square("/Other", true),
    ]);

    assert_eq!(
        textures.vertices.vertex_of_each_corner,
        [0, 1, 2, 3, 2, 1, 6, 7, 8, 9, 8, 7]
    );
}

#[test]
fn a_mesh_that_reads_a_second_set_of_coordinates_by_the_corner_shares_none() {
    let textures = of(vec![DrawnMesh {
        second_texture_coordinates: Some([[0.0; 2]; 6].into()),
        ..a_folded_square("/Lightmapped", true)
    }]);

    assert_eq!(textures.vertices.vertex_of_each_corner, [0, 1, 2, 3, 4, 5]);
}
