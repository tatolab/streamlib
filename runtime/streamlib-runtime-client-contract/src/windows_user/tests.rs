// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn this_user_has_a_security_identifier() {
    let identifier = this_users_security_identifier().unwrap();
    assert!(identifier.starts_with("S-1-"), "{identifier}");
}

#[test]
fn a_folder_past_the_short_path_limit_is_created() {
    let scratch_directory = tempfile::tempdir().unwrap();
    let past_the_limit = scratch_directory
        .path()
        .join("a".repeat(200))
        .join("b".repeat(200));
    for level in [past_the_limit.parent().unwrap(), &past_the_limit] {
        create_a_directory_only_this_user_reaches(level).unwrap();
        assert!(level.is_dir());
    }
}

#[test]
fn a_file_is_never_created_over_one_that_stands() {
    let scratch_directory = tempfile::tempdir().unwrap();
    let path = scratch_directory.path().join("record");
    create_a_file_only_this_user_reaches(&path).unwrap();
    let refusal = create_a_file_only_this_user_reaches(&path).unwrap_err();
    assert_eq!(refusal.kind(), io::ErrorKind::AlreadyExists);
}

#[test]
fn a_path_is_read_at_any_length_from_a_drive_and_from_a_share() {
    for (path, as_read) in [
        (r"C:\folder\file", r"\\?\C:\folder\file"),
        (r"\\server\share\file", r"\\?\UNC\server\share\file"),
        (r"\\?\C:\folder\file", r"\\?\C:\folder\file"),
    ] {
        assert_eq!(
            path_as_windows_reads_it_at_any_length(Path::new(path)).unwrap(),
            nul_terminated_utf16(OsStr::new(as_read))
        );
    }
}
