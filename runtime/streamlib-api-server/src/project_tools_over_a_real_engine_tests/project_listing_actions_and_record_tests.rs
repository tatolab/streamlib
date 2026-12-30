// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! List, close and remove against an engine recording its projects: each project listed by its id,
//! `open_viewer` and `set_project_clock_scale` refused where they cannot act, a project's time held
//! and released, the project tools acting
//! on graph documents and loaded comps, and the records an earlier runtime wrote or a failed run
//! leaves.

use super::*;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

impl AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    /// Load `project`, placing its comp `comp_name`, as its library host would, not started,
    /// under the id its location computes to, which it returns.
    pub(super) fn a_project_its_host_loaded_without_its_start(
        &self,
        project: &ProjectWithGraphDocuments,
        comp_name: &str,
    ) -> String {
        self.a_comp_loaded_from_its_graph_document(project, comp_name)
    }

    /// Record `project`, writing the graph document of its comp `comp_name`, closed when
    /// `closed` says so, and not loaded; returns the id it runs under.
    fn a_project_recorded_and_not_loaded(
        &self,
        project: &ProjectWithGraphDocuments,
        comp_name: &str,
        closed: bool,
    ) -> String {
        project.write_the_graph_document(the_graph_of_a_comp_named(comp_name));
        let mut record = ProjectRecord::of_a_running_project(
            project.project_id_of(comp_name),
            project.the_location_of_the_project(),
            &project.project_environment(),
        );
        record.closed = closed;
        self.project_records()
            .write(&record)
            .expect("the record is written");
        record.project_id
    }
}

impl ProjectWithGraphDocuments {
    /// Where this project lives, as the unit it runs as.
    fn the_location_of_the_project(&self) -> ProjectLocation {
        ProjectLocation {
            comp_asset: self.project,
            ..self.location_of(TEST_PROJECT_NAME)
        }
    }

    /// The location of this project as the local API states it.
    fn location_on_the_wire(&self) -> Value {
        json!({
            "project_directory": self.path(),
            "project": self.project,
        })
    }
}

/// `list_open_projects` lists each project the runtime holds by the id it runs under, with its display
/// name and location, and every tool resolves a project by that id exactly.
#[tokio::test(flavor = "multi_thread")]
async fn list_projects_lists_each_project_by_id_and_every_tool_resolves_that_id_exactly() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let parked_project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("parked"));
    let waiting_project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("waiting"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");
    let parked = engine.a_project_recorded_and_not_loaded(&parked_project, "parked", true);
    let waiting = engine.a_project_recorded_and_not_loaded(&waiting_project, "waiting", false);

    let listed = tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "list_open_projects",
            json!({}),
        )
        .await,
    )
    .expect("list_open_projects answers");

    let mut expected_projects = vec![
        json!({ "project_id": live, "display_name": TEST_PROJECT_NAME, "location": project.location_on_the_wire(), "state": "running", "condition": { "load": "loaded", "health": "healthy", "diagnostics": [] }, "node_count": 1, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null, "action": null, "step": null, "time_held": false }),
        json!({ "project_id": parked, "display_name": TEST_PROJECT_NAME, "location": parked_project.location_on_the_wire(), "state": "closed", "condition": { "load": "not_loaded", "health": "healthy", "diagnostics": [] }, "node_count": null, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null, "action": null, "step": null, "time_held": false }),
        json!({ "project_id": waiting, "display_name": TEST_PROJECT_NAME, "location": waiting_project.location_on_the_wire(), "state": "running", "condition": { "load": "not_loaded", "health": "healthy", "diagnostics": [] }, "node_count": null, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null, "action": null, "step": null, "time_held": false }),
    ];
    expected_projects.sort_by_key(|listed| listed["project_id"].as_str().unwrap().to_string());
    assert_eq!(listed, json!({ "projects": expected_projects }));

    let graph = first_text_block_json(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "graph",
            json!({ "comp": live }),
        )
        .await,
    );
    assert_eq!(graph["project_id"], live.as_str(), "{graph}");
    for not_the_id in [TEST_PROJECT_NAME, live.to_uppercase().as_str()] {
        let refusal = tool_answer(
            &tool_call_result(
                engine.operations_on_the_loaded_projects(),
                "graph",
                json!({ "comp": not_the_id }),
            )
            .await,
        )
        .expect_err("a project is named by its exact id");
        assert!(
            refusal.contains(not_the_id) && refusal.contains(&live),
            "{refusal}"
        );
    }
}

