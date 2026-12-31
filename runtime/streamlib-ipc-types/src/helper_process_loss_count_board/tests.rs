// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_loss_count_board_key_is_two_u32s_under_its_pinned_name() {
    assert_eq!(std::mem::size_of::<HelperProcessLossCountBoardKey>(), 8);
    assert_eq!(std::mem::align_of::<HelperProcessLossCountBoardKey>(), 4);
    assert_eq!(
        std::mem::offset_of!(HelperProcessLossCountBoardKey, section),
        0
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessLossCountBoardKey, index_within_section),
        4
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::inbound_link_slot(3),
        HelperProcessLossCountBoardKey::output_port(3),
        "a slot and an output port at one index are two entries"
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::STEP_PROGRESS,
        HelperProcessLossCountBoardKey::inbound_link_slot(0),
        "the step-progress entry is in a section of its own"
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::FUNCTION_NODE_CALL_BREADCRUMB,
        HelperProcessLossCountBoardKey::STEP_PROGRESS,
        "the function-node call breadcrumb is in a section of its own"
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessLossCountBoardKey as ZeroCopySend>::type_name() },
        "HelperProcessLossCountBoardKey"
    );
}

#[test]
fn a_function_node_state_entry_is_two_counts_then_its_values_under_its_pinned_name() {
    assert_eq!(
        std::mem::size_of::<HelperProcessFunctionNodeStateBoardEntry>(),
        16 + 8 * STATE_VALUES_ONE_FUNCTION_NODE_STATE_BOARD_ENTRY_HOLDS
    );
    assert_eq!(
        std::mem::align_of::<HelperProcessFunctionNodeStateBoardEntry>(),
        8
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessFunctionNodeStateBoardEntry, state_writes),
        0
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessFunctionNodeStateBoardEntry, state_value_count),
        8
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessFunctionNodeStateBoardEntry, reserved),
        12
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessFunctionNodeStateBoardEntry, state_values),
        16
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::function_node_state(0),
        HelperProcessLossCountBoardKey::FUNCTION_NODE_CALL_BREADCRUMB,
        "a function node's state is in a section of its own"
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessFunctionNodeStateBoardEntry as ZeroCopySend>::type_name() },
        "HelperProcessFunctionNodeStateBoardEntry"
    );
}

#[test]
fn a_function_node_state_entry_holds_what_was_written_and_nothing_before_its_first_write() {
    assert_eq!(
        HelperProcessFunctionNodeStateBoardEntry::default().state_values_written(),
        None
    );
    let written = HelperProcessFunctionNodeStateBoardEntry::holding(&[0.25, -1.0], 3)
        .expect("two values fit");
    assert_eq!(written.state_values_written(), Some(&[0.25, -1.0][..]));
    assert!(
        HelperProcessFunctionNodeStateBoardEntry::holding(
            &[0.0; STATE_VALUES_ONE_FUNCTION_NODE_STATE_BOARD_ENTRY_HOLDS + 1],
            1
        )
        .is_none(),
        "a state past what an entry holds is refused"
    );
}

#[test]
fn an_inbound_link_slot_is_five_u64s_then_its_messages_at_their_documented_offsets_under_its_pinned_name()
 {
    assert_eq!(std::mem::size_of::<InboundLinkLossCountBoardSlot>(), 184);
    assert_eq!(std::mem::align_of::<InboundLinkLossCountBoardSlot>(), 8);
    assert_eq!(
        std::mem::offset_of!(InboundLinkLossCountBoardSlot, wiring_generation),
        0
    );
    assert_eq!(
        std::mem::offset_of!(InboundLinkLossCountBoardSlot, dropped_bags),
        8
    );
    assert_eq!(
        std::mem::offset_of!(InboundLinkLossCountBoardSlot, discarded_samples),
        16
    );
    assert_eq!(
        std::mem::offset_of!(
            InboundLinkLossCountBoardSlot,
            bags_off_the_mailbox_for_its_reader
        ),
        24
    );
    assert_eq!(
        std::mem::offset_of!(
            InboundLinkLossCountBoardSlot,
            bags_its_reader_counted_lost_after_taking_them
        ),
        32
    );
    assert_eq!(
        std::mem::offset_of!(InboundLinkLossCountBoardSlot, messages),
        40
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <InboundLinkLossCountBoardSlot as ZeroCopySend>::type_name() },
        "InboundLinkLossCountBoardSlot"
    );
}

