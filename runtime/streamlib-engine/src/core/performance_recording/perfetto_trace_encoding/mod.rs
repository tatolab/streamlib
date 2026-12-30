// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The part of Perfetto's trace format a recording is written in, encoded as protobuf by hand.
//!
//! The field numbers are those of `protos/perfetto/trace` in Perfetto's repository. Each packet
//! stands alone in the file, so a file cut short still opens with every packet before the cut.

mod protobuf_message;

use std::collections::HashMap;
use std::sync::Arc;

use protobuf_message::ProtobufMessage;
use streamlib_runtime_client_contract::local_api_wire_contract::WhyARecordingEndedOnTheWire;

use super::finished_node_run::{FinishedNodeRun, WhatARecordedTickCounts};
use super::performance_recorder_of_one_project::{NodeOfARow, RowOfANodeInRecordings};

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

/// The project a recording is of, as its file names it.
#[derive(Debug, Clone)]
pub(super) struct ProjectNamedInItsRecording {
    pub(super) project_id: String,
    pub(super) display_name: String,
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
    project: ProjectNamedInItsRecording,
    event_name_numbers: HashMap<String, u64>,
    fact_name_numbers: HashMap<FactName, u64>,
    fact_text_numbers: HashMap<String, u64>,
    node_of_each_track_written: HashMap<RowOfANodeInRecordings, Arc<NodeAsItsTrackNamesIt>>,
}

struct NodeAsItsTrackNamesIt {
    node_name: String,
    node_uuid: Option<String>,
}

impl PerfettoTraceEncoder {
    /// An encoder of the recording of `project` that began at `clocks`, with the packets that
    /// open its file appended to `file_bytes`.
    pub(super) fn opening_the_file(
        project: ProjectNamedInItsRecording,
        clocks: ClocksAsARecordingBegan,
        file_bytes: &mut Vec<u8>,
    ) -> Self {
        let clock_reading = |clock: u64, timestamp: u64| {
            ProtobufMessage::new()
                .with_unsigned(1, clock)
                .with_unsigned(2, timestamp)
        };
        let clock_snapshot = ProtobufMessage::new()
            .with_message(1, &clock_reading(CLOCK_SINCE_THE_RECORDING_BEGAN, 0))
            .with_message(
                1,
                &clock_reading(PERFETTO_CLOCK_MONOTONIC, clocks.monotonic_ns),
            )
            .with_message(
                1,
                &clock_reading(PERFETTO_CLOCK_BOOTTIME, clocks.since_boot_ns),
            );
        let packet_defaults =
            ProtobufMessage::new().with_unsigned(58, CLOCK_SINCE_THE_RECORDING_BEGAN);
        append_a_packet(
            file_bytes,
            &ProtobufMessage::new()
                .with_message(6, &clock_snapshot)
                .with_unsigned(10, PACKET_SEQUENCE)
                .with_unsigned(13, SEQUENCE_STATE_CLEARED)
                .with_message(59, &packet_defaults),
        );
        append_a_track(
            file_bytes,
            TRACK_OF_THE_PROJECT,
            &project.display_name,
            None,
        );
        Self {
            began_at_monotonic_ns: clocks.monotonic_ns,
            project,
            event_name_numbers: HashMap::new(),
            fact_name_numbers: HashMap::new(),
            fact_text_numbers: HashMap::new(),
            node_of_each_track_written: HashMap::new(),
        }
    }

