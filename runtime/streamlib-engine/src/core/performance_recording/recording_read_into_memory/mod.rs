// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A recording's file read back into memory, its events sorted by row, depth and time, so any
//! stretch of it is found without reading the file again.
//!
//! It reads what [`super::perfetto_trace_encoding`] writes and nothing else of Perfetto's format.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::num::NonZeroU16;
use std::path::Path;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    KindOfARecordedRow, MARK_OF_A_BLOCK_THAT_RAISED, MARK_OF_A_BLOCK_WHOSE_PROCESS_DIED,
    MARK_OF_A_POINT, WhatARecordedTickCountsOnTheWire, WorkOfAGraphicsPass,
};
use streamlib_runtime_client_contract::runtime_log_event::LogLevel;

use messages_between_blocks::{BlockByItsPlace, EndsOfAMessage, MessagesBetweenBlocks};

use super::core_a_thread_is_on::CoresOfARun;
use super::perfetto_trace_encoding::perfetto_field_numbers::{
    debug_annotation_field, interned_data_field, interned_name_field, trace_field,
    trace_packet_field, track_descriptor_field, track_event_field,
};
use super::perfetto_trace_encoding::{
    COUNTER, FactName, INSTANT, SLICE_BEGIN, SLICE_END, kind_of_the_track,
    node_id_in_the_description,
};
use super::protobuf_message::{
    ProtobufFieldValue, VarintRead, protobuf_fields_of, read_a_varint,
    tag_of_a_length_delimited_field, text_without_control_characters_of,
};
use super::work_counted_in_a_pass::CountOfAPass;

pub(super) mod messages_between_blocks;

/// The byte before the length of each packet in a recording's file.
const BYTE_BEFORE_EACH_PACKET: u8 = tag_of_a_length_delimited_field(trace_field::PACKET) as u8;

/// The largest file read. What is held of it takes about as much: 48 bytes for each block
/// and 16 for each end of a message, which take about 60 and 10 of it, and about 200 more for what
/// the graphics card did in a pass, which takes about 60.
const MOST_BYTES_READ: u64 = 1_000_000_000;

/// The facts a block keeps, of all its packet states, but for each count of its graphics work.
const FACTS_READ: [FactName; 13] = [
    FactName::Tick,
    FactName::TickCounts,
    FactName::BeatEpoch,
    FactName::ThreadProcessorTimeNs,
    FactName::Raised,
    FactName::ItsProcessDied,
    FactName::Messages,
    FactName::EventsLost,
    FactName::Node,
    FactName::Level,
    FactName::CoreItBeganOn,
    FactName::CoreItEndedOn,
    FactName::WhatItDraws,
];

/// The facts the end of a recording's file states of all of it, but for how many events were lost.
const FACTS_OF_THE_WHOLE_RECORDING: [FactName; 11] = [
    FactName::ProjectId,
    FactName::ProjectName,
    FactName::CompName,
    FactName::BeatFrames,
    FactName::BeatPerSeconds,
    FactName::GraphicsDevice,
    FactName::GraphicsDriver,
    FactName::RuntimeVersion,
    FactName::EventsRecorded,
    FactName::EndedBecause,
    FactName::CountsGraphicsWork,
];

/// What a tick may count.
pub(super) const WHAT_TICKS_COUNT: [WhatARecordedTickCountsOnTheWire; 3] = [
    WhatARecordedTickCountsOnTheWire::Beat,
    WhatARecordedTickCountsOnTheWire::Step,
    WhatARecordedTickCountsOnTheWire::Interval,
];

/// Every event of a recording.
#[derive(Debug, Default)]
pub(super) struct RecordingInMemory {
    /// How long it is, to the end of its last event at least.
    pub(super) lasted_ns: u64,
    /// Its rows, each after the one it is under.
    pub(super) rows: Vec<RowInMemory>,
    /// The names its blocks refer to by index.
    pub(super) names: Vec<String>,
    pub(super) messages: MessagesBetweenBlocks,
    /// What the passes of each name drew on each row, where their node said, by the row and the
    /// index of the name.
    pub(super) drawn_by_passes: HashMap<(u32, u32), BTreeSet<String>>,
    /// Each pair of cores a run began and ended on, once.
    cores_of_runs: Vec<CoresOfARun>,
    pub(super) says_of_itself: WhatAFileSaysOfItsRecording,
}

