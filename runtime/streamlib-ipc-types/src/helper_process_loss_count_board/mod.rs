// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use iceoryx2::prelude::*;

mod blocks_and_values_of_a_helpers_node;
mod messages_of_a_helpers_node;
mod messages_of_a_link;
mod runs_of_a_node;

pub use blocks_and_values_of_a_helpers_node::{
    A_BLOCK_OF_A_HELPERS_NODE, A_BLOCK_OF_A_HELPERS_NODE_THAT_RAISED, A_VALUE_OF_A_HELPERS_NODE,
    BLOCKS_AND_VALUES_A_BOARD_PAGE_HOLDS, BLOCKS_AND_VALUES_PAGES_A_BOARD_HOLDS,
    BLOCKS_UNDER_WAY_A_BOARD_HOLDS, BYTES_ONE_NAME_A_NODE_GIVES_HOLDS,
    HelperProcessBlockOrValueOfItsNode, HelperProcessBlocksAndValuesPageBoardEntry,
    HelperProcessNameOfABlockOrValueBoardEntry, NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS,
};

pub use messages_of_a_helpers_node::{
    A_MESSAGE_A_HELPERS_NODE_READ, A_MESSAGE_A_HELPERS_NODE_SENT,
    BYTES_ONE_NAME_OF_A_MESSAGES_WAY_HOLDS, HelperProcessMessageOfItsNode,
    HelperProcessMessagesPageBoardEntry, MESSAGES_A_BOARD_PAGE_HOLDS, MESSAGES_A_HELPERS_NODE_LOST,
    MESSAGES_A_HELPERS_NODE_PASSED_OVER, MESSAGES_PAGES_A_BOARD_HOLDS,
    MESSAGES_PAST_THE_MOST_RECORDED_OF_A_RUN,
};

pub use messages_of_a_link::{
    ContentReadAtOneMoment, ContentReadInOneSecond, ContentReadOnOneLink,
    MessagesOfOneLinkAtItsReader, READERS_ONE_OUTPUT_PORT_HAS_AT_MOST, ReaderOfAnOutputPort,
    ReadersOfAnOutputPortBoardEntry,
};

pub use runs_of_a_node::{
    CountOfEachLengthOfTime, RunOfANodeToCount, RunsOfANodeBySecondBoardEntry,
    RunsOfANodeInOneSecond,
};

/// The board section a [`HelperProcessLossCountBoardKey`] names an inbound-link slot in.
const HELPER_PROCESS_LOSS_COUNT_BOARD_INBOUND_LINK_SLOT_SECTION: u32 = 0;

/// The board section a [`HelperProcessLossCountBoardKey`] names an output port in.
const HELPER_PROCESS_LOSS_COUNT_BOARD_OUTPUT_PORT_SECTION: u32 = 1;

/// The board section holding the helper's one step-progress entry.
const HELPER_PROCESS_LOSS_COUNT_BOARD_STEP_PROGRESS_SECTION: u32 = 2;

/// The board section holding the helper's one function-node call breadcrumb.
const HELPER_PROCESS_LOSS_COUNT_BOARD_FUNCTION_NODE_CALL_BREADCRUMB_SECTION: u32 = 3;

/// The board section holding one state entry per stateful function node the
/// helper calls, by the node's breadcrumb number.
const HELPER_PROCESS_LOSS_COUNT_BOARD_FUNCTION_NODE_STATE_SECTION: u32 = 4;

/// The board section holding the helper's one function-node overrun entry.
const HELPER_PROCESS_LOSS_COUNT_BOARD_FUNCTION_NODE_OVERRUN_SECTION: u32 = 5;

/// The board section holding the named timings the helper's node last reported.
const HELPER_PROCESS_LOSS_COUNT_BOARD_NODE_TIMINGS_SECTION: u32 = 6;

/// The board section holding the pages of the helper's node's finished runs.
const HELPER_PROCESS_LOSS_COUNT_BOARD_FINISHED_NODE_RUNS_SECTION: u32 = 7;

