// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[test]
fn a_link_is_the_wheel_itself_and_a_copy_beside_it_is_not() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let wheel = directory.path().join("carried.whl");
    std::fs::write(&wheel, "a wheel").unwrap();
    let copy = directory.path().join("copy.whl");
    std::fs::copy(&wheel, &copy).unwrap();
    assert!(!a_link_stands_for_the_wheel(&copy, &wheel));

    let link = directory.path().join("link.whl");
    assert!(!a_link_stands_for_the_wheel(&link, &wheel));
    link_a_wheel(&wheel, &link).unwrap();
    assert!(a_link_stands_for_the_wheel(&link, &wheel));
}

#[test]
fn an_import_links_to_the_projects_own_link_once_the_project_has_one() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let carried_wheel = Path::new(r"Z:\the\runtime\tatolab_sdk-1.0.0-py3-none-any.whl");
    assert_eq!(
        the_wheel_each_import_links_to(carried_wheel, directory.path()),
        carried_wheel
    );

    let link_of_the_project = directory.path().join("tatolab_sdk-1.0.0-py3-none-any.whl");
    std::fs::write(&link_of_the_project, "a wheel").unwrap();
    assert_eq!(
        the_wheel_each_import_links_to(carried_wheel, directory.path()),
        link_of_the_project
    );
}
