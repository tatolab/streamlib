// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks a helper's node times and the values it reports, on its board: what those of each name
//! came to, and of a recorded project each finished block and value on the pages filled in turn, and
//! each block under way in a place of its own, so one a helper died in is known to its parent.

use std::borrow::Cow;
use std::sync::{Arc, Weak};
use std::time::Duration;

use iceoryx2::port::reader::{EntryHandle, EntryHandleError, Reader};
use iceoryx2::port::writer::{EntryHandleMut, EntryHandleMutError, Writer};
use iceoryx2::prelude::*;
use iceoryx2::service::builder::blackboard::Creator;
use parking_lot::Mutex;
use streamlib_ipc_types::{
    BLOCKS_UNDER_WAY_A_BOARD_HOLDS, BlocksAndValuesOfOneNameBoardEntry,
    HelperProcessBlockOrValueOfItsNode, HelperProcessBlocksAndValuesPageBoardEntry,
    HelperProcessLossCountBoardKey, NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS,
};

use super::pages_a_helper_fills_in_turn::{PageAHelperFillsInTurn, PagesBeingWritten, PagesRead};
use super::{HelperProcessLossCountBoard, HelperProcessLossCountBoardWriter};
use crate::core::error::Result as CoreResult;
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::live_performance::{the_end_of_the_second_last_ended_by, until_the_second_ends};
use crate::core::media_clock::MediaClock;
use crate::core::performance_recording::{
    BlockUnderWay, FinishedBlockOrValue, TakesTheBlocksAndValuesOfANode, WhoseBlockItIs,
};

type CreatorOfAHelpersBoard = Creator<HelperProcessLossCountBoardKey, ipc_threadsafe::Service>;
type ReaderOfAHelpersBoard = Reader<ipc_threadsafe::Service, HelperProcessLossCountBoardKey>;
type WriterOfAHelpersBoard = Writer<ipc_threadsafe::Service, HelperProcessLossCountBoardKey>;
type EntryRead<Entry> = EntryHandle<ipc_threadsafe::Service, HelperProcessLossCountBoardKey, Entry>;
type EntryBeingWritten<Entry> =
    EntryHandleMut<ipc_threadsafe::Service, HelperProcessLossCountBoardKey, Entry>;

/// Of each name of its own a node may give, then of the one its others go by.
fn name_keys() -> impl Iterator<Item = HelperProcessLossCountBoardKey> {
    (0..=NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS as u32)
        .map(HelperProcessLossCountBoardKey::blocks_and_values_of_one_name)
}

fn block_under_way_keys() -> impl Iterator<Item = HelperProcessLossCountBoardKey> {
    (0..BLOCKS_UNDER_WAY_A_BOARD_HOLDS as u32).map(HelperProcessLossCountBoardKey::block_under_way)
}

/// `creator` with every entry a board has for its node's blocks and values.
pub(crate) fn add_the_entries_of_blocks_and_values(
    mut creator: CreatorOfAHelpersBoard,
) -> CreatorOfAHelpersBoard {
    for key in name_keys() {
        creator = creator.add_with_default::<BlocksAndValuesOfOneNameBoardEntry>(key);
    }
    for key in HelperProcessBlocksAndValuesPageBoardEntry::keys() {
        creator = creator.add_with_default::<HelperProcessBlocksAndValuesPageBoardEntry>(key);
    }
    for key in block_under_way_keys() {
        creator = creator.add_with_default::<HelperProcessBlockOrValueOfItsNode>(key);
    }
    creator
}

/// The entries as their helper writes them.
pub(super) struct BlocksAndValuesWriteHandles {
    names: Mutex<Vec<EntryBeingWritten<BlocksAndValuesOfOneNameBoardEntry>>>,
    finished: Mutex<PagesBeingWritten<HelperProcessBlocksAndValuesPageBoardEntry>>,
    blocks_under_way: Vec<Mutex<EntryBeingWritten<HelperProcessBlockOrValueOfItsNode>>>,
}

impl BlocksAndValuesWriteHandles {
    pub(super) fn of(writer: &WriterOfAHelpersBoard) -> Result<Self, EntryHandleMutError> {
        Ok(Self {
            names: Mutex::new(
                name_keys()
                    .map(|key| writer.entry(&key))
                    .collect::<Result<_, _>>()?,
            ),
            finished: Mutex::new(PagesBeingWritten::of(writer)?),
            blocks_under_way: block_under_way_keys()
                .map(|key| writer.entry(&key).map(Mutex::new))
                .collect::<Result<_, _>>()?,
        })
    }

