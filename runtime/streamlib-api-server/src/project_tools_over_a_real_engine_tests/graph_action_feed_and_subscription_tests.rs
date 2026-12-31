// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graph action is the action its commit records, and what the control, project-change and
//! comp-graph subscribers are sent of it.

use super::*;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib::sdk::runtime::graph_renders_and_commits_counted_for_a_test::graph_renders_of;
use streamlib_control_contract::CONTROL_CONTRACT_REVISION;
use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

/// The graph actions a `transact` is sent, and the one action a single-operation tool is sent,
/// are what their commits record, field for field, once the mode, the author and the key that
/// carry them are set aside.
#[tokio::test(flavor = "multi_thread")]
async fn a_graph_action_sent_over_mcp_is_the_action_its_commit_records() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let sink_type = ProjectToolsTestSink::node_class_import_path();
    let transacted_actions = json!([
        { "operation": "add_node", "comp": comp_asset, "type": sink_type.as_str(),
          "name": "monitor", "as": "monitor" },
        { "operation": "connect", "comp": comp_asset,
          "source": { "node": SOURCE_NODE_UUID, "port": "video" },
          "target": { "node": "monitor", "port": "video" } },
    ]);
    tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "transact",
            json!({
                "author": an_agent_named("alice"), "idempotency_key": "wire-monitor",
                "operations": transacted_actions,
            }),
        )
        .await,
    )
    .expect("the transaction applies");
    let rename = json!({ "comp": comp_asset, "node": SOURCE_NODE_UUID, "name": "camera" });
    let mut rename_sent = rename.clone();
    rename_sent["author"] = an_agent_named("alice");
    tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_projects(),
            "rename_node",
            rename_sent,
        )
        .await,
    )
    .expect("the rename applies");

    let recorded_actions_oldest_first: Vec<Value> =
        streamlib_project_repository::ProjectRepository::open(project.path())
            .expect("the project opens")
            .applied_transactions_newest_first(2)
            .expect("history reads")
            .into_iter()
            .rev()
            .map(|applied| serde_json::to_value(&applied.transaction.actions).unwrap())
            .collect();
    let mut rename_as_recorded = rename;
    rename_as_recorded["operation"] = json!("rename_node");
    assert_eq!(
        recorded_actions_oldest_first,
        vec![transacted_actions, json!([rename_as_recorded])]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_control_project_subscriber_is_sent_a_transact_another_client_made_and_both_doors_agree()
{
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;

    let mut subscriber = served.control_websocket().await;
    subscriber
        .send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_project_changes",
                      "params": { "projects": [project.project] } }),
        )
        .await;
    assert_eq!(
        subscriber.next_message().await["result"]["projects"],
        json!([project.project])
    );

    let applied = tool_answer(
        &served
            .mcp_tool_result(
                "transact",
                json!({
                    "author": an_agent_named("alice"),
                    "operations": [{ "operation": "rename_node", "comp": comp_asset,
                                     "node": SOURCE_NODE_UUID, "name": "camera" }],
                }),
            )
            .await,
    )
    .expect("the transaction applies");

    let notification = subscriber.next_message_but_files_changed().await;
    assert_eq!(notification["method"], "project_changed", "{notification}");
    assert_eq!(notification["params"]["change"], "applied");
    assert_eq!(
        notification["params"]["transaction"]["transaction"],
        applied["transaction"]
    );
    assert_eq!(
        notification["params"]["transaction"]["author_name"],
        "alice"
    );

    let graph_over_mcp = tool_answer(
        &served
            .mcp_tool_result("graph", json!({ "comp": project_id }))
            .await,
    )
    .expect("the graph exports");
    let graph_over_control = served
        .control_call("graph", json!({ "comp": project_id }))
        .await;
    assert_eq!(
        graph_over_control["result"]["nodes"],
        graph_over_mcp["nodes"]
    );
}

