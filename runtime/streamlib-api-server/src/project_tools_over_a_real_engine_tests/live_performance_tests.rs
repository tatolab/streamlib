// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// The params of the next `live_performance_measured` `subscriber` is sent.
async fn the_next_live_performance(
    subscriber: &mut crate::control_json_rpc_adapter::tests::ControlWebSocketMessages,
) -> Value {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = subscriber.next_message().await;
            if message["method"] == "live_performance_measured" {
                return message["params"].clone();
            }
        }
    })
    .await
    .expect("a started project is measured each second")
}

fn measured_at_us(second: &Value) -> u64 {
    second["measured_at_us"].as_u64().expect("a time")
}

/// Mental-revert: without the seconds the runtime kept, a client that opens the tab waits a minute
/// for a minute; without the flat graph, the wire into the comp is two, and neither has a reader.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn a_subscriber_is_sent_the_seconds_measured_so_far_then_each_as_it_ends() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_whose_main_comp_holds_one_source();
    engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let sink = engine.a_sink_linked_from_the_source_of_main(&project).await;
    engine
        .a_node_of_main_collapsed_into_sub(&project, &sink)
        .await;
    let project_id = engine.a_comp_started_from_its_graph_document(&project, "main");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let subscribe = json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_live_performance",
                            "params": { "projects": [project_id] } });

    let mut first = served.control_websocket().await;
    first.send(subscribe.clone()).await;
    let begun = the_next_live_performance(&mut first).await;
    assert_eq!(begun["project_id"], json!(project_id));
    assert_eq!(begun["starts_over"], true);
    let wire_list = &begun["wire_lists"][0];
    let counted = wire_list["counted"].as_array().expect("wires");
    assert_eq!(counted.len(), 1, "drawn as two, it runs as one: {begun}");
    assert_eq!(counted[0]["source"]["node"], "source", "{begun}");
    assert_eq!(counted[0]["target"]["node"], "sub/pass-sink", "{begun}");
    assert_eq!(counted[0]["carries"]["type"], "texture", "{begun}");
    let live = engine.the_live_graph_of(&project_id);
    assert_eq!(counted[0]["link"], live["links"][0]["id"], "{live}");
    let second = &begun["seconds"][0];
    assert_eq!(second["wires"]["wire_list"], wire_list["wire_list"]);
    for column in ["sent", "read", "passed_over", "dropped"] {
        assert_eq!(second["wires"][column], json!([0]), "{second}");
    }
    assert_eq!(second["wires"]["age_of_the_last_read_ms"], json!([null]));

    let next = the_next_live_performance(&mut first).await;
    assert_eq!(next["starts_over"], false);
    assert_eq!(next["wire_lists"], json!([]));
    assert_eq!(next["seconds"].as_array().map(Vec::len), Some(1));
    let apart_us = measured_at_us(&next["seconds"][0])
        - measured_at_us(
            begun["seconds"]
                .as_array()
                .and_then(|seconds| seconds.last())
                .expect("one"),
        );
    assert!((500_000..5_000_000).contains(&apart_us), "{apart_us} us");

    first.send(subscribe.clone()).await;
    let asked_again = loop {
        let measured = the_next_live_performance(&mut first).await;
        if measured["starts_over"] == true {
            break measured;
        }
    };
    assert_eq!(asked_again["wire_lists"], begun["wire_lists"]);
    assert_eq!(asked_again["seconds"][0], begun["seconds"][0]);

    let mut second_viewer = served.control_websocket().await;
    second_viewer.send(subscribe).await;
    let so_far = the_next_live_performance(&mut second_viewer).await;
    let seconds = so_far["seconds"].as_array().expect("seconds");
    assert!(
        seconds.contains(&begun["seconds"][0]) && seconds.contains(&next["seconds"][0]),
        "both viewers are sent the seconds measured once: {so_far}"
    );
}

/// A native source run on the project's beat, which times one step and reports one value.
#[streamlib::sdk::node(
    execution = continuous,
    output("out", pin_type = String, flow = Stream)
)]
fn a_test_source_on_the_beat() -> impl FnMut(
    &streamlib::sdk::context::RuntimeContextLimitedAccess<'_>,
) -> streamlib::sdk::error::Result<()> {
    |ctx| {
        let _whole = ctx.timed_block("look around");
        ctx.report_value("people", 3.0);
        Ok(())
    }
}

/// A project whose main comp also runs [`ATestSourceOnTheBeat`], as `beat`.
fn a_project_with_a_node_on_the_beat() -> ProjectWithGraphDocuments {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ATestSourceOnTheBeat::Node>());
    let mut graph = the_graph_of_a_comp_named("main");
    graph["nodes"]
        .as_array_mut()
        .expect("its nodes")
        .push(json!({
            "id": Uuid::new_v4(),
            "name": "beat",
            "type": ATestSourceOnTheBeat::node_class_import_path().as_str(),
        }));
    ProjectWithGraphDocuments::holding(graph)
}

