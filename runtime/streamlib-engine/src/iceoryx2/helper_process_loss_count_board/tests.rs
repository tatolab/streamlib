// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use streamlib_ipc_types::{
    BYTES_ONE_NAME_A_NODE_GIVES_HOLDS, FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS,
    FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS, MessagesOfOneLinkAtItsReader,
    NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS, ReaderOfAnOutputPort,
};

use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::iceoryx2::messages_of_a_link::NumberingOfAnOutputPort;

use super::*;

fn slot_and_generation(
    slot: usize,
    wiring_generation: u64,
) -> InboundLinkLossCountBoardSlotAndWiringGeneration {
    InboundLinkLossCountBoardSlotAndWiringGeneration {
        slot,
        wiring_generation,
    }
}

#[test]
fn a_count_written_on_a_claimed_slot_is_what_the_parent_reads() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["video"], &[]);

    let mirror = writer
        .claim_inbound_link_slot(slot_and_generation(3, 7))
        .unwrap();
    assert_eq!(
        board.inbound_link_slot(3),
        Some(InboundLinkLossCountBoardSlot {
            wiring_generation: 7,
            ..InboundLinkLossCountBoardSlot::default()
        }),
        "a claim writes the wiring's generation and zero counts before any loss"
    );

    mirror.mirror_dropped_bags(5);
    mirror.mirror_discarded_samples(480);
    mirror.mirror_dropped_bags(4);
    assert_eq!(
        board.inbound_link_slot(3),
        Some(InboundLinkLossCountBoardSlot {
            wiring_generation: 7,
            dropped_bags: 5,
            discarded_samples: 480,
            ..InboundLinkLossCountBoardSlot::default()
        }),
        "a total that arrives late never lowers the count"
    );

    let video_mirror = writer.claim_output_port_entry("video", 8).unwrap();
    video_mirror.mirror_refused_bags(2);
    video_mirror.mirror_written_bags(60);
    video_mirror.mirror_written_bags(59);
    video_mirror.mirror_given_up_groups(4);
    assert_eq!(
        board.output_port_entry("video"),
        Some(OutputPortBagCountBoardEntry {
            wiring_generation: 8,
            refused_bags: 2,
            written_bags: 60,
            next_number: 0,
            given_up_groups: 4,
        }),
        "a written total that arrives late never lowers the count either"
    );
    assert_eq!(board.output_port_entry("audio"), None);
    assert!(writer.claim_output_port_entry("audio", 9).is_none());
}

#[test]
fn a_write_from_a_wiring_the_slot_has_moved_past_lands_nothing() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let first_wiring = writer
        .claim_inbound_link_slot(slot_and_generation(0, 1))
        .unwrap();
    first_wiring.mirror_dropped_bags(9);

    let second_wiring = writer
        .claim_inbound_link_slot(slot_and_generation(0, 2))
        .unwrap();
    first_wiring.mirror_dropped_bags(12);
    second_wiring.mirror_dropped_bags(1);

    assert_eq!(
        board.inbound_link_slot(0),
        Some(InboundLinkLossCountBoardSlot {
            wiring_generation: 2,
            dropped_bags: 1,
            ..InboundLinkLossCountBoardSlot::default()
        }),
        "the slot carries only the wiring that claimed it last"
    );
}

#[test]
fn an_output_port_claimed_again_starts_from_zero_and_its_earlier_mirror_lands_nothing() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["video"], &[]);
    let video_entry = || {
        board
            .output_port_entry("video")
            .map(|written| (written.wiring_generation, written.refused_bags))
    };
    let first_channel = writer.claim_output_port_entry("video", 1).unwrap();
    first_channel.mirror_refused_bags(3);

    let second_channel = writer.claim_output_port_entry("video", 2).unwrap();
    assert_eq!(video_entry(), Some((2, 0)));
    first_channel.mirror_refused_bags(4);
    assert_eq!(video_entry(), Some((2, 0)));
    second_channel.mirror_refused_bags(1);
    assert_eq!(video_entry(), Some((2, 1)));
}

