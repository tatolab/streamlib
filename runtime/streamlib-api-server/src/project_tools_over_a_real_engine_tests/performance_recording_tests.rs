// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// `start_recording` answers a loaded project's recording under way and `stop_recording` the same
/// recording saved, its file there; a project not loaded, one recorded already and a recording
/// never started are refused by name.
#[tokio::test(flavor = "multi_thread")]
async fn a_loaded_project_is_recorded_from_start_recording_to_stop_recording() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");
    let call = |name: &'static str, arguments: Value| {
        let operations = engine.operations_on_the_loaded_projects();
        async move { tool_answer(&tool_call_result(operations, name, arguments).await) }
    };

    let started = call(
        "start_recording",
        json!({ "project_id": live, "seconds": 60 }),
    )
    .await
    .expect("a loaded project is recorded");
    assert_eq!(started["project_id"], json!(live));
    assert_eq!(started["ends_by_itself_after_seconds"], json!(60));

    let recorded_already = call("start_recording", json!({ "project_id": live }))
        .await
        .expect_err("a project is recorded once at a time");
    let recording_id = started["recording_id"].as_str().expect("an id");
    assert!(
        recorded_already.contains(recording_id),
        "{recorded_already}"
    );

    let saved = call("stop_recording", json!({ "recording_id": recording_id }))
        .await
        .expect("a recording under way stops");
    assert_eq!(saved["path"], started["path"]);
    assert_eq!(saved["events_lost"], json!(0));
    assert_eq!(saved["ended_because"], json!("stopped"));
    let saved_file = std::path::Path::new(saved["path"].as_str().expect("a path"));
    assert!(saved_file.metadata().expect("the file is there").len() > 0);

    let not_loaded = call("start_recording", json!({ "project_id": "nowhere" }))
        .await
        .expect_err("a project that is not loaded is refused");
    assert!(not_loaded.contains("nowhere"), "{not_loaded}");
    let never_started = call("stop_recording", json!({ "recording_id": "absent" }))
        .await
        .expect_err("a recording never started is refused");
    assert!(never_started.contains("absent"), "{never_started}");
}

/// A connection that subscribed hears of each change of a recording, and the operations on a
/// saved recording answer it as it stands: listed, renamed and kept, exported, deleted, and held
/// to the limits as they were changed.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_recording_is_managed_and_each_change_is_told() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let mut subscriber = served.control_websocket().await;
    subscriber
        .send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_recording_changes",
                      "params": {} }),
        )
        .await;
    assert_eq!(subscriber.next_message().await["result"], json!({}));
    let call = async |method: &'static str, params: Value| {
        let answer = served.control_call(method, params).await;
        assert!(answer.get("result").is_some(), "{method}: {answer}");
        answer["result"].clone()
    };

    let started = call("start_recording", json!({ "project_id": live })).await;
    let recording = started["recording_id"].clone();
    call("stop_recording", json!({ "recording_id": recording })).await;
    let listed = call("list_recordings", json!({})).await;
    assert_eq!(listed["recordings"][0]["recording_id"], recording);
    assert_eq!(listed["recordings"][0]["ended"]["because"], "stopped");
    assert_eq!(listed["limits"]["longest_seconds"], 300);

    let changed = call(
        "change_recording",
        json!({ "recording_id": recording, "name": "Before the fix", "is_kept": true }),
    )
    .await;
    assert_eq!(changed["recording"]["name"], "Before the fix");
    assert_eq!(changed["recording"]["is_kept"], true);
    for (question, params) in [
        ("list_recorded_runs", json!({ "recording_id": recording })),
        (
            "total_recorded_runs_by_node",
            json!({ "recording_id": recording }),
        ),
        (
            "query_recording",
            json!({ "recording_id": recording, "sql": "SELECT 1" }),
        ),
    ] {
        let answer = served.control_call(question, params).await.to_string();
        assert!(
            answer.contains("this engine was handed no program"),
            "{question}: {answer}"
        );
    }
    let copy = project.path().join("copy.pftrace");
    let exported = call(
        "export_recording",
        json!({ "recording_id": recording, "to": copy }),
    )
    .await;
    assert_eq!(exported["path"], json!(copy));
    assert!(copy.is_file());
    let limited = call("change_recording_limits", json!({ "longest_seconds": 20 })).await;
    assert_eq!(
        limited["limits"],
        json!({ "most_bytes_in_all": 10_000_000_000_u64, "longest_seconds": 20,
                "least_free_bytes": 1_000_000_000 })
    );
    call("delete_recording", json!({ "recording_id": recording })).await;
    assert_eq!(
        call("list_recordings", json!({})).await["recordings"],
        json!([])
    );

    // It began, ended and was changed, then the limits were, then it was deleted.
    for changed_recording in [&recording, &recording, &recording, &Value::Null, &recording] {
        let told = subscriber.next_message().await;
        assert_eq!(told["method"], "recordings_changed", "{told}");
        assert_eq!(told["params"]["change"], "changed");
        assert_eq!(&told["params"]["recording_id"], changed_recording, "{told}");
    }
}
