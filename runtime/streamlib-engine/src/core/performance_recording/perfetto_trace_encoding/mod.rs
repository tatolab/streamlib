// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The part of Perfetto's trace format a recording is written in, encoded as protobuf by hand.
//!
//! Each packet stands alone in the file, so a file cut short still opens with every packet before the cut.

mod blocks_and_values;
mod figures_of_processes;
mod figures_of_the_graphics_card;
mod kinds_of_tracks;
mod messages;
mod moments;
pub(super) mod perfetto_field_numbers;
mod times_of_threads;

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::ops::{Bound, RangeInclusive};

use super::protobuf_message::ProtobufMessage;
use blocks_and_values::TrackOfBlocksOrValues;
pub(super) use kinds_of_tracks::kind_of_the_track;
use kinds_of_tracks::*;
use messages::ArrowsOfAnEvent;
use moments::TrackOfMoments;
use perfetto_field_numbers::{
    clock_field, clock_snapshot_field, debug_annotation_field, interned_data_field,
    interned_name_field, trace_field, trace_packet_defaults_field, trace_packet_field,
    track_descriptor_field, track_event_field,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    GraphicsCardDuringARecording, HowThreadsWereSeenOnTheirCores, WhatARecordedTickCountsOnTheWire,
    WhyARecordingEndedOnTheWire,
};

use super::blocks_and_values_of_a_node::FinishedBlockOrValueOfANode;
use super::finished_engine_work::{EngineWork, FinishedEngineWork, ThreadOfThisProcess};
use super::finished_events_awaiting_their_file::FinishedEventOfARecording;
use super::finished_graphics_passes::{FinishedGraphicsPasses, QueueARecordedPassRanOn};
use super::finished_node_run::{
    FinishedNodeRun, MeasuredNodeRun, TickOfARecordedRun, WhatARecordedTickCounts,
};
use super::performance_recorder_of_one_project::{NodeOfARow, RowOfANodeInRecordings};
use super::processes_of_the_project::{FigureOfAProcess, WhoseProcess};
use super::readings_of_the_graphics_card::FigureOfTheGraphicsCard;
use super::saved_performance_recordings::WhatARecordingIsOf;
use super::threads_of_the_project_on_their_cores::ThreadOfANode;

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
pub(super) const SLICE_BEGIN: u64 = 1;
pub(super) const SLICE_END: u64 = 2;
pub(super) const INSTANT: u64 = 3;
pub(super) const COUNTER: u64 = 4;

/// The names of a run's facts, in Perfetto's query language read as `debug.<name>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum FactName {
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
    GraphicsClockOffByAtMostNs,
    Submission,
    MovedByAtMostNs,
    Raised,
    ItsProcessDied,
    Channel,
    Input,
    Messages,
    Level,
    Target,
    Author,
    AuthorKind,
    CoreItBeganOn,
    CoreItEndedOn,
    ThreadsOnCores,
}

impl FactName {
    pub(super) fn words(self) -> &'static str {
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
            Self::GraphicsClockOffByAtMostNs => "graphics_clock_off_by_at_most_ns",
            Self::Submission => "submission",
            Self::MovedByAtMostNs => "moved_by_at_most_ns",
            Self::Raised => "raised",
            Self::ItsProcessDied => "its_process_died",
            Self::Channel => "channel",
            Self::Input => "input",
            Self::Messages => "messages",
            Self::Level => "level",
            Self::Target => "target",
            Self::Author => "author",
            Self::AuthorKind => "author_kind",
            Self::CoreItBeganOn => "core_it_began_on",
            Self::CoreItEndedOn => "core_it_ended_on",
            Self::ThreadsOnCores => "threads_on_cores",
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
    pub(super) graphics_card: Option<GraphicsCardDuringARecording>,
    pub(super) threads_on_cores: HowThreadsWereSeenOnTheirCores,
}

