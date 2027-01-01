// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab open`, `reload`, `close`, `rm`, `projects` and
//! `clock` run as a user runs them, against a stub local API at an isolated machine's fixed
//! socket: the tool each calls, the arguments it sends, the one line or table it prints, and how
//! a refusal reads. A verb naming one
//! project resolves its argument through `list_open_projects` — by id, by a display name one project
//! holds, or by the working directory — and the tool sees the id alone.

#![cfg(any(target_os = "linux", feature = "machine-directories-under-a-test-root"))]

mod common;

use std::collections::HashMap;
use std::path::Path;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use serde_json::json;

use common::isolated_machine_directories::IsolatedMachineDirectories;
use common::stub_local_api_server::{
    RecordedToolCall, StubLocalApiScript, StubLocalApiServer, StubToolAnswer,
    StubToolCallTransport, open_or_reload_project_tool_result_text,
};
use common::tatolab_binary_run::{standard_error_text, standard_output_text};

/// One project as `list_open_projects` lists it, loaded from `project_directory`.
fn listed_project(
    project_id: &str,
    display_name: &str,
    project_directory: &Path,
) -> serde_json::Value {
    json!({
        "project_id": project_id, "display_name": display_name, "state": "running",
        "location": {"project_directory": project_directory, "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
        "node_count": 3, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null,
            "condition": {"load": "loaded", "health": "healthy", "diagnostics": []},
    })
}

/// A machine whose runtime lists `listed_projects` and answers `tool_name` with `tool_answer`.
fn a_runtime_listing_and_answering(
    listed_projects: Vec<serde_json::Value>,
    tool_name: &str,
    tool_answer: StubToolAnswer,
) -> (IsolatedMachineDirectories, StubLocalApiServer) {
    let isolated_machine_directories = IsolatedMachineDirectories::new();
    let stub_local_api_server =
        isolated_machine_directories.serve_stub_local_api(StubLocalApiScript {
            tool_answers_by_name: HashMap::from([
                (
                    "list_open_projects".to_owned(),
                    vec![StubToolAnswer::tool_result(
                        &json!({ "projects": listed_projects }).to_string(),
                    )],
                ),
                (tool_name.to_owned(), vec![tool_answer]),
            ]),
            ..StubLocalApiScript::default()
        });
    (isolated_machine_directories, stub_local_api_server)
}

/// A machine whose runtime holds the one project `cam` and answers `tool_name` with `tool_answer`.
fn a_runtime_answering(
    tool_name: &str,
    tool_answer: StubToolAnswer,
) -> (IsolatedMachineDirectories, StubLocalApiServer) {
    a_runtime_listing_and_answering(
        vec![listed_project("cam", "Camera", Path::new("/srv/cam"))],
        tool_name,
        tool_answer,
    )
}

/// Run `tatolab_arguments` in `working_directory` to its exit.
fn run_tatolab_in(
    isolated_machine_directories: &IsolatedMachineDirectories,
    working_directory: &Path,
    tatolab_arguments: &[&str],
) -> std::process::Output {
    isolated_machine_directories
        .tatolab_command(tatolab_arguments)
        .current_dir(working_directory)
        .output()
        .unwrap()
}

/// Run `tatolab_arguments` to a successful exit, answering what it printed.
fn printed_by_a_successful(
    isolated_machine_directories: &IsolatedMachineDirectories,
    tatolab_arguments: &[&str],
) -> String {
    let finished = isolated_machine_directories.run_tatolab(tatolab_arguments);
    assert_eq!(
        finished.status.code(),
        Some(0),
        "{tatolab_arguments:?}: {}",
        standard_error_text(&finished)
    );
    assert_eq!(standard_error_text(&finished), "", "{tatolab_arguments:?}");
    standard_output_text(&finished)
}

#[test]
fn a_reload_from_scratch_asks_the_runtime_for_one_and_for_the_unrecorded_imports_removed() {
    let project_directory = tempfile::tempdir().unwrap();
    let canonical_project_directory = resolve_every_link_in(project_directory.path()).unwrap();
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "reload_project",
        StubToolAnswer::tool_result(&open_or_reload_project_tool_result_text(
            "Rabc-1",
            &canonical_project_directory,
        )),
    );

    printed_by_a_successful(
        &isolated_machine_directories,
        &[
            "reload",
            "--from-scratch",
            "--remove-unrecorded-imports",
            "--dir",
            project_directory.path().to_str().unwrap(),
        ],
    );

    assert_eq!(
        stub_local_api_server.recorded_tool_calls(),
        [RecordedToolCall {
            tool_name: "reload_project".to_owned(),
            tool_arguments: json!({
                "project_directory": canonical_project_directory,
                "from_scratch": true,
                "remove_unrecorded_import_folders": true,
            }),
            tool_call_transport: StubToolCallTransport::StreamableHttpPost,
        }]
    );
}

