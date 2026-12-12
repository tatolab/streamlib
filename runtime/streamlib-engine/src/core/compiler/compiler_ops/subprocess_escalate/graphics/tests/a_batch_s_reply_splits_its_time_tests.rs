// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch's reply, as the bridge answers a helper, says where the engine's time on it went: its
//! decode, its resolution, its recording, its wait on the GPU and the GPU's execution, and its
//! whole handling, so the helper can tell the engine's time from the wire's.

use super::graphics_draw_batch_tests::seed;
use super::graphics_draw_rendering_and_synchronization_tests::{
    registered_draw_source_and_target, sampled_pass_draw_req,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::{
    ESCALATE_REQUEST_RPC, process_bridge_message,
};

/// How far the host's clock and the GPU's timestamps may disagree over one batch.
const THE_TWO_CLOCKS_RESOLUTION_MS: f64 = 0.01;

#[test]
fn a_batch_s_reply_says_how_long_the_engine_took_on_each_part_of_it() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let inverting = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("split-invert", INVERT_SAMPLED_INPUT_FRAGMENT_SLANG),
    )
    .handle_id;
    let (source, _target) =
        registered_draw_source_and_target(&sandbox, "split-source", "split-target");
    seed(&sandbox, source.texture(), "split-source");
    let mut request = serde_json::to_value(batch_of(
        "split-batch",
        vec![sampled_pass_draw_req(
            "",
            &inverting,
            "split-source",
            "split-target",
        )],
    ))
    .expect("the request encodes");
    request["rpc"] = ESCALATE_REQUEST_RPC.into();

    let reply = process_bridge_message(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        &request,
    )
    .expect("a batch is answered");

    assert_eq!(reply["result"], "ok", "{reply}");
    let milliseconds = |field: &str| {
        reply[field]
            .as_f64()
            .unwrap_or_else(|| panic!("the reply carries {field}: {reply}"))
    };
    let parts_of_the_handling = [
        "parent_decode_ms",
        "binding_resolution_ms",
        "cpu_ms_through_the_submit",
        "gpu_wait_ms",
    ];
    // Host clocks: a paused test thread may stretch them, so no upper bound.
    for field in parts_of_the_handling.iter().chain(&["parent_handled_ms"]) {
        let ms = milliseconds(field);
        assert!(ms.is_finite() && ms >= 0.0, "{field}: {ms} ms");
    }
    let parts: f64 = parts_of_the_handling.into_iter().map(milliseconds).sum();
    assert!(
        milliseconds("parent_handled_ms") >= parts,
        "the whole handling holds its parts: {reply}"
    );
    // A queue that writes no timestamps times no draw and leaves the GPU's execution out. The wait
    // is timed from before the submit, so all of the GPU's execution falls inside it, to within the
    // two clocks' resolution.
    if reply["gpu_time_of_each_draw_ms"].is_array() {
        let execution = milliseconds("gpu_execution_ms");
        assert!(execution.is_finite() && execution >= 0.0, "{reply}");
        assert!(
            milliseconds("gpu_wait_ms") + THE_TWO_CLOCKS_RESOLUTION_MS >= execution,
            "the GPU's execution falls inside the wait: {reply}"
        );
    } else {
        assert!(reply["gpu_execution_ms"].is_null(), "{reply}");
    }
}
