// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper's rewrite of a buffer its batches read, let through only once
//! every submission that read buffers of its kind has completed: the engine's
//! refill of a geometry buffer, and the helper's own write in place of a
//! tensor storage buffer another process may import, which a batch only
//! reading it no longer waits on before its reply.

use std::sync::MutexGuard;
use std::time::Instant;

use super::super::handle_lifecycle::{
    EscalateHandleRegistry, HelperBuffersRead, HelperBuffersReadOrWritten, RegisteredHandle,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestOrderAStorageBufferRewrite;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::GpuContextLimitedAccess;
use crate::core::error::{Error, Result};
use crate::core::rhi::BufferUsages;

/// The helper's buffers, held once every submission that read buffers of the
/// kind `read` names has completed. The first submission found running is
/// waited for with the buffers let go, so the helper's batches go on
/// meanwhile; one submitted during that wait is waited for with the buffers
/// held, so batches arriving after it cannot keep the rewrite from its turn.
/// Both waits together are bounded, past which the rewrite is refused by
/// name, `what_waited` naming it.
pub(super) fn hold_the_helper_buffers_once_no_submission_reading_them_runs<'registry>(
    sandbox: &GpuContextLimitedAccess,
    registry: &'registry EscalateHandleRegistry,
    read: HelperBuffersRead,
    what_waited: &str,
) -> Result<MutexGuard<'registry, HelperBuffersReadOrWritten>> {
    let host_gpu_context = sandbox.host_inner();
    let waiting_since = Instant::now();
    let mut waited_with_the_buffers_let_go = false;
    loop {
        let mut helper_buffers = registry.hold_the_helper_buffers();
        let Some(reading_them) = helper_buffers.latest_submissions_reading(read) else {
            return Ok(helper_buffers);
        };
        if !host_gpu_context
            .device()
            .every_queue_submission_in_snapshot_has_completed(&reading_them)?
        {
            if !waited_with_the_buffers_let_go {
                drop(helper_buffers);
                #[cfg(test)]
                registry.count_a_rewrite_waiting_for_a_submission_reading_the_buffers();
                host_gpu_context.wait_for_a_batchs_submission_before(
                    &reading_them,
                    what_waited,
                    waiting_since,
                )?;
                waited_with_the_buffers_let_go = true;
                continue;
            }
            host_gpu_context.wait_for_a_batchs_submission_before(
                &reading_them,
                what_waited,
                waiting_since,
            )?;
        }
        helper_buffers.note_every_submission_reading_completed(read);
        return Ok(helper_buffers);
    }
}

/// Answer once every submission of the helper's batches that read a storage
/// buffer another process may import has completed, so the helper may write
/// the tensor storage buffer the request names in place: refused by name for
/// a surface that is no such buffer the helper holds as a one-off, and for a
/// wait that runs out.
#[tracing::instrument(level = "trace", skip_all, fields(surface_id = %request.surface_id))]
pub(in super::super) fn handle_order_a_storage_buffer_rewrite(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestOrderAStorageBufferRewrite,
) -> EscalateResponse {
    match order_a_storage_buffer_rewrite(sandbox, registry, &request.surface_id) {
        Ok(()) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: request.surface_id,
            ..Default::default()
        }),
        Err(refusal) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("order_a_storage_buffer_rewrite refused: {refusal}"),
        }),
    }
}

fn order_a_storage_buffer_rewrite(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    surface_id: &str,
) -> Result<()> {
    registry.read_the_one_off_held_under(surface_id, |held| match held {
        Some(RegisteredHandle::Buffer { buffer })
            if !buffer.usages().contains(BufferUsages::VERTEX)
                && !buffer.usages().contains(BufferUsages::INDEX)
                && buffer.may_cross_a_process() =>
        {
            Ok(())
        }
        _ => Err(Error::Configuration(format!(
            "surface {surface_id:?} is not a tensor storage buffer this helper acquired"
        ))),
    })?;
    drop(
        hold_the_helper_buffers_once_no_submission_reading_them_runs(
            sandbox,
            registry,
            HelperBuffersRead::StorageBuffersAnotherProcessMayImport,
            "a rewrite of a tensor storage buffer, for the batches reading the helper's storage \
         buffers another process may import",
        )?,
    );
    Ok(())
}
