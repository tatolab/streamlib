// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_at_the_process_umask;

#[test]
fn a_directory_is_read_through_its_link_and_outlives_it() {
    let scratch_directory = tempfile::tempdir().unwrap();
    let linked_directory = scratch_directory.path().join("linked");
    create_directory_at_the_process_umask(&linked_directory).unwrap();
    std::fs::write(linked_directory.join("a-file"), b"inside").unwrap();
    let link = scratch_directory.path().join("link");

    link_a_directory(&linked_directory, &link).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(std::fs::read_link(&link).unwrap(), linked_directory);
    assert_eq!(std::fs::read(link.join("a-file")).unwrap(), b"inside");

    remove_a_directory_link(&link).unwrap();
    assert!(std::fs::symlink_metadata(&link).is_err());
    assert!(linked_directory.join("a-file").is_file());
}

#[test]
fn a_link_is_told_apart_and_removed_once_the_directory_it_stood_for_is_gone() {
    let scratch_directory = tempfile::tempdir().unwrap();
    let linked_directory = scratch_directory.path().join("linked");
    create_directory_at_the_process_umask(&linked_directory).unwrap();
    let link = scratch_directory.path().join("link");
    link_a_directory(&linked_directory, &link).unwrap();
    assert!(!stands_for_a_directory(
        &linked_directory.symlink_metadata().unwrap()
    ));

    std::fs::remove_dir(&linked_directory).unwrap();
    assert!(stands_for_a_directory(&link.symlink_metadata().unwrap()));
    remove_a_directory_link(&link).unwrap();
    assert!(link.symlink_metadata().is_err());
}

#[cfg(windows)]
#[test]
fn a_drive_with_no_junctions_is_refused_naming_the_drive_format_a_project_needs() {
    let link = Path::new(r"D:\show\imports\core-nodes");

    let refusal = the_refusal_in_a_persons_words(io::Error::from_raw_os_error(1), link);
    assert_eq!(refusal.kind(), io::ErrorKind::Unsupported);
    assert!(refusal.to_string().contains("NTFS"), "{refusal}");
    assert!(refusal.to_string().contains(r"D:\show"), "{refusal}");

    let another = the_refusal_in_a_persons_words(io::Error::from_raw_os_error(5), link);
    assert_eq!(another.raw_os_error(), Some(5));
}
