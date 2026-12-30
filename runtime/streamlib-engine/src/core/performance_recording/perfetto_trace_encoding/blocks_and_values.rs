// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks a node's own code timed and the values it reported, under its node's track.

use std::sync::Arc;

use super::super::blocks_and_values_of_a_node::{BlockOrValue, ProcessOfANodesBlocks};
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum TrackOfBlocksOrValues {
    /// The blocks of one lane of a node's.
    Blocks(RowOfANodeInRecordings, ProcessOfANodesBlocks, u32),
    /// What a node's values are under, so none is taken for a count of the engine's.
    EveryValue(RowOfANodeInRecordings),
    Value(RowOfANodeInRecordings, Arc<str>),
}

impl PerfettoTraceEncoder {
    /// Append `it` to `file_bytes`: a block as a slice on its lane's track, a value as a number on
    /// the track of its name.
    pub(super) fn append_a_block_or_value(
        &mut self,
        it: &FinishedBlockOrValueOfANode,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        track_of_the_node_written(
            &mut self.node_of_each_track_written,
            it.row,
            node_of_the_row,
            file_bytes,
        );
        let at_ns = it.finished.at_ns.saturating_sub(self.began_at_monotonic_ns);
        match it.finished.what {
            BlockOrValue::Block {
                elapsed_ns,
                thread_processor_time_ns,
                raised,
                lane,
            } => {
                let track = self.track_of_blocks_or_values(
                    TrackOfBlocksOrValues::Blocks(it.row, it.process, lane),
                    "blocks",
                    WhatATrackHolds::Events,
                    track_of_the_node(it.row),
                    file_bytes,
                );
                let mut facts: Vec<_> = it
                    .finished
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
                if raised {
                    facts.push((FactName::Raised, FactValue::Unsigned(1)));
                }
                if it.its_process_died_in_it {
                    facts.push((FactName::ItsProcessDied, FactValue::Unsigned(1)));
                }
                self.names.append_a_slice(
                    file_bytes,
                    SliceOfARecording {
                        track,
                        name: &it.name,
                        begins_at_ns: at_ns,
                        lasts_ns: elapsed_ns,
                        facts: &facts,
                    },
                );
            }
            BlockOrValue::Value(value) => {
                let every_value = self.track_of_blocks_or_values(
                    TrackOfBlocksOrValues::EveryValue(it.row),
                    "values",
                    WhatATrackHolds::Events,
                    track_of_the_node(it.row),
                    file_bytes,
                );
                let track = self.track_of_blocks_or_values(
                    TrackOfBlocksOrValues::Value(it.row, Arc::clone(&it.name)),
                    &it.name,
                    WhatATrackHolds::Numbers,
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
        name: &str,
        holds: WhatATrackHolds,
        parent_track: u64,
        file_bytes: &mut Vec<u8>,
    ) -> u64 {
        let next_track = FIRST_TRACK_OF_BLOCKS_AND_VALUES
            + self.tracks_of_blocks_and_values_written.len() as u64;
        *self
            .tracks_of_blocks_and_values_written
            .entry(its_track)
            .or_insert_with(|| {
                append_a_track_holding(holds, file_bytes, next_track, name, Some(parent_track));
                next_track
            })
    }
}
