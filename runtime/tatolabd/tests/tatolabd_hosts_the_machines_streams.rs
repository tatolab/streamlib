// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolabd` hosting the machine's streams, GPU-free: the local API at its
//! fixed socket, the state directory and the runtime's own log, the recorded
//! streams it re-loads at its start, and an interrupt's clean stop. A stream's
//! start creates the GPU context, so every stream here is refused at its start
//! — the Vulkan loader is left no driver — and the started stream is asserted
//! under `hardware-tests`. Built with
//! `--features machine-directories-under-a-test-root`.

#![cfg(feature = "machine-directories-under-a-test-root")]

mod common;

use common::{
    A_RUNTIME_STARTS_SERVING_WITHIN, SpawnedTatolabd, TatolabTestMachineRoot, TemporaryRuntimeUnit,
    a_native_only_stream_graph, a_stream_record, an_executable_standing_in_for_the_interpreter,
    call_a_tool_over_the_local_api, the_local_apis_answer_to, the_location_of_the_stream,
    the_mode_of, the_reloads_queued_at_the_start, the_stream_action_once_ended,
};

/// This machine's hostname: the kernel's UTS node name, which `gethostname`
/// returns on Linux.
#[cfg(target_os = "linux")]
fn this_hosts_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .expect("the test host reports a hostname")
        .trim_end_matches('\n')
        .to_string()
}

/// `graph` with no stream names the machine by its hostname, cast, over every
/// loaded stream — none here.
#[cfg(target_os = "linux")]
#[test]
fn graph_answers_the_machine_by_its_hostname_cast_and_no_streams() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let the_hostname_cast =
        streamlib::sdk::runtime::MachineName::from_a_hostname(&this_hosts_name())
            .expect("the test host's hostname names something")
            .name()
            .to_string();

    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command(&runtime_unit.tatolabd),
    );
    let graph = the_local_apis_answer_to(
        &machine_root.local_api_socket_path(),
        "graph",
        &serde_json::json!({}),
    );
    runtime.interrupt_and_expect_a_clean_exit();

    assert_eq!(
        graph,
        serde_json::json!({ "machine": the_hostname_cast, "streams": [] })
    );
}

#[test]
fn an_interrupt_stops_a_runtime_holding_no_stream_cleanly_and_removes_its_socket() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command(&runtime_unit.tatolabd),
    );
    assert!(machine_root.local_api_socket_path().exists());

    runtime.interrupt_and_expect_a_clean_exit();

    assert!(
        !machine_root.local_api_socket_path().exists(),
        "{} was left behind:\n{}",
        machine_root.local_api_socket_path().display(),
        runtime.standard_error()
    );
}

/// The state directory and its streams directory are the owner's alone,
/// and the records that belong to no stream land in the runtime's own log
/// beneath it.
#[test]
fn the_runtime_keeps_its_state_owner_only_and_writes_its_own_log_beneath_it() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command(&runtime_unit.tatolabd),
    );
    runtime.interrupt_and_expect_a_clean_exit();

    assert_eq!(the_mode_of(&machine_root.state_directory()), 0o700);
    assert_eq!(the_mode_of(&machine_root.streams_directory()), 0o700);
    let runtime_log_files: Vec<_> = std::fs::read_dir(machine_root.runtime_log_directory())
        .expect("the runtime's own log directory exists")
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|file_name| file_name.to_str())
                .is_some_and(|file_name| {
                    file_name.starts_with("tatolabd-") && file_name.ends_with(".jsonl")
                })
        })
        .collect();
    assert_eq!(runtime_log_files.len(), 1, "{runtime_log_files:?}");
    let runtime_log = std::fs::read_to_string(&runtime_log_files[0]).unwrap();
    assert!(
        runtime_log.contains("the runtime is serving:"),
        "{runtime_log}"
    );
}

