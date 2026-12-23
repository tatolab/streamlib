// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper's rewrite of a buffer batches read, let through only once every
//! submission reading it has completed: the engine's refill of a geometry
//! buffer, after the helper's own draws, and the helper's write in place of a
//! tensor storage buffer another process may import, after the batches of
//! every helper binding it, which a batch only reading it does not wait on
//! before its reply; a tensor carrying a completion timeline is let through
//! at once, the helper waiting on that timeline instead. While a helper holds
//! a writable view of such a tensor, a batch of any helper binding it is
//! waited on instead.
//! And the helper's write of a pixel buffer through its own mapping, let
//! through once every submission that copied out of that pixel buffer has
//! completed, so a batch copying out of one is answered at its submit.

use std::sync::MutexGuard;

use super::super::handle_lifecycle::{
    EscalateHandleRegistry, HelperBuffersReadOrWritten, RegisteredHandle,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestOrderAStorageBufferRewrite, EscalateRequestWaitForTheGpuReadsOfAPixelBuffer,
    EscalateStorageBufferRewrite,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::{GpuContext, GpuContextLimitedAccess};
use crate::core::error::{Error, Result};
use crate::core::rhi::{Buffer, GpuQueueSubmissionsSnapshot};

/// What a refill of a geometry buffer waits for, as a refusal of a wait that
/// runs out names it.
const WHAT_A_REFILL_OF_A_GEOMETRY_BUFFER_WAITS_FOR: &str =
    "a refill of a geometry buffer, for the draws reading the helper's geometry buffers";

/// The helper's buffers, held once every submission reading any of its
/// geometry buffers has completed. The first submission found running is
/// waited for with the buffers let go, so the helper's batches go on
/// meanwhile; one submitted during that wait is waited for with the buffers
/// held, so batches arriving after it cannot keep the refill from its turn.
/// Both waits together are bounded, past which the refill is refused by name.
pub(super) fn hold_the_helper_buffers_once_no_submission_reads_their_geometry<'registry>(
    sandbox: &GpuContextLimitedAccess,
    registry: &'registry EscalateHandleRegistry,
) -> Result<MutexGuard<'registry, HelperBuffersReadOrWritten>> {
    let host_gpu_context = sandbox.host_inner();
    let waiting = host_gpu_context.begin_a_wait_on_a_batchs_submission();
    let mut waited_with_the_buffers_let_go = false;
    loop {
        let mut helper_buffers = registry.hold_the_helper_buffers();
        let Some(reading_them) = helper_buffers.submissions_reading_geometry_buffers() else {
            return Ok(helper_buffers);
        };
        if host_gpu_context
            .device()
            .every_queue_submission_in_snapshot_has_completed(&reading_them)?
        {
            helper_buffers.note_the_reads_of_geometry_buffers_completed(&reading_them);
            return Ok(helper_buffers);
        }
        let held_through_the_wait = if waited_with_the_buffers_let_go {
            Some(helper_buffers)
        } else {
            drop(helper_buffers);
            #[cfg(test)]
            registry.count_a_rewrite_waiting_for_a_submission_reading_the_buffers();
            None
        };
        host_gpu_context.wait_for_a_batchs_submission_before(
            &reading_them,
            WHAT_A_REFILL_OF_A_GEOMETRY_BUFFER_WAITS_FOR,
            &waiting,
        )?;
        match held_through_the_wait {
            Some(mut helper_buffers) => {
                helper_buffers.note_the_reads_of_geometry_buffers_completed(&reading_them);
                return Ok(helper_buffers);
            }
            None => waited_with_the_buffers_let_go = true,
        }
    }
}

