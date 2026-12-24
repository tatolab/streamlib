// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::unix_placement::*;
use super::*;
use crate::process_umask_kept_from_iceoryx2_listener_binds::create_directory_at_the_process_umask;
use crate::test_support::a_temporary_directory_at_owner_only_mode;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;

#[test]
fn linux_takes_an_absolute_xdg_state_home() {
    let path = tatolab_state_directory_path_from(
        Some(OsString::from("/var/state-home")),
        Some(OsString::from("/home/someone")),
        StateDirectoryPlacementRule::LinuxXdgStateHome,
    )
    .unwrap();
    assert_eq!(path, PathBuf::from("/var/state-home/tatolab"));
}

#[test]
fn linux_falls_back_to_home_when_xdg_state_home_is_unset_empty_or_relative() {
    for xdg_state_home in [
        None,
        Some(OsString::new()),
        Some(OsString::from("relative")),
    ] {
        let path = tatolab_state_directory_path_from(
            xdg_state_home.clone(),
            Some(OsString::from("/home/someone")),
            StateDirectoryPlacementRule::LinuxXdgStateHome,
        )
        .unwrap();
        assert_eq!(
            path,
            PathBuf::from("/home/someone/.local/state/tatolab"),
            "{xdg_state_home:?}"
        );
    }
}

#[test]
fn macos_takes_the_users_application_support_whatever_xdg_state_home_says() {
    let path = tatolab_state_directory_path_from(
        Some(OsString::from("/var/state-home")),
        Some(OsString::from("/Users/someone")),
        StateDirectoryPlacementRule::MacOsUsersApplicationSupport,
    )
    .unwrap();
    assert_eq!(
        path,
        PathBuf::from("/Users/someone/Library/Application Support/Tatolab")
    );
}

#[test]
fn no_home_is_refused_by_name() {
    for (placement_rule, names_xdg_state_home) in [
        (StateDirectoryPlacementRule::LinuxXdgStateHome, true),
        (
            StateDirectoryPlacementRule::MacOsUsersApplicationSupport,
            false,
        ),
    ] {
        for home in [None, Some(OsString::new())] {
            let refusal =
                tatolab_state_directory_path_from(None, home, placement_rule).unwrap_err();
            let refusal = refusal.to_string();
            assert!(refusal.contains("HOME is not set"), "{refusal}");
            assert_eq!(
                refusal.contains("XDG_STATE_HOME"),
                names_xdg_state_home,
                "{refusal}"
            );
        }
    }
}

#[test]
fn a_relative_home_is_refused_by_name() {
    let refusal = tatolab_state_directory_path_from(
        None,
        Some(OsString::from("someone")),
        StateDirectoryPlacementRule::LinuxXdgStateHome,
    )
    .unwrap_err()
    .to_string();
    assert!(refusal.contains("HOME is \"someone\""), "{refusal}");
}

#[test]
fn an_absent_state_directory_is_created_owner_only_with_its_missing_parents() {
    let home = a_temporary_directory_at_owner_only_mode().unwrap();
    let path = tatolab_state_directory_path_from(
        None,
        Some(home.path().as_os_str().to_owned()),
        StateDirectoryPlacementRule::LinuxXdgStateHome,
    )
    .unwrap();

    let state_directory = tatolab_state_directory_present_at(path.clone()).unwrap();

    assert_eq!(state_directory.path(), path);
    for level in [
        home.path().join(".local"),
        home.path().join(".local/state"),
        path.clone(),
    ] {
        let mode = std::fs::metadata(&level).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", level.display());
    }
    assert_eq!(
        state_directory.project_records_directory(),
        path.join("projects")
    );
    assert_eq!(state_directory.runtime_log_directory(), path.join("logs"));
    assert_eq!(
        state_directory.runtime_run_in_progress_record_path(),
        path.join("runtime-run-in-progress")
    );
}

#[test]
fn a_state_directory_that_already_exists_is_taken_as_it_is() {
    let state_home = a_temporary_directory_at_owner_only_mode().unwrap();
    let path = state_home.path().join("tatolab");
    create_directory_at_the_process_umask(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    std::fs::write(path.join("left-by-an-earlier-run"), b"").unwrap();

    tatolab_state_directory_present_at(path.clone()).unwrap();

    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o750
    );
    assert!(path.join("left-by-an-earlier-run").exists());
}

/// Set only in the child process the reader test re-runs itself in, to the scratch home.
const READER_RESOLVE_CHILD_SCRATCH_HOME_ENVIRONMENT_VARIABLE: &str =
    "STREAMLIB_TEST_STATE_DIRECTORY_READER_SCRATCH_HOME";

#[test]
fn a_reader_resolves_the_state_directory_without_creating_it() {
    if let Some(scratch_home) =
        std::env::var_os(READER_RESOLVE_CHILD_SCRATCH_HOME_ENVIRONMENT_VARIABLE)
    {
        let read_path = TatolabStateDirectory::resolve_for_a_reader_without_creating()
            .unwrap()
            .path()
            .to_path_buf();

        assert!(
            read_path.starts_with(&scratch_home),
            "{}",
            read_path.display()
        );
        assert!(!read_path.exists(), "{} was created", read_path.display());
        assert_eq!(TatolabStateDirectory::resolve().unwrap().path(), read_path);
        assert!(read_path.is_dir());
        return;
    }

    let scratch_home = tempfile::Builder::new()
        .prefix("tl-")
        .tempdir_in("/tmp")
        .unwrap();
    let child = crate::test_support::rerun_this_test_in_a_child_process_with_its_environment(
        "tatolab_state_directory::tests::a_reader_resolves_the_state_directory_without_creating_it",
        |child_command| {
            child_command
                .env(
                    READER_RESOLVE_CHILD_SCRATCH_HOME_ENVIRONMENT_VARIABLE,
                    scratch_home.path(),
                )
                .env("TATOLAB_TEST_MACHINE_ROOT", scratch_home.path())
                .env("HOME", scratch_home.path())
                .env_remove("XDG_STATE_HOME");
        },
    );
    assert!(
        child.status.success(),
        "the reader arm failed in the child: {}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr),
    );
}

#[test]
fn a_state_directory_path_that_is_not_a_directory_is_refused_by_name() {
    let state_home = a_temporary_directory_at_owner_only_mode().unwrap();
    let path = state_home.path().join("tatolab");
    std::fs::write(&path, b"").unwrap();

    let refusal = tatolab_state_directory_present_at(path.clone())
        .unwrap_err()
        .to_string();

    assert!(refusal.contains(&path.display().to_string()), "{refusal}");
    assert!(refusal.contains("is not a directory"), "{refusal}");
}