/// At its start the runtime re-loads every recorded stream neither closed nor
/// failed, reporting each by its id: a closed one is left unloaded, one whose
/// venv a runtime unit with no uv cannot make again is recorded failed for it,
/// one the engine could not
/// start — no GPU — is held loaded, failed, for the runtime to start again by
/// itself, and a record an earlier
/// runtime wrote is listed failed, keyed by its file name, the runtime still up.
#[test]
fn every_recorded_stream_not_closed_is_re_loaded_at_the_start_and_one_that_cannot_is_named() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let stream_records = machine_root.stream_records();
    let [front, parked, orphan] = [
        a_stream_record(
            "front",
            a_native_only_stream_graph("front"),
            &machine_root.project_directory(),
            &an_executable_standing_in_for_the_interpreter(),
            false,
        ),
        a_stream_record(
            "parked",
            a_native_only_stream_graph("parked"),
            &machine_root.project_directory(),
            &an_executable_standing_in_for_the_interpreter(),
            true,
        ),
        a_stream_record(
            "orphan",
            a_native_only_stream_graph("orphan"),
            &machine_root.project_directory(),
            &machine_root.project_directory().join(".venv/bin/python"),
            false,
        ),
    ];
    let mut parked = parked;
    parked.closed = true;
    for record in [&front, &parked, &orphan] {
        stream_records.write(record).unwrap();
        assert!(
            machine_root
                .streams_directory()
                .join(format!("{}.json", record.stream_id))
                .is_file(),
            "the record of `{}` is `streams/<stream id>.json`",
            record.stream_id
        );
    }
    std::fs::write(
        machine_root.streams_directory().join("main.json"),
        serde_json::json!({
            "schema_version": 2,
            "stream_name": "main",
            "project_directory": machine_root.project_directory(),
            "interpreter": an_executable_standing_in_for_the_interpreter(),
            "stream_function": null,
            "graph": a_native_only_stream_graph("main"),
            "stopped": false,
            "failed_because": null,
            "runtime_crashes_in_a_row_implicating_it": 0,
            "exposure_rulings": [],
        })
        .to_string(),
    )
    .unwrap();

    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd),
    );
    let reloads_queued = the_reloads_queued_at_the_start(&runtime.standard_error());
    assert_eq!(reloads_queued.len(), 1, "one re-load for the one project");
    let reload_once_ended =
        the_stream_action_once_ended(&machine_root.local_api_socket_path(), &reloads_queued[0]);
    assert_eq!(
        (&reload_once_ended["kind"], &reload_once_ended["state"]),
        (&"reload_at_start".into(), &"done".into()),
        "{reload_once_ended}"
    );
    for each_streams_last_reload_line in [
        format!(
            "the stream `{}` is failed: its start at the runtime's start was refused, holding it loaded and starting it again by itself",
            front.stream_id
        ),
        format!(
            "the stream `{}` re-loaded held stopped from its document, and is failed",
            orphan.stream_id
        ),
    ] {
        runtime.wait_until_standard_error_carries(
            &each_streams_last_reload_line,
            A_RUNTIME_STARTS_SERVING_WITHIN,
        );
    }

    let standard_error = runtime.standard_error();
    assert!(
        standard_error.contains(&format!(
            "[start] Starting the stream `{}`",
            front.stream_id
        )),
        "the recorded stream `{}` was loaded and its start begun:\n{standard_error}",
        front.stream_id
    );
    assert!(
        standard_error.contains(&format!(
            "the stream `{}` is failed: its start at the runtime's start was refused, holding it loaded and starting it again by itself",
            front.stream_id
        )),
        "{standard_error}"
    );
    assert!(
        standard_error.contains(&format!(
            "the stream `{}` is closed with its project, so it is not re-loaded",
            parked.stream_id
        )),
        "{standard_error}"
    );
    assert!(
        !standard_error.contains(&format!("Starting the stream `{}`", parked.stream_id)),
        "{standard_error}"
    );
    assert!(
        standard_error.contains(&format!(
            "the stream `{}` re-loaded held stopped from its document, and is failed",
            orphan.stream_id
        )),
        "{standard_error}"
    );
    assert!(
        standard_error.contains(&format!(
            "{} does not start",
            machine_root
                .project_directory()
                .join(".venv/bin/python")
                .display()
        )) && standard_error.contains("the runtime unit carries no uv"),
        "{standard_error}"
    );
    assert!(
        standard_error.contains("the stream `main` is failed, so it is not re-loaded"),
        "{standard_error}"
    );
    assert!(
        standard_error.contains("1 project re-loads queued"),
        "{standard_error}"
    );

    let graph = the_local_apis_answer_to(
        &machine_root.local_api_socket_path(),
        "graph",
        &serde_json::json!({}),
    );
    let mut streams_in_the_graph: Vec<&str> = graph["streams"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each_stream| each_stream["stream"].as_str().unwrap())
        .collect();
    streams_in_the_graph.sort_unstable();
    let mut streams_held = vec![front.stream_id.as_str(), orphan.stream_id.as_str()];
    streams_held.sort_unstable();
    assert_eq!(streams_in_the_graph, streams_held, "{graph}");
    let listed = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "list_streams",
        serde_json::json!({}),
    )
    .json();
    let listed_streams = listed["streams"].as_array().unwrap().clone();
    let listing_of = |stream_id: &str| {
        listed_streams
            .iter()
            .find(|listing| listing["stream"] == stream_id)
            .unwrap_or_else(|| panic!("`{stream_id}` is listed: {listed}"))
            .clone()
    };
    let location_of = |stream_name: &str| {
        serde_json::json!(the_location_of_the_stream(
            &machine_root.project_directory(),
            stream_name
        ))
    };
    assert_eq!(listed_streams.len(), 4, "{listed}");
    let front_listing = listing_of(&front.stream_id);
    assert_eq!(
        (
            &front_listing["state"],
            &front_listing["condition"]["load"],
            &front_listing["condition"]["playback"],
            &front_listing["node_count"],
        ),
        (
            &"failed".into(),
            &"loaded".into(),
            &"stopped".into(),
            &1.into()
        ),
        "a start the missing GPU refused holds the stream loaded, failed: {listed}"
    );
    assert_eq!(
        front_listing["condition"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|diagnostic| (&diagnostic["kind"], &diagnostic["recovery"]))
            .collect::<Vec<_>>(),
        [(&"gpu_context_not_made".into(), &"wait_for_the_start".into())],
        "{listed}"
    );
    assert_eq!(
        listing_of(&parked.stream_id),
        serde_json::json!({"stream": parked.stream_id, "display_name": "parked", "location": location_of("parked"), "state": "closed", "condition": {"load": "not_loaded", "playback": "stopped", "health": "healthy", "diagnostics": []}, "node_count": null, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null, "action": null, "step": null, "time_held": false})
    );
    let orphan_listing = listing_of(&orphan.stream_id);
    assert_eq!(orphan_listing["state"], "failed", "{listed}");
    assert!(
        orphan_listing["failed_because"]
            .as_str()
            .unwrap_or_default()
            .contains(&format!(
                "{} does not start",
                machine_root
                    .project_directory()
                    .join(".venv/bin/python")
                    .display()
            )),
        "{listed}"
    );
    let earlier_runtimes_listing = listing_of("main");
    assert_eq!(earlier_runtimes_listing["state"], "failed", "{listed}");
    assert_eq!(
        earlier_runtimes_listing["location"],
        serde_json::Value::Null
    );
    assert!(
        earlier_runtimes_listing["failed_because"]
            .as_str()
            .unwrap_or_default()
            .contains("an earlier runtime recorded it"),
        "{listed}"
    );
    for record in [&front, &parked, &orphan] {
        assert!(
            machine_root
                .current_stream_record_of(&record.stream_id)
                .is_some(),
            "the record of `{}` stayed",
            record.stream_id
        );
    }
    runtime.interrupt_and_expect_a_clean_exit();
}

