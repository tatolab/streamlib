// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a stretch of a saved recording is answered as: its rows, and what is drawn on them as
//! bytes a client reads in place.

use serde::{Deserialize, Serialize};

use super::WorkOfAGraphicsPass;
use super::performance_recording_wire_types::WhatARecordedTickCountsOnTheWire;
use crate::runtime_log_event::LogLevel;

/// What the events on a row of a recording are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "json-schema", schemars(extend("x-may-grow" = true)))]
#[serde(rename_all = "snake_case")]
pub enum KindOfARecordedRow {
    /// The project, which every other row is under.
    Project,
    /// The runs of a node.
    Node,
    /// A node's passes on the graphics card's graphics queue.
    GraphicsPasses,
    /// A node's passes on its compute queue.
    ComputePasses,
    /// A node's passes on its transfer queue.
    TransferPasses,
    /// A node's waits on the graphics card.
    Waits,
    /// Shaders compiled for a node.
    ShaderCompiles,
    /// Points at which work was handed to the graphics card for a node.
    Submissions,
    /// How many frames of a node's the graphics card had in hand.
    FramesInFlight,
    /// The blocks a node's own code timed.
    Blocks,
    /// What every value a node reported is under.
    Values,
    /// One value a node reported.
    Value,
    /// Points at which messages of a node were sent, read, passed over or lost outside its runs.
    Messages,
    /// What the moments of no node are under.
    MomentsOfTheProject,
    /// Lines logged.
    LogLines,
    /// Edits made to the project.
    Edits,
    /// Markers added to the recording.
    Markers,
    /// Stretches of the recording in which events of it were lost.
    EventsLost,
    /// What the graphics card's figures are under.
    GraphicsCard,
    /// One figure the graphics card gave of itself, read about once a second.
    FigureOfTheGraphicsCard,
    /// What the project's threads are under, each that ran a node.
    ThreadsOfTheProject,
    /// One thread that ran a node, named after it: a block for each time it was on a processor
    /// core, by the core's name, had more to do and waited for one, or was not seen. It waited for
    /// something else where it has no block.
    ThreadOnItsCores,
    /// What the project's processes are under.
    ProcessesOfTheProject,
    /// What the figures of one process are under: the runtime's, which every project shares, or
    /// the one a node runs in, named after the node and counted with the programs it started,
    /// but for one that left it behind, as a daemon does.
    Process,
    /// One figure of a process, read a few times a second: what it holds in memory, or what it
    /// reads from disk or writes to it, which on Windows counts what it moves through pipes too.
    FigureOfAProcess,
    /// The engine's handling of the requests a node made to it from a process of its own.
    RequestsHandled,
    /// Waits of the engine's threads, working for a node, for another to let go of a lock.
    WaitsForLocks,
    /// Something this client does not know; the runtime never sends it.
    // `#[serde(other)]` holds only on the last variant, so a new one goes above this one.
    #[serde(other)]
    Other,
}

/// One row of a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RowOfARecording {
    /// Its name: a node's path of names, a value's name, or what its events are.
    pub name: String,
    /// What its events are.
    pub kind: KindOfARecordedRow,
    /// The index in `rows` of the row it is under, always one before it; absent for the project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<u32>,
    /// The UUID of the node whose runs it holds; absent for any other row, a node with none, and in
    /// an older recording a node none of whose runs ended in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
}

/// Set in `marks` of a block that ended by raising.
pub const MARK_OF_A_BLOCK_THAT_RAISED: u8 = 1;
/// Set in `marks` of a block whose process died in it.
pub const MARK_OF_A_BLOCK_WHOSE_PROCESS_DIED: u8 = 2;
/// Set in `marks` of a point, which is at a moment and takes no time.
pub const MARK_OF_A_POINT: u8 = 4;