/// The board section holding the names the helper's node gave its blocks and values.
const HELPER_PROCESS_LOSS_COUNT_BOARD_NAMES_OF_BLOCKS_AND_VALUES_SECTION: u32 = 8;

/// The board section holding the pages of the blocks and values the helper's node finished.
const HELPER_PROCESS_LOSS_COUNT_BOARD_BLOCKS_AND_VALUES_SECTION: u32 = 9;

/// The board section holding the blocks the helper's node has under way.
const HELPER_PROCESS_LOSS_COUNT_BOARD_BLOCKS_UNDER_WAY_SECTION: u32 = 10;

/// The board section holding the pages of the messages the helper's node sent and read.
const HELPER_PROCESS_LOSS_COUNT_BOARD_MESSAGES_SECTION: u32 = 11;

/// The board section holding the readers of each declared output port.
const HELPER_PROCESS_LOSS_COUNT_BOARD_READERS_OF_AN_OUTPUT_PORT_SECTION: u32 = 12;

/// The board section holding the runs of the helper's node by second.
const HELPER_PROCESS_LOSS_COUNT_BOARD_RUNS_OF_THE_NODE_BY_SECOND_SECTION: u32 = 13;

/// The key of one entry on a helper process's loss-count blackboard: an
/// inbound-link slot, a declared output port by its index or its readers, the helper's step
/// progress, its function-node call breadcrumb, the state of one stateful
/// function node it calls, the function node that overran its frame
/// interval, the named timings its node reported, a page of its node's
/// finished runs, or, of the blocks its node times and the values it reports, a
/// name, a page of the finished ones or a block under way, a page of its node's
/// messages, or its node's runs by second.
///
/// The iceoryx2 type name is pinned for the reason
/// [`DataChannelSampleUserHeader`](crate::DataChannelSampleUserHeader)'s is: the parent creates the board
/// and the helper opens it, and both must present the same key type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ZeroCopySend)]
#[type_name("HelperProcessLossCountBoardKey")]
#[repr(C)]
pub struct HelperProcessLossCountBoardKey {
    section: u32,
    index_within_section: u32,
}

impl HelperProcessLossCountBoardKey {
    /// The key of inbound-link slot `slot`.
    pub const fn inbound_link_slot(slot: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_INBOUND_LINK_SLOT_SECTION,
            index_within_section: slot,
        }
    }

    /// The key of the declared output port at `output_port_index`.
    pub const fn output_port(output_port_index: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_OUTPUT_PORT_SECTION,
            index_within_section: output_port_index,
        }
    }

    /// The key of the readers of the declared output port at `output_port_index`.
    pub const fn readers_of_an_output_port(output_port_index: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_READERS_OF_AN_OUTPUT_PORT_SECTION,
            index_within_section: output_port_index,
        }
    }

    /// The key of the helper's step-progress entry.
    pub const STEP_PROGRESS: Self = Self {
        section: HELPER_PROCESS_LOSS_COUNT_BOARD_STEP_PROGRESS_SECTION,
        index_within_section: 0,
    };

    /// The key of the helper's function-node call breadcrumb.
    pub const FUNCTION_NODE_CALL_BREADCRUMB: Self = Self {
        section: HELPER_PROCESS_LOSS_COUNT_BOARD_FUNCTION_NODE_CALL_BREADCRUMB_SECTION,
        index_within_section: 0,
    };

    /// The key of the helper's function-node overrun entry.
    pub const FUNCTION_NODE_OVERRUN: Self = Self {
        section: HELPER_PROCESS_LOSS_COUNT_BOARD_FUNCTION_NODE_OVERRUN_SECTION,
        index_within_section: 0,
    };

    /// The key of the named timings the helper's node last reported.
    pub const NODE_TIMINGS: Self = Self {
        section: HELPER_PROCESS_LOSS_COUNT_BOARD_NODE_TIMINGS_SECTION,
        index_within_section: 0,
    };

    /// The key of the runs of the helper's node by second.
    pub const RUNS_OF_THE_NODE_BY_SECOND: Self = Self {
        section: HELPER_PROCESS_LOSS_COUNT_BOARD_RUNS_OF_THE_NODE_BY_SECOND_SECTION,
        index_within_section: 0,
    };

    /// The key of page `page` of the runs the helper's node finished.
    pub const fn finished_node_runs_page(page: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_FINISHED_NODE_RUNS_SECTION,
            index_within_section: page,
        }
    }

    /// The key of the name numbered `name_number` of the node's blocks and values.
    pub const fn name_of_a_block_or_value(name_number: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_NAMES_OF_BLOCKS_AND_VALUES_SECTION,
            index_within_section: name_number,
        }
    }

    /// The key of page `page` of the blocks and values the helper's node finished.
    pub const fn blocks_and_values_page(page: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_BLOCKS_AND_VALUES_SECTION,
            index_within_section: page,
        }
    }

    /// The key of place `place` among the blocks the helper's node has under way.
    pub const fn block_under_way(place: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_BLOCKS_UNDER_WAY_SECTION,
            index_within_section: place,
        }
    }

    /// The key of page `page` of the messages the helper's node sent and read.
    pub const fn messages_page(page: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_MESSAGES_SECTION,
            index_within_section: page,
        }
    }

    /// The key of the state entry of the stateful function node numbered
    /// `function_node_breadcrumb_number` on the helper's setup command.
    pub const fn function_node_state(function_node_breadcrumb_number: u32) -> Self {
        Self {
            section: HELPER_PROCESS_LOSS_COUNT_BOARD_FUNCTION_NODE_STATE_SECTION,
            index_within_section: function_node_breadcrumb_number,
        }
    }
}

