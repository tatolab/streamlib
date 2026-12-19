// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper-placed node whose device frames drive its project's beat: the tick each frame is
//! written on, decided in this process with the clock held, and the frame reported once the
//! helper says it wrote it, so the tick is published only with its frame there to read.

use super::port_stream_facts::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDecideTheBeatTickOfADeviceFrame, EscalateRequestReportTheDeviceFrameWritten,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseBeatTickOfADeviceFrame, EscalateResponseOk,
};

/// The tick the helper's frame is written on, absent unless the node drives the beat.
pub(super) fn handle_decide_the_beat_tick_of_a_device_frame(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    rid: String,
    request: EscalateRequestDecideTheBeatTickOfADeviceFrame,
) -> EscalateResponse {
    let beat_tick_of_a_device_frame = what_the_node_reaches
        .device_frames_on_the_projects_beat
        .as_ref()
        .and_then(|device_frames| {
            device_frames.decide_the_tick_its_helper_writes_a_frame_on(
                request.sequence,
                request.capture_machine_ns,
            )
        })
        .map(|tick| EscalateResponseBeatTickOfADeviceFrame {
            index: tick.index,
            pace_ns: tick.pace_ns,
            dt_ns: tick.dt_ns,
            ticks_skipped: tick.ticks_skipped,
        });
    EscalateResponse::Ok(EscalateResponseOk {
        request_id: rid,
        beat_tick_of_a_device_frame,
        ..Default::default()
    })
}

/// Report the frame the helper wrote on the tick it was told.
pub(super) fn handle_report_the_device_frame_written(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    rid: String,
    request: EscalateRequestReportTheDeviceFrameWritten,
) -> EscalateResponse {
    let device_frame_reported = what_the_node_reaches
        .device_frames_on_the_projects_beat
        .as_ref()
        .is_some_and(|device_frames| {
            device_frames.report_the_frame_its_helper_wrote(request.tick_index)
        });
    EscalateResponse::Ok(EscalateResponseOk {
        request_id: rid,
        device_frame_reported: Some(device_frame_reported),
        ..Default::default()
    })
}
