// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The part of Perfetto's trace format a recording is written in, encoded as protobuf by hand.
//!
//! Each packet stands alone in the file, so a file cut short still opens with every packet before the cut.

mod perfetto_field_numbers;

use std::collections::HashMap;

use super::protobuf_message::ProtobufMessage;
use perfetto_field_numbers::{
    clock_field, clock_snapshot_field, debug_annotation_field, interned_data_field,
    interned_name_field, trace_field, trace_packet_defaults_field, trace_packet_field,
    track_descriptor_field, track_event_field,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    WhatARecordedTickCountsOnTheWire, WhyARecordingEndedOnTheWire,
};

use super::finished_node_run::{FinishedNodeRun, MeasuredNodeRun, WhatARecordedTickCounts};
use super::performance_recorder_of_one_project::{NodeOfARow, RowOfANodeInRecordings};
use super::saved_performance_recordings::WhatARecordingIsOf;

/// Perfetto's `BuiltinClock` numbers.
const PERFETTO_CLOCK_MONOTONIC: u64 = 3;
const PERFETTO_CLOCK_BOOTTIME: u64 = 6;
/// The clock the recording's packets are timed on: nanoseconds since the recording began. 64 is
/// the first number a packet sequence may define itself.
const CLOCK_SINCE_THE_RECORDING_BEGAN: u64 = 64;

/// The one packet sequence a recording's thread writes.
const PACKET_SEQUENCE: u64 = 1;

/// `TracePacket.SequenceFlags`.
const SEQUENCE_STATE_CLEARED: u64 = 1;
const SEQUENCE_NEEDS_ITS_STATE: u64 = 2;

/// `TrackEvent.Type`.
const SLICE_BEGIN: u64 = 1;
const SLICE_END: u64 = 2;

const TRACK_OF_THE_PROJECT: u64 = 1;
const FIRST_TRACK_OF_A_NODE: u64 = 0x1_0000;

/// The names of a run's facts, in Perfetto's query language read as `debug.<name>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FactName {
    Tick,
    TickCounts,
    BeatEpoch,
    ThreadProcessorTimeNs,
    Node,
    ProjectId,
    ProjectName,
    CompName,
    BeatFrames,
    BeatPerSeconds,
    GraphicsDevice,
    GraphicsDriver,
    RuntimeVersion,
    EventsRecorded,
    EventsLost,
    EndedBecause,
}

impl FactName {
    fn words(self) -> &'static str {
        match self {
            Self::Tick => "tick",
            Self::TickCounts => "tick_counts",
            Self::BeatEpoch => "beat_epoch",
            Self::ThreadProcessorTimeNs => "thread_processor_time_ns",
            Self::Node => "node",
            Self::ProjectId => "project_id",
            Self::ProjectName => "project_name",
            Self::CompName => "comp_name",
            Self::BeatFrames => "beat_frames",
            Self::BeatPerSeconds => "beat_per_seconds",
            Self::GraphicsDevice => "graphics_device",
            Self::GraphicsDriver => "graphics_driver",
            Self::RuntimeVersion => "runtime_version",
            Self::EventsRecorded => "events_recorded",
            Self::EventsLost => "events_lost",
            Self::EndedBecause => "ended_because",
        }
    }
}

/// One moment read off each clock a recording ties together.
#[derive(Debug, Clone, Copy)]
pub(super) struct ClocksAsARecordingBegan {
    pub(super) monotonic_ns: u64,
    pub(super) since_boot_ns: u64,
}

/// How a recording ended, as its file states it.
#[derive(Debug, Clone, Copy)]
pub(super) struct EndOfARecording {
    pub(super) recorded_for_ns: u64,
    pub(super) events_recorded: u64,
    pub(super) events_lost: u64,
    pub(super) ended_because: WhyARecordingEndedOnTheWire,
}

/// A recording's packets, each name written once and referred to by its number after.
pub(super) struct PerfettoTraceEncoder {
    began_at_monotonic_ns: u64,
    what_it_is_of: WhatARecordingIsOf,
    names: NamesOfARecording,
    node_of_each_track_written: HashMap<RowOfANodeInRecordings, NodeAsItsTrackNamesIt>,
}