/// What a recording's file says of all of it.
#[derive(Debug, Default)]
pub(super) struct WhatAFileSaysOfItsRecording {
    /// What an export put before the recording, as the JSON it is.
    pub(super) put_there_by_an_export: Option<Vec<u8>>,
    /// Where in the file the recording begins: past what an export put before it.
    pub(super) begins_at_byte: u64,
    /// Whether the file holds the recording's end, which one cut short does not.
    pub(super) holds_its_end: bool,
    numbers: HashMap<FactName, u64>,
    texts: HashMap<FactName, String>,
}

impl WhatAFileSaysOfItsRecording {
    /// The number its end states as `fact`; `None` where it states none, as that of one whose
    /// runtime was gone before it ended.
    pub(super) fn number(&self, fact: FactName) -> Option<u64> {
        self.numbers.get(&fact).copied()
    }

    /// The text its end states as `fact`; `None` where it states none.
    pub(super) fn text(&self, fact: FactName) -> Option<&str> {
        self.texts.get(&fact).map(String::as_str)
    }
}

#[derive(Debug)]
pub(super) struct RowInMemory {
    pub(super) name: String,
    pub(super) kind: KindOfARecordedRow,
    pub(super) under: Option<u32>,
    pub(super) node_id: Option<String>,
    /// The blocks and points inside of no other, then those inside of one, and so on. Those of one
    /// depth are in the order they began and each ends before the next begins.
    pub(super) blocks_by_depth: Vec<Vec<BlockInMemory>>,
    /// The numbers it holds, each with when it was so, in that order.
    pub(super) numbers: Vec<(u64, f64)>,
    /// What the graphics card did in each of its blocks that says so, by that block's place among
    /// the row's, in that order.
    works: Vec<(u32, WorkOfAGraphicsPass)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct BlockInMemory {
    pub(super) began_after_ns: u64,
    pub(super) lasted_ns: u64,
    /// Its tick's index, where `tick_counts` says it was on one.
    pub(super) tick_index: i64,
    pub(super) name: u32,
    pub(super) beat_epoch: u32,
    /// How many messages were passed over or lost at it, or how many events were lost in it.
    pub(super) messages: u32,
    pub(super) processor_time: ProcessorTimeInMemory,
    /// The number a client reads what its tick counts as; 0 for a block on none.
    pub(super) tick_counts: u8,
    /// The `MARK_OF_A_…` numbers of what holds of it, together.
    pub(super) marks: u8,
    /// How severe the line it is of the project's log is.
    pub(super) level: Option<LogLevel>,
    /// The place of its cores among the recording's `cores_of_runs`, which every other block
    /// shares: a block is kept small, as a recording holds millions.
    pub(super) place_of_its_cores: Option<NonZeroU16>,
}

/// The processor time a thread spent in a block, in the six bytes a [`BlockInMemory`] has to spare:
/// three days of it fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ProcessorTimeInMemory([u16; 3]);

impl Default for ProcessorTimeInMemory {
    fn default() -> Self {
        Self::NOT_MEASURED
    }
}

impl ProcessorTimeInMemory {
    const NOT_MEASURED: Self = Self([u16::MAX; 3]);

    /// `ns` of it, or the most that fits.
    pub(super) fn of_ns(ns: u64) -> Self {
        let kept = ns.min((1 << 48) - 2);
        Self([kept as u16, (kept >> 16) as u16, (kept >> 32) as u16])
    }

    /// How long it is; `None` where it was not measured.
    pub(super) fn ns(self) -> Option<u64> {
        let [low, middle, high] = self.0.map(u64::from);
        (self != Self::NOT_MEASURED).then_some(low | middle << 16 | high << 32)
    }
}

/// Which tick of a recording a block was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct TickOfABlock {
    index: i64,
    beat_epoch: u32,
    counts: u8,
}