#[test]
fn a_reload_asked_to_remove_the_unrecorded_imports_without_from_scratch_is_refused_unsent() {
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "reload_project",
        StubToolAnswer::tool_result(&open_or_reload_project_tool_result_text(
            "Rabc-1",
            Path::new("/srv/cam"),
        )),
    );

    let finished = isolated_machine_directories.run_tatolab(&[
        "reload",
        "--remove-unrecorded-imports",
        "--dir",
        "/srv/cam",
    ]);

    assert_eq!(finished.status.code(), Some(2));
    assert!(
        standard_error_text(&finished).contains("--from-scratch"),
        "{}",
        standard_error_text(&finished)
    );
    assert_eq!(stub_local_api_server.recorded_tool_calls(), []);
}

#[test]
fn open_reload_and_close_queue_their_action_print_it_and_how_to_follow_it_and_return() {
    for (verb, start_or_reload_tool_name, project_action_kind) in [
        ("open", "open_project", "open"),
        ("reload", "reload_project", "load"),
        ("close", "close_project", "close"),
    ] {
        let project_directory = tempfile::tempdir().unwrap();
        let canonical_project_directory = resolve_every_link_in(project_directory.path()).unwrap();
        let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
            start_or_reload_tool_name,
            StubToolAnswer::tool_result(&open_or_reload_project_tool_result_text(
                "Rabc-1",
                &canonical_project_directory,
            )),
        );

        let printed = printed_by_a_successful(
            &isolated_machine_directories,
            &[verb, "--dir", project_directory.path().to_str().unwrap()],
        );

        assert_eq!(
            printed,
            format!(
                "Rabc-1 queued: {project_action_kind} of {0}\n  follow it: tatolab logs -f --dir \
                 {0}\n",
                canonical_project_directory.display()
            )
        );
        assert_eq!(
            stub_local_api_server.recorded_tool_calls(),
            [RecordedToolCall {
                tool_name: start_or_reload_tool_name.to_owned(),
                tool_arguments: json!({"project_directory": canonical_project_directory}),
                tool_call_transport: StubToolCallTransport::StreamableHttpPost,
            }]
        );
        assert_eq!(
            stub_local_api_server.recorded_mcp_stdio_request_heads(),
            [],
            "a load is one call over POST /mcp, never a connection of its own"
        );
    }
}

#[test]
fn open_takes_the_project_alone_never_a_function_a_file_a_name_or_a_detach_flag() {
    let project_directory = tempfile::tempdir().unwrap();
    let (isolated_machine_directories, stub_local_api_server) =
        a_runtime_answering("open_project", StubToolAnswer::tool_failure("unreached"));

    for refused_arguments in [
        &["project.py:main"][..],
        &["-f", "other.py"],
        &["--file", "other.py"],
        &["--name", "cam"],
        &["-d"],
        &["--detach"],
    ] {
        let mut tatolab_arguments = vec!["open"];
        tatolab_arguments.extend_from_slice(refused_arguments);
        tatolab_arguments.extend(["--dir", project_directory.path().to_str().unwrap()]);
        let refused = isolated_machine_directories.run_tatolab(&tatolab_arguments);

        assert_eq!(refused.status.code(), Some(2), "{refused_arguments:?}");
        assert!(
            standard_error_text(&refused).contains("unexpected argument"),
            "{refused_arguments:?}: {}",
            standard_error_text(&refused)
        );
    }
    assert_eq!(stub_local_api_server.recorded_tool_calls(), []);
}

#[test]
fn a_refused_load_prints_the_runtimes_refusal_and_exits_one() {
    let project_directory = tempfile::tempdir().unwrap();
    let (isolated_machine_directories, _stub_local_api_server) = a_runtime_answering(
        "open_project",
        StubToolAnswer::tool_failure("`project_directory` must be absolute"),
    );

    let refused = isolated_machine_directories.run_tatolab(&[
        "open",
        "--dir",
        project_directory.path().to_str().unwrap(),
    ]);

    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        standard_error_text(&refused),
        "error: open_project failed: `project_directory` must be absolute\n"
    );
    assert_eq!(standard_output_text(&refused), "");
}

