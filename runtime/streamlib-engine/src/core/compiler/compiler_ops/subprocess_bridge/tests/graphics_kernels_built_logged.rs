// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a project's log says of the graphics kernels a helper asks for, as the worker answering
//! each request logs it.

use std::time::Instant;

use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::subprocess_bridge_reader_and_escalate_workers::{
    AnAnswerMadeAfterTheGiveUp, QueuedEscalateRequest, answer_each_queued_request_in_order,
};
use crate::core::test_support::CapturedTracingEvents;

/// How long the request had waited in the queue when the worker took it off.
const WAITED_IN_THE_QUEUE: Duration = Duration::from_secs(60);

/// The lines a worker logs answering one queued request of `op`, labeled `paint`, with `result`.
fn logged_answering(op: &str, result: &'static str) -> Vec<String> {
    let (parent_end, _helper_end) = HelperProcessStream::pair().expect("socketpair");
    let parent_side =
        ParentSideOfOneSubprocessBridgeSharedByItsThreads::over(parent_end, "p-paint".to_string())
            .expect("the parent's side");
    let dispatch: EscalateRequestDispatch = Arc::new(move |_request| {
        Some(serde_json::json!({
            "rpc": "escalate_response",
            "request_id": "r",
            "result": result,
            "handle_id": "kernel-1",
        }))
    });
    let queued = QueuedEscalateRequest {
        request: serde_json::json!({ "op": op, "request_id": "r", "label": "paint" }),
        bytes: 64,
        asked_for_at: Instant::now()
            .checked_sub(WAITED_IN_THE_QUEUE)
            .expect("the machine has been up for a minute"),
    };
    let ((), logged) = CapturedTracingEvents::infos_captured_while(|| {
        answer_each_queued_request_in_order(
            "kernel build worker",
            [queued],
            &parent_side,
            &dispatch,
            AnAnswerMadeAfterTheGiveUp::ReleasesACountedKernelItRegistered,
        );
    });
    logged
}

/// Fail-without-fix: time the build alone and the line leaves out the wait for a free worker.
#[test]
fn a_graphics_kernel_is_logged_with_its_label_and_how_long_after_it_was_asked_for() {
    let logged = logged_answering(ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL, "ok");
    assert_eq!(logged.len(), 1, "{logged:?}");
    let (_, after) = logged[0]
        .split_once("The graphics kernel \"paint\" is ready, ")
        .expect("the line names the kernel");
    let waited_ms: u128 = after
        .split(' ')
        .next()
        .and_then(|number| number.parse().ok())
        .expect("the line says how many ms");
    assert!(waited_ms >= WAITED_IN_THE_QUEUE.as_millis(), "{logged:?}");
}

#[test]
fn a_graphics_kernel_refused_and_any_other_request_log_nothing() {
    for (op, result) in [
        (ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL, "err"),
        (ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL, "ok"),
        ("release_handle", "ok"),
    ] {
        assert_eq!(logged_answering(op, result), Vec::<String>::new(), "{op}");
    }
}
