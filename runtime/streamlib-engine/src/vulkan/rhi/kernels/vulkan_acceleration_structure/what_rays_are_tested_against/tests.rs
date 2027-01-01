// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const WHERE_IT_IS: [[f32; 4]; 3] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

fn a_box(sides: [f32; 3]) -> Option<BoxOfAMesh> {
    BoxOfAMesh::between([0.0; 3], sides)
}

fn overlap(placed: &[(Option<BoxOfAMesh>, [[f32; 4]; 3])]) -> [Option<u64>; 2] {
    let of = OverlapOfPlacedBoxes::of(placed.iter().map(|(lies_in, by)| (*lies_in, by)));
    [of.around_a_thousand_points, of.met_by_a_thousand_rays]
}

#[test]
fn a_small_box_inside_a_large_one_adds_its_share_of_the_space_and_of_the_surface() {
    let (large, small) = (a_box([2.0; 3]), a_box([1.0; 3]));
    assert_eq!(overlap(&[(large, WHERE_IT_IS)]), [Some(1000), Some(1000)]);
    assert_eq!(
        overlap(&[(large, WHERE_IT_IS), (small, WHERE_IT_IS)]),
        [Some(1125), Some(1250)]
    );
}

#[test]
fn boxes_apart_leave_space_between_them_in_none() {
    let moved = [[1.0, 0.0, 0.0, 3.0], WHERE_IT_IS[1], WHERE_IT_IS[2]];
    let one = a_box([1.0; 3]);
    // Around both is 4 by 1 by 1: half of it empty, and a surface of 18 around two of 6.
    assert_eq!(
        overlap(&[(one, WHERE_IT_IS), (one, moved)]),
        [Some(500), Some(667)]
    );
}

#[test]
fn a_turned_mesh_is_in_the_box_around_its_turned_box() {
    // An eighth of a turn about the third axis, at the size that makes each row 1 and 1.
    let turned = [[1.0, -1.0, 0.0, 0.0], [1.0, 1.0, 0.0, 0.0], WHERE_IT_IS[2]];
    let around_it = a_box([2.0, 2.0, 1.0]);
    let one = overlap(&[
        (a_box([1.0; 3]), turned),
        (
            around_it,
            [[1.0, 0.0, 0.0, -1.0], WHERE_IT_IS[1], WHERE_IT_IS[2]],
        ),
    ]);
    assert_eq!(one, [Some(2000), Some(2000)]);
}

#[test]
fn a_flat_mesh_is_around_no_point_and_still_met_by_rays() {
    let sheet = a_box([1.0, 1.0, 0.0]);
    assert_eq!(
        overlap(&[(sheet, WHERE_IT_IS), (sheet, WHERE_IT_IS)]),
        [None, Some(2000)]
    );
}

#[test]
fn one_box_not_known_leaves_the_overlap_untold() {
    assert_eq!(
        overlap(&[(a_box([1.0; 3]), WHERE_IT_IS), (None, WHERE_IT_IS)]),
        [None, None]
    );
    assert_eq!(overlap(&[]), [None, None]);
    assert_eq!(BoxOfAMesh::between([1.0; 3], [0.0; 3]), None);
    assert_eq!(BoxOfAMesh::around(&[0.0, f32::NAN, 0.0]), None);
}
