// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolabd` hosting a started native-only project on the GPU: a recorded project
//! re-loaded and started at the runtime's start, the engine's signal ladder
//! over it, and a recorded project that keeps crashing the runtime failed while
//! every other comes back. Rig-only:
//! `cargo test -p tatolabd --features hardware-tests,machine-directories-under-a-test-root`.

#![cfg(all(
    feature = "hardware-tests",
    feature = "machine-directories-under-a-test-root"
))]

mod common;

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use common::{
    AN_INTERRUPTED_RUNTIME_EXITS_WITHIN, SpawnedTatolabd, TatolabTestMachineRoot,
    TemporaryRuntimeUnit, a_comp_graph_crashing_while, a_native_comp_graph, a_project_record,
    an_executable_standing_in_for_the_interpreter, call_a_tool_over_the_local_api,
    expect_the_runtime_to_crash_on_segv, the_listed_location_of_the_project,
    the_local_apis_answer_to, the_project_action_once_ended, the_reloads_queued_at_the_start,
};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

/// One engine on the GPU at a time, so the tests' runs never contend for it.
static ONE_PROJECT_ON_THE_GPU_AT_A_TIME: Mutex<()> = Mutex::new(());

const THE_RECORDED_PROJECT_STARTS_WITHIN: Duration = Duration::from_secs(60);

/// The line the runtime logs once the project `project_id` started.
fn the_project_started_log_line(project_id: &str) -> String {
    format!("[start] The project `{project_id}` started")
}

/// A `tatolabd` on a fresh machine whose recorded project, the project `main`, is
/// re-loaded and started at its start; returns it and the project's id.
fn start_tatolabd_re_loading_the_recorded_native_only_project(
    runtime_unit: &TemporaryRuntimeUnit,
    machine_root: &TatolabTestMachineRoot,
) -> (SpawnedTatolabd, String) {
    let main = a_project_record(
        "main",
        a_native_comp_graph(),
        &machine_root.project_directory(),
        &an_executable_standing_in_for_the_interpreter(),
        false,
    );
    machine_root.project_records().write(&main).unwrap();
    let mut runtime = SpawnedTatolabd::spawn(machine_root.tatolabd_command(&runtime_unit.tatolabd));
    runtime.wait_until_standard_error_carries(
        &the_project_started_log_line(&main.project_id),
        THE_RECORDED_PROJECT_STARTS_WITHIN,
    );
    (runtime, main.project_id)
}

/// `list_open_projects` once the re-loads `runtime` queued at its start have ended: a
/// recorded project starts inside the action that re-loads it, so its `started`
/// line can come before the listing stops showing it `preparing`.
fn the_listed_projects_once_the_reloads_ended(
    runtime: &SpawnedTatolabd,
    local_api_socket_path: &Path,
) -> serde_json::Value {
    for reload in the_reloads_queued_at_the_start(&runtime.standard_error()) {
        the_project_action_once_ended(local_api_socket_path, &reload);
    }
    call_a_tool_over_the_local_api(
        local_api_socket_path,
        "list_open_projects",
        serde_json::json!({}),
    )
    .json()
}

#[test]
fn a_recorded_project_is_re_loaded_and_started_at_the_start_and_stopped_cleanly_by_an_interrupt() {
    let _one_at_a_time = ONE_PROJECT_ON_THE_GPU_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let (mut runtime, main_project_id) =
        start_tatolabd_re_loading_the_recorded_native_only_project(&runtime_unit, &machine_root);

    let graph = the_local_apis_answer_to(
        &machine_root.local_api_socket_path(),
        "graph",
        &serde_json::json!({}),
    );
    let listed =
        the_listed_projects_once_the_reloads_ended(&runtime, &machine_root.local_api_socket_path());
    runtime.interrupt_and_expect_a_clean_exit();

    assert_eq!(
        graph["projects"][0]["project_id"],
        main_project_id.as_str(),
        "{graph}"
    );
    assert_eq!(
        listed["projects"],
        serde_json::json!([{
            "project_id": main_project_id,
            "display_name": "main",
            "location": the_listed_location_of_the_project(&machine_root.project_directory()),
            "state": "running",
            "condition": {"load": "loaded", "health": "healthy", "diagnostics": []},
            "node_count": 1,
            "failed_because": null,
            "capture_devices_whose_access_was_never_asked_for": [],
            "action": null,
            "step": null,
            "time_held": false,
        }])
    );
    assert!(
        runtime
            .standard_error()
            .contains(&format!("[stop] The project `{main_project_id}` stopped")),
        "{}",
        runtime.standard_error()
    );
    assert!(
        !machine_root
            .current_project_record_of(&main_project_id)
            .expect("the record stays")
            .closed,
        "a runtime's stop leaves its recorded projects to re-load at the next start"
    );
}