/// `open_viewer` is refused over `POST /mcp`, whose connection ends with its
/// answer, and over `/mcp/stdio` names a node that is not running; the
/// connection closes only a viewer it opened.
#[tokio::test(flavor = "multi_thread")]
async fn open_viewer_is_refused_over_post_and_for_a_node_not_running() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");
    // The project runs each comp's node under the UUID the comp's document gives it.
    let source_id = the_graph_of_a_comp_named("live")["nodes"][0]["id"]
        .as_str()
        .expect("the comp's source has its UUID")
        .to_owned();
    let the_ports_viewer = json!({ "project_id": live, "node_id": source_id, "port": "video" });

    let over_post = tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "open_viewer",
            the_ports_viewer.clone(),
        )
        .await,
    )
    .expect_err("a `POST /mcp` request holds no viewer open");
    assert!(over_post.contains("/mcp/stdio"), "{over_post}");

    let served = LocalApiServedOnAFreshSocket::over(engine.operations_on_the_loaded_projects());
    let client = rmcp_client_over_the_upgraded_stream(&served).await;
    let not_running_result =
        tool_call_over_the_connection(&client, "open_viewer", the_ports_viewer.clone()).await;
    let not_running = tool_answer(&not_running_result)
        .expect_err("a node that is not running has nothing to view");
    assert!(
        not_running.contains("source") && not_running.contains("not running"),
        "{not_running}"
    );
    let refusal = &not_running_result["structuredContent"]["refusal"];
    assert_eq!(refusal["action"], "open_viewer", "{refusal}");
    assert_eq!(refusal["not_running_because"], "preparing", "{refusal}");
    assert_eq!(refusal["refusal_code"], "node_not_running", "{refusal}");
    assert_eq!(refusal["runtime_words"], not_running);

    engine
        .engine
        .loaded_project_of_the_id(&live)
        .expect("the project is loaded")
        .hold_from_its_document_without_a_start();
    let held_result = tool_call_over_the_connection(&client, "open_viewer", the_ports_viewer).await;
    assert_eq!(
        held_result["structuredContent"]["refusal"]["not_running_because"],
        "held_from_its_document",
        "{held_result}"
    );
    let unknown = tool_answer(
        &tool_call_over_the_connection(
            &client,
            "close_viewer",
            json!({ "viewer": format!("{live}/{source_id}/video") }),
        )
        .await,
    )
    .expect_err("the connection opened no viewer");
    assert!(unknown.contains("no viewer"), "{unknown}");
}

/// `set_project_clock_scale` reaches the named project's clock, refusing a project
/// whose clock is not running, coded `refused`, and a project the runtime has not loaded.
#[tokio::test(flavor = "multi_thread")]
async fn set_project_clock_scale_refuses_a_project_with_no_clock_running() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");

    let not_started_result = tool_call_result(
        engine.operations_on_the_loaded_projects(),
        "set_project_clock_scale",
        json!({ "project_id": live, "scale": 0.5 }),
    )
    .await;
    let not_started = tool_answer(&not_started_result)
        .expect_err("a project that is not started has no clock to scale");
    assert!(
        not_started.contains(&format!("`{live}` is not started")),
        "{not_started}"
    );
    assert_eq!(
        crate::mcp::tests::the_refusal_of_a_tool_result(&not_started_result).refusal_code,
        streamlib_runtime_client_contract::local_api_wire_contract::ControlOperationRefusalCode::Refused,
        "a project the caller has not started is the caller's to start"
    );

    let not_loaded = tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "set_project_clock_scale",
            json!({ "project_id": "nowhere", "scale": 0.5 }),
        )
        .await,
    )
    .expect_err("a project that is not loaded is refused");
    assert!(
        not_loaded.contains("nowhere") && not_loaded.contains(&live),
        "{not_loaded}"
    );
}

