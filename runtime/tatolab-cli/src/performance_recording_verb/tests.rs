// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use streamlib_runtime_client_contract::local_api_wire_contract::WhyARecordingEndedOnTheWire;

use super::*;

#[test]
fn a_saved_recording_prints_its_file_and_how_many_events_it_lost() {
    let saved = StopRecordingToolResult {
        recording_id: "show-1".to_owned(),
        project_id: "show".to_owned(),
        path: PathBuf::from("/state/recordings/show-1.pftrace"),
        recorded_for_ms: 5012,
        events_recorded: 602,
        events_lost: 3,
        ended_because: WhyARecordingEndedOnTheWire::Stopped,
    };
    assert_eq!(
        rendered_saved_recording_lines(&saved),
        "Saved /state/recordings/show-1.pftrace\n5.0 seconds, 602 events, 3 lost. Open it at \
         https://ui.perfetto.dev\n"
    );
}