#[test]
fn the_last_counts_stay_readable_after_the_helpers_writer_is_gone() {
    let (board, writer, helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["video"], &[]);
    writer
        .claim_inbound_link_slot(slot_and_generation(1, 4))
        .unwrap()
        .mirror_dropped_bags(6);
    writer
        .claim_output_port_entry("video", 5)
        .unwrap()
        .mirror_refused_bags(2);

    drop(writer);
    drop(helper_node);

    assert_eq!(
        board.inbound_link_slot(1).map(|slot| slot.dropped_bags),
        Some(6)
    );
    assert_eq!(
        board
            .output_port_entry("video")
            .map(|written| written.refused_bags),
        Some(2)
    );
}

#[test]
fn slots_are_reused_lowest_first_and_every_wiring_gets_a_new_generation() {
    let counts = HelperPlacedNodeLossCounts::default();
    assert_eq!(
        counts.assign_inbound_link_slot("L-a", false).unwrap(),
        slot_and_generation(0, 1)
    );
    assert_eq!(
        counts.assign_inbound_link_slot("L-b", false).unwrap(),
        slot_and_generation(1, 2)
    );

    counts.forget_link("L-a");
    assert_eq!(
        counts.assign_inbound_link_slot("L-c", false).unwrap(),
        slot_and_generation(0, 3)
    );
    assert_eq!(
        counts.assign_inbound_link_slot("L-b", true).unwrap(),
        slot_and_generation(1, 4),
        "a link wired again gives up its slot and takes a new generation"
    );

    let snapshot = counts.loss_count_snapshot();
    assert_eq!(
        snapshot.dropped_bags_by_inbound_link,
        BTreeMap::from([("L-b".to_string(), 0), ("L-c".to_string(), 0)]),
        "an assigned link renders zero before any board exists"
    );
    assert_eq!(
        snapshot.discarded_samples_by_inbound_link,
        BTreeMap::from([("L-b".to_string(), 0)]),
        "only a link into a windowed port carries a sample count"
    );
}

/// Fail-without-fix: render an output port's entry whatever generation is
/// written on it, and a port whose channel was reopened shows the three
/// bags its earlier channel refused.
#[test]
fn the_parent_reads_each_entry_only_for_the_wiring_it_assigned() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["video"], &[]);
    let counts = HelperPlacedNodeLossCounts::default();
    counts.hold_the_board_of_this_spawn(board);
    let refused_bags_of_video = || counts.loss_count_snapshot().refused_bags_by_output_port;
    let written_bags_of_video = || counts.loss_count_snapshot().written_bags_by_output_port;

    let first_channel = counts.note_outbound_link("video", "L-first-out");
    let first_channels_mirror = writer
        .claim_output_port_entry("video", first_channel)
        .unwrap();
    first_channels_mirror.mirror_refused_bags(3);
    first_channels_mirror.mirror_written_bags(90);
    first_channels_mirror.mirror_given_up_groups(5);
    let given_up_groups = || counts.loss_count_snapshot().given_up_groups_by_output_port;
    assert_eq!(
        given_up_groups(),
        BTreeMap::from([("video".to_string(), 5)])
    );
    assert_eq!(
        refused_bags_of_video(),
        BTreeMap::from([("video".to_string(), 3)])
    );
    assert_eq!(
        written_bags_of_video(),
        BTreeMap::from([("video".to_string(), 90)])
    );

    counts.forget_link("L-first-out");
    let second_channel = counts.note_outbound_link("video", "L-second-out");
    assert_eq!(
        refused_bags_of_video(),
        BTreeMap::from([("video".to_string(), 0)]),
        "the earlier channel's total is not the reopened channel's"
    );
    assert_eq!(
        written_bags_of_video(),
        BTreeMap::from([("video".to_string(), 0)]),
        "the earlier channel's written total is not the reopened channel's"
    );
    assert_eq!(
        given_up_groups(),
        BTreeMap::new(),
        "nor are the groups given up on it"
    );
    writer
        .claim_output_port_entry("video", second_channel)
        .unwrap()
        .mirror_refused_bags(1);
    assert_eq!(
        refused_bags_of_video(),
        BTreeMap::from([("video".to_string(), 1)])
    );

    let inbound = counts.assign_inbound_link_slot("L-in", false).unwrap();
    writer
        .claim_inbound_link_slot(inbound)
        .unwrap()
        .mirror_dropped_bags(4);
    assert_eq!(counts.total_dropped_bag_count(), 4);
    counts.assign_inbound_link_slot("L-in", false).unwrap();
    assert_eq!(
        counts.total_dropped_bag_count(),
        0,
        "the total reads each link for its own wiring"
    );
}