impl BlockInMemory {
    /// The tick it was on, told apart from every other of the recording.
    pub(super) fn tick_of_the_recording(&self) -> Option<TickOfABlock> {
        self.tick().map(|index| TickOfABlock {
            index,
            beat_epoch: self.beat_epoch,
            counts: self.tick_counts,
        })
    }

    /// The index of the tick it was on.
    pub(super) fn tick(&self) -> Option<i64> {
        (self.tick_counts != 0).then_some(self.tick_index)
    }

    pub(super) fn ended_after_ns(&self) -> u64 {
        self.began_after_ns.saturating_add(self.lasted_ns)
    }
}

/// Why a recording's file is not read.
#[derive(Debug)]
pub(super) enum WhyARecordingDoesNotRead {
    TheFile(std::io::Error),
    /// It is larger than [`MOST_BYTES_READ`].
    TooLarge,
    Damaged {
        what_is_wrong: &'static str,
        /// Where in the file the packet that does not read begins.
        at_byte: u64,
    },
}

/// Whether a recording's file may stop anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhereAFileMayStop {
    /// Its runtime was gone before it ended: what is there is all of it.
    Anywhere,
    AtItsEnd,
}

/// The recording in the file at `path`.
pub(super) fn read_a_recording_into_memory(
    path: &Path,
    it_may_stop: WhereAFileMayStop,
) -> Result<RecordingInMemory, WhyARecordingDoesNotRead> {
    let file = File::open(path).map_err(WhyARecordingDoesNotRead::TheFile)?;
    let mut unread_bytes = file
        .metadata()
        .map_err(WhyARecordingDoesNotRead::TheFile)?
        .len();
    let file_bytes = unread_bytes;
    if file_bytes > MOST_BYTES_READ {
        return Err(WhyARecordingDoesNotRead::TooLarge);
    }
    let mut file = BufReader::with_capacity(1 << 20, file);
    let mut reading = RecordingBeingRead::default();
    let mut packet = Vec::new();
    loop {
        let at_byte = file_bytes - unread_bytes;
        let damaged = |what_is_wrong| WhyARecordingDoesNotRead::Damaged {
            what_is_wrong,
            at_byte,
        };
        match read_a_packet(&mut file, &mut unread_bytes, &mut packet)
            .map_err(WhyARecordingDoesNotRead::TheFile)?
        {
            PacketRead::Whole => {
                reading.take_a_packet(&packet).map_err(damaged)?;
                let says = &mut reading.recording.says_of_itself;
                if at_byte == 0 && says.put_there_by_an_export.is_some() {
                    says.begins_at_byte = file_bytes - unread_bytes;
                }
            }
            PacketRead::NotAPacket => return Err(damaged("something that is no event")),
            PacketRead::NoneLeft | PacketRead::CutShort
                if it_may_stop == WhereAFileMayStop::Anywhere =>
            {
                break;
            }
            PacketRead::NoneLeft if reading.recording.says_of_itself.holds_its_end => break,
            PacketRead::NoneLeft | PacketRead::CutShort => {
                return Err(damaged("the file stopping before the recording's end"));
            }
        }
    }
    Ok(reading.sorted())
}

enum PacketRead {
    Whole,
    NotAPacket,
    CutShort,
    NoneLeft,
}

