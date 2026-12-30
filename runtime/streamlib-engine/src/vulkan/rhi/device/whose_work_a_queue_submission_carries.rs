// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whose work each queue submission carries, logged where the device counts
//! it and shown in a recording of the project: the nodes the submitting thread
//! was working for, each with the tick of the project's beat its run was on. A
//! submission made by a thread that named no node is logged naming none.

use std::cell::RefCell;

/// A node, by its run id, and the tick of the project's beat its run is on;
/// `None` for a run on none, or one whose request does not say.
pub(crate) type NodeOnATickOfTheBeat = (String, Option<i64>);

thread_local! {
    static WHOSE_WORK_THIS_THREAD_SUBMITS: RefCell<Vec<NodeOnATickOfTheBeat>> =
        const { RefCell::new(Vec::new()) };
}

/// The nodes this thread named before, named again once dropped, so work that
/// panics names no node past itself.
struct NamedBefore(Vec<NodeOnATickOfTheBeat>);

impl Drop for NamedBefore {
    fn drop(&mut self) {
        let _ = WHOSE_WORK_THIS_THREAD_SUBMITS
            .try_with(|named| named.replace(std::mem::take(&mut self.0)));
    }
}

/// Whether the line of a queue submission is logged.
fn submissions_are_logged() -> bool {
    tracing::enabled!(target: "streamlib::queue_submission", tracing::Level::DEBUG)
}

/// Who reads the nodes a thread names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhoReadsTheNodesNamed {
    TheSubmissionLogAlone,
    TheSubmissionLogAndARecording,
}

/// Do `work` on this thread, each queue submission it makes carrying the work
/// of the nodes `whose_work` answers, in place of those named around it.
/// `whose_work` is asked only when `who_reads_them` is a recording or
/// submissions are logged; otherwise the nodes named around it stay. A thread
/// whose locals are being torn down names no node.
pub(crate) fn naming_whose_work_this_thread_submits<Outcome>(
    who_reads_them: WhoReadsTheNodesNamed,
    whose_work: impl FnOnce() -> Vec<NodeOnATickOfTheBeat>,
    work: impl FnOnce() -> Outcome,
) -> Outcome {
    if who_reads_them == WhoReadsTheNodesNamed::TheSubmissionLogAlone && !submissions_are_logged() {
        return work();
    }
    let whose_work = whose_work();
    let _named_before =
        WHOSE_WORK_THIS_THREAD_SUBMITS.try_with(|named| NamedBefore(named.replace(whose_work)));
    work()
}

/// The one node this thread submits work for; `None` where it named none, or several.
pub(crate) fn the_one_node_this_thread_submits_for() -> Option<NodeOnATickOfTheBeat> {
    WHOSE_WORK_THIS_THREAD_SUBMITS
        .try_with(|named| match named.borrow().as_slice() {
            [node] => Some(node.clone()),
            _ => None,
        })
        .ok()
        .flatten()
}

/// Log the queue submission this thread made as the device's `number`th, with
/// the nodes whose work it carries as JSON. The numbers of a device's
/// submissions, on every queue, rise by one, so one missing from a log is a
/// submission the log lacks.
pub(crate) fn log_a_queue_submission(number: usize) {
    if !submissions_are_logged() {
        return;
    }
    let carries = WHOSE_WORK_THIS_THREAD_SUBMITS
        .try_with(|named| named.borrow().clone())
        .unwrap_or_default();
    tracing::debug!(
        target: "streamlib::queue_submission",
        number,
        carries = %serde_json::json!(carries),
        "a queue submission is made"
    );
}
