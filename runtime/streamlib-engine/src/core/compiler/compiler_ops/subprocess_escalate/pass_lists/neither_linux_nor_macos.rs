// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::FrameProgramEpochsOfOneNode;
use super::super::escalate_op_unavailable_on_this_platform;
use super::super::handle_lifecycle::EscalateHandleRegistry;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestDeclareFrameProgram;
use crate::core::context::GpuContextLimitedAccess;

pub(in super::super) fn handle_declare_frame_program(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    _frame_program_epochs: &FrameProgramEpochsOfOneNode,
    request_id: String,
    _request: EscalateRequestDeclareFrameProgram,
) -> EscalateResponse {
    escalate_op_unavailable_on_this_platform(request_id, "declare_frame_program")
}
