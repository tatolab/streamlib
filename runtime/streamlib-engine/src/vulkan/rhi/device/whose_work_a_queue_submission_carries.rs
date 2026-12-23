// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whose work each queue submission carries, logged where the device counts
//! it: the nodes the submitting thread was working for, each with the tick of
//! the project's beat its run was on. A submission made by a thread that
//! named no node is logged naming none.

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
        WHOSE_WORK_THIS_THREAD_SUBMITS.set(std::mem::take(&mut self.0));
    }
}

/// Do `work` on this thread, each queue submission it makes logged as carrying
/// the work of the nodes `whose_work` answers, in place of those named around
/// it. `whose_work` is asked only while submissions are logged.
pub(crate) fn naming_whose_work_this_thread_submits<Outcome>(
    whose_work: impl FnOnce() -> Vec<NodeOnATickOfTheBeat>,
    work: impl FnOnce() -> Outcome,
) -> Outcome {
    if !tracing::enabled!(target: "streamlib::queue_submission", tracing::Level::DEBUG) {
        return work();
    }
    let _named_before = NamedBefore(WHOSE_WORK_THIS_THREAD_SUBMITS.replace(whose_work()));
    work()
}

/// Log a queue submission this thread made, with the nodes whose work it
/// carries as JSON. Called holding the queue's lock, so the lines of one
/// queue's submissions are in the order they were made in.
pub(crate) fn log_a_queue_submission() {
    WHOSE_WORK_THIS_THREAD_SUBMITS.with_borrow(|carries| {
        tracing::debug!(
            target: "streamlib::queue_submission",
            carries = %serde_json::json!(carries),
            "a queue submission is made"
        );
    });
}