/// Started with `--closes-every-project-at-its-start`, as an app runs it, the runtime
/// re-loads nothing: a stream an earlier run left playing and one it left stopped are
/// recorded closed and listed closed, unloaded, and a later start leaves them closed.
#[test]
fn a_runtime_started_closing_every_project_loads_none_an_earlier_run_left_open() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let stream_records = machine_root.stream_records();
    let playing = a_stream_record(
        "playing",
        a_native_only_stream_graph("playing"),
        &machine_root.project_directory(),
        &an_executable_standing_in_for_the_interpreter(),
        false,
    );
    let stopped = a_stream_record(
        "stopped",
        a_native_only_stream_graph("stopped"),
        &machine_root.project_directory(),
        &an_executable_standing_in_for_the_interpreter(),
        true,
    );
    for record in [&playing, &stopped] {
        stream_records.write(record).unwrap();
    }

    let mut tatolabd_command =
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd);
    tatolabd_command.arg("--closes-every-project-at-its-start");
    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(tatolabd_command);

    let standard_error = runtime.standard_error();
    assert!(
        the_reloads_queued_at_the_start(&standard_error).is_empty(),
        "{standard_error}"
    );
    assert!(
        standard_error.contains("2 streams an earlier run left open are recorded closed"),
        "{standard_error}"
    );
    assert!(
        !standard_error.contains("Starting the stream"),
        "{standard_error}"
    );
    let listed = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "list_streams",
        serde_json::json!({}),
    )
    .json();
    let listed_streams = listed["streams"].as_array().unwrap();
    assert_eq!(listed_streams.len(), 2, "{listed}");
    for listing in listed_streams {
        assert_eq!(listing["state"], "closed", "{listed}");
        assert_eq!(listing["condition"]["load"], "not_loaded", "{listed}");
    }
    for record in [&playing, &stopped] {
        assert!(
            machine_root
                .current_stream_record_of(&record.stream_id)
                .is_some_and(|record| record.closed),
            "the record of `{}` is closed",
            record.stream_id
        );
    }
    runtime.interrupt_and_expect_a_clean_exit();

    let mut second_runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd),
    );
    let standard_error = second_runtime.standard_error();
    assert!(
        standard_error.contains(&format!(
            "the stream `{}` is closed with its project, so it is not re-loaded",
            playing.stream_id
        )),
        "{standard_error}"
    );
    second_runtime.interrupt_and_expect_a_clean_exit();
}

