// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pages of a helper's board that hold what its node finished while its project was recorded,
//! its runs, the blocks and values it marked and its messages, as the helper fills them and as its parent takes
//! what is on them.
//!
//! The parent takes far less often than the helper finishes, and takes the last of a helper that
//! died off the pages it left. Each record is numbered by how many the helper wrote before it, so
//! one overwritten before the parent took it is counted rather than missed.

use iceoryx2::port::reader::{EntryHandle, EntryHandleError, Reader};
use iceoryx2::port::writer::{EntryHandleMut, EntryHandleMutError, Writer};
use iceoryx2::prelude::*;
use streamlib_ipc_types::{
    BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS, BLOCKS_AND_VALUES_PAGES_A_BOARD_HOLDS,
    FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS, FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS,
    HelperProcessBlockOrValueOfItsNode, HelperProcessBlocksAndValuesPageBoardEntry,
    HelperProcessFinishedNodeRun, HelperProcessFinishedNodeRunsPageBoardEntry,
    HelperProcessLossCountBoardKey, HelperProcessMessageOfItsNode,
    HelperProcessMessagesPageBoardEntry, MESSAGES_A_BOARD_PAGE_HOLDS, MESSAGES_PAGES_A_BOARD_HOLDS,
};

/// A page of one kind of record, which a helper fills in turn with the others of its kind.
pub(crate) trait PageAHelperFillsInTurn: ZeroCopySend + Copy + Default + 'static {
    type Record: Copy;
    const RECORDS_A_PAGE_HOLDS: usize;
    const PAGES_A_BOARD_HOLDS: usize;

    fn key(page: u32) -> HelperProcessLossCountBoardKey;
    /// The empty page that follows this one, which is full.
    fn next(&self) -> Self;
    fn written_before_this_page(&self) -> u64;
    fn records_written(&self) -> &[Self::Record];
    /// Write `record` after those written, of which there are fewer than the page holds.
    fn write(&mut self, record: Self::Record);

    /// Every page's key, in the order the helper fills them.
    fn keys() -> impl Iterator<Item = HelperProcessLossCountBoardKey> {
        (0..Self::PAGES_A_BOARD_HOLDS as u32).map(Self::key)
    }
}

impl PageAHelperFillsInTurn for HelperProcessFinishedNodeRunsPageBoardEntry {
    type Record = HelperProcessFinishedNodeRun;
    const RECORDS_A_PAGE_HOLDS: usize = FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS;
    const PAGES_A_BOARD_HOLDS: usize = FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS;

    fn key(page: u32) -> HelperProcessLossCountBoardKey {
        HelperProcessLossCountBoardKey::finished_node_runs_page(page)
    }

    fn next(&self) -> Self {
        Self {
            runs_written_before_this_page: self.runs_written_before_this_page
                + Self::RECORDS_A_PAGE_HOLDS as u64,
            ..Self::default()
        }
    }

    fn written_before_this_page(&self) -> u64 {
        self.runs_written_before_this_page
    }

    fn records_written(&self) -> &[Self::Record] {
        let written = (self.runs_on_this_page as usize).min(Self::RECORDS_A_PAGE_HOLDS);
        &self.finished_node_runs[..written]
    }

    fn write(&mut self, record: Self::Record) {
        self.finished_node_runs[self.runs_on_this_page as usize] = record;
        self.runs_on_this_page += 1;
    }
}

impl PageAHelperFillsInTurn for HelperProcessBlocksAndValuesPageBoardEntry {
    type Record = HelperProcessBlockOrValueOfItsNode;
    const RECORDS_A_PAGE_HOLDS: usize = BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS;
    const PAGES_A_BOARD_HOLDS: usize = BLOCKS_AND_VALUES_PAGES_A_BOARD_HOLDS;

    fn key(page: u32) -> HelperProcessLossCountBoardKey {
        HelperProcessLossCountBoardKey::blocks_and_values_page(page)
    }

    fn next(&self) -> Self {
        Self {
            written_before_this_page: self.written_before_this_page
                + Self::RECORDS_A_PAGE_HOLDS as u64,
            left_out_so_far: self.left_out_so_far,
            ..Self::default()
        }
    }

    fn written_before_this_page(&self) -> u64 {
        self.written_before_this_page
    }

    fn records_written(&self) -> &[Self::Record] {
        let written = (self.written_on_this_page as usize).min(Self::RECORDS_A_PAGE_HOLDS);
        &self.blocks_and_values[..written]
    }

    fn write(&mut self, record: Self::Record) {
        self.blocks_and_values[self.written_on_this_page as usize] = record;
        self.written_on_this_page += 1;
    }
}

impl PageAHelperFillsInTurn for HelperProcessMessagesPageBoardEntry {
    type Record = HelperProcessMessageOfItsNode;
    const RECORDS_A_PAGE_HOLDS: usize = MESSAGES_A_BOARD_PAGE_HOLDS;
    const PAGES_A_BOARD_HOLDS: usize = MESSAGES_PAGES_A_BOARD_HOLDS;

    fn key(page: u32) -> HelperProcessLossCountBoardKey {
        HelperProcessLossCountBoardKey::messages_page(page)
    }

