// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture whose memory a helper hands out as a raw handle, ordered after
//! its writes: a raw handle's reader waits on nothing the engine signals.

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestOrderARawHandleExport;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::GpuContextLimitedAccess;

/// Answer once every write submitted to the texture has completed, and have
/// every later batch writing it waited on before it is answered.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn handle_order_a_raw_handle_export(
    sandbox: &GpuContextLimitedAccess,
    request_id: String,
    request: EscalateRequestOrderARawHandleExport,
) -> EscalateResponse {
    match sandbox
        .host_inner()
        .order_a_raw_handle_export_after_every_write(&request.surface_id)
    {
        Ok(()) => EscalateResponse::Ok(EscalateResponseOk {
            request_id,
            handle_id: request.surface_id,
            ..Default::default()
        }),
        Err(failure) => EscalateResponse::Err(EscalateResponseErr {
            request_id,
            message: format!("order_a_raw_handle_export failed: {failure}"),
        }),
    }
}

/// No raw handle is handed out on this platform.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn handle_order_a_raw_handle_export(
    _sandbox: &GpuContextLimitedAccess,
    request_id: String,
    _request: EscalateRequestOrderARawHandleExport,
) -> EscalateResponse {
    super::escalate_op_unavailable_on_this_platform(request_id, "order_a_raw_handle_export")
}