#[test]
fn an_output_ports_bag_count_entry_is_five_u64s_at_their_documented_offsets_under_its_pinned_name()
{
    assert_eq!(std::mem::size_of::<OutputPortBagCountBoardEntry>(), 40);
    assert_eq!(std::mem::align_of::<OutputPortBagCountBoardEntry>(), 8);
    assert_eq!(
        std::mem::offset_of!(OutputPortBagCountBoardEntry, wiring_generation),
        0
    );
    assert_eq!(
        std::mem::offset_of!(OutputPortBagCountBoardEntry, refused_bags),
        8
    );
    assert_eq!(
        std::mem::offset_of!(OutputPortBagCountBoardEntry, written_bags),
        16
    );
    assert_eq!(
        std::mem::offset_of!(OutputPortBagCountBoardEntry, next_number),
        24
    );
    assert_eq!(
        std::mem::offset_of!(OutputPortBagCountBoardEntry, given_up_groups),
        32
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <OutputPortBagCountBoardEntry as ZeroCopySend>::type_name() },
        "OutputPortBagCountBoardEntry"
    );
}

#[test]
fn a_helpers_step_progress_entry_is_a_u64_and_three_u32s_under_its_pinned_name() {
    assert_eq!(
        std::mem::size_of::<HelperProcessStepProgressBoardEntry>(),
        24
    );
    assert_eq!(
        std::mem::align_of::<HelperProcessStepProgressBoardEntry>(),
        8
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessStepProgressBoardEntry, steps_finished),
        0
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessStepProgressBoardEntry, callbacks_in_flight),
        8
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessStepProgressBoardEntry, waits_at_depth),
        12
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessStepProgressBoardEntry, follows_the_steps),
        16
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessStepProgressBoardEntry as ZeroCopySend>::type_name() },
        "HelperProcessStepProgressBoardEntryOfANodeThatMayFollowTheSteps"
    );
}

#[test]
fn a_helpers_function_node_call_breadcrumb_is_a_u64_and_two_u32s_under_its_pinned_name() {
    assert_eq!(
        std::mem::size_of::<HelperProcessFunctionNodeCallBreadcrumbBoardEntry>(),
        16
    );
    assert_eq!(
        std::mem::align_of::<HelperProcessFunctionNodeCallBreadcrumbBoardEntry>(),
        8
    );
    assert_eq!(
        std::mem::offset_of!(
            HelperProcessFunctionNodeCallBreadcrumbBoardEntry,
            call_started_at_monotonic_ns
        ),
        0
    );
    assert_eq!(
        std::mem::offset_of!(
            HelperProcessFunctionNodeCallBreadcrumbBoardEntry,
            function_node_breadcrumb_number
        ),
        8
    );
    assert_eq!(
        std::mem::offset_of!(
            HelperProcessFunctionNodeCallBreadcrumbBoardEntry,
            function_node_calls_under_way
        ),
        12
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessFunctionNodeCallBreadcrumbBoardEntry as ZeroCopySend>::type_name() },
        "HelperProcessFunctionNodeCallBreadcrumbBoardEntry"
    );
}

#[test]
fn a_helpers_function_node_overrun_entry_is_a_u64_and_two_u32s_under_its_pinned_name() {
    assert_eq!(
        std::mem::size_of::<HelperProcessFunctionNodeOverrunBoardEntry>(),
        16
    );
    assert_eq!(
        std::mem::align_of::<HelperProcessFunctionNodeOverrunBoardEntry>(),
        8
    );
    assert_eq!(
        std::mem::offset_of!(
            HelperProcessFunctionNodeOverrunBoardEntry,
            longest_overrunning_call_ns
        ),
        0
    );
    assert_eq!(
        std::mem::offset_of!(
            HelperProcessFunctionNodeOverrunBoardEntry,
            function_node_breadcrumb_number
        ),
        8
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessFunctionNodeOverrunBoardEntry, reserved),
        12
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::FUNCTION_NODE_OVERRUN,
        HelperProcessLossCountBoardKey::function_node_state(0),
        "the overrun entry is in a section of its own"
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessFunctionNodeOverrunBoardEntry as ZeroCopySend>::type_name() },
        "HelperProcessFunctionNodeOverrunBoardEntry"
    );
    assert_eq!(
        HelperProcessFunctionNodeOverrunBoardEntry::default().function_node_that_overran(),
        None
    );
}

