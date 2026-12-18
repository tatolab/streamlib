// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each request or frame-program tick of a helper whose handling blocked an
//! engine thread on the GPU, logged by the node and the op, so a run's log
//! counts the waits each node's frames cost.

use std::time::Duration;

/// The record each such request or tick logs, which a count of a run's waits
/// searches its log for.
const A_HOST_WAIT_ON_THE_GPU: &str = "host wait on the GPU";

/// The op a frame program's tick is logged under: it comes over the
/// program's own channel, not as a request naming an op.
pub(super) const A_FRAME_PROGRAM_TICK: &str = "frame_program_tick";

/// The op `request` names, as its wire spells it.
pub(super) fn op_of(request: &serde_json::Value) -> &str {
    request
        .get("op")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown")
}

/// Log `waited`, how long handling `op` for the node `node_run_id` blocked an
/// engine thread on the GPU, where it blocked at all.
pub(super) fn log_a_host_wait_on_the_gpu(node_run_id: &str, op: &str, waited: Duration) {
    if waited.is_zero() {
        return;
    }
    tracing::debug!(
        node_run_id,
        op,
        waited_ms = waited.as_secs_f64() * 1000.0,
        "{A_HOST_WAIT_ON_THE_GPU}"
    );
}