struct NodeAsItsTrackNamesIt {
    node_name: String,
    node_uuid: Option<String>,
}

impl PerfettoTraceEncoder {
    /// An encoder of the recording of `what_it_is_of` that began at `clocks`, with the packets that
    /// open its file appended to `file_bytes`.
    pub(super) fn opening_the_file(
        what_it_is_of: WhatARecordingIsOf,
        clocks: ClocksAsARecordingBegan,
        file_bytes: &mut Vec<u8>,
    ) -> Self {
        let mut clock_snapshot = ProtobufMessage::new();
        for (clock, timestamp) in [
            (CLOCK_SINCE_THE_RECORDING_BEGAN, 0),
            (PERFETTO_CLOCK_MONOTONIC, clocks.monotonic_ns),
            (PERFETTO_CLOCK_BOOTTIME, clocks.since_boot_ns),
        ] {
            clock_snapshot = clock_snapshot.with_message(
                clock_snapshot_field::CLOCKS,
                &ProtobufMessage::new()
                    .with_unsigned(clock_field::CLOCK_ID, clock)
                    .with_unsigned(clock_field::TIMESTAMP, timestamp),
            );
        }
        let packet_defaults = ProtobufMessage::new().with_unsigned(
            trace_packet_defaults_field::TIMESTAMP_CLOCK_ID,
            CLOCK_SINCE_THE_RECORDING_BEGAN,
        );
        append_a_packet(
            file_bytes,
            &ProtobufMessage::new()
                .with_message(trace_packet_field::CLOCK_SNAPSHOT, &clock_snapshot)
                .with_unsigned(
                    trace_packet_field::TRUSTED_PACKET_SEQUENCE_ID,
                    PACKET_SEQUENCE,
                )
                .with_unsigned(trace_packet_field::SEQUENCE_FLAGS, SEQUENCE_STATE_CLEARED)
                .with_message(trace_packet_field::TRACE_PACKET_DEFAULTS, &packet_defaults),
        );
        append_a_track(
            file_bytes,
            TRACK_OF_THE_PROJECT,
            &what_it_is_of.comp_name,
            None,
        );
        Self {
            began_at_monotonic_ns: clocks.monotonic_ns,
            what_it_is_of,
            names: NamesOfARecording::default(),
            node_of_each_track_written: HashMap::new(),
        }
    }

    /// Append `finished_node_run` to `file_bytes` as a slice on its node's track, which
    /// `node_of_the_row` names the first time.
    pub(super) fn append_a_node_run(
        &mut self,
        finished_node_run: &FinishedNodeRun,
        node_of_the_row: impl FnOnce() -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        let FinishedNodeRun {
            row,
            measured:
                MeasuredNodeRun {
                    began_at_ns,
                    elapsed_ns,
                    thread_processor_time_ns,
                    tick,
                },
        } = *finished_node_run;
        let track = FIRST_TRACK_OF_A_NODE + u64::from(row.0);
        let node = self
            .node_of_each_track_written
            .entry(row)
            .or_insert_with(|| {
                let node = node_of_the_row();
                let node = NodeAsItsTrackNamesIt {
                    node_uuid: node
                        .as_ref()
                        .and_then(|node| Some(node.node_uuid?.to_string())),
                    node_name: node.map_or_else(|| "unknown".to_owned(), |node| node.node_name),
                };
                append_a_track(
                    file_bytes,
                    track,
                    &node.node_name,
                    Some(TRACK_OF_THE_PROJECT),
                );
                node
            });
        let mut facts = Vec::with_capacity(5);
        if let Some(tick) = tick {
            let tick_counts = match tick.counts {
                WhatARecordedTickCounts::AnIntervalOfItsOwn => {
                    WhatARecordedTickCountsOnTheWire::Interval
                }
                WhatARecordedTickCounts::TheProjectsBeat => WhatARecordedTickCountsOnTheWire::Beat,
                WhatARecordedTickCounts::TheProjectsSteps => WhatARecordedTickCountsOnTheWire::Step,
            }
            .as_str();
            facts.extend([
                (FactName::Tick, FactValue::Signed(tick.index)),
                (FactName::TickCounts, FactValue::Text(tick_counts)),
                (FactName::BeatEpoch, FactValue::Unsigned(tick.beat_epoch)),
            ]);
        }
        if let Some(thread_processor_time_ns) = thread_processor_time_ns {
            facts.push((
                FactName::ThreadProcessorTimeNs,
                FactValue::Unsigned(thread_processor_time_ns),
            ));
        }
        if let Some(node_uuid) = &node.node_uuid {
            facts.push((FactName::Node, FactValue::Text(node_uuid)));
        }
        self.names.append_a_slice(
            file_bytes,
            SliceOfARecording {
                track,
                name: &node.node_name,
                begins_at_ns: began_at_ns.saturating_sub(self.began_at_monotonic_ns),
                lasts_ns: elapsed_ns,
                facts: &facts,
            },
        );
    }