#[test]
fn a_running_project_is_recorded_into_the_runtimes_state_directory() {
    let _one_at_a_time = ONE_PROJECT_ON_THE_GPU_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let (mut runtime, main_project_id) =
        start_tatolabd_re_loading_the_recorded_native_only_project(&runtime_unit, &machine_root);
    let call = |operation: &str, params| {
        call_a_tool_over_the_local_api(&machine_root.local_api_socket_path(), operation, params)
            .json()
    };

    let started = call(
        "start_recording",
        serde_json::json!({"project_id": main_project_id, "seconds": 1}),
    );
    std::thread::sleep(Duration::from_secs(1));
    let saved = call(
        "stop_recording",
        serde_json::json!({"recording_id": started["recording_id"]}),
    );
    runtime.interrupt_and_expect_a_clean_exit();

    let saved_file = Path::new(saved["path"].as_str().expect("the recording is saved"));
    assert_eq!(
        saved_file.parent(),
        Some(machine_root.state_directory().join("recordings").as_path())
    );
    assert!(saved_file.metadata().unwrap().len() > 0);
    assert!(saved["events_recorded"].as_u64().unwrap() > 0, "{saved}");
    assert_eq!(saved["events_lost"], 0, "{saved}");
}

/// The engine's ladder, reused as-is: graceful, forced, then the process gone
/// with status 130. The interrupts land within the run loop's own poll
/// interval, so the third arrives while the engine still owns the signals.
#[test]
fn a_third_interrupt_ends_the_process_with_status_130() {
    let _one_at_a_time = ONE_PROJECT_ON_THE_GPU_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let (mut runtime, _main_project_id) =
        start_tatolabd_re_loading_the_recorded_native_only_project(&runtime_unit, &machine_root);

    for _ in 0..3 {
        runtime.deliver(libc::SIGINT);
        // Apart, so the kernel does not merge two pending interrupts into one.
        std::thread::sleep(Duration::from_millis(5));
    }
    let status = runtime.wait_for_exit_within(AN_INTERRUPTED_RUNTIME_EXITS_WITHIN);

    assert_eq!(
        status.code(),
        Some(130),
        "a third interrupt exits 130, got {status}:\n{}",
        runtime.standard_error()
    );
    assert!(
        !machine_root.runtime_run_in_progress_record_path().exists(),
        "the owner's third interrupt is a stop, and left a crash for the next start to count"
    );
}

