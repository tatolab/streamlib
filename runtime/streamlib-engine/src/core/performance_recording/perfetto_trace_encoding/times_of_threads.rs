// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The times each thread of the project was on a processor core, or waited for one, on a track of
//! its own named after the node it runs.

use super::super::threads_of_the_project_on_their_cores::{TimeOfAThread, WhereAThreadWas};
use super::*;

impl PerfettoTraceEncoder {
    /// Append `time` to `file_bytes` as a slice on its thread's track.
    pub(in super::super) fn append_a_time_of_a_thread(
        &mut self,
        time: &TimeOfAThread,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        if self.tracks_of_threads_written.is_empty() {
            append_a_track(
                file_bytes,
                TRACK_OF_THE_THREADS,
                TRACK_NAME_OF_THE_THREADS,
                Some(TRACK_OF_THE_PROJECT),
            );
        }
        let node_name = &track_of_the_node_written(
            &mut self.node_of_each_track_written,
            time.thread.row,
            node_of_the_row,
            file_bytes,
        )
        .node_name;
        let track = track_written(
            &mut self.tracks_of_threads_written,
            FIRST_TRACK_OF_A_THREAD,
            time.thread,
            |_, track| append_a_track(file_bytes, track, node_name, Some(TRACK_OF_THE_THREADS)),
        );
        let on_the_core;
        let name = match time.was {
            WhereAThreadWas::OnTheCore(core) => {
                on_the_core = format!("core {core}");
                &on_the_core
            }
            WhereAThreadWas::WaitingForACore => "waiting for a core",
            WhereAThreadWas::NotSeen => "not seen",
        };
        self.names.append_a_slice(
            file_bytes,
            SliceOfARecording {
                track,
                name,
                begins_at_ns: time.from_ns.saturating_sub(self.began_at_monotonic_ns),
                lasts_ns: time.to_ns - time.from_ns,
                facts: &[],
            },
        );
    }
}
