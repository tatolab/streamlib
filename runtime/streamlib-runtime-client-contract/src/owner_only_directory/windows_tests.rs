// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::process_umask_kept_from_iceoryx2_listener_binds::create_directory_at_the_process_umask;
use crate::windows_user::access_list_test_support::{
    accounts_with_access_to, let_everyone_read_what_is_made_inside, this_users_accounts,
};

#[test]
fn every_level_created_is_reachable_by_this_user_and_the_machines_administrators_alone() {
    let scratch_directory = tempfile::tempdir().unwrap();
    let_everyone_read_what_is_made_inside(scratch_directory.path());
    let nested = scratch_directory.path().join("owner-only").join("nested");

    create_an_owner_only_directory_and_its_missing_parents(&nested).unwrap();
    let file_inside = nested.join("an-entry");
    std::fs::write(&file_inside, b"").unwrap();

    for path in [nested.parent().unwrap(), &nested, &file_inside] {
        assert_eq!(
            accounts_with_access_to(path),
            this_users_accounts(),
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_directory_that_already_existed_is_left_as_it_was() {
    let scratch_directory = tempfile::tempdir().unwrap();
    let already_there = scratch_directory.path().join("already-there");
    create_directory_at_the_process_umask(&already_there).unwrap();
    let_everyone_read_what_is_made_inside(&already_there);
    let accounts_before = accounts_with_access_to(&already_there);

    create_an_owner_only_directory_and_its_missing_parents(&already_there).unwrap();

    assert_eq!(accounts_with_access_to(&already_there), accounts_before);
    assert_ne!(accounts_before, this_users_accounts());
}
