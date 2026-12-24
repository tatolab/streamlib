// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_file_is_replaced_whole_and_its_owners_alone() {
    let directory = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    crate::windows_user::access_list_test_support::let_everyone_read_what_is_made_inside(
        directory.path(),
    );
    let path = directory.path().join("record.json");
    write_an_owner_only_file_whole(&path, b"first").unwrap();
    write_an_owner_only_file_whole(&path, b"second").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    assert_only_its_owner_reaches(&path);
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[cfg(unix)]
fn assert_only_its_owner_reaches(path: &Path) {
    assert_eq!(crate::test_support::mode_of(path), OWNER_ONLY_FILE_MODE);
}

#[cfg(windows)]
fn assert_only_its_owner_reaches(path: &Path) {
    use crate::windows_user::access_list_test_support::{
        accounts_with_access_to, this_users_accounts,
    };
    assert_eq!(accounts_with_access_to(path), this_users_accounts());
}
