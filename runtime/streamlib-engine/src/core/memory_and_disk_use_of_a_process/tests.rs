// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::Write as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{MemoryAndDiskUse, use_of_the_child_and_what_it_started, use_of_this_process};
use crate::core::child_process_lifetime::{SignalToAChildProcess, signal_the_process_group};
use crate::core::test_support::at_owner_only_mode;

/// Beside the program under test, which is on a disk where the temporary directory may be in
/// memory.
fn a_directory_on_disk() -> tempfile::TempDir {
    let program = std::env::current_exe().unwrap();
    at_owner_only_mode(tempfile::tempdir_in(program.parent().unwrap()).unwrap()).unwrap()
}

/// What `child` uses with the programs it started, once that `is_so`.
fn used_once(child: &Child, is_so: impl Fn(&MemoryAndDiskUse) -> bool) -> MemoryAndDiskUse {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let used = use_of_the_child_and_what_it_started(child.id());
        if let Some(used) = used
            && is_so(&used)
        {
            return used;
        }
        assert!(Instant::now() < until, "{used:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn memory_a_process_fills_and_a_file_it_writes_are_in_what_it_uses() {
    const HELD: usize = 64 << 20;
    let directory = a_directory_on_disk();
    let before = use_of_this_process().unwrap();
    let held = vec![7_u8; HELD];
    let mut file = std::fs::File::create(directory.path().join("frames")).unwrap();
    file.write_all(&held).unwrap();
    file.sync_all().unwrap();
    let after = use_of_this_process().unwrap();
    // The tests that run beside this one let go of memory too.
    assert!(
        after.memory_bytes >= before.memory_bytes + HELD as u64 / 2,
        "{before:?} {after:?}"
    );
    assert!(
        after.bytes_written >= before.bytes_written + HELD as u64,
        "{before:?} {after:?}"
    );
    drop(held);
}

#[test]
fn a_child_that_ended_uses_nothing_that_is_told() {
    let mut ended = Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    ended.wait().unwrap();
    assert_eq!(use_of_the_child_and_what_it_started(ended.id()), None);
}

/// What the program wrote is told while its parent runs, never twice as that ends, and once that
/// ended, and is none of what this process moved itself.
///
/// The program's own parent waits for it at once: until one is waited for, only an administrator is
/// told what it moved.
#[cfg(target_os = "linux")]
#[test]
fn what_a_program_the_child_started_wrote_is_told_once() {
    use crate::linux::memory_and_disk_use_of_a_process::moved_by_the_children_waited_for;

    const A_FILE: u64 = 8 << 20;
    let directory = a_directory_on_disk();
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(
            "exec 3<&0; \
             { dd if=/dev/zero of=written bs=1048576 count=8 2>/dev/null; read go <&3; } & \
             wait; read end",
        )
        .current_dir(directory.path())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut told = vec![used_once(&child, |used| used.bytes_written >= A_FILE)];
    let mut to_the_child = child.stdin.take().unwrap();
    to_the_child.write_all(b"go\n").unwrap();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        told.push(use_of_the_child_and_what_it_started(child.id()).unwrap());
    }
    told.push(used_once(&child, |used| used.bytes_written >= A_FILE));
    assert!(
        told.iter().all(|used| used.bytes_written < A_FILE * 2),
        "{told:?}"
    );
    let (_, by_children_before) = moved_by_the_children_waited_for();
    to_the_child.write_all(b"end\n").unwrap();
    child.wait().unwrap();
    let (_, by_children_after) = moved_by_the_children_waited_for();
    assert!(by_children_after >= by_children_before + A_FILE);
}

#[test]
fn a_program_the_child_started_is_counted_with_it() {
    let mut starts_another_once_told = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", "set /p go= & ping -n 60 127.0.0.1"]);
        command
    } else {
        let mut command = Command::new("sh");
        command.args(["-c", "read go; sleep 60; :"]);
        command
    };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut starts_another_once_told, 0);
    let mut child = starts_another_once_told
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    #[cfg(windows)]
    crate::core::child_process_lifetime::hold_the_child_and_what_it_starts_in_a_job_of_its_own(
        &child,
    );
    let alone = used_once(&child, |used| used.memory_bytes > 0);
    let mut to_the_child = child.stdin.take().unwrap();
    to_the_child.write_all(b"go\r\n").unwrap();
    used_once(&child, |used| {
        used.memory_bytes > alone.memory_bytes + (256 << 10)
    });
    signal_the_process_group(child.id(), SignalToAChildProcess::Kill);
    child.wait().unwrap();
}
