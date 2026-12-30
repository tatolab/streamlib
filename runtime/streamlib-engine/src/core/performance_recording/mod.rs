// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Recordings of what a project's nodes did and when, each a file Perfetto opens.
//!
//! While a project is recorded, each thread running one of its nodes hands every finished run to a
//! bounded queue and never waits: a run that finds the queue full is counted as lost. The
//! recording's own thread takes the runs out, encodes them and writes the file, and ends the
//! recording at its limit when nothing stops it first. A project that is not recorded pays one
//! relaxed load a run.

mod finished_node_run;
mod machine_clocks_a_recording_reads;
mod perfetto_trace_encoding;
mod performance_recorder_of_one_project;
mod performance_recording_written_to_its_file;
mod performance_recordings_of_this_runtime;

pub(crate) use performance_recorder_of_one_project::{
    PerformanceRecorderOfOneProject, RowOfANodeInRecordings,
};
pub(crate) use performance_recordings_of_this_runtime::PerformanceRecordingsOfThisRuntime;

#[cfg(test)]
mod tests;
