// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::runtime_log_event::LogLevel;

use super::*;
use crate::core::performance_recording::finished_events_awaiting_their_file::FinishedEventOfARecording;
use crate::core::performance_recording::moments_of_a_recording::WhatHappenedAtAMoment;
use crate::core::performance_recording::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_moment, a_recording_of, a_run, beat,
};

fn a_line(
    node: Option<u32>,
    level: LogLevel,
    at_ns: u64,
    words: &str,
) -> FinishedEventOfARecording {
    let what_happened = WhatHappenedAtAMoment::LineLogged {
        row: node.map(RowOfANodeInRecordings),
        level,
        target: "render".to_owned(),
    };
    a_moment(at_ns, what_happened, words)
}

#[test]
fn the_lines_of_a_stretch_are_answered_in_order_with_their_level_and_node() {
    let recording = a_recording_of(
        &[
            a_run(0, beat(3), 0, 100),
            a_line(Some(0), LogLevel::Warn, 50, "late by 3 ms"),
            a_line(None, LogLevel::Error, 20, "no camera"),
            a_line(None, LogLevel::Debug, 90, "after the stretch"),
        ],
        1_000,
    );
    let part = PartOfARecording::of(&recording, Some(20), Some(80)).unwrap();
    let answer = log_lines_in(&recording, part, 10);
    let lines: Vec<_> = answer
        .log_lines
        .iter()
        .map(|line| {
            (
                line.written_after_ns,
                line.level,
                &*line.words,
                line.node.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (20, Some(LogLevel::Error), "no camera", None),
            (
                50,
                Some(LogLevel::Warn),
                "late by 3 ms",
                Some("stage/node 0")
            ),
        ]
    );
    assert!(!answer.more);
    let first = log_lines_in(&recording, part, 1);
    assert_eq!((first.log_lines.len(), first.more), (1, true));
}
