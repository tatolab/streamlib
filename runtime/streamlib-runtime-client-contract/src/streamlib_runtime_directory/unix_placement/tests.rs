// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::process_umask_kept_from_iceoryx2_listener_binds::create_directory_at_the_process_umask;
use crate::streamlib_runtime_directory::current_process_uid;
use crate::test_support::a_temporary_directory_at_owner_only_mode;
use std::os::unix::fs::PermissionsExt;

/// Which resolver a refusal or placement test drives.
#[derive(Debug, Clone, Copy)]
enum ResolverArm {
    TheRuntimes,
    AReadersWithoutCreating,
}

const BOTH_RESOLVER_ARMS: [ResolverArm; 2] = [
    ResolverArm::TheRuntimes,
    ResolverArm::AReadersWithoutCreating,
];

fn resolve_with(
    arm: ResolverArm,
    xdg_runtime_dir: Option<OsString>,
    platform_is_linux: bool,
    shared_temporary_directory: &Path,
    uid: u32,
) -> Result<StreamlibRuntimeDirectory, StreamlibRuntimeDirectoryRefusal> {
    match arm {
        ResolverArm::TheRuntimes => resolve_streamlib_runtime_directory_for_the_runtime(
            xdg_runtime_dir,
            platform_is_linux,
            shared_temporary_directory,
            uid,
        ),
        ResolverArm::AReadersWithoutCreating => {
            resolve_streamlib_runtime_directory_for_a_reader_without_creating(
                xdg_runtime_dir,
                platform_is_linux,
                shared_temporary_directory,
                uid,
            )
        }
    }
}

fn fallback_path_for(shared_temporary_directory: &Path) -> PathBuf {
    shared_temporary_directory.join(format!("streamlib-{}", current_process_uid()))
}

fn refusal_text(
    outcome: Result<StreamlibRuntimeDirectory, StreamlibRuntimeDirectoryRefusal>,
) -> String {
    match outcome {
        Ok(directory) => panic!(
            "the resolver must refuse, but it resolved {}",
            directory.path().display()
        ),
        Err(refusal) => refusal.to_string(),
    }
}

#[test]
fn a_set_xdg_runtime_dir_resolves_to_its_streamlib_folder() {
    let xdg_runtime_dir = a_temporary_directory_at_owner_only_mode().unwrap();
    let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();

    let directory = resolve_streamlib_runtime_directory_for_the_runtime(
        Some(xdg_runtime_dir.path().as_os_str().to_owned()),
        true,
        shared_temporary_directory.path(),
        current_process_uid(),
    )
    .unwrap();

    assert_eq!(directory.path(), xdg_runtime_dir.path().join("streamlib"));
    assert!(directory.path().is_dir());
    assert!(!fallback_path_for(shared_temporary_directory.path()).exists());
}

#[test]
fn an_empty_xdg_runtime_dir_takes_the_per_user_fallback() {
    for arm in BOTH_RESOLVER_ARMS {
        let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();

        let directory = resolve_with(
            arm,
            Some(OsString::new()),
            true,
            shared_temporary_directory.path(),
            current_process_uid(),
        )
        .unwrap();

        assert_eq!(
            directory.path(),
            fallback_path_for(shared_temporary_directory.path()),
            "{arm:?}"
        );
    }
}

#[test]
fn an_unset_xdg_runtime_dir_creates_an_owner_only_fallback() {
    let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();

    let directory = resolve_streamlib_runtime_directory_for_the_runtime(
        None,
        true,
        shared_temporary_directory.path(),
        current_process_uid(),
    )
    .unwrap();

    let metadata = std::fs::symlink_metadata(directory.path()).unwrap();
    assert!(metadata.is_dir());
    assert_eq!(metadata.uid(), current_process_uid());
    assert_eq!(metadata.mode() & 0o777, 0o700);
}

#[test]
fn a_fallback_that_already_exists_and_passes_the_check_is_taken_as_it_is() {
    for arm in BOTH_RESOLVER_ARMS {
        let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let fallback = fallback_path_for(shared_temporary_directory.path());
        create_an_owner_only_directory_and_its_missing_parents(&fallback).unwrap();
        std::fs::write(fallback.join("left-by-an-earlier-run"), b"").unwrap();

        let directory = resolve_with(
            arm,
            None,
            true,
            shared_temporary_directory.path(),
            current_process_uid(),
        )
        .unwrap();

        assert_eq!(directory.path(), fallback, "{arm:?}");
        assert!(fallback.join("left-by-an-earlier-run").exists(), "{arm:?}");
    }
}

#[test]
fn a_fallback_that_is_a_symlink_is_refused_by_name() {
    for arm in BOTH_RESOLVER_ARMS {
        let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let somewhere_else = a_temporary_directory_at_owner_only_mode().unwrap();
        let fallback = fallback_path_for(shared_temporary_directory.path());
        std::os::unix::fs::symlink(somewhere_else.path(), &fallback).unwrap();

        let refusal = refusal_text(resolve_with(
            arm,
            None,
            true,
            shared_temporary_directory.path(),
            current_process_uid(),
        ));

        assert!(
            refusal.contains(&fallback.display().to_string()),
            "{arm:?}: {refusal}"
        );
        assert!(refusal.contains("symlink"), "{arm:?}: {refusal}");
    }
}