/// `set_project_time_held` holds a loaded project's time and releases it, answering whether it is
/// held, and `list_open_projects` says so; a project the runtime has not loaded is refused.
#[tokio::test(flavor = "multi_thread")]
async fn set_project_time_held_holds_and_releases_a_loaded_projects_time_and_lists_it() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");
    let call = |name: &'static str, arguments: Value| {
        let operations = engine.operations_on_the_loaded_projects();
        async move { tool_answer(&tool_call_result(operations, name, arguments).await) }
    };
    let time_held_as_listed = |listed: &Value| listed["projects"][0]["time_held"].clone();

    assert_eq!(
        call(
            "set_project_time_held",
            json!({ "project_id": live, "held": true })
        )
        .await
        .expect("a loaded project's time is held"),
        json!({ "project_id": live, "time_held": true })
    );
    assert_eq!(
        time_held_as_listed(&call("list_open_projects", json!({})).await.unwrap()),
        json!(true)
    );
    assert_eq!(
        call(
            "set_project_time_held",
            json!({ "project_id": live, "held": false })
        )
        .await
        .expect("a held project's time is released"),
        json!({ "project_id": live, "time_held": false })
    );
    assert_eq!(
        time_held_as_listed(&call("list_open_projects", json!({})).await.unwrap()),
        json!(false)
    );

    let not_loaded = call(
        "set_project_time_held",
        json!({ "project_id": "nowhere", "held": true }),
    )
    .await
    .expect_err("a project that is not loaded is refused");
    assert!(
        not_loaded.contains("nowhere") && not_loaded.contains(&live),
        "{not_loaded}"
    );
}

/// `report_presentation` answers how a loaded project's beat stands to the presenter, and refuses
/// a project that is not loaded, a nameless presenter and a picture shown after its report.
#[tokio::test(flavor = "multi_thread")]
async fn report_presentation_answers_how_the_projects_beat_stands_to_the_presenter() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");
    let handler = crate::mcp::LocalApiMcpServerHandler::new(
        engine.operations_on_the_loaded_projects(),
        tokio_util::sync::CancellationToken::new(),
    );
    let dispatcher = handler.control_operation_dispatcher();
    let report = async |project_id: &str, presenter: &str, presented_at_ns: i64| {
        let call = streamlib_control_contract::ControlOperationCall::parse(
            "report_presentation",
            Some(json!({
                "project_id": project_id,
                "presenter": presenter,
                "sequence": 1,
                "presented_at_ns": presented_at_ns,
                "sent_at_ns": 2_000,
            })),
        )
        .unwrap_or_else(|_| panic!("a report_presentation call parses"));
        dispatcher
            .dispatch(
                call,
                &crate::control_operation_dispatcher::ControlRequestOrigin {
                    client_name: None,
                    subscriptions: None,
                    viewers_held_open: None,
                },
            )
            .await
            .map(|answer| serde_json::to_value(answer).expect("the answer serializes"))
            .map_err(|refusal| format!("{refusal:?}"))
    };

    assert_eq!(
        report(&live, "viewer-1", 1_000)
            .await
            .expect("a loaded project takes a presenter's report"),
        json!({ "project_id": live, "beat": "not_driven_by_presenters" })
    );
    for (project_id, presenter, presented_at_ns, says) in [
        ("nowhere", "viewer-1", 1_000, "nowhere"),
        (live.as_str(), " ", 1_000, "names none"),
        (live.as_str(), "viewer-1", 3_000, "3000 ns"),
    ] {
        let refusal = report(project_id, presenter, presented_at_ns)
            .await
            .expect_err("the report is refused");
        assert!(refusal.contains(says), "{refusal}");
    }
}