/// The `read_recording_stretch` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReadRecordingStretchToolResult {
    /// How long the recording is.
    pub recording_lasted_ns: u64,
    /// Where the stretch answered begins, after the recording did.
    pub from_ns: u64,
    /// Where it ends.
    pub to_ns: u64,
    /// Every row of the recording, those with nothing in the stretch too, so each keeps its index
    /// from one stretch to the next.
    pub rows: Vec<RowOfARecording>,
    /// The names the blocks refer to by index.
    pub names: Vec<String>,
    /// How many blocks `blocks_base64` holds.
    pub block_count: u32,
    /// The blocks and points, by row, then depth, then time, as standard base64 with padding of
    /// one array for each fact, one after another with nothing between, each of `block_count`
    /// little-endian numbers: as float64 `began_after_ns`, `lasted_ns` and `tick` (not a number
    /// for a block on no tick); as uint32 `row`, `name`, `stands_for` (how many blocks it is; one
    /// of several is as long as all of them and has the name and tick of the longest), `messages`
    /// (how many were passed over or lost, on an `events_lost` row how many events were, 0 for any
    /// other block) and `beat_epoch`; as uint16
    /// `depth` (how many blocks of its row it is inside of); as uint8 `tick_counts` (0 no tick, 1
    /// the project's beat, 2 its steps, 3 the node's own interval) and `marks` (1 raised, 2 its
    /// process died, 4 a point, added together).
    pub blocks_base64: String,
    /// How many stretches of a line `lines_base64` holds.
    pub line_count: u32,
    /// The lines of the rows that hold numbers, by row, then time, laid out as the blocks are: as
    /// float64 `after_ns`, `lowest`, `highest` and `last`; as uint32 `row` and `stands_for` (how
    /// many numbers it is). A number stands until the next; the first of a row may be from before
    /// the stretch.
    pub lines_base64: String,
}

/// The `read_recording_pictures` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReadRecordingPicturesToolResult {
    /// The index in `read_recording_stretch`'s `rows` of the node whose pictures these are; absent
    /// when no node ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
    /// How many pictures `pictures_base64` holds.
    pub picture_count: u32,
    /// Each picture the node finished, in that order, laid out as a stretch's blocks are: as
    /// float64 `finished_after_ns` and `tick` (not a number for one on no tick); as uint32
    /// `beat_epoch`; as uint8 `tick_counts`.
    pub pictures_base64: String,
    /// How many ticks `ticks_base64` holds.
    pub tick_count: u32,
    /// Each tick of the project's beat, or step of it, a node ran on, in that order, laid out so
    /// too: as float64 `began_after_ns` (when the first run on it began) and `tick`; as uint32
    /// `beat_epoch`.
    pub ticks_base64: String,
}

/// The `read_recorded_block` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ReadRecordedBlockToolResult {
    /// The block's name.
    pub name: String,
    /// When it began, after the recording did.
    pub began_after_ns: u64,
    /// How long it took; 0 for a point.
    pub lasted_ns: u64,
    /// The tick it was on; absent for one on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick: Option<i64>,
    /// What `tick` counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_counts: Option<WhatARecordedTickCountsOnTheWire>,
    /// How many times the project's beat had changed by it: ticks count anew from each change.
    pub beat_epoch: u32,
    /// How long after the first run on its tick it began; absent for one on no tick of the
    /// project's, or that began before any run recorded on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub began_after_its_tick_ns: Option<u64>,
    /// The processor time its thread spent in it, where that was measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processor_time_ns: Option<u64>,
    /// The number of the processor core its thread was on as it began; absent for anything but a
    /// run of a node, and where the platform did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_it_began_on: Option<u32>,
    /// The number of the core its thread was on as it ended, so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_it_ended_on: Option<u32>,
    /// What the graphics card did in it, for a pass of a recording that counts that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_work: Option<WorkOfAGraphicsPass>,
    /// The time half of the blocks in `of_its_name_base64` took no longer than.
    pub median_lasted_ns: u64,
    /// How many blocks `of_its_name_base64` holds.
    pub of_its_name_count: u32,
    /// Every block of its name on its row, itself too, by when it began, laid out as a stretch's
    /// blocks are: as float64 `began_after_ns`, `lasted_ns` and `tick` (not a number for one on no
    /// tick), then as uint32 `beat_epoch`, then as uint16 `depth`.
    pub of_its_name_base64: String,
    /// What ran while it did, by row, the row that did for the longest first: each other node's
    /// runs, every node's passes on the graphics card and the shaders compiled. A wait is not
    /// running, so none is here. Empty for a point.
    pub running_at_the_same_time: Vec<RanAtTheSameTime>,
    /// What sent the messages it read, by when each began: runs of nodes, or points at which a node
    /// sent one outside its runs. A message sent before the recording began has none, nor has one
    /// past the 256 recorded of a run each way. Only a run, or a point on a row of messages, has any.
    pub read_messages_of: Vec<BlockAtTheOtherEndOfMessages>,
    /// What read the messages it sent, so.
    pub sent_messages_to: Vec<BlockAtTheOtherEndOfMessages>,
}

