// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What happened at a moment of a recording: a line logged, an edit made to the project, and a
//! marker a person or an agent added.

use std::cell::Cell;
use std::time::Instant;

use streamlib_runtime_client_contract::runtime_log_event::LogLevel;

use super::finished_events_awaiting_their_file::FinishedEventOfARecording;
use super::performance_recorder_of_one_project::{
    PerformanceRecorderOfOneProject, RowOfANodeInRecordings,
};
use crate::core::media_clock::MediaClock;

/// The most bytes of one text a recording holds of a moment.
const MOST_BYTES_OF_A_TEXT: usize = 4096;

/// Who made an edit or added a marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorNamedInARecording {
    /// `person`, `agent` or `runtime`.
    pub kind: &'static str,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WhatHappenedAtAMoment {
    /// A line was logged, by the node of `row` where one is known.
    LineLogged {
        row: Option<RowOfANodeInRecordings>,
        level: LogLevel,
        target: String,
    },
    Edit(AuthorNamedInARecording),
    Marker(AuthorNamedInARecording),
}

/// Something that happened at one moment of a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MomentOfARecording {
    /// When, on the machine's monotonic clock.
    pub(super) at_ns: u64,
    pub(super) what_happened: WhatHappenedAtAMoment,
    /// The line, the edit's words, or the marker's name.
    pub(super) words: String,
}

thread_local! {
    static ROW_OF_THE_NODE_THIS_THREAD_RUNS: Cell<Option<RowOfANodeInRecordings>> =
        const { Cell::new(None) };
}

/// Have the lines this thread logs from now on, one that runs the node of `row` alone, shown on
/// that node's rows.
pub(crate) fn this_thread_runs_the_node_of(row: RowOfANodeInRecordings) {
    ROW_OF_THE_NODE_THIS_THREAD_RUNS.set(Some(row));
}

/// A line of a project's log, as its recording takes it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LineLogged<'a> {
    pub(crate) at_ns: u64,
    /// The node that logged it, where the line names one.
    pub(crate) node_run_id: Option<&'a str>,
    pub(crate) level: LogLevel,
    pub(crate) target: &'a str,
    pub(crate) words: &'a str,
}

impl PerformanceRecorderOfOneProject {
    /// Record `line` while the project is recorded, on the rows of the node it names, or of the one
    /// this thread runs where it names none.
    pub(crate) fn record_a_line_logged(&self, line: LineLogged<'_>) {
        if !self.a_recording_is_under_way() {
            return;
        }
        let row = match line.node_run_id {
            Some(node_run_id) => self.row_of_the_node_running_as(node_run_id),
            None => ROW_OF_THE_NODE_THIS_THREAD_RUNS.get(),
        };
        self.record_a_moment(|| MomentOfARecording {
            at_ns: line.at_ns,
            what_happened: WhatHappenedAtAMoment::LineLogged {
                row,
                level: line.level,
                target: line.target.to_owned(),
            },
            words: as_much_as_a_recording_holds(line.words),
        });
    }

    /// Record, while the project is recorded, that `author` made the edit `words` describes, which
    /// took effect at `took_effect_at`.
    pub(crate) fn record_an_edit(
        &self,
        words: &str,
        author: &AuthorNamedInARecording,
        took_effect_at: Instant,
    ) {
        self.record_a_moment(|| MomentOfARecording {
            at_ns: MediaClock::now()
                .saturating_sub(took_effect_at.elapsed())
                .as_nanos() as u64,
            what_happened: WhatHappenedAtAMoment::Edit(author.clone()),
            words: as_much_as_a_recording_holds(words),
        });
    }

    /// Record the marker `name` that `author` added at `at_ns`.
    pub(super) fn record_a_marker(&self, name: &str, author: AuthorNamedInARecording, at_ns: u64) {
        self.record_a_moment(|| MomentOfARecording {
            at_ns,
            what_happened: WhatHappenedAtAMoment::Marker(author),
            words: as_much_as_a_recording_holds(name),
        });
    }

    fn record_a_moment(&self, moment: impl FnOnce() -> MomentOfARecording) {
        self.hold_for_the_recording(|| FinishedEventOfARecording::Moment(Box::new(moment())));
    }
}

fn as_much_as_a_recording_holds(text: &str) -> String {
    let end = text.floor_char_boundary(MOST_BYTES_OF_A_TEXT);
    match text.get(..end) {
        Some(kept) if kept.len() < text.len() => format!("{kept}…"),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests;