#[test]
fn a_breadcrumb_names_a_function_node_only_while_its_call_is_under_way() {
    let between_calls = HelperProcessFunctionNodeCallBreadcrumbBoardEntry {
        call_started_at_monotonic_ns: 0,
        function_node_breadcrumb_number: 3,
        function_node_calls_under_way: 0,
    };
    assert_eq!(between_calls.function_node_whose_call_is_under_way(), None);
    let during_a_call = HelperProcessFunctionNodeCallBreadcrumbBoardEntry {
        call_started_at_monotonic_ns: 42,
        ..between_calls
    };
    assert_eq!(
        during_a_call.function_node_whose_call_is_under_way(),
        Some(3)
    );
}

#[test]
fn a_node_timings_entry_is_its_counts_and_time_then_its_names_then_its_averages_under_its_pinned_name()
 {
    let names_bytes =
        BYTES_ONE_NAME_A_NODE_GIVES_HOLDS * NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS;
    assert_eq!(
        std::mem::size_of::<HelperProcessNodeTimingsBoardEntry>(),
        24 + names_bytes + 8 * NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS
    );
    assert_eq!(
        std::mem::align_of::<HelperProcessNodeTimingsBoardEntry>(),
        8
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessNodeTimingsBoardEntry, taken_at_monotonic_ns),
        8
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessNodeTimingsBoardEntry, timing_count),
        16
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessNodeTimingsBoardEntry, names),
        24
    );
    assert_eq!(
        std::mem::offset_of!(HelperProcessNodeTimingsBoardEntry, average_ms),
        24 + names_bytes
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::NODE_TIMINGS,
        HelperProcessLossCountBoardKey::FUNCTION_NODE_OVERRUN,
        "the node timings are in a section of their own"
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessNodeTimingsBoardEntry as ZeroCopySend>::type_name() },
        "HelperProcessNodeTimingsBoardEntry"
    );
}

#[test]
fn a_node_timings_entry_gives_back_the_timings_it_was_written_with_in_order() {
    let timings = [("frame", 6.5), ("shadow", 1.25), ("color", 3.0)];
    let entry = HelperProcessNodeTimingsBoardEntry::holding(timings.iter().copied(), 0, 1)
        .expect("three short names fit");
    assert_eq!(
        entry.timings_written(),
        vec![
            ("frame".to_string(), 6.5),
            ("shadow".to_string(), 1.25),
            ("color".to_string(), 3.0)
        ]
    );
    assert!(
        HelperProcessNodeTimingsBoardEntry::default()
            .timings_written()
            .is_empty(),
        "an entry never written holds no timings"
    );
}

#[test]
fn a_node_timings_entry_refuses_what_it_cannot_hold() {
    let long_name = "n".repeat(BYTES_ONE_NAME_A_NODE_GIVES_HOLDS + 1);
    assert!(
        HelperProcessNodeTimingsBoardEntry::holding([(long_name.as_str(), 1.0)].into_iter(), 0, 1)
            .is_none()
    );
    assert!(HelperProcessNodeTimingsBoardEntry::holding([("", 1.0)].into_iter(), 0, 1).is_none());
    assert!(
        HelperProcessNodeTimingsBoardEntry::holding([("frame\0x", 1.0)].into_iter(), 0, 1)
            .is_none(),
        "a zero byte would cut the name short when read"
    );
    let names: Vec<String> = (0..=NAMED_TIMINGS_ONE_NODE_TIMINGS_BOARD_ENTRY_HOLDS)
        .map(|index| format!("pass {index}"))
        .collect();
    assert!(
        HelperProcessNodeTimingsBoardEntry::holding(
            names.iter().map(|name| (name.as_str(), 1.0)),
            0,
            1
        )
        .is_none()
    );
}

