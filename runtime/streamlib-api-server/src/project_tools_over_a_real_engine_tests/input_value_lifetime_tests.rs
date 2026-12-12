// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A live value follows its input's lifetime, over a real engine: a `kept` input's live value is
//! still set after its project closes and the runtime restarts, and a `reset` input's is gone at
//! the close, the input reading its saved value at the next open.

use streamlib_runtime_client_contract::local_api_wire_contract::ControlOperationRefusalOnTheWire;

use super::input_value_set_tests::the_input_named;
use super::*;

/// A native node with a Float input `gain`, whose live value is kept, and a Float input
/// `flash`, whose live value is reset at its project's close.
#[streamlib::sdk::node(
    execution = manual,
    input("gain", delivery_profile = "newest", pin_type = Float),
    input("flash", delivery_profile = "newest", pin_type = Float, lifetime = reset),
)]
pub(super) fn input_lifetime_test_node() {}

fn register_the_input_lifetime_test_node_once() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| NODE_REGISTRY.register::<InputLifetimeTestNode::Node>());
}

const DIMMER_NODE_UUID: &str = "7c7c7c7c-7c7c-4c7c-8c7c-7c7c7c7c7c7c";

/// A project whose stream `main` holds an [`InputLifetimeTestNode`] `dimmer`, by
/// [`DIMMER_NODE_UUID`], whose `flash` is saved at 0.1.
fn a_project_whose_main_comp_holds_a_dimmer() -> ProjectWithGraphDocuments {
    register_the_input_lifetime_test_node_once();
    ProjectWithGraphDocuments::holding(json!({
        "comp": "main",
        "nodes": [
            { "id": DIMMER_NODE_UUID, "name": "dimmer",
              "type": InputLifetimeTestNode::node_class_import_path().as_str(),
              "input_values": { "flash": 0.1 } },
        ],
        "links": [],
    }))
}

impl AnEngineRecordingItsProjectsInATemporaryStateDirectory {
    /// Set `value` live on input `input` of the dimmer of `project`'s stream `main`.
    async fn set_live_on_the_dimmer(
        &self,
        project: &ProjectWithGraphDocuments,
        input: &str,
        value: f64,
    ) -> std::result::Result<Value, Box<ControlOperationRefusalOnTheWire>> {
        self.the_answer_or_the_refusal_of(
            "set_node_input_value",
            json!({ "comp": project.comp_asset_of("main"), "node": DIMMER_NODE_UUID,
                    "input": input, "value": value, "mode": "live" }),
        )
        .await
    }

    /// What input `input` of the dimmer of the stream `project_id` renders: its value and where
    /// it comes from.
    fn what_the_dimmer_reads(&self, project_id: &str, input: &str) -> (Value, Value) {
        let rendered = the_input_named(
            &the_node_named(&self.the_live_graph_of(project_id), "dimmer"),
            input,
        );
        (
            rendered["value"].clone(),
            rendered["value_comes_from"].clone(),
        )
    }

    /// Run `tool_name` on `project` and wait until it is done.
    pub(super) async fn the_project_action_done(
        &self,
        tool_name: &str,
        project: &ProjectWithGraphDocuments,
    ) {
        let finished = the_action_a_tool_queued_once_finished(
            tool_name,
            &self.operations_on_the_loaded_projects(),
            project.path(),
        )
        .await;
        assert_eq!(finished["state"], "done", "{tool_name}: {finished}");
    }
}

/// Live values set on a running stream follow their inputs' lifetimes across its project's close:
/// after a new runtime opens the project, `gain`, kept, reads the live value it held, and
/// `flash`, reset, reads its saved value again.
///
/// Mental-revert: mirroring nothing into the project's store reads `gain` as default after the
/// restart; mirroring every value reads `flash` as live.
#[tokio::test(flavor = "multi_thread")]
async fn a_kept_live_value_survives_a_close_and_a_restart_and_a_reset_one_is_gone() {
    let project = a_project_whose_main_comp_holds_a_dimmer();
    let project_id = project.project_id_of("main");
    {
        let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
        the_run_of_the_project_once_finished(
            &engine.operations_on_the_loaded_projects(),
            project.path(),
        )
        .await;
        for (input, value) in [("gain", 0.7), ("flash", 0.9)] {
            engine
                .set_live_on_the_dimmer(&project, input, value)
                .await
                .unwrap_or_else(|refusal| {
                    panic!("a running stream takes a live {input}: {refusal:?}")
                });
        }
        assert_eq!(
            engine.what_the_dimmer_reads(&project_id, "flash"),
            (json!(0.9), json!("live"))
        );
        engine
            .the_project_action_done("close_project", &project)
            .await;
    }

    let restarted = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    the_run_of_the_project_once_finished(
        &restarted.operations_on_the_loaded_projects(),
        project.path(),
    )
    .await;
    assert_eq!(
        restarted.what_the_dimmer_reads(&project_id, "gain"),
        (json!(0.7), json!("live"))
    );
    assert_eq!(
        restarted.what_the_dimmer_reads(&project_id, "flash"),
        (json!(0.1), json!("saved"))
    );
}

