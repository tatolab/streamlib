// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whose work a thread does: the nodes it was working for, each with the tick
//! of the project's beat its run was on. Each queue submission is logged
//! naming them where the device counts it, one made by a thread that named no
//! node naming none, and a recording of their project holds the submissions,
//! the waits on the graphics card and the shader compiles made for them.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::core::performance_recording::{
    EngineWork, PerformanceRecorderOfOneProject, RecordedRunGraphicsWorkIsFor,
    the_recorded_run_of_the_node_this_thread_runs,
};

/// A node, by its run id, and the tick of the project's beat its run is on;
/// `None` for a run on none, or one whose request does not say.
pub(crate) type NodeOnATickOfTheBeat = (String, Option<i64>);

/// The nodes a thread works for.
#[derive(Default)]
struct NodesAThreadWorksFor {
    nodes: Vec<NodeOnATickOfTheBeat>,
    /// What records their project, while it is recorded.
    recorder: Option<Arc<PerformanceRecorderOfOneProject>>,
    /// The run of each, while their project is recorded.
    recorded_runs: Vec<RecordedRunGraphicsWorkIsFor>,
}

thread_local! {
    static WHOSE_WORK_THIS_THREAD_DOES: RefCell<NodesAThreadWorksFor> =
        RefCell::new(NodesAThreadWorksFor::default());
}

/// The nodes this thread named before, named again once dropped, so work that
/// panics names no node past itself.
struct NamedBefore(NodesAThreadWorksFor);

impl Drop for NamedBefore {
    fn drop(&mut self) {
        let _ = WHOSE_WORK_THIS_THREAD_DOES
            .try_with(|named| named.replace(std::mem::take(&mut self.0)));
    }
}

/// Whether the line of a queue submission is logged.
fn submissions_are_logged() -> bool {
    tracing::enabled!(target: "streamlib::queue_submission", tracing::Level::DEBUG)
}

/// Do `work` on this thread for the nodes `whose_work` answers, in place of
/// those named around it. `recorder` is what records their project while it is
/// recorded; where it is `None`, the one named around it stays. `whose_work` is
/// asked only where either is some or submissions are logged; otherwise the
/// nodes named around it stay. A thread whose locals are being torn down names
/// no node.
pub(crate) fn naming_whose_work_this_thread_submits<Outcome>(
    recorder: Option<&Arc<PerformanceRecorderOfOneProject>>,
    whose_work: impl FnOnce() -> Vec<NodeOnATickOfTheBeat>,
    work: impl FnOnce() -> Outcome,
) -> Outcome {
    let recorder = recorder.cloned().or_else(|| {
        WHOSE_WORK_THIS_THREAD_DOES
            .try_with(|named| named.borrow().recorder.clone())
            .ok()
            .flatten()
    });
    if recorder.is_none() && !submissions_are_logged() {
        return work();
    }
    let nodes = whose_work();
    let recorded_runs = recorder.as_ref().map_or_else(Vec::new, |recorder| {
        nodes
            .iter()
            .filter_map(|(node_run_id, beat_tick)| {
                recorder.recorded_run_graphics_work_is_for(node_run_id, *beat_tick)
            })
            .collect()
    });
    let _named_before = WHOSE_WORK_THIS_THREAD_DOES.try_with(|named| {
        NamedBefore(named.replace(NodesAThreadWorksFor {
            nodes,
            recorder,
            recorded_runs,
        }))
    });
    work()
}

/// The recorded run this thread submits work for: the one it named, or, where
/// it named no node, that of the node it runs. `None` where it named several
/// or runs none, or their project is not recorded.
pub(crate) fn the_one_recorded_run_this_thread_submits_for() -> Option<RecordedRunGraphicsWorkIsFor>
{
    WHOSE_WORK_THIS_THREAD_DOES
        .try_with(|named| {
            let named = named.borrow();
            match (named.nodes.as_slice(), named.recorded_runs.as_slice()) {
                ([], _) => the_recorded_run_of_the_node_this_thread_runs(),
                ([_], [run]) => Some(run.clone()),
                _ => None,
            }
        })
        .ok()
        .flatten()
}

/// Record what `work` answers, done on this thread in the last `elapsed`, for
/// each recorded run it works for: those it named, or, where it named no node,
/// that of the node it runs.
pub(super) fn record_engine_work_of_this_thread(work: impl Fn() -> EngineWork, elapsed: Duration) {
    let _ = WHOSE_WORK_THIS_THREAD_DOES.try_with(|named| {
        let named = named.borrow();
        let of_the_node_it_runs = named
            .nodes
            .is_empty()
            .then(the_recorded_run_of_the_node_this_thread_runs)
            .flatten();
        for run in named.recorded_runs.iter().chain(&of_the_node_it_runs) {
            run.record_engine_work(work(), elapsed);
        }
    });
}

/// Record how many frames of the node this thread works for the graphics card
/// has, one of them just handed over.
pub(crate) fn record_the_frames_in_flight_of_this_threads_node(frames_in_flight: u32) {
    record_engine_work_of_this_thread(
        || EngineWork::FramesInFlight(frames_in_flight),
        Duration::ZERO,
    );
}

/// Run `compile`, which compiles the shader `name` or makes a pipeline of it,
/// recorded for the runs this thread works for.
pub(crate) fn recorded_as_a_shader_compile<Outcome>(
    name: impl Fn() -> String,
    compile: impl FnOnce() -> Outcome,
) -> Outcome {
    let compiling_since = Instant::now();
    let outcome = compile();
    record_engine_work_of_this_thread(
        || EngineWork::ShaderCompile(name()),
        compiling_since.elapsed(),
    );
    outcome
}

/// Record the queue submission this thread made as the device's `number`th,
/// begun `begun_ago`, and log it with the nodes whose work it carries as JSON.
/// The numbers of a device's submissions, on every queue, rise by one, so one
/// missing from a log is a submission the log lacks.
pub(crate) fn note_a_queue_submission(number: usize, begun_ago: Duration) {
    record_engine_work_of_this_thread(|| EngineWork::Submission(number as u64), begun_ago);
    if !submissions_are_logged() {
        return;
    }
    let carries = WHOSE_WORK_THIS_THREAD_DOES
        .try_with(|named| named.borrow().nodes.clone())
        .unwrap_or_default();
    tracing::debug!(
        target: "streamlib::queue_submission",
        number,
        carries = %serde_json::json!(carries),
        "a queue submission is made"
    );
}