/// A block at the other end of messages another block sent or read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct BlockAtTheOtherEndOfMessages {
    /// The index of its row in `read_recording_stretch`'s `rows`.
    pub row: u32,
    /// How many blocks of its row it is inside of.
    pub depth: u32,
    /// Its name.
    pub name: String,
    /// When it began, after the recording did.
    pub began_after_ns: u64,
    /// How long it took; 0 for a point.
    pub lasted_ns: u64,
    /// How many of the messages it is at the other end of.
    pub message_count: u32,
}

/// The blocks of one row of a recording that ran while another block did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RanAtTheSameTime {
    /// The index of the row in `read_recording_stretch`'s `rows`.
    pub row: u32,
    /// How long they ran while it did, together.
    pub overlap_ns: u64,
    /// How many they are.
    pub block_count: u32,
    /// The name of the one that did for the longest.
    pub name: String,
    /// When that one began, after the recording did.
    pub began_after_ns: u64,
    /// How long that one took.
    pub lasted_ns: u64,
}

/// The blocks of one name, node and kind of a recording, inside of the same others, together,
/// whichever threads they ran on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TotalOfRecordedBlocks {
    /// Their name: the node's path of names for its runs.
    pub name: String,
    /// What they are.
    pub kind: KindOfARecordedRow,
    /// The index of the first row any of them is on, in `read_recording_stretch`'s `rows`.
    pub row: u32,
    /// The path of names of the node they are of; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// The index in `totals` of those they are inside of, which is before them: a step's are its
    /// node's runs, or another step. Absent for those inside of none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside_of: Option<u32>,
    /// How many they are.
    pub block_count: u32,
    /// How long they took in all, the time before and after the stretch left out.
    pub lasted_ns_in_all: u64,
    /// How much of that no block inside of them was running.
    pub lasted_ns_outside_of_those_inside: u64,
    /// The time half of them took no longer than, each whole.
    pub median_lasted_ns: u64,
    /// How long the longest took, whole.
    pub longest_lasted_ns: u64,
    /// The middle one of each count of what the graphics card did in them, where the recording has
    /// any. One with no upload, or that built, moved or placed nothing for rays, counts as 0 where
    /// another had any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_graphics_work: Option<WorkOfAGraphicsPass>,
    /// Each count of what the graphics card did in them added up, but for the sizes of their pictures,
    /// where the recording has any: what tells apart one upload, or one building for rays, from one
    /// each time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_work_in_all: Option<WorkOfAGraphicsPass>,
    /// The middle one of how often the pixel shader ran for each million pixels of the pictures drawn
    /// into, worked out for each of them: 1,000,000 is once for each pixel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_pixel_shader_runs_for_each_million_pixels: Option<u64>,
    /// How many bytes they uploaded to the graphics card in all; absent for those that upload none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_uploaded_in_all: Option<u64>,
}

/// The `total_recorded_blocks` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TotalRecordedBlocksToolResult {
    /// Those that took the longest in all, each after those it is inside of.
    pub totals: Vec<TotalOfRecordedBlocks>,
    /// Whether there are more than were asked for.
    pub more: bool,
}