/// Fail-without-fix: leave either write off the board, and what a source in a helper process sent
/// a reader that never read counts as nothing.
#[test]
fn the_parent_reads_how_a_helpers_output_port_numbers_its_messages_for_the_channel_it_has() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["video"], &[]);
    let counts = HelperPlacedNodeLossCounts::default();
    counts.hold_the_board_of_this_spawn(board);
    let numbering_of_video =
        || counts.loss_count_snapshot().numbering_by_output_port["video"].clone();

    let first_channel = counts.note_outbound_link("video", "L-first-out");
    let mirror = writer
        .claim_output_port_entry("video", first_channel)
        .unwrap();
    mirror.mirror_readers(
        40,
        &[
            ReaderOfAnOutputPort {
                subscriber: 7,
                first_number_sent_to_it: 100,
                is_connected: 1,
            },
            ReaderOfAnOutputPort {
                subscriber: 8,
                first_number_sent_to_it: 90,
                is_connected: 0,
            },
        ],
    );
    mirror.mirror_next_number(130);
    assert_eq!(
        numbering_of_video(),
        NumberingOfAnOutputPort {
            publisher: 40,
            next_number: 130,
            first_number_sent_to_each_reader: BTreeMap::from([(7, 100), (8, 90)]),
            connected_readers: BTreeSet::from([7]),
            first_numbers_sent_by_earlier_publishers: BTreeMap::new(),
        }
    );

    counts.forget_link("L-first-out");
    counts.note_outbound_link("video", "L-second-out");
    assert_eq!(
        numbering_of_video(),
        NumberingOfAnOutputPort::default(),
        "the earlier channel's numbering is not the reopened channel's"
    );
}

#[test]
fn a_links_unread_messages_go_with_the_helper_that_ended_and_what_it_read_stays() {
    let counts = HelperPlacedNodeLossCounts::default();
    let inbound = counts.assign_inbound_link_slot("L-in", false).unwrap();
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    counts.hold_the_board_of_this_spawn(board);
    let counted = MessagesOfOneLinkAtItsReader {
        subscriber: 7,
        publisher: 40,
        arrived: 5,
        read: 3,
        ..MessagesOfOneLinkAtItsReader::default()
    };
    writer
        .claim_inbound_link_slot(inbound)
        .unwrap()
        .mirror_what_became_of_its_messages(counted);
    let messages = || counts.loss_count_snapshot().messages_by_inbound_link["L-in"].clone();
    assert_eq!(messages().at_its_reader_now, counted);

    counts.note_the_helper_of_the_latest_spawn_ended();
    let after_it_ended = messages();
    assert_eq!(after_it_ended.read, 3);
    assert_eq!(
        after_it_ended.at_its_reader_now,
        MessagesOfOneLinkAtItsReader::default()
    );
    assert_eq!(after_it_ended.at_its_earlier_readers, [counted]);
}

