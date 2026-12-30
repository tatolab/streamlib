// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pages of a helper's board that hold the runs its node finished while its project was
//! recorded, as the helper fills them and as its parent takes the runs off them.
//!
//! The parent takes runs far less often than the helper finishes them, and takes the last of a
//! helper that died off the pages it left. Each run is numbered by how many the helper wrote
//! before it, so a run overwritten before the parent took it is counted rather than missed.

use iceoryx2::port::reader::EntryHandle;
use iceoryx2::port::writer::EntryHandleMut;
use iceoryx2::prelude::*;
use streamlib_ipc_types::{
    FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS, FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS,
    HelperProcessFinishedNodeRun, HelperProcessFinishedNodeRunsPageBoardEntry,
    HelperProcessLossCountBoardKey,
};

const RUNS_A_PAGE_HOLDS: u64 = FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS as u64;
const PAGES_A_BOARD_HOLDS: u64 = FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS as u64;

/// Every page's key, in the order the helper fills them.
pub(crate) fn finished_node_runs_page_keys() -> impl Iterator<Item = HelperProcessLossCountBoardKey>
{
    (0..FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS as u32)
        .map(HelperProcessLossCountBoardKey::finished_node_runs_page)
}

/// Which page the run numbered `run_number` is on.
fn page_of_the_run(run_number: u64) -> usize {
    ((run_number / RUNS_A_PAGE_HOLDS) % PAGES_A_BOARD_HOLDS) as usize
}

/// The pages as their helper fills them.
pub(super) struct FinishedNodeRunsPagesBeingWritten {
    pub(super) pages: Vec<
        EntryHandleMut<
            ipc_threadsafe::Service,
            HelperProcessLossCountBoardKey,
            HelperProcessFinishedNodeRunsPageBoardEntry,
        >,
    >,
    pub(super) page_being_filled: HelperProcessFinishedNodeRunsPageBoardEntry,
}

impl FinishedNodeRunsPagesBeingWritten {
    pub(super) fn write(&mut self, finished_node_run: HelperProcessFinishedNodeRun) {
        let page = &mut self.page_being_filled;
        if page.runs_on_this_page as usize == FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS {
            *page = HelperProcessFinishedNodeRunsPageBoardEntry {
                runs_written_before_this_page: page.runs_written_before_this_page
                    + RUNS_A_PAGE_HOLDS,
                ..HelperProcessFinishedNodeRunsPageBoardEntry::default()
            };
        }
        page.finished_node_runs[page.runs_on_this_page as usize] = finished_node_run;
        page.runs_on_this_page += 1;
        self.pages[page_of_the_run(page.runs_written_before_this_page)].update_with_copy(*page);
    }
}

/// The pages as the helper's parent reads them.
pub(super) struct FinishedNodeRunsPagesRead {
    pub(super) pages: Vec<
        EntryHandle<
            ipc_threadsafe::Service,
            HelperProcessLossCountBoardKey,
            HelperProcessFinishedNodeRunsPageBoardEntry,
        >,
    >,
}

impl FinishedNodeRunsPagesRead {
    /// How many runs the helper has written so far.
    pub(super) fn runs_written(&self) -> u64 {
        self.pages
            .iter()
            .map(|page| {
                let page = page.get();
                page.runs_written_before_this_page + u64::from(page.runs_on_this_page)
            })
            .max()
            .unwrap_or_default()
    }

    /// Hand `take` every run written after the first `runs_taken`, oldest first, moving
    /// `runs_taken` past each, and answer how many were overwritten before this took them.
    pub(super) fn take_the_runs_after(
        &self,
        runs_taken: &mut u64,
        mut take: impl FnMut(HelperProcessFinishedNodeRun),
    ) -> u64 {
        let mut overwritten = 0;
        // No more pages than there are, since a helper writing as fast as this reads would never
        // end it.
        for _ in 0..=PAGES_A_BOARD_HOLDS {
            let runs_before_its_page = *runs_taken - *runs_taken % RUNS_A_PAGE_HOLDS;
            let page = *self.pages[page_of_the_run(*runs_taken)].get();
            if page.runs_written_before_this_page > runs_before_its_page {
                let runs_before_the_newest_page =
                    (self.runs_written() - 1) / RUNS_A_PAGE_HOLDS * RUNS_A_PAGE_HOLDS;
                let oldest_run_that_may_be_left =
                    runs_before_the_newest_page - (PAGES_A_BOARD_HOLDS - 1) * RUNS_A_PAGE_HOLDS;
                overwritten += oldest_run_that_may_be_left - *runs_taken;
                *runs_taken = oldest_run_that_may_be_left;
                continue;
            }
            if page.runs_written_before_this_page < runs_before_its_page {
                break;
            }
            let already_taken = (*runs_taken - runs_before_its_page) as usize;
            for finished_node_run in page
                .finished_node_runs
                .iter()
                .take(page.runs_on_this_page as usize)
                .skip(already_taken)
            {
                take(*finished_node_run);
                *runs_taken += 1;
            }
            if *runs_taken < runs_before_its_page + RUNS_A_PAGE_HOLDS {
                break;
            }
        }
        overwritten
    }
}