/// One inbound link's loss counts as a helper process last wrote them, beside
/// the wiring generation the parent assigned that link.
///
/// The parent reads a slot as its link's only while the generation matches, so
/// a write for a link since unwired never lands on the link that reused the slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("InboundLinkLossCountBoardSlot")]
#[repr(C)]
pub struct InboundLinkLossCountBoardSlot {
    /// The generation of the wiring these counts belong to; zero before any
    /// write.
    pub wiring_generation: u64,
    /// Bags lost on the link before anything read them.
    pub dropped_bags: u64,
    /// Samples a windowed port's flushes discarded on the link.
    pub discarded_samples: u64,
    /// Bags that left the link's mailbox for its reader: read, passed over by
    /// a `newest` read, or evicted from a port that may pass bags over.
    pub bags_off_the_mailbox_for_its_reader: u64,
    /// Of those, the bags the reader counted lost after taking them, which
    /// `dropped_bags` already holds.
    pub bags_its_reader_counted_lost_after_taking_them: u64,
    /// What the reader has made of the link's messages.
    pub messages: MessagesOfOneLinkAtItsReader,
}

/// One output port's counts of bags refused at its channel ceiling, bags
/// written onto its channel and groups given up upstream of it, as a helper
/// process last wrote them, beside the wiring generation the parent assigned
/// the port's channel.
///
/// Read as the port's only while the generation matches, so a reopened
/// channel never shows the totals of the one before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("OutputPortBagCountBoardEntry")]
#[repr(C)]
pub struct OutputPortBagCountBoardEntry {
    /// The generation of the channel these counts belong to; zero before any
    /// write.
    pub wiring_generation: u64,
    /// Bags refused since the port's channel was opened.
    pub refused_bags: u64,
    /// Bags sent on the port's channel since it was opened.
    pub written_bags: u64,
    /// The number the port's next message is given.
    pub next_number: u64,
    /// Groups given up upstream of the port since its channel was opened.
    pub given_up_groups: u64,
}