#[test]
fn open_of_a_dir_that_is_not_a_directory_is_refused_before_any_call() {
    let (isolated_machine_directories, stub_local_api_server) =
        a_runtime_answering("open_project", StubToolAnswer::tool_failure("unreached"));

    let refused =
        isolated_machine_directories.run_tatolab(&["open", "--dir", "/nonexistent-project"]);

    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        standard_error_text(&refused),
        "error: --dir /nonexistent-project is not a directory\n"
    );
    assert_eq!(stub_local_api_server.recorded_tool_calls(), []);
}

#[test]
fn cancel_prints_a_queued_actions_cancel_and_a_running_ones_canceling() {
    for (cancel_answer, printed_line) in [
        (r#"{"action":"R-3","state":"canceled"}"#, "R-3 canceled\n"),
        (
            r#"{"action":"R-3","state":"in_progress"}"#,
            "R-3 canceling: it stops at the step it is on, then ends canceled\n",
        ),
    ] {
        let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
            "cancel_project_action",
            StubToolAnswer::tool_result(cancel_answer),
        );

        let printed = printed_by_a_successful(&isolated_machine_directories, &["cancel", "R-3"]);

        assert_eq!(printed, printed_line);
        assert_eq!(
            stub_local_api_server.recorded_arguments_of("cancel_project_action"),
            [json!({"action": "R-3"})]
        );
    }
}

#[test]
fn a_refused_cancel_prints_the_runtimes_refusal_and_exits_one() {
    let (isolated_machine_directories, _stub_local_api_server) = a_runtime_answering(
        "cancel_project_action",
        StubToolAnswer::tool_failure(
            "the project action `R-1` is a running stop, which has begun unloading its projects \
             and cannot be cut short; it ends done",
        ),
    );

    let refused = isolated_machine_directories.run_tatolab(&["cancel", "R-1"]);

    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        standard_error_text(&refused),
        "error: cancel_project_action failed: the project action `R-1` is a running stop, which \
         has begun unloading its projects and cannot be cut short; it ends done\n"
    );
}

#[test]
fn rm_queues_the_removal_of_the_working_directorys_project_or_the_one_dir_names() {
    let project_directory = tempfile::tempdir().unwrap();
    let canonical_project_directory = resolve_every_link_in(project_directory.path()).unwrap();
    let removal_answer =
        json!({"action": "R-3", "project_directory": canonical_project_directory}).to_string();
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "remove_project",
        StubToolAnswer::tool_result(&removal_answer),
    );

    let in_the_project = run_tatolab_in(
        &isolated_machine_directories,
        project_directory.path(),
        &["rm"],
    );
    let naming_it = isolated_machine_directories.run_tatolab(&[
        "rm",
        "--dir",
        project_directory.path().to_str().unwrap(),
    ]);

    for finished in [&in_the_project, &naming_it] {
        assert_eq!(
            finished.status.code(),
            Some(0),
            "{}",
            standard_error_text(finished)
        );
        assert_eq!(
            standard_output_text(finished),
            format!(
                "R-3 queued: remove of {}\n",
                canonical_project_directory.display()
            )
        );
    }
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("remove_project"),
        [
            json!({"project_directory": canonical_project_directory}),
            json!({"project_directory": canonical_project_directory}),
        ]
    );
}

#[test]
fn rm_of_a_deleted_project_names_it_as_given() {
    let deleted_project_directory = tempfile::tempdir().unwrap().path().join("gone");
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "remove_project",
        StubToolAnswer::tool_result(
            &json!({"action": "R-4", "project_directory": deleted_project_directory}).to_string(),
        ),
    );

    let printed = printed_by_a_successful(
        &isolated_machine_directories,
        &["rm", "--dir", deleted_project_directory.to_str().unwrap()],
    );

    assert_eq!(
        printed,
        format!(
            "R-4 queued: remove of {}\n",
            deleted_project_directory.display()
        )
    );
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("remove_project"),
        [json!({"project_directory": deleted_project_directory})]
    );
}

