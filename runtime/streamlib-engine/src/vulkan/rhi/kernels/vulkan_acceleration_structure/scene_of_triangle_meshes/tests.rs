// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn placed(meshes: &[u32]) -> Vec<MeshPlacedInAScene> {
    meshes
        .iter()
        .map(|&mesh| MeshPlacedInAScene {
            transform: NOT_MOVED,
            mesh,
            mask: 0xff,
        })
        .collect()
}

#[test]
fn the_runs_replaced_take_what_is_placed_in_order_and_the_others_stay() {
    let held = placed(&[0, 1, 2, 3, 4, 5]);
    let three = placed(&[7, 8, 9]);
    assert_eq!(
        with_the_runs_replaced(&held, &[[1, 2], [5, 1]], &three),
        Ok(placed(&[0, 7, 8, 3, 4, 9]))
    );
    for runs in [&[[1, 1], [5, 2]][..], &[[0, 1], [3, 1]]] {
        with_the_runs_replaced(&held, runs, &three).unwrap_err();
    }
}