/// Fail-without-fix: a node the runtime runs on each tick is timed with nothing in its code, and
/// one that paces itself is said to have no runs, which is not a count of zero.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn each_node_a_project_runs_is_timed_and_one_that_paces_itself_is_said_to_have_no_runs() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_with_a_node_on_the_beat();
    let project_id = engine.a_comp_started_from_its_graph_document(&project, "main");
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let mut viewer = served.control_websocket().await;
    viewer
        .send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_live_performance",
                     "params": { "projects": [project_id] } }),
        )
        .await;

    let mut node_list = Value::Null;
    let mut step_and_value_list = Value::Null;
    let a_second_the_beat_ran_in = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let measured = the_next_live_performance(&mut viewer).await;
            if let Some(list) = measured["node_lists"]
                .as_array()
                .and_then(|lists| lists.last())
            {
                node_list = list.clone();
            }
            if let Some(list) = measured["step_and_value_lists"]
                .as_array()
                .and_then(|lists| lists.last())
            {
                step_and_value_list = list.clone();
            }
            let second = measured["seconds"]
                .as_array()
                .and_then(|seconds| seconds.last())
                .expect("a second");
            let place_of_the_beat = place_of(&node_list, "beat");
            if second["nodes"]["runs"][place_of_the_beat].as_u64() > Some(1) {
                return second.clone();
            }
        }
    })
    .await
    .expect("the beat runs each tick");
    let steps_and_values = &a_second_the_beat_ran_in["steps_and_values"];
    let a_second_the_beat_ran_in = &a_second_the_beat_ran_in["nodes"];

    let beat = place_of(&node_list, "beat");
    let source = place_of(&node_list, "source");
    assert_eq!(
        a_second_the_beat_ran_in["node_list"],
        node_list["node_list"]
    );
    assert_eq!(node_list["nodes"][beat]["runs"], "on_each_tick_or_message");
    assert_eq!(node_list["nodes"][source]["runs"], "on_its_own");
    let of_the_beat = |column: &str| {
        a_second_the_beat_ran_in[column][beat]
            .as_f64()
            .unwrap_or_else(|| panic!("{column}: {a_second_the_beat_ran_in}"))
    };
    assert!(of_the_beat("median_ms") <= of_the_beat("ninety_ninth_percentile_ms"));
    assert!(of_the_beat("ninety_ninth_percentile_ms") <= of_the_beat("longest_ms"));
    for column in [
        "runs",
        "median_ms",
        "longest_ms",
        "processor_ms",
        "ticks_skipped",
    ] {
        assert_eq!(
            a_second_the_beat_ran_in[column][source],
            Value::Null,
            "{column}: {a_second_the_beat_ran_in}"
        );
    }

    let the_beat_gave =
        |name: &str| json!([{ "node_id": node_list["nodes"][beat]["node_id"], "name": name }]);
    assert_eq!(step_and_value_list["steps"], the_beat_gave("look around"));
    assert_eq!(step_and_value_list["values"], the_beat_gave("people"));
    assert_eq!(
        steps_and_values["step_and_value_list"],
        step_and_value_list["step_and_value_list"]
    );
    assert!(steps_and_values["times"][0].as_u64() > Some(1));
    assert!(steps_and_values["longest_ms"][0].as_f64() <= Some(of_the_beat("longest_ms")));
    assert_eq!(steps_and_values["last_value"], json!([3.0]));
}

fn place_of(node_list: &Value, name: &str) -> usize {
    node_list["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().position(|node| node["node"] == name))
        .unwrap_or_else(|| panic!("{name} is listed: {node_list}"))
}

/// The params of the next `pictures_finished` `subscriber` is sent.
async fn the_next_pictures(
    subscriber: &mut crate::control_json_rpc_adapter::tests::ControlWebSocketMessages,
) -> Value {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = subscriber.next_message().await;
            if message["method"] == "pictures_finished" {
                return message["params"].clone();
            }
        }
    })
    .await
    .expect("a node on the beat finishes a picture each tick")
}