/// An import added to a project with a `pyproject.toml` has its venv synced on the project's
/// project action queue, off the answer, and the subscriber of its change feed is sent
/// `venv_made_current` once that is done.
///
/// Mental-revert: without `add_dependency` queueing the venv's making current, uv never runs and
/// no `venv_made_current` arrives; without the announcement, the wait times out.
#[tokio::test(flavor = "multi_thread")]
async fn an_added_import_has_the_venv_synced_and_its_subscriber_is_sent_venv_made_current() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let uv_directory =
        a_temporary_directory_at_owner_only_mode().expect("a directory for the runtime unit's uv");
    let uv_runs = uv_directory.path().join("runs");
    let uv_making_the_venv = uv_directory.path().join("uv");
    write_an_executable_script_from_a_child_process(
        &uv_making_the_venv,
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{runs}'\nmkdir -p .venv/bin && : > .venv/pyvenv.cfg && printf '#!/bin/sh\\nexit 0\\n' > .venv/bin/python && chmod 755 .venv/bin/python\n",
            runs = uv_runs.display()
        ),
    );
    engine
        .engine
        .set_runtime_unit_uv_executable(uv_making_the_venv)
        .expect("the runtime is handed its uv");
    let arm = a_project_whose_main_comp_holds_one_source();
    let cell = ProjectWithGraphDocuments::with_no_venv();
    cell.write_the_graph_document(the_graph_of_a_comp_named("main"));
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let mut subscriber = served.control_websocket().await;
    subscriber
        .send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_project_changes",
                      "params": { "projects": [cell.project] } }),
        )
        .await;
    assert_eq!(
        subscriber.next_message().await["result"]["projects"],
        json!([cell.project])
    );

    tool_answer(
        &served
            .mcp_tool_result(
                "add_dependency",
                json!({ "project_directory": cell.path(), "source": arm.path().display().to_string(),
                        "author": an_agent_named("alice") }),
            )
            .await,
    )
    .expect("the arm is imported");

    let venv_made_current = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let notification = subscriber.next_message().await;
            if notification["params"]["change"] == "venv_made_current" {
                return notification;
            }
        }
    })
    .await
    .expect("the venv's making current is sent as venv_made_current");
    assert_eq!(venv_made_current["method"], "project_changed");
    assert_eq!(venv_made_current["params"]["project"], json!(cell.project));
    assert_eq!(
        std::fs::read_to_string(&uv_runs)
            .unwrap_or_default()
            .lines()
            .collect::<Vec<_>>(),
        ["lock", "sync"]
    );
    assert!(cell.interpreter().is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn read_project_changes_reads_every_change_since_a_time_past_the_newest_64() {
    const EDITS: usize = 66;
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let began_at_unix_ms =
        crate::mcp_project_change_feed::the_wall_clock_in_unix_seconds() as u64 * 1_000;
    for edit in 0..EDITS {
        tool_answer(
            &served
                .mcp_tool_result(
                    "transact",
                    json!({
                        "author": an_agent_named("alice"),
                        "operations": [{ "operation": "rename_node", "comp": comp_asset,
                                         "node": SOURCE_NODE_UUID, "name": format!("camera_{edit}") }],
                    }),
                )
                .await,
        )
        .expect("the transaction applies");
    }
    let mut read = Vec::new();
    for since_unix_ms in [
        None,
        Some(began_at_unix_ms),
        Some(began_at_unix_ms + 3_600_000),
    ] {
        let answer = served
            .control_call(
                "read_project_changes",
                json!({ "project_directory": project.path(), "since_unix_ms": since_unix_ms }),
            )
            .await;
        read.push(
            answer["result"]["transactions"]
                .as_array()
                .unwrap_or_else(|| panic!("{answer}"))
                .iter()
                .filter(|change| change["operations"][0]["operation"] == "rename_node")
                .count(),
        );
    }
    assert_eq!(read, [64, EDITS, 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn read_project_changes_over_control_answers_the_change_feed_its_resource_renders() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let comp_asset = project.comp_asset_of("main");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let applied = tool_answer(
        &served
            .mcp_tool_result(
                "transact",
                json!({
                    "author": an_agent_named("alice"),
                    "operations": [{ "operation": "rename_node", "comp": comp_asset,
                                     "node": SOURCE_NODE_UUID, "name": "camera" }],
                }),
            )
            .await,
    )
    .expect("the transaction applies");

    let read_over_control = served
        .control_call(
            "read_project_changes",
            json!({ "project_directory": project.path() }),
        )
        .await;
    let change_feed = &read_over_control["result"];
    let resource_read = serde_json::to_value(
        served
            .mcp_client
            .read_resource(rmcp::model::ReadResourceRequestParams::new(
                crate::mcp_project_change_feed::project_transactions_resource_uri(project.project),
            ))
            .await
            .expect("the change feed's resource reads"),
    )
    .unwrap();
    let change_feed_over_mcp: Value =
        serde_json::from_str(resource_read["contents"][0]["text"].as_str().unwrap()).unwrap();

    assert_eq!(
        change_feed["project"],
        json!(project.project),
        "{read_over_control}"
    );
    assert_eq!(change_feed["transactions"][0]["status"], "applied");
    assert_eq!(
        change_feed["transactions"][0]["transaction"],
        applied["transaction"]
    );
    assert_eq!(change_feed["transactions"][0]["author_name"], "alice");
    assert_eq!(*change_feed, change_feed_over_mcp);
}

/// The params of the next `graph_changed` that is neither of what the nodes report and the links'
/// states, first told of as the project starts, nor of a node of the running project changing its
/// state.
async fn the_next_comp_graph_edit(
    subscriber: &mut crate::control_json_rpc_adapter::tests::ControlWebSocketMessages,
) -> Value {
    loop {
        let comp_graph_change = the_next_notification_under(subscriber, "graph_changed").await;
        if !matches!(
            comp_graph_change["change"].as_str(),
            Some("drops_raises_or_link_states_changed" | "node_state_changed")
        ) {
            return comp_graph_change;
        }
    }
}

/// A subscriber to a loaded comp's graph is sent each edit another client makes, is sent
/// `missed` when the project is unloaded and again when it is loaded once more, and follows it to
/// its new load; a subscriber to the project actions is sent each change of the close and the
/// open.
///
/// Mental-revert: a subscription left on the first load's topic hears nothing of the edit after
/// the open, and the last wait below fails.
#[tokio::test(flavor = "multi_thread")]
async fn a_comp_graph_subscriber_is_sent_each_edit_and_follows_its_comp_to_its_next_load() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
    let opened =
        the_run_of_the_project_once_finished(&operations_on_the_loaded_projects, project.path())
            .await;
    assert_eq!(opened["projects"][0]["state"], "running", "{opened}");
    let project_id = project.project_id_of("main");
    let comp_asset = project.comp_asset_of("main");
    let sink_type = ProjectToolsTestSink::node_class_import_path();
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        Arc::clone(&operations_on_the_loaded_projects),
    )
    .await;

    let mut subscriber = served.control_websocket().await;
    subscriber
        .send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_graph_changes",
                      "params": { "projects": [project_id] } }),
        )
        .await;
    assert_eq!(
        the_next_answer_but_its_notifications(&mut subscriber).await["result"]["projects"],
        json!([project_id])
    );
    subscriber
        .send(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "subscribe_project_action_changes",
                      "params": {} }),
        )
        .await;
    assert_eq!(
        the_next_answer_but_its_notifications(&mut subscriber).await["result"],
        json!({ "actions_under_way": [] })
    );

    let added = served
        .control_call(
            "add_node",
            json!({ "comp": comp_asset, "type": sink_type.as_str(), "name": "monitor" }),
        )
        .await;
    assert!(added.get("result").is_some(), "{added}");
    assert_eq!(
        the_next_comp_graph_edit(&mut subscriber).await,
        json!({ "project_id": project_id, "change": "edited", "node": null, "node_state": null })
    );

    for (project_action, how_the_comp_graph_is_left) in [
        ("close_project", "unloaded"),
        ("open_project", "loaded again"),
    ] {
        let queued = served
            .control_call(
                project_action,
                json!({ "project_directory": project.path() }),
            )
            .await;
        let action = queued["result"]["action"]
            .as_str()
            .unwrap_or_else(|| panic!("{project_action} is queued: {queued}"))
            .to_owned();
        let finished =
            the_project_action_once_finished(&operations_on_the_loaded_projects, &action).await;
        assert_eq!(finished["state"], "done", "{project_action}: {finished}");
        loop {
            let project_action_change =
                the_next_notification_under(&mut subscriber, "project_action_changed").await;
            assert_eq!(
                project_action_change["change"], "changed",
                "{project_action_change}"
            );
            if project_action_change["action"] == action {
                break;
            }
        }
        loop {
            let comp_graph_change =
                the_next_notification_under(&mut subscriber, "graph_changed").await;
            if comp_graph_change["change"] == "missed" {
                assert_eq!(
                    comp_graph_change["project_id"], project_id,
                    "the comp's graph {how_the_comp_graph_is_left}"
                );
                break;
            }
        }
    }

    let added_on_the_new_load = served
        .control_call(
            "add_node",
            json!({ "comp": comp_asset, "type": sink_type.as_str(), "name": "second-monitor" }),
        )
        .await;
    assert!(
        added_on_the_new_load.get("result").is_some(),
        "{added_on_the_new_load}"
    );
    loop {
        let comp_graph_change = the_next_notification_under(&mut subscriber, "graph_changed").await;
        if comp_graph_change["change"] == "edited" {
            assert_eq!(comp_graph_change["project_id"], project_id);
            break;
        }
    }
}