#[test]
fn a_fallback_owned_by_another_uid_is_refused_by_name() {
    for arm in BOTH_RESOLVER_ARMS {
        let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let this_uid = current_process_uid();
        let another_uid = this_uid.wrapping_add(1);
        let fallback = shared_temporary_directory
            .path()
            .join(format!("streamlib-{another_uid}"));
        create_an_owner_only_directory_and_its_missing_parents(&fallback).unwrap();

        let refusal = refusal_text(resolve_with(
            arm,
            None,
            true,
            shared_temporary_directory.path(),
            another_uid,
        ));

        assert!(
            refusal.contains(&fallback.display().to_string()),
            "{arm:?}: {refusal}"
        );
        assert!(
            refusal.contains(&format!("owned by uid {this_uid}, not uid {another_uid}")),
            "{arm:?}: {refusal}"
        );
    }
}

#[test]
fn a_fallback_open_to_other_users_is_refused_by_name_at_0755() {
    a_fallback_at_this_mode_is_refused_naming_it(0o755);
}

#[test]
fn a_fallback_open_to_its_group_is_refused_by_name_at_0770() {
    a_fallback_at_this_mode_is_refused_naming_it(0o770);
}

fn a_fallback_at_this_mode_is_refused_naming_it(mode: u32) {
    for arm in BOTH_RESOLVER_ARMS {
        let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let fallback = fallback_path_for(shared_temporary_directory.path());
        create_directory_at_the_process_umask(&fallback).unwrap();
        std::fs::set_permissions(&fallback, std::fs::Permissions::from_mode(mode)).unwrap();

        let refusal = refusal_text(resolve_with(
            arm,
            None,
            true,
            shared_temporary_directory.path(),
            current_process_uid(),
        ));

        assert!(
            refusal.contains(&fallback.display().to_string()),
            "{arm:?}: {refusal}"
        );
        assert!(
            refusal.contains(&format!("mode is {mode:o}")),
            "{arm:?}: {refusal}"
        );
    }
}

#[test]
fn a_fallback_that_is_not_a_directory_is_refused_by_name() {
    for arm in BOTH_RESOLVER_ARMS {
        let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let fallback = fallback_path_for(shared_temporary_directory.path());
        std::fs::write(&fallback, b"").unwrap();

        let refusal = refusal_text(resolve_with(
            arm,
            None,
            true,
            shared_temporary_directory.path(),
            current_process_uid(),
        ));

        assert!(
            refusal.contains(&fallback.display().to_string()),
            "{arm:?}: {refusal}"
        );
        assert!(refusal.contains("not a directory"), "{arm:?}: {refusal}");
    }
}

#[test]
fn a_reader_takes_a_set_xdg_runtime_dirs_streamlib_folder_without_creating_or_checking_it() {
    let xdg_runtime_dir = a_temporary_directory_at_owner_only_mode().unwrap();
    let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    std::fs::set_permissions(
        xdg_runtime_dir.path(),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    let directory = resolve_streamlib_runtime_directory_for_a_reader_without_creating(
        Some(xdg_runtime_dir.path().as_os_str().to_owned()),
        true,
        shared_temporary_directory.path(),
        current_process_uid(),
    )
    .unwrap();

    assert_eq!(directory.path(), xdg_runtime_dir.path().join("streamlib"));
    assert!(!directory.path().exists());
    assert_eq!(
        directory.local_api_socket_path(),
        xdg_runtime_dir
            .path()
            .join("streamlib")
            .join("local-api.sock")
    );
    assert!(!fallback_path_for(shared_temporary_directory.path()).exists());
}

#[test]
fn a_reader_with_xdg_runtime_dir_unset_takes_the_per_user_fallback() {
    let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();

    let directory = resolve_streamlib_runtime_directory_for_a_reader_without_creating(
        None,
        true,
        shared_temporary_directory.path(),
        current_process_uid(),
    )
    .unwrap();

    assert_eq!(
        directory.path(),
        fallback_path_for(shared_temporary_directory.path())
    );
}

#[test]
fn a_reader_off_linux_takes_the_per_user_fallback_whatever_xdg_runtime_dir_says() {
    let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();

    let directory = resolve_streamlib_runtime_directory_for_a_reader_without_creating(
        Some(OsString::from("/run/user/1000")),
        false,
        shared_temporary_directory.path(),
        current_process_uid(),
    )
    .unwrap();

    assert_eq!(
        directory.path(),
        fallback_path_for(shared_temporary_directory.path())
    );
}

#[test]
fn a_fallback_that_does_not_exist_yet_is_resolved_for_a_reader_without_being_created() {
    let shared_temporary_directory = a_temporary_directory_at_owner_only_mode().unwrap();

    let directory = resolve_streamlib_runtime_directory_for_a_reader_without_creating(
        None,
        true,
        shared_temporary_directory.path(),
        current_process_uid(),
    )
    .unwrap();

    assert_eq!(
        directory.path(),
        fallback_path_for(shared_temporary_directory.path())
    );
    assert!(!directory.path().exists());
}
