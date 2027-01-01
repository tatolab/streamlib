// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each graphics kernel the engine built for a helper, logged by its label and how long it took, so
//! a project's log, and a recording of it, say from when a shader built while it runs can be drawn
//! with.

use std::time::Duration;

use super::op_of;
use crate::core::compiler::compiler_ops::subprocess_escalate::{
    ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL, handle_id_of_an_enveloped_ok_response,
};

/// Log that the kernel `request` asks for is ready, `took` after a worker began on it, where the
/// `answer` hands one back. A refused one is its node's to tell.
pub(super) fn log_a_graphics_kernel_built(
    request: &serde_json::Value,
    answer: Option<&serde_json::Value>,
    took: Duration,
) {
    if op_of(request) != ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL
        || answer
            .and_then(handle_id_of_an_enveloped_ok_response)
            .is_none()
    {
        return;
    }
    let label = request
        .get("label")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let took_ms = took.as_millis();
    tracing::info!("The graphics kernel \"{label}\" is ready, built in {took_ms} ms");
}
