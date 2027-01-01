// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graph change the runtime compiles itself leaves the async runtime, whose workers also serve
//! the runtime's API, free to run its other tasks however long the compile takes.

use super::*;
use crate::core::compiler::PendingOperation;
use crate::core::pubsub::RuntimeEvent;
use crate::core::runtime::graph_renders_and_commits_counted_for_a_test::commits_begun_of;

/// How long a timer of the async runtime may take to fire before its workers count as held.
const A_TIMER_FIRES_WITHIN: Duration = Duration::from_secs(5);

/// Mental-revert: compiled on the async runtime's one worker, the change held here in its
/// compile holds that worker, and the timer never fires.
#[test]
#[serial]
fn a_timer_fires_while_a_graph_change_takes_long_to_compile() {
    let async_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a tokio runtime builds");
    let project_directory = a_project_directory_this_test_owns();
    let runner = async_runtime
        .block_on(async { Runner::new() })
        .expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "slow-commit");
    project.start().expect("an empty project starts");
    let commits_before = commits_begun_of(project.loaded_project_identity());
    project.compiler.scope(|_graph, transaction| {
        transaction.log(PendingOperation::MakeAFailedNodeAnew(
            "a-node-the-graph-lacks".into(),
        ));
    });

    let holding_the_compile = project.compiler.graph_lock().write();
    project.publish_on_this_projects_topic(RuntimeEvent::GraphDidChange);
    let commit_begins_by = Instant::now() + A_PROJECT_ENDS_WITHIN;
    while commits_begun_of(project.loaded_project_identity()) == commits_before {
        assert!(
            Instant::now() < commit_begins_by,
            "the graph change never began to compile"
        );
        std::thread::yield_now();
    }
    let (the_timer_fired, the_timer_has_fired) = std::sync::mpsc::channel();
    async_runtime.spawn(async move {
        tokio::time::sleep(Duration::from_millis(1)).await;
        let _ = the_timer_fired.send(());
    });
    let fired = the_timer_has_fired.recv_timeout(A_TIMER_FIRES_WITHIN);
    drop(holding_the_compile);
    runner.shut_down().expect("the engine shuts down");

    assert!(
        fired.is_ok(),
        "no timer of the async runtime fired within {A_TIMER_FIRES_WITHIN:?} while a graph \
         change compiled"
    );
}