    /// Append `finished_node_run` to `file_bytes` as a slice on its node's track, which
    /// `node_of_the_row` names the first time.
    pub(super) fn append_a_node_run(
        &mut self,
        finished_node_run: &FinishedNodeRun,
        node_of_the_row: impl FnOnce() -> NodeOfARow,
        file_bytes: &mut Vec<u8>,
    ) {
        let FinishedNodeRun {
            row,
            began_at_ns,
            elapsed_ns,
            thread_processor_time_ns,
            tick,
        } = *finished_node_run;
        let track = FIRST_TRACK_OF_A_NODE + u64::from(row.0);
        let node = Arc::clone(
            self.node_of_each_track_written
                .entry(row)
                .or_insert_with(|| {
                    let NodeOfARow {
                        node_uuid,
                        node_name,
                    } = node_of_the_row();
                    append_a_track(file_bytes, track, &node_name, Some(TRACK_OF_THE_PROJECT));
                    Arc::new(NodeAsItsTrackNamesIt {
                        node_name,
                        node_uuid: node_uuid.map(|node_uuid| node_uuid.to_string()),
                    })
                }),
        );
        let mut names_first_used = NamesFirstUsedByAPacket::default();
        let mut facts = Vec::with_capacity(5);
        if let Some(tick) = tick {
            facts.push(self.fact(&mut names_first_used, FactName::Tick, |fact| {
                fact.with_signed(4, tick.index)
            }));
            let tick_counts = match tick.counts {
                WhatARecordedTickCounts::AnIntervalOfItsOwn => "interval",
                WhatARecordedTickCounts::TheProjectsBeat => "beat",
                WhatARecordedTickCounts::TheProjectsSteps => "step",
            };
            facts.push(self.text_fact(&mut names_first_used, FactName::TickCounts, tick_counts));
            facts.push(
                self.fact(&mut names_first_used, FactName::BeatEpoch, |fact| {
                    fact.with_unsigned(3, tick.beat_epoch)
                }),
            );
        }
        if let Some(thread_processor_time_ns) = thread_processor_time_ns {
            facts.push(self.fact(
                &mut names_first_used,
                FactName::ThreadProcessorTimeNs,
                |fact| fact.with_unsigned(3, thread_processor_time_ns),
            ));
        }
        if let Some(node_uuid) = &node.node_uuid {
            facts.push(self.text_fact(&mut names_first_used, FactName::Node, node_uuid));
        }
        let slice = SliceOfARecording {
            track,
            name: &node.node_name,
            begins_at_ns: began_at_ns.saturating_sub(self.began_at_monotonic_ns),
            lasts_ns: elapsed_ns,
            facts: &facts,
        };
        self.append_a_slice(file_bytes, slice, names_first_used);
    }

    /// Append how the recording ended to `file_bytes`, as one slice as long as the recording on
    /// the project's own track.
    pub(super) fn append_the_end(&mut self, end: EndOfARecording, file_bytes: &mut Vec<u8>) {
        let mut names_first_used = NamesFirstUsedByAPacket::default();
        let ended_because = match end.ended_because {
            WhyARecordingEndedOnTheWire::Stopped => "stopped",
            WhyARecordingEndedOnTheWire::ReachedItsLimit => "reached_its_limit",
            WhyARecordingEndedOnTheWire::RuntimeShutDown => "runtime_shut_down",
            WhyARecordingEndedOnTheWire::Other => "other",
        };
        let project_id = self.project.project_id.clone();
        let facts = [
            self.text_fact(&mut names_first_used, FactName::ProjectId, &project_id),
            self.text_fact(
                &mut names_first_used,
                FactName::RuntimeVersion,
                env!("CARGO_PKG_VERSION"),
            ),
            self.fact(&mut names_first_used, FactName::EventsRecorded, |fact| {
                fact.with_unsigned(3, end.events_recorded)
            }),
            self.fact(&mut names_first_used, FactName::EventsLost, |fact| {
                fact.with_unsigned(3, end.events_lost)
            }),
            self.text_fact(&mut names_first_used, FactName::EndedBecause, ended_because),
        ];
        let slice = SliceOfARecording {
            track: TRACK_OF_THE_PROJECT,
            name: "Recording",
            begins_at_ns: 0,
            lasts_ns: end.recorded_for_ns,
            facts: &facts,
        };
        self.append_a_slice(file_bytes, slice, names_first_used);
    }

    fn append_a_slice(
        &mut self,
        file_bytes: &mut Vec<u8>,
        slice: SliceOfARecording<'_>,
        mut names_first_used: NamesFirstUsedByAPacket,
    ) {
        let name_number = number_of_a_name(
            &mut self.event_name_numbers,
            slice.name,
            &mut names_first_used.event_names,
        );
        let mut begins = ProtobufMessage::new()
            .with_unsigned(9, SLICE_BEGIN)
            .with_unsigned(10, name_number)
            .with_unsigned(11, slice.track);
        for fact in slice.facts {
            begins = begins.with_message(4, fact);
        }
        append_a_packet(
            file_bytes,
            &names_first_used.stated_in(event_packet(slice.begins_at_ns, &begins)),
        );
        let ends = ProtobufMessage::new()
            .with_unsigned(9, SLICE_END)
            .with_unsigned(11, slice.track);
        append_a_packet(
            file_bytes,
            &event_packet(slice.begins_at_ns.saturating_add(slice.lasts_ns), &ends),
        );
    }

