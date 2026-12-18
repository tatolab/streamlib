// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each request of a helper whose handling blocked an engine thread on the
//! GPU, logged by the node and the request's op, so a run's log counts the
//! waits each node's frames cost.

use std::time::Duration;

/// The record each such request logs, which a count of a run's waits
/// searches its log for.
const A_HOST_WAIT_ON_THE_GPU: &str = "host wait on the GPU";

/// Log `waited`, how long handling `request` for the node `node_run_id`
/// blocked on the GPU, where it blocked at all.
pub(super) fn log_a_host_wait_on_the_gpu(
    node_run_id: &str,
    request: &serde_json::Value,
    waited: Duration,
) {
    if waited.is_zero() {
        return;
    }
    tracing::debug!(
        node_run_id,
        op = request
            .get("op")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown"),
        waited_ms = waited.as_secs_f64() * 1000.0,
        "{A_HOST_WAIT_ON_THE_GPU}"
    );
}