/// Read the next packet of `file`, which has `unread_bytes` left, into `packet`.
fn read_a_packet(
    file: &mut impl BufRead,
    unread_bytes: &mut u64,
    packet: &mut Vec<u8>,
) -> std::io::Result<PacketRead> {
    let mut next_byte = || -> std::io::Result<Option<u8>> {
        let mut byte = [0];
        if *unread_bytes == 0 {
            return Ok(None);
        }
        file.read_exact(&mut byte)?;
        *unread_bytes -= 1;
        Ok(Some(byte[0]))
    };
    match next_byte()? {
        None => return Ok(PacketRead::NoneLeft),
        Some(BYTE_BEFORE_EACH_PACKET) => {}
        Some(_) => return Ok(PacketRead::NotAPacket),
    }
    let length = match read_a_varint(next_byte)? {
        VarintRead::Whole(length) => length,
        VarintRead::CutShort => return Ok(PacketRead::CutShort),
        VarintRead::TooLong => return Ok(PacketRead::NotAPacket),
    };
    if length > *unread_bytes {
        return Ok(PacketRead::CutShort);
    }
    packet.clear();
    file.take(length).read_to_end(packet)?;
    *unread_bytes -= length;
    Ok(PacketRead::Whole)
}

const A_PACKET_THAT_DOES_NOT_READ: &str = "an event that does not read";
const AN_EVENT_ON_NO_ROW: &str = "an event on no row";
const AN_EVENT_OF_NO_NAME: &str = "an event of no name";
const A_BLOCK_WITH_NO_END: &str = "a block with no end";

/// What is read of a recording so far.
#[derive(Default)]
struct RecordingBeingRead {
    recording: RecordingInMemory,
    row_of_each_track: HashMap<u64, u32>,
    /// The index in the recording's names of the one each number stands for.
    names_by_number: HashMap<u64, u32>,
    place_of_each_pair_of_cores: HashMap<CoresOfARun, NonZeroU16>,
    facts_by_number: HashMap<u64, FactName>,
    texts_by_number: HashMap<u64, String>,
    /// The blocks and points of each row, in the order they were written.
    blocks_of_each_row: Vec<Vec<BlockInMemory>>,
    /// What was kept of what each pass drew: its row, its name and the number of the text saying it.
    drawn_kept: HashSet<(u32, u32, u64)>,
    /// The block whose end is the next packet, its row and what the graphics card did in it.
    begun: Option<(u32, BlockInMemory, WorkOfAGraphicsPass)>,
}

/// The parts of one track event, as its packet states them.
#[derive(Default)]
struct EventInAPacket<'a> {
    event_type: u64,
    track: u64,
    name_number: Option<u64>,
    name: Option<&'a [u8]>,
    number: Option<f64>,
    block: BlockInMemory,
    cores: CoresOfARun,
    work: WorkOfAGraphicsPass,
    node_id: Option<String>,
    /// The number of the text saying what the pass drew.
    draws: Option<u64>,
    messages: EndsOfAMessage<Vec<u64>>,
    of_the_whole_recording: Vec<(FactName, u64, Option<String>)>,
}

