// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab record`: an open project recorded for some seconds by the machine's runtime, and the
//! file it saved printed.

use std::time::{Duration, Instant};

use streamlib_runtime_client_contract::local_api_wire_contract::{
    StartRecordingToolResult, StopRecordingToolResult,
};

use crate::TatolabCommandFailure;
use crate::local_api_mcp_tool_client::ONE_SHOT_VERB_TOOL_CALL_TIMEOUT;
use crate::project_actions_on_the_runtime::{
    call_one_tool_reading_its_result, project_tool_arguments,
};
use crate::project_argument_resolution_through_the_listing::project_id_the_project_argument_names_on_the_running_runtime;
use crate::saved_recordings_verb::every_recording;
use crate::verb_standard_output::{
    standard_output_closed_or_failed, write_and_flush_verb_standard_output,
    write_verb_standard_error, write_verb_standard_output,
};

const BETWEEN_TWO_LOOKS_AT_WHETHER_IT_ENDED: Duration = Duration::from_secs(2);

/// What `tatolab record` asks the runtime to count of the graphics card's work.
#[derive(Debug, clap::Args)]
pub(crate) struct GraphicsWorkToAskFor {
    /// Count what the graphics card does in each pass too, such as the triangles drawn and how
    /// often its shaders ran, which slows the card a little.
    #[arg(long = "count-graphics-work")]
    count_graphics_work: bool,
    /// Count each mesh of a pass by itself as well, which `tatolab recordings meshes` prints,
    /// for the passes of a node that names its meshes. It slows the card much more: take times
    /// from another recording.
    #[arg(long = "count-each-mesh")]
    count_each_mesh: bool,
    /// Add up the numbers the pixel shaders of a pass tell as well, which `tatolab recordings
    /// shader-numbers` prints, as how many lights a pixel worked out. It slows the card more:
    /// take times from another recording. The first time, shaders are built for it as the project
    /// runs, and each is counted only once it is: record again if any is missing.
    #[arg(long = "count-shader-numbers")]
    count_shader_numbers: bool,
}

/// `tatolab record [PROJECT] --seconds SECONDS`: record the project for `seconds`, counting `count`,
/// wait for as long, and print where the runtime saved the recording and what it holds.
pub(crate) fn record_an_open_project(
    project_argument: Option<&str>,
    seconds: u32,
    count: GraphicsWorkToAskFor,
) -> Result<u8, TatolabCommandFailure> {
    let project = project_id_the_project_argument_names_on_the_running_runtime(project_argument)?;
    let mut start_arguments = project_tool_arguments(&project);
    start_arguments.insert("seconds".to_owned(), seconds.into());
    let asked_for = [
        ("count_graphics_work", count.count_graphics_work),
        ("count_each_mesh", count.count_each_mesh),
        ("count_shader_numbers", count.count_shader_numbers),
    ];
    for (argument, _) in asked_for.iter().filter(|(_, asked)| *asked) {
        start_arguments.insert((*argument).to_owned(), true.into());
    }
    let started: StartRecordingToolResult = call_one_tool_reading_its_result(
        "start_recording",
        start_arguments,
        ONE_SHOT_VERB_TOOL_CALL_TIMEOUT,
    )?;
    if let Err(write_failure) = write_and_flush_verb_standard_output(&format!(
        "Recording {} for {seconds} seconds into {}\n",
        started.project_id,
        started.path.display()
    )) {
        return standard_output_closed_or_failed(write_failure);
    }
    if asked_for.iter().any(|(_, asked)| *asked) && !started.counts_graphics_work {
        write_verb_standard_error(
            "The recording counts no graphics work: the card does not count it, or no project has \
             started on the card yet.\n",
        );
    } else if count.count_shader_numbers && !started.counts_shader_numbers {
        write_verb_standard_error(
            "The recording counts no numbers its shaders tell: the card's pixel shaders can't \
             write them down.\n",
        );
    }
    wait_until_it_ends_or_was_recorded_for(
        &started.recording_id,
        Duration::from_secs(seconds.into()),
    )?;
    let saved: StopRecordingToolResult = call_one_tool_reading_its_result(
        "stop_recording",
        serde_json::Map::from_iter([("recording_id".to_owned(), started.recording_id.into())]),
        ONE_SHOT_VERB_TOOL_CALL_TIMEOUT,
    )?;
    write_verb_standard_output(&rendered_saved_recording_lines(&saved))
}

/// Wait for `longest`, or less for a recording the runtime ends before, as its disk fills up.
fn wait_until_it_ends_or_was_recorded_for(
    recording_id: &str,
    longest: Duration,
) -> Result<(), TatolabCommandFailure> {
    let began_waiting_at = Instant::now();
    loop {
        let left = longest.saturating_sub(began_waiting_at.elapsed());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(BETWEEN_TWO_LOOKS_AT_WHETHER_IT_ENDED));
        let has_ended = every_recording()?
            .recordings
            .iter()
            .any(|recording| recording.recording_id == recording_id && recording.ended.is_some());
        if has_ended {
            return Ok(());
        }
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
mod tests;