/// Close and remove a project through the tools: each queues its action and
/// answers it at once, refuses what it cannot do naming why with nothing
/// queued, and its action leaves the state directory as it says.
#[tokio::test(flavor = "multi_thread")]
async fn close_project_and_remove_project_queue_actions_on_the_projects_the_runtime_holds() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_its_host_loaded_without_its_start(&project, "live");
    let parked = engine.a_project_recorded_and_not_loaded(&project, "parked", true);
    let call = |tool_name: &'static str, arguments: Value| {
        let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
        async move {
            tool_answer(
                &tool_call_result(operations_on_the_loaded_projects, tool_name, arguments).await,
            )
        }
    };

    let refusal = call(
        "close_project",
        json!({ "project_directory": "relative/project" }),
    )
    .await
    .expect_err("a relative project directory does not close");
    assert!(refusal.contains("absolute"), "{refusal}");

    let close = call(
        "close_project",
        json!({ "project_directory": project.path() }),
    )
    .await
    .unwrap();
    assert_eq!(
        close["project_directory"],
        resolve_every_link_in(project.path())
            .unwrap()
            .display()
            .to_string(),
        "{close}"
    );
    let closed = the_project_action_once_finished(
        &engine.operations_on_the_loaded_projects(),
        close["action"].as_str().unwrap(),
    )
    .await;
    assert_eq!(closed["kind"], "close", "{closed}");
    assert_eq!(closed["state"], "done", "{closed}");
    assert!(
        closed["projects"].as_array().unwrap().iter().any(
            |loaded_project| loaded_project["project_id"] == live.as_str()
                && loaded_project["state"] == "closed"
        ),
        "{closed}"
    );
    assert!(engine.engine.ids_of_the_loaded_projects().is_empty());
    let refusal = call(
        "close_project",
        json!({ "project_directory": project.path() }),
    )
    .await
    .expect_err("a closed project does not close again");
    assert!(refusal.contains("is not open"), "{refusal}");

    let removal = call(
        "remove_project",
        json!({ "project_directory": project.path() }),
    )
    .await
    .unwrap();
    let removed = the_project_action_once_finished(
        &engine.operations_on_the_loaded_projects(),
        removal["action"].as_str().unwrap(),
    )
    .await;
    assert_eq!(removed["kind"], "remove", "{removed}");
    assert_eq!(removed["state"], "done", "{removed}");
    assert_eq!(engine.current_record_of(&parked), None);
    let refusal = call(
        "remove_project",
        json!({ "project_directory": project.path() }),
    )
    .await
    .expect_err("a project the runtime no longer holds a comp of is refused");
    assert!(
        refusal.contains("does not hold the project") && refusal.contains("Loaded: none"),
        "{refusal}"
    );
}