/// A native source whose every `process()` raises the same words, once the test has read a graph in
/// which it does not ([`THE_TEST_READ_NO_RAISE`]).
#[streamlib::sdk::node(execution = continuous(interval_ms = 5), output("video", pin_type = Texture, formats = ["rgba8_unorm"]))]
pub(super) fn project_tools_test_source_whose_process_raises()
-> impl FnMut(&streamlib::sdk::context::RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        if !THE_TEST_READ_NO_RAISE.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        Err(streamlib::sdk::error::Error::Runtime(
            WHAT_THE_RAISING_SOURCE_RAISES.to_owned(),
        ))
    }
}

/// Whether the test has read a graph in which [`ProjectToolsTestSourceWhoseProcessRaises`] raises
/// nothing, which is when it starts to, so the raise is never in the graph first read.
static THE_TEST_READ_NO_RAISE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// What [`ProjectToolsTestSourceWhoseProcessRaises`] raises.
const WHAT_THE_RAISING_SOURCE_RAISES: &str = "the test source raises on every process";

/// A native source that reports holding a chair, then, once the test has read a graph holding
/// it ([`THE_TEST_READ_THE_CHAIR`]), an armchair in its place, as a Scene node reports a prim
/// renamed through the runtime.
#[streamlib::sdk::node(execution = continuous(interval_ms = 5), output("video", pin_type = Texture, formats = ["rgba8_unorm"]))]
pub(super) fn project_tools_test_source_whose_contents_change()
-> impl FnMut(&streamlib::sdk::context::RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let path = if THE_TEST_READ_THE_CHAIR.load(std::sync::atomic::Ordering::Acquire) {
            WHAT_THE_SOURCE_COMES_TO_HOLD
        } else {
            WHAT_THE_SOURCE_HOLDS_FIRST
        };
        ctx.report_contents(Some(vec![NodeContentsRowOnTheWire {
            path: path.to_owned(),
            kind: "Mesh".to_owned(),
            properties: serde_json::Map::new(),
            wired: Default::default(),
            described: Default::default(),
            also_shows: None,
        }]));
        Ok(())
    }
}

