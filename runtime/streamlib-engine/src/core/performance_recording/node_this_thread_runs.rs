// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which node a thread runs, for what it does to be recorded as that node's.

use std::cell::RefCell;
use std::sync::Arc;

use super::finished_graphics_passes::RunGraphicsWorkIsFor;
use super::performance_recorder_of_one_project::{
    PerformanceRecorderOfOneProject, RowOfANodeInRecordings,
};
use super::shader_builds_under_way::ShaderBuildByThisThread;

/// The node a thread runs, or works for.
#[derive(Debug, Clone)]
struct NodeAThreadRuns {
    recorder: Arc<PerformanceRecorderOfOneProject>,
    row: RowOfANodeInRecordings,
}

thread_local! {
    static NODE_THIS_THREAD_RUNS: RefCell<Option<NodeAThreadRuns>> = const { RefCell::new(None) };
}

/// Have `recorder`, its project's, show the lines this thread logs and the graphics work it does
/// from now on, one that runs the node of `row` alone, on that node's rows.
pub(crate) fn this_thread_runs_the_node_of(
    recorder: Arc<PerformanceRecorderOfOneProject>,
    row: RowOfANodeInRecordings,
) {
    let _ = NODE_THIS_THREAD_RUNS
        .try_with(|node| node.replace(Some(NodeAThreadRuns { recorder, row })));
}

/// `work`, made to run as the work of the node the calling thread runs, where it runs one: for a
/// thread that works for that node.
pub(crate) fn for_the_node_this_thread_runs<R>(work: impl FnOnce() -> R) -> impl FnOnce() -> R {
    let node = of_the_node_this_thread_runs(|node| Some(node.clone()));
    move || {
        let ran_before = NODE_THIS_THREAD_RUNS
            .try_with(|this_threads| this_threads.replace(node))
            .ok()
            .flatten();
        let _until_the_work_ends = NodeThisThreadRanBefore(ran_before);
        work()
    }
}

/// Put back as it drops, a panic included.
struct NodeThisThreadRanBefore(Option<NodeAThreadRuns>);

impl Drop for NodeThisThreadRanBefore {
    fn drop(&mut self) {
        let _ = NODE_THIS_THREAD_RUNS.try_with(|node| node.replace(self.0.take()));
    }
}

/// What `asks` answers of the node this thread runs; `None` where it runs none, or its locals are
/// being torn down.
fn of_the_node_this_thread_runs<Answer>(
    asks: impl FnOnce(&NodeAThreadRuns) -> Option<Answer>,
) -> Option<Answer> {
    NODE_THIS_THREAD_RUNS
        .try_with(|node| node.borrow().as_ref().and_then(asks))
        .ok()
        .flatten()
}

/// The row of the node this thread runs, where it runs one.
pub(super) fn row_of_the_node_this_thread_runs() -> Option<RowOfANodeInRecordings> {
    of_the_node_this_thread_runs(|node| Some(node.row))
}

/// This thread begins to build the shader or pipeline `name` for the node it runs, until what this
/// answers drops; `None` where it runs none.
pub(crate) fn a_shader_built_for_the_node_this_thread_runs(
    name: impl FnOnce() -> String,
) -> Option<ShaderBuildByThisThread> {
    of_the_node_this_thread_runs(|node| {
        let run = node
            .recorder
            .run_in_progress_on_this_thread_of_the_node_of(node.row);
        Some(
            node.recorder
                .this_thread_builds_a_shader_for([&run], name()),
        )
    })
}

/// The run in progress of the node this thread runs, or what the thread does between its runs;
/// `None` where it runs none.
pub(crate) fn the_run_of_the_node_this_thread_runs() -> Option<RunGraphicsWorkIsFor> {
    of_the_node_this_thread_runs(|node| {
        Some(
            node.recorder
                .run_in_progress_on_this_thread_of_the_node_of(node.row),
        )
    })
}