/// `set_comp_display_name` writes a comp's display name in its graph document, the project
/// listed as it was; `delete_comp` and `create_comp` take a comp out of, and add one to, a
/// running project, which a queued load brings in line with the comps its root places.
#[tokio::test(flavor = "multi_thread")]
async fn the_comp_tools_name_delete_and_create_a_projects_comps_in_their_graph_documents() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    project.write_the_graph_document(the_graph_of_a_comp_named("parked"));
    let live = engine.a_project_opened_by_its_run(&project).await;
    let call = |tool_name: &'static str, arguments: Value| {
        let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
        async move {
            tool_answer(
                &tool_call_result(operations_on_the_loaded_projects, tool_name, arguments).await,
            )
        }
    };
    let shown_as = |listed: &Value| -> Vec<(String, String)> {
        listed["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|listed| {
                (
                    listed["project_id"].as_str().unwrap().to_owned(),
                    listed["display_name"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let the_project_listed = vec![(live.clone(), TEST_PROJECT_NAME.to_owned())];

    for (comp_name, display_name) in [("parked", "Hello camera"), ("live", "Desk mic")] {
        let named = call(
            "set_comp_display_name",
            json!({
                "project_directory": project.path(),
                "comp": project.comp_asset_of(comp_name),
                "display_name": display_name,
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            named["asset"]["asset"],
            json!(project.comp_asset_of(comp_name))
        );
        assert_eq!(named["asset"]["kind"], "comp");
    }
    assert_eq!(
        shown_as(&call("list_open_projects", json!({})).await.unwrap()),
        the_project_listed
    );

    let deleted = call(
        "delete_comp",
        json!({
            "project_directory": project.path(),
            "comp": project.comp_asset_of("parked"),
        }),
    )
    .await
    .unwrap();
    the_project_action_once_finished(
        &engine.operations_on_the_loaded_projects(),
        deleted["action"]
            .as_str()
            .expect("the deletion queues a load of the project"),
    )
    .await;
    assert_eq!(
        shown_as(&call("list_open_projects", json!({})).await.unwrap()),
        the_project_listed
    );
    assert_eq!(engine.the_comps_the_running_project_places(&live), ["live"]);

    let created = call(
        "create_comp",
        json!({
            "project_directory": project.path(),
            "path": "comps/preview.comp.json",
            "display_name": "Preview",
        }),
    )
    .await
    .unwrap();
    assert_eq!(created["asset"]["path"], "comps/preview.comp.json");
    let load_of_the_project = call(
        "describe_project_action",
        json!({ "action": created["action"] }),
    )
    .await
    .unwrap();
    assert_eq!(
        load_of_the_project["project_directory"],
        json!(project.path()),
        "a running project loads the comp it created: {load_of_the_project}"
    );
    the_project_action_once_finished(
        &engine.operations_on_the_loaded_projects(),
        created["action"].as_str().unwrap(),
    )
    .await;
    assert_eq!(
        engine.the_comps_the_running_project_places(&live),
        ["live", "preview"]
    );
    assert_eq!(
        shown_as(&call("list_open_projects", json!({})).await.unwrap()),
        the_project_listed
    );
}

/// An undo of `set_comp_display_name` leaves the project listed as it was, and an undo of
/// `create_comp` takes the comp the creation placed out of the running project.
#[tokio::test(flavor = "multi_thread")]
async fn undoing_a_project_tool_brings_the_loaded_projects_back_in_line() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("live"));
    let live = engine.a_project_opened_by_its_run(&project).await;
    let call = |tool_name: &'static str, arguments: Value| {
        let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
        async move {
            tool_answer(
                &tool_call_result(operations_on_the_loaded_projects, tool_name, arguments).await,
            )
        }
    };
    let listed_project_ids_and_names = || async {
        let listed = call("list_open_projects", json!({})).await.unwrap();
        listed["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|listed| {
                (
                    listed["project_id"].as_str().unwrap().to_owned(),
                    listed["display_name"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };
    let undo = || call("undo", json!({ "project_directory": project.path() }));

    call(
        "set_comp_display_name",
        json!({
            "project_directory": project.path(),
            "comp": project.comp_asset_of("live"),
            "display_name": "Desk mic",
        }),
    )
    .await
    .unwrap();
    undo().await.expect("the display name change undoes");
    assert_eq!(
        listed_project_ids_and_names().await,
        vec![(live.clone(), TEST_PROJECT_NAME.to_owned())]
    );

    let created = call(
        "create_comp",
        json!({
            "project_directory": project.path(),
            "path": "comps/preview.comp.json",
            "display_name": "Preview",
        }),
    )
    .await
    .unwrap();
    the_project_action_once_finished(
        &engine.operations_on_the_loaded_projects(),
        created["action"]
            .as_str()
            .expect("the creation queues a load"),
    )
    .await;
    assert_eq!(
        engine.the_comps_the_running_project_places(&live),
        ["live", "preview"],
        "the created comp is placed once the load ran"
    );
    undo().await.expect("the creation undoes");
    // The undo queues the load bringing the project in line with the comps it places.
    let in_line_by = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while engine.the_comps_the_running_project_places(&live) != ["live"]
        && std::time::Instant::now() < in_line_by
    {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(engine.the_comps_the_running_project_places(&live), ["live"]);
    assert_eq!(
        listed_project_ids_and_names().await,
        vec![(live, TEST_PROJECT_NAME.to_owned())]
    );
}

/// A record an earlier runtime wrote is listed failed, keyed by its file
/// name, with why and how to run its project again, until `remove_project` of
/// the project it names forgets it.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_an_earlier_runtime_wrote_is_listed_failed_until_it_is_removed() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    std::fs::write(
        engine.projects_directory.join("main.json"),
        json!({
            "schema_version": 2,
            "comp_name": "main",
            "project_directory": "/home/someone/hello",
            "interpreter": "/home/someone/hello/.venv/bin/python",
            "project_function": null,
            "graph": the_graph_of_a_comp_named("main"),
            "stopped": false,
            "failed_because": null,
            "runtime_crashes_in_a_row_implicating_it": 0,
            "exposure_rulings": [],
        })
        .to_string(),
    )
    .expect("the earlier runtime's record is written");
    let call = |tool_name: &'static str, arguments: Value| {
        let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
        async move {
            tool_answer(
                &tool_call_result(operations_on_the_loaded_projects, tool_name, arguments).await,
            )
        }
    };

    let listed = call("list_open_projects", json!({})).await.unwrap();
    let earlier = &listed["projects"][0];
    assert_eq!(earlier["project_id"], "main", "{listed}");
    assert_eq!(earlier["state"], "failed", "{listed}");
    assert_eq!(earlier["location"], Value::Null, "{listed}");
    let failed_because = earlier["failed_because"].as_str().unwrap();
    assert!(
        failed_because.contains("an earlier runtime recorded it")
            && failed_because.contains("/home/someone/hello"),
        "{failed_because}"
    );
    let removal = call(
        "remove_project",
        json!({ "project_directory": "/home/someone/hello" }),
    )
    .await
    .unwrap();
    let removed = the_project_action_once_finished(
        &engine.operations_on_the_loaded_projects(),
        removal["action"].as_str().unwrap(),
    )
    .await;
    assert_eq!(removed["state"], "done", "{removed}");
    assert_eq!(
        call("list_open_projects", json!({})).await.unwrap(),
        json!({ "projects": [] })
    );
}

/// A record an earlier runtime wrote, under the id a project of `project_directory` computes to.
fn write_a_record_an_earlier_runtime_wrote(
    engine: &AnEngineRecordingItsProjectsInATemporaryStateDirectory,
    project_id: &str,
    project_directory: &Path,
) {
    std::fs::write(
        engine.projects_directory.join(format!("{project_id}.json")),
        json!({
            "schema_version": 2,
            "comp_name": "main",
            "project_directory": project_directory,
            "graph": the_graph_of_a_comp_named("main"),
            "stopped": false,
            "failed_because": null,
        })
        .to_string(),
    )
    .expect("the earlier runtime's record is written");
}

/// A run of a project whose comp id is held by a record an earlier runtime wrote from
/// that same project directory runs, as the record's `failed_because` says it will, and
/// its record replaces the earlier one.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_of_a_project_an_earlier_runtime_recorded_replaces_that_record() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_main_with_a_node_uuid());
    let main_project_id = project.project_id_of("main");
    write_a_record_an_earlier_runtime_wrote(&engine, &main_project_id, project.path());

    let run = the_run_of_the_project_once_finished(
        &engine.operations_on_the_loaded_projects(),
        project.path(),
    )
    .await;

    assert_eq!(run["state"], "done", "{run}");
    let ran = the_one_project_of(&run);
    assert_eq!(ran["project_id"], main_project_id.as_str(), "{run}");
    let listing = the_listing_of(
        &engine.operations_on_the_loaded_projects(),
        &main_project_id,
    )
    .await;
    assert_ne!(ran["state"], "failed", "{run} {listing}");
    assert_eq!(listing["failed_because"], Value::Null, "{listing}");
    assert_eq!(
        listing["location"],
        project.location_on_the_wire(),
        "{listing}"
    );
}

/// A record an earlier runtime wrote from another directory still holds its id against a
/// run, naming that directory.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_an_earlier_runtime_wrote_from_another_directory_still_holds_its_id() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("main"));
    let main_project_id = project.project_id_of("main");
    write_a_record_an_earlier_runtime_wrote(
        &engine,
        &main_project_id,
        Path::new("/home/someone/elsewhere"),
    );

    let run = the_run_of_the_project_once_finished(
        &engine.operations_on_the_loaded_projects(),
        project.path(),
    )
    .await;

    assert_eq!(run["state"], "failed", "{run}");
    assert!(
        run["failed_because"]
            .as_str()
            .is_some_and(|why| why
                .contains("a record an earlier runtime wrote from /home/someone/elsewhere")),
        "{run}"
    );
}

/// On a runtime handed no uv, a run of a project with no venv records the project failed
/// saying the runtime unit carries no uv, held loaded and not started, and its action is done.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_needing_a_venv_on_a_runtime_given_no_uv_records_it_failed_saying_so() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project_with_no_venv = ProjectWithGraphDocuments::with_no_venv();
    project_with_no_venv.write_the_graph_document(the_graph_of_a_comp_named("main"));
    let run = the_run_of_the_project_once_finished(
        &engine.operations_on_the_loaded_projects(),
        project_with_no_venv.path(),
    )
    .await;
    assert_eq!(run["state"], "done", "{run}");
    let project_failed = the_one_project_of(&run);
    assert_eq!(project_failed["state"], "failed", "{run}");
    let listing = the_listing_of(
        &engine.operations_on_the_loaded_projects(),
        project_failed["project_id"].as_str().unwrap(),
    )
    .await;
    assert!(
        listing["failed_because"]
            .as_str()
            .is_some_and(|failed_because| failed_because.contains("the runtime unit carries no uv")),
        "{listing}"
    );
    // Held from its document, so its comps stay open to edits, and never started.
    assert_eq!(
        engine.engine.ids_of_the_loaded_projects(),
        [project_failed["project_id"].as_str().unwrap()]
    );
}

