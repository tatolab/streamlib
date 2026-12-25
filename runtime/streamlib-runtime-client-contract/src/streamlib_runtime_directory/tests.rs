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

/// Windows ends a user name at 20 characters.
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