#[test]
fn a_restarted_helpers_board_keeps_each_wirings_counts_cumulative() {
    let counts = HelperPlacedNodeLossCounts::default();
    let inbound = counts.assign_inbound_link_slot("L-in", false).unwrap();
    let video_channel = counts.note_outbound_link("video", "L-out");
    let (dead_helpers_board, dead_helpers_writer, dead_helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["video"], &[]);
    counts.hold_the_board_of_this_spawn(dead_helpers_board);
    dead_helpers_writer
        .claim_inbound_link_slot(inbound)
        .unwrap()
        .mirror_dropped_bags(6);
    let dead_helpers_mirror = dead_helpers_writer
        .claim_output_port_entry("video", video_channel)
        .unwrap();
    dead_helpers_mirror.mirror_written_bags(100);
    dead_helpers_mirror.mirror_given_up_groups(4);
    drop(dead_helpers_mirror);
    drop(dead_helpers_writer);
    drop(dead_helper_node);

    let (new_helpers_board, new_helpers_writer, _new_helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["video"], &[]);
    counts.hold_the_board_of_this_spawn(new_helpers_board);
    assert_eq!(counts.total_dropped_bag_count(), 6);
    new_helpers_writer
        .claim_inbound_link_slot(inbound)
        .unwrap()
        .mirror_dropped_bags(2);
    let new_helpers_mirror = new_helpers_writer
        .claim_output_port_entry("video", video_channel)
        .unwrap();
    new_helpers_mirror.mirror_written_bags(5);
    new_helpers_mirror.mirror_given_up_groups(2);

    let snapshot = counts.loss_count_snapshot();
    assert_eq!(
        snapshot.dropped_bags_by_inbound_link,
        BTreeMap::from([("L-in".to_string(), 8)])
    );
    assert_eq!(
        snapshot.written_bags_by_output_port,
        BTreeMap::from([("video".to_string(), 105)])
    );
    assert_eq!(
        snapshot.given_up_groups_by_output_port,
        BTreeMap::from([("video".to_string(), 6)])
    );

    counts.assign_inbound_link_slot("L-in", false).unwrap();
    assert_eq!(
        counts.total_dropped_bag_count(),
        0,
        "a reconnected link starts from zero, restarts or not"
    );
}

#[test]
fn a_links_taken_bags_are_read_off_its_slot_less_the_ones_counted_lost_after_taking() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let counts = HelperPlacedNodeLossCounts::default();
    counts.hold_the_board_of_this_spawn(board);
    let inbound = counts.assign_inbound_link_slot("L-in", false).unwrap();
    let mirror = writer.claim_inbound_link_slot(inbound).unwrap();

    mirror.mirror_bags_off_the_mailbox_for_its_reader(7);
    mirror.mirror_bags_its_reader_counted_lost_after_taking_them(2);
    mirror.mirror_bags_off_the_mailbox_for_its_reader(6);
    assert_eq!(
        counts.loss_count_snapshot().taken_bags_by_inbound_link,
        BTreeMap::from([("L-in".to_string(), 5)])
    );
}