/// A helper's callbacks in its project's steps, as it last wrote them: what the
/// step barrier reads before it closes a step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessStepProgressBoardEntryOfANodeThatMayFollowTheSteps")]
#[repr(C)]
pub struct HelperProcessStepProgressBoardEntry {
    /// One past the last step the helper's node finished; step `k` is finished
    /// once this exceeds `k`.
    pub steps_finished: u64,
    /// Callbacks of the node's started and not yet returned.
    pub callbacks_in_flight: u32,
    /// The depth among the project's nodes that run in each step the helper's node waits at:
    /// it runs once the step's open wave reaches it.
    pub waits_at_depth: u32,
    /// Nonzero while the helper's reactive node follows the steps of the continuous nodes
    /// feeding it, so each step waits for it to finish.
    pub follows_the_steps: u32,
}

/// The function-node call a helper process has under way, as it last wrote it:
/// what its parent reads after the helper dies, and what the parent's watchdog
/// times.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessFunctionNodeCallBreadcrumbBoardEntry")]
#[repr(C)]
pub struct HelperProcessFunctionNodeCallBreadcrumbBoardEntry {
    /// The machine's monotonic time the call started at, in nanoseconds; zero
    /// while no function-node call is under way.
    pub call_started_at_monotonic_ns: u64,
    /// The number the parent gave the called function node on the helper's
    /// setup command; read only while a call is under way.
    pub function_node_breadcrumb_number: u32,
    /// How many function-node calls the helper has under way, this oldest one
    /// among them; zero between calls.
    pub function_node_calls_under_way: u32,
}

/// How many calls running one function node may overrun the frame interval
/// its helper was given before the helper names it on its overrun entry.
pub const FUNCTION_NODE_CALLS_OVERRUNNING_THE_FRAME_INTERVAL_BEFORE_IT_IS_NAMED: u32 = 3;

/// The first function node whose calls overran the frame interval its helper
/// was given [`FUNCTION_NODE_CALLS_OVERRUNNING_THE_FRAME_INTERVAL_BEFORE_IT_IS_NAMED`]
/// times running, as the helper wrote it: what its parent reads to end the
/// helper and promote the node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessFunctionNodeOverrunBoardEntry")]
#[repr(C)]
pub struct HelperProcessFunctionNodeOverrunBoardEntry {
    /// The longest of the overrunning calls, in nanoseconds; zero until a node
    /// is named.
    pub longest_overrunning_call_ns: u64,
    /// The number the parent gave the node on the helper's setup command; read
    /// only once a node is named.
    pub function_node_breadcrumb_number: u32,
    /// Always zero; keeps the entry a multiple of 8 bytes.
    pub reserved: u32,
}

impl HelperProcessFunctionNodeOverrunBoardEntry {
    /// The breadcrumb number of the node named, or `None` before one is.
    pub fn function_node_that_overran(&self) -> Option<u32> {
        (self.longest_overrunning_call_ns != 0).then_some(self.function_node_breadcrumb_number)
    }
}

/// The most state values one function node's state entry holds: a state record
/// of at most this many numbers.
pub const STATE_VALUES_ONE_FUNCTION_NODE_STATE_BOARD_ENTRY_HOLDS: usize = 30;

/// The state one stateful function node's last call returned, as its helper
/// process last wrote it: what its parent reads to carry the state across a
/// restart, a promotion and a reload, and what `graph` shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, ZeroCopySend)]
#[type_name("HelperProcessFunctionNodeStateBoardEntry")]
#[repr(C)]
pub struct HelperProcessFunctionNodeStateBoardEntry {
    /// How many times the helper wrote this entry; zero before its first
    /// write, when the entry holds no state.
    pub state_writes: u64,
    /// How many of `state_values` hold the state, in the state record's field
    /// order.
    pub state_value_count: u32,
    /// Always zero; keeps `state_values` 8-byte aligned.
    pub reserved: u32,
    /// The state record's fields, each as an f64; past `state_value_count`
    /// always zero.
    pub state_values: [f64; STATE_VALUES_ONE_FUNCTION_NODE_STATE_BOARD_ENTRY_HOLDS],
}

