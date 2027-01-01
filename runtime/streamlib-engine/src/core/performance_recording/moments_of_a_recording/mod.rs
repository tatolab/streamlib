// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What happened at a moment of a recording: a line logged, an edit made to the project, and a
//! marker a person or an agent added.

use std::sync::Arc;
use std::time::Instant;

use streamlib_project_repository::{ProjectTransactionAuthor, ProjectTransactionAuthorKind};
use streamlib_runtime_client_contract::runtime_log_event::LogLevel;

use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::node_this_thread_runs::row_of_the_node_this_thread_runs;
use super::performance_recorder_of_one_project::{
    PerformanceRecorderOfOneProject, RowOfANodeInRecordings,
};
use crate::core::media_clock::MediaClock;

/// The most bytes of one text a recording holds of a moment.
const MOST_BYTES_OF_A_TEXT: usize = 4096;

/// The most bytes of the name of who made it, or of the part of the program that logged it.
const MOST_BYTES_OF_WHERE_IT_IS_FROM: usize = 256;

/// Who made an edit or added a marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AuthorOfAMoment {
    pub(super) kind: ProjectTransactionAuthorKind,
    pub(super) name: String,
}

impl AuthorOfAMoment {
    fn of(author: &ProjectTransactionAuthor) -> Self {
        Self {
            kind: author.kind,
            name: cut_to(&author.name, MOST_BYTES_OF_WHERE_IT_IS_FROM),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WhatHappenedAtAMoment {
    /// A line was logged, by the node of `row` where one is known.
    LineLogged {
        row: Option<RowOfANodeInRecordings>,
        level: LogLevel,
        target: String,
    },
    Edit(AuthorOfAMoment),
    Marker(AuthorOfAMoment),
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
    /// this thread runs where it names none the project has now.
    pub(crate) fn record_a_line_logged(&self, line: LineLogged<'_>) {
        if !self.a_recording_is_under_way() {
            return;
        }
        let row = line
            .node_run_id
            .and_then(|node_run_id| self.row_of_the_node_running_as(node_run_id))
            .or_else(row_of_the_node_this_thread_runs);
        self.hold_for_the_recording(|| {
            a_moment(MomentOfARecording {
                at_ns: line.at_ns,
                what_happened: WhatHappenedAtAMoment::LineLogged {
                    row,
                    level: line.level,
                    target: cut_to(line.target, MOST_BYTES_OF_WHERE_IT_IS_FROM),
                },
                words: cut_to(line.words, MOST_BYTES_OF_A_TEXT),
            })
        });
    }

    /// Record, while the project is recorded, that `author` made the edit `words` describes, which
    /// took effect at `took_effect_at`.
    pub(crate) fn record_an_edit(
        &self,
        words: &str,
        author: &ProjectTransactionAuthor,
        took_effect_at: Instant,
    ) {
        self.hold_for_the_recording(|| {
            a_moment(MomentOfARecording {
                at_ns: MediaClock::now()
                    .saturating_sub(took_effect_at.elapsed())
                    .as_nanos() as u64,
                what_happened: WhatHappenedAtAMoment::Edit(AuthorOfAMoment::of(author)),
                words: cut_to(words, MOST_BYTES_OF_A_TEXT),
            })
        });
    }

    /// Record the marker `name` that `author` added at `at_ns` in the recording that writes
    /// `finished_events`, and answer whether it will be in its file.
    #[must_use]
    pub(super) fn record_a_marker(
        &self,
        finished_events: &Arc<FinishedEventsAwaitingTheirFile>,
        name: &str,
        author: &ProjectTransactionAuthor,
        at_ns: u64,
    ) -> bool {
        self.hold_for_the_recording_of(
            finished_events,
            a_moment(MomentOfARecording {
                at_ns,
                what_happened: WhatHappenedAtAMoment::Marker(AuthorOfAMoment::of(author)),
                words: cut_to(name, MOST_BYTES_OF_A_TEXT),
            }),
        )
    }
}

fn a_moment(moment: MomentOfARecording) -> FinishedEventOfARecording {
    FinishedEventOfARecording::Moment(Box::new(moment))
}

fn cut_to(text: &str, at_most_bytes: usize) -> String {
    let end = text.floor_char_boundary(at_most_bytes);
    match text.get(..end) {
        Some(kept) if kept.len() < text.len() => format!("{kept}…"),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests;