#[test]
fn the_helpers_step_progress_is_what_its_parent_reads_off_the_current_board() {
    let counts = HelperPlacedNodeLossCounts::default();
    assert_eq!(counts.step_progress_its_helper_wrote(), None);
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    counts.hold_the_board_of_this_spawn(board);

    writer.note_a_callback_started();
    assert_eq!(
        counts.step_progress_its_helper_wrote(),
        Some(HelperProcessStepProgressBoardEntry {
            steps_finished: 0,
            callbacks_in_flight: 1,
            waits_at_depth: 0,
            follows_the_steps: 0,
        })
    );
    writer.note_a_callback_returned(Some(4));
    writer.note_a_callback_started();
    writer.note_a_callback_returned(None);
    assert_eq!(
        counts.step_progress_its_helper_wrote(),
        Some(HelperProcessStepProgressBoardEntry {
            steps_finished: 5,
            callbacks_in_flight: 0,
            waits_at_depth: 0,
            follows_the_steps: 0,
        }),
        "a callback that names no step leaves the steps finished where they were"
    );

    let (restarted_helpers_board, _restarted_writer, _restarted_helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    counts.hold_the_board_of_this_spawn(restarted_helpers_board);
    assert_eq!(
        counts
            .step_progress_its_helper_wrote()
            .map(|entry| entry.steps_finished),
        Some(0),
        "a restarted helper has finished no step until it finishes the one open"
    );
}

#[test]
fn a_function_node_call_breadcrumb_is_set_for_the_call_and_outlives_the_helper_that_set_it() {
    let counts = HelperPlacedNodeLossCounts::default();
    assert_eq!(
        counts.function_node_call_breadcrumb_its_helper_wrote(),
        None
    );
    let (board, writer, helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    counts.hold_the_board_of_this_spawn(board);
    let breadcrumb_under_way = || {
        counts
            .function_node_call_breadcrumb_its_helper_wrote()
            .and_then(|entry| entry.function_node_whose_call_is_under_way())
    };
    assert_eq!(breadcrumb_under_way(), None);

    let call = writer.note_a_function_node_call_started(2, 1_000);
    assert_eq!(breadcrumb_under_way(), Some(2));
    writer.note_the_function_node_call_returned(call);
    assert_eq!(
        breadcrumb_under_way(),
        None,
        "a call that returned leaves no breadcrumb a later crash could read"
    );

    writer.note_a_function_node_call_started(5, 2_000);
    drop(writer);
    drop(helper_node);
    assert_eq!(
        breadcrumb_under_way(),
        Some(5),
        "the parent reads the call a helper died in off the board it holds"
    );
}

/// A node is named once three of its calls running overran the frame
/// interval: a call inside it starts the count again, another node's
/// overruns count apart, and a board told no interval names nobody.
#[test]
fn a_function_node_is_named_once_three_of_its_calls_running_overrun_the_frame_interval() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let call_lasting = |function_node_breadcrumb_number: u32, call_ms: u64| {
        let started_at = 1_000_000_000;
        let call =
            writer.note_a_function_node_call_started(function_node_breadcrumb_number, started_at);
        writer.note_the_function_node_call_returned_at(call, started_at + call_ms * 1_000_000);
    };

    for _ in 0..4 {
        call_lasting(1, 50);
    }
    assert_eq!(
        board
            .function_node_overrun_entry()
            .function_node_that_overran(),
        None,
        "a helper told no frame interval times nothing"
    );

    writer.time_each_function_node_call_against_the_frame_interval(
        std::time::Duration::from_millis(10),
    );
    call_lasting(1, 15);
    call_lasting(1, 25);
    call_lasting(1, 5);
    call_lasting(1, 15);
    call_lasting(2, 40);
    call_lasting(1, 15);
    assert_eq!(
        board
            .function_node_overrun_entry()
            .function_node_that_overran(),
        None,
        "a call inside the interval starts the count again, and another node's overrun \
         counts apart"
    );

    call_lasting(1, 30);
    let overrun = board.function_node_overrun_entry();
    assert_eq!(overrun.function_node_that_overran(), Some(1));
    assert_eq!(overrun.longest_overrunning_call_ns, 30_000_000);

    call_lasting(2, 40);
    call_lasting(2, 40);
    assert_eq!(
        board
            .function_node_overrun_entry()
            .function_node_that_overran(),
        Some(1),
        "the first node named stays named"
    );
}

/// Two calls under way at once each keep their own breadcrumb: the board
/// names the older until it returns, and the younger returning first
/// neither clears nor replaces it.
#[test]
fn concurrent_function_node_calls_each_keep_their_breadcrumb_and_the_board_names_the_oldest() {
    let counts = HelperPlacedNodeLossCounts::default();
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    counts.hold_the_board_of_this_spawn(board);
    let breadcrumb_under_way = || {
        counts
            .function_node_call_breadcrumb_its_helper_wrote()
            .and_then(|entry| entry.function_node_whose_call_is_under_way())
    };

    let calls_under_way = || {
        counts
            .function_node_call_breadcrumb_its_helper_wrote()
            .map(|entry| entry.function_node_calls_under_way)
    };

    let older_call = writer.note_a_function_node_call_started(1, 1_000);
    let younger_call = writer.note_a_function_node_call_started(2, 2_000);
    assert_eq!(breadcrumb_under_way(), Some(1));
    assert_eq!(
        calls_under_way(),
        Some(2),
        "the board says the oldest call is not the only one, so a death blames neither"
    );
    writer.note_the_function_node_call_returned(younger_call);
    assert_eq!(
        breadcrumb_under_way(),
        Some(1),
        "a younger call returning leaves the older one under way on the board"
    );

    let youngest_call = writer.note_a_function_node_call_started(3, 3_000);
    writer.note_the_function_node_call_returned(older_call);
    assert_eq!(breadcrumb_under_way(), Some(3));
    assert_eq!(calls_under_way(), Some(1));
    writer.note_the_function_node_call_returned(youngest_call);
    assert_eq!(breadcrumb_under_way(), None);
    assert_eq!(calls_under_way(), Some(0));
}

#[test]
fn a_destination_past_the_slot_count_is_refused_by_name() {
    let counts = HelperPlacedNodeLossCounts::default();
    for link in 0..INBOUND_LINK_SLOTS_PER_LOSS_COUNT_BOARD {
        counts
            .assign_inbound_link_slot(&format!("L-{link}"), false)
            .unwrap();
    }
    let refusal = counts
        .assign_inbound_link_slot("L-one-too-many", false)
        .unwrap_err();
    assert!(
        refusal.to_string().contains("L-one-too-many"),
        "the refusal names the link: {refusal}"
    );
}

#[test]
fn an_output_port_keeps_its_generation_while_it_has_a_link_and_takes_a_new_one_after_its_last_goes()
{
    let counts = HelperPlacedNodeLossCounts::default();
    let first_channel = counts.note_outbound_link("video", "L-first");
    assert_eq!(
        counts.note_outbound_link("video", "L-second"),
        first_channel
    );
    counts.forget_link("L-first");
    assert_eq!(
        counts.loss_count_snapshot().refused_bags_by_output_port,
        BTreeMap::from([("video".to_string(), 0)])
    );

    counts.forget_link("L-second");
    assert!(
        counts
            .loss_count_snapshot()
            .refused_bags_by_output_port
            .is_empty()
    );
    assert_ne!(
        counts.note_outbound_link("video", "L-third"),
        first_channel,
        "a reopened channel is a new wiring"
    );
}

/// Fail-without-fix: nothing hands the parent what a name came to after it was first given.
#[test]
fn the_parent_is_told_what_each_name_came_to_as_each_second_ends() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["render"], &[]);
    let writer = std::sync::Arc::new(writer);
    let counts = HelperPlacedNodeLossCounts::default();
    counts.hold_the_board_of_this_spawn(board);
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let last_value_told = || counts.blocks_and_values_of_each_name()[0].last_value();

    writer.write_a_value_of_its_node("people", 3.0, &project_clock, false);
    assert_eq!(last_value_told(), None, "a value costs its node no write");
    writer.start_writing_what_each_name_came_to();
    let waiting_since = Instant::now();
    while last_value_told().is_none() && waiting_since.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(last_value_told(), Some(3.0));
}