    /// Append what the recording is of and how it ended to `file_bytes`, as one slice as long as
    /// the recording on the project's own track.
    pub(super) fn append_the_end(&mut self, end: EndOfARecording, file_bytes: &mut Vec<u8>) {
        let WhatARecordingIsOf {
            project_id,
            project_name,
            comp_name,
            beat,
            graphics_device,
        } = &self.what_it_is_of;
        let mut facts = vec![
            (FactName::ProjectId, FactValue::Text(project_id)),
            (FactName::ProjectName, FactValue::Text(project_name)),
            (FactName::CompName, FactValue::Text(comp_name)),
        ];
        if let Some(beat) = beat {
            facts.extend([
                (
                    FactName::BeatFrames,
                    FactValue::Unsigned(beat.frames().into()),
                ),
                (
                    FactName::BeatPerSeconds,
                    FactValue::Unsigned(beat.per_seconds().into()),
                ),
            ]);
        }
        if let Some(graphics_device) = graphics_device {
            facts.extend([
                (
                    FactName::GraphicsDevice,
                    FactValue::Text(&graphics_device.name),
                ),
                (
                    FactName::GraphicsDriver,
                    FactValue::Text(&graphics_device.driver),
                ),
            ]);
        }
        facts.extend([
            (
                FactName::RuntimeVersion,
                FactValue::Text(env!("CARGO_PKG_VERSION")),
            ),
            (
                FactName::EventsRecorded,
                FactValue::Unsigned(end.events_recorded),
            ),
            (FactName::EventsLost, FactValue::Unsigned(end.events_lost)),
            (
                FactName::EndedBecause,
                FactValue::Text(end.ended_because.as_str()),
            ),
        ]);
        self.names.append_a_slice(
            file_bytes,
            SliceOfARecording {
                track: TRACK_OF_THE_PROJECT,
                name: "Recording",
                begins_at_ns: 0,
                lasts_ns: end.recorded_for_ns,
                facts: &facts,
            },
        );
    }
}

/// One bar of a recording: when it began, since the recording did, and what is known of it.
struct SliceOfARecording<'a> {
    track: u64,
    name: &'a str,
    begins_at_ns: u64,
    lasts_ns: u64,
    facts: &'a [(FactName, FactValue<'a>)],
}

#[derive(Debug, Clone, Copy)]
enum FactValue<'a> {
    Unsigned(u64),
    Signed(i64),
    Text(&'a str),
}

/// The names a recording's packets refer to by number.
#[derive(Default)]
struct NamesOfARecording {
    event_names: NumberedNames,
    fact_names: NumberedNames,
    fact_texts: NumberedNames,
}

impl NamesOfARecording {
    fn append_a_slice(&mut self, file_bytes: &mut Vec<u8>, slice: SliceOfARecording<'_>) {
        let mut begins = ProtobufMessage::new()
            .with_unsigned(track_event_field::TYPE, SLICE_BEGIN)
            .with_unsigned(
                track_event_field::NAME_IID,
                self.event_names.number_of(slice.name),
            )
            .with_unsigned(track_event_field::TRACK_UUID, slice.track);
        for (name, value) in slice.facts {
            begins = begins.with_message(
                track_event_field::DEBUG_ANNOTATIONS,
                &self.fact(*name, *value),
            );
        }
        let begins = self.stated_in(event_packet(slice.begins_at_ns, &begins));
        append_a_packet(file_bytes, &begins);
        let ends = ProtobufMessage::new()
            .with_unsigned(track_event_field::TYPE, SLICE_END)
            .with_unsigned(track_event_field::TRACK_UUID, slice.track);
        append_a_packet(
            file_bytes,
            &event_packet(slice.begins_at_ns.saturating_add(slice.lasts_ns), &ends),
        );
    }