/// Whether the test has read a graph in which [`ProjectToolsTestSourceWhoseContentsChange`]
/// holds the chair, which is when the source renames it, so the rename always comes after a
/// read of the chair however slowly the project starts.
static THE_TEST_READ_THE_CHAIR: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The path [`ProjectToolsTestSourceWhoseContentsChange`] holds first.
const WHAT_THE_SOURCE_HOLDS_FIRST: &str = "/World/Chair";

/// The path [`ProjectToolsTestSourceWhoseContentsChange`] comes to hold.
const WHAT_THE_SOURCE_COMES_TO_HOLD: &str = "/World/Armchair";

/// What the project's `graph` answer renders of the one node its one comp holds.
fn the_components_of_its_one_node(graph: &Value) -> &Value {
    &graph["result"]["nodes"][0]["fragment"]["nodes"][0]["components"]
}

/// Whether a subscriber to the running comp `comp_name` of `nodes` reads a graph that
/// `carries` what the test waits for, once subscribed or after a
/// `drops_raises_or_link_states_changed`, within ten seconds.
async fn a_graph_read_by_a_subscriber_carries(
    nodes: Value,
    comp_name: &str,
    carries: impl Fn(&Value) -> bool,
) -> bool {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(
        json!({ "comp": comp_name, "nodes": nodes, "links": [] }),
    );
    let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
    let opened =
        the_run_of_the_project_once_finished(&operations_on_the_loaded_projects, project.path())
            .await;
    assert_eq!(opened["projects"][0]["state"], "running", "{opened}");
    let project_id = project.project_id_of(comp_name);
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        Arc::clone(&operations_on_the_loaded_projects),
    )
    .await;
    let mut subscriber = served.control_websocket().await;
    subscriber
        .send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_graph_changes",
                      "params": { "projects": [project_id] } }),
        )
        .await;
    // A change can be sent before the subscription's answer, so a notification that comes first is
    // kept for the wait below rather than passed over.
    let mut sent_before_the_answer = std::collections::VecDeque::new();
    let answer = loop {
        let message = subscriber.next_message().await;
        if message["id"] == 1 {
            break message;
        }
        sent_before_the_answer.push_back(message);
    };
    assert_eq!(
        answer["result"]["projects"],
        json!([project_id]),
        "{answer}"
    );
    let the_graph = || served.control_call("graph", json!({ "comp": project_id }));
    if carries(&the_graph().await) {
        return true;
    }
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let message = match sent_before_the_answer.pop_front() {
                Some(message) => message,
                None => subscriber.next_message().await,
            };
            if message["method"] != "graph_changed" {
                continue;
            }
            let comp_graph_change = &message["params"];
            if comp_graph_change["change"] != "drops_raises_or_link_states_changed" {
                continue;
            }
            assert_eq!(
                comp_graph_change["project_id"], project_id,
                "{comp_graph_change}"
            );
            if carries(&the_graph().await) {
                return;
            }
        }
    })
    .await
    .is_ok()
}

