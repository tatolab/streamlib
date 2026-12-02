// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The kinds of their own a failed node and a refused start are answered as, served on the
//! control contract: `graph` and `list_streams` answer a node whose frame panicked as
//! `node_panicked`, and `list_streams` answers a start given no GPU context as
//! `gpu_context_not_made`.

use streamlib::sdk::context::RuntimeContextLimitedAccess;

use super::*;

const PANICKING_NODE_UUID: &str = "5a5a5a5a-5a5a-4a5a-8a5a-5a5a5a5a5a5a";

/// How long a node's failure may take to be answered.
const FAILED_WITHIN: Duration = Duration::from_secs(10);

/// A node written as one function whose every frame panics.
#[streamlib::sdk::node(execution = continuous(interval_ms = 5))]
fn a_node_whose_frame_panics() -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    |_ctx| panic!("a frame it could not read")
}

/// A project whose stream `main` holds one [`ANodeWhoseFramePanics`] `panicking`.
fn a_project_whose_one_node_panics_in_its_frame() -> ProjectWithGraphDocuments {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<ANodeWhoseFramePanics::Node>());
    ProjectWithGraphDocuments::holding(json!({
        "stream": "main",
        "nodes": [
            { "id": PANICKING_NODE_UUID, "name": "panicking",
              "type": ANodeWhoseFramePanics::Node::node_class_import_path().as_str() },
        ],
        "links": [],
    }))
}

/// The kinds of the diagnostics `diagnostics`, a JSON array, answers.
fn the_kinds_of(diagnostics: &Value) -> Vec<&str> {
    diagnostics
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|diagnostic| diagnostic["kind"].as_str())
        .collect()
}

/// Mental-revert: a node failure that kept one kind for every cause is served as
/// `node_failed`; a node thread whose panic is not caught leaves the node running, with no
/// diagnostic at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_whose_frame_panics_is_served_as_node_panicked_by_graph_and_list_streams() {
    let engine = AnEngineRecordingItsStreamsInATemporaryStateDirectory::new();
    let project = a_project_whose_one_node_panics_in_its_frame();
    let (stream_id, served) = engine
        .the_stream_main_of_the_project_started_and_served(&project)
        .await;

    let deadline = std::time::Instant::now() + FAILED_WITHIN;
    let listing = loop {
        let listing = the_listing_of(&engine.operations_on_the_loaded_streams(), &stream_id).await;
        if !the_kinds_of(&listing["condition"]["diagnostics"]).is_empty() {
            break listing;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the node is not answered as failed within {FAILED_WITHIN:?}: {listing}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    assert_eq!(
        the_kinds_of(&listing["condition"]["diagnostics"]),
        ["node_panicked"],
        "{listing}"
    );
    assert_eq!(
        listing["state"], "running",
        "the stream plays on: {listing}"
    );
    let graph = served
        .control_call("graph", json!({ "stream": stream_id }))
        .await;
    let node = &graph["result"]["nodes"][0];
    assert_eq!(node["id"], PANICKING_NODE_UUID, "{graph}");
    assert_eq!(
        the_kinds_of(&node["components"]["diagnostics"]),
        ["node_panicked"],
        "{graph}"
    );
    assert!(
        node["components"]["diagnostics"][0]["words"]
            .as_str()
            .is_some_and(|words| words.contains("a frame it could not read")),
        "{graph}"
    );
}

/// Mental-revert: a refused start that kept one kind for every cause is listed as
/// `start_refused`.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_given_no_gpu_context_is_listed_as_gpu_context_not_made() {
    let engine = AnEngineRecordingItsStreamsInATemporaryStateDirectory::new();
    engine
        .engine
        .install_setup_hook(|_| {
            Err(streamlib::sdk::error::Error::Configuration(
                "the GPU setup is refused".into(),
            ))
        })
        .expect("a hook installed before any start is queued");
    let project = ProjectWithGraphDocuments::holding(json!({
        "stream": "main",
        "nodes": [],
        "links": [],
    }));
    let operations_on_the_loaded_streams = engine.operations_on_the_loaded_streams();
    the_run_of_the_project_once_finished(&operations_on_the_loaded_streams, project.path()).await;
    the_project_action_once_finished(
        "start_playback",
        &operations_on_the_loaded_streams,
        project.path(),
    )
    .await;

    let listing = the_listing_of(
        &operations_on_the_loaded_streams,
        &project.stream_id_of("main"),
    )
    .await;

    assert_eq!(listing["state"], "failed", "{listing}");
    assert_eq!(
        the_kinds_of(&listing["condition"]["diagnostics"]),
        ["gpu_context_not_made"],
        "{listing}"
    );
    assert!(
        listing["condition"]["diagnostics"][0]["words"]
            .as_str()
            .is_some_and(|words| words.contains("the GPU setup is refused")),
        "{listing}"
    );
}
