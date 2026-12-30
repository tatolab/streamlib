// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks a node's own code times inside its runs, and the values it reports.
//!
//! A recording draws a block inside another only where the one began and finished within the other
//! on the same thread or async task. So each thread or task with a block under way has a lane of
//! its own, given back as its last one finishes, and a block that finishes while one begun after it
//! goes on, as a generator can leave them, is moved to a lane that was free all along.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use streamlib_ipc_types::{
    A_BLOCK_OF_A_HELPERS_NODE, A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED, A_VALUE_OF_A_HELPERS_NODE,
    BLOCKS_UNDER_WAY_A_BOARD_HOLDS, BYTES_ONE_NAME_A_NODE_GIVES_HOLDS,
    FINISHED_NODE_RUN_ON_NO_TICK, HelperProcessBlockOrValueOfItsNode,
    NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS,
};

use super::finished_engine_work::ThreadOfThisProcess;
use super::finished_node_run::{TickOfARecordedRun, WhatARecordedTickCounts};
use super::machine_clocks_a_recording_reads::processor_time_of_this_thread_ns;
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use crate::core::execution::continuous_schedule::tick_of_the_run_in_progress;
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::media_clock::MediaClock;

/// The number every name past the most a node may use goes by.
pub(crate) const NUMBER_OF_OTHER_NAMES: u32 = NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS as u32;

/// The name every one past the most a node may use goes by.
pub(crate) const OTHER_NAMES: &str = "other names";

/// `name` as a recording holds it, whatever a node gave: as many whole characters as fit, no zero
/// byte among them, and `unnamed` for none.
pub(crate) fn name_as_recorded(name: &str) -> Cow<'_, str> {
    let name = if name.contains('\0') {
        Cow::Owned(name.replace('\0', ""))
    } else {
        Cow::Borrowed(name)
    };
    let fits = name.floor_char_boundary(BYTES_ONE_NAME_A_NODE_GIVES_HOLDS);
    match name {
        name if name.is_empty() => Cow::Borrowed("unnamed"),
        Cow::Borrowed(name) => Cow::Borrowed(&name[..fits]),
        Cow::Owned(mut name) => {
            name.truncate(fits);
            Cow::Owned(name)
        }
    }
}

/// What runs a block, one thing at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum WhatRunsABlock {
    Thread(ThreadOfThisProcess),
    AsyncTask(u64),
}

/// A block of a node's as a recording holds it, or a value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BlockOrValue {
    Block {
        elapsed_ns: u64,
        /// The processor time its thread spent in it, where the platform measures that and one
        /// thread ran it with nothing else.
        thread_processor_time_ns: Option<u64>,
        raised: bool,
        lane: u32,
    },
    Value(f64),
}

/// A block a node finished or a value it reported, apart from its name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FinishedBlockOrValue {
    /// When the block began or the value was reported, on the machine's monotonic clock.
    pub(super) at_ns: u64,
    /// The tick of the run it was in, for one that had one.
    pub(super) tick: Option<TickOfARecordedRun>,
    pub(super) what: BlockOrValue,
}

impl FinishedBlockOrValue {
    /// It as the helper that has it writes it for its parent, its name being `name_number`.
    pub(crate) fn as_a_helper_writes_it(
        &self,
        name_number: u32,
    ) -> HelperProcessBlockOrValueOfItsNode {
        let written = HelperProcessBlockOrValueOfItsNode {
            at_monotonic_ns: self.at_ns,
            tick_index: self.tick.map_or(0, |tick| tick.index),
            beat_epoch: self.tick.map_or(0, |tick| tick.beat_epoch),
            what_its_tick_counts: self.tick.map_or(FINISHED_NODE_RUN_ON_NO_TICK, |tick| {
                tick.counts.as_a_helper_writes_it()
            }),
            name_number,
            ..HelperProcessBlockOrValueOfItsNode::default()
        };
        match self.what {
            BlockOrValue::Block {
                elapsed_ns,
                thread_processor_time_ns,
                raised,
                lane,
            } => HelperProcessBlockOrValueOfItsNode {
                elapsed_ns,
                thread_processor_time_ns: thread_processor_time_ns.unwrap_or_default(),
                its_thread_processor_time_was_measured: u32::from(
                    thread_processor_time_ns.is_some(),
                ),
                lane,
                what_it_is: if raised {
                    A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED
                } else {
                    A_BLOCK_OF_A_HELPERS_NODE
                },
                ..written
            },
            BlockOrValue::Value(value) => HelperProcessBlockOrValueOfItsNode {
                value,
                what_it_is: A_VALUE_OF_A_HELPERS_NODE,
                ..written
            },
        }
    }

