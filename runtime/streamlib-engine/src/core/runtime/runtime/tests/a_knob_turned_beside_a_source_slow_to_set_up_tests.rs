// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A knob of another node turns at once while a source slow to set up does, once a node wired
//! from it into a setting is added with it or after it.

use serde_json::{Value, json};
use streamlib_project_repository::CompGraphOperation;
use uuid::Uuid;

use super::*;
use crate::core::graph::input_values::{InputValueToSetLive, InputValuesSetLive};
use crate::core::nodes::NodeSpec;
use crate::core::runtime::RuntimeOperations;
use crate::core::runtime::a_node_reading_its_settings_at_setup_for_a_test::{
    THE_SOURCES_OUTPUT, hold_the_setup_of_each_source, the_node_type_reading_its_settings_at_setup,
    the_node_type_whose_output_a_test_writes,
};

/// How long the source's setup is held.
const THE_SOURCE_SETS_UP_FOR: Duration = Duration::from_secs(3);

/// The longest a knob beside the slow source takes to turn.
const A_KNOB_TURNS_WITHIN: Duration = Duration::from_secs(1);

/// Whether the node wired from the slow source is added in the edit that adds the source, or in
/// one of its own after it.
#[derive(Clone, Copy, Debug)]
enum TheWiredNodeIsAdded {
    WithItsSource,
    AfterItsSource,
}

fn apply(
    async_runtime: &tokio::runtime::Runtime,
    project: &LoadedProjectInThisRuntime,
    operation: CompGraphOperation,
) {
    async_runtime
        .block_on(project.apply_a_comp_graph_operation_live(operation))
        .expect("the edit is made");
}

fn the_add_of(id: Uuid, name: &str, node_type: &str, source: Option<Uuid>) -> CompGraphOperation {
    CompGraphOperation::AddNode {
        node: serde_json::from_value(json!({"id": id, "name": name, "type": node_type}))
            .expect("a document node"),
        links: source
            .map(|source| {
                serde_json::from_value(json!({
                    "source": {"node": source, "port": THE_SOURCES_OUTPUT},
                    "target": {"node": id, "port": "kernel_size"},
                }))
                .expect("a document link")
            })
            .into_iter()
            .collect(),
    }
}

/// How long a knob turned live on a node, `beside`, took while a source held in its setup, and a
/// node wired from it into a setting, were added.
fn how_long_a_knob_took_beside_a_slow_source(added: TheWiredNodeIsAdded) -> Duration {
    let reader_type = the_node_type_reading_its_settings_at_setup();
    let source_type = the_node_type_whose_output_a_test_writes();
    let async_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a tokio runtime builds");
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "slow-source");
    let beside = Uuid::new_v4();
    project
        .add_node(NodeSpec::new(reader_type.clone(), Value::Null).with_node_uuid(beside))
        .expect("the node beside is added");
    project.start().expect("the project starts");
    project
        .wait_until_every_node_is_running(Duration::from_secs(30))
        .expect("every node runs");

    let (source, wired) = (Uuid::new_v4(), Uuid::new_v4());
    let add_the_source = the_add_of(source, "slow", source_type.as_str(), None);
    let add_the_wired_node = the_add_of(wired, "wired", reader_type.as_str(), Some(source));
    let held = hold_the_setup_of_each_source();
    let took = std::thread::scope(|scope| {
        scope.spawn(|| match added {
            TheWiredNodeIsAdded::WithItsSource => {
                let batch =
                    <LoadedProjectInThisRuntime as RuntimeOperations>::open_a_graph_edit_batch(
                        Arc::clone(&project),
                    )
                    .expect("the batch opens");
                for operation in [add_the_source, add_the_wired_node] {
                    async_runtime
                        .block_on(batch.apply_a_comp_graph_operation_live(operation))
                        .expect("the edit is made");
                }
                batch.close().expect("the batch stands");
            }
            TheWiredNodeIsAdded::AfterItsSource => {
                apply(&async_runtime, &project, add_the_source);
                apply(&async_runtime, &project, add_the_wired_node);
            }
        });
        scope.spawn(|| {
            std::thread::sleep(THE_SOURCE_SETS_UP_FOR);
            drop(held);
        });
        std::thread::sleep(Duration::from_millis(500));

        let turned = Instant::now();
        let set_live = project
            .set_input_values_live(&[InputValueToSetLive {
                node: beside,
                input: "width".to_owned(),
                member: None,
                value: Some(json!(640)),
            }])
            .expect("the knob turns");
        assert!(matches!(set_live, InputValuesSetLive::ApartFromTheGraph(_)));
        turned.elapsed()
    });
    runner.shut_down().expect("the engine shuts down");
    took
}

/// A knob of another node turns at once while a node wired from a source slow to set up is
/// added, in the source's own edit or in one after it.
///
/// Mental-revert: waiting for the source under the graph's write lock holds the knob until the
/// source has set up.
#[test]
#[serial]
fn a_knob_turns_at_once_while_a_node_wired_from_a_slow_source_is_added() {
    for added in [
        TheWiredNodeIsAdded::WithItsSource,
        TheWiredNodeIsAdded::AfterItsSource,
    ] {
        let a_knob_took = how_long_a_knob_took_beside_a_slow_source(added);
        assert!(
            a_knob_took < A_KNOB_TURNS_WITHIN,
            "{added:?}: {a_knob_took:?}"
        );
    }
}
