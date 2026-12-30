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

pub(super) const TRACK_NAME_OF_WAITS: &str = "waits on the graphics card";
pub(super) const TRACK_NAME_OF_SHADER_COMPILES: &str = "shader compiles";
pub(super) const TRACK_NAME_OF_SUBMISSIONS: &str = "submissions";
pub(super) const TRACK_NAME_OF_FRAMES_IN_FLIGHT: &str = "frames in flight";
pub(super) const TRACK_NAME_OF_BLOCKS: &str = "blocks";
pub(super) const TRACK_NAME_OF_EVERY_VALUE: &str = "values";
pub(super) const TRACK_NAME_OF_MOMENTS_OF_THE_PROJECT: &str = "of the project";
pub(super) const TRACK_NAME_OF_LOG_LINES: &str = "log lines";
pub(super) const TRACK_NAME_OF_EDITS: &str = "edits";
pub(super) const TRACK_NAME_OF_MARKERS: &str = "markers";

/// What the events on the track numbered `track` are, which is named `name` and under a track of
/// the kind `under`, or `None` when no recording has such a track.
pub(in super::super) fn kind_of_the_track(
    track: u64,
    name: &str,
    under: Option<KindOfARecordedRow>,
) -> Option<KindOfARecordedRow> {
    let numbered_after = |first_track: u64| track >= first_track;
    Some(if numbered_after(FIRST_TRACK_OF_A_NODES_TRANSFERS) {
        KindOfARecordedRow::TransferPasses
    } else if numbered_after(FIRST_TRACK_OF_MOMENTS) {
        match name {
            TRACK_NAME_OF_MOMENTS_OF_THE_PROJECT => KindOfARecordedRow::MomentsOfTheProject,
            TRACK_NAME_OF_LOG_LINES => KindOfARecordedRow::LogLines,
            TRACK_NAME_OF_EDITS => KindOfARecordedRow::Edits,
            TRACK_NAME_OF_MARKERS => KindOfARecordedRow::Markers,
            _ => return None,
        }
    } else if numbered_after(FIRST_TRACK_OF_MESSAGES) {
        KindOfARecordedRow::Messages
    } else if numbered_after(FIRST_TRACK_OF_BLOCKS_AND_VALUES) {
        match (under, name) {
            // A node's own code names a value, by any name.
            (Some(KindOfARecordedRow::Values), _) => KindOfARecordedRow::Value,
            (_, TRACK_NAME_OF_BLOCKS) => KindOfARecordedRow::Blocks,
            (_, TRACK_NAME_OF_EVERY_VALUE) => KindOfARecordedRow::Values,
            _ => return None,
        }
    } else if numbered_after(FIRST_TRACK_OF_ENGINE_WORK) {
        match name {
            TRACK_NAME_OF_WAITS => KindOfARecordedRow::Waits,
            TRACK_NAME_OF_SHADER_COMPILES => KindOfARecordedRow::ShaderCompiles,
            TRACK_NAME_OF_SUBMISSIONS => KindOfARecordedRow::Submissions,
            TRACK_NAME_OF_FRAMES_IN_FLIGHT => KindOfARecordedRow::FramesInFlight,
            _ => return None,
        }
    } else if numbered_after(FIRST_TRACK_OF_A_NODES_COMPUTE_PASSES) {
        KindOfARecordedRow::ComputePasses
    } else if numbered_after(FIRST_TRACK_OF_A_NODES_GRAPHICS_PASSES) {
        KindOfARecordedRow::GraphicsPasses
    } else if numbered_after(FIRST_TRACK_OF_A_NODE) {
        KindOfARecordedRow::Node
    } else if track == TRACK_OF_THE_PROJECT {
        KindOfARecordedRow::Project
    } else {
        return None;
    })
}