#[test]
fn a_finished_node_run_is_five_eight_byte_fields_then_two_u32s_under_its_pinned_name() {
    assert_eq!(std::mem::size_of::<HelperProcessFinishedNodeRun>(), 48);
    assert_eq!(std::mem::align_of::<HelperProcessFinishedNodeRun>(), 8);
    assert_eq!(
        [
            std::mem::offset_of!(HelperProcessFinishedNodeRun, began_at_monotonic_ns),
            std::mem::offset_of!(HelperProcessFinishedNodeRun, elapsed_ns),
            std::mem::offset_of!(HelperProcessFinishedNodeRun, thread_processor_time_ns),
            std::mem::offset_of!(HelperProcessFinishedNodeRun, tick_index),
            std::mem::offset_of!(HelperProcessFinishedNodeRun, beat_epoch),
            std::mem::offset_of!(HelperProcessFinishedNodeRun, what_its_tick_counts),
            std::mem::offset_of!(
                HelperProcessFinishedNodeRun,
                its_thread_processor_time_was_measured
            ),
        ],
        [0, 8, 16, 24, 32, 40, 44]
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessFinishedNodeRun as ZeroCopySend>::type_name() },
        "HelperProcessFinishedNodeRun"
    );
}

#[test]
fn a_page_of_finished_node_runs_is_its_counts_then_its_runs_under_its_pinned_name() {
    assert_eq!(
        std::mem::size_of::<HelperProcessFinishedNodeRunsPageBoardEntry>(),
        16 + 48 * FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS
    );
    assert_eq!(
        std::mem::align_of::<HelperProcessFinishedNodeRunsPageBoardEntry>(),
        8
    );
    assert_eq!(
        [
            std::mem::offset_of!(
                HelperProcessFinishedNodeRunsPageBoardEntry,
                runs_written_before_this_page
            ),
            std::mem::offset_of!(
                HelperProcessFinishedNodeRunsPageBoardEntry,
                runs_on_this_page
            ),
            std::mem::offset_of!(HelperProcessFinishedNodeRunsPageBoardEntry, reserved),
            std::mem::offset_of!(
                HelperProcessFinishedNodeRunsPageBoardEntry,
                finished_node_runs
            ),
        ],
        [0, 8, 12, 16]
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::finished_node_runs_page(0),
        HelperProcessLossCountBoardKey::NODE_TIMINGS,
        "the finished runs are in a section of their own"
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <HelperProcessFinishedNodeRunsPageBoardEntry as ZeroCopySend>::type_name() },
        "HelperProcessFinishedNodeRunsPageBoardEntry"
    );
}

#[test]
fn the_messages_of_a_link_are_ten_u64s_and_the_content_read_under_their_pinned_name() {
    use std::mem::offset_of;
    assert_eq!(std::mem::size_of::<MessagesOfOneLinkAtItsReader>(), 144);
    assert_eq!(std::mem::align_of::<MessagesOfOneLinkAtItsReader>(), 8);
    assert_eq!(
        [
            offset_of!(MessagesOfOneLinkAtItsReader, subscriber),
            offset_of!(MessagesOfOneLinkAtItsReader, publisher),
            offset_of!(MessagesOfOneLinkAtItsReader, last_number_received),
            offset_of!(MessagesOfOneLinkAtItsReader, first_numbers_received),
            offset_of!(MessagesOfOneLinkAtItsReader, arrived),
            offset_of!(MessagesOfOneLinkAtItsReader, read),
            offset_of!(MessagesOfOneLinkAtItsReader, passed_over),
            offset_of!(MessagesOfOneLinkAtItsReader, first_received_at_monotonic_ns),
            offset_of!(
                MessagesOfOneLinkAtItsReader,
                first_drop_noticed_at_monotonic_ns
            ),
            offset_of!(MessagesOfOneLinkAtItsReader, a_message_passed_over_is_lost),
            offset_of!(MessagesOfOneLinkAtItsReader, content_read),
        ],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80]
    );
    assert_eq!(
        // SAFETY: reads the pinned name; the layout it vouches for is asserted above.
        unsafe { <MessagesOfOneLinkAtItsReader as ZeroCopySend>::type_name() },
        "MessagesOfOneLinkAtItsReader"
    );
}

