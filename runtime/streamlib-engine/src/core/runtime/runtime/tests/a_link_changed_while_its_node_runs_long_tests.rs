// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A link made or taken out, or a viewer opened, at a node in the middle of a long run, as a
//! shader node compiling its shader is, leaves the graph free for every other read and edit.

use std::sync::atomic::AtomicUsize;

use super::*;
use crate::core::context::RuntimeContextLimitedAccess;
use crate::core::graph::{
    GraphEdgeWithComponents, LinkState, LinkStateComponent, LinkUniqueId, NodeRunId,
};
use crate::core::nodes::{NODE_REGISTRY, NodeSpec};
use crate::core::runtime::RuntimeOperations;
use crate::core::runtime::builds_held_for_a_test::BuildsHeldGate;
use crate::core::{InputLinkPortRef, OutputLinkPortRef};

/// Where each run of the node running long waits while a test holds it.
static THE_LONG_RUN: BuildsHeldGate = BuildsHeldGate::new();

/// How many runs the node running long began.
static RUNS_BEGUN: AtomicUsize = AtomicUsize::new(0);

/// A node whose run lasts as long as a test holds it.
#[crate::node(
    execution = continuous(interval_ms = 5),
    input("read", delivery_profile = "newest", pin_type = String, flow = Stream),
    output("written", pin_type = String, flow = Stream),
)]
pub(crate) fn running_long_while_a_test_holds_it()
-> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    |_ctx| {
        RUNS_BEGUN.fetch_add(1, Ordering::SeqCst);
        THE_LONG_RUN.wait_while_held();
        Ok(())
    }
}

/// How long an edit has to reach the node it wires, which it then waits for.
const AN_EDIT_REACHES_ITS_NODE_WITHIN: Duration = Duration::from_millis(500);

/// The longest a read or an edit of the graph waits for its lock.
const THE_GRAPH_IS_FREE_WITHIN: Duration = Duration::from_secs(1);

/// A playing project of a node running long, `in_a_long_run`, and `beside_it`, another like it
/// of a type that runs nothing.
struct APlayingProjectWithANodeRunningLong {
    runner: Arc<Runner>,
    project: Arc<LoadedProjectInThisRuntime>,
    in_a_long_run: NodeRunId,
    beside_it: NodeRunId,
    _project_directory: tempfile::TempDir,
}

impl APlayingProjectWithANodeRunningLong {
    fn playing() -> Self {
        crate::core::test_support::ensure_test_mocks_registered();
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        REGISTERED.call_once(|| NODE_REGISTRY.register::<RunningLongWhileATestHoldsIt::Node>());
        let project_directory = a_project_directory_this_test_owns();
        let runner = Runner::new().expect("Runner::new");
        let project = an_empty_project_loaded_into(&runner, project_directory.path(), "a-long-run");
        let add = |node_type| {
            project
                .add_node(NodeSpec::new(node_type, serde_json::Value::Null))
                .expect("the node is added")
        };
        let in_a_long_run = add(RunningLongWhileATestHoldsIt::node_class_import_path());
        let beside_it = add(crate::core::test_support::MockNode::node_class_import_path());
        project.start().expect("the project starts");
        project
            .wait_until_every_node_is_running(Duration::from_secs(30))
            .expect("every node runs");
        Self {
            runner,
            project,
            in_a_long_run,
            beside_it,
            _project_directory: project_directory,
        }
    }

    fn connect_out_of_the_node_running_long(&self) -> LinkUniqueId {
        self.project
            .connect(
                OutputLinkPortRef::new(self.in_a_long_run.clone(), "written"),
                InputLinkPortRef::new(self.beside_it.clone(), "in1"),
            )
            .expect("the link out of the node connects")
    }

    fn connect_into_the_node_running_long(&self) -> LinkUniqueId {
        self.project
            .connect(
                OutputLinkPortRef::new(self.beside_it.clone(), "out1"),
                InputLinkPortRef::new(self.in_a_long_run.clone(), "read"),
            )
            .expect("the link into the node connects")
    }

