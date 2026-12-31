// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn placed(meshes: &[u8]) -> Vec<u8> {
    meshes
        .iter()
        .flat_map(|mesh| [*mesh; PLACED_MESH_BYTES])
        .collect()
}

#[test]
fn only_the_placed_meshes_that_changed_are_sent() {
    let held = placed(&[0, 1, 2, 3, 4, 5]);
    let runs_of = |now: &[u8]| replaced_runs(&held, &placed(now));
    assert_eq!(
        runs_of(&[0, 7, 8, 3, 4, 9]),
        Some((vec![1, 2, 5, 1], placed(&[7, 8, 9])))
    );
    assert_eq!(runs_of(&[0, 1, 2, 3, 4, 5]), Some((vec![], vec![])));
    // Another number of them replaces them all.
    assert_eq!(runs_of(&[0, 1, 2]), None);
}
