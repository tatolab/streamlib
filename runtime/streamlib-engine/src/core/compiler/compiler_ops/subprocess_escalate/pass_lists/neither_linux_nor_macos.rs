// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::escalate_op_unavailable_on_this_platform;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestRunPasses;
use crate::core::context::GpuContextLimitedAccess;

pub(in super::super) fn handle_run_passes(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestRunPasses,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "run_passes")
}
