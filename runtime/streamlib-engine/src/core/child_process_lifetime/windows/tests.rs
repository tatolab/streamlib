// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::JobObjects::{
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use super::job_objects_holding_child_processes::{a_job_limited_by, put_in_the_job};
use super::*;
use crate::iceoryx2::spawn_outside_every_iceoryx2_listener_bind;

const EACH_WAIT_ENDS_WITHIN: Duration = Duration::from_secs(20);

/// Set in a run of this test binary that stands in for a runtime about to be killed.
const STANDS_IN_FOR_A_RUNTIME: &str = "STREAMLIB_TEST_STANDS_IN_FOR_A_RUNTIME";

/// Set in a run of this test binary that stands in for a launcher of another process.
const STANDS_IN_FOR_A_LAUNCHER: &str = "STREAMLIB_TEST_STANDS_IN_FOR_A_LAUNCHER";

/// A child that starts a process of its own, prints that one's id and stays.
fn a_child_that_starts_a_process_of_its_own() -> Command {
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-Command",
            "$p = Start-Process -PassThru -NoNewWindow ping.exe -ArgumentList '-n 120 127.0.0.1'; \
             [Console]::Out.WriteLine(\"started $($p.Id)\"); \
             Start-Sleep 120",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(&mut command);
    command
}

/// The process id after `label` on the first line `child` writes that holds it.
fn the_process_id_written_after(label: &str, child: &mut Child) -> u32 {
    let output = child.stdout.take().expect("the child's output is piped");
    BufReader::new(output)
        .lines()
        .map_while(Result::ok)
        .find_map(|line| line.split_once(label)?.1.trim().parse().ok())
        .expect("the child writes a process id")
}

fn wait_for_the_process_to_end(process_id: u32) {
    let deadline = Instant::now() + EACH_WAIT_ENDS_WITHIN;
    while the_process_exists(process_id) {
        assert!(Instant::now() < deadline, "process {process_id} still runs");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn killing_a_childs_group_ends_what_the_child_started() {
    let mut child =
        spawn_outside_every_iceoryx2_listener_bind(&mut a_child_that_starts_a_process_of_its_own())
            .expect("the child starts");
    let grandchild = the_process_id_written_after("started ", &mut child);
    assert!(the_process_exists(grandchild));

    signal_the_process_group(child.id(), SignalToAChildProcess::Kill);

    child.wait().expect("the killed child is collected");
    wait_for_the_process_to_end(grandchild);
}

/// Not a test of its own: a launcher as a virtual environment's `python.exe` is one, in a job
/// that lets every process it starts leave.
#[test]
fn stand_in_for_a_launcher_whose_job_lets_processes_leave() {
    if std::env::var_os(STANDS_IN_FOR_A_LAUNCHER).is_none() {
        return;
    }
    let job =
        a_job_limited_by(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)
            .expect("the launcher makes its job");
    // SAFETY: the pseudo-handle for this process needs no closing.
    put_in_the_job(&job, unsafe { GetCurrentProcess() }).expect("the launcher joins its job");
    let mut started = Command::new("ping.exe")
        .args(["-n", "120", "127.0.0.1"])
        .stdout(Stdio::null())
        .spawn()
        .expect("ping starts");
    println!("\nstarted {}", started.id());
    started.wait().expect("ping is collected");
}

#[test]
fn killing_a_childs_group_ends_what_a_launcher_that_lets_processes_leave_started() {
    let mut command = Command::new(std::env::current_exe().expect("this test binary has a path"));
    command
        .args([
            "core::child_process_lifetime::windows::tests::\
             stand_in_for_a_launcher_whose_job_lets_processes_leave",
            "--exact",
            "--nocapture",
        ])
        .env(STANDS_IN_FOR_A_LAUNCHER, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(&mut command);
    let mut launcher =
        spawn_outside_every_iceoryx2_listener_bind(&mut command).expect("the launcher starts");
    let started = the_process_id_written_after("started ", &mut launcher);
    assert!(the_process_exists(started));
    assert!(the_process_is_the_child_or_runs_for_it(
        started,
        launcher.id()
    ));
    let mut another_child_command = Command::new("ping.exe");
    another_child_command
        .args(["-n", "120", "127.0.0.1"])
        .stdout(Stdio::null());
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(&mut another_child_command);
    let mut another_child = spawn_outside_every_iceoryx2_listener_bind(&mut another_child_command)
        .expect("ping starts");
    for (process_id, child_id) in [
        (std::process::id(), launcher.id()),
        (another_child.id(), launcher.id()),
        (started, another_child.id()),
    ] {
        assert!(!the_process_is_the_child_or_runs_for_it(
            process_id, child_id
        ));
    }
    signal_the_process_group(another_child.id(), SignalToAChildProcess::Kill);
    another_child.wait().expect("the killed ping is collected");

    signal_the_process_group(launcher.id(), SignalToAChildProcess::Kill);

    launcher.wait().expect("the killed launcher is collected");
    wait_for_the_process_to_end(started);
}

/// Not a test of its own: the process
/// [`a_killed_runtime_leaves_no_process_it_started_behind`] kills.
#[test]
fn stand_in_for_a_runtime_that_is_killed() {
    if std::env::var_os(STANDS_IN_FOR_A_RUNTIME).is_none() {
        return;
    }
    let mut child =
        spawn_outside_every_iceoryx2_listener_bind(&mut a_child_that_starts_a_process_of_its_own())
            .expect("the child starts");
    let grandchild = the_process_id_written_after("started ", &mut child);
    println!("\nchild {}\ngrandchild {grandchild}", child.id());
    std::thread::sleep(EACH_WAIT_ENDS_WITHIN * 3);
}

#[test]
fn a_killed_runtime_leaves_no_process_it_started_behind() {
    let mut stand_in = Command::new(std::env::current_exe().expect("this test binary has a path"))
        .args([
            "core::child_process_lifetime::windows::tests::stand_in_for_a_runtime_that_is_killed",
            "--exact",
            "--nocapture",
        ])
        .env(STANDS_IN_FOR_A_RUNTIME, "1")
        .stdout(Stdio::piped())
        .spawn()
        .expect("the stand-in starts");
    let mut lines = BufReader::new(stand_in.stdout.take().expect("its output is piped")).lines();
    let mut the_process_id_after = |label: &str| -> u32 {
        lines
            .by_ref()
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix(label)?.trim().parse().ok())
            .expect("the stand-in names each process")
    };
    let child = the_process_id_after("child ");
    let grandchild = the_process_id_after("grandchild ");
    assert!(the_process_exists(child) && the_process_exists(grandchild));

    stand_in.kill().expect("the stand-in is killed");
    stand_in.wait().expect("the stand-in is collected");

    wait_for_the_process_to_end(child);
    wait_for_the_process_to_end(grandchild);
}