impl HelperProcessFunctionNodeStateBoardEntry {
    /// The entry holding `state_values` as its `state_writes`-th write;
    /// `None` when there are more values than an entry holds.
    pub fn holding(state_values: &[f64], state_writes: u64) -> Option<Self> {
        let mut entry = Self {
            state_writes,
            state_value_count: u32::try_from(state_values.len()).ok()?,
            ..Self::default()
        };
        entry
            .state_values
            .get_mut(..state_values.len())?
            .copy_from_slice(state_values);
        Some(entry)
    }

    /// The state the entry holds, or `None` before the helper's first write.
    pub fn state_values_written(&self) -> Option<&[f64]> {
        if self.state_writes == 0 {
            return None;
        }
        self.state_values.get(..self.state_value_count as usize)
    }
}

/// The most named timings one node's timings entry holds.
pub const NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS: usize = 24;

/// The named timings a helper's node last reported, each averaged over the last
/// second, as its helper last wrote them: what its parent renders in `graph`'s
/// `metrics`.
#[derive(Clone, Copy, Debug, PartialEq, ZeroCopySend)]
#[type_name("HelperProcessNodeTimingsBoardEntry")]
#[repr(C)]
pub struct HelperProcessNodeTimingsBoardEntry {
    /// How many times the helper wrote this entry; zero before its first
    /// write, when the entry holds no timings.
    pub timings_writes: u64,
    /// The machine's monotonic time the averages were taken at, in
    /// nanoseconds: what the parent reads to stop showing them once the node
    /// stops reporting.
    pub taken_at_monotonic_ns: u64,
    /// How many of `names` and `average_ms` hold a timing, in the order the
    /// node first reported each.
    pub timing_count: u32,
    /// Always zero; keeps `names` 8-byte aligned.
    pub reserved: u32,
    /// Each timing's name in UTF-8, zero-padded; past `timing_count` always
    /// zero.
    pub names:
        [[u8; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS]; NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS],
    /// Each timing's average over the last second, in milliseconds; past
    /// `timing_count` always zero.
    pub average_ms: [f64; NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS],
}

/// `name` up to its first zero byte.
fn text_of_a_zero_padded_name(name: &[u8; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS]) -> String {
    let ends_at = name.iter().position(|&byte| byte == 0);
    String::from_utf8_lossy(&name[..ends_at.unwrap_or(name.len())]).into_owned()
}

impl Default for HelperProcessNodeTimingsBoardEntry {
    fn default() -> Self {
        Self {
            timings_writes: 0,
            taken_at_monotonic_ns: 0,
            timing_count: 0,
            reserved: 0,
            names: [[0; BYTES_ONE_NAME_A_NODE_GIVES_HOLDS];
                NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS],
            average_ms: [0.0; NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS],
        }
    }
}

impl HelperProcessNodeTimingsBoardEntry {
    /// Whether `name` fits an entry: 1 to [`BYTES_ONE_NAME_A_NODE_GIVES_HOLDS`]
    /// bytes of UTF-8 with no zero byte, which would end it early when read.
    pub fn holds_the_name(name: &str) -> bool {
        !name.is_empty() && name.len() <= BYTES_ONE_NAME_A_NODE_GIVES_HOLDS && !name.contains('\0')
    }

    /// The entry holding `timings`, taken at `taken_at_monotonic_ns`, as its
    /// `timings_writes`-th write; `None` when there are more timings than an
    /// entry holds, or a name it does not hold (see [`Self::holds_the_name`]).
    pub fn holding<'a>(
        timings: impl IntoIterator<Item = (&'a str, f64)>,
        taken_at_monotonic_ns: u64,
        timings_writes: u64,
    ) -> Option<Self> {
        let mut entry = Self {
            timings_writes,
            taken_at_monotonic_ns,
            ..Self::default()
        };
        for (index, (name, average_ms)) in timings.into_iter().enumerate() {
            if index >= NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS
                || !Self::holds_the_name(name)
            {
                return None;
            }
            entry.names[index][..name.len()].copy_from_slice(name.as_bytes());
            entry.average_ms[index] = average_ms;
            entry.timing_count = u32::try_from(index + 1).ok()?;
        }
        Some(entry)
    }

