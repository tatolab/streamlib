// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks and values a node's native code marks from a thread that may not wait, such as a
//! sound device's callback: marking notes the moment in room made beforehand, taking no lock and no
//! memory, and another thread takes the marks from there to the node's others. So nothing on the way
//! to a mark touches a thread local, which a thread's first touch may allocate.

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread::Thread;

use crossbeam_queue::ArrayQueue;
use parking_lot::Mutex;
use streamlib_ipc_types::BYTES_ONE_NAME_A_NODE_GIVES_HOLDS;

use super::blocks_and_values_of_a_node::{
    BlockUnderWay, BlocksAndValuesOfANode, MomentOfAThread, TakesTheBlocksAndValuesOfANode,
    WhoseBlockItIs,
};
use super::finished_engine_work::ThreadOfThisProcess;
use super::finished_node_run::TickOfARecordedRun;
use crate::core::execution::continuous_schedule::{TickOfARun, tick_of_the_run_in_progress};
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;

/// The most marks that wait to be taken, the ends of the blocks under way among them.
const MARKS_THERE_IS_ROOM_FOR: usize = 4096;

/// A name as its caller gave it, up to the most of it a recording holds.
#[derive(Debug, Clone, Copy)]
struct NameOfAMark {
    bytes: [u8; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS],
    length: usize,
}

impl NameOfAMark {
    fn of(name: &[u8]) -> Self {
        let length = name.len().min(BYTES_ONE_NAME_A_NODE_GIVES_HOLDS);
        let mut bytes = [0; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS];
        bytes[..length].copy_from_slice(&name[..length]);
        Self { bytes, length }
    }

    /// The name, without a last character cut short, and with what is not UTF-8 replaced.
    fn text(&self) -> Cow<'_, str> {
        let bytes = &self.bytes[..self.length];
        let whole = match std::str::from_utf8(bytes) {
            Err(refusal) if refusal.error_len().is_none() => refusal.valid_up_to(),
            _ => bytes.len(),
        };
        String::from_utf8_lossy(&bytes[..whole])
    }
}

/// A block is told from the others by its number among them, counted from one.
#[derive(Debug)]
enum Mark {
    BlockBegan {
        block: NonZeroU64,
        name: NameOfAMark,
        at: MomentOfAThread,
        tick: Option<TickOfARun>,
        its_project_is_recorded: bool,
    },
    BlockFinished {
        block: NonZeroU64,
        at: MomentOfAThread,
        raised: bool,
    },
    Value {
        name: NameOfAMark,
        value: f64,
        at: MomentOfAThread,
        tick: Option<TickOfARun>,
    },
}

/// The marks awaiting the thread that takes them.
pub(crate) struct MarksMadeWithoutWaiting {
    waiting: ArrayQueue<Mark>,
    /// How many of the places are spoken for, the end of each block under way among them, so
    /// `waiting` is never full for one that is.
    places_spoken_for: AtomicUsize,
    blocks_begun: AtomicU64,
    left_out: AtomicU64,
    /// The number of the thread that ran the node last; zero until one did.
    thread_that_runs_the_node: AtomicU64,
    /// The thread that takes the marks, once it does.
    taker: OnceLock<Thread>,
    taker_is_parked: AtomicBool,
    /// The blocks taken that have not finished. Held while marks are taken, so they are taken in
    /// the order they were made.
    under_way: Mutex<HashMap<NonZeroU64, BlockUnderWay<'static>>>,
}

impl Default for MarksMadeWithoutWaiting {
    fn default() -> Self {
        Self {
            waiting: ArrayQueue::new(MARKS_THERE_IS_ROOM_FOR),
            places_spoken_for: AtomicUsize::new(0),
            blocks_begun: AtomicU64::new(0),
            left_out: AtomicU64::new(0),
            thread_that_runs_the_node: AtomicU64::new(0),
            taker: OnceLock::new(),
            taker_is_parked: AtomicBool::new(false),
            under_way: Mutex::default(),
        }
    }
}

impl MarksMadeWithoutWaiting {
    /// Begin the block `name` on this thread; `None` where there is no room for it and its end.
    pub(crate) fn begin_a_block(
        &self,
        name: &[u8],
        its_project_is_recorded: bool,
    ) -> Option<NonZeroU64> {
        if !self.speak_for_places(2) {
            return None;
        }
        let block =
            NonZeroU64::MIN.saturating_add(self.blocks_begun.fetch_add(1, Ordering::Relaxed));
        let at = MomentOfAThread::now(its_project_is_recorded);
        self.leave_for_the_taker(Mark::BlockBegan {
            block,
            name: NameOfAMark::of(name),
            tick: self.tick_of_the_run_on(at.thread()),
            at,
            its_project_is_recorded,
        });
        Some(block)
    }

    /// Finish `block`, which [`Self::begin_a_block`] began and which `raised` or not. A block is
    /// finished once: finishing it again may cost another block its end.
    pub(crate) fn finish_a_block(
        &self,
        block: NonZeroU64,
        raised: bool,
        its_project_is_recorded: bool,
    ) {
        self.leave_for_the_taker(Mark::BlockFinished {
            block,
            at: MomentOfAThread::now(its_project_is_recorded),
            raised,
        });
    }