    fn fact(&mut self, name: FactName, value: FactValue<'_>) -> ProtobufMessage {
        let fact = ProtobufMessage::new().with_unsigned(
            debug_annotation_field::NAME_IID,
            self.fact_names.number_of(name.words()),
        );
        match value {
            FactValue::Unsigned(value) => {
                fact.with_unsigned(debug_annotation_field::UINT_VALUE, value)
            }
            FactValue::Signed(value) => fact.with_signed(debug_annotation_field::INT_VALUE, value),
            FactValue::Text(text) => fact.with_unsigned(
                debug_annotation_field::STRING_VALUE_IID,
                self.fact_texts.number_of(text),
            ),
        }
    }

    /// `packet` with the names no packet stated before it in its `interned_data`.
    fn stated_in(&mut self, packet: ProtobufMessage) -> ProtobufMessage {
        let mut interned_data = ProtobufMessage::new();
        for (field, names) in [
            (interned_data_field::EVENT_NAMES, &mut self.event_names),
            (
                interned_data_field::DEBUG_ANNOTATION_NAMES,
                &mut self.fact_names,
            ),
            (
                interned_data_field::DEBUG_ANNOTATION_STRING_VALUES,
                &mut self.fact_texts,
            ),
        ] {
            for (number, name) in names.not_stated_yet.drain(..) {
                interned_data = interned_data.with_message(
                    field,
                    &ProtobufMessage::new()
                        .with_unsigned(interned_name_field::IID, number)
                        .with_text(interned_name_field::NAME, &name),
                );
            }
        }
        if interned_data.is_empty() {
            packet
        } else {
            packet.with_message(trace_packet_field::INTERNED_DATA, &interned_data)
        }
    }
}

/// Names each given a number the first time it is asked for.
#[derive(Default)]
struct NumberedNames {
    numbers: HashMap<String, u64>,
    /// The names numbered since a packet last stated them.
    not_stated_yet: Vec<(u64, String)>,
}

impl NumberedNames {
    fn number_of(&mut self, name: &str) -> u64 {
        if let Some(number) = self.numbers.get(name) {
            return *number;
        }
        let number = self.numbers.len() as u64 + 1;
        self.numbers.insert(name.to_owned(), number);
        self.not_stated_yet.push((number, name.to_owned()));
        number
    }
}

fn event_packet(at_ns: u64, track_event: &ProtobufMessage) -> ProtobufMessage {
    ProtobufMessage::new()
        .with_unsigned(trace_packet_field::TIMESTAMP, at_ns)
        .with_message(trace_packet_field::TRACK_EVENT, track_event)
        .with_unsigned(
            trace_packet_field::TRUSTED_PACKET_SEQUENCE_ID,
            PACKET_SEQUENCE,
        )
        .with_unsigned(trace_packet_field::SEQUENCE_FLAGS, SEQUENCE_NEEDS_ITS_STATE)
}

fn append_a_track(file_bytes: &mut Vec<u8>, track: u64, name: &str, parent_track: Option<u64>) {
    let mut track_descriptor = ProtobufMessage::new()
        .with_unsigned(track_descriptor_field::UUID, track)
        .with_text(track_descriptor_field::NAME, name);
    if let Some(parent_track) = parent_track {
        track_descriptor =
            track_descriptor.with_unsigned(track_descriptor_field::PARENT_UUID, parent_track);
    }
    append_a_packet(
        file_bytes,
        &ProtobufMessage::new()
            .with_message(trace_packet_field::TRACK_DESCRIPTOR, &track_descriptor)
            .with_unsigned(
                trace_packet_field::TRUSTED_PACKET_SEQUENCE_ID,
                PACKET_SEQUENCE,
            ),
    );
}

/// `packet` appended as the file's next `Trace.packet`.
fn append_a_packet(file_bytes: &mut Vec<u8>, packet: &ProtobufMessage) {
    ProtobufMessage::new()
        .with_message(trace_field::PACKET, packet)
        .append_to(file_bytes);
}