    /// What `edit` answers, made while the node is in a run that ends only once the graph was
    /// found free, or held, with the edit waiting for that run.
    fn made_during_the_long_run<T: Send>(&self, edit: impl FnOnce() -> T + Send) -> T {
        let held = THE_LONG_RUN.hold();
        let begun = RUNS_BEGUN.load(Ordering::SeqCst);
        let begins_by = Instant::now() + A_PROJECT_ENDS_WITHIN;
        while RUNS_BEGUN.load(Ordering::SeqCst) == begun {
            assert!(Instant::now() < begins_by, "the node never ran again");
            std::thread::yield_now();
        }
        let (the_graph_was_free, waited, edited_before_the_run_ended, made) =
            std::thread::scope(|scope| {
                let editing = scope.spawn(edit);
                std::thread::sleep(AN_EDIT_REACHES_ITS_NODE_WITHIN);
                let asked = Instant::now();
                let the_graph_was_free = self
                    .project
                    .compiler
                    .graph_lock()
                    .try_write_for(THE_GRAPH_IS_FREE_WITHIN)
                    .is_some();
                let waited = asked.elapsed();
                let edited_before_the_run_ended = editing.is_finished();
                drop(held);
                let made = editing.join().expect("the edit's thread");
                (
                    the_graph_was_free,
                    waited,
                    edited_before_the_run_ended,
                    made,
                )
            });
        assert!(
            the_graph_was_free,
            "the graph stayed held for {waited:?} while a node it wires ran"
        );
        assert!(
            !edited_before_the_run_ended,
            "the node is wired between its runs, not during one"
        );
        made
    }

    fn state_of_the_link(&self, link_id: &LinkUniqueId) -> Option<LinkState> {
        self.project.compiler.scope_reading(|graph| {
            graph
                .traversal()
                .e(link_id)
                .first()?
                .get::<LinkStateComponent>()
                .map(|state| state.0)
        })
    }
}

/// A link out of a node, and one into it, is made and taken out while the node is in a long run,
/// with the graph free for everything else until that run ends, and each edit stands once it did.
///
/// Mental-revert: wiring the node with the graph's write lock held through the wait for its run
/// holds the graph for the whole second it is asked for.
#[test]
#[serial]
fn a_link_made_or_taken_out_while_its_node_runs_long_leaves_the_graph_free() {
    let playing = APlayingProjectWithANodeRunningLong::playing();

    let link_out =
        playing.made_during_the_long_run(|| playing.connect_out_of_the_node_running_long());
    let link_in = playing.made_during_the_long_run(|| playing.connect_into_the_node_running_long());
    for link_id in [&link_out, &link_in] {
        assert_eq!(playing.state_of_the_link(link_id), Some(LinkState::Wired));
    }
    for link_id in [&link_out, &link_in] {
        playing
            .made_during_the_long_run(|| playing.project.disconnect(link_id))
            .expect("the link disconnects");
        assert_eq!(playing.state_of_the_link(link_id), None);
    }
    playing.runner.shut_down().expect("the engine shuts down");
}

/// A viewer opened on a node in a long run leaves the graph free until that run ends, then opens.
///
/// Mental-revert: opening the port's source side under the graph's write lock holds the graph
/// through the run.
#[test]
#[serial]
fn a_viewer_opened_on_a_node_running_long_leaves_the_graph_free() {
    let playing = APlayingProjectWithANodeRunningLong::playing();
    let node_uuid = playing.project.compiler.scope_reading(|graph| {
        graph
            .traversal()
            .v(&playing.in_a_long_run)
            .first()
            .expect("the node is in the graph")
            .node_uuid
            .to_string()
    });
    let async_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a tokio runtime builds");

    let viewer = playing.made_during_the_long_run(|| {
        async_runtime.block_on(playing.project.open_a_viewer_of_an_output_port(
            node_uuid.clone(),
            "written".into(),
            None,
        ))
    });

    drop(viewer.expect("the viewer opens"));
    playing.runner.shut_down().expect("the engine shuts down");
}