/// A recorded project crashing the runtime as it loads, twice in a row, is failed
/// at the next start while the other recorded project comes back running; a run of
/// the project brings the whole project back, both comps placed, once it no longer crashes.
#[test]
fn a_project_crashing_the_runtime_twice_is_failed_every_other_comes_back_and_a_run_retries_it() {
    let _one_at_a_time = ONE_PROJECT_ON_THE_GPU_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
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
    let main = a_project_record(
        "main",
        a_native_comp_graph(),
        &machine_root.project_directory(),
        &an_executable_standing_in_for_the_interpreter(),
        false,
    );
    for record in [&crasher, &main] {
        machine_root.project_records().write(record).unwrap();
    }

    for _ in 0..2 {
        expect_the_runtime_to_crash_on_segv(machine_root.tatolabd_command(&runtime_unit.tatolabd));
    }
    let mut runtime = SpawnedTatolabd::spawn(machine_root.tatolabd_command(&runtime_unit.tatolabd));
    runtime.wait_until_standard_error_carries(
        &the_project_started_log_line(&main.project_id),
        THE_RECORDED_PROJECT_STARTS_WITHIN,
    );
    let listed_after_two_crashes =
        the_listed_projects_once_the_reloads_ended(&runtime, &machine_root.local_api_socket_path());
    std::fs::remove_file(&crash_trigger).unwrap();
    let venv_bin = machine_root.project_directory().join(".venv/bin");
    create_directory_and_its_missing_parents_at_the_process_umask(&venv_bin).unwrap();
    std::fs::write(venv_bin.with_file_name("pyvenv.cfg"), "").unwrap();
    std::os::unix::fs::symlink(
        an_executable_standing_in_for_the_interpreter(),
        venv_bin.join("python"),
    )
    .unwrap();
    let started = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "reload_project",
        serde_json::json!({"project_directory": machine_root.project_directory()}),
    )
    .json();
    let start_once_ended = the_project_action_once_ended(
        &machine_root.local_api_socket_path(),
        started["action"]
            .as_str()
            .expect("`reload_project` answers its action"),
    );
    let listed_after_the_retry = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "list_open_projects",
        serde_json::json!({}),
    )
    .json();
    runtime.interrupt_and_expect_a_clean_exit();

    let listed_crasher = &listed_after_two_crashes["projects"][0];
    assert_eq!(
        listed_crasher["project_id"],
        crasher.project_id.as_str(),
        "{listed_after_two_crashes}"
    );
    assert_eq!(
        listed_crasher["state"], "failed",
        "{listed_after_two_crashes}"
    );
    assert!(
        listed_crasher["failed_because"]
            .as_str()
            .is_some_and(|failed_because| failed_because.contains("last 2 crashes in a row")),
        "{listed_after_two_crashes}"
    );
    let listed_main = &listed_after_two_crashes["projects"][1];
    assert_eq!(
        (
            &listed_main["project_id"],
            &listed_main["state"],
            &listed_main["node_count"]
        ),
        (
            &main.project_id.as_str().into(),
            &"running".into(),
            &1.into()
        ),
        "{listed_after_two_crashes}"
    );
    assert_eq!(
        (&start_once_ended["kind"], &start_once_ended["state"]),
        (&"load".into(), &"done".into()),
        "{start_once_ended}"
    );
    let retried_crasher = &listed_after_the_retry["projects"][0];
    assert_eq!(
        (
            &retried_crasher["state"],
            &retried_crasher["node_count"],
            &retried_crasher["failed_because"]
        ),
        (&"running".into(), &2.into(), &serde_json::Value::Null),
        "a run of the project runs it whole, each of its two comps placed: {listed_after_the_retry}"
    );
    let retried = machine_root
        .current_project_record_of(
            retried_crasher["project_id"]
                .as_str()
                .expect("the project is listed by its id"),
        )
        .expect("the run records the project");
    assert_eq!(retried.runtime_crashes_in_a_row_implicating_it, 0);
    assert!(!retried.is_failed());
}

/// A clean stop of the runtime between two crashes resets the project's count,
/// so it is not failed.
#[test]
fn a_clean_restart_between_two_crashes_resets_the_count() {
    let _one_at_a_time = ONE_PROJECT_ON_THE_GPU_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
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

    expect_the_runtime_to_crash_on_segv(machine_root.tatolabd_command(&runtime_unit.tatolabd));
    std::fs::remove_file(&crash_trigger).unwrap();
    let mut runtime = SpawnedTatolabd::spawn(machine_root.tatolabd_command(&runtime_unit.tatolabd));
    runtime.wait_until_standard_error_carries(
        &the_project_started_log_line(&crasher.project_id),
        THE_RECORDED_PROJECT_STARTS_WITHIN,
    );
    let count_after_one_crash = machine_root
        .current_project_record_of(&crasher.project_id)
        .expect("the crasher's record stays")
        .runtime_crashes_in_a_row_implicating_it;
    runtime.interrupt_and_expect_a_clean_exit();
    std::fs::write(&crash_trigger, "").unwrap();
    for _ in 0..2 {
        expect_the_runtime_to_crash_on_segv(machine_root.tatolabd_command(&runtime_unit.tatolabd));
    }

    assert_eq!(count_after_one_crash, 1);
    let after_the_clean_restart = machine_root
        .current_project_record_of(&crasher.project_id)
        .expect("the crasher's record stays");
    assert_eq!(
        after_the_clean_restart.runtime_crashes_in_a_row_implicating_it, 1,
        "the clean stop reset the count, so only the crash after it was counted"
    );
    assert!(!after_the_clean_restart.is_failed());
}