    pub(super) fn as_a_helper_wrote_it(written: &HelperProcessBlockOrValueOfItsNode) -> Self {
        Self {
            at_ns: written.at_monotonic_ns,
            tick: WhatARecordedTickCounts::as_a_helper_wrote_it(written.what_its_tick_counts).map(
                |counts| TickOfARecordedRun {
                    index: written.tick_index,
                    counts,
                    beat_epoch: written.beat_epoch,
                },
            ),
            what: if written.what_it_is == A_VALUE_OF_A_HELPERS_NODE {
                BlockOrValue::Value(written.value)
            } else {
                BlockOrValue::Block {
                    elapsed_ns: written.elapsed_ns,
                    thread_processor_time_ns: (written.its_thread_processor_time_was_measured != 0)
                        .then_some(written.thread_processor_time_ns),
                    raised: written.what_it_is == A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED,
                    lane: written.lane,
                }
            },
        }
    }
}

/// Which process a node's block ran in, so the lanes of one that started again are its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ProcessOfANodesBlocks {
    ThisOne,
    /// A helper, by its number among those that ran a node of the project.
    Helper(u32),
}

/// A block or value in a recording under way.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FinishedBlockOrValueOfANode {
    pub(super) row: RowOfANodeInRecordings,
    pub(super) process: ProcessOfANodesBlocks,
    pub(super) name: Arc<str>,
    pub(super) finished: FinishedBlockOrValue,
    /// Whether it is a block its process died in, drawn up to when that was seen.
    pub(super) its_process_died_in_it: bool,
}

/// Takes what a node marked while its project is recorded.
pub(crate) trait TakesTheBlocksAndValuesOfANode {
    /// `name` goes by `number` from now on, told before anything is taken by that.
    fn number_a_name(&self, number: u32, name: &str);
    /// The block in `place` began, `block` saying what is known of it.
    fn keep_a_block_under_way(&self, place: u32, name_number: u32, block: &FinishedBlockOrValue);
    fn forget_the_block_under_way(&self, place: u32);
    fn take(&self, name_number: u32, name: &Arc<str>, finished: FinishedBlockOrValue);
}

/// A block of a node's that began, for [`BlocksAndValuesOfANode::finish_a_block`].
#[must_use]
#[derive(Debug)]
pub struct BlockUnderWay {
    began_at_ns: u64,
    /// `None` for one that began while the project was not recorded.
    recorded: Option<RecordedBlockUnderWay>,
}

#[derive(Debug)]
struct RecordedBlockUnderWay {
    /// How many blocks the node began before it.
    number: u64,
    runs_on: WhatRunsABlock,
    began_on: ThreadOfThisProcess,
    processor_time_before_ns: Option<u64>,
    name_number: u32,
    tick: Option<TickOfARecordedRun>,
    /// Its place among the blocks whose beginnings are kept; `None` where there was none free.
    place: Option<u32>,
}

#[derive(Debug)]
struct LaneInUse {
    lane: u32,
    /// The blocks under way on it, the outermost first.
    blocks: Vec<u64>,
    latest_began_at_ns: u64,
}

/// What a node's blocks and values have in common while it runs: the names they go by and the
/// lanes its blocks are on.
#[derive(Debug, Default)]
pub(crate) struct BlocksAndValuesOfANode(Mutex<NamesAndLanes>);

#[derive(Debug, Default)]
struct NamesAndLanes {
    names: Vec<Arc<str>>,
    number_of_each_name: HashMap<Arc<str>, u32>,
    other_names: Option<Arc<str>>,
    values_reported_under_other_names: u64,
    blocks_begun: u64,
    lane_of_each: HashMap<WhatRunsABlock, LaneInUse>,
    /// Since when each lane is free, on the machine's monotonic clock; `None` for one in use.
    free_since_ns: Vec<Option<u64>>,
    /// A bit for each place a block under way is kept in.
    places_taken: u64,
}