    /// Report that what `name` names is `value` now.
    pub(crate) fn report_a_value(&self, name: &[u8], value: f64) {
        if self.speak_for_places(1) {
            let at = MomentOfAThread::now_without_processor_time();
            self.leave_for_the_taker(Mark::Value {
                name: NameOfAMark::of(name),
                value,
                at,
                tick: self.tick_of_the_run_on(at.thread()),
            });
        }
    }

    /// Note that this thread runs the node, so what it marks is of the run it has under way.
    pub(crate) fn note_this_thread_runs_the_node(&self) {
        let this_one = ThreadOfThisProcess::this_one().number();
        self.thread_that_runs_the_node
            .store(this_one, Ordering::Relaxed);
    }

    /// The tick of the run under way on `this_thread`, asked only of one that runs the node: a run
    /// sets the thread local that holds it, so asking touches it for the first time on no thread.
    fn tick_of_the_run_on(&self, this_thread: ThreadOfThisProcess) -> Option<TickOfARun> {
        (self.thread_that_runs_the_node.load(Ordering::Relaxed) == this_thread.number())
            .then(tick_of_the_run_in_progress)
            .flatten()
    }

    fn speak_for_places(&self, places: usize) -> bool {
        let spoken_for_before = self.places_spoken_for.fetch_add(places, Ordering::AcqRel);
        let there_is_room = spoken_for_before + places <= MARKS_THERE_IS_ROOM_FOR;
        if !there_is_room {
            self.give_back_places(places);
            self.left_out.fetch_add(1, Ordering::SeqCst);
            self.wake_the_taker_if_it_is_parked();
        }
        there_is_room
    }

    fn give_back_places(&self, places: usize) {
        self.places_spoken_for.fetch_sub(places, Ordering::AcqRel);
    }

    fn leave_for_the_taker(&self, mark: Mark) {
        // Full only once a block was finished twice, which spoke for one place.
        let _ = self.waiting.push(mark);
        self.wake_the_taker_if_it_is_parked();
    }

    fn wake_the_taker_if_it_is_parked(&self) {
        if self.taker_is_parked.swap(false, Ordering::SeqCst) {
            self.wake_the_thread_that_takes_them();
        }
    }

    pub(crate) fn wake_the_thread_that_takes_them(&self) {
        if let Some(taker) = self.taker.get() {
            taker.unpark();
        }
    }

    /// Take the marks waiting now, and not those made meanwhile, to `blocks_and_values`, telling `goes_to` of those of a recorded
    /// project and `note_a_timing` of each block that is a timing of the node's. Answers whether
    /// there were any.
    pub(crate) fn take_those_waiting(
        &self,
        blocks_and_values: &BlocksAndValuesOfANode,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
        note_a_timing: impl Fn(&str, f64),
    ) -> bool {
        let mut under_way = self.under_way.lock();
        let on_its_project = |tick: Option<TickOfARun>| {
            tick.map(|tick| TickOfARecordedRun::of_a_run_on(tick, project_clock))
        };
        let mut taken_any = false;
        for _ in 0..self.waiting.len() {
            let Some(mark) = self.waiting.pop() else {
                break;
            };
            taken_any = true;
            match mark {
                Mark::BlockBegan {
                    block,
                    name,
                    at,
                    tick,
                    its_project_is_recorded,
                } => {
                    let begun = blocks_and_values.begin_a_block_marked_at(
                        at,
                        Cow::Owned(name.text().into_owned()),
                        WhoseBlockItIs::TheNodesOwnCode,
                        on_its_project(tick),
                        its_project_is_recorded.then_some(goes_to),
                    );
                    under_way.insert(block, begun);
                }
                Mark::BlockFinished { block, at, raised } => {
                    let Some(begun) = under_way.remove(&block) else {
                        continue;
                    };
                    if let Some((name, elapsed_ms)) =
                        blocks_and_values.finish_a_block_marked_at(at, begun, raised, goes_to)
                    {
                        note_a_timing(&name, elapsed_ms);
                    }
                }
                Mark::Value {
                    name,
                    value,
                    at,
                    tick,
                } => blocks_and_values.report_a_value_marked_at(
                    at,
                    &name.text(),
                    value,
                    on_its_project(tick),
                    goes_to,
                ),
            }
            self.give_back_places(1);
        }
        taken_any
    }

    /// How many blocks and values were left out for want of room since this was last asked.
    pub(crate) fn take_how_many_were_left_out(&self) -> u64 {
        self.left_out.swap(0, Ordering::SeqCst)
    }

    /// Make this thread the one marks wake, for [`Self::park_until_a_mark_is_made`].
    pub(crate) fn wake_this_thread_for_marks(&self) {
        let _ = self.taker.set(std::thread::current());
    }

    /// Park this thread, the one marks wake, until there is one to take, one was left out or it is
    /// unparked.
    pub(crate) fn park_until_a_mark_is_made(&self) {
        self.taker_is_parked.store(true, Ordering::SeqCst);
        if self.waiting.is_empty() && self.left_out.load(Ordering::SeqCst) == 0 {
            std::thread::park();
        }
        self.taker_is_parked.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests;
