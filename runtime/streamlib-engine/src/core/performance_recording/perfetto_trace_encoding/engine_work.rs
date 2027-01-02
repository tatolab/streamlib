// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the engine did for a node's runs apart from the passes the graphics card ran, each kind on
//! a track of its own under the node's.

use super::super::messages_of_a_node::MessageOnItsLink;
use super::*;

/// A track of one kind of the engine's work for a node. What takes time has one for each thread
/// that did it, as two may overlap; Perfetto shows those of one name together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum TrackOfEngineWork {
    Waits(RowOfANodeInRecordings, ThreadOfThisProcess),
    ShaderCompiles(RowOfANodeInRecordings, ThreadOfThisProcess),
    Submissions(RowOfANodeInRecordings),
    RequestsHandled(RowOfANodeInRecordings, ThreadOfThisProcess),
    WaitsForLocks(RowOfANodeInRecordings, ThreadOfThisProcess),
    FramesInFlight(RowOfANodeInRecordings),
}

impl TrackOfEngineWork {
    fn of(finished: &FinishedEngineWork) -> Self {
        let FinishedEngineWork { row, thread, .. } = *finished;
        match finished.work {
            EngineWork::WaitOnTheGraphicsCard => Self::Waits(row, thread),
            EngineWork::ShaderBuild(_) => Self::ShaderCompiles(row, thread),
            EngineWork::Submission { .. } => Self::Submissions(row),
            EngineWork::RequestHandled(_) => Self::RequestsHandled(row, thread),
            EngineWork::WaitForALock(_) => Self::WaitsForLocks(row, thread),
            EngineWork::FramesInFlight(_) => Self::FramesInFlight(row),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Waits(..) => TRACK_NAME_OF_WAITS,
            Self::ShaderCompiles(..) => TRACK_NAME_OF_SHADER_COMPILES,
            Self::Submissions(_) => TRACK_NAME_OF_SUBMISSIONS,
            Self::RequestsHandled(..) => TRACK_NAME_OF_REQUESTS_HANDLED,
            Self::WaitsForLocks(..) => TRACK_NAME_OF_WAITS_FOR_LOCKS,
            Self::FramesInFlight(_) => TRACK_NAME_OF_FRAMES_IN_FLIGHT,
        }
    }

    fn holds(self) -> WhatATrackHolds<'static> {
        match self {
            Self::FramesInFlight(_) => WhatATrackHolds::Numbers,
            _ => WhatATrackHolds::Events,
        }
    }
}

impl PerfettoTraceEncoder {
    /// Append `finished` to `file_bytes`, on the track of its kind under its node's.
    pub(super) fn append_engine_work(
        &mut self,
        finished: &FinishedEngineWork,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        track_of_the_node_written(
            &mut self.node_of_each_track_written,
            finished.row,
            node_of_the_row,
            file_bytes,
        );
        let track = track_written(
            &mut self.tracks_of_engine_work_written,
            FIRST_TRACK_OF_ENGINE_WORK,
            TrackOfEngineWork::of(finished),
            |its_track, track| {
                append_a_track_holding(
                    its_track.holds(),
                    file_bytes,
                    track,
                    its_track.name(),
                    Some(track_of_the_node(finished.row)),
                );
            },
        );
        let begins_at_ns = finished
            .began_at_ns
            .saturating_sub(self.began_at_monotonic_ns);
        let mut facts: Vec<_> = finished
            .tick
            .into_iter()
            .flat_map(facts_of_the_tick)
            .collect();
        let slice_named = |name| SliceOfARecording {
            track,
            name,
            begins_at_ns,
            lasts_ns: finished.elapsed_ns,
            facts: &facts,
        };
        match &finished.work {
            EngineWork::WaitOnTheGraphicsCard => {
                self.names.append_a_slice(file_bytes, slice_named("wait"));
            }
            EngineWork::ShaderBuild(build) => {
                if let Some(before) = build.began_before_the_recording {
                    facts.push((
                        FactName::BeganBeforeTheRecordingNs,
                        FactValue::Unsigned(before.as_nanos() as u64),
                    ));
                }
                if build.is_unfinished {
                    facts.push((FactName::Unfinished, FactValue::Unsigned(1)));
                }
                self.names.append_a_slice(
                    file_bytes,
                    SliceOfARecording {
                        track,
                        name: &build.name,
                        begins_at_ns,
                        lasts_ns: finished.elapsed_ns,
                        facts: &facts,
                    },
                );
            }
            EngineWork::WaitForALock(lock) => {
                self.names.append_a_slice(file_bytes, slice_named(lock));
            }
            EngineWork::RequestHandled(request) => {
                facts.push((FactName::Bytes, FactValue::Unsigned(request.bytes)));
                facts.extend(
                    [
                        (FactName::WaitedForItsTurnNs, request.waited_for_its_turn),
                        (FactName::AnsweredAfterNs, request.answered_after),
                    ]
                    .into_iter()
                    .filter_map(|(fact, time)| {
                        Some((fact, FactValue::Unsigned(time?.as_nanos() as u64)))
                    }),
                );
                self.names.append_a_slice_with_arrows(
                    file_bytes,
                    SliceOfARecording {
                        track,
                        name: &request.op,
                        begins_at_ns,
                        lasts_ns: finished.elapsed_ns,
                        facts: &facts,
                    },
                    ArrowsOfAnEvent::to(&request.number.map(MessageOnItsLink)),
                );
            }
            EngineWork::Submission { number, named } => {
                facts.extend([
                    (FactName::Submission, FactValue::Unsigned(*number)),
                    (FactName::TookNs, FactValue::Unsigned(finished.elapsed_ns)),
                ]);
                self.names
                    .append_an_instant(file_bytes, track, named, begins_at_ns, &facts);
            }
            EngineWork::FramesInFlight(frames) => append_a_packet(
                file_bytes,
                &event_packet(
                    begins_at_ns,
                    &ProtobufMessage::new()
                        .with_unsigned(track_event_field::TYPE, COUNTER)
                        .with_unsigned(track_event_field::TRACK_UUID, track)
                        .with_unsigned(track_event_field::COUNTER_VALUE, u64::from(*frames)),
                ),
            ),
        }
    }
}