#[test]
fn projects_prints_the_table_of_what_the_runtime_holds() {
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "list_open_projects",
        StubToolAnswer::tool_result(
            &json!({"projects": [
                {"project_id": "cam-main-0a1b2c", "display_name": "main", "state": "running",
                 "location": {"project_directory": "/srv/cam", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": 3, "capture_devices_whose_access_was_never_asked_for": [],
                 "condition": {"load": "loaded", "health": "healthy", "diagnostics": []}},
                {"project_id": "mic-listen-9f8e7d", "display_name": "Desk mic", "state": "closed",
                 "location": {"project_directory": "/srv/mic", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": null, "capture_devices_whose_access_was_never_asked_for": [],
                 "condition": {"load": "not_loaded", "health": "healthy", "diagnostics": []}},
            ]})
            .to_string(),
        ),
    );

    let printed = printed_by_a_successful(&isolated_machine_directories, &["projects"]);

    assert_eq!(
        printed,
        "ID                 NAME      STATE    NODES  PROJECT\n\
         cam-main-0a1b2c    main      running  3      /srv/cam\n\
         mic-listen-9f8e7d  Desk mic  closed   -      /srv/mic\n"
    );
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("list_open_projects"),
        [json!({})]
    );
}

#[test]
fn projects_says_so_when_the_runtime_holds_none() {
    let (isolated_machine_directories, _stub_local_api_server) = a_runtime_answering(
        "list_open_projects",
        StubToolAnswer::tool_result(r#"{"projects":[]}"#),
    );

    assert_eq!(
        printed_by_a_successful(&isolated_machine_directories, &["projects"]),
        "No projects in this runtime.\n"
    );
}

#[test]
fn clock_sends_the_scale_and_says_the_project_runs_at_it() {
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "set_project_clock_scale",
        StubToolAnswer::tool_result(&json!({ "project_id": "cam", "scale": 0.25 }).to_string()),
    );

    let printed = printed_by_a_successful(
        &isolated_machine_directories,
        &["clock", "cam", "--scale", "0.25"],
    );

    assert_eq!(printed, "cam runs its clock at 0.25× from now on.\n");
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("set_project_clock_scale"),
        [json!({"project_id": "cam", "scale": 0.25})]
    );
}

#[test]
fn a_scale_that_is_not_finite_is_refused_before_any_call() {
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "set_project_clock_scale",
        StubToolAnswer::tool_result(&json!({ "project_id": "cam", "scale": 0.25 }).to_string()),
    );

    for not_finite_scale in ["inf", "NaN"] {
        let refused = isolated_machine_directories.run_tatolab(&[
            "clock",
            "cam",
            "--scale",
            not_finite_scale,
        ]);

        assert_eq!(refused.status.code(), Some(2));
        assert!(standard_error_text(&refused).contains("is not a finite number"));
    }
    assert!(
        stub_local_api_server
            .recorded_arguments_of("set_project_clock_scale")
            .is_empty()
    );
}

#[test]
fn a_scale_the_runtime_refused_exits_one_in_its_own_words() {
    let refusal = "the project `cam` runs on a real clock; only a scaled clock's scale changes";
    let (isolated_machine_directories, _stub_local_api_server) = a_runtime_answering(
        "set_project_clock_scale",
        StubToolAnswer::tool_failure(refusal),
    );

    let refused = isolated_machine_directories.run_tatolab(&["clock", "cam", "--scale", "0.5"]);

    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        standard_error_text(&refused),
        format!("error: set_project_clock_scale failed: {refusal}\n")
    );
    assert_eq!(standard_output_text(&refused), "");
}

#[test]
fn a_project_the_runtime_does_not_hold_is_refused_listing_the_projects_before_any_action() {
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_answering(
        "set_project_clock_scale",
        StubToolAnswer::tool_result(&json!({ "project_id": "cam", "scale": 0.5 }).to_string()),
    );

    let refused = isolated_machine_directories.run_tatolab(&["clock", "nope", "--scale", "0.5"]);

    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        standard_error_text(&refused),
        "error: no project in this runtime has the id or the display name \"nope\":\n  cam  \
         \"Camera\"\n"
    );
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("set_project_clock_scale"),
        Vec::<serde_json::Value>::new()
    );
}

#[test]
fn an_empty_project_argument_is_refused_and_never_falls_back_to_the_working_directory() {
    let project_directory = tempfile::tempdir().unwrap();
    let canonical_project_directory = resolve_every_link_in(project_directory.path()).unwrap();
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_listing_and_answering(
        vec![listed_project(
            "hello-main-3f2a9c",
            "main",
            &canonical_project_directory,
        )],
        "set_project_clock_scale",
        StubToolAnswer::tool_result(
            &json!({ "project_id": "hello-main-3f2a9c", "scale": 0.5 }).to_string(),
        ),
    );

    let refused = run_tatolab_in(
        &isolated_machine_directories,
        project_directory.path(),
        &["clock", "", "--scale", "0.5"],
    );

    assert_eq!(refused.status.code(), Some(1));
    assert!(
        standard_error_text(&refused).contains("an empty project argument names no project"),
        "{}",
        standard_error_text(&refused)
    );
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("set_project_clock_scale"),
        Vec::<serde_json::Value>::new()
    );
}