/// A node taken out of a running stream takes its kept live values with it: a new runtime opening
/// the project after an undo puts the node back reads its input as saved.
///
/// Mental-revert: leaving the removed node's keys in the project's store reads `gain` as live
/// after the restart.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_node_takes_its_kept_live_values_with_it() {
    the_dimmer_reads_no_live_gain_after_its_removal_is_undone_and_the_project_reopened().await;
}

/// Set `gain` live on a running dimmer, take the dimmer out, undo, close, and assert a new
/// runtime opening the project reads no live `gain`.
async fn the_dimmer_reads_no_live_gain_after_its_removal_is_undone_and_the_project_reopened() {
    let project = a_project_whose_main_comp_holds_a_dimmer();
    let project_id = project.project_id_of("main");
    {
        let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
        the_run_of_the_project_once_finished(
            &engine.operations_on_the_loaded_projects(),
            project.path(),
        )
        .await;
        engine
            .set_live_on_the_dimmer(&project, "gain", 0.7)
            .await
            .expect("a running stream takes a live gain");
        engine
            .the_answer_or_the_refusal_of(
                "remove_node",
                json!({ "comp": project.comp_asset_of("main"), "node": DIMMER_NODE_UUID,
                        "author": an_agent_named("alice") }),
            )
            .await
            .expect("the dimmer is taken out");
        engine
            .the_answer_or_the_refusal_of(
                "undo",
                json!({ "project_directory": project.path(), "author": an_agent_named("alice") }),
            )
            .await
            .expect("the removal is undone");
        engine
            .the_project_action_done("close_project", &project)
            .await;
    }

    let restarted = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    the_run_of_the_project_once_finished(
        &restarted.operations_on_the_loaded_projects(),
        project.path(),
    )
    .await;
    assert_eq!(
        restarted.what_the_dimmer_reads(&project_id, "gain"),
        (Value::Null, Value::Null)
    );
}

/// The table of a project's store the live values of `kept` inputs are mirrored into.
/// Spelled out, with the `<node>/<input>` keys below, to pin the on-disk format from outside.
const LIVE_INPUT_VALUES_TABLE: streamlib_project_repository::ProjectStoreTableName =
    streamlib_project_repository::ProjectStoreTableName::named("live_input_values");

/// A stream loading its graph holds as live only the values its project's store keeps for an
/// input that still keeps a live value and takes it, and forgets every other one there: one on a
/// `reset` input, one on an input the node does not have, and one its input no longer takes.
///
/// Mental-revert: holding each kept value without its checks reads `flash` as live; dropping the
/// forgetting of a value that no longer fits leaves its key in the store.
#[tokio::test(flavor = "multi_thread")]
async fn a_kept_value_that_no_longer_fits_its_input_is_forgotten_as_the_project_loads() {
    register_the_input_lifetime_test_node_once();
    super::input_value_set_tests::register_the_input_value_test_node_once();
    let mixer = super::input_value_set_tests::MIXER_NODE_UUID;
    let project = ProjectWithGraphDocuments::holding(json!({
        "comp": "main",
        "nodes": [
            { "id": DIMMER_NODE_UUID, "name": "dimmer",
              "type": InputLifetimeTestNode::node_class_import_path().as_str(),
              "input_values": { "flash": 0.1 } },
            { "id": mixer, "name": "mixer",
              "type": super::input_value_test_node::InputValueTestNode::node_class_import_path()
                  .as_str() },
        ],
        "links": [],
    }));
    let project_id = project.project_id_of("main");
    {
        let project_store =
            streamlib_project_repository::ProjectStore::open_in_the_project_at(project.path())
                .expect("the project's store opens");
        for (key, value) in [
            (format!("{DIMMER_NODE_UUID}/flash"), json!(0.9)),
            (format!("{DIMMER_NODE_UUID}/absent"), json!(0.3)),
            (format!("{DIMMER_NODE_UUID}/gain"), json!("loud")),
            (format!("{mixer}/frame_width"), json!(640)),
            (format!("{mixer}/gain"), json!(0.6)),
        ] {
            project_store
                .write(LIVE_INPUT_VALUES_TABLE, &key, &value)
                .expect("the stale value is written");
        }
    }

    {
        let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
        the_run_of_the_project_once_finished(
            &engine.operations_on_the_loaded_projects(),
            project.path(),
        )
        .await;
        let graph = engine.the_live_graph_of(&project_id);
        let reads = |node: &str, input: &str| {
            let rendered = the_input_named(&the_node_named(&graph, node), input);
            (
                rendered["value"].clone(),
                rendered["value_comes_from"].clone(),
            )
        };
        assert_eq!(reads("mixer", "gain"), (json!(0.6), json!("live")));
        assert_eq!(reads("mixer", "frame_width"), (json!(640), json!("live")));
        assert_eq!(reads("dimmer", "flash"), (json!(0.1), json!("saved")));
        assert_eq!(reads("dimmer", "gain"), (Value::Null, Value::Null));
        engine
            .the_project_action_done("close_project", &project)
            .await;
    }

    let project_store =
        streamlib_project_repository::ProjectStore::open_in_the_project_at(project.path())
            .expect("the project's store opens again");
    assert_eq!(
        project_store
            .keys_in(LIVE_INPUT_VALUES_TABLE)
            .expect("the kept values list"),
        [format!("{mixer}/frame_width"), format!("{mixer}/gain")]
    );
}
