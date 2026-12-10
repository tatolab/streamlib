// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_name_or_an_alias_resolves_and_a_name_the_table_lacks_is_refused_listing_the_names_it_has() {
    assert_eq!(
        colour_space_named("lin_rec709").unwrap().name,
        "Linear Rec.709 (sRGB)"
    );
    let refused = colour_space_named("Linear sRGB").unwrap_err().to_string();
    assert!(
        refused.contains("\"Linear sRGB\" is not a colour space"),
        "{refused}"
    );
    assert!(refused.contains("ACEScg"), "{refused}");
}