/// A run whose one comp's graph document does not load finishes done with the project
/// running and that comp left out, named on the project's listing.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_comp_does_not_load_runs_the_project_naming_the_comp_left_out() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    project.write_an_unloadable_graph_document("camera");
    let project_id = project.project_id_of("camera");

    let run = the_run_of_the_project_once_finished(
        &engine.operations_on_the_loaded_projects(),
        project.path(),
    )
    .await;

    assert_eq!(run["state"], "done", "{run}");
    assert_eq!(
        run["projects"],
        json!([{
            "project_id": project_id,
            "display_name": TEST_PROJECT_NAME,
            "state": "running",
        }])
    );
    let listing = the_listing_of(&engine.operations_on_the_loaded_projects(), &project_id).await;
    assert_eq!(listing["state"], "running");
    assert_eq!(listing["condition"]["health"], "degraded", "{listing}");
    assert!(
        listing["condition"]["diagnostics"]
            .as_array()
            .into_iter()
            .flatten()
            .any(
                |diagnostic| diagnostic["place"] == json!({ "on": "comp", "comp": "camera" })
                    && diagnostic["words"]
                        .as_str()
                        .is_some_and(|why| why.contains("`comps/camera.comp.json` does not load"))
            ),
        "{listing}"
    );
}

/// A run of a folder holding no `tatolab-project.json` fails its action saying so, and
/// records no project.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_of_a_folder_that_is_no_project_fails_its_action_saying_why() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let no_project = a_temporary_directory_at_owner_only_mode().expect("a folder");

    let run = the_run_of_the_project_once_finished(
        &engine.operations_on_the_loaded_projects(),
        no_project.path(),
    )
    .await;

    assert_eq!(run["state"], "failed", "{run}");
    assert!(
        run["failed_because"]
            .as_str()
            .is_some_and(|why| why.contains("is not a project: it holds no tatolab-project.json")),
        "{run}"
    );
    assert_eq!(run["projects"], json!([]), "{run}");
    assert_eq!(
        tool_answer(
            &tool_call_result(
                engine.operations_on_the_loaded_projects(),
                "list_open_projects",
                json!({}),
            )
            .await,
        )
        .unwrap(),
        json!({ "projects": [] })
    );
}
