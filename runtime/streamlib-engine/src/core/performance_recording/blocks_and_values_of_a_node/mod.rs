// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks a node's own code times inside its runs, and the values it reports.
//!
//! A recording draws a block inside another only where the one began and finished within the other
//! on the same thread or async task. So each thread or task with a block under way has a lane of
//! its own, given back as its last one finishes, and a block that finishes while one begun after it
//! goes on, as a generator can leave them, is moved to a lane that was free all along.
//!
//! What the blocks and values of each name came to is kept whether or not the project is recorded.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use streamlib_ipc_types::{
    A_BLOCK_OF_A_HELPERS_NODE, A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED, A_VALUE_OF_A_HELPERS_NODE,
    BLOCKS_UNDER_WAY_A_BOARD_HOLDS, BYTES_ONE_NAME_A_NODE_GIVES_HOLDS,
    BlocksAndValuesOfOneNameBoardEntry, FINISHED_NODE_RUN_ON_NO_TICK,
    HelperProcessBlockOrValueOfItsNode, NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS,
};

use super::finished_engine_work::ThreadOfThisProcess;
use super::finished_node_run::{TickOfARecordedRun, WhatARecordedTickCounts};
use super::machine_clocks_a_recording_reads::processor_time_of_this_thread_ns;
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use super::requests_to_the_engine::RequestToTheEngine;
use crate::core::error::{Error, Result};
use crate::core::execution::continuous_schedule::tick_of_the_run_in_progress;
use crate::core::execution::node_scheduling_loop::ClockANodeSchedulingLoopPacesOn;
use crate::core::media_clock::MediaClock;

/// The number every name past the most a node may use goes by.
pub(crate) const NUMBER_OF_OTHER_NAMES: u32 = NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS as u32;

/// The name every one past the most a node may use goes by.
pub(crate) const OTHER_NAMES: &str = "other names";

/// How much later than now a block may be said to begin so that it stays on a lane whose last block
/// finished within the same reading of a coarse clock.
const A_LANE_IS_FREE_WITHIN_NS: u64 = 1_000;

/// `name` as a recording holds it, whatever a node gave: as many whole characters as fit, no zero
/// byte among them, and `unnamed` for none.
fn name_as_recorded(name: Cow<'_, str>) -> Cow<'_, str> {
    let name = if name.contains('\0') {
        Cow::Owned(name.replace('\0', ""))
    } else {
        name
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

/// A moment one thread was at.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MomentOfAThread {
    /// On the machine's monotonic clock.
    at_ns: u64,
    thread: ThreadOfThisProcess,
    /// The processor time the thread had spent by then, where it was measured.
    processor_time_ns: Option<u64>,
}

impl MomentOfAThread {
    /// Now on this thread, with the processor time it spent when `measures_processor_time`.
    pub(super) fn now(measures_processor_time: bool) -> Self {
        Self {
            at_ns: MediaClock::now().as_nanos() as u64,
            thread: ThreadOfThisProcess::this_one(),
            processor_time_ns: measures_processor_time
                .then(processor_time_of_this_thread_ns)
                .flatten(),
        }
    }

    /// Now on this thread, without the processor time it spent.
    pub(super) fn now_without_processor_time() -> Self {
        Self::now(false)
    }

    pub(super) fn thread(&self) -> ThreadOfThisProcess {
        self.thread
    }
}

/// What runs a block, one thing at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum WhatRunsABlock {
    Thread(ThreadOfThisProcess),
    AsyncTask(u64),
}

/// How a block of a node's ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HowABlockEnded {
    Finished,
    Raised,
    /// Its process died in it, so it is as long as it was until that was seen.
    ItsProcessDied,
}

/// Whose a block is, which says where its length goes beside a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhoseBlockItIs {
    /// One the node's own code timed, told among the node's timings too.
    TheNodesOwnCode,
    /// The call of a function node that runs inside the node's, going by that node's run id.
    AFunctionNodeItCalls,
    /// One of the interpreter running the node, such as a garbage collection.
    ItsInterpreter,
    /// A wait for the engine to answer a request.
    ARequestToTheEngine,
}

