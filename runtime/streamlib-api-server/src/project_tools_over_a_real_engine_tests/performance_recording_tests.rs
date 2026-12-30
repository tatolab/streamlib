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
