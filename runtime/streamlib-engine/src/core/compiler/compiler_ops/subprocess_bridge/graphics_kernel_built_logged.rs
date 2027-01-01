// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each graphics kernel a helper asked for and has, logged by its label and how long after it was
//! asked for, so a project's log, and a recording of it, say from when one can be drawn with.

use std::time::Instant;

use super::op_of;
use crate::core::compiler::compiler_ops::subprocess_escalate::{
    ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL, handle_id_of_an_enveloped_ok_response,
};

/// Log that the graphics kernel `request` asked for at `asked_for_at` is ready, where `answer`
/// hands one over. A refused one is its node's to tell.
pub(super) fn log_a_graphics_kernel_that_is_ready(
    request: &serde_json::Value,
    answer: &serde_json::Value,
    asked_for_at: Instant,
) {
    if op_of(request) != ESCALATE_OP_BUILDING_A_GRAPHICS_KERNEL
        || handle_id_of_an_enveloped_ok_response(answer).is_none()
    {
        return;
    }
    let label = request
        .get("label")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let waited_ms = asked_for_at.elapsed().as_millis();
    tracing::info!(
        "The graphics kernel \"{label}\" is ready, {waited_ms} ms after it was asked for"
    );
}