/// Order a rewrite of the tensor storage buffer the request names, a one-off
/// the helper holds or a frame of a node output pool, as a binding names one:
/// as it begins, note the tensor written outside the engine and answer what
/// the helper waits for before it writes. A tensor carrying a completion
/// timeline is answered at once with the value every batch binding it so far
/// signals on that timeline, which the helper waits for on its import of it;
/// any other once every batch binding it so far, of this helper or another,
/// has completed. As it ends, note
/// it no longer is. Refused by name for a surface that is no such tensor, and
/// for a wait that runs out.
#[tracing::instrument(level = "trace", skip_all, fields(surface_id = %request.surface_id, rewrite = ?request.rewrite))]
pub(in super::super) fn handle_order_a_storage_buffer_rewrite(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestOrderAStorageBufferRewrite,
) -> EscalateResponse {
    match order_a_storage_buffer_rewrite(sandbox, registry, &request) {
        Ok(value_the_helper_waits_for) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: request.surface_id,
            timeline_value: value_the_helper_waits_for.map(|value| value.to_string()),
            ..Default::default()
        }),
        Err(refusal) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("order_a_storage_buffer_rewrite refused: {refusal}"),
        }),
    }
}

/// Order the rewrite `request` names, answering the value on the tensor's
/// completion timeline the helper waits for before it writes, where it waits
/// for one.
fn order_a_storage_buffer_rewrite(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: &EscalateRequestOrderAStorageBufferRewrite,
) -> Result<Option<u64>> {
    let surface_id = &request.surface_id;
    let one_off: Option<Buffer> = registry.read_the_one_off_held_under(surface_id, |held| {
        held.and_then(RegisteredHandle::storage_buffer_another_process_may_import)
            .cloned()
    });
    let tensor = match one_off {
        Some(tensor) => tensor,
        None => {
            let resolved = sandbox
                .host_inner()
                .resolve_buffer_from_the_parent_wide_map_by_surface_id(surface_id)
                .map_err(|unresolved| {
                    Error::Configuration(format!(
                        "surface {surface_id:?} names no tensor this helper acquired: {unresolved}"
                    ))
                })?;
            if !resolved.is_a_tensor_another_process_may_import() {
                return Err(Error::Configuration(format!(
                    "surface {surface_id:?} is a buffer, but no tensor storage buffer another \
                     process may import"
                )));
            }
            resolved
        }
    };
    match (request.rewrite, tensor.completion_timeline()) {
        (EscalateStorageBufferRewrite::Begins, Some(completion_timeline)) => {
            // Read once the rewrite is noted: a batch noted before it holds the
            // timeline from before its submit until it records the value it
            // signals, which this read waits for; one noted after it sees the
            // rewrite and is waited on before its reply.
            note_a_rewrite_begun(sandbox, registry, surface_id, &tensor);
            Ok(completion_timeline.latest_write_having_those_reserved_submitted())
        }
        (EscalateStorageBufferRewrite::Begins, None) => {
            let begun = note_a_rewrite_begun(sandbox, registry, surface_id, &tensor);
            if let Some(binding_it) = begun.batches_binding_the_tensor {
                let waited =
                    wait_for_the_batches_binding(sandbox.host_inner(), &binding_it, || {
                        #[cfg(test)]
                        registry.count_a_rewrite_waiting_for_a_submission_reading_the_buffers();
                    });
                if waited.is_err() && !begun.joins_one_under_way {
                    registry
                        .hold_the_helper_buffers()
                        .note_a_rewrite_outside_the_engine_ended(&tensor);
                }
                waited?;
                tensor
                    .host_inner()
                    .batches_and_rewrites()
                    .note_the_batches_completed(&binding_it);
            }
            Ok(None)
        }
        (EscalateStorageBufferRewrite::Ends, _) => {
            registry
                .hold_the_helper_buffers()
                .note_a_rewrite_outside_the_engine_ended(&tensor);
            Ok(None)
        }
    }
}

/// A rewrite of a tensor as it is noted begun.
struct RewriteBegun {
    /// The batches of any helper binding the tensor that may still run.
    batches_binding_the_tensor: Option<GpuQueueSubmissionsSnapshot>,
    /// Whether the helper already held a writable view of the tensor, whose
    /// rewrite this one's refusal leaves under way.
    joins_one_under_way: bool,
}

