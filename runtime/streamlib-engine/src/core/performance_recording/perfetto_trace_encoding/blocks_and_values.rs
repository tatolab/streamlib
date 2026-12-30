// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks a node's own code timed and the values it reported, under its node's track.

use std::sync::Arc;

use super::super::blocks_and_values_of_a_node::{
    BlockOrValue, HowABlockEnded, ProcessOfANodesBlocks,
};
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum TrackOfBlocksOrValues {
    /// The blocks of one lane of a node's.
    Blocks(RowOfANodeInRecordings, ProcessOfANodesBlocks, u32),
    /// What a node's values are under, so none is taken for a count of the engine's.
    EveryValue(RowOfANodeInRecordings),
    Value(RowOfANodeInRecordings, Arc<str>),
}

impl TrackOfBlocksOrValues {
    fn name(&self) -> &str {
        match self {
            Self::Blocks(..) => TRACK_NAME_OF_BLOCKS,
            Self::EveryValue(_) => TRACK_NAME_OF_EVERY_VALUE,
            Self::Value(_, name) => name,
        }
    }

    fn holds(&self) -> WhatATrackHolds<'static> {
        match self {
            Self::Blocks(..) | Self::EveryValue(_) => WhatATrackHolds::Events,
            Self::Value(..) => WhatATrackHolds::Numbers,
        }
    }
}

impl PerfettoTraceEncoder {
    /// Append `block_or_value` to `file_bytes`: a block as a slice on its lane's track, a value as a number on
    /// the track of its name.
    pub(super) fn append_a_block_or_value(
        &mut self,
        block_or_value: &FinishedBlockOrValueOfANode,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        track_of_the_node_written(
            &mut self.node_of_each_track_written,
            block_or_value.row,
            node_of_the_row,
            file_bytes,
        );
        let FinishedBlockOrValueOfANode {
            row,
            process,
            name,
            finished,
        } = block_or_value;
        let at_ns = finished.at_ns.saturating_sub(self.began_at_monotonic_ns);
        match finished.what {
            BlockOrValue::Block {
                elapsed_ns,
                thread_processor_time_ns,
                ended,
                lane,
            } => {
                let track = self.track_of_blocks_or_values(
                    TrackOfBlocksOrValues::Blocks(*row, *process, lane),
                    track_of_the_node(*row),
                    file_bytes,
                );
                let mut facts: Vec<_> = finished
                    .tick
                    .into_iter()
                    .flat_map(facts_of_the_tick)
                    .collect();
                facts.extend(thread_processor_time_ns.map(|processor_time_ns| {
                    (
                        FactName::ThreadProcessorTimeNs,
                        FactValue::Unsigned(processor_time_ns),
                    )
                }));
                facts.extend(
                    match ended {
                        HowABlockEnded::Finished => None,
                        HowABlockEnded::Raised => Some(FactName::Raised),
                        HowABlockEnded::ItsProcessDied => Some(FactName::ItsProcessDied),
                    }
                    .map(|how_it_ended| (how_it_ended, FactValue::Unsigned(1))),
                );
                self.names.append_a_slice(
                    file_bytes,
                    SliceOfARecording {
                        track,
                        name,
                        begins_at_ns: at_ns,
                        lasts_ns: elapsed_ns,
                        facts: &facts,
                    },
                );
            }
            BlockOrValue::Value(value) => {
                let every_value = self.track_of_blocks_or_values(
                    TrackOfBlocksOrValues::EveryValue(*row),
                    track_of_the_node(*row),
                    file_bytes,
                );
                let track = self.track_of_blocks_or_values(
                    TrackOfBlocksOrValues::Value(*row, Arc::clone(name)),
                    every_value,
                    file_bytes,
                );
                append_a_packet(
                    file_bytes,
                    &event_packet(
                        at_ns,
                        &ProtobufMessage::new()
                            .with_unsigned(track_event_field::TYPE, COUNTER)
                            .with_unsigned(track_event_field::TRACK_UUID, track)
                            .with_double(track_event_field::DOUBLE_COUNTER_VALUE, value),
                    ),
                );
            }
        }
    }

    fn track_of_blocks_or_values(
        &mut self,
        its_track: TrackOfBlocksOrValues,
        parent_track: u64,
        file_bytes: &mut Vec<u8>,
    ) -> u64 {
        track_written(
            &mut self.tracks_of_blocks_and_values_written,
            FIRST_TRACK_OF_BLOCKS_AND_VALUES,
            its_track,
            |its_track, track| {
                append_a_track_holding(
                    its_track.holds(),
                    file_bytes,
                    track,
                    its_track.name(),
                    Some(parent_track),
                );
            },
        )
    }
}
