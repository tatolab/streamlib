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
