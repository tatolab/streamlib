// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Recordings of what a project's nodes did and when, each a file Perfetto opens.
//!
//! While a project is recorded, each thread running one of its nodes hands every finished run to a
//! bounded queue and never waits: a run that finds the queue full is counted as lost. The
//! recording's own thread takes the runs out, encodes them and writes the file, and ends the
//! recording at its limit, or as the disk is nearly full, when nothing stops it first. The runs of
//! a node in a process of its own are written by that process on the board its parent made it,
//! which outlives it, and the recording's thread takes them off there.
//!
//! A node's graphics passes are handed over by whichever thread finds their submission complete,
//! each placed on the machine's clock from the card's own timestamps, under the run that made the
//! submission. What else is submitted for a node, such as an upload or a conversion of a picture's
//! color, is timed around the submission by the device. A recording that ends waits a little for
//! those the card still has. The engine's own work for a run, such as a wait on the card, is handed
//! over by the thread that did it.
//!
//! The blocks a node's own code times and the values it reports go the way its runs do. The messages
//! a run sent and read go with the run, and what became of any other goes the same way by itself.
//!
//! A line logged for the project, an edit made to it and a marker added are each handed over by the
//! thread that logged, made or added it.
//!
//! A thread of the recording's own reads the graphics card's figures once a second.
//!
//! Where the system lets an ordinary user, the recording's thread also sees each thread that ran a
//! node go on a processor core and off it, which costs that thread nothing it does itself.
//!
//! Recorded or not, each run and the graphics work submitted for it are kept for a minute, for a
//! client that watches the project live. What else a recording holds costs a run of a project that
//! is not recorded one relaxed load, or in a process of its own one read of the project's clock
//! board.

mod blocks_and_values_of_a_node;
mod blocks_named_in_a_saved_recording;
mod comparison_of_two_saved_recordings;
mod core_a_thread_is_on;
mod finished_engine_work;
mod finished_events_awaiting_their_file;
mod finished_graphics_passes;
mod finished_node_run;
mod graphics_work_to_count;
mod late_pictures_of_a_saved_recording;
mod log_lines_of_a_saved_recording;
mod machine_clocks_a_recording_reads;
mod marks_made_without_waiting;
mod meshes_of_a_recording;
mod messages_of_a_node;
mod moments_of_a_recording;
mod node_this_thread_runs;
mod one_block_of_a_saved_recording;
mod perfetto_trace_encoding;
mod performance_recorder_of_one_project;
mod performance_recording_written_to_its_file;
mod performance_recordings_of_this_runtime;
mod pictures_of_a_saved_recording;
mod processes_of_the_project;
mod protobuf_message;
mod questions_of_a_saved_recording;
mod readings_of_the_graphics_card;
mod recording_read_into_memory;
mod recordings_held_in_memory;
mod requests_to_the_engine;
mod saved_performance_recordings;
mod shader_builds_under_way;
mod shader_numbers_of_a_recording;
mod stretch_of_a_saved_recording;
mod threads_of_the_project_on_their_cores;
mod totals_of_a_saved_recording;
mod what_each_node_did_lately;
mod work_counted_in_a_pass;
mod work_read_off_helper_boards;

pub use blocks_and_values_of_a_node::{BlockUnderWay, WhoseBlockItIs};
pub(crate) use blocks_and_values_of_a_node::{
    BlocksAndValuesOfANode, FinishedBlockOrValue, TakesTheBlocksAndValuesOfANode,
};
pub use blocks_named_in_a_saved_recording::WhichBlockFound;
#[cfg(test)]
pub(crate) use core_a_thread_is_on::number_of_this_thread;
pub(crate) use finished_engine_work::EngineWork;
pub(crate) use finished_graphics_passes::{
    QueueARecordedPassRanOn, ReadsTheGraphicsWorkItTimedForARecording, RunGraphicsWorkIsFor,
    SubmissionForARun, WhenGraphicsPassesRan, WhetherTheCardTimesASubmission,
};
pub(crate) use finished_node_run::{MeasuredNodeRun, measure_a_node_run, measure_when_a_node_ran};
pub use graphics_work_to_count::GraphicsWorkToCount;
#[cfg(windows)]
pub(crate) use machine_clocks_a_recording_reads::processor_time_this_thread_was_counted_ns;
pub(crate) use marks_made_without_waiting::MarksMadeWithoutWaiting;
#[cfg(test)]
pub(crate) use messages_of_a_node::MOST_MESSAGES_RECORDED_OF_A_RUN;
pub(crate) use messages_of_a_node::{
    MessageOnItsLink, MessagesReadAheadOfARun, RecordedMessageAtAnInput, RecordsTheMessagesOfANode,
    WhatBecameOfAMessage, hold_the_messages_read_ahead_of_a_run, mark_messages_never_read,
    record_a_message_sent, when_a_recorded_send_begins_ns,
};
pub(crate) use moments_of_a_recording::LineLogged;
pub(crate) use node_this_thread_runs::{
    a_shader_built_for_the_node_this_thread_runs, for_the_node_this_thread_runs,
    the_run_of_the_node_this_thread_runs, this_thread_runs_the_node_of,
};
pub use one_block_of_a_saved_recording::{BlockOfARecording, BlockOfARecordingAskedFor};
pub(crate) use performance_recorder_of_one_project::{
    NodeAsItsProjectNamesIt, PerformanceRecorderOfOneProject, PicturesFinishedSince,
    PicturesOfANodeToldSoFar, RowOfANodeInRecordings, TakesTheBlocksAndValuesOfARow,
    TakesTheMarkedMessagesOfARow,
};
pub(crate) use performance_recordings_of_this_runtime::PerformanceRecordingsOfThisRuntime;
pub use pictures_of_a_saved_recording::PicturesOfARecording;
pub(crate) use readings_of_the_graphics_card::{FigureOfTheGraphicsCard, ReadsTheGraphicsCard};
pub use requests_to_the_engine::RequestToTheEngine;
pub(crate) use requests_to_the_engine::{HandledRequest, number_of_the_request};
pub use saved_performance_recordings::{ChangeOfTheSavedRecordings, SavedPerformanceRecordings};
pub(crate) use saved_performance_recordings::{
    InputValuesOfANodeAsARecordingBegan, WhatARecordingIsOf,
};
pub use stretch_of_a_saved_recording::{StretchAskedFor, StretchOfARecording};
#[cfg(target_os = "linux")]
pub(crate) use threads_of_the_project_on_their_cores::{
    ChangeOfAThreadOnItsCore, SeenOfAThread, SeesAThreadOnItsCore, WhatAThreadDid,
};
pub(crate) use what_each_node_did_lately::ProjectTickOfARun;
#[cfg(test)]
pub(crate) use what_each_node_did_lately::{PictureFinishedLately, PicturesFinishedLately};

#[cfg(test)]
pub(crate) mod tests;