/// A subscriber to a running comp's graph is sent `drops_raises_or_link_states_changed` once a
/// node's `process()` raises, which no graph event reports, and the graph it reads then carries
/// the raise.
///
/// Mental-revert: without the telling of what nodes report, the raise reaches a pushed client only on its next
/// unrelated change, and the wait below times out.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn a_comp_graph_subscriber_is_sent_a_raise_no_graph_event_reports() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED
        .call_once(|| NODE_REGISTRY.register::<ProjectToolsTestSourceWhoseProcessRaises::Node>());
    let a_graph_carried_the_raise = a_graph_read_by_a_subscriber_carries(
        json!([{
            "id": SOURCE_NODE_UUID,
            "name": "source",
            "type": ProjectToolsTestSourceWhoseProcessRaises::node_class_import_path().as_str(),
        }]),
        "raising",
        |graph| {
            let raising_because = &the_components_of_its_one_node(graph)["process_raising_because"];
            if raising_because.is_null() {
                THE_TEST_READ_NO_RAISE.store(true, std::sync::atomic::Ordering::Release);
            }
            raising_because
                .as_str()
                .unwrap_or_default()
                .contains(WHAT_THE_RAISING_SOURCE_RAISES)
        },
    )
    .await;
    assert!(
        a_graph_carried_the_raise,
        "no drops_raises_or_link_states_changed was followed by a graph carrying the raise"
    );
}

/// A subscriber to a running project's graph is sent `drops_raises_or_link_states_changed` once a
/// node that held a chair when the subscriber first read the graph reports an armchair in its
/// place, which no graph event reports, and the graph it reads then holds the armchair.
///
/// Mental-revert: without `contents` among what is told of, the renamed prim reaches a pushed
/// client only on its next unrelated change, and the wait below times out.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn a_comp_graph_subscriber_is_sent_contents_a_node_comes_to_hold() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED
        .call_once(|| NODE_REGISTRY.register::<ProjectToolsTestSourceWhoseContentsChange::Node>());
    let a_graph_held_the_armchair = a_graph_read_by_a_subscriber_carries(
        json!([{
            "id": SOURCE_NODE_UUID,
            "name": "room",
            "type": ProjectToolsTestSourceWhoseContentsChange::node_class_import_path().as_str(),
        }]),
        "room",
        |graph| {
            let held = &the_components_of_its_one_node(graph)["contents"][0]["path"];
            if held == WHAT_THE_SOURCE_HOLDS_FIRST {
                THE_TEST_READ_THE_CHAIR.store(true, std::sync::atomic::Ordering::Release);
            }
            held == WHAT_THE_SOURCE_COMES_TO_HOLD
        },
    )
    .await;
    assert!(
        a_graph_held_the_armchair,
        "no drops_raises_or_link_states_changed was followed by a graph holding the armchair after one holding the chair"
    );
}