/// Fail-without-fix: hold 24 names, or tell a step and a value only while they are recorded.
#[test]
fn the_parent_reads_what_each_of_a_nodes_names_came_to_and_past_256_the_rest_as_one() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&["render"], &[]);
    let counts = HelperPlacedNodeLossCounts::default();
    counts.hold_the_board_of_this_spawn(board);
    assert_eq!(counts.blocks_and_values_of_each_name(), []);
    let project_clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let second = 1_000_000_000;

    writer.note_a_node_timing_at("frame", 10.0, 0).unwrap();
    writer.note_a_node_timing_at("frame", 14.0, 1).unwrap();
    writer.write_a_value_of_its_node("people", 3.0, &project_clock, false);
    writer.write_a_value_of_its_node("people", 2.0, &project_clock, false);
    writer.write_what_each_name_came_to();
    let [frame, people] = &counts.blocks_and_values_of_each_name()[..] else {
        panic!("two names were given");
    };
    assert_eq!(frame.name_written().as_deref(), Some("frame"));
    assert_eq!(frame.last_value(), None);
    let blocks = frame.in_the_second_that_ended_at(second).unwrap();
    assert_eq!((blocks.blocks, blocks.longest_ns), (2, 14_000_000));
    assert_eq!(people.last_value(), Some(2.0));
    assert!(!people.a_block_finished());

    for pass in 2..NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS + 5 {
        writer
            .note_a_node_timing_at(&format!("pass {pass}"), 1.0, 0)
            .unwrap();
    }
    writer.write_what_each_name_came_to();
    let of_each_name = counts.blocks_and_values_of_each_name();
    assert_eq!(
        of_each_name.len(),
        NAMES_OF_BLOCKS_AND_VALUES_A_BOARD_HOLDS + 1
    );
    let others = of_each_name.last().unwrap();
    assert_eq!(others.name_written().as_deref(), Some("other names"));
    assert_eq!(
        others
            .in_the_second_that_ended_at(second)
            .map(|blocks| blocks.blocks),
        Some(5)
    );
}