impl RecordingBeingRead {
    fn take_a_packet(&mut self, packet: &[u8]) -> Result<(), &'static str> {
        let mut at_ns = 0;
        let mut event = None;
        for field in protobuf_fields_of(packet) {
            match field.ok_or(A_PACKET_THAT_DOES_NOT_READ)? {
                (trace_packet_field::TIMESTAMP, ProtobufFieldValue::Varint(at)) => at_ns = at,
                (trace_packet_field::TRACK_EVENT, ProtobufFieldValue::Bytes(stated)) => {
                    event = Some(stated);
                }
                (trace_packet_field::INTERNED_DATA, ProtobufFieldValue::Bytes(names)) => {
                    self.take_the_names_in(names)
                        .ok_or(A_PACKET_THAT_DOES_NOT_READ)?;
                }
                (trace_packet_field::TRACK_DESCRIPTOR, ProtobufFieldValue::Bytes(track)) => {
                    self.take_a_track(track).ok_or("a row that does not read")?;
                }
                (trace_packet_field::PUT_THERE_BY_AN_EXPORT, ProtobufFieldValue::Bytes(facts)) => {
                    self.recording.says_of_itself.put_there_by_an_export = Some(facts.to_vec());
                }
                _ => {}
            }
        }
        // An event may refer to names its own packet states after it.
        event.map_or(Ok(()), |event| {
            let event = self
                .event_stated_in(event)
                .ok_or(A_PACKET_THAT_DOES_NOT_READ)?;
            self.take_an_event(at_ns, event)
        })
    }

    fn take_the_names_in(&mut self, interned: &[u8]) -> Option<()> {
        for field in protobuf_fields_of(interned) {
            let (kind, ProtobufFieldValue::Bytes(stated)) = field? else {
                continue;
            };
            let mut number = 0;
            let mut name: &[u8] = &[];
            for field in protobuf_fields_of(stated) {
                match field? {
                    (interned_name_field::IID, ProtobufFieldValue::Varint(iid)) => number = iid,
                    (interned_name_field::NAME, ProtobufFieldValue::Bytes(text)) => name = text,
                    _ => {}
                }
            }
            let name = text_without_control_characters_of(name);
            match kind {
                interned_data_field::EVENT_NAMES => {
                    let name = self.add_a_name(name);
                    self.names_by_number.insert(number, name);
                }
                interned_data_field::DEBUG_ANNOTATION_NAMES => {
                    let fact = FACTS_READ
                        .into_iter()
                        .chain(FACTS_OF_THE_WHOLE_RECORDING)
                        .chain(CountOfAPass::ALL.map(FactName::Counted))
                        .find(|fact| fact.words() == name);
                    if let Some(fact) = fact {
                        self.facts_by_number.insert(number, fact);
                    }
                }
                interned_data_field::DEBUG_ANNOTATION_STRING_VALUES => {
                    self.texts_by_number.insert(number, name);
                }
                _ => {}
            }
        }
        Some(())
    }

    fn add_a_name(&mut self, name: String) -> u32 {
        self.recording.names.push(name);
        self.recording.names.len() as u32 - 1
    }

    fn take_a_track(&mut self, descriptor: &[u8]) -> Option<()> {
        let mut track = 0;
        let mut name = String::new();
        let mut under = None;
        let mut node_id = None;
        for field in protobuf_fields_of(descriptor) {
            match field? {
                (track_descriptor_field::UUID, ProtobufFieldValue::Varint(number)) => {
                    track = number;
                }
                (track_descriptor_field::NAME, ProtobufFieldValue::Bytes(text)) => {
                    name = text_without_control_characters_of(text);
                }
                (track_descriptor_field::PARENT_UUID, ProtobufFieldValue::Varint(parent)) => {
                    under = Some(*self.row_of_each_track.get(&parent)?);
                }
                (track_descriptor_field::DESCRIPTION, ProtobufFieldValue::Bytes(text)) => {
                    node_id = node_id_in_the_description(text);
                }
                _ => {}
            }
        }
        let kind = kind_of_the_track(
            track,
            &name,
            under.map(|under| self.recording.rows[under as usize].kind),
        )?;
        self.row_of_each_track
            .insert(track, self.recording.rows.len() as u32);
        self.recording.rows.push(RowInMemory {
            name,
            kind,
            under,
            node_id,
            blocks_by_depth: Vec::new(),
            numbers: Vec::new(),
            works: Vec::new(),
        });
        self.blocks_of_each_row.push(Vec::new());
        Some(())
    }

    fn event_stated_in<'a>(&self, stated: &'a [u8]) -> Option<EventInAPacket<'a>> {
        let mut event = EventInAPacket::default();
        for field in protobuf_fields_of(stated) {
            match field? {
                (track_event_field::TYPE, ProtobufFieldValue::Varint(event_type)) => {
                    event.event_type = event_type;
                }
                (track_event_field::TRACK_UUID, ProtobufFieldValue::Varint(track)) => {
                    event.track = track;
                }
                (track_event_field::NAME_IID, ProtobufFieldValue::Varint(number)) => {
                    event.name_number = Some(number);
                }
                (track_event_field::NAME, ProtobufFieldValue::Bytes(name)) => {
                    event.name = Some(name);
                }
                (track_event_field::COUNTER_VALUE, ProtobufFieldValue::Varint(number)) => {
                    event.number = Some(number as i64 as f64);
                }
                (track_event_field::DOUBLE_COUNTER_VALUE, ProtobufFieldValue::Fixed64(bits)) => {
                    event.number = Some(f64::from_bits(bits));
                }
                (track_event_field::FLOW_IDS, ProtobufFieldValue::Fixed64(message)) => {
                    event.messages.sent.push(message);
                }
                (track_event_field::TERMINATING_FLOW_IDS, ProtobufFieldValue::Fixed64(message)) => {
                    event.messages.read.push(message);
                }
                (track_event_field::DEBUG_ANNOTATIONS, ProtobufFieldValue::Bytes(fact)) => {
                    self.keep_a_fact(fact, &mut event)?;
                }
                _ => {}
            }
        }
        Some(event)
    }

    /// Keep the fact `stated` with `event` when it is one that is read.
    fn keep_a_fact(&self, stated: &[u8], event: &mut EventInAPacket<'_>) -> Option<()> {
        let mut fact = None;
        let mut number = 0;
        let mut text = None;
        let mut number_of_its_text = None;
        for field in protobuf_fields_of(stated) {
            match field? {
                (debug_annotation_field::NAME_IID, ProtobufFieldValue::Varint(name)) => {
                    fact = self.facts_by_number.get(&name);
                }
                (
                    debug_annotation_field::UINT_VALUE | debug_annotation_field::INT_VALUE,
                    ProtobufFieldValue::Varint(value),
                ) => number = value,
                (debug_annotation_field::STRING_VALUE_IID, ProtobufFieldValue::Varint(value)) => {
                    text = self.texts_by_number.get(&value);
                    number_of_its_text = Some(value);
                }
                _ => {}
            }
        }
        let block = &mut event.block;
        let at_most_32_bits = u32::try_from(number).unwrap_or(u32::MAX);
        match fact {
            Some(FactName::Tick) => block.tick_index = number as i64,
            Some(FactName::TickCounts) => {
                block.tick_counts = WHAT_TICKS_COUNT
                    .iter()
                    .find(|counts| text.is_some_and(|text| text == counts.as_str()))
                    .map_or(0, |counts| counts.number_in_a_stretch());
            }
            Some(FactName::ThreadProcessorTimeNs) => {
                block.processor_time = ProcessorTimeInMemory::of_ns(number);
            }
            Some(FactName::BeatEpoch) => block.beat_epoch = at_most_32_bits,
            Some(FactName::CoreItBeganOn) => event.cores.it_began_on = number.try_into().ok(),
            Some(FactName::CoreItEndedOn) => event.cores.it_ended_on = number.try_into().ok(),
            Some(FactName::Raised) => block.marks |= MARK_OF_A_BLOCK_THAT_RAISED,
            Some(FactName::ItsProcessDied) => block.marks |= MARK_OF_A_BLOCK_WHOSE_PROCESS_DIED,
            Some(FactName::Messages | FactName::EventsLost) => block.messages = at_most_32_bits,
            Some(FactName::Level) => {
                block.level = LogLevel::ALL
                    .into_iter()
                    .find(|level| text.is_some_and(|text| text == level.as_str()));
            }
            Some(FactName::WhatItDraws) => event.draws = number_of_its_text,
            Some(FactName::Node) => event.node_id = text.cloned(),
            Some(FactName::Counted(count)) => *count.place_in(&mut event.work) = Some(number),
            Some(fact) if FACTS_OF_THE_WHOLE_RECORDING.contains(fact) => {
                event
                    .of_the_whole_recording
                    .push((*fact, number, text.cloned()));
            }
            _ => {}
        }
        Some(())
    }

    fn take_an_event(&mut self, at_ns: u64, event: EventInAPacket<'_>) -> Result<(), &'static str> {
        let row = *self
            .row_of_each_track
            .get(&event.track)
            .ok_or(AN_EVENT_ON_NO_ROW)?;
        if event.event_type == SLICE_END {
            return self.end_the_block_begun(row, at_ns);
        }
        if self.begun.is_some() {
            return Err(A_BLOCK_WITH_NO_END);
        }
        self.recording.lasted_ns = self.recording.lasted_ns.max(at_ns);
        if event.event_type == COUNTER {
            let number = event.number.ok_or("a value with no number")?;
            self.recording.rows[row as usize]
                .numbers
                .push((at_ns, number));
            return Ok(());
        }
        let name = match (event.name, event.name_number) {
            (Some(name), _) => self.add_a_name(text_without_control_characters_of(name)),
            (None, Some(number)) => *self
                .names_by_number
                .get(&number)
                .ok_or(AN_EVENT_OF_NO_NAME)?,
            (None, None) => return Err(AN_EVENT_OF_NO_NAME),
        };
        if let Some(text) = event.draws {
            self.keep_what_a_pass_drew(row, name, text);
        }
        // The next written on its row, once a block that begins here ends.
        let written = BlockByItsPlace {
            row,
            place: self.blocks_of_each_row[row as usize].len() as u32,
        };
        self.recording.messages.keep(event.messages, written);
        let mut block = BlockInMemory {
            began_after_ns: at_ns,
            name,
            place_of_its_cores: self.place_of(event.cores),
            ..event.block
        };
        match event.event_type {
            SLICE_BEGIN => {
                let row_begun_on = &mut self.recording.rows[row as usize];
                if row_begun_on.kind == KindOfARecordedRow::Project {
                    let says = &mut self.recording.says_of_itself;
                    says.numbers
                        .insert(FactName::EventsLost, u64::from(block.messages));
                    for (fact, number, text) in event.of_the_whole_recording {
                        match text {
                            Some(text) => drop(says.texts.insert(fact, text)),
                            None => drop(says.numbers.insert(fact, number)),
                        }
                    }
                }
                if row_begun_on.node_id.is_none() {
                    row_begun_on.node_id = event.node_id;
                }
                self.begun = Some((row, block, event.work));
            }
            INSTANT => {
                block.marks |= MARK_OF_A_POINT;
                self.blocks_of_each_row[row as usize].push(block);
            }
            _ => return Err("an event of no kind known"),
        }
        Ok(())
    }

    /// Keep what the text numbered `text`, a JSON array of strings, says the pass `name` of `row`
    /// drew; nothing of one that does not read.
    fn keep_what_a_pass_drew(&mut self, row: u32, name: u32, text: u64) {
        if !self.drawn_kept.insert((row, name, text)) {
            return;
        }
        let drew: Option<Vec<String>> = self
            .texts_by_number
            .get(&text)
            .and_then(|text| serde_json::from_str(text).ok());
        if let Some(drew) = drew {
            let drawn = &mut self.recording.drawn_by_passes;
            drawn.entry((row, name)).or_default().extend(drew);
        }
    }

    /// The place of `cores` among the recording's, one past its index; `None` for a block that says
    /// none, and past the most a block has room to tell apart.
    fn place_of(&mut self, cores: CoresOfARun) -> Option<NonZeroU16> {
        if cores == CoresOfARun::default() {
            return None;
        }
        if let Some(place) = self.place_of_each_pair_of_cores.get(&cores) {
            return Some(*place);
        }
        let place = NonZeroU16::new(u16::try_from(self.recording.cores_of_runs.len() + 1).ok()?)?;
        self.recording.cores_of_runs.push(cores);
        self.place_of_each_pair_of_cores.insert(cores, place);
        Some(place)
    }

    fn end_the_block_begun(&mut self, row: u32, at_ns: u64) -> Result<(), &'static str> {
        let (row_begun_on, mut block, work) = self.begun.take().ok_or("an end of no block")?;
        if row_begun_on != row || at_ns < block.began_after_ns {
            return Err(A_BLOCK_WITH_NO_END);
        }
        block.lasted_ns = at_ns - block.began_after_ns;
        self.recording.lasted_ns = self.recording.lasted_ns.max(at_ns);
        if self.recording.rows[row as usize].kind == KindOfARecordedRow::Project {
            // The one block on the project's own row is the recording's facts, as long as it is.
            self.recording.says_of_itself.holds_its_end = true;
        } else {
            let blocks = &mut self.blocks_of_each_row[row as usize];
            if work != WorkOfAGraphicsPass::default() {
                self.recording.rows[row as usize]
                    .works
                    .push((blocks.len() as u32, work));
            }
            blocks.push(block);
        }
        Ok(())
    }

    fn sorted(self) -> RecordingInMemory {
        let mut recording = self.recording;
        let mut place_of_each_written = Vec::with_capacity(recording.rows.len());
        for (row, blocks) in recording.rows.iter_mut().zip(self.blocks_of_each_row) {
            let (blocks_by_depth, places) = sorted_by_depth(blocks);
            row.blocks_by_depth = blocks_by_depth;
            row.numbers.sort_by_key(|(at_ns, _)| *at_ns);
            for (place, _) in &mut row.works {
                *place = places[*place as usize];
            }
            row.works.sort_unstable_by_key(|(place, _)| *place);
            place_of_each_written.push(places);
        }
        recording.messages.sort_with(&place_of_each_written);
        recording
    }
}

