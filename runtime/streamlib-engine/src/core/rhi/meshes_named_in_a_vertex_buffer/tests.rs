// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::{MeshesNamedInAVertexBuffer, MeshesOfADraw};
use crate::core::rhi::IndexRange;

/// Three meshes of 4, 0 and 3 vertices.
fn named() -> Arc<MeshesNamedInAVertexBuffer> {
    let names = ["Road", "Nothing", "Sign"].map(str::to_owned).to_vec();
    Arc::new(MeshesNamedInAVertexBuffer::beginning_at(vec![0, 4, 4], names).unwrap())
}

/// The parts of a draw reading `ranges` of `indices`, whose first is index `first_index` of their
/// buffer: from where, how many, and of which mesh.
fn parts_of(
    ranges: &[(u32, u32)],
    first_index: u32,
    indices: &[u32],
) -> Option<Vec<(u32, u32, String)>> {
    let named = named();
    let stretches = named.stretches_of_one_mesh(first_index, indices.iter().copied(), 0);
    let ranges: Vec<_> = ranges
        .iter()
        .map(|&(first_index, index_count)| IndexRange {
            first_index,
            index_count,
        })
        .collect();
    let meshes = MeshesOfADraw::of_a_draw_reading(&ranges, first_index, &stretches, named)?;
    let parts = meshes.parts.iter().map(|part| {
        let name = meshes.named.name_of(part.mesh).to_string();
        (part.reads.first_index, part.reads.index_count, name)
    });
    Some(parts.collect())
}

const ROAD: [u32; 6] = [0, 1, 2, 2, 1, 3];
const SIGN: [u32; 3] = [4, 5, 6];

#[test]
fn a_draw_is_taken_apart_where_its_triangles_go_from_one_mesh_to_another() {
    let indices = [&ROAD[..], &SIGN, &ROAD[3..]].concat();
    let road_then_sign_then_road = [(9, 6, "Road"), (15, 3, "Sign"), (18, 3, "Road")];
    assert_eq!(
        parts_of(&[(9, 12)], 9, &indices).unwrap(),
        road_then_sign_then_road.map(|(from, count, name)| (from, count, name.to_owned()))
    );
}

#[test]
fn each_range_a_draw_reads_keeps_its_place_and_its_ends() {
    let indices = [&ROAD[..], &SIGN].concat();
    let sign_then_half_a_road = [(6, 3, "Sign"), (3, 3, "Road")];
    assert_eq!(
        parts_of(&[(6, 3), (3, 3)], 0, &indices).unwrap(),
        sign_then_half_a_road.map(|(from, count, name)| (from, count, name.to_owned()))
    );
}

#[test]
fn a_range_that_splits_a_triangle_is_not_taken_apart() {
    assert_eq!(parts_of(&[(1, 3)], 0, &ROAD), None);
    assert_eq!(parts_of(&[(0, 4)], 0, &ROAD), None);
    assert_eq!(parts_of(&[], 0, &ROAD), None, "nor is a draw of nothing");
}

#[test]
fn a_vertex_offset_moves_a_triangle_into_another_mesh() {
    let named = named();
    let stretches = named.stretches_of_one_mesh(0, [0, 1, 2].into_iter(), 4);
    let drawn = [IndexRange {
        first_index: 0,
        index_count: 3,
    }];
    let meshes = MeshesOfADraw::of_a_draw_reading(&drawn, 0, &stretches, named).unwrap();
    assert_eq!(&**meshes.named.name_of(meshes.parts[0].mesh), "Sign");
}

#[test]
fn meshes_that_do_not_follow_one_another_from_the_first_vertex_are_refused() {
    let naming = |first_vertices: &[u32], names: &[&str]| {
        MeshesNamedInAVertexBuffer::beginning_at(
            first_vertices.to_vec(),
            names.iter().map(|name| (*name).to_owned()).collect(),
        )
        .map(|named| named.is_empty())
        .map_err(|refusal| refusal.to_string())
    };
    assert_eq!(naming(&[], &[]), Ok(true));
    assert!(naming(&[1], &["Road"]).unwrap_err().contains("vertex 0"));
    assert!(
        naming(&[0, 8, 4], &["Road", "Sign", "Lamp"])
            .unwrap_err()
            .contains("never goes back")
    );
    assert!(
        naming(&[0, 4], &["Road"])
            .unwrap_err()
            .contains("each mesh")
    );
}
