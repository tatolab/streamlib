// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A source slow to set up, added in one edit with a node wired from it into a setting, holds up
//! that node alone: later edits are made at once, and the node sets up once, with the value the
//! source wrote, or never when an edit or a stop takes it out first.

use serde_json::{Value, json};
use streamlib_project_repository::CompGraphOperation;
use uuid::Uuid;

use super::*;
use crate::core::graph::GraphNodeWithComponents;
use crate::core::graph::StateComponent;
use crate::core::nodes::NodeState;
use crate::core::runtime::RuntimeOperations;
use crate::core::runtime::a_node_reading_its_settings_at_setup_for_a_test::{
    A_KERNEL_SIZE_IT_IS_NOT_HANDED, THE_SOURCES_OUTPUT, THE_SOURCES_SETTING,
    hold_the_setup_of_each_source, the_node_type_reading_its_settings_at_setup,
    the_node_type_whose_output_a_test_writes, the_settings_each_setup_read,
    write_from_the_source_at_its_setup,
};

/// The longest an edit that waits for no source takes, far under how long the source is held.
const AN_EDIT_IS_MADE_WITHIN: Duration = Duration::from_secs(2);

/// How long a node is watched to see that it does not set up.
const A_NODE_IS_WATCHED_FOR: Duration = Duration::from_millis(300);

struct APlayingProject {
    async_runtime: tokio::runtime::Runtime,
    runner: Arc<Runner>,
    project: Arc<LoadedProjectInThisRuntime>,
    _directory: tempfile::TempDir,
}

/// A wire from the output of the source `from` into setting `setting` of `to`.
fn a_wire(from: Uuid, to: Uuid, setting: &str) -> Value {
    json!({
        "source": {"node": from, "port": THE_SOURCES_OUTPUT},
        "target": {"node": to, "port": setting},
    })
}

fn the_document_node(id: Uuid, is_a_source: bool) -> Value {
    let node_type = if is_a_source {
        the_node_type_whose_output_a_test_writes()
    } else {
        the_node_type_reading_its_settings_at_setup()
    };
    json!({"id": id, "name": format!("n{}", id.simple()), "type": node_type.as_str()})
}

fn add(id: Uuid, is_a_source: bool, wires: &[Value]) -> CompGraphOperation {
    CompGraphOperation::AddNode {
        node: serde_json::from_value(the_document_node(id, is_a_source)).expect("a node"),
        links: serde_json::from_value(json!(wires)).expect("links"),
    }
}

fn remove(id: Uuid, is_a_source: bool, wires: &[Value]) -> CompGraphOperation {
    CompGraphOperation::RemoveNode {
        node: serde_json::from_value(the_document_node(id, is_a_source)).expect("a node"),
        links: serde_json::from_value(json!(wires)).expect("links"),
    }
}

impl APlayingProject {
    fn new() -> Self {
        let directory = a_project_directory_this_test_owns();
        let runner = Runner::new().expect("Runner::new");
        let project = an_empty_project_loaded_into(&runner, directory.path(), "slow-source");
        project.start().expect("the project starts");
        Self {
            async_runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("a tokio runtime builds"),
            runner,
            project,
            _directory: directory,
        }
    }

    /// Make `operations` in one edit, answering how long that took.
    fn edit(&self, operations: Vec<CompGraphOperation>) -> Duration {
        let began = Instant::now();
        let batch = <LoadedProjectInThisRuntime as RuntimeOperations>::open_a_graph_edit_batch(
            Arc::clone(&self.project),
        )
        .expect("the batch opens");
        for operation in operations {
            self.async_runtime
                .block_on(batch.apply_a_comp_graph_operation_live(operation))
                .expect("the edit is made");
        }
        batch.close().expect("the batch stands");
        began.elapsed()
    }

    fn the_state_of(&self, node: Uuid) -> Option<NodeState> {
        self.project.compiler.scope_reading(|graph| {
            graph
                .node_by_uuid(node)?
                .get::<StateComponent>()
                .map(StateComponent::current)
        })
    }