#[test]
fn a_helper_refuses_a_node_timing_whose_name_would_be_cut_or_that_is_no_time() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let too_long = "n".repeat(BYTES_ONE_NAME_A_NODE_GIVES_HOLDS + 1);
    for name in ["", too_long.as_str(), "frame\0x"] {
        assert!(
            writer.note_a_node_timing_at(name, 1.0, 0).is_err(),
            "{name:?}"
        );
    }
    for milliseconds in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            writer
                .note_a_node_timing_at("frame", milliseconds, 0)
                .is_err(),
            "{milliseconds}"
        );
    }
    assert_eq!(board.blocks_and_values_of_each_name(), []);
}

const RUNS_A_PAGE_HOLDS: u64 = FINISHED_NODE_RUNS_A_BOARD_PAGE_HOLDS as u64;
const RUNS_A_BOARD_HOLDS: u64 = RUNS_A_PAGE_HOLDS * FINISHED_NODE_RUNS_PAGES_A_BOARD_HOLDS as u64;

/// Write a run begun at each of `begun_at_ns`.
fn write_runs_begun_at(
    writer: &HelperProcessLossCountBoardWriter,
    begun_at_ns: std::ops::Range<u64>,
) {
    for began_at_monotonic_ns in begun_at_ns {
        writer.write_a_finished_node_run(HelperProcessFinishedNodeRun {
            began_at_monotonic_ns,
            ..HelperProcessFinishedNodeRun::default()
        });
    }
}

fn runs_taken_off(board: &HelperProcessLossCountBoard, runs_taken: &mut u64) -> (Vec<u64>, u64) {
    let mut begun_at_ns = Vec::new();
    let overwritten =
        board.take_the_finished_node_runs_after(runs_taken, u64::MAX, |finished_node_run| {
            begun_at_ns.push(finished_node_run.began_at_monotonic_ns);
        });
    (begun_at_ns, overwritten)
}

#[test]
fn each_finished_run_is_taken_once_and_in_order_across_pages() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let mut runs_taken = 0;
    assert_eq!(runs_taken_off(&board, &mut runs_taken), (vec![], 0));

    write_runs_begun_at(&writer, 0..5);
    assert_eq!(
        runs_taken_off(&board, &mut runs_taken),
        ((0..5).collect(), 0)
    );
    assert_eq!(runs_taken_off(&board, &mut runs_taken), (vec![], 0));

    write_runs_begun_at(&writer, 5..2 * RUNS_A_PAGE_HOLDS);
    assert_eq!(
        runs_taken_off(&board, &mut runs_taken),
        ((5..2 * RUNS_A_PAGE_HOLDS).collect(), 0),
        "a page filled to its last run hands on to the next"
    );
    write_runs_begun_at(&writer, 2 * RUNS_A_PAGE_HOLDS..RUNS_A_BOARD_HOLDS + 40);
    assert_eq!(
        runs_taken_off(&board, &mut runs_taken),
        (
            (2 * RUNS_A_PAGE_HOLDS..RUNS_A_BOARD_HOLDS + 40).collect(),
            0
        ),
        "the pages are filled over again"
    );
    assert_eq!(board.finished_node_runs_written(), RUNS_A_BOARD_HOLDS + 40);
}

#[test]
fn runs_overwritten_before_they_were_taken_are_counted() {
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let mut runs_taken = 0;
    write_runs_begun_at(&writer, 0..10);
    runs_taken_off(&board, &mut runs_taken);

    write_runs_begun_at(&writer, 10..5 * RUNS_A_BOARD_HOLDS + 10);
    let (begun_at_ns, overwritten) = runs_taken_off(&board, &mut runs_taken);

    assert_eq!(runs_taken, 5 * RUNS_A_BOARD_HOLDS + 10);
    assert_eq!(
        begun_at_ns,
        (10 + overwritten..runs_taken).collect::<Vec<_>>()
    );
    assert!(
        begun_at_ns.len() as u64 > RUNS_A_BOARD_HOLDS - RUNS_A_PAGE_HOLDS,
        "every page but the one being filled over is still whole, so {} runs are left",
        begun_at_ns.len()
    );
}

#[test]
fn a_helpers_last_runs_are_taken_after_it_is_gone() {
    let (board, writer, helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    write_runs_begun_at(&writer, 0..40);
    drop(writer);
    drop(helper_node);

    assert_eq!(
        runs_taken_off(&board, &mut 0),
        ((0..40).collect::<Vec<_>>(), 0)
    );
}