/// A recording's packets, each name written once and referred to by its number after.
pub(super) struct PerfettoTraceEncoder {
    began_at_monotonic_ns: u64,
    what_it_is_of: WhatARecordingIsOf,
    names: NamesOfARecording,
    node_of_each_track_written: HashMap<RowOfANodeInRecordings, NodeAsItsTrackNamesIt>,
    submissions_on_each_track_of_passes: HashMap<u64, SubmissionsOnATrackOfPasses>,
    tracks_of_engine_work_written: HashMap<TrackOfEngineWork, u64>,
    tracks_of_blocks_and_values_written: HashMap<TrackOfBlocksOrValues, u64>,
    tracks_of_messages_written: HashMap<RowOfANodeInRecordings, u64>,
    tracks_of_moments_written: HashMap<TrackOfMoments, u64>,
    tracks_of_the_cards_figures_written: HashMap<FigureOfTheGraphicsCard, u64>,
    tracks_of_threads_written: HashMap<ThreadOfANode, u64>,
    tracks_of_processes_written: HashMap<WhoseProcess, u64>,
    tracks_of_figures_of_processes_written: HashMap<(WhoseProcess, FigureOfAProcess), u64>,
    graphics_card: Option<GraphicsCardDuringARecording>,
    /// The furthest the card's clock may have been from the machine's; `None` with no pass.
    graphics_clock_off_by_at_most_ns: Option<u64>,
}

/// A track of one kind of the engine's work for a node. What takes time has one for each thread
/// that did it, as two may overlap; Perfetto shows those of one name together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TrackOfEngineWork {
    Waits(RowOfANodeInRecordings, ThreadOfThisProcess),
    ShaderCompiles(RowOfANodeInRecordings, ThreadOfThisProcess),
    Submissions(RowOfANodeInRecordings),
    FramesInFlight(RowOfANodeInRecordings),
}