impl RecordingInMemory {
    /// The row of the node `row` is of, itself when it is a node's.
    pub(super) fn row_of_the_node_of(&self, row: u32) -> Option<u32> {
        std::iter::successors(Some(row), |row| self.rows[*row as usize].under)
            .find(|row| self.rows[*row as usize].kind == KindOfARecordedRow::Node)
    }

    /// The cores `block` began and ended on, where it is a run whose platform said.
    pub(super) fn cores_of(&self, block: &BlockInMemory) -> CoresOfARun {
        block
            .place_of_its_cores
            .and_then(|place| self.cores_of_runs.get(usize::from(place.get()) - 1))
            .copied()
            .unwrap_or_default()
    }

    /// What the graphics card did in `block`, where the recording counts that.
    pub(super) fn work_of(&self, block: BlockByItsPlace) -> Option<WorkOfAGraphicsPass> {
        let works = &self.rows[block.row as usize].works;
        let found = works
            .binary_search_by_key(&block.place, |(place, _)| *place)
            .ok()?;
        Some(works[found].1)
    }

    /// The name of the node `row` is of.
    pub(super) fn name_of_the_node_of(&self, row: u32) -> Option<String> {
        let node = self.row_of_the_node_of(row)?;
        Some(self.rows[node as usize].name.clone())
    }
}

