// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The face a Face landmarks node sees, as a surface a head occluder hides what is behind it
//! with: the brow, the eye sockets and the nose, which an ellipsoid behind the face cannot be.
//!
//! Face landmarks writes each point of the face as `x` and `y`, fractions of the frame from its
//! top-left corner, and `z`, its depth from the head's centre in frame widths, nearer smaller.
//! The surface is a grid over the face as the camera sees it, each corner as deep as the points
//! nearest it, and set back behind the skin, so what rests on the face still shows.

use openusd::gf::{Mat4d, Vec3d};

/// How far the face's surface stands behind its skin along the camera's view, in centimetres:
/// enough that a prop resting on the face, such as a pair of glasses, still shows in front of it.
const FACE_SURFACE_SET_BACK: f64 = 0.3;

/// How many cells the face's grid has along each side of the face as the camera sees it.
const FACE_SURFACE_CELLS: usize = 24;

/// The fewest points a face is drawn from: a triangle's.
const FACE_POINTS_FEWEST: usize = 3;

/// The lens the stage's camera sees the face through: how far its frame reaches across and up
/// at a distance of one, half each way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Lens {
    pub half_width: f64,
    pub half_height: f64,
}

/// The surface of the face `points` draw, as triangles, three corners each, counter-clockwise
/// seen from the camera, in the canonical face's centimetres: where `head_transform`, which takes
/// the canonical face in front of the camera looking down its -Z, takes them back from where the
/// camera sees them through `lens`. Its depths are from `head_centre`, the canonical face's point
/// the points' depths are measured from. None for fewer points than a triangle's, points that
/// span no area, or a head that is not in front of the camera.
pub(super) fn face_surface(
    points: &[[f64; 3]],
    lens: Lens,
    head_transform: Mat4d,
    head_centre: [f64; 3],
) -> Option<Vec<[f64; 3]>> {
    if points.len() < FACE_POINTS_FEWEST {
        return None;
    }
    let from_the_camera = head_transform.inverse()?;
    let centre_depth = -head_transform.transform(head_centre.into()).z;
    if !(centre_depth.is_finite() && centre_depth > 0.0) {
        return None;
    }
    let frame_width = 2.0 * lens.half_width * centre_depth;
    // The frame's height in its widths, so a distance on the picture is the same either way.
    let height_in_widths = lens.half_height / lens.half_width;
    let on_the_picture: Vec<[f64; 2]> = points
        .iter()
        .map(|[x, y, _]| [*x, y * height_in_widths])
        .collect();
    let hull = convex_hull(&on_the_picture);
    if hull.len() < FACE_POINTS_FEWEST {
        return None;
    }
    let low = [0, 1].map(|axis| hull.iter().map(|at| at[axis]).fold(f64::INFINITY, f64::min));
    let high = [0, 1].map(|axis| {
        hull.iter()
            .map(|at| at[axis])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    let at_grid = |column: usize, row: usize| {
        [
            low[0] + (high[0] - low[0]) * column as f64 / FACE_SURFACE_CELLS as f64,
            low[1] + (high[1] - low[1]) * row as f64 / FACE_SURFACE_CELLS as f64,
        ]
    };
    let corners: Vec<[f64; 3]> = (0..=FACE_SURFACE_CELLS)
        .flat_map(|row| (0..=FACE_SURFACE_CELLS).map(move |column| (column, row)))
        .map(|(column, row)| {
            let [x, y_in_widths] = at_grid(column, row);
            let y = y_in_widths / height_in_widths;
            let depth = centre_depth
                + depth_nearest(points, &on_the_picture, [x, y_in_widths]) * frame_width
                + FACE_SURFACE_SET_BACK;
            let seen = Vec3d {
                x: (2.0 * x - 1.0) * lens.half_width * depth,
                y: (1.0 - 2.0 * y) * lens.half_height * depth,
                z: -depth,
            };
            let canonical = from_the_camera.transform(seen);
            [canonical.x, canonical.y, canonical.z]
        })
        .collect();
    let corner = |column: usize, row: usize| corners[row * (FACE_SURFACE_CELLS + 1) + column];
    let mut triangles = Vec::new();
    for row in 0..FACE_SURFACE_CELLS {
        for column in 0..FACE_SURFACE_CELLS {
            let [left, top] = at_grid(column, row);
            let [right, bottom] = at_grid(column + 1, row + 1);
            if !is_inside(&hull, [(left + right) / 2.0, (top + bottom) / 2.0]) {
                continue;
            }
            // The picture's rows run down, so down a column then across is counter-clockwise
            // as the camera sees it.
            for (column_step, row_step) in [(0, 0), (0, 1), (1, 1), (0, 0), (1, 1), (1, 0)] {
                triangles.push(corner(column + column_step, row + row_step));
            }
        }
    }
    Some(triangles)
}

/// The depth of the face at `at` on the picture, from the depths of `points` that stand there
/// as `on_the_picture`, each weighed by how near it is, the nearest the most.
fn depth_nearest(points: &[[f64; 3]], on_the_picture: &[[f64; 2]], at: [f64; 2]) -> f64 {
    let (weighed, weights) = points.iter().zip(on_the_picture).fold(
        (0.0, 0.0),
        |(weighed, weights), ([_, _, depth], [x, y])| {
            let squared = (x - at[0]).powi(2) + (y - at[1]).powi(2);
            let weight = 1.0 / (squared * squared + f64::EPSILON);
            (weighed + depth * weight, weights + weight)
        },
    );
    weighed / weights
}

/// The convex hull of `points`, counter-clockwise with its axes' handedness, each corner once.
fn convex_hull(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    sorted.dedup();
    if sorted.len() < FACE_POINTS_FEWEST {
        return sorted;
    }
    let mut hull: Vec<[f64; 2]> = Vec::with_capacity(sorted.len() + 1);
    for pass in [sorted.clone(), sorted.into_iter().rev().collect()] {
        let start = hull.len();
        for point in pass {
            while hull.len() >= start + 2
                && turn(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 0.0
            {
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
    }
    hull
}

/// Which way the path from `a` through `b` to `c` turns: above zero to the left.
fn turn(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Whether `at` is inside the counter-clockwise convex `hull`, or on its edge.
fn is_inside(hull: &[[f64; 2]], at: [f64; 2]) -> bool {
    hull.iter()
        .zip(hull.iter().cycle().skip(1))
        .all(|(from, to)| turn(*from, *to, at) >= 0.0)
}

#[cfg(test)]
mod tests;
