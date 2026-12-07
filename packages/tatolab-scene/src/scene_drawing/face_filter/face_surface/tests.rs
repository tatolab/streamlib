// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// A lens a frame twice as wide as it is tall, seeing as far across as it is away.
const LENS: Lens = Lens {
    half_width: 0.5,
    half_height: 0.25,
};

/// A head half a metre in front of the camera, facing it.
fn half_a_metre_ahead() -> Mat4d {
    Mat4d::translation([0.0, 0.0, -50.0])
}

/// A square of face points in the middle of the frame, a quarter of its width across, each at
/// `depth` frame widths from the head's centre.
fn a_square_at(depth: f64) -> Vec<[f64; 3]> {
    (0..=4)
        .flat_map(|row| (0..=4).map(move |column| (column, row)))
        .map(|(column, row)| {
            [
                0.375 + 0.0625 * f64::from(column),
                0.25 + 0.125 * f64::from(row),
                depth,
            ]
        })
        .collect()
}

#[test]
fn a_flat_face_is_a_surface_set_back_behind_it_over_where_the_points_are_seen() {
    let triangles = face_surface(&a_square_at(0.0), LENS, half_a_metre_ahead(), [0.0; 3]).unwrap();

    // The square fills the grid, two triangles to a cell.
    assert_eq!(triangles.len(), FACE_SURFACE_CELLS * FACE_SURFACE_CELLS * 6);
    let depth = 50.0 + FACE_SURFACE_SET_BACK;
    for [x, y, z] in &triangles {
        assert!((z + FACE_SURFACE_SET_BACK).abs() < 1e-9, "{z}");
        // A quarter of the frame's width either side of its middle is an eighth of the way
        // across at a distance of one, and the frame's height in its widths is a half.
        assert!(x.abs() <= 0.125 * depth + 1e-9, "{x}");
        assert!(y.abs() <= 0.125 * depth + 1e-9, "{y}");
    }
    let widest = triangles.iter().map(|[x, ..]| x.abs()).fold(0.0, f64::max);
    assert!((widest - 0.125 * depth).abs() < 1e-9, "{widest}");
}

#[test]
fn a_surface_is_as_deep_as_the_points_nearest_each_corner() {
    let mut points = a_square_at(0.0);
    // The middle point, a nose 5 cm nearer the camera, the frame 50 cm wide there.
    points[12][2] = -0.1;

    let triangles = face_surface(&points, LENS, half_a_metre_ahead(), [0.0; 3]).unwrap();

    let nearest = triangles
        .iter()
        .min_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])))
        .unwrap();
    assert!(
        (nearest[2] - (5.0 - FACE_SURFACE_SET_BACK)).abs() < 0.5,
        "{nearest:?}"
    );
    let farthest = triangles
        .iter()
        .max_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])))
        .unwrap();
    assert!(
        (farthest[2] + FACE_SURFACE_SET_BACK).abs() < 0.1,
        "{farthest:?}"
    );
}

#[test]
fn a_surface_turns_counter_clockwise_toward_the_camera() {
    let triangles = face_surface(&a_square_at(0.0), LENS, half_a_metre_ahead(), [0.0; 3]).unwrap();

    for corners in triangles.as_chunks::<3>().0 {
        let along = |to: usize| [0, 1].map(|axis| corners[to][axis] - corners[0][axis]);
        let ([ax, ay], [bx, by]) = (along(1), along(2));
        assert!(ax * by - ay * bx > 0.0, "{corners:?}");
    }
}

#[test]
fn a_turned_head_takes_the_surface_back_into_the_canonical_face() {
    // Turned a quarter about its up axis: the canonical face's +Z points along the camera's +X.
    let turned = Mat4d([
        0.0, 0.0, -1.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        1.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, -50.0, 1.0,
    ]);

    let triangles = face_surface(&a_square_at(0.0), LENS, turned, [0.0; 3]).unwrap();

    // Set back along the camera's view, which is the turned face's -X.
    for [x, ..] in &triangles {
        assert!((x - FACE_SURFACE_SET_BACK).abs() < 1e-9, "{x}");
    }
}

#[test]
fn too_few_points_points_on_a_line_or_a_head_behind_the_camera_draw_no_surface() {
    let square = a_square_at(0.0);
    assert_eq!(
        face_surface(&square[..2], LENS, half_a_metre_ahead(), [0.0; 3]),
        None
    );
    let on_a_line: Vec<[f64; 3]> = (0..5)
        .map(|step| [0.1 * f64::from(step), 0.5, 0.0])
        .collect();
    assert_eq!(
        face_surface(&on_a_line, LENS, half_a_metre_ahead(), [0.0; 3]),
        None
    );
    let behind = Mat4d::translation([0.0, 0.0, 50.0]);
    assert_eq!(face_surface(&square, LENS, behind, [0.0; 3]), None);
}

#[test]
fn only_cells_inside_the_faces_outline_are_drawn() {
    // A triangle of points: half the grid's cells are inside it.
    let points = [[0.4, 0.4, 0.0], [0.6, 0.4, 0.0], [0.4, 0.6, 0.0]];

    let triangles = face_surface(&points, LENS, half_a_metre_ahead(), [0.0; 3]).unwrap();

    let cells = triangles.len() / 6;
    let all = FACE_SURFACE_CELLS * FACE_SURFACE_CELLS;
    assert!(
        cells < all * 6 / 10 && cells > all * 4 / 10,
        "{cells} of {all}"
    );
}
