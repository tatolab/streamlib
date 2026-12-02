// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::unix::fs::PermissionsExt;

use super::*;

/// Set only in the child process the umask test re-runs itself in.
const UMASK_CHILD_ENVIRONMENT_VARIABLE: &str = "STREAMLIB_TEST_TEMPORARY_DIRECTORY_UMASK_CHILD";

/// The umask iceoryx2 0.10 holds the whole process under while it binds a
/// listener's socket.
const UMASK_WHILE_ICEORYX2_BINDS_A_LISTENER: libc::mode_t = 0o177;

fn mode_of(path: &std::path::Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// A temporary directory made under iceoryx2's bind umask still carries its
/// owner search bit. Modes are read rather than entries opened, so a run as
/// root, which ignores the search bit, still tells the two apart.
///
/// Fail-without-fix: a plain `tempfile::tempdir()` made under that umask
/// comes out 0o600, and a local API socket bound inside it is refused with
/// "Permission denied (os error 13)".
#[test]
fn a_temporary_directory_made_under_a_listener_binds_umask_can_be_entered() {
    if std::env::var_os(UMASK_CHILD_ENVIRONMENT_VARIABLE).is_some() {
        // SAFETY: `umask` only swaps the process's file-creation mask; this
        // child process runs this one test and nothing else.
        unsafe { libc::umask(UMASK_WHILE_ICEORYX2_BINDS_A_LISTENER) };
        let plain = tempfile::tempdir().unwrap();
        let owner_only = a_temporary_directory_at_owner_only_mode().unwrap();

        assert_eq!(
            mode_of(plain.path()),
            0o600,
            "the bind umask strips the search bit"
        );
        assert_eq!(mode_of(owner_only.path()), 0o700);
        return;
    }

    let child = crate::core::test_support::rerun_this_test_in_a_child_process(
        "core::runtime::a_temporary_directory_for_a_test::tests::a_temporary_directory_made_under_a_listener_binds_umask_can_be_entered",
        UMASK_CHILD_ENVIRONMENT_VARIABLE,
        std::ffi::OsStr::new("1"),
    );
    assert!(
        child.status.success(),
        "the umask arm failed in the child: {}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr),
    );
}