impl TrackOfEngineWork {
    fn of(finished: &FinishedEngineWork) -> Self {
        let FinishedEngineWork { row, thread, .. } = *finished;
        match finished.work {
            EngineWork::WaitOnTheGraphicsCard => Self::Waits(row, thread),
            EngineWork::ShaderCompile(_) => Self::ShaderCompiles(row, thread),
            EngineWork::Submission(_) => Self::Submissions(row),
            EngineWork::FramesInFlight(_) => Self::FramesInFlight(row),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Waits(..) => TRACK_NAME_OF_WAITS,
            Self::ShaderCompiles(..) => TRACK_NAME_OF_SHADER_COMPILES,
            Self::Submissions(_) => TRACK_NAME_OF_SUBMISSIONS,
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

/// When the latest submissions on a track of passes ran, since the recording began: their
/// beginnings, each with its end.
#[derive(Debug, Default)]
struct SubmissionsOnATrackOfPasses(BTreeMap<u64, u64>);

impl SubmissionsOnATrackOfPasses {
    /// How many are kept: more than a node ever has on the card at once.
    const MOST_KEPT: usize = 64;

    /// The part of `began_at_ns` to `finished_at_ns`, when a submission ran, no other on the track
    /// has: the card may take one up while the one before it still runs, and one that ran before
    /// another may be read after it.
    fn part_left_to(&mut self, began_at_ns: u64, finished_at_ns: u64) -> RangeInclusive<u64> {
        let Self(kept) = self;
        let at_latest = kept
            .range((Bound::Excluded(began_at_ns), Bound::Unbounded))
            .next()
            .map_or(u64::MAX, |(next_began_at_ns, _)| next_began_at_ns - 1);
        let at_earliest = kept
            .range(..=began_at_ns)
            .next_back()
            .map_or(0, |(_, finished_at_ns)| *finished_at_ns)
            .min(at_latest);
        let part = began_at_ns.clamp(at_earliest, at_latest)
            ..=finished_at_ns.clamp(at_earliest, at_latest);
        kept.insert(*part.start(), *part.end());
        if kept.len() > Self::MOST_KEPT {
            kept.pop_first();
        }
        part
    }
}

struct NodeAsItsTrackNamesIt {
    node_name: String,
    node_uuid: Option<String>,
}

/// The track of the node of `row` as it is named, written to `file_bytes` unless it is among
/// `written` already, before anything goes on it or under it.
fn track_of_the_node_written<'written>(
    written: &'written mut HashMap<RowOfANodeInRecordings, NodeAsItsTrackNamesIt>,
    row: RowOfANodeInRecordings,
    node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
    file_bytes: &mut Vec<u8>,
) -> &'written NodeAsItsTrackNamesIt {
    written.entry(row).or_insert_with(|| {
        let node = node_of_the_row(row);
        let node = NodeAsItsTrackNamesIt {
            node_uuid: node
                .as_ref()
                .and_then(|node| Some(node.node_uuid?.to_string())),
            node_name: node.map_or_else(|| "unknown".to_owned(), |node| node.row_name().to_owned()),
        };
        append_a_track_holding(
            node.node_uuid
                .as_deref()
                .map_or(WhatATrackHolds::Events, WhatATrackHolds::RunsOfTheNode),
            file_bytes,
            track_of_the_node(row),
            &node.node_name,
            Some(TRACK_OF_THE_PROJECT),
        );
        node
    })
}

/// The number of `its_track`, the next after those `written` where it is not among them, which
/// `write_it` then writes to the file; theirs begin at `first_track`.
fn track_written<Track: Eq + Hash>(
    written: &mut HashMap<Track, u64>,
    first_track: u64,
    its_track: Track,
    write_it: impl FnOnce(&Track, u64),
) -> u64 {
    if let Some(track) = written.get(&its_track) {
        return *track;
    }
    let track = first_track + written.len() as u64;
    write_it(&its_track, track);
    written.insert(its_track, track);
    track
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
            submissions_on_each_track_of_passes: HashMap::new(),
            tracks_of_engine_work_written: HashMap::new(),
            tracks_of_blocks_and_values_written: HashMap::new(),
            tracks_of_messages_written: HashMap::new(),
            tracks_of_moments_written: HashMap::new(),
            tracks_of_the_cards_figures_written: HashMap::new(),
            tracks_of_threads_written: HashMap::new(),
            tracks_of_processes_written: HashMap::new(),
            tracks_of_figures_of_processes_written: HashMap::new(),
            graphics_card: None,
            graphics_clock_off_by_at_most_ns: None,
        }
    }

    /// Append `event` to `file_bytes`, under its node's track, which `node_of_the_row` names the
    /// first time.
    pub(super) fn append_an_event(
        &mut self,
        event: &FinishedEventOfARecording,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        match event {
            FinishedEventOfARecording::NodeRun(run) => {
                self.append_a_node_run(run, node_of_the_row, file_bytes);
            }
            FinishedEventOfARecording::GraphicsPasses(passes) => {
                self.append_graphics_passes(passes, node_of_the_row, file_bytes);
            }
            FinishedEventOfARecording::EngineWork(work) => {
                self.append_engine_work(work, node_of_the_row, file_bytes);
            }
            FinishedEventOfARecording::BlockOrValue(block_or_value) => {
                self.append_a_block_or_value(block_or_value, node_of_the_row, file_bytes);
            }
            FinishedEventOfARecording::MarkedMessage(marked) => {
                self.append_a_marked_message(marked, node_of_the_row, file_bytes);
            }
            FinishedEventOfARecording::Moment(moment) => {
                self.append_a_moment(moment, node_of_the_row, file_bytes);
            }
            FinishedEventOfARecording::GraphicsCard(readings) => {
                self.append_the_cards_figures(readings, file_bytes);
            }
        }
    }

    /// Append `passes` to `file_bytes`, each a slice on the track of its node's passes on their
    /// queue.
    fn append_graphics_passes(
        &mut self,
        passes: &FinishedGraphicsPasses,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
        file_bytes: &mut Vec<u8>,
    ) {
        track_of_the_node_written(
            &mut self.node_of_each_track_written,
            passes.row,
            node_of_the_row,
            file_bytes,
        );
        let (first_track, track_name) = match passes.queue {
            QueueARecordedPassRanOn::Graphics => {
                (FIRST_TRACK_OF_A_NODES_GRAPHICS_PASSES, "graphics card")
            }
            QueueARecordedPassRanOn::Compute => (
                FIRST_TRACK_OF_A_NODES_COMPUTE_PASSES,
                "graphics card, compute queue",
            ),
            QueueARecordedPassRanOn::Transfer => (
                FIRST_TRACK_OF_A_NODES_TRANSFERS,
                "graphics card, transfer queue",
            ),
        };
        let track = first_track + u64::from(passes.row.0);
        let submissions = self
            .submissions_on_each_track_of_passes
            .entry(track)
            .or_insert_with(|| {
                append_a_track(
                    file_bytes,
                    track,
                    track_name,
                    Some(track_of_the_node(passes.row)),
                );
                SubmissionsOnATrackOfPasses::default()
            });
        self.graphics_clock_off_by_at_most_ns = self
            .graphics_clock_off_by_at_most_ns
            .max(Some(passes.clocks_off_by_at_most_ns));
        let facts_of_its_tick: Vec<_> = passes
            .tick
            .into_iter()
            .flat_map(facts_of_the_tick)
            .collect();
        let since_the_recording_began =
            |at_ns: u64| at_ns.saturating_sub(self.began_at_monotonic_ns);
        let part = submissions.part_left_to(
            since_the_recording_began(passes.began_at_ns()),
            since_the_recording_began(passes.finished_at_ns()),
        );
        for pass in &passes.passes {
            let ran_from_to =
                [pass.began_at_ns, pass.finished_at_ns()].map(since_the_recording_began);
            let [begins_at_ns, finished_at_ns] =
                ran_from_to.map(|at_ns| at_ns.clamp(*part.start(), *part.end()));
            let moved_by_at_most_ns = ran_from_to[0]
                .abs_diff(begins_at_ns)
                .max(ran_from_to[1].abs_diff(finished_at_ns));
            let mut facts = facts_of_its_tick.clone();
            if moved_by_at_most_ns > 0 {
                facts.push((
                    FactName::MovedByAtMostNs,
                    FactValue::Unsigned(moved_by_at_most_ns),
                ));
            }
            self.names.append_a_slice(
                file_bytes,
                SliceOfARecording {
                    track,
                    name: &pass.name,
                    begins_at_ns,
                    lasts_ns: finished_at_ns - begins_at_ns,
                    facts: &facts,
                },
            );
        }
    }

    /// Append `finished` to `file_bytes`, on the track of its kind under its node's.
    fn append_engine_work(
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
            EngineWork::ShaderCompile(name) => {
                self.names.append_a_slice(file_bytes, slice_named(name));
            }
            EngineWork::Submission(number) => {
                facts.push((FactName::Submission, FactValue::Unsigned(*number)));
                self.names
                    .append_an_instant(file_bytes, track, "submission", begins_at_ns, &facts);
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

    /// Append `finished_node_run` to `file_bytes` as a slice on its node's track.
    fn append_a_node_run(
        &mut self,
        finished_node_run: &FinishedNodeRun,
        node_of_the_row: impl FnOnce(RowOfANodeInRecordings) -> Option<NodeOfARow>,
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
                    ran_on,
                    ticks_skipped: _,
                },
            ref messages,
        } = *finished_node_run;
        let node = track_of_the_node_written(
            &mut self.node_of_each_track_written,
            row,
            node_of_the_row,
            file_bytes,
        );
        let mut facts = Vec::with_capacity(7);
        facts.extend(tick.into_iter().flat_map(facts_of_the_tick));
        if let Some(thread_processor_time_ns) = thread_processor_time_ns {
            facts.push((
                FactName::ThreadProcessorTimeNs,
                FactValue::Unsigned(thread_processor_time_ns),
            ));
        }
        for (fact, core) in [
            (FactName::CoreItBeganOn, ran_on.cores.it_began_on),
            (FactName::CoreItEndedOn, ran_on.cores.it_ended_on),
        ] {
            facts.extend(core.map(|core| (fact, FactValue::Unsigned(core.into()))));
        }
        if let Some(node_uuid) = &node.node_uuid {
            facts.push((FactName::Node, FactValue::Text(node_uuid)));
        }
        self.names.append_a_slice_with_arrows(
            file_bytes,
            SliceOfARecording {
                track: track_of_the_node(row),
                name: &node.node_name,
                begins_at_ns: began_at_ns.saturating_sub(self.began_at_monotonic_ns),
                lasts_ns: elapsed_ns,
                facts: &facts,
            },
            ArrowsOfAnEvent::of_a_run(messages),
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
            nodes: _,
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
            (
                FactName::ThreadsOnCores,
                FactValue::Text(end.threads_on_cores.as_str()),
            ),
        ]);
        if let Some(off_by_at_most_ns) = self.graphics_clock_off_by_at_most_ns {
            facts.push((
                FactName::GraphicsClockOffByAtMostNs,
                FactValue::Unsigned(off_by_at_most_ns),
            ));
        }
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