    fn next(&self) -> Self {
        Self {
            written_before_this_page: self.written_before_this_page
                + Self::RECORDS_A_PAGE_HOLDS as u64,
            ..Self::default()
        }
    }

    fn written_before_this_page(&self) -> u64 {
        self.written_before_this_page
    }

    fn records_written(&self) -> &[Self::Record] {
        let written = (self.written_on_this_page as usize).min(Self::RECORDS_A_PAGE_HOLDS);
        &self.messages[..written]
    }

    fn write(&mut self, record: Self::Record) {
        self.messages[self.written_on_this_page as usize] = record;
        self.written_on_this_page += 1;
    }
}

/// Which page the record numbered `record_number` is on.
fn page_of_the_record<Page: PageAHelperFillsInTurn>(record_number: u64) -> usize {
    ((record_number / Page::RECORDS_A_PAGE_HOLDS as u64) % Page::PAGES_A_BOARD_HOLDS as u64)
        as usize
}

/// The pages as their helper fills them.
pub(super) struct PagesBeingWritten<Page: PageAHelperFillsInTurn> {
    pages: Vec<EntryHandleMut<ipc_threadsafe::Service, HelperProcessLossCountBoardKey, Page>>,
    page_being_filled: Page,
}

impl<Page: PageAHelperFillsInTurn> PagesBeingWritten<Page> {
    pub(super) fn of(
        writer: &Writer<ipc_threadsafe::Service, HelperProcessLossCountBoardKey>,
    ) -> Result<Self, EntryHandleMutError> {
        Ok(Self {
            pages: Page::keys()
                .map(|key| writer.entry(&key))
                .collect::<Result<_, _>>()?,
            page_being_filled: Page::default(),
        })
    }

    pub(super) fn write(&mut self, record: Page::Record) {
        let page = &mut self.page_being_filled;
        if page.records_written().len() == Page::RECORDS_A_PAGE_HOLDS {
            *page = page.next();
        }
        page.write(record);
        self.update_the_page_being_filled(|_| {});
    }

    /// `update` the page being filled, and write it.
    pub(super) fn update_the_page_being_filled(&mut self, update: impl FnOnce(&mut Page)) {
        let page = &mut self.page_being_filled;
        update(page);
        self.pages[page_of_the_record::<Page>(page.written_before_this_page())]
            .update_with_copy(*page);
    }
}

/// The pages as the helper's parent reads them.
pub(super) struct PagesRead<Page: PageAHelperFillsInTurn> {
    pages: Vec<EntryHandle<ipc_threadsafe::Service, HelperProcessLossCountBoardKey, Page>>,
}

impl<Page: PageAHelperFillsInTurn> PagesRead<Page> {
    pub(super) fn of(
        reader: &Reader<ipc_threadsafe::Service, HelperProcessLossCountBoardKey>,
    ) -> Result<Self, EntryHandleError> {
        Ok(Self {
            pages: Page::keys()
                .map(|key| reader.entry(&key))
                .collect::<Result<_, _>>()?,
        })
    }

    /// Every page as it is now, in no order.
    pub(super) fn pages(&self) -> impl Iterator<Item = Page> {
        self.pages.iter().map(|page| *page.get())
    }

    /// How many records the helper has written so far.
    pub(super) fn written(&self) -> u64 {
        self.pages()
            .map(|page| page.written_before_this_page() + page.records_written().len() as u64)
            .max()
            .unwrap_or_default()
    }

    /// Hand `take` every record written after the first `taken`, oldest first, moving `taken` past
    /// each, and answer how many were overwritten before this took them.
    pub(super) fn take_those_after(&self, taken: &mut u64, take: impl FnMut(Page::Record)) -> u64 {
        self.take_those_between(taken, u64::MAX, take)
    }

    /// As [`Self::take_those_after`], leaving those past the first `up_to` for later.
    pub(super) fn take_those_between(
        &self,
        taken: &mut u64,
        up_to: u64,
        mut take: impl FnMut(Page::Record),
    ) -> u64 {
        let records_a_page_holds = Page::RECORDS_A_PAGE_HOLDS as u64;
        let pages_a_board_holds = Page::PAGES_A_BOARD_HOLDS as u64;
        let mut overwritten = 0;
        // No more pages than there are, since a helper writing as fast as this reads would never
        // end it.
        for _ in 0..=pages_a_board_holds {
            let written_before_its_page = *taken - *taken % records_a_page_holds;
            let page = *self.pages[page_of_the_record::<Page>(*taken)].get();
            if page.written_before_this_page() > written_before_its_page {
                let page_being_filled = self.written().saturating_sub(1) / records_a_page_holds;
                let oldest_that_may_be_left = (page_being_filled
                    .saturating_sub(pages_a_board_holds - 1)
                    * records_a_page_holds)
                    .max(*taken);
                overwritten += oldest_that_may_be_left - *taken;
                *taken = oldest_that_may_be_left;
                continue;
            }
            if page.written_before_this_page() < written_before_its_page {
                break;
            }
            let already_taken = (*taken - written_before_its_page) as usize;
            for record in page.records_written().iter().skip(already_taken) {
                if *taken >= up_to {
                    return overwritten;
                }
                take(*record);
                *taken += 1;
            }
            if *taken < written_before_its_page + records_a_page_holds {
                break;
            }
        }
        overwritten
    }
}