    /// Count `left_out` blocks and values more that were left out for want of room.
    pub(super) fn count_those_left_out(&self, left_out: u64) {
        let left_out = u32::try_from(left_out).unwrap_or(u32::MAX);
        self.finished.lock().update_the_page_being_filled(|page| {
            page.left_out_so_far = page.left_out_so_far.saturating_add(left_out);
        });
    }

    fn write_the_block_under_way(&self, place: u32, block: HelperProcessBlockOrValueOfItsNode) {
        if let Some(entry) = self.blocks_under_way.get(place as usize) {
            entry.lock().update_with_copy(block);
        }
    }
}

impl TakesTheBlocksAndValuesOfANode for BlocksAndValuesWriteHandles {
    fn keep_what_one_name_came_to(
        &self,
        name_number: u32,
        came_to: &BlocksAndValuesOfOneNameBoardEntry,
    ) {
        if let Some(entry) = self.names.lock().get_mut(name_number as usize) {
            entry.update_with_copy(*came_to);
        }
    }

    fn keep_a_block_under_way(&self, place: u32, name_number: u32, block: &FinishedBlockOrValue) {
        self.write_the_block_under_way(place, block.as_a_helper_writes_it(name_number));
    }

    fn forget_the_block_under_way(&self, place: u32) {
        self.write_the_block_under_way(place, HelperProcessBlockOrValueOfItsNode::default());
    }

    fn take(&self, name_number: u32, _name: &Arc<str>, finished: FinishedBlockOrValue) {
        self.finished
            .lock()
            .write(finished.as_a_helper_writes_it(name_number));
    }
}

/// The entries as the helper's parent reads them.
pub(super) struct BlocksAndValuesReadHandles {
    names: Vec<EntryRead<BlocksAndValuesOfOneNameBoardEntry>>,
    finished: PagesRead<HelperProcessBlocksAndValuesPageBoardEntry>,
    blocks_under_way: Vec<EntryRead<HelperProcessBlockOrValueOfItsNode>>,
}