/// A project's run log is written under its `.tatolab/logs/`, `logs` reads it
/// back, and nothing the runtime keeps for the project lands in a `.streamlib/`.
#[test]
fn a_projects_run_log_is_kept_under_its_tatolab_folder_and_no_streamlib_folder_is_made() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let front = a_stream_record(
        "front",
        a_native_only_stream_graph("front"),
        &machine_root.project_directory(),
        &an_executable_standing_in_for_the_interpreter(),
        false,
    );
    machine_root.stream_records().write(&front).unwrap();

    let mut runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command_with_no_vulkan_driver(&runtime_unit.tatolabd),
    );
    let reloads_queued = the_reloads_queued_at_the_start(&runtime.standard_error());
    assert_eq!(reloads_queued.len(), 1, "{}", runtime.standard_error());
    the_stream_action_once_ended(&machine_root.local_api_socket_path(), &reloads_queued[0]);
    let logged = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "logs",
        serde_json::json!({"project_directory": machine_root.project_directory()}),
    )
    .json();
    runtime.interrupt_and_expect_a_clean_exit();

    let project_log = machine_root
        .project_directory()
        .join(".tatolab")
        .join("logs")
        .join("project.jsonl");
    assert!(
        project_log.is_file(),
        "{} was not written",
        project_log.display()
    );
    let logged_records = logged["records"]
        .as_array()
        .expect("`logs` answers records");
    assert!(
        logged_records
            .iter()
            .any(|record| record["stream"] == front.stream_id.as_str()),
        "{logged}"
    );
    assert!(
        !machine_root.project_directory().join(".streamlib").exists(),
        "the runtime made {}",
        machine_root
            .project_directory()
            .join(".streamlib")
            .display()
    );
}

/// The one re-load `runtime` queued at its start, once it holds the parked stream stopped.
fn the_reload_queued_at_the_start_once_ended(
    runtime: &SpawnedTatolabd,
    machine_root: &TatolabTestMachineRoot,
) {
    let reloads_queued = the_reloads_queued_at_the_start(&runtime.standard_error());
    assert_eq!(reloads_queued.len(), 1, "{}", runtime.standard_error());
    let reload_once_ended =
        the_stream_action_once_ended(&machine_root.local_api_socket_path(), &reloads_queued[0]);
    assert_eq!(reload_once_ended["state"], "done", "{reload_once_ended}");
}

