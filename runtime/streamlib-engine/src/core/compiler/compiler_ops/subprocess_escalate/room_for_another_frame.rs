// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper process's wait for its node to be under its project's budget of
//! frames in flight, made before the node prepares its next frame.

use std::time::Duration;

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestWaitForRoomForAnotherFrame;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::GpuContextLimitedAccess;

use super::EscalateHandleRegistry;

/// The longest a helper is kept from its next frame and its lifecycle
/// commands: past it the frame is prepared whatever the GPU still runs.
const LONGEST_WAIT_FOR_ROOM: Duration = Duration::from_millis(100);

/// Wait until the helper's node may have another frame admitted, or
/// [`LONGEST_WAIT_FOR_ROOM`] passes, answering either way.
pub(super) fn handle_wait_for_room_for_another_frame(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    request: EscalateRequestWaitForRoomForAnotherFrame,
) -> EscalateResponse {
    let EscalateRequestWaitForRoomForAnotherFrame { request_id: _ } = request;
    // Let go of before the wait, which the helper's other requests go on beside.
    let counted = registry
        .pass_lists_of_the_helper()
        .frames_counted_and_the_depth_of_the_latest();
    let gpu = sandbox.host_inner();
    let waited = counted.map_or(Ok(()), |(frames, depth_in_its_tick)| {
        gpu.graphics_frames_in_flight_budget()
            .wait_until_another_frame_may_run(
                gpu,
                &frames,
                depth_in_its_tick,
                LONGEST_WAIT_FOR_ROOM,
            )
    });
    match waited {
        Ok(()) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: String::new(),
            ..Default::default()
        }),
        Err(failure) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("waiting for room for another frame failed: {failure}"),
        }),
    }
}
