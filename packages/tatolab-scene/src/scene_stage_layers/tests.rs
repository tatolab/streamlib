// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_prim_name_keeps_what_a_prim_name_may_hold_and_never_repeats_one_taken() {
    assert_eq!(unique_prim_name("logo glb", 0, &[]), "logo_glb");
    assert_eq!(unique_prim_name("3d model", 0, &[]), "_3d_model");
    assert_eq!(unique_prim_name("", 2, &[]), "Object_2");
    assert_eq!(unique_prim_name("logo", 1, &["logo".to_owned()]), "logo_1");
}