const _: () = assert!(BLOCKS_UNDER_WAY_A_BOARD_HOLDS == u64::BITS as usize);

impl NamesAndLanes {
    fn number_of(&mut self, name: &str, goes_to: &impl TakesTheBlocksAndValuesOfANode) -> u32 {
        if let Some(number) = self.number_of_each_name.get(name) {
            return *number;
        }
        if self.names.len() == NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS {
            return NUMBER_OF_OTHER_NAMES;
        }
        let number = self.names.len() as u32;
        let name: Arc<str> = name.into();
        goes_to.number_a_name(number, &name);
        self.names.push(Arc::clone(&name));
        self.number_of_each_name.insert(name, number);
        number
    }

    fn name_of(&mut self, number: u32) -> Arc<str> {
        match self.names.get(number as usize) {
            Some(name) => Arc::clone(name),
            None => Arc::clone(self.other_names.get_or_insert_with(|| OTHER_NAMES.into())),
        }
    }

    /// The first lane free since `since_ns` or longer, in use from now on.
    fn take_a_lane_free_since(&mut self, since_ns: u64) -> u32 {
        let free = self
            .free_since_ns
            .iter()
            .position(|free_since_ns| free_since_ns.is_some_and(|free| free <= since_ns));
        let lane = free.unwrap_or_else(|| {
            self.free_since_ns.push(None);
            self.free_since_ns.len() - 1
        });
        self.free_since_ns[lane] = None;
        lane as u32
    }

    fn take_a_place(&mut self) -> Option<u32> {
        let place = self.places_taken.trailing_ones();
        (place < u64::BITS).then(|| {
            self.places_taken |= 1 << place;
            place
        })
    }

    /// The lane the block numbered `number` was on from `began_at_ns` to `finished_at_ns`, which
    /// `runs_on` ran.
    fn lane_of_the_finished_block(
        &mut self,
        number: u64,
        runs_on: WhatRunsABlock,
        began_at_ns: u64,
        finished_at_ns: u64,
    ) -> u32 {
        let Some(in_use) = self.lane_of_each.get_mut(&runs_on) else {
            return self.lane_apart(began_at_ns, finished_at_ns);
        };
        let lane = in_use.lane;
        let is_the_innermost = in_use.blocks.last() == Some(&number);
        in_use.blocks.retain(|block| *block != number);
        if in_use.blocks.is_empty() {
            self.lane_of_each.remove(&runs_on);
            self.free_since_ns[lane as usize] = Some(finished_at_ns);
        }
        if is_the_innermost {
            lane
        } else {
            self.lane_apart(began_at_ns, finished_at_ns)
        }
    }

    fn lane_apart(&mut self, began_at_ns: u64, finished_at_ns: u64) -> u32 {
        let lane = self.take_a_lane_free_since(began_at_ns);
        self.free_since_ns[lane as usize] = Some(finished_at_ns);
        lane
    }
}

fn tick_of_this_threads_run(
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
) -> Option<TickOfARecordedRun> {
    tick_of_the_run_in_progress().map(|tick| TickOfARecordedRun::of_a_run_on(tick, project_clock))
}

