// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each process of the project holds in memory and moves to and from disk, each figure a
//! number on a track of its own under its process's.

use super::super::processes_of_the_project::{
    FigureOfAProcess, FigureOfAProcessFrom, WhoseProcess,
};
use super::*;

impl FigureOfAProcess {
    fn track_name(self) -> &'static str {
        match self {
            Self::Memory => "memory, GB",
            Self::ReadFromDisk if cfg!(windows) => "read, MB/s",
            Self::ReadFromDisk => "read from disk, MB/s",
            Self::WrittenToDisk if cfg!(windows) => "written, MB/s",
            Self::WrittenToDisk => "written to disk, MB/s",
        }
    }
}

impl PerfettoTraceEncoder {
    /// Append `told` to `file_bytes`, a number on its track.
    pub(in super::super) fn append_a_figure_of_a_process(
        &mut self,
        told: &FigureOfAProcessFrom,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        if self.tracks_of_processes_written.is_empty() {
            append_a_track(
                file_bytes,
                TRACK_OF_THE_PROCESSES,
                TRACK_NAME_OF_THE_PROCESSES,
                Some(TRACK_OF_THE_PROJECT),
            );
        }
        let name = match told.whose {
            WhoseProcess::TheRuntimes => "runtime, every project",
            WhoseProcess::OfTheNode(row) => {
                &track_of_the_node_written(
                    &mut self.node_of_each_track_written,
                    row,
                    node_of_the_row,
                    file_bytes,
                )
                .node_name
            }
        };
        let its_track = track_written(
            &mut self.tracks_of_processes_written,
            FIRST_TRACK_OF_A_PROCESS,
            told.whose,
            |_, track| append_a_track(file_bytes, track, name, Some(TRACK_OF_THE_PROCESSES)),
        );
        let track = track_written(
            &mut self.tracks_of_figures_of_processes_written,
            FIRST_TRACK_OF_A_FIGURE_OF_A_PROCESS,
            (told.whose, told.figure),
            |(_, figure), track| {
                append_a_track_holding(
                    WhatATrackHolds::Numbers,
                    file_bytes,
                    track,
                    figure.track_name(),
                    Some(its_track),
                );
            },
        );
        append_a_number(
            file_bytes,
            track,
            told.from_ns.saturating_sub(self.began_at_monotonic_ns),
            told.value,
        );
    }
}
