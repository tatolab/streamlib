// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks a helper's node times and the values it reports, on its board: each name written
//! once, each finished block and value on the pages filled in turn, and each block under way in a
//! place of its own, so one a helper died in is known to its parent.

use std::borrow::Cow;
use std::sync::Arc;

use iceoryx2::port::reader::{EntryHandle, EntryHandleError, Reader};
use iceoryx2::port::writer::{EntryHandleMut, EntryHandleMutError, Writer};
use iceoryx2::prelude::*;
use iceoryx2::service::builder::blackboard::Creator;
use parking_lot::Mutex;
use streamlib_ipc_types::{
    BLOCKS_UNDER_WAY_A_BOARD_HOLDS, HelperProcessBlockOrValueOfItsNode,
    HelperProcessBlocksAndValuesPageBoardEntry, HelperProcessLossCountBoardKey,
    HelperProcessNameOfABlockOrValueBoardEntry, NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS,
};

use super::pages_a_helper_fills_in_turn::{PageAHelperFillsInTurn, PagesBeingWritten, PagesRead};
use super::{HelperProcessLossCountBoard, HelperProcessLossCountBoardWriter};
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::performance_recording::{
    BlockUnderWay, FinishedBlockOrValue, TakesTheBlocksAndValuesOfANode, WhoseBlockItIs,
};

type CreatorOfAHelpersBoard = Creator<HelperProcessLossCountBoardKey, ipc_threadsafe::Service>;
type ReaderOfAHelpersBoard = Reader<ipc_threadsafe::Service, HelperProcessLossCountBoardKey>;
type WriterOfAHelpersBoard = Writer<ipc_threadsafe::Service, HelperProcessLossCountBoardKey>;
type EntryRead<Entry> = EntryHandle<ipc_threadsafe::Service, HelperProcessLossCountBoardKey, Entry>;
type EntryBeingWritten<Entry> =
    EntryHandleMut<ipc_threadsafe::Service, HelperProcessLossCountBoardKey, Entry>;

fn name_keys() -> impl Iterator<Item = HelperProcessLossCountBoardKey> {
    (0..NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS as u32)
        .map(HelperProcessLossCountBoardKey::name_of_a_block_or_value)
}

fn block_under_way_keys() -> impl Iterator<Item = HelperProcessLossCountBoardKey> {
    (0..BLOCKS_UNDER_WAY_A_BOARD_HOLDS as u32).map(HelperProcessLossCountBoardKey::block_under_way)
}

/// `creator` with every entry a board has for its node's blocks and values.
pub(crate) fn add_the_entries_of_blocks_and_values(
    mut creator: CreatorOfAHelpersBoard,
) -> CreatorOfAHelpersBoard {
    for key in name_keys() {
        creator = creator.add_with_default::<HelperProcessNameOfABlockOrValueBoardEntry>(key);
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
    names: Mutex<Vec<EntryBeingWritten<HelperProcessNameOfABlockOrValueBoardEntry>>>,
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
    fn number_a_name(&self, number: u32, name: &str) {
        if let Some(entry) = self.names.lock().get_mut(number as usize) {
            entry.update_with_copy(HelperProcessNameOfABlockOrValueBoardEntry::holding(name));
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
    names: Vec<EntryRead<HelperProcessNameOfABlockOrValueBoardEntry>>,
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

impl HelperProcessLossCountBoardWriter {
    /// Begin the block `name` of the helper's node, or of its interpreter as `whose` says, on this
    /// thread or in the async task numbered `async_task`, for [`Self::finish_a_block_of_its_node`].
    pub fn begin_a_block_of_its_node<'name>(
        &self,
        name: Cow<'name, str>,
        whose: WhoseBlockItIs,
        async_task: Option<u64>,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        its_project_is_recorded: bool,
    ) -> BlockUnderWay<'name> {
        self.take_the_marks_waiting(project_clock);
        self.blocks_and_values_of_its_node().begin_a_block(
            name,
            whose,
            async_task,
            project_clock,
            its_project_is_recorded.then(|| self.blocks_and_values_write_handles()),
        )
    }

    /// Finish `block`, which `raised` or not, writing it for the recording its project is under
    /// and, where it is a timing of the node's too, for `graph`.
    pub fn finish_a_block_of_its_node(
        &self,
        block: BlockUnderWay<'_>,
        raised: bool,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) {
        // Before the marks are taken, which is no part of the block.
        let finished = block.now_as_it_finishes();
        self.take_the_marks_waiting(project_clock);
        if let Some((name, elapsed_ms)) = self
            .blocks_and_values_of_its_node()
            .finish_a_block_marked_at(
                finished,
                block,
                raised,
                self.blocks_and_values_write_handles(),
            )
        {
            self.note_the_time_of_a_block(&name, elapsed_ms);
        }
    }

    /// Write that the helper's node reported `value` under `name` for the recording its project is
    /// under.
    pub fn write_a_value_of_its_node(
        &self,
        name: &str,
        value: f64,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
    ) {
        self.blocks_and_values_of_its_node().report_a_value(
            name,
            value,
            project_clock,
            self.blocks_and_values_write_handles(),
        );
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

    /// The name the helper gave `name_number`; `None` for a number past those a board holds.
    pub(crate) fn name_of_a_block_or_value(&self, name_number: u32) -> Option<String> {
        self.blocks_and_values_read_handles()
            .names
            .get(name_number as usize)
            .map(|entry| entry.get().name_written())
    }
}