/// `blocks` of one row by how many others each is inside of, and the place of each of `blocks` among
/// those. One that ends after another it began in counts as inside of it.
fn sorted_by_depth(blocks: Vec<BlockInMemory>) -> (Vec<Vec<BlockInMemory>>, Vec<u32>) {
    let mut depth_and_index_of_each = vec![(0, 0); blocks.len()];
    let mut blocks: Vec<_> = blocks.into_iter().enumerate().collect();
    blocks.sort_by_key(|(_, block)| (block.began_after_ns, std::cmp::Reverse(block.lasted_ns)));
    let mut by_depth: Vec<Vec<BlockInMemory>> = Vec::new();
    let mut ends_of_those_around = Vec::new();
    for (written, block) in blocks {
        while ends_of_those_around
            .last()
            .is_some_and(|ended_after_ns| *ended_after_ns <= block.began_after_ns)
        {
            ends_of_those_around.pop();
        }
        let depth = ends_of_those_around.len();
        ends_of_those_around.push(block.ended_after_ns());
        if by_depth.len() == depth {
            by_depth.push(Vec::new());
        }
        depth_and_index_of_each[written] = (depth, by_depth[depth].len());
        by_depth[depth].push(block);
    }
    let place_of_the_first_of_each_depth: Vec<_> = by_depth
        .iter()
        .scan(0, |place, of_one_depth: &Vec<_>| {
            let first = *place;
            *place += of_one_depth.len();
            Some(first)
        })
        .collect();
    let places = depth_and_index_of_each
        .into_iter()
        .map(|(depth, index)| (place_of_the_first_of_each_depth[depth] + index) as u32)
        .collect();
    (by_depth, places)
}

#[cfg(test)]
pub(super) mod tests;
