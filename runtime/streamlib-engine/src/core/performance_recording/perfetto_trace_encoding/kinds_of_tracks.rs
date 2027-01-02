// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The numbers and names a recording gives its tracks, and what kind of row each is read back as.

use streamlib_runtime_client_contract::local_api_wire_contract::KindOfARecordedRow;

pub(super) const TRACK_OF_THE_PROJECT: u64 = 1;
pub(super) const FIRST_TRACK_OF_A_NODE: u64 = 0x1_0000;
pub(super) const FIRST_TRACK_OF_A_NODES_GRAPHICS_PASSES: u64 = 0x1_0000_0000;
pub(super) const FIRST_TRACK_OF_A_NODES_COMPUTE_PASSES: u64 = 0x2_0000_0000;
pub(super) const FIRST_TRACK_OF_ENGINE_WORK: u64 = 0x3_0000_0000;
pub(super) const FIRST_TRACK_OF_BLOCKS_AND_VALUES: u64 = 0x4_0000_0000;
pub(super) const FIRST_TRACK_OF_MESSAGES: u64 = 0x5_0000_0000;
pub(super) const FIRST_TRACK_OF_MOMENTS: u64 = 0x6_0000_0000;
pub(super) const FIRST_TRACK_OF_A_NODES_TRANSFERS: u64 = 0x7_0000_0000;
pub(super) const TRACK_OF_THE_GRAPHICS_CARD: u64 = 0x8_0000_0000;
pub(super) const FIRST_TRACK_OF_A_FIGURE_OF_THE_GRAPHICS_CARD: u64 = TRACK_OF_THE_GRAPHICS_CARD + 1;
pub(super) const TRACK_OF_THE_THREADS: u64 = 0x9_0000_0000;
pub(super) const FIRST_TRACK_OF_A_THREAD: u64 = TRACK_OF_THE_THREADS + 1;

pub(super) const TRACK_OF_THE_PROCESSES: u64 = 0xA_0000_0000;
pub(super) const FIRST_TRACK_OF_A_PROCESS: u64 = TRACK_OF_THE_PROCESSES + 1;
pub(super) const FIRST_TRACK_OF_A_FIGURE_OF_A_PROCESS: u64 = 0xB_0000_0000;

pub(super) const TRACK_NAME_OF_WAITS: &str = "waits on the graphics card";
pub(super) const TRACK_NAME_OF_SHADER_COMPILES: &str = "shader compiles";
pub(super) const TRACK_NAME_OF_SUBMISSIONS: &str = "submissions";
pub(super) const TRACK_NAME_OF_REQUESTS_HANDLED: &str = "requests handled";
pub(super) const TRACK_NAME_OF_WAITS_FOR_LOCKS: &str = "waits for locks";
pub(super) const TRACK_NAME_OF_FRAMES_IN_FLIGHT: &str = "frames in flight";
pub(super) const TRACK_NAME_OF_THE_GRAPHICS_CARD: &str = "graphics card";
pub(super) const TRACK_NAME_OF_THE_THREADS: &str = "this project's threads";
pub(super) const TRACK_NAME_OF_THE_PROCESSES: &str = "memory and disk";
pub(super) const TRACK_NAME_OF_BLOCKS: &str = "blocks";
pub(super) const TRACK_NAME_OF_EVERY_VALUE: &str = "values";
pub(super) const TRACK_NAME_OF_MOMENTS_OF_THE_PROJECT: &str = "of the project";
pub(super) const TRACK_NAME_OF_LOG_LINES: &str = "log lines";
pub(super) const TRACK_NAME_OF_EDITS: &str = "edits";
pub(super) const TRACK_NAME_OF_MARKERS: &str = "markers";
pub(super) const TRACK_NAME_OF_EVENTS_LOST: &str = "events lost";