    fn fact(
        &mut self,
        names_first_used: &mut NamesFirstUsedByAPacket,
        name: FactName,
        with_its_value: impl FnOnce(ProtobufMessage) -> ProtobufMessage,
    ) -> ProtobufMessage {
        let next_number = self.fact_name_numbers.len() as u64 + 1;
        let name_number = *self.fact_name_numbers.entry(name).or_insert_with(|| {
            names_first_used
                .fact_names
                .push((next_number, name.words().to_owned()));
            next_number
        });
        with_its_value(ProtobufMessage::new().with_unsigned(1, name_number))
    }

    fn text_fact(
        &mut self,
        names_first_used: &mut NamesFirstUsedByAPacket,
        name: FactName,
        text: &str,
    ) -> ProtobufMessage {
        let text_number = number_of_a_name(
            &mut self.fact_text_numbers,
            text,
            &mut names_first_used.fact_texts,
        );
        self.fact(names_first_used, name, |fact| {
            fact.with_unsigned(17, text_number)
        })
    }
}

/// One bar of a recording: when it began, since the recording did, and what is known of it.
struct SliceOfARecording<'a> {
    track: u64,
    name: &'a str,
    begins_at_ns: u64,
    lasts_ns: u64,
    facts: &'a [ProtobufMessage],
}

/// The names a packet is the first to refer to, each with its number, which it states.
#[derive(Default)]
struct NamesFirstUsedByAPacket {
    event_names: Vec<(u64, String)>,
    fact_names: Vec<(u64, String)>,
    fact_texts: Vec<(u64, String)>,
}

impl NamesFirstUsedByAPacket {
    /// `packet` with these names stated in its `interned_data`.
    fn stated_in(&self, packet: ProtobufMessage) -> ProtobufMessage {
        let mut interned_data = ProtobufMessage::new();
        for (field, names) in [
            (2, &self.event_names),
            (3, &self.fact_names),
            (29, &self.fact_texts),
        ] {
            for (number, name) in names {
                interned_data = interned_data.with_message(
                    field,
                    &ProtobufMessage::new()
                        .with_unsigned(1, *number)
                        .with_text(2, name),
                );
            }
        }
        if interned_data.is_empty() {
            packet
        } else {
            packet.with_message(12, &interned_data)
        }
    }
}

/// The number of `name` in `numbers`, given one and noted in `first_used` when it has none.
fn number_of_a_name(
    numbers: &mut HashMap<String, u64>,
    name: &str,
    first_used: &mut Vec<(u64, String)>,
) -> u64 {
    if let Some(number) = numbers.get(name) {
        return *number;
    }
    let number = numbers.len() as u64 + 1;
    numbers.insert(name.to_owned(), number);
    first_used.push((number, name.to_owned()));
    number
}

fn event_packet(at_ns: u64, track_event: &ProtobufMessage) -> ProtobufMessage {
    ProtobufMessage::new()
        .with_unsigned(8, at_ns)
        .with_message(11, track_event)
        .with_unsigned(10, PACKET_SEQUENCE)
        .with_unsigned(13, SEQUENCE_NEEDS_ITS_STATE)
}

fn append_a_track(file_bytes: &mut Vec<u8>, track: u64, name: &str, parent_track: Option<u64>) {
    let mut track_descriptor = ProtobufMessage::new()
        .with_unsigned(1, track)
        .with_text(2, name);
    if let Some(parent_track) = parent_track {
        track_descriptor = track_descriptor.with_unsigned(5, parent_track);
    }
    append_a_packet(
        file_bytes,
        &ProtobufMessage::new()
            .with_message(60, &track_descriptor)
            .with_unsigned(10, PACKET_SEQUENCE),
    );
}

/// `packet` appended as the file's next `Trace.packet`.
fn append_a_packet(file_bytes: &mut Vec<u8>, packet: &ProtobufMessage) {
    ProtobufMessage::new()
        .with_message(1, packet)
        .append_to(file_bytes);
}
