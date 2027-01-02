// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The first index of a draw that names no vertex its buffers hold, however far along it is.

use super::super::geometry_buffers::first_index_naming_no_vertex;

fn first_of(indices: &[u32], vertex_offset: i32, vertices: u64) -> Option<(usize, u64, i64)> {
    let bytes: Vec<u8> = indices
        .iter()
        .flat_map(|index| index.to_le_bytes())
        .collect();
    first_index_naming_no_vertex(&bytes, u32::from_le_bytes, vertex_offset, vertices)
}

#[test]
fn the_first_of_two_is_found_past_the_many_compared_at_once() {
    let mut indices = vec![7; 10_000];
    assert_eq!(first_of(&indices, 0, 8), None);
    indices[9_001] = 8;
    indices[9_002] = u32::MAX;
    assert_eq!(first_of(&indices, 0, 8), Some((9_001, 8, 8)));
}

#[test]
fn an_index_the_offset_takes_below_the_first_vertex_names_none() {
    let mut indices = vec![7; 5_000];
    indices[4_500] = 2;
    assert_eq!(first_of(&indices, -3, 8), Some((4_500, 2, -1)));
    assert_eq!(first_of(&indices, -2, 8), None);
}

#[test]
fn no_index_names_no_vertex_of_none() {
    assert_eq!(first_of(&[], 0, 0), None);
    assert_eq!(first_of(&[0], 0, 0), Some((0, 0, 0)));
}