impl BlocksAndValuesOfANode {
    /// Begin the block `name` on this thread, or in the async task numbered `async_task`, and tell
    /// `goes_to` of it, which is `None` while the project is not recorded.
    pub(crate) fn begin_a_block(
        &self,
        name: &str,
        async_task: Option<u64>,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        goes_to: Option<&impl TakesTheBlocksAndValuesOfANode>,
    ) -> BlockUnderWay {
        let Some(goes_to) = goes_to else {
            return BlockUnderWay {
                began_at_ns: MediaClock::now().as_nanos() as u64,
                recorded: None,
            };
        };
        let tick = tick_of_this_threads_run(project_clock);
        let began_on = ThreadOfThisProcess::this_one();
        let runs_on =
            async_task.map_or(WhatRunsABlock::Thread(began_on), WhatRunsABlock::AsyncTask);
        let mut state = self.0.lock();
        let name_number = state.number_of(&name_as_recorded(name), goes_to);
        let number = state.blocks_begun;
        state.blocks_begun += 1;
        let now_ns = MediaClock::now().as_nanos() as u64;
        let (lane, began_at_ns) = if let Some(in_use) = state.lane_of_each.get_mut(&runs_on) {
            // Later than the one around it even where the clock has not moved, so it is inside.
            in_use.latest_began_at_ns = now_ns.max(in_use.latest_began_at_ns + 1);
            in_use.blocks.push(number);
            (in_use.lane, in_use.latest_began_at_ns)
        } else {
            let lane = state.take_a_lane_free_since(now_ns);
            state.lane_of_each.insert(
                runs_on,
                LaneInUse {
                    lane,
                    blocks: vec![number],
                    latest_began_at_ns: now_ns,
                },
            );
            (lane, now_ns)
        };
        let place = state.take_a_place();
        drop(state);
        if let Some(place) = place {
            goes_to.keep_a_block_under_way(
                place,
                name_number,
                &FinishedBlockOrValue {
                    at_ns: began_at_ns,
                    tick,
                    what: BlockOrValue::Block {
                        elapsed_ns: 0,
                        thread_processor_time_ns: None,
                        raised: false,
                        lane,
                    },
                },
            );
        }
        BlockUnderWay {
            began_at_ns,
            recorded: Some(RecordedBlockUnderWay {
                number,
                runs_on,
                began_on,
                // One task gives its thread to others while it waits.
                processor_time_before_ns: match runs_on {
                    WhatRunsABlock::Thread(_) => processor_time_of_this_thread_ns(),
                    WhatRunsABlock::AsyncTask(_) => None,
                },
                name_number,
                tick,
                place,
            }),
        }
    }

    /// Finish `block`, telling `goes_to` where its beginning was, and answer how long it took in
    /// milliseconds. `raised` is whether it ended by raising.
    pub(crate) fn finish_a_block(
        &self,
        block: BlockUnderWay,
        raised: bool,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) -> f64 {
        let finished_at_ns = (MediaClock::now().as_nanos() as u64).max(block.began_at_ns);
        let elapsed_ns = finished_at_ns - block.began_at_ns;
        let elapsed_ms = elapsed_ns as f64 / 1_000_000.0;
        let Some(recorded) = block.recorded else {
            return elapsed_ms;
        };
        let thread_processor_time_ns = recorded
            .processor_time_before_ns
            .filter(|_| recorded.began_on == ThreadOfThisProcess::this_one())
            .zip(processor_time_of_this_thread_ns())
            .map(|(before_ns, after_ns)| after_ns.saturating_sub(before_ns));
        let mut state = self.0.lock();
        let lane = state.lane_of_the_finished_block(
            recorded.number,
            recorded.runs_on,
            block.began_at_ns,
            finished_at_ns,
        );
        let name = state.name_of(recorded.name_number);
        if let Some(place) = recorded.place {
            goes_to.forget_the_block_under_way(place);
            state.places_taken &= !(1 << place);
        }
        goes_to.take(
            recorded.name_number,
            &name,
            FinishedBlockOrValue {
                at_ns: block.began_at_ns,
                tick: recorded.tick,
                what: BlockOrValue::Block {
                    elapsed_ns,
                    thread_processor_time_ns,
                    raised,
                    lane,
                },
            },
        );
        elapsed_ms
    }

    /// Tell `goes_to` that the node reported `value` under `name`. One past the most names counts
    /// how many were reported so; one that is not a number is left out.
    pub(crate) fn report_a_value(
        &self,
        name: &str,
        value: f64,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) {
        if !value.is_finite() {
            return;
        }
        let tick = tick_of_this_threads_run(project_clock);
        let mut state = self.0.lock();
        let number = state.number_of(&name_as_recorded(name), goes_to);
        let value = if number == NUMBER_OF_OTHER_NAMES {
            state.values_reported_under_other_names += 1;
            state.values_reported_under_other_names as f64
        } else {
            value
        };
        let name = state.name_of(number);
        goes_to.take(
            number,
            &name,
            FinishedBlockOrValue {
                at_ns: MediaClock::now().as_nanos() as u64,
                tick,
                what: BlockOrValue::Value(value),
            },
        );
    }
}

#[cfg(test)]
mod tests;
