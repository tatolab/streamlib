// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The lines of the project's log that were written on a part of a saved recording.

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, ListRecordedLogLinesToolResult, RecordedLogLine,
};
use streamlib_runtime_client_contract::runtime_log_event::LogLevel;

use super::SavedPerformanceRecordings;
use super::questions_of_a_saved_recording::how_many_rows_to_answer;
use super::recording_read_into_memory::RecordingInMemory;
use super::stretch_of_a_saved_recording::PartOfARecording;
use crate::core::Result;

impl SavedPerformanceRecordings {
    /// The first `at_most` lines of the project's log written on the part `from_ns` to `to_ns` of
    /// the recording `recording_id`, all of it for `None`, in the order they were.
    pub fn log_lines_recorded(
        &self,
        recording_id: &str,
        from_ns: Option<u64>,
        to_ns: Option<u64>,
        at_most: Option<u32>,
    ) -> Result<ListRecordedLogLinesToolResult> {
        let at_most = how_many_rows_to_answer(at_most)?;
        let recording = self.recording_in_memory(recording_id)?;
        let part = PartOfARecording::of(&recording, from_ns, to_ns)?;
        Ok(log_lines_in(&recording, part, at_most))
    }
}

fn log_lines_in(
    recording: &RecordingInMemory,
    part: PartOfARecording,
    at_most: usize,
) -> ListRecordedLogLinesToolResult {
    let mut lines: Vec<_> = (0..)
        .zip(&recording.rows)
        .filter(|(_, on_row)| on_row.kind == KindOfARecordedRow::LogLines)
        .flat_map(|(row, on_row)| {
            on_row
                .blocks_by_depth
                .iter()
                .flatten()
                .map(move |line| (row, line))
        })
        .filter(|(_, line)| part.holds_some_of(line))
        .collect();
    lines.sort_by_key(|(_, line)| line.began_after_ns);
    let more = lines.len() > at_most;
    lines.truncate(at_most);
    let log_lines = lines
        .into_iter()
        .map(|(row, line)| RecordedLogLine {
            written_after_ns: line.began_after_ns,
            level: line.level.unwrap_or(LogLevel::Info).as_str().to_owned(),
            words: recording.names[line.name as usize].clone(),
            node: recording.name_of_the_node_of(row),
            row,
        })
        .collect();
    ListRecordedLogLinesToolResult { log_lines, more }
}

#[cfg(test)]
mod tests;
