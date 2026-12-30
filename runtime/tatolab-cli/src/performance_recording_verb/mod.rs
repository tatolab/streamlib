// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab record`: an open project recorded for some seconds by the machine's runtime, and the
//! file it saved printed.

use std::time::Duration;

use serde_json::json;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    StartRecordingToolResult, StopRecordingToolResult,
};

use crate::TatolabCommandFailure;
use crate::local_api_mcp_tool_client::ONE_SHOT_VERB_TOOL_CALL_TIMEOUT;
use crate::project_actions_on_the_runtime::call_one_tool_reading_its_result;
use crate::project_argument_resolution_through_the_listing::project_id_the_project_argument_names_on_the_running_runtime;
use crate::verb_standard_output::write_verb_standard_output;

/// `tatolab record [PROJECT] --seconds SECONDS`: record the project for `seconds`, wait for as
/// long, and print where the runtime saved the recording and what it holds.
pub(crate) fn record_an_open_project(
    project_argument: Option<&str>,
    seconds: u32,
) -> Result<u8, TatolabCommandFailure> {
    let project = project_id_the_project_argument_names_on_the_running_runtime(project_argument)?;
    let started: StartRecordingToolResult = call_one_tool_reading_its_result(
        "start_recording",
        json_object(json!({ "project_id": project, "seconds": seconds })),
        ONE_SHOT_VERB_TOOL_CALL_TIMEOUT,
    )?;
    write_verb_standard_output(&format!(
        "Recording {} for {seconds} seconds.\n",
        started.project_id
    ))?;
    std::thread::sleep(Duration::from_secs(seconds.into()));
    let saved: StopRecordingToolResult = call_one_tool_reading_its_result(
        "stop_recording",
        json_object(json!({ "recording_id": started.recording_id })),
        ONE_SHOT_VERB_TOOL_CALL_TIMEOUT,
    )?;
    write_verb_standard_output(&rendered_saved_recording_lines(&saved))
}

fn json_object(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match value {
        serde_json::Value::Object(object) => object,
        _ => serde_json::Map::new(),
    }
}

fn rendered_saved_recording_lines(saved: &StopRecordingToolResult) -> String {
    format!(
        "Saved {}\n{:.1} seconds, {} events, {} lost. Open it at https://ui.perfetto.dev\n",
        saved.path.display(),
        saved.recorded_for_ms as f64 / 1000.0,
        saved.events_recorded,
        saved.events_lost
    )
}

#[cfg(test)]
mod tests {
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
}