/// What the events on the track numbered `track` are, which is named `name` and under a track of
/// the kind `under`, or `None` when no recording has such a track.
pub(in super::super) fn kind_of_the_track(
    track: u64,
    name: &str,
    under: Option<KindOfARecordedRow>,
) -> Option<KindOfARecordedRow> {
    Some(match track {
        TRACK_OF_THE_PROJECT => KindOfARecordedRow::Project,
        FIRST_TRACK_OF_A_NODE..FIRST_TRACK_OF_A_NODES_GRAPHICS_PASSES => KindOfARecordedRow::Node,
        FIRST_TRACK_OF_A_NODES_GRAPHICS_PASSES..FIRST_TRACK_OF_A_NODES_COMPUTE_PASSES => {
            KindOfARecordedRow::GraphicsPasses
        }
        FIRST_TRACK_OF_A_NODES_COMPUTE_PASSES..FIRST_TRACK_OF_ENGINE_WORK => {
            KindOfARecordedRow::ComputePasses
        }
        FIRST_TRACK_OF_ENGINE_WORK..FIRST_TRACK_OF_BLOCKS_AND_VALUES => match name {
            TRACK_NAME_OF_WAITS => KindOfARecordedRow::Waits,
            TRACK_NAME_OF_SHADER_COMPILES => KindOfARecordedRow::ShaderCompiles,
            TRACK_NAME_OF_SUBMISSIONS => KindOfARecordedRow::Submissions,
            TRACK_NAME_OF_REQUESTS_HANDLED => KindOfARecordedRow::RequestsHandled,
            TRACK_NAME_OF_WAITS_FOR_LOCKS => KindOfARecordedRow::WaitsForLocks,
            TRACK_NAME_OF_FRAMES_IN_FLIGHT => KindOfARecordedRow::FramesInFlight,
            _ => return None,
        },
        FIRST_TRACK_OF_BLOCKS_AND_VALUES..FIRST_TRACK_OF_MESSAGES => match (under, name) {
            // A node's own code names a value, by any name.
            (Some(KindOfARecordedRow::Values), _) => KindOfARecordedRow::Value,
            (_, TRACK_NAME_OF_BLOCKS) => KindOfARecordedRow::Blocks,
            (_, TRACK_NAME_OF_EVERY_VALUE) => KindOfARecordedRow::Values,
            _ => return None,
        },
        FIRST_TRACK_OF_MESSAGES..FIRST_TRACK_OF_MOMENTS => KindOfARecordedRow::Messages,
        FIRST_TRACK_OF_MOMENTS..FIRST_TRACK_OF_A_NODES_TRANSFERS => match name {
            TRACK_NAME_OF_MOMENTS_OF_THE_PROJECT => KindOfARecordedRow::MomentsOfTheProject,
            TRACK_NAME_OF_LOG_LINES => KindOfARecordedRow::LogLines,
            TRACK_NAME_OF_EDITS => KindOfARecordedRow::Edits,
            TRACK_NAME_OF_MARKERS => KindOfARecordedRow::Markers,
            TRACK_NAME_OF_EVENTS_LOST => KindOfARecordedRow::EventsLost,
            _ => return None,
        },
        FIRST_TRACK_OF_A_NODES_TRANSFERS..TRACK_OF_THE_GRAPHICS_CARD => {
            KindOfARecordedRow::TransferPasses
        }
        TRACK_OF_THE_GRAPHICS_CARD => KindOfARecordedRow::GraphicsCard,
        FIRST_TRACK_OF_A_FIGURE_OF_THE_GRAPHICS_CARD..TRACK_OF_THE_THREADS => {
            KindOfARecordedRow::FigureOfTheGraphicsCard
        }
        TRACK_OF_THE_THREADS => KindOfARecordedRow::ThreadsOfTheProject,
        FIRST_TRACK_OF_A_THREAD..TRACK_OF_THE_PROCESSES => KindOfARecordedRow::ThreadOnItsCores,
        TRACK_OF_THE_PROCESSES => KindOfARecordedRow::ProcessesOfTheProject,
        FIRST_TRACK_OF_A_PROCESS..FIRST_TRACK_OF_A_FIGURE_OF_A_PROCESS => {
            KindOfARecordedRow::Process
        }
        FIRST_TRACK_OF_A_FIGURE_OF_A_PROCESS.. => KindOfARecordedRow::FigureOfAProcess,
        _ => return None,
    })
}
