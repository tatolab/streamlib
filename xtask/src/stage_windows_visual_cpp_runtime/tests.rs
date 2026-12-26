// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_newest_redistributable_is_told_by_its_versions_numbers() {
    let of = |version: &str| {
        the_redistributable_version_in(Path::new(&format!(
            "C:\\VS\\2022\\VC\\Redist\\MSVC\\{version}\\x64\\Microsoft.VC143.CRT"
        )))
    };
    assert_eq!(of("14.44.35112"), [14, 44, 35112]);
    assert!(of("14.44.35112") > of("14.9.40000"));
    assert!(of("v143").is_empty());
}
