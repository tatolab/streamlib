// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a project's log says of the graphics kernels the engine builds for a helper.

use super::*;
use crate::core::test_support::CapturedTracingEvents;

/// The lines logged for a request of `op` labeled `paint`, answered with `result`, that took 1.5 s.
fn logged_for(op: &str, result: &str) -> Vec<String> {
    let request = serde_json::json!({ "op": op, "request_id": "r", "label": "paint" });
    let answer = serde_json::json!({
        "rpc": "escalate_response",
        "request_id": "r",
        "result": result,
        "handle_id": "kernel-1",
    });
    let ((), logged) = CapturedTracingEvents::infos_captured_while(|| {
        log_a_graphics_kernel_built(&request, Some(&answer), Duration::from_millis(1_500));
    });
    logged
}

#[test]
fn a_graphics_kernel_built_is_logged_with_its_label_and_how_long_it_took() {
    let logged = logged_for(ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL, "ok");
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(
        logged[0].contains("The graphics kernel \"paint\" is ready, built in 1500 ms"),
        "{logged:?}"
    );
}

#[test]
fn a_graphics_kernel_refused_and_any_other_request_log_nothing() {
    for (op, result) in [
        (ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL, "err"),
        (ESCALATE_OP_BUILDING_A_COMPUTE_KERNEL, "ok"),
        ("release_handle", "ok"),
    ] {
        assert_eq!(logged_for(op, result), Vec::<String>::new(), "{op}");
    }
}
