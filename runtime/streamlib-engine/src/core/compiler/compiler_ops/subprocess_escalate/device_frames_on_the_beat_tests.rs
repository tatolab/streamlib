// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeatSource;

use super::device_frames_on_the_beat::*;
use super::port_stream_facts::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDecideTheBeatTickOfADeviceFrame, EscalateRequestReportTheDeviceFrameWritten,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseBeatTickOfADeviceFrame;
use crate::core::context::{
    DeviceFramesOnTheProjectsBeat, ProjectBeat, ProjectClock, ProjectClockSpec,
};

const THE_CAMERAS_NODE_RUN_ID: &str = "camera-node-run";

fn what_a_helper_placed_camera_reaches() -> (Arc<ProjectClock>, WhatAHelperPlacedNodeReaches) {
    let project_clock = Arc::new(ProjectClock::starting_at(
        ProjectClockSpec::Real {
            beat: ProjectBeat::DEFAULT,
            beat_source: Some(ProjectBeatSource::Node("camera".to_string())),
        },
        0,
    ));
    project_clock.note_the_node_its_beat_source_resolves_to(Some(THE_CAMERAS_NODE_RUN_ID));
    let what_the_node_reaches = WhatAHelperPlacedNodeReaches {
        device_frames_on_the_projects_beat: Some(DeviceFramesOnTheProjectsBeat::of_the_node(
            Arc::clone(&project_clock),
            Some(THE_CAMERAS_NODE_RUN_ID.to_string()),
        )),
        ..Default::default()
    };
    (project_clock, what_the_node_reaches)
}

fn decided(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    sequence: u64,
) -> Option<EscalateResponseBeatTickOfADeviceFrame> {
    match handle_decide_the_beat_tick_of_a_device_frame(
        what_the_node_reaches,
        "r-decide".to_string(),
        EscalateRequestDecideTheBeatTickOfADeviceFrame {
            sequence,
            capture_machine_ns: crate::core::context::machine_monotonic_now_ns(),
            request_id: "r-decide".to_string(),
        },
    ) {
        EscalateResponse::Ok(ok) => ok.beat_tick_of_a_device_frame,
        EscalateResponse::Err(err) => panic!("refused: {}", err.message),
    }
}

fn reported(what_the_node_reaches: &WhatAHelperPlacedNodeReaches, tick_index: i64) -> bool {
    match handle_report_the_device_frame_written(
        what_the_node_reaches,
        "r-report".to_string(),
        EscalateRequestReportTheDeviceFrameWritten {
            tick_index,
            request_id: "r-report".to_string(),
        },
    ) {
        EscalateResponse::Ok(ok) => ok.device_frame_reported == Some(true),
        EscalateResponse::Err(err) => panic!("refused: {}", err.message),
    }
}

/// A helper-placed camera's frames, decided and reported over its bridge, are counted on
/// from the first, one tick each, and each is reported once it says it wrote it.
///
/// Fail-without-fix: answer a helper's ask with no tick, as a node in a helper had no way to
/// drive the beat, and its frames carry none.
#[test]
fn a_helper_placed_cameras_frames_are_written_on_consecutive_ticks_and_reported() {
    let (project_clock, what_the_node_reaches) = what_a_helper_placed_camera_reaches();
    let first = decided(&what_the_node_reaches, 40).expect("the camera drives the beat");
    assert!(reported(&what_the_node_reaches, first.index));
    let second = decided(&what_the_node_reaches, 41).expect("the camera drives the beat");
    assert_eq!(second.index, first.index + 1);
    assert_eq!(second.ticks_skipped, 0);
    let after_a_drop = decided(&what_the_node_reaches, 43).expect("the camera drives the beat");
    assert_eq!(after_a_drop.index, first.index + 3);
    assert_eq!(after_a_drop.ticks_skipped, 1);
    let mut reports = Vec::new();
    project_clock
        .take_the_device_frame_reports_waiting_up_to(std::time::Duration::ZERO, &mut reports);
    assert_eq!(reports.len(), 1, "only the frame said written is reported");
}

/// A helper whose node the beat source does not name is told no tick and reports nothing.
#[test]
fn a_helper_whose_node_is_not_the_beat_source_is_told_no_tick() {
    let (project_clock, _) = what_a_helper_placed_camera_reaches();
    let another = WhatAHelperPlacedNodeReaches {
        device_frames_on_the_projects_beat: Some(DeviceFramesOnTheProjectsBeat::of_the_node(
            project_clock,
            Some("another-node-run".to_string()),
        )),
        ..Default::default()
    };
    assert_eq!(decided(&another, 0), None);
    assert!(!reported(&another, 0));
    assert_eq!(decided(&WhatAHelperPlacedNodeReaches::default(), 0), None);
}
