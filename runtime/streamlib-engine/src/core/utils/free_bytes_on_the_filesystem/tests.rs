// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::free_bytes_on_the_filesystem_holding;

#[test]
fn a_filesystem_that_is_not_there_reads_as_no_reading_rather_than_a_zero() {
    let directory = crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    assert!(free_bytes_on_the_filesystem_holding(directory.path()).is_some());
    assert_eq!(
        free_bytes_on_the_filesystem_holding(&directory.path().join("absent")),
        None,
        "a path that is not there must not read as a full disk"
    );
}