/// What ran between a late picture and the one before it: a node's runs, one of its passes on the
/// graphics card, its waits for the card, one of its shader compiles, its requests the engine handled,
/// its waits for a lock, or a step its code marks outside of its runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RanBeforeALatePicture {
    /// Its name: the node's path of names for its runs.
    pub name: String,
    /// What it is.
    pub kind: KindOfARecordedRow,
    /// The index of the first row it is on, in `read_recording_stretch`'s `rows`.
    pub row: u32,
    /// The path of names of the node it is of; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// How many times it ran.
    pub block_count: u32,
    /// How long it took in all, the time before and after the gap left out.
    pub lasted_ns_in_all: u64,
}

/// A picture of a recording that came late after the one before, and what was running in the gap:
/// from that one being finished to its own being. The times are of what ran at the same time, so
/// they can add up to more than the gap, and one picture's work may begin before the gap does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct LatePictureOfARecording {
    /// When it was finished, after the recording began.
    pub finished_after_ns: u64,
    /// How long after the one before.
    pub gap_ns: u64,
    /// The tick it is of; absent for one on none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick: Option<i64>,
    /// What `tick` counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_counts: Option<WhatARecordedTickCountsOnTheWire>,
    /// How many times the project's beat had changed by that tick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat_epoch: Option<u32>,
    /// When the first run on that tick began, where every node counts it; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub its_tick_began_after_ns: Option<u64>,
    /// How much of the gap at least one node was running for.
    pub nodes_ran_for_ns: u64,
    /// The processor time the nodes' threads spent in the runs that ended in the gap, each run whole;
    /// absent where none of them says, as on Windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processor_time_of_the_runs_that_ended_ns: Option<u64>,
    /// How much of it the graphics card was running passes of the project for, on any queue.
    pub graphics_card_ran_passes_for_ns: u64,
    /// How much of it a thread was waiting on the graphics card for.
    pub waited_on_the_graphics_card_for_ns: u64,
    /// How much of it a shader was being compiled for.
    pub shaders_compiled_for_ns: u64,
    /// What ran the longest in the gap, the longest first; the steps inside of a node's runs are left
    /// out.
    pub ran_the_longest: Vec<RanBeforeALatePicture>,
}

/// The `list_late_pictures` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListLatePicturesToolResult {
    /// The index in `read_recording_stretch`'s `rows` of the node whose pictures these are; absent
    /// when no node ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
    /// That node's path of names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// How many pictures it finished.
    pub picture_count: u32,
    /// The gap half of them came no later than after the one before; 0 for fewer than two.
    pub median_gap_ns: u64,
    /// The gap a picture is late past.
    pub late_after_ns: u64,
    /// How many were late, those left out of `late_pictures` among them.
    pub late_picture_count: u32,
    /// The latest, the one with the longest gap first.
    pub late_pictures: Vec<LatePictureOfARecording>,
}

/// One line of the project's log, in a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct RecordedLogLine {
    /// When it was written, after the recording began.
    pub written_after_ns: u64,
    /// How severe it is; absent when the recording does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<LogLevel>,
    /// What it says.
    pub words: String,
    /// The path of names of the node that wrote it; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// The index of its row in `read_recording_stretch`'s `rows`.
    pub row: u32,
}

/// The `list_recorded_log_lines` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct ListRecordedLogLinesToolResult {
    /// The lines, in the order they were written.
    pub log_lines: Vec<RecordedLogLine>,
    /// Whether there are more than were asked for.
    pub more: bool,
}

/// One block of a recording that was searched for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct BlockFoundInARecording {
    /// Which of those found it is by when it began, the first being 1.
    pub number: u32,
    /// The index of its row in `read_recording_stretch`'s `rows`.
    pub row: u32,
    /// What the events on its row are.
    pub kind: KindOfARecordedRow,
    /// How many blocks of its row it is inside of.
    pub depth: u32,
    /// Its name.
    pub name: String,
    /// The path of names of the node it is of; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// When it began, after the recording did.
    pub began_after_ns: u64,
    /// How long it took; 0 for a point.
    pub lasted_ns: u64,
}

/// The `find_recorded_block` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct FindRecordedBlockToolResult {
    /// How many blocks have the words in their name.
    pub block_count: u32,
    /// The one asked for; absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<BlockFoundInARecording>,
}