impl BlocksAndValuesReadHandles {
    pub(super) fn of(reader: &ReaderOfAHelpersBoard) -> Result<Self, EntryHandleError> {
        Ok(Self {
            names: name_keys()
                .map(|key| reader.entry(&key))
                .collect::<Result<_, _>>()?,
            finished: PagesRead::of(reader)?,
            blocks_under_way: block_under_way_keys()
                .map(|key| reader.entry(&key))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// How long after a second ended the board is told what its names came to: late enough for the
/// marks native code made in it, taken every five milliseconds.
pub(crate) const NAMES_ARE_WRITTEN_AFTER_A_SECOND_ENDED: Duration = Duration::from_millis(15);

impl HelperProcessLossCountBoardWriter {
    /// Start the thread that writes to this board, as each second ends, what the blocks and values
    /// of each name came to, so a block costs its node no write of them. Where the machine refuses
    /// the thread, a warning says that they are missing: a node runs without them.
    ///
    /// Those of the second in which a helper ends are lost.
    pub fn start_writing_what_each_name_came_to(self: &Arc<Self>) {
        let board = Arc::downgrade(self);
        let started = std::thread::Builder::new()
            .name("names-to-board".to_string())
            .spawn(move || write_what_each_name_came_to_until_the_board_is_gone(&board));
        if let Err(refusal) = started {
            tracing::warn!(
                "the steps a node times and the values it reports are missing from its live \
                 performance, since the thread that writes them did not start: {refusal}"
            );
        }
    }

    /// Write to this board what each name came to in the seconds that ended, where its blocks or
    /// values came to more since it was written.
    pub(crate) fn write_what_each_name_came_to(&self) {
        self.blocks_and_values_of_its_node()
            .tell_what_each_name_came_to(
                the_end_of_the_second_last_ended_by(MediaClock::now().as_nanos() as u64),
                self.blocks_and_values_write_handles(),
            );
    }

    /// Begin the block `name` of the helper's node, or of its interpreter as `whose` says, on this
    /// thread or in the async task numbered `async_task`, for [`Self::finish_a_block_of_its_node`].
    pub fn begin_a_block_of_its_node(
        &self,
        name: Cow<'_, str>,
        whose: WhoseBlockItIs,
        async_task: Option<u64>,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        its_project_is_recorded: bool,
    ) -> BlockUnderWay {
        self.take_the_marks_waiting(project_clock);
        self.blocks_and_values_of_its_node().begin_a_block(
            name,
            whose,
            async_task,
            project_clock,
            self.blocks_and_values_write_handles(),
            its_project_is_recorded,
        )
    }

    /// Finish `block`, which `raised` or not, writing it for the recording its project is under
    /// and, where it is the node's own and did not raise, among what those of its name came to.
    pub fn finish_a_block_of_its_node(
        &self,
        block: BlockUnderWay,
        raised: bool,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) {
        // Before the marks are taken, which is no part of the block.
        let finished = block.now_as_it_finishes();
        self.take_the_marks_waiting(project_clock);
        self.blocks_and_values_of_its_node()
            .finish_a_block_marked_at(
                finished,
                block,
                raised,
                self.blocks_and_values_write_handles(),
            );
    }

    /// Note that the node spent `milliseconds` on what `name` names, such as one pass of its frame,
    /// among the blocks of that name. Refused for an empty name, one past
    /// [`BYTES_ONE_NAME_A_NODE_GIVES_HOLDS`](streamlib_ipc_types::BYTES_ONE_NAME_A_NODE_GIVES_HOLDS)
    /// or holding a zero byte, and a time that is negative or not a number.
    pub fn note_a_node_timing(&self, name: &str, milliseconds: f64) -> CoreResult<()> {
        self.note_a_node_timing_at(name, milliseconds, MediaClock::now().as_nanos() as u64)
    }

    /// [`Self::note_a_node_timing`] with the machine's monotonic time now given as
    /// `now_monotonic_ns`.
    pub(crate) fn note_a_node_timing_at(
        &self,
        name: &str,
        milliseconds: f64,
        now_monotonic_ns: u64,
    ) -> CoreResult<()> {
        self.blocks_and_values_of_its_node()
            .add_a_time_the_node_reports(
                name,
                milliseconds,
                now_monotonic_ns,
                self.blocks_and_values_write_handles(),
            )
    }

    /// Write that the helper's node reported `value` under `name`, and for the recording its project
    /// is under where `its_project_is_recorded`.
    pub fn write_a_value_of_its_node(
        &self,
        name: &str,
        value: f64,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        its_project_is_recorded: bool,
    ) {
        self.blocks_and_values_of_its_node().report_a_value(
            name,
            value,
            project_clock,
            self.blocks_and_values_write_handles(),
            its_project_is_recorded,
        );
    }
}

fn write_what_each_name_came_to_until_the_board_is_gone(
    board: &Weak<HelperProcessLossCountBoardWriter>,
) {
    loop {
        std::thread::sleep(until_the_second_ends() + NAMES_ARE_WRITTEN_AFTER_A_SECOND_ENDED);
        let Some(board) = board.upgrade() else {
            return;
        };
        board.write_what_each_name_came_to();
    }
}

impl HelperProcessLossCountBoard {
    /// How many blocks and values of its node the helper has written so far.
    pub(crate) fn blocks_and_values_written(&self) -> u64 {
        self.blocks_and_values_read_handles().finished.written()
    }

    /// How many blocks and values of its node the helper left out so far for want of room.
    pub(crate) fn blocks_and_values_left_out(&self) -> u32 {
        self.blocks_and_values_read_handles()
            .finished
            .pages()
            .map(|page| page.left_out_so_far)
            .max()
            .unwrap_or_default()
    }

    /// Hand `take` every block and value of its node the helper wrote after the first `taken`, as
    /// [`Self::take_the_finished_node_runs_after`] does its runs.
    pub(crate) fn take_the_blocks_and_values_after(
        &self,
        taken: &mut u64,
        take: impl FnMut(HelperProcessBlockOrValueOfItsNode),
    ) -> u64 {
        self.blocks_and_values_read_handles()
            .finished
            .take_those_after(taken, take)
    }

    /// The blocks the helper's node has under way, or had as the helper died.
    pub(crate) fn blocks_under_way(
        &self,
    ) -> impl Iterator<Item = HelperProcessBlockOrValueOfItsNode> {
        self.blocks_and_values_read_handles()
            .blocks_under_way
            .iter()
            .map(|entry| *entry.get())
            .filter(|block| block.at_monotonic_ns != 0)
    }

    /// What the blocks and values of each name its node gave came to, in the order it first gave
    /// each.
    pub(crate) fn blocks_and_values_of_each_name(&self) -> Vec<BlocksAndValuesOfOneNameBoardEntry> {
        self.blocks_and_values_read_handles()
            .names
            .iter()
            .map(|entry| *entry.get())
            .take_while(BlocksAndValuesOfOneNameBoardEntry::has_a_name)
            .collect()
    }

    /// The name the helper gave `name_number`; `None` for a number it gave no name.
    pub(crate) fn name_of_a_block_or_value(&self, name_number: u32) -> Option<String> {
        self.blocks_and_values_read_handles()
            .names
            .get(name_number as usize)
            .and_then(|entry| entry.get().name_written())
    }
}