#[test]
fn the_content_read_on_a_link_is_two_seconds_of_two_moments_under_their_pinned_names() {
    use std::mem::{align_of, offset_of, size_of};
    assert_eq!(size_of::<ContentReadAtOneMoment>(), 16);
    assert_eq!(align_of::<ContentReadAtOneMoment>(), 8);
    assert_eq!(offset_of!(ContentReadAtOneMoment, read_at_monotonic_ns), 0);
    assert_eq!(offset_of!(ContentReadAtOneMoment, content_time_ns), 8);
    assert_eq!(size_of::<ContentReadInOneSecond>(), 32);
    assert_eq!(offset_of!(ContentReadInOneSecond, last), 0);
    assert_eq!(offset_of!(ContentReadInOneSecond, oldest), 16);
    assert_eq!(size_of::<ContentReadOnOneLink>(), 64);
    assert_eq!(offset_of!(ContentReadOnOneLink, latest_second), 0);
    assert_eq!(offset_of!(ContentReadOnOneLink, second_before), 32);
    assert_eq!(
        // SAFETY: reads the pinned names; the layouts they vouch for are asserted above.
        unsafe {
            (
                <ContentReadAtOneMoment as ZeroCopySend>::type_name(),
                <ContentReadInOneSecond as ZeroCopySend>::type_name(),
                <ContentReadOnOneLink as ZeroCopySend>::type_name(),
            )
        },
        (
            "ContentReadAtOneMoment",
            "ContentReadInOneSecond",
            "ContentReadOnOneLink"
        )
    );
}

/// Mental-revert: keep the oldest of every second in one place, and one slow frame at the start of
/// a run is shown as every later second's.
#[test]
fn the_content_read_is_kept_for_each_of_the_last_two_seconds_read_in() {
    const MS: u64 = 1_000_000;
    let read = |read_at_ms: u64, age_ms: u64| ContentReadAtOneMoment {
        read_at_monotonic_ns: read_at_ms * MS,
        content_time_ns: ((read_at_ms - age_ms) * MS) as i64,
    };
    let mut content_read = ContentReadOnOneLink::default();
    assert_eq!(content_read.in_the_second_that_ended_at(1_000 * MS), None);
    for (read_at_ms, age_ms) in [
        (5_100, 10),
        (5_200, 90),
        (5_900, 20),
        (6_100, 30),
        (6_200, 5),
    ] {
        content_read.note(read(read_at_ms, age_ms));
    }
    let by = |second_end: u64| {
        content_read
            .in_the_second_that_ended_at(second_end * 1_000 * MS)
            .map(|read| (read.last, read.oldest))
    };
    assert_eq!(by(6), Some((read(5_900, 20), read(5_200, 90))));
    assert_eq!(by(7), Some((read(6_200, 5), read(6_100, 30))));
    assert_eq!(by(8), None, "nothing was read in it");
    assert_eq!(by(5), None);
}

#[test]
fn the_readers_of_an_output_port_are_three_u64s_then_three_for_each_under_their_pinned_names() {
    use std::mem::offset_of;
    assert_eq!(std::mem::size_of::<ReaderOfAnOutputPort>(), 24);
    assert_eq!(offset_of!(ReaderOfAnOutputPort, subscriber), 0);
    assert_eq!(offset_of!(ReaderOfAnOutputPort, first_number_sent_to_it), 8);
    assert_eq!(offset_of!(ReaderOfAnOutputPort, is_connected), 16);
    assert_eq!(
        std::mem::size_of::<ReadersOfAnOutputPortBoardEntry>(),
        24 + 24 * READERS_ONE_OUTPUT_PORT_HAS_AT_MOST
    );
    assert_eq!(
        [
            offset_of!(ReadersOfAnOutputPortBoardEntry, wiring_generation),
            offset_of!(ReadersOfAnOutputPortBoardEntry, publisher),
            offset_of!(ReadersOfAnOutputPortBoardEntry, reader_count),
            offset_of!(ReadersOfAnOutputPortBoardEntry, readers),
        ],
        [0, 8, 16, 24]
    );
    assert_ne!(
        HelperProcessLossCountBoardKey::readers_of_an_output_port(0),
        HelperProcessLossCountBoardKey::output_port(0),
        "a port's readers are in a section of their own"
    );
    assert_eq!(
        // SAFETY: reads the pinned names; the layouts they vouch for are asserted above.
        unsafe {
            [
                <ReaderOfAnOutputPort as ZeroCopySend>::type_name(),
                <ReadersOfAnOutputPortBoardEntry as ZeroCopySend>::type_name(),
            ]
        },
        ["ReaderOfAnOutputPort", "ReadersOfAnOutputPortBoardEntry"]
    );
}