/// `subscribe_graph_changes` is refused on a one-shot `POST /control`, for no comp, and
/// for a project not loaded, and `subscribe_project_action_changes` on a one-shot `POST /control`.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_subscription_is_refused_off_the_websocket_and_for_a_stream_not_loaded() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;

    for (method, params) in [
        (
            "subscribe_graph_changes",
            json!({ "projects": [project_id] }),
        ),
        ("subscribe_project_action_changes", json!({})),
    ] {
        let refused = served.control_call(method, params).await;
        let refusal = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(refusal.contains("/control/ws"), "{refused}");
    }

    let mut subscriber = served.control_websocket().await;
    for (id, loaded_projects, refusal_names) in [
        (1, json!([]), "names no project".to_owned()),
        (2, json!(["no-such-project"]), "no-such-project".to_owned()),
    ] {
        subscriber
            .send(
                json!({ "jsonrpc": "2.0", "id": id, "method": "subscribe_graph_changes",
                          "params": { "projects": loaded_projects } }),
            )
            .await;
        let refused = subscriber.next_message().await;
        assert_eq!(refused["id"], id, "{refused}");
        let refusal = refused["error"]["message"].as_str().unwrap_or_default();
        assert!(refusal.contains(&refusal_names), "{refused}");
    }
}

/// Three clients that follow a running project no one edits have its graph rendered for the reads
/// they make and never again, and are told of nothing; but one built to read a graph before it
/// follows it is told once to read it again, for a change between the two.
///
/// Mental-revert: look for drops by rendering the graph for each connection, and three clients
/// have it rendered six times a second.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn three_clients_of_a_project_no_one_edits_have_its_graph_rendered_no_more() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    let operations_on_the_loaded_projects = engine.operations_on_the_loaded_projects();
    let opened =
        the_run_of_the_project_once_finished(&operations_on_the_loaded_projects, project.path())
            .await;
    assert_eq!(opened["projects"][0]["state"], "running", "{opened}");
    let project_id = project.project_id_of("main");
    let loaded_project = operations_on_the_loaded_projects
        .loaded_project_identity_of_the_project_a_call_names(&project_id)
        .expect("the project is loaded");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        operations_on_the_loaded_projects,
    )
    .await;
    let [mut one_built_before_it_followed_first, mut one, mut another] = [
        the_connection_of_a_client_built_against(&served, 40).await,
        the_connection_of_a_client_built_against(&served, CONTROL_CONTRACT_REVISION).await,
        the_connection_of_a_client_built_against(&served, CONTROL_CONTRACT_REVISION).await,
    ];
    // What the start itself changes is told within its first second.
    tokio::time::sleep(Duration::from_secs(2)).await;
    for client in [
        &mut one_built_before_it_followed_first,
        &mut one,
        &mut another,
    ] {
        client
            .send(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_graph_changes",
                          "params": { "projects": [project_id] } }),
            )
            .await;
        served
            .control_call("graph", json!({ "comp": project_id }))
            .await;
    }
    let rendered_for_their_reads = graph_renders_of(&loaded_project);

    tokio::time::sleep(Duration::from_secs(2)).await;

    assert_eq!(graph_renders_of(&loaded_project), rendered_for_their_reads);
    let mut told = Vec::new();
    for client in [
        &mut one_built_before_it_followed_first,
        &mut one,
        &mut another,
    ] {
        client
            .send(json!({ "jsonrpc": "2.0", "id": 2, "method": "discover", "params": {} }))
            .await;
        let mut told_of = Vec::new();
        loop {
            let message = client.next_message().await;
            if message["id"] == 2 {
                break;
            }
            if message["method"] == "graph_changed" {
                told_of.push(message["params"]["change"].clone());
            }
        }
        told.push(told_of);
    }
    assert_eq!(
        told,
        [
            vec![json!("drops_raises_or_link_states_changed")],
            vec![],
            vec![]
        ]
    );
}

/// The connection of a client built against revision `revision` of the contract.
async fn the_connection_of_a_client_built_against(
    served: &crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient,
    revision: u32,
) -> crate::control_json_rpc_adapter::tests::ControlWebSocketMessages {
    let revision = [("tatolab-control-contract-revision", revision.to_string())];
    served
        .control_websocket_with_headers(&revision)
        .await
        .expect("the runtime opens the control WebSocket")
}
