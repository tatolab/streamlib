// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::process_umask_kept_from_iceoryx2_listener_binds::create_directory_at_the_process_umask;
use crate::test_support::{UMASK_WHILE_ICEORYX2_BINDS_A_LISTENER, mode_of};
use std::os::unix::fs::PermissionsExt;

/// Set only in the child process the umask test re-runs itself in.
const UMASK_CHILD_SCRATCH_DIRECTORY_ENVIRONMENT_VARIABLE: &str =
    "STREAMLIB_TEST_UMASK_CHILD_SCRATCH_DIRECTORY";

/// Under the umask iceoryx2 binds a listener with, a plain `create_dir`
/// comes out 0o600 — no owner search bit, so a plain `create_dir_all`
/// cannot even make a second level — while every level this creates comes
/// out at exactly owner-only.
///
/// The umask is process-wide, so the child test process sets it and every
/// test running beside this one keeps its own. Modes are read rather than
/// entries written, so a run as root — which ignores the search bit — still
/// tells the two apart.
///
/// Fail-without-fix: leave the mode to the umask, or apply it only once
/// every level is created, and the nested level cannot be created at all.
#[test]
fn a_directory_created_under_iceoryx2s_bind_umask_comes_out_owner_only() {
    if let Some(scratch_directory) =
        std::env::var_os(UMASK_CHILD_SCRATCH_DIRECTORY_ENVIRONMENT_VARIABLE)
    {
        let scratch_directory = Path::new(&scratch_directory);
        // SAFETY: `umask` only swaps the process's file-creation mask; this
        // child process runs this one test and nothing else.
        unsafe { libc::umask(UMASK_WHILE_ICEORYX2_BINDS_A_LISTENER) };

        let plain = scratch_directory.join("plain");
        create_directory_at_the_process_umask(&plain).unwrap();
        assert_eq!(
            mode_of(&plain),
            0o600,
            "the premise: the umask takes the search bit"
        );

        let nested = scratch_directory.join("owner-only").join("nested");
        create_an_owner_only_directory_and_its_missing_parents(&nested).unwrap();
        for level in [nested.parent().unwrap(), nested.as_path()] {
            assert_eq!(
                mode_of(level),
                OWNER_ONLY_DIRECTORY_MODE,
                "{}",
                level.display()
            );
        }
        std::fs::write(nested.join("an-entry"), b"").unwrap();
        return;
    }

    let scratch_directory =
        crate::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let child = crate::test_support::rerun_this_test_in_a_child_process(
        "owner_only_directory::tests::a_directory_created_under_iceoryx2s_bind_umask_comes_out_owner_only",
        UMASK_CHILD_SCRATCH_DIRECTORY_ENVIRONMENT_VARIABLE,
        scratch_directory.path().as_os_str(),
    );
    assert!(
        child.status.success(),
        "the umask arm failed in the child: {}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr),
    );
}

/// A directory that was already there is left exactly as it was, even when
/// its owner cannot enter it: it is not this call's to change.
#[test]
fn a_directory_that_already_existed_is_left_as_it_was() {
    let scratch_directory =
        crate::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let already_there = scratch_directory.path().join("already-there");
    create_directory_at_the_process_umask(&already_there).unwrap();
    std::fs::set_permissions(&already_there, std::fs::Permissions::from_mode(0o500)).unwrap();

    create_an_owner_only_directory_and_its_missing_parents(&already_there).unwrap();

    assert_eq!(mode_of(&already_there), 0o500);
    std::fs::set_permissions(
        &already_there,
        std::fs::Permissions::from_mode(OWNER_ONLY_DIRECTORY_MODE),
    )
    .unwrap();
}