#[test]
fn the_runs_of_a_node_by_second_have_their_pinned_layout_and_names() {
    use std::mem::{align_of, size_of};
    assert_eq!(size_of::<CountOfEachLengthOfTime>(), 352);
    assert_eq!(align_of::<CountOfEachLengthOfTime>(), 2);
    assert_eq!(size_of::<RunsOfANodeInOneSecond>(), 400);
    assert_eq!(align_of::<RunsOfANodeInOneSecond>(), 8);
    assert_eq!(size_of::<RunsOfANodeBySecondBoardEntry>(), 800);
    assert_eq!(
        // SAFETY: reads the pinned names; the layouts they vouch for are asserted above.
        unsafe {
            (
                <CountOfEachLengthOfTime as ZeroCopySend>::type_name(),
                <RunsOfANodeInOneSecond as ZeroCopySend>::type_name(),
                <RunsOfANodeBySecondBoardEntry as ZeroCopySend>::type_name(),
            )
        },
        (
            "CountOfEachLengthOfTime",
            "RunsOfANodeInOneSecond",
            "RunsOfANodeBySecondBoardEntry"
        )
    );
}

fn a_run_finished_at(finished_at_ms: u64, elapsed_us: u64) -> RunOfANodeToCount {
    RunOfANodeToCount {
        finished_at_monotonic_ns: finished_at_ms * 1_000_000,
        elapsed_ns: elapsed_us * 1_000,
        processor_time_ns: Some(elapsed_us * 500),
        ticks_skipped: 0,
    }
}

/// Mental-revert: tell of a second by its average, and one slow run in sixty is half a millisecond.
#[test]
fn one_slow_run_among_sixty_is_the_longest_of_its_second_and_leaves_the_median() {
    let mut by_second = RunsOfANodeBySecondBoardEntry::default();
    for run in 0..60 {
        let elapsed_us = if run == 30 { 24_000 } else { 100 };
        by_second.count(&a_run_finished_at(5_000 + run * 16, elapsed_us));
    }
    let runs = by_second
        .in_the_second_that_ended_at(6_000_000_000)
        .expect("sixty finished in it");
    assert_eq!(runs.runs, 60);
    assert_eq!(runs.longest_ns, 24_000_000);
    let median_us = runs.nanoseconds_as_many_were_within(50) / 1_000;
    assert!((94..=106).contains(&median_us), "{median_us} us");
    let the_99th_us = runs.nanoseconds_as_many_were_within(99) / 1_000;
    assert!((22_500..=24_000).contains(&the_99th_us), "{the_99th_us} us");
    assert_eq!(
        runs.processor_time_ns(),
        Some(59 * 50_000 + 12_000_000),
        "each run's added up"
    );
}

#[test]
fn a_nodes_runs_are_told_of_each_of_the_last_two_seconds_it_ran_in() {
    let mut by_second = RunsOfANodeBySecondBoardEntry::default();
    let runs_by = |by_second: &RunsOfANodeBySecondBoardEntry, second: u64| {
        by_second
            .in_the_second_that_ended_at(second * 1_000_000_000)
            .map(|runs| (runs.runs, runs.ticks_skipped, runs.processor_time_ns()))
    };
    assert_eq!(runs_by(&by_second, 0), None);
    assert_eq!(runs_by(&by_second, 1), None, "nothing ran in the first");
    by_second.count(&a_run_finished_at(500, 10));
    by_second.count(&RunOfANodeToCount {
        processor_time_ns: None,
        ticks_skipped: 3,
        ..a_run_finished_at(1_500, 10)
    });
    assert_eq!(runs_by(&by_second, 1), Some((1, 0, Some(5_000))));
    assert_eq!(runs_by(&by_second, 2), Some((1, 3, None)));
    by_second.count(&a_run_finished_at(4_500, 10));
    assert_eq!(runs_by(&by_second, 1), None);
    assert_eq!(runs_by(&by_second, 2), Some((1, 3, None)));
    assert_eq!(runs_by(&by_second, 4), None, "none finished in it");
}

#[test]
fn a_time_past_the_longest_told_apart_and_one_below_the_shortest_are_counted() {
    for (ns, told) in [(0, 1_088), (u64::MAX, 4_160_749_568)] {
        let mut counted = CountOfEachLengthOfTime::default();
        counted.count(ns);
        assert_eq!(
            CountOfEachLengthOfTime::nanoseconds_as_many_were_within([&counted], 50),
            told
        );
    }
    assert_eq!(
        CountOfEachLengthOfTime::nanoseconds_as_many_were_within([], 50),
        0
    );
}
