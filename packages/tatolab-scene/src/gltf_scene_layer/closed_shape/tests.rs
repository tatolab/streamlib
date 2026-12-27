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