    fn wait_until_it_is(&self, node: Uuid, state: NodeState) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.the_state_of(node) != Some(state) {
            assert!(
                Instant::now() < deadline,
                "{node} is {:?}, not {state}",
                self.the_state_of(node)
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn the_kernel_size_of_each_setup(node: Uuid) -> Vec<Option<Value>> {
    the_settings_each_setup_read(node)
        .iter()
        .map(|settings| settings.get("kernel_size").cloned())
        .collect()
}

/// Mental-revert: waiting for the source inside the edit's commit makes the first edit, and the
/// one after it, as long as the source takes; letting the node set up at once reads no value.
#[test]
#[serial]
fn a_later_edit_is_made_at_once_and_the_wired_node_sets_up_once_with_the_sources_value() {
    let playing = APlayingProject::new();
    let (source, wired, later) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    write_from_the_source_at_its_setup(source, 7);
    let held = hold_the_setup_of_each_source();

    let took = [
        playing.edit(vec![
            add(source, true, &[]),
            add(wired, false, &[a_wire(source, wired, "kernel_size")]),
        ]),
        playing.edit(vec![add(later, false, &[])]),
    ];
    playing.wait_until_it_is(later, NodeState::Running);
    std::thread::sleep(A_NODE_IS_WATCHED_FOR);
    let set_up_before_its_source = the_kernel_size_of_each_setup(wired);
    drop(held);
    playing.wait_until_it_is(wired, NodeState::Running);
    std::thread::sleep(A_NODE_IS_WATCHED_FOR);

    println!("the two edits took {took:?}");
    assert!(
        took.iter().all(|took| *took < AN_EDIT_IS_MADE_WITHIN),
        "{took:?}"
    );
    assert_eq!(set_up_before_its_source, Vec::new());
    assert_eq!(the_kernel_size_of_each_setup(wired), vec![Some(json!(7))]);
    playing.runner.shut_down().expect("the engine shuts down");
}

/// Mental-revert: setting a node up once its source has, whatever its own wires wait on, reads
/// the setting before the middle source wrote it.
#[test]
#[serial]
fn a_node_behind_a_source_that_waits_itself_sets_up_last_and_once() {
    let playing = APlayingProject::new();
    let (first, middle, wired) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    write_from_the_source_at_its_setup(first, 1);
    write_from_the_source_at_its_setup(middle, 2);
    let held = hold_the_setup_of_each_source();
    playing.edit(vec![
        add(first, true, &[]),
        add(middle, true, &[a_wire(first, middle, THE_SOURCES_SETTING)]),
        add(wired, false, &[a_wire(middle, wired, "kernel_size")]),
    ]);
    std::thread::sleep(A_NODE_IS_WATCHED_FOR);
    assert_eq!(the_kernel_size_of_each_setup(wired), Vec::new());
    drop(held);
    playing.wait_until_it_is(wired, NodeState::Running);
    std::thread::sleep(A_NODE_IS_WATCHED_FOR);
    assert_eq!(the_kernel_size_of_each_setup(wired), vec![Some(json!(2))]);
    playing.runner.shut_down().expect("the engine shuts down");
}

/// Mental-revert: waiting only on the sources its own edit adds sets the node up at once, without
/// the value.
#[test]
#[serial]
fn a_node_wired_by_a_later_edit_waits_for_the_source_still_setting_up_too() {
    let playing = APlayingProject::new();
    let (source, wired) = (Uuid::new_v4(), Uuid::new_v4());
    write_from_the_source_at_its_setup(source, 7);
    let held = hold_the_setup_of_each_source();
    playing.edit(vec![add(source, true, &[])]);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(A_NODE_IS_WATCHED_FOR);
            drop(held);
        });
        playing.edit(vec![add(
            wired,
            false,
            &[a_wire(source, wired, "kernel_size")],
        )]);
    });
    playing.wait_until_it_is(wired, NodeState::Running);
    assert_eq!(the_kernel_size_of_each_setup(wired), vec![Some(json!(7))]);
    playing.runner.shut_down().expect("the engine shuts down");
}

/// Mental-revert: refusing the edit that wires them, or letting the node set up all the same,
/// leaves no failure on the node that refused.
#[test]
#[serial]
fn a_node_that_refuses_the_value_its_source_wrote_fails_alone() {
    let playing = APlayingProject::new();
    let (source, wired) = (Uuid::new_v4(), Uuid::new_v4());
    write_from_the_source_at_its_setup(source, A_KERNEL_SIZE_IT_IS_NOT_HANDED);
    let held = hold_the_setup_of_each_source();
    playing.edit(vec![
        add(source, true, &[]),
        add(wired, false, &[a_wire(source, wired, "kernel_size")]),
    ]);
    drop(held);
    playing.wait_until_it_is(wired, NodeState::Error);
    playing.wait_until_it_is(source, NodeState::Running);
    assert_eq!(the_kernel_size_of_each_setup(wired), Vec::new());
    playing.runner.shut_down().expect("the engine shuts down");
}

#[derive(Clone, Copy, Debug)]
enum TheWaitingNodeIsTakenOutBy {
    ItsRemoval,
    AnUndoOfTheEditThatAddedBoth,
    AStopOfTheProject,
}

/// Mental-revert: leaving the node among those waiting lets it set up once its source has, though
/// it is leaving, and holds up what takes it out until then.
#[test]
#[serial]
fn a_waiting_node_taken_out_never_sets_up() {
    for taken_out_by in [
        TheWaitingNodeIsTakenOutBy::ItsRemoval,
        TheWaitingNodeIsTakenOutBy::AnUndoOfTheEditThatAddedBoth,
        TheWaitingNodeIsTakenOutBy::AStopOfTheProject,
    ] {
        let playing = APlayingProject::new();
        let (source, wired, later) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        write_from_the_source_at_its_setup(source, 7);
        let held = hold_the_setup_of_each_source();
        let wire = a_wire(source, wired, "kernel_size");
        playing.edit(vec![
            add(source, true, &[]),
            add(wired, false, std::slice::from_ref(&wire)),
        ]);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(A_NODE_IS_WATCHED_FOR);
                drop(held);
            });
            match taken_out_by {
                TheWaitingNodeIsTakenOutBy::ItsRemoval => {
                    playing.edit(vec![remove(wired, false, std::slice::from_ref(&wire))]);
                }
                TheWaitingNodeIsTakenOutBy::AnUndoOfTheEditThatAddedBoth => {
                    playing.edit(vec![
                        remove(wired, false, std::slice::from_ref(&wire)),
                        remove(source, true, &[]),
                    ]);
                }
                TheWaitingNodeIsTakenOutBy::AStopOfTheProject => {
                    playing.project.stop().expect("the project stops");
                }
            }
        });
        std::thread::sleep(A_NODE_IS_WATCHED_FOR);
        assert_eq!(
            the_kernel_size_of_each_setup(wired),
            Vec::new(),
            "{taken_out_by:?}"
        );
        assert_eq!(playing.the_state_of(wired), None, "{taken_out_by:?}");
        if !matches!(taken_out_by, TheWaitingNodeIsTakenOutBy::AStopOfTheProject) {
            playing.edit(vec![add(later, false, &[])]);
            playing.wait_until_it_is(later, NodeState::Running);
        }
        playing.runner.shut_down().expect("the engine shuts down");
    }
}