/// Note `tensor`, which the helper names by `surface_id`, written outside the
/// engine, first forgetting each such write of a buffer the helper let go of.
fn note_a_rewrite_begun(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    surface_id: &str,
    tensor: &Buffer,
) -> RewriteBegun {
    let mut helper_buffers = registry.hold_the_helper_buffers();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    helper_buffers.forget_the_writes_of_buffers_let_go_of(sandbox.host_inner());
    let joins_one_under_way = helper_buffers.a_rewrite_outside_the_engine_is_under_way(tensor);
    RewriteBegun {
        batches_binding_the_tensor: helper_buffers
            .note_a_rewrite_outside_the_engine_begun(surface_id, tensor),
        joins_one_under_way,
    }
}

/// What a rewrite of a tensor waits for, as a refusal of a wait that runs out
/// names it.
const WHAT_A_REWRITE_OF_A_TENSOR_WAITS_FOR: &str =
    "a rewrite of a tensor storage buffer, for the batches binding it";

/// Return once `binding_it`, the batches of any helper binding a tensor, have
/// completed, calling `goes_to_wait` where one still runs; refused by name for
/// a wait that runs out.
fn wait_for_the_batches_binding(
    host_gpu_context: &GpuContext,
    binding_it: &GpuQueueSubmissionsSnapshot,
    goes_to_wait: impl FnOnce(),
) -> Result<()> {
    if host_gpu_context
        .device()
        .every_queue_submission_in_snapshot_has_completed(binding_it)?
    {
        return Ok(());
    }
    goes_to_wait();
    host_gpu_context.wait_for_a_batchs_submission_before(
        binding_it,
        WHAT_A_REWRITE_OF_A_TENSOR_WAITS_FOR,
        &host_gpu_context.begin_a_wait_on_a_batchs_submission(),
    )
}

/// What a write of a pixel buffer waits for, as a refusal of a wait that runs
/// out names it.
const WHAT_A_WRITE_OF_A_PIXEL_BUFFER_WAITS_FOR: &str =
    "a write of a pixel buffer, for the batches of the helper copying out of it";

/// Answer once every submission of the helper's batches that copied out of
/// the pixel buffer the request names has completed: at once where none of
/// them runs, as for a surface no batch of the helper copied out of. The
/// helper's buffers are let go through the wait, so its batches go on
/// meanwhile. Refused by name for a wait that runs out.
#[tracing::instrument(level = "trace", skip_all, fields(surface_id = %request.surface_id))]
pub(in super::super) fn handle_wait_for_the_gpu_reads_of_a_pixel_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestWaitForTheGpuReadsOfAPixelBuffer,
) -> EscalateResponse {
    match wait_for_the_gpu_reads_of_a_pixel_buffer(sandbox, registry, &request.surface_id) {
        Ok(()) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: request.surface_id,
            ..Default::default()
        }),
        Err(refusal) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("wait_for_the_gpu_reads_of_a_pixel_buffer refused: {refusal}"),
        }),
    }
}

/// Return once every submission of the helper's batches that copied out of
/// the pixel buffer `surface_id` has completed, the helper's buffers let go
/// through the wait; refused by name for a wait that runs out.
pub(in super::super) fn wait_for_the_gpu_reads_of_a_pixel_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    surface_id: &str,
) -> Result<()> {
    let host_gpu_context = sandbox.host_inner();
    let waiting = host_gpu_context.begin_a_wait_on_a_batchs_submission();
    loop {
        let reading_it = {
            let mut helper_buffers = registry.hold_the_helper_buffers();
            let Some(reading_it) = helper_buffers.submissions_reading_the_pixel_buffer(surface_id)
            else {
                return Ok(());
            };
            if host_gpu_context
                .device()
                .every_queue_submission_in_snapshot_has_completed(&reading_it)?
            {
                helper_buffers
                    .note_the_reads_of_the_pixel_buffer_completed(surface_id, &reading_it);
                return Ok(());
            }
            reading_it
        };
        host_gpu_context.wait_for_a_batchs_submission_before(
            &reading_it,
            WHAT_A_WRITE_OF_A_PIXEL_BUFFER_WAITS_FOR,
            &waiting,
        )?;
    }
}
