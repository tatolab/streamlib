// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A recorded project that keeps crashing `tatolabd` is recorded failed, GPU-free:
//! the crash-on-demand test node crashes the runtime while its project loads,
//! twice, and the next start lists the project failed with its reason and
//! skips it; a `reload_project` of its project retries it past its crash, to the
//! GPU the runtime is left without, which fails it for that reason instead. Built with
//! `--features machine-directories-under-a-test-root`, which registers the
//! node.

#![cfg(feature = "machine-directories-under-a-test-root")]

mod common;

use common::{
    SpawnedTatolabd, TatolabTestMachineRoot, TemporaryRuntimeUnit, a_comp_graph_crashing_while,
    a_project_record, an_executable_standing_in_for_the_interpreter,
    call_a_tool_over_the_local_api, expect_the_runtime_to_crash_on_segv,
    the_project_action_once_ended, the_reloads_queued_at_the_start,
};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

#[test]
fn a_project_crashing_the_runtime_twice_is_failed_named_with_its_reason_and_a_run_retries_it() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let crash_trigger = machine_root.project_directory().join("crash-armed");
    std::fs::write(&crash_trigger, "").unwrap();
    let crasher = a_project_record(
        "crasher",
        a_comp_graph_crashing_while(&crash_trigger),
        &machine_root.project_directory(),
        &an_executable_standing_in_for_the_interpreter(),
        false,
    );
    machine_root.project_records().write(&crasher).unwrap();
    let crasher_project_id = crasher.project_id;
    let the_crashers_record = || {
        machine_root
            .current_project_record_of(&crasher_project_id)
            .expect("the crasher's record stays")
    };
    let run_in_progress_record = machine_root.runtime_run_in_progress_record_path();

    expect_the_runtime_to_crash_on_segv(
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd),
    );
    assert_eq!(
        std::fs::read_to_string(&run_in_progress_record).unwrap(),
        format!("{crasher_project_id}\tSIGSEGV\n"),
        "the crash was not pinned on the id of the project that was loading"
    );
    expect_the_runtime_to_crash_on_segv(
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd),
    );
    let after_two_crashes = the_crashers_record();
    assert_eq!(after_two_crashes.runtime_crashes_in_a_row_implicating_it, 1);
    assert!(!after_two_crashes.is_failed());

    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd),
    );
    let reloads_queued = the_reloads_queued_at_the_start(&runtime.standard_error());
    assert_eq!(reloads_queued.len(), 1, "one re-load for the one project");
    the_project_action_once_ended(&machine_root.local_api_socket_path(), &reloads_queued[0]);
    let listed = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "list_open_projects",
        serde_json::json!({}),
    )
    .json();
    let after_two_crashes_and_the_start_that_failed_it = the_crashers_record();
    assert_eq!(
        listed["projects"][0]["project_id"],
        crasher_project_id.as_str(),
        "{listed}"
    );
    assert_eq!(listed["projects"][0]["state"], "failed", "{listed}");
    let failed_because = listed["projects"][0]["failed_because"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        failed_because.contains("the runtime's last 2 crashes in a row")
            && failed_because.contains("SIGSEGV"),
        "{listed}"
    );
    let standard_error = runtime.standard_error();
    assert!(
        standard_error.contains(&format!(
            "the project `{crasher_project_id}` is failed, so it is re-loaded held from its document"
        )),
        "{standard_error}"
    );

    std::fs::remove_file(&crash_trigger).unwrap();
    let venv_bin = machine_root.project_directory().join(".venv/bin");
    create_directory_and_its_missing_parents_at_the_process_umask(&venv_bin).unwrap();
    std::fs::write(venv_bin.with_file_name("pyvenv.cfg"), "").unwrap();
    std::os::unix::fs::symlink(
        an_executable_standing_in_for_the_interpreter(),
        venv_bin.join("python"),
    )
    .unwrap();
    let retried = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "reload_project",
        serde_json::json!({"project_directory": machine_root.project_directory()}),
    )
    .json();
    let retry_once_ended = the_project_action_once_ended(
        &machine_root.local_api_socket_path(),
        retried["action"]
            .as_str()
            .expect("`reload_project` answers its action"),
    );
    runtime.interrupt_and_expect_a_clean_exit();

    assert_eq!(
        (
            &retry_once_ended["state"],
            &retry_once_ended["projects"][0]["state"]
        ),
        (&"done".into(), &"failed".into()),
        "{retry_once_ended}"
    );
    let retried_project_id = retry_once_ended["projects"][0]["project_id"]
        .as_str()
        .expect("the retry names the project it ran");
    let standard_error = runtime.standard_error();
    assert!(
        standard_error.contains(&format!("the project `{retried_project_id}` failed: "))
            && standard_error.contains("the engine could not give the project its GPU context"),
        "the retry did not load the project past its crash to the GPU this runtime was left \
         without:\n{standard_error}"
    );
    assert!(
        !run_in_progress_record.exists(),
        "a clean stop left the run-in-progress record behind"
    );
    let after_the_retry = machine_root
        .current_project_record_of(retried_project_id)
        .expect("the retry records the project");
    assert_eq!(
        after_the_retry.runtime_crashes_in_a_row_implicating_it, 0,
        "a run replaces the record, so the crashes it was failed for count no longer"
    );
    assert!(
        after_the_retry
            .failed_because
            .as_deref()
            .is_some_and(|failed_because| failed_because.contains("GPU context")),
        "the retry is failed for its own reason, not the crashes: {after_the_retry:?}"
    );
    assert_ne!(
        after_the_retry,
        after_two_crashes_and_the_start_that_failed_it
    );
}

#[test]
fn a_recorded_project_whose_venv_was_deleted_comes_back_failed_naming_the_venv() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let deleted_interpreter = machine_root.project_directory().join(".venv/bin/python");
    machine_root
        .project_records()
        .write(&a_project_record(
            "orphan",
            common::a_native_comp_graph(),
            &machine_root.project_directory(),
            &deleted_interpreter,
            false,
        ))
        .unwrap();

    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd),
    );
    let reloads_queued = the_reloads_queued_at_the_start(&runtime.standard_error());
    assert_eq!(reloads_queued.len(), 1, "one re-load for the one project");
    let reload_once_ended =
        the_project_action_once_ended(&machine_root.local_api_socket_path(), &reloads_queued[0]);
    let listed = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "list_open_projects",
        serde_json::json!({}),
    )
    .json();
    runtime.interrupt_and_expect_a_clean_exit();

    assert_eq!(
        (
            &reload_once_ended["state"],
            &reload_once_ended["projects"][0]["state"]
        ),
        (&"done".into(), &"failed".into()),
        "{reload_once_ended}"
    );
    assert_eq!(listed["projects"][0]["state"], "failed", "{listed}");
    let failed_because = listed["projects"][0]["failed_because"]
        .as_str()
        .unwrap_or_default();
    assert!(
        failed_because.contains(&format!("{} does not start", deleted_interpreter.display()))
            && failed_because.contains("the runtime unit carries no uv"),
        "{listed}"
    );
}