#[test]
fn a_display_name_one_project_holds_reaches_the_tool_as_that_projects_id() {
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_listing_and_answering(
        vec![
            listed_project("hello-main-3f2a9c", "Hello camera", Path::new("/srv/hello")),
            listed_project("desk-main-0a1b2c", "Desk", Path::new("/srv/desk")),
        ],
        "set_project_clock_scale",
        StubToolAnswer::tool_result(
            &json!({ "project_id": "hello-main-3f2a9c", "scale": 0.5 }).to_string(),
        ),
    );

    printed_by_a_successful(
        &isolated_machine_directories,
        &["clock", "Hello camera", "--scale", "0.5"],
    );

    assert_eq!(
        stub_local_api_server.recorded_arguments_of("set_project_clock_scale"),
        [json!({"project_id": "hello-main-3f2a9c", "scale": 0.5})]
    );
}

/// In a project directory one project was loaded from, a verb naming a project acts on it
/// without naming it.
#[test]
fn a_project_verb_acts_on_the_project_loaded_from_the_working_directory_when_none_is_named() {
    let project_directory = tempfile::tempdir().unwrap();
    let canonical_project_directory = resolve_every_link_in(project_directory.path()).unwrap();
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_listing_and_answering(
        vec![
            listed_project("hello-main-3f2a9c", "main", &canonical_project_directory),
            listed_project("desk-main-0a1b2c", "main", Path::new("/srv/desk")),
        ],
        "set_project_clock_scale",
        StubToolAnswer::tool_result(
            &json!({"project_id": "hello-main-3f2a9c", "scale": 0.5}).to_string(),
        ),
    );

    let finished = run_tatolab_in(
        &isolated_machine_directories,
        project_directory.path(),
        &["clock", "--scale", "0.5"],
    );

    assert_eq!(
        finished.status.code(),
        Some(0),
        "{}",
        standard_error_text(&finished)
    );
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("set_project_clock_scale"),
        [json!({"project_id": "hello-main-3f2a9c", "scale": 0.5})]
    );
}

#[test]
fn a_directory_several_projects_were_loaded_from_is_refused_listing_them_and_nothing_is_called() {
    let project_directory = tempfile::tempdir().unwrap();
    let canonical_project_directory = resolve_every_link_in(project_directory.path()).unwrap();
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_listing_and_answering(
        vec![
            listed_project("rig-front-0a1b2c", "front", &canonical_project_directory),
            listed_project("rig-back-9f8e7d", "back", &canonical_project_directory),
        ],
        "set_project_clock_scale",
        StubToolAnswer::tool_result(
            &json!({ "project_id": "rig-front-0a1b2c", "scale": 0.5 }).to_string(),
        ),
    );

    let refused = run_tatolab_in(
        &isolated_machine_directories,
        project_directory.path(),
        &["clock", "--scale", "0.5"],
    );

    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        standard_error_text(&refused),
        format!(
            "error: 2 projects in this runtime were loaded from {}; name one by its id:\n  \
             rig-front-0a1b2c  \"front\"\n  rig-back-9f8e7d  \"back\"\n",
            canonical_project_directory.display()
        )
    );
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("set_project_clock_scale"),
        Vec::<serde_json::Value>::new()
    );
}

#[test]
fn a_display_name_several_projects_hold_is_refused_listing_their_ids() {
    let (isolated_machine_directories, stub_local_api_server) = a_runtime_listing_and_answering(
        vec![
            listed_project("hello-main-3f2a9c", "main", Path::new("/srv/hello")),
            listed_project("desk-main-0a1b2c", "main", Path::new("/srv/desk")),
        ],
        "set_project_clock_scale",
        StubToolAnswer::tool_result("{}"),
    );

    let refused = isolated_machine_directories.run_tatolab(&["clock", "main", "--scale", "0.5"]);

    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        standard_error_text(&refused),
        "error: 2 projects are shown as \"main\"; name one by its id:\n  hello-main-3f2a9c  \
         \"main\"\n  desk-main-0a1b2c  \"main\"\n"
    );
    assert_eq!(
        stub_local_api_server.recorded_arguments_of("set_project_clock_scale"),
        Vec::<serde_json::Value>::new()
    );
}
