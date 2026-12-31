// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::Write as _;

use super::{MemoryAndDiskUse, use_of_the_child_and_what_it_started, use_of_the_process};
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;

#[test]
fn memory_a_process_fills_and_a_file_it_writes_are_in_what_it_uses() {
    const HELD: usize = 64 << 20;
    let this_process = || use_of_the_process(std::process::id()).expect("it runs");
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let before = this_process();
    let held = vec![7_u8; HELD];
    let mut file = std::fs::File::create(directory.path().join("frames")).unwrap();
    file.write_all(&held).unwrap();
    file.sync_all().unwrap();
    let after = this_process();
    // The tests that run beside this one let go of memory too.
    assert!(
        after.memory_bytes >= before.memory_bytes + HELD as u64 / 2,
        "{before:?} {after:?}"
    );
    assert!(after.bytes_written >= before.bytes_written);
    drop(held);
}

#[test]
fn a_process_that_ended_uses_nothing_that_is_told() {
    let mut ended = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let process_id = ended.id();
    ended.wait().unwrap();
    assert_eq!(use_of_the_process(process_id), None);
    assert_eq!(use_of_the_child_and_what_it_started(process_id), None);
}

/// A shell that starts another program, which writes to a file and holds the shell up after.
#[cfg(unix)]
#[test]
fn a_program_the_child_started_is_counted_with_it() {
    use std::io::Read as _;
    use std::os::unix::process::CommandExt as _;

    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg("sh -c 'dd if=/dev/zero of=written bs=1048576 count=8 2>/dev/null; echo; sleep 60'; :")
        .current_dir(directory.path())
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();
    let mut it_wrote = [0];
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut it_wrote)
        .unwrap();
    let alone = use_of_the_process(child.id());
    let together = use_of_the_child_and_what_it_started(child.id());
    // SAFETY: the group is this test's own unreaped child's.
    unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
    child.wait().unwrap();
    let (
        Some(MemoryAndDiskUse {
            memory_bytes: alone,
            ..
        }),
        Some(MemoryAndDiskUse {
            memory_bytes: together,
            ..
        }),
    ) = (alone, together)
    else {
        panic!("the child runs: {alone:?} {together:?}");
    };
    assert!(together > alone, "{together} is more than {alone}");
}
