// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::encloses_a_space;

const CORNERS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
];
const TETRAHEDRON: [u32; 12] = [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3];

#[test]
fn a_shape_with_each_edge_between_two_faces_encloses_a_space() {
    assert!(encloses_a_space(&CORNERS, &TETRAHEDRON));
    // Each face with points of its own, as where normals or texture coordinates split them.
    let split: Vec<[f32; 3]> = TETRAHEDRON
        .iter()
        .map(|&index| {
            CORNERS[index as usize]
                .map(|coordinate| if coordinate == 0.0 { -0.0 } else { coordinate })
        })
        .collect();
    let in_order: Vec<u32> = (0..12).collect();
    assert!(encloses_a_space(&split, &in_order));
}

#[test]
fn a_shape_with_a_face_missing_a_sheet_and_a_sheet_seen_from_both_sides_do_not() {
    assert!(!encloses_a_space(&CORNERS, &TETRAHEDRON[..9]));
    assert!(!encloses_a_space(&CORNERS, &[0, 1, 2]));
    assert!(!encloses_a_space(&CORNERS, &[0, 1, 2, 0, 2, 1]));
    assert!(!encloses_a_space(&[], &[]));
}

/// A ball of `around` by `down` faces, each ring's last point where its first is but for the
/// rounding of a full turn's sine.
fn ball(around: u32, down: u32, moved: f32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut points = Vec::new();
    for ring in 0..=down {
        let polar = std::f64::consts::PI * f64::from(ring) / f64::from(down);
        for step in 0..=around {
            let turn = std::f64::consts::TAU * f64::from(step) / f64::from(around);
            points.push([
                (polar.sin() * turn.cos()) as f32 + moved,
                polar.cos() as f32,
                (polar.sin() * turn.sin()) as f32,
            ]);
        }
    }
    let mut indices = Vec::new();
    for ring in 0..down {
        for step in 0..around {
            let here = ring * (around + 1) + step;
            let below = here + around + 1;
            indices.extend([here, here + 1, below, here + 1, below + 1, below]);
        }
    }
    (points, indices)
}

#[test]
fn a_ball_whose_seam_meets_but_for_a_rounding_encloses_a_space() {
    for moved in [0.0, 0.37, -12.0] {
        let (points, indices) = ball(96, 48, moved);
        assert!(encloses_a_space(&points, &indices));
        // With one face gone it is open.
        assert!(!encloses_a_space(&points, &indices[600..]));
    }
}
