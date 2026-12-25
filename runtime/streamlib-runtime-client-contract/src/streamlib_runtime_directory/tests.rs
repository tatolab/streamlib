// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::process_umask_kept_from_iceoryx2_listener_binds::create_directory_at_the_process_umask;

#[test]
fn every_live_file_the_runtime_keeps_sits_inside_the_one_directory() {
    let directory = StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(PathBuf::from(
        "/tmp/streamlib-1000",
    ));

    assert_eq!(
        directory.iceoryx2_domain_root(),
        PathBuf::from("/tmp/streamlib-1000/iox2")
    );
    assert_eq!(
        directory.surface_share_socket_path("Rabc"),
        PathBuf::from("/tmp/streamlib-1000/surface-share-Rabc.sock")
    );
    #[cfg(unix)]
    assert_eq!(
        directory.local_api_socket_path(),
        PathBuf::from("/tmp/streamlib-1000/local-api.sock")
    );
}

/// The app names the pipe itself, so the name for a folder is part of the contract.
#[cfg(windows)]
#[test]
fn the_local_apis_named_pipe_is_named_for_the_runtime_directory() {
    let directory = StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(PathBuf::from(
        r"C:\Users\jonathan\AppData\Local\Tatolab\run",
    ));

    assert_eq!(
        directory.local_api_socket_path(),
        PathBuf::from(r"\\.\pipe\tatolab-local-api-bfb866834a5b9661")
    );
}

/// Windows ends a user name at 20 characters, and names the profile folder for it.
#[cfg(windows)]
#[test]
fn the_iceoryx2_domain_of_the_longest_windows_user_name_fits_the_budget() {
    let directory = StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(PathBuf::from(
        r"C:\Users\twenty-characters-ab\AppData\Local\Tatolab\run",
    ));

    let root_and_prefix_bytes = directory.iceoryx2_domain_root().as_os_str().len()
        + engine_owned_iceoryx2_prefix_for_this_user().len();

    assert!(
        root_and_prefix_bytes <= ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES,
        "{root_and_prefix_bytes}"
    );
}

/// A profile folder is named for the user and, where that name is taken, the domain too. The
/// spelling must still name the same folder, on a drive that keeps short names.
#[cfg(windows)]
#[test]
fn a_long_profile_folders_iceoryx2_domain_is_the_same_folder_by_its_short_names() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let tatolab_folder = temporary_directory
        .path()
        .join("firstname.lastname.COMPANY.with-a-name-past-the-budget")
        .join("Tatolab");
    let domain_root = tatolab_folder.join(r"run\iox2");
    create_an_owner_only_directory_and_its_missing_parents(&domain_root).unwrap();

    let spelled = windows_short_spelling_of_a_long_domain_root::spelled_within_the_budget(
        domain_root.clone(),
        &tatolab_folder,
        9,
    );

    assert!(
        spelled.ends_with(r"Tatolab\run\iox2"),
        "{}",
        spelled.display()
    );
    assert_eq!(
        std::fs::canonicalize(&spelled).unwrap(),
        std::fs::canonicalize(&domain_root).unwrap()
    );
    assert!(
        spelled == domain_root || spelled.as_os_str().len() < domain_root.as_os_str().len(),
        "{}",
        spelled.display()
    );
}

#[cfg(windows)]
#[test]
fn an_iceoryx2_domain_within_the_budget_keeps_its_spelling() {
    let tatolab_folder = PathBuf::from(r"C:\Users\jonathan\AppData\Local\Tatolab");
    let domain_root = tatolab_folder.join(r"run\iox2");

    assert_eq!(
        windows_short_spelling_of_a_long_domain_root::spelled_within_the_budget(
            domain_root.clone(),
            &tatolab_folder,
            9,
        ),
        domain_root
    );
}

#[test]
fn the_surface_share_sockets_of_every_runtime_are_listed_and_nothing_else() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let directory = StreamlibRuntimeDirectory::with_its_iceoryx2_domain_inside(
        temporary_directory.path().to_path_buf(),
    );
    for file_name in [
        "surface-share-Rone.sock",
        "surface-share-Rtwo.sock",
        "local-api.sock",
        "surface-share-Rthree.sock.partial",
    ] {
        std::fs::write(directory.path().join(file_name), b"").unwrap();
    }
    create_directory_at_the_process_umask(directory.path().join("iox2")).unwrap();

    let mut listed = directory
        .surface_share_socket_paths_of_every_runtime()
        .unwrap();
    listed.sort();

    assert_eq!(
        listed,
        vec![
            directory.surface_share_socket_path("Rone"),
            directory.surface_share_socket_path("Rtwo"),
        ]
    );
}