/// A recorded stream's record round-trips through the runtime: it stays
/// owner-only through a runtime, is read again by the next runtime on the
/// machine, and `remove_project` forgets it.
#[test]
fn a_streams_record_round_trips_through_a_restart_until_it_is_removed() {
    let runtime_unit = TemporaryRuntimeUnit::with_its_lend();
    let machine_root = TatolabTestMachineRoot::new();
    let stream_records = machine_root.stream_records();
    let parked = a_stream_record(
        "parked",
        a_native_only_stream_graph("parked"),
        &machine_root.project_directory(),
        &an_executable_standing_in_for_the_interpreter(),
        true,
    );
    stream_records.write(&parked).unwrap();
    let parked_stream_id = parked.stream_id;
    let record_path = stream_records.record_path_of(&parked_stream_id).unwrap();
    assert_eq!(
        record_path,
        machine_root
            .streams_directory()
            .join(format!("{parked_stream_id}.json"))
    );

    let mut first_runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command(&runtime_unit.tatolabd),
    );
    the_reload_queued_at_the_start_once_ended(&first_runtime, &machine_root);
    first_runtime.interrupt_and_expect_a_clean_exit();

    assert_eq!(the_mode_of(&record_path), 0o600);
    let recorded = machine_root
        .current_stream_record_of(&parked_stream_id)
        .expect("the record stays");
    assert!(recorded.stopped);

    let mut second_runtime = SpawnedTatolabd::spawn_and_wait_until_serving(
        machine_root.tatolabd_command(&runtime_unit.tatolabd),
    );
    the_reload_queued_at_the_start_once_ended(&second_runtime, &machine_root);
    let listed = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "list_streams",
        serde_json::json!({}),
    )
    .json();
    let removed = call_a_tool_over_the_local_api(
        &machine_root.local_api_socket_path(),
        "remove_project",
        serde_json::json!({"project_directory": machine_root.project_directory()}),
    )
    .json();
    let removal_once_ended = the_stream_action_once_ended(
        &machine_root.local_api_socket_path(),
        removed["action"]
            .as_str()
            .expect("`remove_project` answers its action"),
    );
    second_runtime.interrupt_and_expect_a_clean_exit();

    assert_eq!(
        listed["streams"][0]["stream"],
        parked_stream_id.as_str(),
        "{listed}"
    );
    assert_eq!(listed["streams"][0]["state"], "stopped", "{listed}");
    assert_eq!(
        (&removal_once_ended["kind"], &removal_once_ended["state"]),
        (&"remove".into(), &"done".into()),
        "{removal_once_ended}"
    );
    assert!(
        !record_path.exists(),
        "{} was left behind",
        record_path.display()
    );
}

#[test]
fn a_child_started_through_the_close_on_exec_step_inherits_no_descriptor_left_inheritable() {
    use std::os::fd::AsRawFd;

    let listener_left_inheritable =
        std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback listener binds");
    let listener_descriptor = listener_left_inheritable.as_raw_fd();
    // SAFETY: the descriptor is this test's own open listener.
    let cleared = unsafe { libc::fcntl(listener_descriptor, libc::F_SETFD, 0) };
    assert_eq!(cleared, 0, "the listener's close-on-exec flag is cleared");

    let a_shell_asking_whether_it_holds_the_listener = || {
        let mut shell = std::process::Command::new("/bin/sh");
        shell
            .arg("-c")
            .arg(format!("test -e /dev/fd/{listener_descriptor}"));
        shell
    };

    let inherited = a_shell_asking_whether_it_holds_the_listener()
        .status()
        .expect("the shell runs");
    assert!(
        inherited.success(),
        "a plain spawn hands the child the listener"
    );

    let mut shell_behind_the_step = a_shell_asking_whether_it_holds_the_listener();
    common::close_on_exec_every_descriptor_above_the_standard_streams_in_the_forked_child(
        &mut shell_behind_the_step,
    );
    let inherited_behind_the_step = shell_behind_the_step.status().expect("the shell runs");
    assert!(
        !inherited_behind_the_step.success(),
        "the step keeps the listener out of the child"
    );
}