/// Fail-without-fix: what each tick of a project took could be read of a recording alone.
#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn a_subscriber_is_sent_each_picture_a_node_finishes_and_can_read_what_ran_in_its_tick() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_with_a_node_on_the_beat();
    let project_id = engine.a_comp_started_from_its_graph_document(&project, "main");
    let live = engine.the_live_graph_of(&project_id);
    let node = live["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["name"] == "beat")
        .map(|node| node["id"].clone())
        .unwrap_or_else(|| panic!("a node on the beat: {live}"));
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let mut viewer = served.control_websocket().await;
    viewer
        .send(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "subscribe_finished_pictures",
                     "params": { "project_id": project_id, "node": node } }),
        )
        .await;
    let begun = the_next_pictures(&mut viewer).await;
    assert_eq!(begun["starts_over"], true, "{begun}");
    assert_eq!(begun["node"], node);
    assert_eq!(begun["tick_ms"], 16.667, "the default beat's");
    let mut ticks = Vec::new();
    let mut last = begun;
    while ticks.len() < 10 {
        last = the_next_pictures(&mut viewer).await;
        assert_eq!(last["starts_over"], false, "{last}");
        let pictures = &last["pictures"];
        assert_eq!(pictures["while_held"][0], false, "{last}");
        ticks.extend(
            pictures["tick"]
                .as_array()
                .expect("ticks")
                .iter()
                .map(|tick| tick.as_i64().expect("a tick of the beat")),
        );
    }
    assert!(
        ticks.windows(2).all(|pair| pair[0] < pair[1]),
        "each is told once, in order: {ticks:?}"
    );
    viewer
        .send(
            json!({ "jsonrpc": "2.0", "id": 2, "method": "read_project_tick",
                     "params": { "project_id": project_id,
                                 "tick": last["pictures"]["tick"][0],
                                 "beat_epoch": last["pictures"]["beat_epoch"][0] } }),
        )
        .await;
    let ran = loop {
        let message = viewer.next_message().await;
        if message["id"] == 2 {
            break message["result"].clone();
        }
    };
    let ran = ran["nodes"].as_array().unwrap_or_else(|| panic!("{ran}"));
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(ran[0]["node_id"], node);
    assert_eq!(ran[0]["runs"], 1);
    assert!(ran[0]["took_ms"].is_number(), "{ran:?}");

    viewer
        .send(
            json!({ "jsonrpc": "2.0", "id": 3, "method": "set_project_time_held",
                     "params": { "project_id": project_id, "held": true } }),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(30), async {
        while the_next_pictures(&mut viewer).await["pictures"]["while_held"][0] != true {}
    })
    .await
    .expect("a held project's pictures keep coming, marked");
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — a project's start creates the engine's GPU context; run with --features hardware-tests"
)]
async fn the_past_hour_of_a_node_outlives_a_load_and_is_read_by_a_client_that_was_not_watching() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = a_project_with_a_node_on_the_beat();
    let project_id = engine.a_comp_started_from_its_graph_document(&project, "main");
    let live = engine.the_live_graph_of(&project_id);
    let node = live["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["name"] == "beat")
        .map(|node| node["id"].clone())
        .unwrap_or_else(|| panic!("a node on the beat: {live}"));
    let served = crate::control_json_rpc_adapter::tests::ControlServedWithAnMcpClient::over(
        engine.operations_on_the_loaded_projects(),
    )
    .await;
    let read_past_hour = async || {
        served
            .control_call(
                "read_past_hour",
                json!({ "project_id": project_id, "nodes": [node] }),
            )
            .await["result"]
            .clone()
    };
    let place_of_a_whole_point = |read: &Value| {
        read["points"]["seconds_measured"]
            .as_array()
            .unwrap_or_else(|| panic!("{read}"))
            .iter()
            .position(|seconds| *seconds == 10)
    };
    let (read, place) = tokio::time::timeout(Duration::from_secs(90), async {
        loop {
            let read = read_past_hour().await;
            if let Some(place) = place_of_a_whole_point(&read) {
                break (read, place);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("ten whole seconds are measured");
    let did = &read["nodes"][0];
    assert_eq!(did["node_id"], node, "{read}");
    let runs = did["runs"][place].as_u64().expect("runs");
    assert!((10..=700).contains(&runs), "{read}");
    assert!(did["pictures"][place].as_u64() > Some(0), "{read}");
    assert!(did["median_ms"][place].is_number(), "{read}");
    assert!(read["tick_ms"].as_f64() > Some(0.0), "{read}");
    assert_eq!(read["wires"], json!([]));

    engine
        .engine
        .unload_project(&project_id)
        .expect("the project unloads");
    engine.a_comp_started_from_its_graph_document(&project, "main");
    let read_after_it_loaded_again = read_past_hour().await;
    assert_eq!(
        read_after_it_loaded_again["points"]["ended_at_us"][place],
        read["points"]["ended_at_us"][place]
    );
    assert_eq!(
        read_after_it_loaded_again["nodes"][0]["runs"][place], runs,
        "{read_after_it_loaded_again}"
    );
}
