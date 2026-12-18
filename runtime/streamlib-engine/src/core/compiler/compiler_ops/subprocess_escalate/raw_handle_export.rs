// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture or pixel buffer whose memory a helper hands out as a raw handle,
//! ordered against the GPU's use of it, as [`handle_order_a_raw_handle_export`]
//! states.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::graphics::wait_for_the_gpu_reads_of_a_pixel_buffer;
use super::handle_lifecycle::EscalateHandleRegistry;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestOrderARawHandleExport;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::GpuContextLimitedAccess;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::error::Result;

/// Order a raw-handle export before the helper hands the handle out: a raw
/// handle's reader or writer waits on nothing the engine signals.
///
/// - A texture's export is answered once every write submitted to it has
///   completed, and every later batch writing it is waited on before its
///   reply.
/// - A pixel buffer's export is answered once every list of the helper that
///   copied out of it has completed, and every later list of the helper
///   copying out of it is waited on before its reply, until the helper lets
///   go of the pixel buffer. Lists of other helpers are not ordered.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn handle_order_a_raw_handle_export(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request_id: String,
    request: EscalateRequestOrderARawHandleExport,
) -> EscalateResponse {
    let ordered = if request.of_a_pixel_buffer {
        order_a_pixel_buffers_raw_handle_export_after_every_copy_out_of_it(
            sandbox,
            registry,
            &request.surface_id,
        )
    } else {
        sandbox
            .host_inner()
            .order_a_raw_handle_export_after_every_write(&request.surface_id)
    };
    match ordered {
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

/// Note the pixel buffer `surface_id` names handed out as a raw handle, by its
/// surface id alone, then wait for every list of the helper that copied out
/// of it. Noted under the helper's buffers, which a list copying out of a
/// pixel buffer holds from its check of the note through the recording of its
/// reads: each such list either sees the note and is waited on before its
/// reply, or recorded its reads first, which the wait then waits for.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn order_a_pixel_buffers_raw_handle_export_after_every_copy_out_of_it(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    surface_id: &str,
) -> Result<()> {
    {
        let mut helper_buffers = registry.hold_the_helper_buffers();
        helper_buffers.forget_the_writes_of_buffers_let_go_of(sandbox.host_inner());
        helper_buffers.note_a_pixel_buffer_handed_out_as_a_raw_handle(surface_id);
    }
    wait_for_the_gpu_reads_of_a_pixel_buffer(sandbox, registry, surface_id)
}

/// No raw handle is handed out on this platform.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn handle_order_a_raw_handle_export(
    _sandbox: &GpuContextLimitedAccess,
    _registry: &EscalateHandleRegistry,
    request_id: String,
    _request: EscalateRequestOrderARawHandleExport,
) -> EscalateResponse {
    super::escalate_op_unavailable_on_this_platform(request_id, "order_a_raw_handle_export")
}