/// The name of an event, as its packet states it.
#[derive(Debug, Clone, Copy)]
enum NameOfAnEvent<'a> {
    /// One others have too, stated once in the file and referred to by its number.
    SharedWithOthers(&'a str),
    /// One no other is expected to have.
    SaidOnce(&'a str),
}

/// One packet that begins a bar or marks a point.
struct EventOfARecording<'a> {
    event_type: u64,
    track: u64,
    name: NameOfAnEvent<'a>,
    at_ns: u64,
    facts: &'a [(FactName, FactValue<'a>)],
    arrows: ArrowsOfAnEvent<'a>,
}

#[derive(Debug, Clone, Copy)]
enum FactValue<'a> {
    Unsigned(u64),
    Signed(i64),
    /// One of a few the file states once.
    Text(&'a str),
    /// One of any number, which nothing keeps.
    TextSaidOnce(&'a str),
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
        self.append_a_slice_with_arrows(file_bytes, slice, ArrowsOfAnEvent::default());
    }

    fn append_a_slice_with_arrows(
        &mut self,
        file_bytes: &mut Vec<u8>,
        slice: SliceOfARecording<'_>,
        arrows: ArrowsOfAnEvent<'_>,
    ) {
        self.append_an_event(
            file_bytes,
            EventOfARecording {
                event_type: SLICE_BEGIN,
                track: slice.track,
                name: NameOfAnEvent::SharedWithOthers(slice.name),
                at_ns: slice.begins_at_ns,
                facts: slice.facts,
                arrows,
            },
        );
        let ends = ProtobufMessage::new()
            .with_unsigned(track_event_field::TYPE, SLICE_END)
            .with_unsigned(track_event_field::TRACK_UUID, slice.track);
        append_a_packet(
            file_bytes,
            &event_packet(slice.begins_at_ns.saturating_add(slice.lasts_ns), &ends),
        );
    }

    fn append_an_instant(
        &mut self,
        file_bytes: &mut Vec<u8>,
        track: u64,
        name: &str,
        at_ns: u64,
        facts: &[(FactName, FactValue<'_>)],
    ) {
        self.append_an_event(
            file_bytes,
            EventOfARecording {
                event_type: INSTANT,
                track,
                name: NameOfAnEvent::SharedWithOthers(name),
                at_ns,
                facts,
                arrows: ArrowsOfAnEvent::default(),
            },
        );
    }

    fn append_an_event(&mut self, file_bytes: &mut Vec<u8>, event: EventOfARecording<'_>) {
        let EventOfARecording {
            event_type,
            track,
            name,
            at_ns,
            facts,
            arrows,
        } = event;
        let mut event = ProtobufMessage::new()
            .with_unsigned(track_event_field::TYPE, event_type)
            .with_unsigned(track_event_field::TRACK_UUID, track);
        event = match name {
            NameOfAnEvent::SharedWithOthers(name) => event.with_unsigned(
                track_event_field::NAME_IID,
                self.event_names.number_of(name),
            ),
            NameOfAnEvent::SaidOnce(name) => event.with_text(track_event_field::NAME, name),
        };
        for (name, value) in facts {
            event = event.with_message(
                track_event_field::DEBUG_ANNOTATIONS,
                &self.fact(*name, *value),
            );
        }
        let event = self.stated_in(event_packet(at_ns, &arrows.drawn_on(event)));
        append_a_packet(file_bytes, &event);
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
            FactValue::TextSaidOnce(text) => {
                fact.with_text(debug_annotation_field::STRING_VALUE, text)
            }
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

/// What the description of a node's track says before its UUID.
const BEFORE_THE_NODE_ID_IN_A_DESCRIPTION: &str = "The runs of the node ";

/// The node's UUID in the description of a track, when it is a node's.
pub(super) fn node_id_in_the_description(description: &[u8]) -> Option<String> {
    let node_id = std::str::from_utf8(description)
        .ok()?
        .strip_prefix(BEFORE_THE_NODE_ID_IN_A_DESCRIPTION)?;
    Some(uuid::Uuid::parse_str(node_id).ok()?.to_string())
}

fn track_of_the_node(row: RowOfANodeInRecordings) -> u64 {
    FIRST_TRACK_OF_A_NODE + u64::from(row.0)
}

fn facts_of_the_tick<'a>(tick: TickOfARecordedRun) -> [(FactName, FactValue<'a>); 3] {
    let tick_counts = match tick.counts {
        WhatARecordedTickCounts::AnIntervalOfItsOwn => WhatARecordedTickCountsOnTheWire::Interval,
        WhatARecordedTickCounts::TheProjectsBeat => WhatARecordedTickCountsOnTheWire::Beat,
        WhatARecordedTickCounts::TheProjectsSteps => WhatARecordedTickCountsOnTheWire::Step,
    }
    .as_str();
    [
        (FactName::Tick, FactValue::Signed(tick.index)),
        (FactName::TickCounts, FactValue::Text(tick_counts)),
        (FactName::BeatEpoch, FactValue::Unsigned(tick.beat_epoch)),
    ]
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

/// Append to `file_bytes` that `track` stands at `number` from `at_ns` on.
fn append_a_number(file_bytes: &mut Vec<u8>, track: u64, at_ns: u64, number: f64) {
    append_a_packet(
        file_bytes,
        &event_packet(
            at_ns,
            &ProtobufMessage::new()
                .with_unsigned(track_event_field::TYPE, COUNTER)
                .with_unsigned(track_event_field::TRACK_UUID, track)
                .with_double(track_event_field::DOUBLE_COUNTER_VALUE, number),
        ),
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WhatATrackHolds<'a> {
    /// The runs of the node of this UUID.
    RunsOfTheNode(&'a str),
    Events,
    Numbers,
}

fn append_a_track(file_bytes: &mut Vec<u8>, track: u64, name: &str, parent_track: Option<u64>) {
    append_a_track_holding(
        WhatATrackHolds::Events,
        file_bytes,
        track,
        name,
        parent_track,
    );
}

fn append_a_track_holding(
    holds: WhatATrackHolds<'_>,
    file_bytes: &mut Vec<u8>,
    track: u64,
    name: &str,
    parent_track: Option<u64>,
) {
    let mut track_descriptor = ProtobufMessage::new()
        .with_unsigned(track_descriptor_field::UUID, track)
        .with_text(track_descriptor_field::NAME, name);
    if let Some(parent_track) = parent_track {
        track_descriptor =
            track_descriptor.with_unsigned(track_descriptor_field::PARENT_UUID, parent_track);
    }
    track_descriptor = match holds {
        WhatATrackHolds::RunsOfTheNode(node_id) => track_descriptor.with_text(
            track_descriptor_field::DESCRIPTION,
            &format!("{BEFORE_THE_NODE_ID_IN_A_DESCRIPTION}{node_id}"),
        ),
        WhatATrackHolds::Events => track_descriptor,
        WhatATrackHolds::Numbers => {
            track_descriptor.with_message(track_descriptor_field::COUNTER, &ProtobufMessage::new())
        }
    };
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