/// A block of a node's as a recording holds it, or a value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum BlockOrValue {
    Block {
        elapsed_ns: u64,
        /// The processor time its thread spent in it, where the platform measures that and one
        /// thread ran it with nothing else.
        thread_processor_time_ns: Option<u64>,
        ended: HowABlockEnded,
        lane: u32,
        /// The request to the engine it waited on, for one that did.
        request: Option<RequestToTheEngine>,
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
                ended,
                lane,
                request,
            } => HelperProcessBlockOrValueOfItsNode {
                elapsed_ns,
                thread_processor_time_ns: thread_processor_time_ns.unwrap_or_default(),
                its_thread_processor_time_was_measured: u32::from(
                    thread_processor_time_ns.is_some(),
                ),
                lane,
                bytes_of_its_request: request.map_or(0, |request| request.bytes),
                number_of_its_request: request.map_or(0, |request| request.number),
                what_it_is: if ended == HowABlockEnded::Raised {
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
                    ended: if written.what_it_is == A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED {
                        HowABlockEnded::Raised
                    } else {
                        HowABlockEnded::Finished
                    },
                    lane: written.lane,
                    request: (written.number_of_its_request != 0).then_some(RequestToTheEngine {
                        number: written.number_of_its_request,
                        bytes: written.bytes_of_its_request,
                    }),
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
}

/// Takes what a node marks. One in the recording's own process has no use for what is kept for a
/// parent: what each name came to, and the blocks under way, which are for a process that dies.
pub(crate) trait TakesTheBlocksAndValuesOfANode {
    /// The blocks and values of the name numbered `name_number` came to `came_to`, told before any
    /// of them is taken by that number, then by
    /// [`BlocksAndValuesOfANode::tell_what_each_name_came_to`].
    fn keep_what_one_name_came_to(
        &self,
        _name_number: u32,
        _came_to: &BlocksAndValuesOfOneNameBoardEntry,
    ) {
    }
    /// The block in `place` began, `block` saying what is known of it.
    fn keep_a_block_under_way(
        &self,
        _place: u32,
        _name_number: u32,
        _block: &FinishedBlockOrValue,
    ) {
    }
    fn forget_the_block_under_way(&self, _place: u32) {}
    /// Record `finished`, asked only while the project is recorded.
    fn take(&self, name_number: u32, name: &Arc<str>, finished: FinishedBlockOrValue);
}

/// A block of a node's that began, for
/// [`HelperProcessLossCountBoardWriter::finish_a_block_of_its_node`](crate::iceoryx2::HelperProcessLossCountBoardWriter::finish_a_block_of_its_node).
#[must_use]
#[derive(Debug)]
pub struct BlockUnderWay {
    /// How many blocks the node began before it.
    number: u64,
    name_number: u32,
    whose: WhoseBlockItIs,
    runs_on: WhatRunsABlock,
    began_at_ns: u64,
    /// `None` for one that began while the project was not recorded.
    recorded: Option<RecordedBlockUnderWay>,
    request: Option<RequestToTheEngine>,
}

impl BlockUnderWay {
    /// Whether this thread runs it, or the async task numbered `async_task`.
    pub fn is_run_here(&self, async_task: Option<u64>) -> bool {
        self.runs_on
            == async_task.map_or_else(
                || WhatRunsABlock::Thread(ThreadOfThisProcess::this_one()),
                WhatRunsABlock::AsyncTask,
            )
    }

    /// It, having waited on `request`, for a block that is
    /// [`WhoseBlockItIs::ARequestToTheEngine`].
    pub fn having_waited_on(mut self, request: RequestToTheEngine) -> Self {
        self.request = Some(request);
        self
    }

    /// Now on this thread, with what is measured as this block finishes.
    pub(crate) fn now_as_it_finishes(&self) -> MomentOfAThread {
        MomentOfAThread::now(
            self.recorded
                .as_ref()
                .is_some_and(|recorded| recorded.processor_time_before_ns.is_some()),
        )
    }
}

#[derive(Debug)]
struct RecordedBlockUnderWay {
    began_on: ThreadOfThisProcess,
    processor_time_before_ns: Option<u64>,
    tick: Option<TickOfARecordedRun>,
    /// Its place among the blocks whose beginnings are kept; `None` where there was none free.
    place: Option<u32>,
}

/// What a recording holds of a block that is known as it begins.
#[derive(Debug, Clone, Copy)]
pub(super) struct WhatIsRecordedOfABlock {
    tick: Option<TickOfARecordedRun>,
}

impl WhatIsRecordedOfABlock {
    /// Of one in a run on `tick`.
    pub(super) fn of(tick: Option<TickOfARecordedRun>) -> Self {
        Self { tick }
    }
}

/// One lane of a node's blocks, kept with its room for the next block once it is free.
#[derive(Debug, Default)]
struct LaneOfBlocks {
    /// What runs the blocks under way on it; `None` while it is free.
    in_use_by: Option<WhatRunsABlock>,
    /// The blocks under way on it, the outermost first.
    blocks: Vec<BlockOnALane>,
    /// When the latest of its blocks began or finished, on the machine's monotonic clock.
    latest_at_ns: u64,
}

#[derive(Debug)]
struct BlockOnALane {
    number: u64,
    /// The time spent so far in blocks of the node's own code inside it, time two of them were both
    /// under way counted once.
    in_blocks_inside_ns: u64,
    /// When the latest of those finished.
    latest_inside_finished_at_ns: u64,
}

impl BlockOnALane {
    fn numbered(number: u64) -> Self {
        Self {
            number,
            in_blocks_inside_ns: 0,
            latest_inside_finished_at_ns: 0,
        }
    }

    fn one_inside_finished(&mut self, began_at_ns: u64, finished_at_ns: u64) {
        let since_ns = began_at_ns.max(self.latest_inside_finished_at_ns);
        self.in_blocks_inside_ns += finished_at_ns.saturating_sub(since_ns);
        self.latest_inside_finished_at_ns = finished_at_ns;
    }
}

/// How a block that finished was on its lane.
#[derive(Debug)]
struct FinishedOnItsLane {
    lane: u32,
    finished_at_ns: u64,
    in_blocks_inside_ns: u64,
}

/// A name a node gave, and what its blocks and values came to.
#[derive(Debug)]
struct NameOfBlocksAndValues {
    name: Arc<str>,
    came_to: BlocksAndValuesOfOneNameBoardEntry,
    /// Whether `came_to` changed since [`BlocksAndValuesOfANode::tell_what_each_name_came_to`].
    changed_since_told: bool,
}

impl NameOfBlocksAndValues {
    fn of(name: &str) -> Self {
        Self {
            name: name.into(),
            came_to: BlocksAndValuesOfOneNameBoardEntry::named(name),
            changed_since_told: false,
        }
    }
}

/// What a node's blocks and values have in common while it runs: the names they go by, the
/// lanes its blocks are on and where the ones under way are kept.
#[derive(Debug, Default)]
pub(crate) struct BlocksAndValuesOfANode(Mutex<NamesLanesAndPlaces>);

#[derive(Debug, Default)]
struct NamesLanesAndPlaces {
    /// By number, the one the others go by among them once there are any.
    names: Vec<NameOfBlocksAndValues>,
    number_of_each_name: HashMap<Arc<str>, u32>,
    blocks_begun: u64,
    /// By number.
    lanes: Vec<LaneOfBlocks>,
    /// A bit for each place a block under way is kept in.
    places_taken: u64,
}

const _: () = assert!(BLOCKS_UNDER_WAY_A_BOARD_HOLDS == u64::BITS as usize);

impl NamesLanesAndPlaces {
    /// The number of `name`, one of [`Self::names`] from now on.
    fn number_of(&mut self, name: &str, goes_to: &impl TakesTheBlocksAndValuesOfANode) -> u32 {
        if let Some(number) = self.number_of_each_name.get(name) {
            return *number;
        }
        let number = self.names.len() as u32;
        if number > NUMBER_OF_OTHER_NAMES {
            return NUMBER_OF_OTHER_NAMES;
        }
        let named = if number == NUMBER_OF_OTHER_NAMES {
            NameOfBlocksAndValues::of(OTHER_NAMES)
        } else {
            let named = NameOfBlocksAndValues::of(name);
            self.number_of_each_name
                .insert(Arc::clone(&named.name), number);
            named
        };
        goes_to.keep_what_one_name_came_to(number, &named.came_to);
        self.names.push(named);
        number
    }

    /// The number of the first lane free by `by_ns`.
    fn a_lane_free_by(&mut self, by_ns: u64) -> usize {
        self.lanes
            .iter()
            .position(|lane| lane.in_use_by.is_none() && lane.latest_at_ns <= by_ns)
            .unwrap_or_else(|| {
                self.lanes.push(LaneOfBlocks::default());
                self.lanes.len() - 1
            })
    }

    fn lane_in_use_by(&self, runs_on: WhatRunsABlock) -> Option<usize> {
        self.lanes
            .iter()
            .position(|lane| lane.in_use_by == Some(runs_on))
    }

    fn take_a_place(&mut self) -> Option<u32> {
        let place = self.places_taken.trailing_ones();
        (place < u64::BITS).then(|| {
            self.places_taken |= 1 << place;
            place
        })
    }

    fn give_back_the_place(&mut self, place: u32) {
        self.places_taken &= !(1 << place);
    }

    /// The lane the block numbered `number`, which `runs_on` runs, is on, and when it began:
    /// `now_ns`, or later where the clock has not moved since the one around or before it.
    fn lane_of_a_block_begun(
        &mut self,
        number: u64,
        runs_on: WhatRunsABlock,
        now_ns: u64,
    ) -> (u32, u64) {
        let (number_of_the_lane, began_at_ns) = match self.lane_in_use_by(runs_on) {
            Some(lane) => (lane, now_ns.max(self.lanes[lane].latest_at_ns + 1)),
            None => {
                let lane = self.a_lane_free_by(now_ns + A_LANE_IS_FREE_WITHIN_NS);
                (lane, now_ns.max(self.lanes[lane].latest_at_ns))
            }
        };
        let lane = &mut self.lanes[number_of_the_lane];
        lane.in_use_by = Some(runs_on);
        lane.latest_at_ns = began_at_ns;
        lane.blocks.push(BlockOnALane::numbered(number));
        (number_of_the_lane as u32, began_at_ns)
    }

    /// How the block numbered `number`, which `runs_on` ran, was on its lane from `began_at_ns`. It
    /// finished at `now_ns`, or later where one inside it was said to. Its time was spent in the
    /// block around it, in a block inside that one where `whose` says it is the node's own code.
    fn lane_of_the_block_finished(
        &mut self,
        number: u64,
        whose: WhoseBlockItIs,
        runs_on: WhatRunsABlock,
        began_at_ns: u64,
        now_ns: u64,
    ) -> FinishedOnItsLane {
        let now_ns = now_ns.max(began_at_ns);
        let Some(number_of_the_lane) = self.lane_in_use_by(runs_on) else {
            return FinishedOnItsLane {
                lane: self.lane_apart(began_at_ns, now_ns),
                finished_at_ns: now_ns,
                in_blocks_inside_ns: 0,
            };
        };
        let lane = &mut self.lanes[number_of_the_lane];
        let finished_at_ns = now_ns.max(lane.latest_at_ns);
        lane.latest_at_ns = finished_at_ns;
        let place = lane.blocks.iter().rposition(|on| on.number == number);
        let is_the_innermost = place.is_some_and(|place| place + 1 == lane.blocks.len());
        let in_blocks_inside_ns =
            place.map_or(0, |place| lane.blocks.remove(place).in_blocks_inside_ns);
        let around = place.and_then(|place| lane.blocks.get_mut(place.checked_sub(1)?));
        if let Some(around) = around {
            if whose == WhoseBlockItIs::TheNodesOwnCode {
                around.one_inside_finished(began_at_ns, finished_at_ns);
            } else {
                around.in_blocks_inside_ns += in_blocks_inside_ns;
            }
        }
        if lane.blocks.is_empty() {
            lane.in_use_by = None;
        }
        FinishedOnItsLane {
            lane: if is_the_innermost {
                number_of_the_lane as u32
            } else {
                self.lane_apart(began_at_ns, finished_at_ns)
            },
            finished_at_ns,
            in_blocks_inside_ns,
        }
    }

    fn lane_apart(&mut self, began_at_ns: u64, finished_at_ns: u64) -> u32 {
        let lane = self.a_lane_free_by(began_at_ns);
        self.lanes[lane].latest_at_ns = finished_at_ns;
        lane as u32
    }
}

fn tick_of_this_threads_run(
    project_clock: &impl ClockANodeSchedulingLoopPacesOn,
) -> Option<TickOfARecordedRun> {
    tick_of_the_run_in_progress().map(|tick| TickOfARecordedRun::of_a_run_on(tick, project_clock))
}

impl BlocksAndValuesOfANode {
    /// Begin the block `name` on this thread, or in the async task numbered `async_task`, telling
    /// `goes_to` of it where `its_project_is_recorded`.
    pub(crate) fn begin_a_block(
        &self,
        name: Cow<'_, str>,
        whose: WhoseBlockItIs,
        async_task: Option<u64>,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
        its_project_is_recorded: bool,
    ) -> BlockUnderWay {
        // One task gives its thread to others while it waits.
        let measures_processor_time = its_project_is_recorded && async_task.is_none();
        self.begin_a_block_run_by(
            async_task,
            || MomentOfAThread::now(measures_processor_time),
            name,
            whose,
            its_project_is_recorded
                .then(|| WhatIsRecordedOfABlock::of(tick_of_this_threads_run(project_clock))),
            goes_to,
        )
    }

    /// [`Self::begin_a_block`] of a block of the node's own code that began `at` a moment on a
    /// thread; `recorded` is `None` while the project is not recorded.
    pub(super) fn begin_a_block_marked_at(
        &self,
        at: MomentOfAThread,
        name: Cow<'_, str>,
        recorded: Option<WhatIsRecordedOfABlock>,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) -> BlockUnderWay {
        let whose = WhoseBlockItIs::TheNodesOwnCode;
        self.begin_a_block_run_by(None, || at, name, whose, recorded, goes_to)
    }

    /// `began` answers the moment the block began, asked once the lanes of other threads' blocks
    /// stay as they are.
    fn begin_a_block_run_by(
        &self,
        async_task: Option<u64>,
        began: impl FnOnce() -> MomentOfAThread,
        name: Cow<'_, str>,
        whose: WhoseBlockItIs,
        recorded: Option<WhatIsRecordedOfABlock>,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) -> BlockUnderWay {
        let name = name_as_recorded(name);
        let mut state = self.0.lock();
        let name_number = state.number_of(&name, goes_to);
        let number = state.blocks_begun;
        state.blocks_begun += 1;
        let began = began();
        let runs_on = async_task.map_or(
            WhatRunsABlock::Thread(began.thread),
            WhatRunsABlock::AsyncTask,
        );
        let (lane, began_at_ns) = state.lane_of_a_block_begun(number, runs_on, began.at_ns);
        let recorded = recorded.map(|WhatIsRecordedOfABlock { tick }| RecordedBlockUnderWay {
            began_on: began.thread,
            processor_time_before_ns: began.processor_time_ns,
            tick,
            place: state.take_a_place(),
        });
        drop(state);
        if let Some(RecordedBlockUnderWay {
            tick,
            place: Some(place),
            ..
        }) = recorded
        {
            goes_to.keep_a_block_under_way(
                place,
                name_number,
                &FinishedBlockOrValue {
                    at_ns: began_at_ns,
                    tick,
                    what: BlockOrValue::Block {
                        elapsed_ns: 0,
                        thread_processor_time_ns: None,
                        ended: HowABlockEnded::Finished,
                        lane,
                        request: None,
                    },
                },
            );
        }
        BlockUnderWay {
            number,
            name_number,
            whose,
            runs_on,
            began_at_ns,
            recorded,
            request: None,
        }
    }

    /// Finish `block`, which `raised` or not, telling `goes_to` where its beginning was. One of the
    /// node's own code that did not raise counts among those of its name.
    pub(crate) fn finish_a_block(
        &self,
        block: BlockUnderWay,
        raised: bool,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) {
        self.finish_a_block_marked_at(block.now_as_it_finishes(), block, raised, goes_to);
    }

    /// [`Self::finish_a_block`] of a block that finished `at` a moment on a thread.
    pub(crate) fn finish_a_block_marked_at(
        &self,
        at: MomentOfAThread,
        block: BlockUnderWay,
        raised: bool,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) {
        let mut state = self.0.lock();
        let FinishedOnItsLane {
            lane,
            finished_at_ns,
            in_blocks_inside_ns,
        } = state.lane_of_the_block_finished(
            block.number,
            block.whose,
            block.runs_on,
            block.began_at_ns,
            at.at_ns,
        );
        let elapsed_ns = finished_at_ns - block.began_at_ns;
        // `None` for a block another node's names were asked for.
        let Some(NameOfBlocksAndValues {
            name,
            came_to,
            changed_since_told,
        }) = state.names.get_mut(block.name_number as usize)
        else {
            return;
        };
        if block.whose == WhoseBlockItIs::TheNodesOwnCode && !raised {
            let own_ns = elapsed_ns.saturating_sub(in_blocks_inside_ns);
            came_to.count_a_block(finished_at_ns, elapsed_ns, own_ns);
            *changed_since_told = true;
        }
        let Some(recorded) = block.recorded else {
            return;
        };
        let name = Arc::clone(name);
        if let Some(place) = recorded.place {
            goes_to.forget_the_block_under_way(place);
            state.give_back_the_place(place);
        }
        let thread_processor_time_ns = recorded
            .processor_time_before_ns
            .filter(|_| recorded.began_on == at.thread)
            .zip(at.processor_time_ns)
            .map(|(before_ns, after_ns)| after_ns.saturating_sub(before_ns));
        goes_to.take(
            block.name_number,
            &name,
            FinishedBlockOrValue {
                at_ns: block.began_at_ns,
                tick: recorded.tick,
                what: BlockOrValue::Block {
                    elapsed_ns,
                    thread_processor_time_ns,
                    ended: if raised {
                        HowABlockEnded::Raised
                    } else {
                        HowABlockEnded::Finished
                    },
                    lane,
                    request: block.request,
                },
            },
        );
    }

    /// Add that the node spent `milliseconds` on what `name` names by `reported_at_ns`, among the
    /// blocks of that name. Refused for a name that would be cut, and for a time that is negative
    /// or not a number.
    pub(crate) fn add_a_time_the_node_reports(
        &self,
        name: &str,
        milliseconds: f64,
        reported_at_ns: u64,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) -> Result<()> {
        if !BlocksAndValuesOfOneNameBoardEntry::holds_the_name(name) {
            return Err(Error::Configuration(format!(
                "a node timing's name is 1 to {BYTES_ONE_NAME_A_NODE_GIVES_HOLDS} bytes of UTF-8 \
                 with no zero byte; {name:?} is not"
            )));
        }
        if !milliseconds.is_finite() || milliseconds < 0.0 {
            return Err(Error::Configuration(format!(
                "the node timing '{name}' is a time of zero or more milliseconds, not \
                 {milliseconds}"
            )));
        }
        let elapsed_ns = (milliseconds * 1_000_000.0).round() as u64;
        let mut state = self.0.lock();
        let number = state.number_of(name, goes_to);
        let named = &mut state.names[number as usize];
        named
            .came_to
            .count_a_block(reported_at_ns, elapsed_ns, elapsed_ns);
        named.changed_since_told = true;
        Ok(())
    }

    /// Note that the node reported `value` under `name`, telling `goes_to` of it where
    /// `its_project_is_recorded`. One past the most names counts how many were reported so; one that
    /// is not a number is left out.
    pub(crate) fn report_a_value(
        &self,
        name: &str,
        value: f64,
        project_clock: &impl ClockANodeSchedulingLoopPacesOn,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
        its_project_is_recorded: bool,
    ) {
        let recorded_at = its_project_is_recorded.then(|| {
            (
                MomentOfAThread::now_without_processor_time(),
                tick_of_this_threads_run(project_clock),
            )
        });
        self.report_a_value_marked_at(name, value, recorded_at, goes_to);
    }

    /// [`Self::report_a_value`] of a value reported at `recorded_at`, a moment on a thread and the
    /// tick of its run; `None` while the project is not recorded.
    pub(super) fn report_a_value_marked_at(
        &self,
        name: &str,
        value: f64,
        recorded_at: Option<(MomentOfAThread, Option<TickOfARecordedRun>)>,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) {
        if !value.is_finite() {
            return;
        }
        let mut state = self.0.lock();
        let number = state.number_of(&name_as_recorded(Cow::Borrowed(name)), goes_to);
        let NameOfBlocksAndValues {
            name,
            came_to,
            changed_since_told,
        } = &mut state.names[number as usize];
        let value = if number == NUMBER_OF_OTHER_NAMES {
            (came_to.values_reported + 1) as f64
        } else {
            value
        };
        came_to.note_a_value(value);
        *changed_since_told = true;
        if let Some((at, tick)) = recorded_at {
            goes_to.take(
                number,
                name,
                FinishedBlockOrValue {
                    at_ns: at.at_ns,
                    tick,
                    what: BlockOrValue::Value(value),
                },
            );
        }
    }

    /// Tell `goes_to` what each name came to by `second_end_monotonic_ns`, a whole second of the
    /// machine's monotonic clock, whose blocks or values came to more since it was told.
    pub(crate) fn tell_what_each_name_came_to(
        &self,
        second_end_monotonic_ns: u64,
        goes_to: &impl TakesTheBlocksAndValuesOfANode,
    ) {
        for (number, named) in self.0.lock().names.iter_mut().enumerate() {
            if named.changed_since_told {
                let told = named
                    .came_to
                    .until_the_second_that_ended_at(second_end_monotonic_ns);
                goes_to.keep_what_one_name_came_to(number as u32, &told);
                named.changed_since_told = told != named.came_to;
            }
        }
    }

    /// What the blocks and values of each name came to, in the order the node first gave each.
    pub(crate) fn of_each_name(&self) -> Vec<BlocksAndValuesOfOneNameBoardEntry> {
        self.0
            .lock()
            .names
            .iter()
            .map(|name| name.came_to)
            .collect()
    }
}

#[cfg(test)]
mod tests;
