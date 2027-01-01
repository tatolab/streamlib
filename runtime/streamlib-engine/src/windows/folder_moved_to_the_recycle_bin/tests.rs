// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::move_the_folder_to_the_recycle_bin;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[test]
fn a_folder_with_files_in_it_leaves_its_place() {
    let directory = a_temporary_directory_at_owner_only_mode().expect("directory");
    let folder = directory.path().join("a project é");
    streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask(folder.join("inside"))
        .expect("the folder");
    std::fs::write(folder.join("inside").join("project.json"), "{}").expect("a file");

    move_the_folder_to_the_recycle_bin(&folder).expect("the folder is moved");

    assert!(!folder.exists());
}

#[test]
fn a_folder_that_is_not_there_is_refused_by_name() {
    let directory = a_temporary_directory_at_owner_only_mode().expect("directory");
    let folder = directory.path().join("never made");

    let refusal = move_the_folder_to_the_recycle_bin(&folder).expect_err("nothing to move");

    assert!(refusal.contains("never made"), "{refusal}");
}
