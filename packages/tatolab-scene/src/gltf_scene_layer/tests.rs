// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_prim_name_keeps_to_usd_identifiers_and_stays_unique() {
    let mut taken = HashSet::new();
    assert_eq!(
        unique_prim_name(Some("Chair Left"), "Node", 0, &mut taken),
        "Chair_Left"
    );
    assert_eq!(
        unique_prim_name(Some("Chair Left"), "Node", 1, &mut taken),
        "Chair_Left_1"
    );
    assert_eq!(unique_prim_name(Some("3d"), "Node", 2, &mut taken), "_3d");
    assert_eq!(unique_prim_name(None, "Mesh", 4, &mut taken), "Mesh_4");
    assert_eq!(
        unique_prim_name(Some("**"), "Node", 5, &mut taken),
        "Node_5"
    );
}

#[test]
fn a_quoted_data_uri_stops_at_a_character_boundary() {
    let uri = format!("data:{}", "é".repeat(60));
    assert_eq!(quoted(&uri).chars().count(), DATA_URI_CHARACTERS_QUOTED);
    assert_eq!(quoted("data:short"), "data:short");
}