    /// Each timing the entry holds, by name, in the order the node first
    /// reported it; empty before the helper's first write.
    pub fn timings_written(&self) -> Vec<(String, f64)> {
        if self.timings_writes == 0 {
            return Vec::new();
        }
        let timing_count =
            (self.timing_count as usize).min(NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS);
        self.names[..timing_count]
            .iter()
            .zip(&self.average_ms[..timing_count])
            .map(|(name, &average_ms)| (text_of_a_zero_padded_name(name), average_ms))
            .collect()
    }
}

pub const BREADCRUMB_NUMBER_OF_THE_FUNCTION_NODE_A_HELPER_RUNS_AS_A_STANDALONE_NODE: u32 = 0;

impl HelperProcessFunctionNodeCallBreadcrumbBoardEntry {
    /// The breadcrumb number of the function node whose call is under way, or
    /// `None` between calls.
    pub fn function_node_whose_call_is_under_way(&self) -> Option<u32> {
        (self.call_started_at_monotonic_ns != 0).then_some(self.function_node_breadcrumb_number)
    }
}

/// The pages of finished runs one board holds: with [`FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS`],
/// more than a node running 5,000 times a second finishes between two of a recording's writes.
pub const FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS: usize = 32;

/// The finished runs one page holds.
pub const FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS: usize = 32;

/// [`HelperProcessFinishedNodeRun::what_its_tick_counts`] for a run on no tick.
pub const FINISHED_NODE_RUN_ON_NO_TICK: u32 = 0;

/// [`HelperProcessFinishedNodeRun::what_its_tick_counts`] for a tick of an interval of the node's
/// own.
pub const FINISHED_NODE_RUN_ON_AN_INTERVAL_OF_ITS_OWN: u32 = 1;

/// [`HelperProcessFinishedNodeRun::what_its_tick_counts`] for a tick of the project's beat.
pub const FINISHED_NODE_RUN_ON_THE_PROJECTS_BEAT: u32 = 2;

/// [`HelperProcessFinishedNodeRun::what_its_tick_counts`] for a step of the project.
pub const FINISHED_NODE_RUN_ON_THE_PROJECTS_STEPS: u32 = 3;

/// One run of a helper's node, as the helper wrote it once the run finished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessFinishedNodeRun")]
#[repr(C)]
pub struct HelperProcessFinishedNodeRun {
    /// When it began, on the machine's monotonic clock.
    pub began_at_monotonic_ns: u64,
    pub elapsed_ns: u64,
    /// The processor time its thread spent in it; zero unless measured.
    pub thread_processor_time_ns: u64,
    /// The index of the tick it was for; zero on no tick.
    pub tick_index: i64,
    /// Which of the ways the project's beat was driven as it began; zero on no tick.
    pub beat_epoch: u64,
    /// One of the `FINISHED_NODE_RUN_ON_*` values.
    pub what_its_tick_counts: u32,
    /// One when `thread_processor_time_ns` was measured, zero otherwise.
    pub its_thread_processor_time_was_measured: u32,
}

/// One page of the runs a helper's node finished while its project was recorded: the helper fills
/// its pages in turn, over and over, and writes the page being filled whole at each run.
///
/// Pinned under a type name of its own, so a helper and an engine that disagree about its bytes
/// are refused the entry rather than share it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("HelperProcessFinishedNodeRunsPageBoardEntry")]
#[repr(C)]
pub struct HelperProcessFinishedNodeRunsPageBoardEntry {
    /// How many runs the helper wrote before the first of this page.
    pub runs_written_before_this_page: u64,
    /// How many of `finished_node_runs` are written, the oldest first.
    pub runs_on_this_page: u32,
    /// Zero; keeps the entry free of padding.
    pub reserved: u32,
    pub finished_node_runs: [HelperProcessFinishedNodeRun; FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS],
}

#[cfg(test)]
mod tests;
