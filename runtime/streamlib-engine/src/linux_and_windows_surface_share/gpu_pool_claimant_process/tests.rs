// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// A child that runs until it is stopped, and not past a minute.
fn a_child_that_keeps_running() -> std::process::Child {
    #[cfg(unix)]
    let mut command = std::process::Command::new("sleep");
    #[cfg(unix)]
    command.arg("30");
    #[cfg(windows)]
    let mut command = std::process::Command::new("ping");
    #[cfg(windows)]
    command
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null());
    command.spawn().expect("a child to stop")
}

#[test]
fn this_process_is_held_but_never_stopped_or_waited_on() {
    let this_process = GpuPoolClaimantProcess::hold_the_peer(std::process::id()).unwrap();

    this_process.kill();

    assert!(!this_process.wait_until_it_has_exited());
    assert!(this_process.claimant().incarnation_of_the_pid > 0);
}

#[test]
fn a_dropped_claimant_is_stopped_and_waited_on() {
    let mut child = a_child_that_keeps_running();
    let claimant = GpuPoolClaimantProcess::hold_the_peer(child.id()).expect("a live child is held");

    claimant.kill();

    assert!(claimant.wait_until_it_has_exited());
    let exit = child.wait().expect("the child is reaped");
    assert!(!exit.success(), "the child was stopped, not left to finish");
}

#[test]
fn a_pid_whose_process_has_ended_is_refused() {
    let mut finished = a_child_that_keeps_running();
    let pid = finished.id();
    finished.kill().expect("the child is stopped");
    finished.wait().expect("the child is reaped");

    // On Windows `finished` still holds the ended process, which keeps its id from another.
    assert!(GpuPoolClaimantProcess::hold_the_peer(pid).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn the_start_time_is_read_past_a_command_name_holding_spaces_and_parentheses() {
    let stat = "4242 (a (weird) name) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 \
                987654 1000 50";

    assert_eq!(
        linux::incarnation_of_the_pid_in_a_proc_stat_line(stat),
        Some(987_654)
    );
}
